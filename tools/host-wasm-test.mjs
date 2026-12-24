#!/usr/bin/env node
// host 보드의 wasm을 시험한다. 먼저 tools/wasm-build-host.sh를 돌린다. 펌웨어와 ROM은 필요 없다.
//   node tools/host-wasm-test.mjs [파일]
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const file = process.argv[2] ?? join(root, 'npm/dist/esp32sim.wasm');
if (!existsSync(file)) { console.error(`${file}이 없습니다. 먼저 실행하세요: sh tools/wasm-build-host.sh`); process.exit(1); }
const hostModule = await WebAssembly.compile(readFileSync(file));
const names = (list) => list.map((entry) => entry.name).sort();
const imports = (module) => names(WebAssembly.Module.imports(module));
const exports = (module) => names(WebAssembly.Module.exports(module));

const HOST_IMPORTS = ['host_dac', 'host_due', 'host_i2c', 'host_pin', 'host_pixels', 'host_spi', 'host_uart'];
const IMPORTS = [...HOST_IMPORTS, 'host_jit_compile', 'host_jit_release', 'host_log'];
/** 함수와 인자 수. `npm/src/Esp32Sim.ts`의 `Exports`와 시험이 쓰는 `_insns`, `_observer`다. */
const EXPORTS = {
  esp32sim_alloc: 1, esp32sim_free: 2, esp32sim_new: 4, esp32sim_delete: 1, esp32sim_load: 4, esp32sim_load_at: 4, esp32sim_set_jit: 2,
  esp32sim_wifi: 3, esp32sim_wifi_nearby: 3, esp32sim_wifi_state: 1,
  esp32sim_nat_relay: 2, esp32sim_nat_take: 1, esp32sim_nat_ptr: 1, esp32sim_nat_event: 6,
  esp32sim_boot: 2, esp32sim_run: 3, esp32sim_cycles: 1, esp32sim_insns: 1, esp32sim_observer: 5,
  esp32sim_out_take: 1, esp32sim_out_kind: 2, esp32sim_out_ptr: 2, esp32sim_out_len: 2, esp32sim_in_text: 3,
  esp32sim_flash_len: 1, esp32sim_flash_ptr: 1, esp32sim_host_adc: 3, esp32sim_host_edge: 4,
  esp32sim_host_now: 1, esp32sim_host_open_drain: 2, esp32sim_host_pin_function: 2, esp32sim_host_port: 1, esp32sim_host_set_due: 2, esp32sim_host_take_read: 1, esp32sim_host_uart: 5,
};
/** 링커가 내놓는 것. 표는 `npm/src/jit.ts`가 늘린다. */
const LINKER_EXPORTS = ['__indirect_function_table', 'memory'];

/** 새 인스턴스. `on`은 `host_*`에 답하고, `calls`에는 부른 순서대로 쌓인다. */
async function start(on = {}) {
  const calls = [], logs = [];
  const record = (name) => (...args) => { calls.push([name, ...args]); return on[name]?.(...args) ?? 0; };
  const env = Object.fromEntries(imports(hostModule).map((name) => [name, HOST_IMPORTS.includes(name) ? record(name) : () => 0]));
  env.host_log = (p, n) => { logs.push(new TextDecoder().decode(new Uint8Array(w.memory.buffer, p, n))); };
  const w = (await WebAssembly.instantiate(hostModule, { env })).exports;
  const put = (bytes, f) => {
    const p = w.esp32sim_alloc(bytes.length);
    new Uint8Array(w.memory.buffer).set(bytes, p);
    try { return f(p, bytes.length); } finally { w.esp32sim_free(p, bytes.length); }
  };
  const create = (board) => put(new TextEncoder().encode(board), (p, n) => w.esp32sim_new(p, n, 4, 0));
  return { w, calls, logs, put, create };
}

test('정한 import와 export만 있다', () => {
  assert.deepEqual(imports(hostModule), [...IMPORTS].sort());
  assert.deepEqual(exports(hostModule), [...LINKER_EXPORTS, ...Object.keys(EXPORTS)].sort());
});

// 패키지로 게시하는 파일이다. panic 위치에 든 소스 경로로 빌드한 사람의 계정 이름이 새면 안 된다.
test('host 빌드에 빌드한 컴퓨터의 폴더 경로가 없다', () => {
  const bytes = readFileSync(file);
  assert.deepEqual([homedir(), root].filter((path) => bytes.includes(path)), []);
  assert.deepEqual(bytes.toString('latin1').match(/\/(?:home|Users|root)\/[\w.-]+/g) ?? [], []);
});

test('export의 인자 수가 약속과 같다', async () => {
  const { w } = await start();
  for (const [name, count] of Object.entries(EXPORTS)) assert.equal(w[name].length, count, name);
});

// 표를 늘리지 못하면 JIT이 오류 없이 해석기로 돌아간다.
test('JIT이 함수를 꽂을 표를 늘릴 수 있다', async () => {
  const { w } = await start();
  const size = w.__indirect_function_table.length;
  assert.equal(w.__indirect_function_table.grow(1), size);
});

test('콜백 안에서 HostPort 함수를 불러도 된다', async () => {
  let port = 0;
  const dues = [];
  const { w, create } = await start({
    host_due(cycle) {
      dues.push(cycle);
      assert.equal(w.esp32sim_host_now(port), cycle);
      w.esp32sim_host_edge(port, cycle + 100, 18, 1);
      w.esp32sim_host_take_read(port);
      assert.equal(w.esp32sim_host_open_drain(port, 18), 0);
      if (dues.length < 3) w.esp32sim_host_set_due(port, cycle + 10_000);
    },
  });
  const emu = create('host');
  port = w.esp32sim_host_port(emu);
  assert.notEqual(port, 0);
  w.esp32sim_host_set_due(port, 10_000);
  w.esp32sim_boot(emu, 0);
  w.esp32sim_run(emu, 50_000, 0);
  assert.equal(dues.length, 3);
  // 부팅 때 CPU는 40 MHz라 명령 256개를 한 번에 도는 동안 버스는 1536 사이클 간다. 그만큼 늦을 수 있다.
  dues.forEach((cycle, i) => { const late = cycle - (i ? dues[i - 1] : 0) - 10_000; assert.ok(late >= 0 && late <= 1536, `${i}번째 예약이 ${late} 사이클 늦다`); });
  w.esp32sim_host_set_due(port, w.esp32sim_cycles(emu) + 1000);
  w.esp32sim_host_set_due(port, Infinity);
  w.esp32sim_run(emu, 10_000, 0);
  assert.equal(dues.length, 3, '유한하지 않은 시각은 예약을 지운다');
  w.esp32sim_delete(emu);
});

test('잘못된 값과 null은 아무 일도 하지 않는다', async () => {
  const { w, create } = await start();
  const harmless = (emu, port) => {
    for (const pin of [40, 255, 256, 274, -1]) { w.esp32sim_host_edge(port, 0, pin, 1); w.esp32sim_host_adc(emu, pin, 1); assert.equal(w.esp32sim_host_open_drain(port, pin), 0); }
    assert.equal(w.esp32sim_host_open_drain(port, 18), 0);
    for (const value of [NaN, Infinity, -Infinity, -1]) { w.esp32sim_host_edge(port, value, 18, 1); w.esp32sim_host_adc(emu, 34, value); w.esp32sim_host_set_due(port, value); }
    w.esp32sim_host_set_due(port, NaN);
    assert.equal(w.esp32sim_host_take_read(port), 0);
    assert.equal(w.esp32sim_host_now(port), 0);
    assert.equal(w.esp32sim_wifi_state(emu), 0);
  };
  harmless(0, 0);
  assert.deepEqual([w.esp32sim_host_port(0), w.esp32sim_flash_ptr(0), w.esp32sim_flash_len(0)], [0, 0, 0]);
  const emu = create('host');
  harmless(emu, w.esp32sim_host_port(emu));
  w.esp32sim_boot(emu, 0);
  w.esp32sim_run(emu, 10_000, 0);
  w.esp32sim_delete(emu);
});

test('flash 전체를 읽는다', async () => {
  const { w, put, create } = await start();
  const emu = create('host');
  put([1, 2, 3], (p, n) => assert.equal(w.esp32sim_load_at(emu, 0x1000, p, n), 0));
  const flash = new Uint8Array(w.memory.buffer, w.esp32sim_flash_ptr(emu), w.esp32sim_flash_len(emu));
  assert.equal(flash.length, 4 << 20);
  assert.deepEqual([...flash.subarray(0xfff, 0x1004)], [0xff, 1, 2, 3, 0xff]);
  w.esp32sim_delete(emu);
});

test('다른 보드와 크기는 만들지 않는다', async () => {
  const { w, put } = await start();
  const create = (board, flash, psram) => put(new TextEncoder().encode(board), (p, n) => w.esp32sim_new(p, n, flash, psram));
  for (const board of ['', 'esp32', 'none', 'esp32s3', 'HOST']) assert.equal(create(board, 4, 0), 0, board);
  for (const [flash, psram] of [[33, 0], [2 ** 32 - 1, 0], [4, 1], [4, 8]]) assert.equal(create('host', flash, psram), 0, `${flash}, ${psram}`);
  for (const [flash, psram] of [[1, 0], [4, 4]]) {
    const emu = create('host', flash, psram);
    assert.notEqual(emu, 0);
    assert.equal(w.esp32sim_flash_len(emu), flash << 20);
    w.esp32sim_delete(emu);
  }
});

test('켜기 전에 돌리면 9다', async () => {
  const { w, create } = await start();
  const emu = create('host');
  assert.equal(w.esp32sim_run(emu, 1000, 0), 9);
  assert.equal(w.esp32sim_cycles(emu), 0);
  w.esp32sim_delete(emu);
});

// 패키지는 0이 아닌 답을 받으면 마지막 로그를 오류의 이유로 던진다.
test('거절하면 1과 이유를 준다', async () => {
  const { w, logs, put, create } = await start();
  const emu = create('host');
  const text = (f, value) => put(typeof value === 'string' ? new TextEncoder().encode(value) : value, (p, n) => f(emu, p, n));
  const refused = (reason, call) => { logs.length = 0; assert.equal(call(), 1, `${reason}`); assert.match(logs.at(-1) ?? '', reason); };
  refused(/^\[emu\] load kind 0: /, () => put([1, 2, 3, 4], (p, n) => w.esp32sim_load(emu, 0, p, n)));
  refused(/^\[emu\] load kind 99: /, () => put([0], (p, n) => w.esp32sim_load(emu, 99, p, n)));
  refused(/^\[emu\] flash 0x3fffff: /, () => put([1, 2], (p, n) => w.esp32sim_load_at(emu, 0x3fffff, p, n)));
  refused(/^\[emu\] wifi nearby: /, () => text(w.esp32sim_wifi_nearby, 'ssid=a'));
  refused(/^\[emu\] nat relay: /, () => w.esp32sim_nat_relay(emu, 1));
  assert.equal(text(w.esp32sim_wifi, 'ssid=a\nssid=b,psk=12345678'), 0);
  assert.equal(text(w.esp32sim_wifi_nearby, 'ssid=c,chan=1'), 0);
  assert.equal(w.esp32sim_nat_relay(emu, 7), 0);
  for (const spec of [[0xff], 'chan=99', 'ssid=a\nssid=a']) refused(/^\[emu\] wifi: /, () => text(w.esp32sim_wifi, spec));
  for (const spec of [[0xff], 'ssid=c,chan=99']) refused(/^\[emu\] wifi nearby: /, () => text(w.esp32sim_wifi_nearby, spec));
  assert.equal(text((...args) => w.esp32sim_observer(...args, 0, 0), 'coverage'), 1);
  refused(/^\[emu\] boot: /, () => w.esp32sim_boot(emu, 1));
  assert.equal(w.esp32sim_run(emu, 1000, 0), 9, '켜기에 실패하면 켜지지 않은 채다');
  assert.deepEqual([w.esp32sim_out_kind(emu, 0), w.esp32sim_out_ptr(emu, 0), w.esp32sim_out_len(emu, 0)], [0, 0, 0]);
  w.esp32sim_delete(emu);
});
