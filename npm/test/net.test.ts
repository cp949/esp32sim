/** 실제 MicroPython 펌웨어가 연 TCP 연결을 JS가 받을 때의 약속. */
import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { NameQuery, NetEvents, TcpSocket } from '@cp949/esp32sim';
import { Bench } from './bench.ts';

const MS = 1e6;
const wifi = { ssid: 'bbcode-wifi', password: '12345678', nearby: [] };

/** 받은 데이터를 그대로 돌려주는 서버. `greeting`이 있으면 접속하자마자 보내고 끝낸다. */
class Echo {
  readonly open = new Set<number>();
  /** 받은 TCP_CLOSE의 flags. 1이면 강제로 끊었다. */
  readonly closes: number[] = [];
  accepted = 0;
  readonly bench: Bench;
  readonly greeting: string | undefined;
  constructor(bench: Bench, greeting?: string) { this.bench = bench; this.greeting = greeting; }
  /** 칩을 `seconds`까지 돌린다. `end`가 나오면 멈춘다. */
  until(end: string, seconds: number): void {
    const { sim } = this.bench, limit = sim.nanos + seconds * 1e9;
    while (!this.bench.text.includes(end)) {
      assert.ok(sim.nanos < limit, `${seconds}초 안에 ${end}가 없다: ${this.bench.text.slice(-600)}`);
      sim.run(2 * MS);
      const records = sim.takeNet(), view = new DataView(records.buffer, records.byteOffset, records.length);
      for (let at = 0; at < records.length;) {
        const [op, flags, id, length] = [view.getUint8(at), view.getUint8(at + 1), view.getUint32(at + 4, true), view.getUint32(at + 8, true)];
        const data = records.slice(at + 12, at + 12 + length);
        at += 12 + Math.ceil(length / 4) * 4;
        if (op === 1) {
          this.open.add(id);
          this.accepted++;
          sim.sendNet(1, id, 65536);
          if (this.greeting !== undefined) { sim.sendNet(3, id, 0, new TextEncoder().encode(this.greeting)); sim.sendNet(4, id, 0); }
        } else if (op === 2) {
          sim.sendNet(6, id, length);
          if (this.greeting === undefined) sim.sendNet(3, id, 0, data);
        } else if (op === 4) {
          assert.ok(this.open.delete(id), `열리지 않은 연결 ${id}이 닫혔다`);
          this.closes.push(flags);
        }
      }
    }
  }
}

const JOIN = `import network,socket,time
w=network.WLAN()
def join():
 w.active(True)
 w.connect('bbcode-wifi','12345678')
 while not w.isconnected(): time.sleep_ms(20)
def dial():
 s=socket.socket()
 s.settimeout(5)
 s.connect(('10.9.0.1',80))
 return s
`;

// 펌웨어는 끊길 때 소켓을 버리고 아무것도 보내지 않는다. 에뮬레이터가 닫지 않으면 JS는 유휴 시간(2시간 4분)이 지나야 안다.
for (const off of ['w.disconnect()', 'w.active(False)']) test(`${off}은 열린 연결을 닫는다`, async () => {
  const bench = await Bench.boot({}, { wifi });
  const net = new Echo(bench);
  bench.start(`${JOIN}join()
s=dial()
s.send(b'a')
print(s.recv(4))
${off}
time.sleep_ms(100)
print('of'+'f')
join()
try: s.send(b'b')
except OSError as e: print(e)
s=dial()
s.send(b'c')
print(s.recv(4),'do'+'ne')`);
  net.until('off', 10);
  assert.equal(net.open.size, 0);
  net.until('done', 10);
  assert.match(bench.text, /b'a'\r\noff\r\n\[Errno 113\] ECONNABORTED\r\nb'c' done/);
  assert.equal(net.open.size, 1);
});

test('보내고 닫은 연결은 바로 Wi-Fi를 꺼도 강제로 끊기지 않는다', async () => {
  const bench = await Bench.boot({}, { wifi });
  const net = new Echo(bench);
  bench.start(`${JOIN}join()
a=dial()
b=dial()
a.send(b'POST')
a.close()
w.active(False)
time.sleep_ms(100)
print('do'+'ne')`);
  net.until('done', 10);
  assert.deepEqual(net.closes, [0, 1], '닫은 a는 0, 열려 있던 b는 1');
});

test('응답을 닫지 않고 Wi-Fi를 껐다 켜기를 되풀이해도 접속된다', async () => {
  const bench = await Bench.boot({}, { wifi });
  const net = new Echo(bench, 'hi');
  // 한 번에 8개씩 72개다. 연결 표는 64개, JS에 여는 연결은 16개까지다.
  bench.start(`${JOIN}n=0
try:
 for i in range(9):
  join()
  a=[]
  for j in range(8):
   s=dial()
   while s.recv(4): pass
   a.append(s)
   n+=1
  w.active(False)
except OSError as e: print(e)
print('count',n,'do'+'ne')`);
  net.until('done', 60);
  assert.match(bench.text, /count 72 done/);
});

/** 온 일을 차례로 적는 서버. `on`으로 바꾼다. 처음에는 모든 이름과 연결을 받고 답하지 않는다. */
async function server(on: Partial<NetEvents> = {}): Promise<{ bench: Bench; log: string[]; sockets: TcpSocket[] }> {
  const log: string[] = [], sockets: TcpSocket[] = [];
  const net: NetEvents = {
    onResolve: (query) => { log.push(`이름 ${query.name}`); if (on.onResolve) on.onResolve(query); else query.answer('10.9.0.1'); },
    onConnect: (socket) => { log.push(`연결 ${socket.address}:${socket.port}`); sockets.push(socket); if (on.onConnect) on.onConnect(socket); else socket.accept(); },
    onData: (socket, data) => { if (on.onData) on.onData(socket, data); else log.push(`받음 ${new TextDecoder().decode(data)}`); },
    onClose: (socket) => { assert.ok(socket.closed); log.push('닫힘'); on.onClose?.(socket); },
    ...(on.onEnd && { onEnd: (socket: TcpSocket) => { log.push('끝'); on.onEnd!(socket); } }),
  };
  return { bench: await Bench.boot({ net }, { wifi }), log, sockets };
}

test('net으로 이름을 답하고 연결의 데이터를 주고받는다', async () => {
  const { bench, log } = await server({ onData: (socket, data) => { log.push(`받음 ${new TextDecoder().decode(data)}`); socket.write('po'); socket.write(new Uint8Array([110, 103])); socket.end(); socket.write('버림'); } });
  assert.equal(bench.exec(`${JOIN}join()
s=socket.socket()
s.connect(socket.getaddrinfo('A.test',80)[0][-1])
s.send(b'ping')
print(s.recv(9),s.recv(9))
s.close()
time.sleep_ms(300)`, 10), "b'pong' b''\n");
  assert.deepEqual([...new Set(log)], ['이름 a.test', '연결 10.9.0.1:80', '받음 ping', '닫힘']);
  assert.equal(log.filter((line) => line === '닫힘').length, 1);
  assert.throws(() => bench.sim.takeNet(), /net/);
  assert.throws(() => bench.sim.sendNet(1, 1, 0), /net/);
});

test('받는 쪽이 한 번에 받을 수 없는 데이터도 나눠서 모두 간다', async () => {
  const size = 200_000, body = Uint8Array.from({ length: size }, (_, i) => i * 31 & 255);
  let got = 0, sum = 0;
  const { bench, sockets } = await server({
    onConnect: (socket) => { socket.accept(); socket.write(body); socket.end(); },
    onData: (_socket, data) => { for (const byte of data) sum = (sum + byte * (got++ % 251 + 1)) % 65521; },
  });
  // 칩이 보낸 것도 창(64 KiB)보다 길다.
  const output = bench.exec(`${JOIN}join()
s=dial()
b=bytearray(4096)
n=0
ok=True
while True:
 k=s.readinto(b)
 if not k: break
 ok=ok and all(b[i]==(n+i)*31&255 for i in range(0,k,97))
 n+=k
print(n,ok)
for i in range(25): s.write(bytes(j*7&255 for j in range(4096)))
s.close()`, 60);
  assert.equal(output, `${size} True\n`);
  bench.run(0.5);
  let expected = 0;
  for (let i = 0; i < 25 * 4096; i++) expected = (expected + (i % 4096 * 7 & 255) * (i % 251 + 1)) % 65521;
  assert.deepEqual([got, sum], [25 * 4096, expected]);
  assert.equal(sockets[0]!.pending, 0);
});

test('거절한 연결과 없는 이름은 칩의 오류가 된다', async () => {
  const { bench, log } = await server({ onResolve: (query) => query.answer(null), onConnect: (socket) => socket.refuse() });
  assert.equal(bench.exec(`${JOIN}join()
try: socket.getaddrinfo('no.test',80)
except OSError as e: print(e.errno)
try: dial()
except OSError as e: print(e)`, 20), '-202\n[Errno 104] ECONNRESET\n');
  assert.ok(!log.includes('닫힘'), '거절한 연결은 닫힘이 오지 않는다');
});

test('답은 run 밖에서 나중에 해도 되고, reset은 연결을 바로 끊는다', async () => {
  let query: NameQuery | undefined;
  const { bench, log, sockets } = await server({ onResolve: (q) => { query ??= q; }, onConnect: () => {} });
  bench.start(`${JOIN}join()
s=socket.socket()
s.connect(socket.getaddrinfo('a.test',80)[0][-1])
print('conn'+'ected')
try: print(s.recv(4),s.recv(4))
except OSError as e: print(e)
print('do'+'ne')`);
  while (!query) bench.sim.run(4 * MS);
  bench.run(0.2);
  query.answer('10.9.0.7');
  while (sockets.length === 0) bench.sim.run(4 * MS);
  bench.run(0.2);
  assert.ok(!bench.text.includes('connected'));
  sockets[0]!.accept();
  bench.until('connected', 1);
  sockets[0]!.write('hi');
  bench.run(0.1);
  sockets[0]!.reset();
  bench.until('done', 1);
  assert.match(bench.text, /ECONNRESET/);
  assert.deepEqual(log.slice(-2), ['연결 10.9.0.7:80', '닫힘']);
});

test('칩이 보내기를 끝내면 onEnd가 오고, 없으면 이쪽도 끝낸다', async () => {
  const code = `${JOIN}join()\ns=dial()\ns.send(b'a')\ns.close()\ntime.sleep_ms(500)`;
  const auto = await server();
  auto.bench.exec(code, 10);
  assert.deepEqual(auto.log.slice(1), ['받음 a', '닫힘']);
  const manual = await server({ onEnd: () => {} });
  manual.bench.exec(code, 10);
  assert.deepEqual(manual.log.slice(1), ['받음 a', '끝'], 'end를 부르기 전에는 열려 있다');
  manual.sockets[0]!.end();
  manual.bench.run(0.5);
  assert.equal(manual.log.at(-1), '닫힘');
});

test('칩이 연결을 잃으면 연결마다 한 번 닫힘이 온다', async () => {
  let state = '';
  for (const [name, lose] of [
    ['Wi-Fi 끊김', (bench) => { bench.start('w.disconnect()'); bench.run(0.5); assert.equal(state, 'off', '닫힘보다 wifiState가 먼저 바뀐다'); }],
    ['machine.reset', (bench) => { bench.start('import machine\nmachine.reset()'); bench.until('>>> ', 3); }],
    ['powerOn', (bench) => bench.powerOn({ wifi })],
    ['dispose', (bench) => bench.sim.dispose()],
  ] as [string, (bench: Bench) => void][]) {
    const { bench, log, sockets } = await server({ onClose: () => { state = bench.sim.wifiState; } });
    bench.exec(`${JOIN}join()\na=[dial(),dial()]`, 10);
    assert.deepEqual(log, ['연결 10.9.0.1:80', '연결 10.9.0.1:80']);
    lose(bench);
    assert.deepEqual(log.slice(2), ['닫힘', '닫힘'], name);
    sockets[0]!.write('늦은 답');
    assert.equal(sockets[0]!.pending, 0, '닫힌 연결에 쓴 것은 버린다');
  }
});

test('net의 콜백이 던진 오류는 run이 던지고 나머지 연결은 이어진다', async () => {
  const error = new Error('서버');
  let failing = true;
  const { bench } = await server({ onData: (socket, data) => { if (failing) { failing = false; throw error; } socket.write(data); } });
  bench.start(`${JOIN}join()\na=dial()\nb=dial()\na.send(b'x')\nb.send(b'y')\nprint(b.recv(1),'do'+'ne')`);
  assert.throws(() => bench.until('done', 10), (thrown) => thrown === error);
  bench.until("b'y' done", 5);
});

test('이름의 답은 IPv4 글자여야 한다', async () => {
  const thrown: unknown[] = [];
  const { bench } = await server({ onResolve: (query) => {
    for (const bad of ['', '1.2.3', '1.2.3.256', 'a.b.c.d', '1.2.3.4.5']) { try { query.answer(bad); } catch (error) { thrown.push(error); } }
    query.answer('1.2.3.4');
  } });
  assert.equal(bench.exec(`${JOIN}join()\nprint(socket.getaddrinfo('a',80)[0][-1])`, 10), "('1.2.3.4', 80)\n");
  assert.ok(thrown.length >= 5 && thrown.every((error) => error instanceof RangeError));
});

test('끝내지 않은 연결이 16개면 새 연결이 오지 않고, 하나를 끝내면 온다', async () => {
  const { bench, sockets } = await server({ onEnd: () => {} });
  assert.equal(bench.exec(`${JOIN}join()
for i in range(16): dial().close()
s=socket.socket()
s.settimeout(2)
try: s.connect(('10.9.0.1',80))
except OSError as e: print(e)`, 20), '[Errno 116] ETIMEDOUT\n');
  assert.equal(sockets.length, 16);
  sockets[0]!.end();
  bench.run(0.3);
  assert.equal(bench.exec('dial()\nprint("ok")', 10), 'ok\n');
  assert.equal(sockets.length, 17);
});
