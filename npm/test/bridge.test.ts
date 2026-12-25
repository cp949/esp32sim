/** 칩의 네트워크 기록을 읽는 규칙. 칩이 필요 없다. 실제 펌웨어와 주고받는 것은 `net.test.ts`가 본다. */
import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { TcpSocket } from '@cp949/esp32sim';
import { NetBridge } from '../dist/net.js';

const CONNECT = 1, DATA = 2, CLOSE = 4, UDP_OPEN = 5, UDP_DATA = 6, RESOLVE = 8;
const CONNECTED = 1, FAILED = 2, TCP_DATA = 3, RESOLVED = 8, UNRESOLVED = 9;
const A = 1, AAAA = 28;

/** 기록 하나. 4바이트로 맞춘 자리는 0이 아닌 값으로 채워 데이터에 섞이면 드러나게 한다. */
function record(op: number, id: number, port = 0, data: Iterable<number> = []): number[] {
  const body = [...data], head = new DataView(new ArrayBuffer(12));
  head.setUint8(0, op);
  head.setUint16(2, port, true);
  head.setUint32(4, id, true);
  head.setUint32(8, body.length, true);
  const out = [...new Uint8Array(head.buffer), ...body];
  while (out.length % 4 !== 0) out.push(0xee);
  return out;
}
const text = (s: string) => new TextEncoder().encode(s);

/** 이름은 `.test`만 있고 연결은 80만 받는다. */
function make() {
  const log: string[] = [], sockets: TcpSocket[] = [];
  const bridge = new NetBridge({
    onResolve: ({ name, answer }) => { log.push(`이름 ${name}`); answer(name.endsWith('.test') ? '10.9.0.1' : null); },
    onConnect: (socket) => { sockets.push(socket); if (socket.port === 80) socket.accept(); else socket.refuse(); },
    onData: (socket, data) => { log.push(`받음 ${sockets.indexOf(socket)} ${new TextDecoder().decode(data)}`); },
    onClose: (socket) => { log.push(`닫힘 ${sockets.indexOf(socket)}`); },
  }, (handler) => handler());
  /** 기록을 넣고 칩에 간 답을 돌려준다. */
  const turn = (...records: number[][]) => {
    const sent: unknown[][] = [];
    bridge.receive(Uint8Array.from(records.flat()));
    bridge.flush((kind, id, _arg, data) => { sent.push([kind, id, ...(data ? [[...data]] : [])]); return data?.length ?? 0; });
    return sent;
  };
  return { log, sockets, turn };
}

test('AAAA에는 처리기에 묻지 않고 빈 답을 한다', () => {
  const { log, turn } = make();
  assert.deepEqual(turn(record(RESOLVE, 1, AAAA, text('a.test')), record(RESOLVE, 2, A, text('A.test.')), record(RESOLVE, 3, A, text('a.com'))), [[RESOLVED, 1], [RESOLVED, 2, [10, 9, 0, 1]], [UNRESOLVED, 3]]);
  assert.deepEqual(log, ['이름 a.test', '이름 a.com']);
});

test('길이가 4의 배수가 아닌 기록이 이어져도 데이터를 가른다', () => {
  const { log, turn } = make();
  turn(record(CONNECT, 1, 80, [10, 9, 0, 1]), record(DATA, 1, 0, text('a')), record(DATA, 1, 0, text('거실')), record(DATA, 1, 0, text('bc')));
  assert.deepEqual(log, ['받음 0 a', '받음 0 거실', '받음 0 bc']);
});

test('모르는 연결과 UDP의 기록은 버린다', () => {
  const { log, sockets, turn } = make();
  assert.deepEqual(turn(record(UDP_OPEN, 5, 123, [1, 2, 3, 4]), record(UDP_DATA, 5, 0, [1]), record(DATA, 99, 0, [1]), record(CLOSE, 99)), []);
  assert.deepEqual([log, sockets], [[], []]);
});

// 칩이 리셋되면 앞 연결의 닫힘이 먼저 오고 번호를 1부터 다시 센다.
test('한 묶음에서 닫히고 같은 번호로 다시 열린 연결은 뒤의 것에만 답한다', () => {
  const { log, sockets, turn } = make();
  const open = record(CONNECT, 1, 80, [10, 9, 0, 1]);
  assert.deepEqual(turn(open), [[CONNECTED, 1]]);
  sockets[0]!.write('old');
  assert.deepEqual(turn(record(CLOSE, 1), open), [[CONNECTED, 1]]);
  sockets[0]!.write('old');
  sockets[1]!.write('new');
  assert.deepEqual(turn(), [[TCP_DATA, 1, [...text('new')]]]);
  assert.deepEqual(log, ['닫힘 0']);
  assert.deepEqual(turn(record(CLOSE, 1), record(CONNECT, 1, 443, [10, 9, 0, 1])), [[FAILED, 1]]);
});
