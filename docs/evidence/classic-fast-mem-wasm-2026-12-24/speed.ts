import { readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { Esp32Sim } from '@cp949/esp32sim';
const [file, name, secs] = process.argv.slice(2) as [string, string, string];
const programs: Record<string, string> = {
  int: 'x=1\nwhile True:\n for i in range(1000): x=(x*31+i)&0xffff',
  float: 'import math\nx=0.5\nwhile True:\n for i in range(200): x=math.sin(x)*1.7+0.1/(1.0+x*x)',
  str: 'while True:\n s=",".join(str(i) for i in range(50))\n d={}\n for w in s.split(","): d[w]=len(w)\n t="%s:%d"%(s[:9],len(d))',
  neo: 'import neopixel,machine\nn=neopixel.NeoPixel(machine.Pin(13),16)\nj=0\nwhile True:\n for i in range(16):\n  h=(i*16+j)&255\n  n[i]=(h*(255-h)>>8,h,255-h)\n n.write()\n j+=1',
  // 대부분 쉬는 프로그램. fast_wait가 그대로 듣는지 본다
  blink: 'import machine,time\np=machine.Pin(2,machine.Pin.OUT)\nwhile True:\n p.value(not p.value())\n time.sleep_ms(5)',
};
const repo = new URL('../../', import.meta.url);
const module = await WebAssembly.compile(readFileSync(file));
let text = ''; const log = createHash('sha256');
const none = () => 0;
const sim = await Esp32Sim.create(module, { onPin: (...a) => { log.update(a.join()); }, onPixels: (p, bits, t) => { log.update(`${p}${bits}${t}`); }, onDue: none, i2cStart: () => false, i2cWrite: () => false, i2cRead: none, i2cStop: none, onSerial: (t) => { text += t; log.update(t); }, onLog: none });
sim.powerOn({ rom: readFileSync(new URL('web/wasm/fw/esp32_rev300_rom.elf', repo)), firmware: readFileSync(new URL('web/wasm/fw/ESP32_GENERIC-20260824-v1.29.0.bin', repo)) });
while (!text.includes('>>> ')) sim.run(4e6);
sim.sendSerial(new TextEncoder().encode(`\x01${programs[name]}\x04`));
for (let i = 0; i < 100; i++) sim.run(4e6); // JIT이 데워진다
const start = process.cpuUsage();
for (let i = Number(secs) * 250; i > 0; i--) sim.run(4e6);
const used = process.cpuUsage(start);
console.log(((used.user + used.system) / 1e6 / Number(secs)).toFixed(4), log.digest('hex').slice(0, 12), sim.nanos);
