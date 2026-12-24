/** 콜백, 시간, 수명의 약속. */
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Esp32BrokenError, Esp32Sim, Esp32StoppedError } from '@cp949/esp32sim';
import { Bench, firmware, HIGH, PULL_UP, rom, wasm } from './bench.ts';

const MS = 1e6;
const BLINK = `from machine import Pin\np=Pin(2,Pin.OUT)\nfor i in range(20):\n p.value(1)\n p.value(0)\nprint('fin'+'ish')`;

/** `Esp32Sim.create`가 만드는 wasm 인스턴스를 붙잡는다. `replace`는 export를 바꾼다. */
async function capture<T>(create: () => Promise<T>, replace: (exports: any) => object = () => ({})): Promise<[T, any]> {
  const original = WebAssembly.instantiate;
  let exports: any;
  (WebAssembly as any).instantiate = async (module: WebAssembly.Module, imports: WebAssembly.Imports) => {
    const instance = await original(module, imports);
    exports = instance.exports;
    return { exports: { ...exports, ...replace(exports) } };
  };
  try { return [await create(), exports]; } finally { WebAssembly.instantiate = original; }
}

test('콜백 안에서 허용한 함수를 모두 부를 수 있다', async () => {
  const bench = await Bench.boot();
  const { sim } = bench;
  const seen: Record<string, number> = {};
  const touch = (name: string, nanos?: number) => {
    if (nanos !== undefined) assert.equal(sim.nanos, nanos, name);
    else assert.ok(sim.nanos > 0, name);
    seen[name] = (seen[name] ?? 0) + 1;
    sim.setInput(19, true);
    sim.setAnalogVolts(34, 1);
    sim.takeReadPins();
    assert.equal(sim.isOpenDrain(19), false);
    assert.equal(sim.wifiState, 'off');
    sim.sendUart(16, [1], 9600);
    sim.schedule(sim.nanos, () => {})();
  };
  let last = 0;
  bench.parts = {
    onPin: (_pin, state, nanos) => { touch('onPin', nanos); if (state === HIGH) sim.setDue(nanos + 1000); },
    onDue: (nanos) => touch('onDue', nanos),
    onPixels: (_pin, _bits, nanos) => touch('onPixels', nanos),
    i2cStart: () => { touch('i2cStart'); last = sim.nanos; return true; },
    i2cWrite: () => { touch('i2cWrite', last); return true; },
    i2cRead: () => { touch('i2cRead'); return 7; },
    i2cStop: () => touch('i2cStop'),
    onLog: () => touch('onLog'),
    onSerial: (text) => { touch('onSerial'); if (text.includes('finish')) sim.sendSerial([4]); },
  };
  bench.start(`from machine import Pin,I2C,ADC\nimport neopixel,machine\nPin(2,Pin.OUT).value(1)\nn=neopixel.NeoPixel(Pin(23),1)\nn.write()\ni=I2C(0,scl=Pin(22),sda=Pin(21))\ni.writeto(8,b'1')\nprint(i.readfrom(8,1),Pin(19,Pin.IN).value(),ADC(Pin(34),atten=ADC.ATTN_11DB).read_uv()//100000)\nimport sys\nprint('fin'+'ish')\nprint(len(sys.stdin.buffer.read(1)))\nmachine.reset()`);
  bench.until('>>> ', 5);
  assert.match(bench.text, /b'\\x07' 1 (9|10)\r\nfinish\r\n1\r\n/);
  assert.deepEqual(Object.keys(seen).sort(), ['i2cRead', 'i2cStart', 'i2cStop', 'i2cWrite', 'onDue', 'onLog', 'onPin', 'onPixels', 'onSerial']);
});

test('schedule은 시각 순서로 부르고 같은 시각이면 맡긴 순서다', async () => {
  const bench = await Bench.boot();
  const { sim } = bench, start = sim.nanos, order: string[] = [];
  const note = (name: string) => (at: number) => { order.push(name); assert.ok(sim.nanos >= at && sim.nanos < at + 20_000, `${name}: ${sim.nanos - at} ns 늦다`); };
  bench.parts.onDue = (nanos) => { order.push('due'); assert.equal(nanos, sim.nanos); };
  sim.schedule(start + 3 * MS, note('c'));
  sim.schedule(start + MS, note('a'));
  sim.setDue(start + 2 * MS);
  sim.schedule(start + 2 * MS, note('b'));
  sim.schedule(start + 3 * MS, note('d'));
  sim.setDue(start + 2.5 * MS);
  bench.run(0.01);
  assert.deepEqual(order, ['a', 'b', 'due', 'c', 'd'], 'setDue는 자기 것만 바꾼다');
});

test('schedule의 취소는 그 예약만 지우고, 부른 뒤나 다시 켠 뒤에는 아무 일도 없다', async () => {
  const bench = await Bench.boot();
  const { sim } = bench, start = sim.nanos, order: string[] = [];
  const cancelled = sim.schedule(start + MS, () => order.push('취소'));
  const late: () => void = sim.schedule(start + 2 * MS, () => order.push('콜백에서 취소'));
  const fired = sim.schedule(start + 1.5 * MS, () => { order.push('b'); late(); });
  cancelled();
  bench.run(0.01);
  assert.deepEqual(order, ['b']);
  fired();
  const old = sim.schedule(sim.nanos + MS, () => order.push('앞 칩'));
  bench.powerOn();
  bench.run(0.01);
  old();
  assert.deepEqual(order, ['b'], '다시 켜면 사라진다');
  const last = sim.schedule(sim.nanos + MS, () => {});
  sim.dispose();
  last();
  assert.throws(() => sim.schedule(0, () => {}), /dispose/);
});

test('schedule 안에서 다시 예약해도 밀리지 않고, 지난 시각을 되풀이해도 시간이 간다', async () => {
  const bench = await Bench.boot();
  const { sim } = bench, start = sim.nanos, at: number[] = [];
  const tick = (nanos: number) => { at.push(nanos - start); if (at.length < 1000) sim.schedule(nanos + 10_000, tick); };
  sim.schedule(start + 10_000, tick);
  let past = 0;
  const again = () => { past++; sim.schedule(0, again); };
  sim.schedule(0, again);
  bench.run(0.02);
  assert.deepEqual(at, Array.from({ length: 1000 }, (_, i) => (i + 1) * 10_000));
  assert.ok(past > 100);
  assert.throws(() => sim.schedule(NaN, () => {}), RangeError);
});

test('schedule의 콜백이 던져도 같은 시각의 다른 예약을 부른다', async () => {
  const bench = await Bench.boot();
  const { sim } = bench, error = new Error('부품');
  let called = 0;
  sim.schedule(sim.nanos + MS, () => { throw error; });
  sim.schedule(sim.nanos + MS, () => called++);
  assert.throws(() => bench.run(0.01), (thrown) => thrown === error);
  assert.equal(called, 1);
});

test('콜백 안에서 칩을 바꾸는 함수는 오류를 던진다', async () => {
  const bench = await Bench.boot();
  const { sim } = bench;
  const refused: string[] = [];
  bench.parts.onPin = () => {
    for (const [name, call] of Object.entries({
      powerOn: () => sim.powerOn({ rom, firmware }), run: () => sim.run(1), dispose: () => sim.dispose(),
      copyFlash: () => sim.copyFlash(), takeNet: () => sim.takeNet(), sendNet: () => sim.sendNet(1, 1, 0),
    })) assert.throws(call, new RegExp(`콜백 안에서는 ${name}`)), refused.push(name);
    bench.parts.onPin = undefined;
  };
  bench.exec(BLINK);
  assert.deepEqual(refused, ['powerOn', 'run', 'dispose', 'copyFlash', 'takeNet', 'sendNet']);
});

test('콜백이 던진 오류는 run이 던지고 칩은 이어서 돈다', async () => {
  const bench = await Bench.boot();
  for (const name of ['onPin', 'onDue', 'onPixels', 'i2cStart', 'i2cWrite', 'i2cRead', 'i2cStop', 'onSerial', 'onLog'] as const) {
    const error = new Error(name);
    let count = 0;
    bench.parts = { i2cStart: () => true, i2cWrite: () => true, [name]: () => { count++; throw error; } };
    bench.sim.setDue(bench.sim.nanos + 5e6);
    bench.start(name === 'onLog' ? `import machine\nmachine.reset()`
      : `from machine import Pin,I2C\nimport neopixel\nPin(2,Pin.OUT).value(1)\nPin(2,Pin.IN)\nneopixel.NeoPixel(Pin(23),1).write()\ni=I2C(0,scl=Pin(22),sda=Pin(21))\ntry:\n i.writeto(8,b'1')\n i.readfrom(8,1)\nexcept OSError:\n pass`);
    assert.throws(() => bench.run(1), (thrown) => thrown === error, name);
    assert.ok(count >= 1);
    bench.parts = {};
    if (name === 'onLog') bench.until('>>> ', 2); else bench.run(0.5);
    assert.equal(bench.exec(`print(6*7)`), '42\n', name);
  }
});

test('run은 넘친 시간을 다음에서 뺀다', async () => {
  const bench = await Bench.boot();
  const start = bench.sim.nanos;
  for (let i = 1; i <= 500; i++) {
    bench.sim.run(4e6);
    const late = bench.sim.nanos - start - i * 4e6;
    assert.ok(late > -1e4 && late < 1e4, `${i}번째에 ${late} ns 어긋난다`);
  }
  for (const nanos of [NaN, -1, Infinity]) assert.throws(() => bench.sim.run(nanos), RangeError);
});

test('sendSerial은 임의의 바이트를 그대로 넣는다', async () => {
  const bench = await Bench.boot();
  bench.start(`import sys,micropython\nmicropython.kbd_intr(-1)\nprint('rea'+'dy')\nb=sys.stdin.buffer.read(600)\nprint(sum((i+1)*c for i,c in enumerate(b)))\nmicropython.kbd_intr(3)`);
  bench.until('ready');
  const bytes = Array.from({ length: 600 }, (_, i) => i & 0xff);
  const from = bench.sim.nanos;
  bench.sim.sendSerial(bytes);
  bench.until(String(bytes.reduce((sum, byte, i) => sum + (i + 1) * byte, 0)));
  assert.ok(bench.sim.nanos - from >= 40e6, '128바이트마다 10 ms를 둔다');
});

test('켤 때 온 onPin 안에서도 입력을 넣을 수 있다', async () => {
  const bench = await Bench.create();
  bench.parts.onPin = (pin, state) => { if (pin === 5 && state === PULL_UP) bench.sim.setInput(4, true); };
  bench.powerOn();
  assert.ok(bench.pins.some(([pin, state, nanos]) => pin === 5 && state === PULL_UP && nanos === 0));
  assert.equal(bench.exec(`from machine import Pin\nprint(Pin(4,Pin.IN).value())`), '1\n');
});

test('켤 때 콜백이 오류를 던져도 칩은 켜진다', async () => {
  const bench = await Bench.create();
  const error = new Error('onPin');
  bench.parts.onPin = () => { throw error; };
  assert.throws(() => bench.sim.powerOn({ rom, firmware }), (thrown) => thrown === error);
  bench.parts = {};
  bench.until('>>> ', 3);
});

test('takeNet과 sendNet이 기록을 그대로 나른다', async () => {
  const bench = await Bench.boot({}, { wifi: { ssid: 'net', password: '', nearby: [] } });
  bench.start(`import network,socket,time\nw=network.WLAN()\nw.active(True)\nw.connect('net')\nwhile not w.isconnected():\n time.sleep_ms(20)\ns=socket.socket()\ns.connect(socket.getaddrinfo('a.test',80)[0][-1])\ns.send(b'ping')\nprint('got',s.recv(4))`);
  const seen: string[] = [];
  for (let i = 0; i < 2500 && !bench.text.includes('got'); i++) {
    bench.sim.run(4e6);
    const records = bench.sim.takeNet(), view = new DataView(records.buffer);
    for (let at = 0; at < records.length;) {
      const op = records[at]!, port = view.getUint16(at + 2, true), id = view.getUint32(at + 4, true), length = view.getUint32(at + 8, true);
      const data = records.slice(at + 12, at + 12 + length);
      at += 12 + length + 3 & ~3;
      if (op === 8) { seen.push(`이름 ${new TextDecoder().decode(data)}`); bench.sim.sendNet(8, id, 60, port === 1 ? Uint8Array.of(10, 9, 9, 9) : undefined); }
      if (op === 1) { seen.push(`연결 ${data.join('.')}:${port}`); assert.equal(bench.sim.sendNet(1, id, 65536), 1); }
      if (op === 2) { seen.push(`보냄 ${new TextDecoder().decode(data)}`); assert.equal(bench.sim.sendNet(3, id, 0, new TextEncoder().encode('pong')), 4); }
    }
  }
  assert.match(bench.text, /got b'pong'/);
  assert.deepEqual([...new Set(seen)], ['이름 a.test', '연결 10.9.9.9:80', '보냄 ping']);
});

test('켤 수 없는 값은 이유를 담아 던진다', async () => {
  const sim = (await Bench.create()).sim;
  assert.throws(() => sim.powerOn({ rom }), /firmware/);
  assert.throws(() => sim.powerOn({ rom, flash: new Uint8Array(10) }), /4 MiB/);
  assert.throws(() => sim.powerOn({ rom, firmware: new Uint8Array(4 << 20) }), /flash 0x1000/);
  assert.throws(() => sim.powerOn({ rom: new Uint8Array(10), firmware }), /kind 0/);
  assert.throws(() => sim.powerOn({ rom, firmware, wifi: { ssid: 'a,chan=1', password: '', nearby: [] } }), /쉼표/);
  assert.throws(() => sim.powerOn({ rom, firmware, wifi: { ssid: 'a', password: '', nearby: [{ ssid: 'b', channel: 99 }] } }), /channel/);
  assert.throws(() => sim.run(1), /전원/);
  assert.throws(() => sim.setInput(1, true), /전원/);
  assert.equal(sim.nanos, 0);
  assert.equal(sim.wifiState, 'off');
});

test('정지 코드는 Esp32StoppedError로 오고 다시 켤 수 있다', async () => {
  let code = 0;
  const [bench] = await capture(() => Bench.create(), (w) => ({ esp32sim_run: (...args: number[]) => w.esp32sim_run(...args) || code }));
  bench.powerOn();
  code = 4;
  assert.throws(() => bench.sim.run(4e6), (error) => error instanceof Esp32StoppedError && error.code === 4);
  code = 0;
  assert.throws(() => bench.sim.run(4e6), Esp32StoppedError, '멈춘 칩은 다시 돌지 않는다');
  bench.powerOn();
  assert.equal(bench.exec(`print(1)`), '1\n');
});

/** `name`을 부르면 `on` 뒤로 trap이 나는 시험대. REPL까지 켠다. */
async function trapping(name: string): Promise<[bench: Bench, on: () => void]> {
  let trap = false;
  const [bench] = await capture(() => Bench.create(), (w) => ({ [name]: (...args: number[]) => { if (trap) throw new WebAssembly.RuntimeError('unreachable'); return w[name](...args); } }));
  bench.powerOn();
  return [bench, () => { trap = true; }];
}
function assertDead({ sim }: Bench): void {
  assert.throws(() => sim.run(4e6), (error) => error instanceof Esp32BrokenError && /Esp32Sim\.create/.test(error.message));
  assert.throws(() => sim.setInput(4, true), /Esp32Sim\.create/);
  assert.throws(() => sim.isOpenDrain(4), /Esp32Sim\.create/);
  assert.throws(() => sim.powerOn({ rom, firmware }), /Esp32Sim\.create/);
  assert.equal(sim.nanos, 0);
  assert.equal(sim.wifiState, 'off');
  sim.dispose();
}

for (const [method, name, call] of [
  ['run', 'esp32sim_run', (sim) => sim.run(4e6)],
  ['powerOn', 'esp32sim_load', (sim) => sim.powerOn({ rom, firmware })],
  ['dispose', 'esp32sim_delete', (sim) => sim.dispose()],
  ['sendNet', 'esp32sim_nat_event', (sim) => sim.sendNet(1, 1, 0)],
  ['takeNet', 'esp32sim_nat_take', (sim) => sim.takeNet()],
  ['copyFlash', 'esp32sim_flash_ptr', (sim) => sim.copyFlash()],
  ['setInput', 'esp32sim_host_edge', (sim) => sim.setInput(4, true)],
  ['setDue', 'esp32sim_host_set_due', (sim) => sim.setDue(1)],
  ['schedule', 'esp32sim_host_set_due', (sim) => sim.schedule(1, () => {})],
  ['sendUart', 'esp32sim_host_uart', (sim) => sim.sendUart(16, [1], 9600)],
  ['setAnalogVolts', 'esp32sim_host_adc', (sim) => sim.setAnalogVolts(34, 1)],
  ['takeReadPins', 'esp32sim_host_take_read', (sim) => sim.takeReadPins()],
  ['isOpenDrain', 'esp32sim_host_open_drain', (sim) => sim.isOpenDrain(4)],
  ['nanos', 'esp32sim_cycles', (sim) => sim.nanos],
  ['wifiState', 'esp32sim_wifi_state', (sim) => sim.wifiState],
] as [string, string, (sim: Esp32Sim) => unknown][]) {
  test(`${method}에서 wasm이 멈추면 새로 만들라고 알린다`, async () => {
    const [bench, on] = await trapping(name);
    on();
    assert.throws(() => call(bench.sim), (error) => error instanceof Esp32BrokenError && error instanceof WebAssembly.RuntimeError && error.cause instanceof WebAssembly.RuntimeError);
    assertDead(bench);
  });
}

test('실제 Rust panic도 이유를 알리고 객체를 못 쓰게 한다', async () => {
  // isize를 넘는 크기를 달라고 하면 Rust가 panic한다. 다른 시험은 trap을 흉내 낸다.
  const [bench] = await capture(() => Bench.boot(), (w) => ({ esp32sim_host_take_read: () => w.esp32sim_alloc(0x8000_0000) }));
  assert.throws(() => bench.sim.takeReadPins(), WebAssembly.RuntimeError);
  assert.match(bench.logs.at(-1)!, /\[emu\] panic: .*capacity overflow/s);
  assert.throws(() => bench.sim.run(4e6), /panic: .*capacity overflow.*Esp32Sim\.create/s);
  assertDead(bench);
});

test('콜백 안의 setInput에서 wasm이 멈추면 run이 바로 끝난다', async () => {
  for (const swallow of [false, true]) {
    const [bench, on] = await trapping('esp32sim_host_edge');
    let calls = 0;
    bench.start(BLINK);
    bench.parts.onPin = () => {
      calls++;
      on();
      try { bench.sim.setInput(4, true); } catch (error) { if (!swallow) throw error; }
    };
    assert.throws(() => bench.run(1), Esp32BrokenError);
    assert.equal(calls, 1, '못 쓰게 된 뒤에는 콜백을 부르지 않는다');
    assertDead(bench);
  }
});

test('없는 핀과 유한하지 않은 값은 RangeError다', async () => {
  const bench = await Bench.boot();
  const { sim } = bench;
  for (const pin of [99, 40, -1, 1.5, NaN]) {
    assert.throws(() => sim.setInput(pin, true), RangeError);
    assert.throws(() => sim.setAnalogVolts(pin, 1), RangeError);
    assert.throws(() => sim.isOpenDrain(pin), RangeError);
  }
  for (const value of [NaN, Infinity]) {
    assert.throws(() => sim.setDue(value), RangeError);
    assert.throws(() => sim.setAnalogVolts(34, value), RangeError);
  }
  assert.equal(bench.exec(`print(1)`), '1\n');
});

test('powerOn의 옵션이 틀리면 앞 칩이 이어서 돈다', async () => {
  const bench = await Bench.boot();
  bench.exec(`x=7`);
  assert.throws(() => bench.sim.powerOn({ rom }), TypeError);
  assert.throws(() => bench.sim.powerOn({ firmware } as never), TypeError);
  assert.throws(() => bench.sim.powerOn({ rom, flash: new Uint8Array(1) }), RangeError);
  assert.equal(bench.exec(`print(x)`), '7\n');
});

test('SIMD가 없으면 JIT을 끄고 돈다', async () => {
  const validate = WebAssembly.validate;
  WebAssembly.validate = () => false;
  try {
    const jit: number[] = [];
    const [bench, exports] = await capture(() => Bench.create(), (w) => ({ esp32sim_set_jit: (emu: number, on: number) => { jit.push(on); w.esp32sim_set_jit(emu, on); } }));
    const size = exports.__indirect_function_table.length;
    bench.powerOn();
    assert.deepEqual(jit, [0]);
    assert.equal(exports.__indirect_function_table.length, size);
    assert.equal(bench.exec(`print(1)`), '1\n');
  } finally { WebAssembly.validate = validate; }
});

test('30번 다시 켜도 메모리가 늘지 않는다', async () => {
  const [bench, exports] = await capture(() => Bench.create());
  const sizes: number[] = [], tables: number[] = [exports.__indirect_function_table.length];
  for (let i = 0; i < 30; i++) {
    bench.powerOn({ wifi: { ssid: 'net', password: '12345678', nearby: [] } });
    bench.exec(BLINK);
    sizes.push(exports.memory.buffer.byteLength);
    tables.push(exports.__indirect_function_table.length);
  }
  assert.equal(sizes[29], sizes[4], `${sizes}`);
  assert.equal(tables[30], tables[5], `${tables}`);
  assert.ok(tables[1]! > tables[0]!, 'JIT이 돌았다');
  bench.sim.dispose();
  bench.sim.dispose();
  assert.throws(() => bench.sim.powerOn({ rom, firmware }), (error) => !(error instanceof Esp32BrokenError) && /dispose/.test(String(error)));
});

test('create는 같은 모듈로 여러 개를 만든다', async () => {
  const [a, b] = [await Bench.create(), await Bench.create()];
  a.powerOn();
  b.powerOn();
  a.exec(`x=1`);
  assert.throws(() => b.exec(`print(x)`), /NameError/);
  assert.ok(await Esp32Sim.create(wasm, a.parts as never) instanceof Esp32Sim);
});
