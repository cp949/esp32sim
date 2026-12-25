/** wasm과 주고받는 값, trap, 안전 규칙. export를 가짜로 바꾸므로 펌웨어가 필요 없다. 이름만 실제 wasm에서 읽는다. */
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { Chip, Esp32BrokenError, wifiConfig, type ChipEvents } from '../dist/chip.js';

const file = new URL('../dist/esp32sim.wasm', import.meta.url);
if (!existsSync(file)) throw new Error('npm/dist/esp32sim.wasm이 없습니다. 저장소 루트에서 먼저 실행하세요: sh tools/wasm-build-host.sh');
const NAMES = WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(file))).filter(({ kind }) => kind === 'function').map(({ name }) => name);

const EMU = 1000, PORT = 2000;
const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

type Call = [name: string, ...args: any[]];
/** 가짜 wasm에 이은 `Chip`. `on`은 export를 바꾸고, `events`는 콜백을 바꾼다. 둘 다 부른 순서대로 `calls`에 쌓인다. */
async function make(on: Record<string, (...args: number[]) => unknown> = {}, events: Partial<ChipEvents> = {}) {
  const calls: Call[] = [], memory = new WebAssembly.Memory({ initial: 1 });
  let heap = 16;
  const base: Record<string, (...args: number[]) => unknown> = {
    esp32sim_alloc: (length) => { const at = heap; heap += length!; return at; },
    esp32sim_new: () => EMU,
    esp32sim_host_port: () => PORT,
    esp32sim_host_now: () => 77,
  };
  const exports: Record<string, unknown> = { memory, __indirect_function_table: new WebAssembly.Table({ initial: 1, element: 'anyfunc' }) };
  for (const name of NAMES) exports[name] = (...args: number[]) => { calls.push([name, ...args]); return (on[name] ?? base[name])?.(...args) ?? 0; };
  const record = (name: keyof ChipEvents, answer?: unknown) => (...args: any[]) => { calls.push([name, ...args]); return (events[name] as any)?.(...args) ?? answer; };
  let env!: Record<string, (...args: number[]) => any>;
  const chip = await Chip.open(async (imports) => { env = imports as never; return exports as never; }, {
    pin: record('pin'), pixels: record('pixels'), due: record('due'), i2cStart: record('i2cStart', true), i2cWrite: record('i2cWrite', true), i2cRead: record('i2cRead', 7),
    i2cStop: record('i2cStop'), spi: record('spi'), uart: record('uart'), dac: record('dac'), log: record('log'), broken: record('broken'),
  });
  const put = (bytes: ArrayLike<number>) => { const at = heap; heap += bytes.length; new Uint8Array(memory.buffer).set(bytes, at); return at; };
  const read = (at: number, length: number) => new Uint8Array(memory.buffer, at, length).slice();
  const last = (name: string) => calls.filter(([called]) => called === name).at(-1)?.slice(1);
  return { chip, env, calls, memory, put, read, last };
}
const image = Uint8Array.of(1, 2, 3);
const options = { rom: image, image, at: 0x1000, wifi: wifiConfig({ ssid: 'net', password: 'secret', nearby: [{ ssid: 'a', channel: 1 }, { ssid: 'b', channel: 11 }] }) };

/** `Chip`의 모든 함수. */
const METHODS: Record<string, (chip: Chip) => unknown> = {
  powerOn: (chip) => chip.powerOn(options), powerOff: (chip) => chip.powerOff(), run: (chip) => chip.run(1), cycles: (chip) => chip.cycles(),
  setInput: (chip) => chip.setInput(5, 4, true), setDue: (chip) => chip.setDue(5), takeReadPins: (chip) => chip.takeReadPins(), isOpenDrain: (chip) => chip.isOpenDrain(4),
  sendUart: (chip) => chip.sendUart(16, Uint8Array.of(1), 9600), setAnalogVolts: (chip) => chip.setAnalogVolts(34, 1), pinFunction: (chip) => chip.pinFunction(4),
  copyFlash: (chip) => chip.copyFlash(), wifiState: (chip) => chip.wifiState(), natTake: (chip) => chip.natTake(), natEvent: (chip) => chip.natEvent(1, 1, 0),
  writeSerial: (chip) => chip.writeSerial(image), readSerial: (chip) => chip.readSerial(),
};
/** 콜백 안에서도 부르는 함수. `HostPort`만 만진다. */
const REENTRANT = ['setInput', 'setDue', 'takeReadPins', 'isOpenDrain', 'sendUart'];

test('어느 export에서 trap이 나든 그 뒤로 칩을 쓸 수 없다', async () => {
  const messages = { esp32sim_out_take: () => 1, esp32sim_out_kind: () => 1, esp32sim_out_ptr: () => 0, esp32sim_out_len: () => 0 };
  // Chip이 쓰지 않는 둘과, 콜백에서만 부르는 하나를 뺀다.
  for (const name of NAMES.filter((name) => !['esp32sim_insns', 'esp32sim_observer', 'esp32sim_host_now'].includes(name))) {
    let trap = false;
    const { chip, calls } = await make({ ...messages, [name]: (...args) => {
      if (trap) throw new WebAssembly.RuntimeError('unreachable');
      return { esp32sim_new: EMU, esp32sim_host_port: PORT, esp32sim_alloc: 16, esp32sim_out_take: 1, esp32sim_out_kind: 1 }[name] ?? 0;
    } });
    chip.powerOn(options);
    trap = true;
    let failed: unknown;
    for (const call of Object.values(METHODS)) {
      try { call(chip); } catch (error) { if (error instanceof SyntaxError) continue; failed = error; break; }
    }
    assert.ok(failed instanceof Esp32BrokenError && failed.cause instanceof WebAssembly.RuntimeError && /Esp32Sim\.create/.test(failed.message), `${name}: ${failed}`);
    assert.equal(chip.trap, failed, name);
    assert.equal(chip.on, false, name);
    assert.equal(calls.filter(([called]) => called === 'broken').length, 1, name);
    const before = calls.length;
    for (const [method, call] of Object.entries(METHODS)) if (method !== 'powerOff') assert.throws(() => call(chip), Esp32BrokenError, `${name} 뒤의 ${method}`);
    chip.powerOff();
    assert.equal(calls.length, before, `${name} 뒤에는 wasm을 부르지 않는다`);
  }
});

test('wasm이 도는 중에는 Emu를 만지는 함수를 막고 HostPort만 만지는 함수는 된다', async () => {
  const allowed: string[] = [];
  let inside = false;
  const { chip, env, calls } = await make({ esp32sim_run: () => { inside = true; env.host_due!(5); inside = false; return 0; } }, { due: () => {
    for (const [name, call] of Object.entries(METHODS)) {
      const before = calls.length;
      try { call(chip); allowed.push(name); } catch (error) {
        assert.match(String(error), /도는 중/, name);
        assert.deepEqual(calls.slice(before).filter(([called]) => !/_(alloc|free)$/.test(called)), [], `${name}은 wasm에 닿지 않는다`);
      }
    }
  } });
  chip.powerOn(options);
  chip.run(1);
  assert.equal(inside, false);
  assert.deepEqual(allowed.sort(), [...REENTRANT].sort());
  assert.equal(chip.on, true, '막힌 호출은 칩을 망가뜨리거나 끄지 않는다');
  chip.cycles();
});

test('이어지지 않은 핀, 모르는 속도, 꺼진 DAC는 null이고 GPIO 39까지 푼다', async () => {
  const { chip, env, put, last } = await make({ esp32sim_host_take_read: () => 2 ** 39 + 2 ** 32 + 1, esp32sim_host_pin_function: () => 2, esp32sim_wifi_state: () => 3 });
  chip.powerOn(options);
  assert.deepEqual(chip.takeReadPins(), new Set([0, 32, 39]));
  assert.deepEqual([chip.pinFunction(2), chip.wifiState()], ['pwm', 'connected']);
  assert.equal(env.host_i2c!(0, 8, 1, 21, -1), 1);
  assert.deepEqual(last('i2cStart'), [77, 8, true, 21, null]);
  assert.equal(env.host_i2c!(1, 8, 9, -1, -1), 1);
  assert.deepEqual(last('i2cWrite'), [77, 9]);
  assert.equal(env.host_i2c!(2, 8, 0, -1, -1), 7);
  assert.equal(env.host_i2c!(3, 8, 0, -1, -1), 0);
  assert.deepEqual(last('i2cStop'), [77]);
  env.host_uart!(5, 2 ** 33, 0, 65);
  assert.deepEqual(last('uart'), [5, new Set([33]), 65, null]);
  env.host_uart!(5, 2 ** 17, 9600, 65);
  assert.deepEqual(last('uart'), [5, new Set([17]), 65, 9600]);
  env.host_dac!(5, 25, 1650);
  assert.deepEqual(last('dac'), [5, 25, 1.65]);
  env.host_dac!(5, 25, -1);
  assert.deepEqual(last('dac'), [5, 25, null]);
  env.host_pixels!(5, 23, put([1, 0, 1]), 3);
  assert.deepEqual(last('pixels'), [5, 23, Uint8Array.of(1, 0, 1)]);
});

test('SPI의 답은 받을 자리까지만 쓰고, 콜백 안에서 메모리가 늘어도 닿는다', async () => {
  let answer: Uint8Array | undefined;
  const { chip, env, memory, put, read, last } = await make({}, { spi: () => { memory.grow(1); return answer; } });
  chip.powerOn(options);
  const tx = put([1, 2]), rx = put([0xff, 0xff, 0xff, 0xee]);
  env.host_spi!(18, 23, -1, 2 ** 5, tx, 2, rx, 3);
  assert.deepEqual(last('spi'), [77, { sclk: 18, mosi: 23, miso: null, low: new Set([5]) }, Uint8Array.of(1, 2), 3]);
  assert.deepEqual(read(rx, 4), Uint8Array.of(0xff, 0xff, 0xff, 0xee), '답하지 않으면 0xff다');
  answer = Uint8Array.of(9);
  env.host_spi!(18, 23, 19, 0, tx, 2, rx, 3);
  assert.deepEqual(read(rx, 4), Uint8Array.of(9, 0xff, 0xff, 0xee));
  answer = Uint8Array.of(4, 5, 6, 7, 8);
  env.host_spi!(18, 23, 19, 0, tx, 2, rx, 3);
  assert.deepEqual(read(rx, 4), Uint8Array.of(4, 5, 6, 0xee));
});

test('켜는 동안 온 핀 상태는 다 켠 뒤 0초로 알린다', async () => {
  const { chip, env, calls } = await make({ esp32sim_new: () => { env.host_pin!(0, 5, 3); return EMU; }, esp32sim_boot: () => { env.host_pin!(9, 6, 3); return 0; } });
  chip.powerOn(options);
  assert.deepEqual(calls.slice(-3).map(([name, ...args]) => name === 'pin' ? args : name), ['esp32sim_boot', [0, 5, 3], [0, 6, 3]]);
  env.host_pin!(12, 5, 1);
  assert.deepEqual(calls.at(-1), ['pin', 12, 5, 1]);
});

test('Wi-Fi 설정을 한 줄에 공유기 하나로 넘긴다', async () => {
  const seen: string[] = [];
  const { chip, read } = await make({ esp32sim_wifi: (_emu, at, length) => { seen.push(text(read(at!, length!))); }, esp32sim_wifi_nearby: (_emu, at, length) => { seen.push(text(read(at!, length!))); } });
  chip.powerOn(options);
  assert.deepEqual(seen, ['ssid=net,psk=secret,chan=6', 'ssid=a,chan=1\nssid=b,chan=11']);
  seen.length = 0;
  chip.powerOn({ ...options, wifi: wifiConfig({ ssid: 'open', password: '', nearby: [] }) });
  assert.deepEqual(seen, ['ssid=open,chan=6', '']);
  for (const ssid of ['a,b', 'a\nb', 'a\rb']) assert.throws(() => wifiConfig({ ssid, password: '', nearby: [] }), RangeError);
});

test('시리얼은 바이트 그대로 오가고 UART0의 출력만 읽는다', async () => {
  const sent: string[] = [];
  const out: [kind: number, message: string][] = [
    [1, JSON.stringify({ t: 'serial', src: 'uart0', data: '가' })], [2, 'JSON이 아니다'], [1, JSON.stringify({ t: 'serial', src: 'uart1', data: 'x' })],
    [1, JSON.stringify({ t: 'board' })], [1, JSON.stringify({ t: 'serial', src: 'uart0', hex: '00ff0a' })],
  ];
  const { chip, put, read } = await make({
    esp32sim_in_text: (_emu, at, length) => { sent.push(text(read(at!, length!))); },
    esp32sim_out_take: () => out.length, esp32sim_out_kind: (_emu, i) => out[i!]![0],
    esp32sim_out_ptr: (_emu, i) => put(new TextEncoder().encode(out[i!]![1])), esp32sim_out_len: (_emu, i) => new TextEncoder().encode(out[i!]![1]).length,
  });
  chip.powerOn(options);
  chip.writeSerial(Uint8Array.of(0, 10, 255));
  assert.deepEqual(sent.map((message) => JSON.parse(message)), [{ t: 'bytes', src: 'uart0', hex: '000aff' }]);
  assert.deepEqual(chip.readSerial(), [new TextEncoder().encode('가'), Uint8Array.of(0, 255, 10)]);
});
