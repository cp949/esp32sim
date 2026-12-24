/** 실제 MicroPython 펌웨어가 연 TCP 연결을 JS가 받을 때의 약속. */
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Bench } from './bench.ts';

const MS = 1e6;
const wifi = { ssid: 'bbcode-wifi', password: '12345678', nearby: [] };

/** 받은 데이터를 그대로 돌려주는 서버. `greeting`이 있으면 접속하자마자 보내고 끝낸다. */
class Echo {
  readonly open = new Set<number>();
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
        const [op, id, length] = [view.getUint8(at), view.getUint32(at + 4, true), view.getUint32(at + 8, true)];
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
        } else if (op === 4) assert.ok(this.open.delete(id), `열리지 않은 연결 ${id}이 닫혔다`);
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

// 펌웨어는 끊길 때 소켓을 버리고 아무것도 보내지 않는다. 에뮬레이터가 닫지 않으면 JS는 120초 뒤에야 안다.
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
