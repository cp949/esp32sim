/** 짧은 `sleep_ms`의 바쁜 기다림을 건너뛰어도(`esp32/src/fast_wait.rs`) 부품이 보는 것은 같다. */
import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Esp32SimEvents, PadState } from '@cp949/esp32sim';
import { Bench, HIGH, LOW } from './bench.ts';

const US = 1e3, MS = 1e6;

/** 패키지가 내놓지 않는 wasm 함수. 분석기를 붙이면 엔진이 건너뛰기를 끈다. 붙인 것은 결과를 바꾸지 않는다. */
interface Inside {
  readonly emu: number;
  readonly wasm: { esp32sim_observer(emu: number, name: number, length: number, arg: number, argLength: number): number; esp32sim_insns(emu: number): number };
  withBytes(bytes: Uint8Array, use: (ptr: number, length: number) => number): number;
}
const inside = (bench: Bench) => (bench.sim as unknown as { chip: Inside }).chip;

/** `body`를 건너뛰기를 끈 칩과 켠 칩에서 한 번씩 한다. 켠 쪽이 명령을 훨씬 덜 실행했는지도 본다. */
async function both<T>(body: (bench: Bench) => T, parts: (bench: Bench) => Partial<Esp32SimEvents> = () => ({})): Promise<[plain: T, fast: T]> {
  const results: T[] = [], work: number[] = [];
  for (const skip of [false, true]) {
    const bench = await Bench.boot();
    bench.parts = parts(bench);
    const { wasm, emu } = inside(bench);
    if (!skip) assert.equal(inside(bench).withBytes(new TextEncoder().encode('irq-latency'), (ptr, length) => wasm.esp32sim_observer(emu, ptr, length, 0, 0)), 0);
    const [insns, nanos] = [wasm.esp32sim_insns(emu), bench.sim.nanos];
    results.push(body(bench));
    work.push((wasm.esp32sim_insns(emu) - insns) / (bench.sim.nanos - nanos));
  }
  assert.ok(work[1]! < work[0]! / 2, `실행한 명령(1 ns마다): ${work}`);
  return results as [T, T];
}
function near(actual: number, expected: number, within: number, what: string): void {
  assert.ok(Math.abs(actual - expected) <= within, `${what}: ${actual}, 기대 ${expected} ± ${within}`);
}

test('sleep_ms와 sleep_us로 켜고 끄는 핀의 폭과 ticks_us의 차이가 같다', async () => {
  const waits = [1000, 3000, 7000, 10_000, 12_000, 20_000, 400, 1500, 90, 9999];
  const [plain, fast] = await both((bench) => {
    const text = bench.exec(`from machine import Pin\nimport time\np=Pin(5,Pin.OUT,value=0)\nd=[]\nv=1\nfor r in range(3):\n for w in ${JSON.stringify(waits)}:\n  t=time.ticks_us()\n  p.value(v)\n  time.sleep_ms(w//1000) if w%1000==0 else time.sleep_us(w)\n  d.append(time.ticks_diff(time.ticks_us(),t))\n  v^=1\np.value(v)\nprint(d)`);
    return { ticks: JSON.parse(text) as number[], widths: bench.widths(5).slice(-30) };
  });
  assert.equal(plain.widths.length, 30);
  for (const [i, [state, width]] of fast.widths.entries()) {
    const wait = waits[i % 10]!, name = `${i}번째 ${wait} us`;
    assert.equal(state, plain.widths[i]![0]);
    near(width, plain.widths[i]![1], 10 * US, `${name} 폭`);
    near(fast.ticks[i]!, plain.ticks[i]!, 10, `${name} ticks_us`);
    assert.ok(fast.ticks[i]! >= wait - 5 && width >= (wait - 5) * US, `${name} 일찍 끝나지 않는다: ${fast.ticks[i]}`);
  }
});

test('기다리는 중에 온 입력의 IRQ 처리기가 제때 돈다', async () => {
  // GPIO5가 오르면 3.21 ms 뒤 GPIO19를 올린다. 처리기는 GPIO17을 뒤집는다.
  const [plain, fast] = await both((bench) => {
    bench.sim.setInput(19, false);
    const text = bench.exec(`from machine import Pin\nimport time\na=Pin(5,Pin.OUT,value=0)\nb=Pin(17,Pin.OUT,value=0)\nt=[]\ndef f(p):\n b.value(not b.value())\n t.append(time.ticks_diff(time.ticks_us(),s))\nPin(19,Pin.IN).irq(f,Pin.IRQ_RISING)\nfor i in range(6):\n s=time.ticks_us()\n a.value(1)\n time.sleep_ms(8)\n a.value(0)\n time.sleep_ms(2)\nprint(t)`);
    const rises = bench.pins.filter((entry) => entry[0] === 5 && entry[1] === HIGH), answers = bench.pins.filter((entry) => entry[0] === 17).slice(-6);
    return { ticks: JSON.parse(text) as number[], delays: answers.map((entry, i) => entry[2] - rises[i]![2]), widths: bench.widths(5).filter(([state]) => state === HIGH) };
  }, (bench) => ({
    onPin: (pin, state, nanos) => { if (pin === 5 && state === HIGH) bench.sim.setDue(nanos + 3210 * US); if (pin === 5 && state === LOW) bench.sim.setInput(19, false); },
    onDue: () => bench.sim.setInput(19, true),
  }));
  assert.equal(plain.ticks.length, 6);
  assert.equal(fast.ticks.length, 6);
  for (let i = 0; i < 6; i++) {
    near(fast.delays[i]!, plain.delays[i]!, 10 * US, '처리기까지');
    near(fast.ticks[i]!, plain.ticks[i]!, 10, '처리기의 ticks_us');
    near(fast.widths[i]![1], plain.widths[i]![1], 10 * US, '처리기가 끼어든 sleep_ms(8)');
    assert.ok(fast.delays[i]! >= 3210 * US && fast.delays[i]! < 3400 * US, `${fast.delays[i]}`);
  }
});

test('기다림이 끝나기 직전에 온 IRQ의 처리기는 기다림을 늘리지 않는다', async () => {
  // mp_hal_delay_us는 남은 시간이 150 us보다 짧으면 처리기를 부르지 않는다. 처리기는 약 0.8 ms 일한다.
  // 160 us 전에 온 것만 기다림 안에서 돌고, 나머지는 핀을 내린 뒤에 돈다. 루프의 어느 명령에서 건너뛰느냐에 따라 가려지므로 세 번씩 한다.
  const cases = [0, 1, 2].flatMap(() => [['us', 1500, 160], ['us', 1500, 100], ['us', 1500, 20], ['ms', 1, 100]] as const);
  let due = 0;
  const [plain, fast] = await both((bench) => {
    bench.sim.setInput(19, false);
    bench.exec(`from machine import Pin\nimport time\nn=0\na=Pin(5,Pin.OUT,value=0)\ndef f(p):\n global n\n for i in range(300): n+=1\nPin(19,Pin.IN).irq(f,Pin.IRQ_RISING)\ndef us():\n a.value(1)\n time.sleep_us(1500)\n a.value(0)\ndef ms():\n a.value(1)\n time.sleep_ms(1)\n a.value(0)`);
    const widths = cases.map(([unit, time, left]) => {
      due = (unit === 'ms' ? time * 1000 : time) - left;
      // 여기서 print하면 시리얼 송신이 증명을 끊어 결함이 가려진다.
      bench.exec(`${unit}()\ntime.sleep_ms(3)`);
      bench.sim.setInput(19, false);
      return bench.widths(5).filter(([state]) => state === HIGH).at(-1)![1];
    });
    assert.equal(bench.exec('print(n)').trim(), String(300 * cases.length));
    return widths;
  }, (bench) => ({
    onPin: (pin, state, nanos) => { if (pin === 5 && state === HIGH) bench.sim.setDue(nanos + due * US); },
    onDue: () => bench.sim.setInput(19, true),
  }));
  const wrong = cases.flatMap(([unit, time, left], i) => {
    const wait = (unit === 'ms' ? time * 1000 : time) * US, [off, on] = [plain[i]!, fast[i]!];
    assert.ok(left > 150 ? off > wait + 500 * US : Math.abs(off - wait) <= 10 * US, `끈 것의 폭: ${off}`);
    return Math.abs(on - off) <= 10 * US ? [] : [`sleep_${unit}(${time}) ${left} us 전: ${off / US} us가 ${on / US} us로`];
  });
  assert.deepEqual(wrong, []);
});

test('기다리는 동안 PWM 파형과 Timer가 그대로다', async () => {
  const [plain, fast] = await both((bench) => {
    bench.exec(`from machine import Pin,PWM,Timer\nimport time\nq=Pin(17,Pin.OUT,value=0)\nw=PWM(Pin(18),freq=5000,duty_u16=20000)\nk=Timer(0,period=3,mode=Timer.PERIODIC,callback=lambda t:q.value(not q.value()))`);
    bench.pins.length = 0;
    bench.exec(`for i in range(30): time.sleep_ms(5)`);
    return { pwm: bench.widths(18), timer: bench.widths(17) };
  });
  for (const widths of [plain.pwm, fast.pwm]) assert.ok(widths.length > 1480, `${widths.length}`);
  // 폭은 두 값뿐이고 번갈아 온다. 사이클 하나까지 같다.
  const kinds = (widths: [PadState, number][]) => [...new Set(widths.map(([state, width]) => `${state} ${width.toFixed(1)}`))].sort();
  assert.deepEqual(kinds(fast.pwm), kinds(plain.pwm));
  assert.ok(Math.abs(fast.timer.length - plain.timer.length) <= 1 && fast.timer.length >= 48, `${fast.timer.length} ${plain.timer.length}`);
  for (const [, width] of fast.timer) near(width, 3 * MS, 10 * US, 'Timer 간격');
});

test('기다리는 중에 온 시리얼과 RMT 펄스를 잃지 않는다', async () => {
  const [plain, fast] = await both((bench) => {
    const sent: [string, number][] = [];
    bench.parts.onPixels = (pin, bits, nanos) => sent.push([`${pin}:${bits.length}`, nanos]);
    bench.start(`import esp32,time,sys\nfrom machine import Pin\na=Pin(5,Pin.OUT,value=0)\nr=esp32.RMT(0,pin=Pin(23),clock_div=80)\nfor i in range(4):\n a.value(1)\n r.write_pulses((900,300,900,300),1)\n time.sleep_ms(9)\n a.value(0)\n time.sleep_ms(1)\nprint(sys.stdin.read(9))`);
    bench.run(0.02);
    bench.send('abcdefghi');
    bench.until(/\x04>/, 1);
    const rises = bench.pins.filter((entry) => entry[0] === 5 && entry[1] === HIGH);
    return { text: bench.text, sent: sent.map(([what, nanos], i) => [what, nanos - rises[i]![2]] as const) };
  });
  assert.equal(fast.text, plain.text);
  assert.deepEqual(fast.sent.map(([what]) => what), plain.sent.map(([what]) => what));
  for (const [i, [, after]] of fast.sent.entries()) near(after, plain.sent[i]![1], 10 * US, 'RMT가 끝난 때');
});

test('기다림을 낀 I2C의 콜백이 같은 순서와 값으로 온다', async () => {
  // 0x68에 2바이트를 쓰고 3 ms 뒤 3바이트를 읽는다. 읽는 값은 지금까지의 콜백 수라 순서가 바뀌면 값도 바뀐다.
  let calls: (string | number)[][] = [], stops: number[] = [];
  const [plain, fast] = await both((bench) => {
    const text = bench.exec(`from machine import Pin,I2C\nimport time\ni=I2C(0,scl=Pin(22),sda=Pin(21),freq=100000)\nd=[]\nfor k in range(12):\n i.writeto(0x68,bytes((k,k*7)))\n time.sleep_ms(3)\n d.append(list(i.readfrom(0x68,3)))\n time.sleep_us(700)\nprint(d)`);
    return { read: JSON.parse(text) as number[][], calls, stops };
  }, (bench) => {
    [calls, stops] = [[], []];
    return {
      i2cStart: (...start) => { calls.push(['start', ...start.map(Number)]); return start[0] === 0x68; },
      i2cWrite: (byte) => { calls.push(['write', byte]); return true; },
      i2cRead: () => { const value = calls.length & 255; calls.push(['read', value]); return value; },
      i2cStop: () => { calls.push(['stop']); stops.push(bench.sim.nanos); },
    };
  });
  assert.equal(plain.calls.length, 108);
  assert.deepEqual(plain.calls.slice(0, 9).map(([what]) => what), ['start', 'write', 'write', 'stop', 'start', 'read', 'read', 'read', 'stop']);
  assert.deepEqual(fast.calls, plain.calls);
  assert.deepEqual(fast.read, plain.read);
  // 기다림마다 폴링 한 바퀴쯤 달라지고 그 차이가 쌓인다. 정지는 24번이고 사이의 기다림은 23번이다.
  for (const [i, at] of fast.stops.entries()) near(at - fast.stops[0]!, plain.stops[i]! - plain.stops[0]!, (1 + i) * 4 * US, `${i}번째 정지`);
});
