#!/usr/bin/env node
// host 보드의 wasm을 시험한다. 먼저 tools/wasm-build-host.sh를 돌린다. 펌웨어와 ROM은 필요 없다.
//   node tools/host-wasm-test.mjs [파일]
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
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

// feature를 끈 빌드. cargo가 소스와 맞춰 두므로 옛 파일과 비교하지 않는다.
let plainModule;
function plain() {
  if (plainModule) return plainModule;
  execFileSync('sh', ['-c', '. ./tools/wasm-rustflags.sh; cargo build --release --target wasm32-unknown-unknown -p esp32sim-wasm'], { cwd: root, stdio: 'inherit', env: { ...process.env, CARGO_TARGET_DIR: join(root, 'target') } });
  return plainModule = new WebAssembly.Module(readFileSync(join(root, 'target/wasm32-unknown-unknown/release/esp32sim_wasm.wasm')));
}

const HOST_IMPORTS = ['host_due', 'host_i2c', 'host_pin', 'host_pixels'];
const HOST_EXPORTS = {
  esp32sim_flash_len: 1, esp32sim_flash_ptr: 1, esp32sim_host_adc: 3, esp32sim_host_edge: 4,
  esp32sim_host_now: 1, esp32sim_host_open_drain: 2, esp32sim_host_port: 1, esp32sim_host_set_due: 2, esp32sim_host_take_read: 1, esp32sim_wifi_state: 1,
};

/** 새 인스턴스. `on`은 `host_*`에 답하고, `calls`에는 부른 순서대로 쌓인다. */
async function start(on = {}) {
  const calls = [];
  const record = (name) => (...args) => { calls.push([name, ...args]); return on[name]?.(...args) ?? 0; };
  const env = Object.fromEntries(imports(hostModule).map((name) => [name, HOST_IMPORTS.includes(name) ? record(name) : () => 0]));
  const w = (await WebAssembly.instantiate(hostModule, { env })).exports;
  const put = (bytes, f) => {
    const p = w.esp32sim_alloc(bytes.length);
    new Uint8Array(w.memory.buffer).set(bytes, p);
    try { return f(p, bytes.length); } finally { w.esp32sim_free(p, bytes.length); }
  };
  const create = (board) => put(new TextEncoder().encode(board), (p, n) => w.esp32sim_new(p, n, 4, 0));
  return { w, calls, put, create };
}

test('host 빌드는 정한 import와 export만 더한다', () => {
  assert.deepEqual(imports(hostModule), [...imports(plain()), ...HOST_IMPORTS].sort());
  assert.deepEqual(exports(hostModule), [...exports(plain()), ...Object.keys(HOST_EXPORTS)].sort());
});

// 패키지로 게시하는 파일이다. panic 위치에 든 소스 경로로 빌드한 사람의 계정 이름이 새면 안 된다.
test('host 빌드에 빌드한 컴퓨터의 폴더 경로가 없다', () => {
  const bytes = readFileSync(file);
  assert.deepEqual([homedir(), root].filter((path) => bytes.includes(path)), []);
  assert.deepEqual(bytes.toString('latin1').match(/\/(?:home|Users|root)\/[\w.-]+/g) ?? [], []);
});

test('feature를 끈 빌드에는 host 함수가 없다', () => {
  assert.deepEqual(imports(plain()).filter((name) => HOST_IMPORTS.includes(name)), []);
  assert.deepEqual(exports(plain()).filter((name) => name in HOST_EXPORTS), []);
});

test('export의 인자 수가 약속과 같다', async () => {
  const { w } = await start();
  for (const [name, count] of Object.entries(HOST_EXPORTS)) assert.equal(w[name].length, count, name);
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

test('잘못된 값과 null과 다른 보드는 아무 일도 하지 않는다', async () => {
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
  for (const [board, flash] of [['esp32', 4 << 20], ['none', 0], ['esp32p4', 0]]) {
    const emu = create(board);
    assert.notEqual(emu, 0, board);
    assert.equal(w.esp32sim_host_port(emu), 0, board);
    assert.equal(w.esp32sim_flash_len(emu), flash, board);
    harmless(emu, 0);
    w.esp32sim_delete(emu);
  }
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
