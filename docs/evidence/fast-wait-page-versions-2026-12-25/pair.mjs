// 두 wasm의 CPU 시간을 번갈아 견준다. 저장소 루트에서 먼저 `npm run build --prefix npm`을 돌린다.
//   node pair.mjs <저장소 루트> <전.wasm> <후.wasm> <sleep1|sleep5|us700|wifi1>
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
const [root, a, b, name] = process.argv.slice(2), R = resolve(root) + '/';
const { Esp32Sim } = await import(R + 'npm/dist/index.js');
const rom = new Uint8Array(readFileSync(R + 'web/wasm/fw/esp32_rev300_rom.elf')), firmware = new Uint8Array(readFileSync(R + 'web/wasm/fw/ESP32_GENERIC-20260824-v1.29.0.bin'));
const WIFI = `import network\nw=network.WLAN()\nw.active(True)\nw.connect('net')\nwhile not w.isconnected():\n time.sleep_ms(20)\n`;
const CASES = {
  sleep1: ['', 'while True: time.sleep_ms(1)'], sleep5: ['', 'while True: time.sleep_ms(5)'], us700: ['', 'while True: time.sleep_us(700)'],
  wifi1: [WIFI, 'while True: time.sleep_ms(1)'],
};
const [setup, loop] = CASES[name];
const mods = await Promise.all([a, b].map((f) => WebAssembly.compile(readFileSync(f))));
async function boot(mod) {
  let text = ''; const no = () => {};
  const sim = await Esp32Sim.create(mod, { onPin: no, onPixels: no, onDue: no, i2cStart: () => false, i2cWrite: () => false, i2cRead: () => 255, i2cStop: no, onSerial: (t) => { text += t; }, onLog: no });
  sim.powerOn({ rom, firmware, ...(setup && { wifi: { ssid: 'net', password: '', nearby: [] } }) });
  const until = (s) => { for (let i = 0; i < 3000 && !text.includes(s); i++) sim.run(4e6); if (!text.includes(s)) throw new Error(name + ': ' + text.slice(-300)); };
  until('>>> '); text = '';
  sim.sendSerial([1, ...new TextEncoder().encode(`import time\n${setup}print('REA'+'DY')\n${loop}\n`), 4]);
  until('READY');
  for (let i = 0; i < 250; i++) sim.run(4e6);
  return sim;
}
const seg = (sim) => { const c0 = process.cpuUsage(); for (let i = 0; i < 125; i++) sim.run(4e6); const c = process.cpuUsage(c0); return c.user + c.system; };
// 0 바꾸기 전, 1 바꾼 뒤, 2 바꾸기 전(A/A)
const sims = [await boot(mods[0]), await boot(mods[1]), await boot(mods[0])], total = [0, 0, 0], ab = [], aa = [];
for (let k = 0; k < 50; k++) {
  const t = [0, 0, 0];
  for (const i of [[0, 1, 2], [2, 1, 0], [1, 0, 2], [1, 2, 0], [0, 2, 1], [2, 0, 1]][k % 6]) { t[i] = seg(sims[i]); total[i] += t[i]; }
  ab.push(2 * t[1] / (t[0] + t[2])); aa.push(t[2] / t[0]);
}
const q = (v, p) => [...v].sort((x, y) => x - y)[Math.floor(v.length * p)], pc = (x) => ((x - 1) * 100).toFixed(1) + '%';
const f = (v) => `중앙 ${pc(q(v, .5))} (사분위 ${pc(q(v, .25))}~${pc(q(v, .75))})`;
console.log(name.padEnd(7), '전후', f(ab), '| A/A', f(aa), '| 합계 비', pc(2 * total[1] / (total[0] + total[2])), '| 1초당', (total[0] / 25e6).toFixed(3) + '초');
