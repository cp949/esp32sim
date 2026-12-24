/**
 * 칩의 TCP 연결과 이름 찾기를 JS 처리기로 잇는다. 기록의 형식은 esp-soc/src/nat/queue.rs의 머리말과 `op`, `ev`에 있다.
 *
 * 처리기가 쌓은 답은 바로 보내지 않는다. 콜백 안에서는 칩을 부를 수 없고, `run`이 다음 조각을 돌기 전에 보낸다(`flush`).
 */

/** 칩이 물은 이름 하나. */
export interface NameQuery {
  /** 소문자이고 끝의 점이 없다. */
  readonly name: string;
  /** IPv4 주소(`'10.9.0.1'`)로 답한다. `null`은 없는 이름이다. 한 번만 듣고, 나중에 `run` 밖에서 불러도 된다. 칩은 몇 초 기다린다. */
  answer(address: string | null): void;
}

/** 칩이 연 TCP 연결 하나. 함수는 콜백 안과 밖 어디서나 부를 수 있고, 닫힌 뒤에 부르면 아무 일도 하지 않는다. */
export interface TcpSocket {
  /** 칩이 접속한 IPv4 주소. */
  readonly address: string;
  readonly port: number;
  /** 끝난 연결인지. */
  readonly closed: boolean;
  /** `write`로 받아 아직 칩에 넘기지 못한 바이트 수. */
  readonly pending: number;
  /** 연결을 받는다. `accept`나 `refuse`를 부를 때까지 칩의 `connect`가 기다린다. */
  accept(): void;
  /** 연결을 거절한다. `onClose`는 오지 않는다. */
  refuse(): void;
  /** 칩에 보낸다. 글자는 UTF-8이다. 얼마든지 한 번에 보내도 된다. `end` 뒤에 부르면 버린다. */
  write(data: Uint8Array | string): void;
  /** 지금까지 쓴 것을 다 보낸 뒤 보내기를 끝낸다. 칩의 `recv`가 빈 바이트를 받는다. */
  end(): void;
  /** 남은 것을 버리고 바로 끊는다. 칩은 `ECONNRESET`을 받는다. `onClose`가 온다. */
  reset(): void;
}

/** 칩의 네트워크를 받는 처리기. UDP는 오지 않는다. 시각을 묻는 SNTP는 에뮬레이터가 답한다. */
export interface NetEvents {
  /** 칩이 이름을 물었다. 없으면 모든 이름이 없는 이름이다. */
  onResolve?(query: NameQuery): void;
  /** 칩이 연결을 열려고 한다. `socket.accept()`나 `socket.refuse()`로 답한다. 끝나지 않은 연결이 16개면 오지 않고 칩의 `connect`가 시간 초과로 실패한다. */
  onConnect(socket: TcpSocket): void;
  /** 칩이 보낸 데이터. 칩이 나눠 보낸 단위와 다르다. */
  onData(socket: TcpSocket, data: Uint8Array): void;
  /** 칩이 보내기를 끝냈다(`socket.close()`). `end`를 부르면 연결이 닫히고, 부를 때까지 자리를 쓴다. 이 처리기가 없으면 `end`를 대신 부른다. */
  onEnd?(socket: TcpSocket): void;
  /** 연결이 끝났다. `refuse`한 연결을 빼고 연결마다 한 번 온다. Wi-Fi가 끊기거나, 칩이 리셋되거나, 다시 켜거나 `dispose`해도 온다. */
  onClose(socket: TcpSocket): void;
}

/** 칩에 `esp-soc/src/nat/queue.rs`의 `ev`를 넣는다. TCP_DATA면 받은 바이트 수를 돌려준다. */
export type SendEvent = (kind: number, id: number, arg: number, data?: Uint8Array) => number;

const OP_TCP_CONNECT = 1, OP_TCP_DATA = 2, OP_TCP_SHUTDOWN = 3, OP_TCP_CLOSE = 4, OP_UDP_OPEN = 5, OP_RESOLVE = 8;
const EV_CONNECTED = 1, EV_FAILED = 2, EV_TCP_DATA = 3, EV_TCP_EOF = 4, EV_TCP_RESET = 5, EV_TX_CREDIT = 6, EV_RESOLVED = 8, EV_UNRESOLVED = 9;
const REFUSED = 1, NXDOMAIN = 3;
/** RESOLVE의 port 칸에 오는 질의 종류. AAAA(28)에는 주소가 없다고 답한다. 그러면 칩이 A를 쓴다. */
const QTYPE_A = 1;
const TTL_SECONDS = 60;
/** 칩이 TX_CREDIT 없이 먼저 보낼 수 있는 바이트. */
const WINDOW = 64 * 1024;
/** 한 번에 넘기는 바이트. 칩은 연결마다 64 KiB(`TCP_RX_MAX`)까지 받는다. */
const CHUNK = 64 * 1024;
const RECORD_HEADER = 12;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

function parseAddress(address: string): Uint8Array {
  const parts = address.split('.');
  if (parts.length !== 4 || !parts.every((part) => /^\d{1,3}$/.test(part) && Number(part) < 256)) throw new RangeError(`IPv4 주소가 아닙니다: ${JSON.stringify(address)}`);
  return Uint8Array.from(parts, Number);
}

class Socket implements TcpSocket {
  state: 'asked' | 'accepted' | 'refused' | 'reset' | 'closed' = 'asked';
  /** CONNECTED와 EOF를 칩에 보냈다. */
  connected = false;
  eofSent = false;
  ended = false;
  /** 칩에서 받아 아직 돌려주지 않은 바이트. */
  credit = 0;
  pending = 0;
  readonly queue: Uint8Array[] = [];

  constructor(readonly id: number, readonly address: string, readonly port: number) {}

  get closed(): boolean { return this.state === 'refused' || this.state === 'reset' || this.state === 'closed'; }
  accept(): void { if (this.state === 'asked') this.state = 'accepted'; }
  refuse(): void { if (this.state === 'asked') this.drop('refused'); }
  write(data: Uint8Array | string): void {
    if (this.closed || this.ended) return;
    const bytes = typeof data === 'string' ? encoder.encode(data) : data.slice();
    if (bytes.length === 0) return;
    this.queue.push(bytes);
    this.pending += bytes.length;
  }
  end(): void { this.ended = true; }
  reset(): void { if (!this.closed) this.drop('reset'); }
  drop(state: 'refused' | 'reset' | 'closed'): void {
    this.state = state;
    this.queue.length = 0;
    this.pending = 0;
  }
}

export class NetBridge {
  private sockets = new Map<number, Socket>();
  /** 칩에 보낼 이름의 답. */
  private answers: Parameters<SendEvent>[] = [];
  /** 칩을 새로 켤 때마다 는다. 앞 칩의 질의에 늦게 한 답을 버린다. */
  private epoch = 0;

  /** @param call 처리기를 부르고 오류를 붙잡는다. */
  constructor(private readonly events: NetEvents, private readonly call: (handler: () => void) => void) {}

  /** `takeNet`의 기록을 처리기에 알린다. */
  receive(records: Uint8Array): void {
    const view = new DataView(records.buffer, records.byteOffset, records.byteLength);
    for (let at = 0; at + RECORD_HEADER <= records.length;) {
      const op = view.getUint8(at), port = view.getUint16(at + 2, true), id = view.getUint32(at + 4, true), start = at + RECORD_HEADER, end = start + view.getUint32(at + 8, true);
      at = Math.ceil(end / 4) * 4;
      this.record(op, port, id, records.slice(start, end));
    }
  }
  private record(op: number, port: number, id: number, data: Uint8Array): void {
    const { events, call } = this;
    if (op === OP_RESOLVE) { this.resolve(id, port, decoder.decode(data)); return; }
    if (op >= OP_UDP_OPEN) return;
    if (op === OP_TCP_CONNECT) {
      const socket = new Socket(id, data.join('.'), port);
      this.sockets.set(id, socket);
      call(() => events.onConnect(socket));
      return;
    }
    const socket = this.sockets.get(id);
    if (!socket || socket.closed) return;
    if (op === OP_TCP_DATA) {
      socket.credit += data.length;
      call(() => events.onData(socket, data));
    } else if (op === OP_TCP_SHUTDOWN) {
      if (events.onEnd) call(() => events.onEnd?.(socket));
      else socket.end();
    } else if (op === OP_TCP_CLOSE) this.finish(socket);
  }
  private resolve(id: number, type: number, asked: string): void {
    const { events, epoch } = this;
    if (type !== QTYPE_A) { this.answers.push([EV_RESOLVED, id, TTL_SECONDS]); return; }
    let answered = false;
    const answer = (address: string | null) => {
      const event: Parameters<SendEvent> = address === null ? [EV_UNRESOLVED, id, NXDOMAIN] : [EV_RESOLVED, id, TTL_SECONDS, parseAddress(address)];
      if (answered || epoch !== this.epoch) return;
      answered = true;
      this.answers.push(event);
    };
    if (events.onResolve) this.call(() => events.onResolve?.({ name: asked.toLowerCase().replace(/\.$/, ''), answer }));
    else answer(null);
  }

  /** 밀린 답을 칩에 보낸다. 칩이 도는 중에는 부르지 않는다. */
  flush(send: SendEvent): void {
    for (const answer of this.answers) send(...answer);
    this.answers = [];
    for (const socket of this.sockets.values()) this.push(socket, send);
  }
  private push(socket: Socket, send: SendEvent): void {
    const { id, queue } = socket;
    if (socket.state === 'refused') {
      send(EV_FAILED, id, REFUSED);
      this.sockets.delete(id);
      return;
    }
    if (socket.state === 'reset') {
      // 칩이 이 연결의 닫힘을 따로 알리지 않는다.
      send(EV_TCP_RESET, id, 0);
      this.finish(socket);
      return;
    }
    if (socket.state !== 'accepted') return;
    if (!socket.connected) {
      send(EV_CONNECTED, id, WINDOW);
      socket.connected = true;
    }
    if (socket.credit > 0) {
      send(EV_TX_CREDIT, id, socket.credit);
      socket.credit = 0;
    }
    for (let chunk = queue[0]; chunk; chunk = queue[0]) {
      const part = chunk.subarray(0, CHUNK), taken = send(EV_TCP_DATA, id, 0, part);
      socket.pending -= taken;
      if (taken === chunk.length) queue.shift();
      else queue[0] = chunk.subarray(taken);
      if (taken < part.length) return;
    }
    if (socket.ended && !socket.eofSent) {
      send(EV_TCP_EOF, id, 0);
      socket.eofSent = true;
    }
  }

  /** 칩을 버린다. 남은 연결에 닫힘을 알리고 답을 버린다. */
  close(): void {
    this.epoch++;
    this.answers = [];
    const sockets = [...this.sockets.values()];
    this.sockets.clear();
    for (const socket of sockets) if (socket.state !== 'refused') this.finish(socket);
  }
  private finish(socket: Socket): void {
    this.sockets.delete(socket.id);
    socket.drop('closed');
    this.call(() => this.events.onClose(socket));
  }
}
