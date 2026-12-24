#!/usr/bin/env node
// npm/dist의 패키지가 지원하는 가장 낮은 브라우저(Chromium 84)에서 열리는지 본다: wasm 컴파일, Web Worker의 ES 모듈, 새 칩 만들기.
// 최신 Node와 브라우저는 새 wasm 기능을 모두 받아들이므로 tools/host-wasm-test.mjs로는 알 수 없다. ROM과 펌웨어는 필요 없다.
//   ESP32SIM_CHROME84=<Chromium 84의 실행 파일> node tools/host-wasm-chrome-test.mjs [파일]
// Chromium 84.0.4147은 https://commondatastorage.googleapis.com/chromium-browser-snapshots/Linux_x64/768968/chrome-linux.zip 이다.
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const MAJOR = 84;
const dist = fileURLToPath(new URL('../npm/dist/', import.meta.url));
const wasm = process.argv[2] ?? join(dist, 'esp32sim.wasm');
const chrome = process.env.ESP32SIM_CHROME84;
const fail = (message) => { console.error(message); process.exit(1); };
if (!chrome) fail(`ESP32SIM_CHROME84가 없습니다. Chromium ${MAJOR}의 실행 파일 경로를 넣으세요. 받는 곳은 이 파일의 머리에 있습니다.`);
if (!existsSync(chrome)) fail(`ESP32SIM_CHROME84의 파일이 없습니다: ${chrome}`);
for (const file of [wasm, join(dist, 'index.js')]) if (!existsSync(file)) fail(`${file}이 없습니다. 먼저 실행하세요: sh tools/wasm-build-host.sh && npm run build --prefix npm`);

// 빈 ROM을 거절하는 오류가 오면 wasm의 코드가 실제로 돈 것이다.
const WORKER = `
import { Esp32Sim } from '/index.js';
(async () => {
  const module = await WebAssembly.compile(await (await fetch('/esp32sim.wasm')).arrayBuffer());
  const none = () => 0;
  const sim = await Esp32Sim.create(module, { onPin: none, onPixels: none, onDue: none, i2cStart: none, i2cWrite: none, i2cRead: none, i2cStop: none, onSerial: none, onLog: none });
  let refused = '';
  try { sim.powerOn({ rom: new Uint8Array(4), firmware: new Uint8Array(4) }); } catch (error) { refused = error.message; }
  if (!refused.startsWith('ESP32를 켜지 못했습니다')) throw new Error('빈 ROM의 답이 다르다: ' + refused);
  postMessage('');
})().catch((error) => postMessage(String(error)));
`;
const PAGE = `<!doctype html><script>
const done = (error) => fetch('/done', { method: 'POST', body: JSON.stringify({ error, agent: navigator.userAgent }) });
const worker = new Worker('/worker.js', { type: 'module' });
worker.onmessage = (event) => done(event.data);
worker.onerror = (event) => done('워커를 읽지 못했다: ' + event.message);
</script>`;

const profile = mkdtempSync(join(tmpdir(), 'esp32sim-chrome-'));
let browser;
try {
  const { error, agent } = await new Promise((resolve, reject) => {
    const files = { '/': ['text/html; charset=utf-8', PAGE], '/worker.js': ['text/javascript', WORKER], '/esp32sim.wasm': ['application/wasm', readFileSync(wasm)] };
    for (const name of readdirSync(dist).filter((file) => file.endsWith('.js'))) files[`/${name}`] = ['text/javascript', readFileSync(join(dist, name))];
    const server = createServer((request, response) => {
      if (request.url === '/done') {
        let body = '';
        request.on('data', (chunk) => { body += chunk; }).on('end', () => { response.end(); resolve(JSON.parse(body)); });
        return;
      }
      const [type, body] = files[request.url] ?? [];
      response.writeHead(type ? 200 : 404, { 'content-type': type ?? 'text/plain' }).end(body);
    }).listen(0, '127.0.0.1', () => {
      let log = '';
      browser = spawn(chrome, ['--headless', '--no-sandbox', '--disable-gpu', '--remote-debugging-port=0', `--user-data-dir=${profile}`, `http://127.0.0.1:${server.address().port}/`]);
      browser.stderr.on('data', (chunk) => { log += chunk; });
      browser.on('error', reject).on('exit', (code) => reject(new Error(`브라우저가 먼저 끝났습니다(${code}): ${log.slice(-2000)}`)));
      setTimeout(() => reject(new Error(`60초 안에 답이 없습니다: ${log.slice(-2000)}`)), 60_000).unref();
    });
    server.unref();
  });
  const major = Number(/Chrome\/(\d+)/.exec(agent)?.[1]);
  // 새 브라우저로 통과하면 이 시험의 뜻이 없다.
  if (major !== MAJOR) throw new Error(`Chromium ${MAJOR}가 아닙니다: ${agent}`);
  if (error) throw new Error(`Chromium ${MAJOR}에서 열리지 않습니다: ${error}`);
  console.log(`Chromium ${MAJOR}에서 wasm 컴파일, 워커의 모듈 불러오기, Esp32Sim 만들기를 확인했습니다.`);
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
} finally {
  if (browser?.exitCode === null) { browser.removeAllListeners('exit'); await new Promise((resolve) => { browser.on('exit', resolve); browser.kill('SIGKILL'); }); }
  rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
}
