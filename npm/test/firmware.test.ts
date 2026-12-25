/** 실제 MicroPython 펌웨어로 보는 부품과의 약속. */
import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { PadState } from '@cp949/esp32sim';
import { Bench, HIGH, INPUT, LOW, PULL_DOWN, PULL_UP } from './bench.ts';
import { SdCard } from './sdcard.ts';

const US = 1e3, MS = 1e6;

test('켜면 1초 안에 REPL 프롬프트가 나온다', async () => {
  const bench = await Bench.create();
  assert.equal(bench.sim.nanos, 0);
  bench.powerOn();
  assert.match(bench.text, /MicroPython v1\.29\.0/);
  assert.ok(bench.sim.nanos < 1e9, `${bench.sim.nanos}`);
});

test('print로 낸 한글이 깨지지 않는다', async () => {
  const bench = await Bench.boot();
  assert.equal(bench.exec(`print('안녕 ESP32')`), '안녕 ESP32\n');
  // 1 us씩 돌면 시리얼 메시지가 글자 중간에서 잘린다.
  const line = '가나다라마바사🚀'.repeat(20), chunks: string[] = [];
  bench.parts.onSerial = (text) => chunks.push(text);
  bench.start(`import time\ntime.sleep_ms(50)\nprint('${line}')`);
  bench.until('>OK');
  while (!bench.text.includes('\x04>')) bench.sim.run(US);
  assert.match(bench.text, new RegExp(`>OK${line}\r\n`));
  assert.ok(chunks.length > 1, `${chunks.length}번에 나뉘어 왔다`);
});

test('4 KB를 한 번에 보내도 글자를 잃지 않는다', async () => {
  const bench = await Bench.boot();
  const data = Array.from({ length: 4096 }, (_, i) => String.fromCharCode(97 + i * 7 % 26)).join('');
  const sum = [...data].reduce((total, char, i) => (total + char.charCodeAt(0) * (i + 1)) % 65521, 0);
  assert.equal(bench.exec(`s='${data}'\nprint(len(s), sum(ord(c) * (i + 1) for i, c in enumerate(s)) % 65521)`), `4096 ${sum}\n`);
});

test('Pin(4, PULL_UP)에 이은 버튼의 첫 누름을 읽는다', async () => {
  const bench = await Bench.boot();
  // GPIO4는 RTC 패드라 풀업을 RTC_IO로 켜고, GPIO18은 IO_MUX로 켠다.
  for (const pin of [4, 18]) {
    bench.pins.length = 0;
    bench.start(`from machine import Pin\nb=Pin(${pin},Pin.IN,Pin.PULL_UP)\nprint('rea'+'dy',b.value())\nwhile b.value():\n pass\nprint('press'+'ed')\nwhile not b.value():\n pass\nprint('relea'+'sed')`);
    bench.until('ready 1');
    assert.deepEqual(bench.pins.findLast((entry) => entry[0] === pin)?.[1], PULL_UP);
    bench.sim.takeReadPins();
    bench.run(0.02);
    assert.ok(bench.sim.takeReadPins().has(pin));
    assert.ok(!bench.text.includes('pressed'));
    bench.sim.setInput(pin, false);
    bench.until('pressed', 0.05);
    bench.sim.setInput(pin, true);
    bench.until('released', 0.05);
    bench.until(/\x04>/, 0.05);
  }
});

test('아무것도 잇지 않은 GPIO4는 풀을 따른다', async () => {
  const bench = await Bench.boot();
  assert.equal(bench.exec(`from machine import Pin\nprint(Pin(4,Pin.IN).value(),Pin(4,Pin.IN,Pin.PULL_UP).value())`), '0 1\n');
});

test('SoftI2C와 Pin.OPEN_DRAIN은 isOpenDrain을 켜고 Pin.IN과 Pin.OUT은 끈다', async () => {
  const bench = await Bench.boot();
  const both = () => [25, 26].map((pin) => bench.sim.isOpenDrain(pin));
  assert.deepEqual(both(), [false, false]);
  for (const [code, expected] of [
    ['a=Pin(25,Pin.OPEN_DRAIN)', [true, false]],
    ['a.init(Pin.IN)', [false, false]],
    ['i=SoftI2C(sda=Pin(25),scl=Pin(26))', [true, true]],
    ['a.init(Pin.OUT)\nPin(26,Pin.IN)', [false, false]],
    ['i=SoftI2C(sda=Pin(25,Pin.OUT),scl=Pin(26,Pin.OUT,value=1))', [true, true]],
  ] as [string, boolean[]][]) {
    bench.exec(`from machine import Pin,SoftI2C\n${code}`);
    assert.deepEqual(both(), expected, code);
  }
  bench.start('import machine\nmachine.reset()');
  bench.until('>>> ', 2);
  assert.deepEqual(both(), [false, false], '칩이 리셋되면 꺼진다');
});

test('SoftI2C가 SDA를 놓는 onPin 안에서 두 핀이 열린 드레인이다', async () => {
  // 앞에서 핀을 어떻게 썼든 만들 때 SCL이 놓인 채 SDA가 0에서 놓인다.
  for (const before of ['', 'Pin(25,Pin.OUT,value=1)\nPin(26,Pin.OUT,value=1)', 'Pin(26,Pin.OUT,value=1)', 'Pin(25,Pin.OUT,value=0)\nPin(26,Pin.OUT,value=0)']) {
    const bench = await Bench.boot();
    const state = new Map<number, PadState>();
    const stops: boolean[][] = [];
    bench.parts.onPin = (pin, next) => {
      if (pin === 25 && state.get(25) === LOW && next === INPUT && state.get(26) === INPUT) stops.push([25, 26].map((p) => bench.sim.isOpenDrain(p)));
      state.set(pin, next);
    };
    bench.exec(`from machine import Pin,SoftI2C\n${before}\nSoftI2C(sda=Pin(25),scl=Pin(26))`);
    assert.deepEqual(stops, [[true, true]], before);
    // 두 출력을 입력으로 바꾸는 코드는 알림이 같아도 열린 드레인이 아니다.
    bench.exec(`from machine import Pin\na=Pin(25,Pin.OUT,value=0)\nb=Pin(26,Pin.OUT,value=0)`);
    stops.length = 0;
    bench.exec('b.init(Pin.IN)\na.init(Pin.IN)');
    assert.deepEqual(stops, [[false, false]], before);
  }
});

test('PWM 1 kHz 25%의 HIGH 폭이 250 us다', async () => {
  const bench = await Bench.boot();
  bench.exec(`from machine import Pin,PWM\np=PWM(Pin(18),freq=1000,duty_u16=16384)`);
  bench.run(0.01);
  bench.pins.length = 0;
  bench.run(0.05);
  const widths = bench.widths(18);
  assert.ok(widths.length >= 98, `${widths.length}`);
  // MicroPython은 16비트 듀티와 나눗수 313/256을 골라 실제로 998.4 Hz를 낸다. 주기는 1001.6 us다.
  for (const [state, width] of widths) assert.ok(Math.abs(width - (state === HIGH ? 250 : 751.2) * US) <= US, `${state} ${width}`);
});

test('PWM 100%는 계속 HIGH이고 deinit() 뒤에는 LOW다', async () => {
  const bench = await Bench.boot();
  bench.exec(`from machine import Pin,PWM\np=PWM(Pin(18),freq=1000,duty_u16=32768)`);
  bench.exec(`p.duty_u16(65535)`);
  bench.run(0.01);
  assert.equal(bench.pins.findLast((entry) => entry[0] === 18)?.[1], HIGH);
  bench.pins.length = 0;
  bench.run(0.05);
  assert.deepEqual(bench.pins.filter((entry) => entry[0] === 18), []);
  bench.exec(`p.deinit()`);
  bench.run(0.05);
  assert.deepEqual(bench.pins.filter((entry) => entry[0] === 18).map((entry) => entry[1]), [LOW]);
});

test('네오픽셀 (255,0,0)이 72비트 중 앞 24비트로 온다', async () => {
  const sent: [number, Uint8Array, number][] = [];
  const bench = await Bench.boot({ onPixels: (pin, bits, nanos) => sent.push([pin, bits, nanos]) });
  bench.exec(`import neopixel\nfrom machine import Pin\nn=neopixel.NeoPixel(Pin(23),3)\nn[0]=(255,0,0)\nn.write()`);
  assert.equal(sent.length, 1);
  const [pin, bits, nanos] = sent[0]!;
  assert.equal(pin, 23);
  // 보내는 순서는 초록, 빨강, 파랑이다.
  assert.equal(bits.join(''), '0'.repeat(8) + '1'.repeat(8) + '0'.repeat(56));
  assert.ok(nanos > 0 && nanos <= bench.sim.nanos);
});

test('I2C(0, scl=22, sda=21).scan()이 응답한 주소만 낸다', async () => {
  const starts: [address: number, read: boolean, sda: number | null, scl: number | null][] = [];
  const bench = await Bench.boot({ i2cStart: (...start) => { starts.push(start); return start[0] === 0x27; } });
  assert.equal(bench.exec(`from machine import I2C,Pin\nprint(I2C(0,scl=Pin(22),sda=Pin(21)).scan())`), '[39]\n');
  assert.deepEqual(starts, Array.from({ length: 0x70 }, (_, i) => [i + 8, false, 21, 22]));
});

test('I2C 장치가 없으면 scan()이 빈 목록이다', async () => {
  const bench = await Bench.boot();
  assert.equal(bench.exec(`from machine import I2C,Pin\nprint(I2C(0,scl=Pin(22),sda=Pin(21)).scan())`), '[]\n');
});

test('I2C 레지스터를 쓰고 읽는다', async () => {
  const memory = new Uint8Array(256), calls: string[] = [];
  let pointer = 0, first = true;
  const bench = await Bench.boot({
    i2cStart: (address, read) => { calls.push(read ? 'R' : 'W'); first = !read; return address === 0x68; },
    i2cWrite: (byte) => { if (first) pointer = byte; else memory[pointer++] = byte; first = false; return true; },
    i2cRead: () => memory[pointer++]!,
    i2cStop: () => calls.push('P'),
  });
  assert.equal(bench.exec(`from machine import I2C,Pin\ni=I2C(0,scl=Pin(22),sda=Pin(21))\ni.writeto_mem(0x68,0x10,b'\\x01\\xfe\\x80')\nprint(list(i.readfrom_mem(0x68,0x10,3)))`), '[1, 254, 128]\n');
  assert.equal(calls.join(''), 'WPWRP');
});

test('초음파 메아리 폭을 1% 안으로 잰다', async () => {
  // HC-SR04: TRIG(GPIO5)이 내려가면 450 us 뒤 ECHO(GPIO19)를 거리만큼 HIGH로 둔다.
  const echo = 42 * 58.31 * US;
  let trig: PadState | null = null, fallAt = 0;
  const bench = await Bench.create();
  bench.parts = {
    onPin: (pin, state, nanos) => {
      if (pin !== 5) return;
      if (trig === HIGH && state === LOW) { fallAt = 0; bench.sim.setDue(nanos + 450 * US); }
      trig = state;
    },
    onDue: (nanos) => {
      bench.sim.setInput(19, fallAt === 0);
      if (fallAt === 0) { fallAt = nanos + echo; bench.sim.setDue(fallAt); }
    },
  };
  bench.powerOn();
  bench.sim.setInput(19, false);
  const measured = Number(bench.exec(`from machine import Pin,time_pulse_us\nimport time\nt=Pin(5,Pin.OUT,value=0)\ne=Pin(19,Pin.IN)\nt.value(1)\ntime.sleep_us(10)\nt.value(0)\nprint(time_pulse_us(e,1,30000))`));
  assert.ok(Math.abs(measured * US / echo - 1) < 0.01, `${measured} us, 기대 ${echo / US} us`);
});

test('아날로그 전압을 읽는다', async () => {
  const bench = await Bench.boot();
  bench.sim.setAnalogVolts(34, 1.65);
  const code = `from machine import ADC,Pin\nprint(ADC(Pin(34),atten=ADC.ATTN_11DB).read_uv())`;
  assert.ok(Math.abs(Number(bench.exec(code)) - 1_650_000) < 20_000);
});

test('11 dB 감쇠의 위쪽 전압을 펌웨어의 보정표대로 읽고 3.3 V에서 4095다', async () => {
  const bench = await Bench.boot();
  const read = (pin: number) => bench.exec(`from machine import ADC,Pin\na=ADC(Pin(${pin}),atten=ADC.ATTN_11DB)\nprint(a.read_uv()//1000,a.read())`).split(' ').map(Number);
  for (const pin of [34, 4]) {
    for (let mv = 2400; mv <= 3100; mv += 50) {
      bench.sim.setAnalogVolts(pin, mv / 1000);
      assert.ok(Math.abs(read(pin)[0]! - mv) <= 3, `GPIO${pin} ${mv} mV: ${read(pin)}`);
    }
    bench.sim.setAnalogVolts(pin, 3.3);
    assert.equal(read(pin)[1], 4095);
  }
});

test('machine.reset() 뒤 GPIO2가 Input으로 오고 프롬프트가 다시 나온다', async () => {
  const bench = await Bench.boot();
  bench.sim.setInput(4, true);
  bench.exec(`from machine import Pin\nPin(2,Pin.OUT).value(1)`);
  assert.equal(bench.pins.findLast((entry) => entry[0] === 2)?.[1], HIGH);
  bench.pins.length = 0;
  const before = bench.sim.nanos;
  bench.start(`import machine\nmachine.reset()`);
  bench.until('>>> ', 2);
  const own = bench.pins.filter((entry) => entry[0] === 2);
  assert.equal(own[0]?.[1], PULL_DOWN, '칩이 리셋되면 GPIO2는 풀다운이 켜진 입력이다');
  assert.ok(!own.some((entry) => entry[1] === HIGH));
  assert.ok(own[0]![2] > before, '시각은 이어진다');
  assert.match(bench.text, /rst:0xc \(SW_CPU_RESET\)/, 'ROM의 부팅 문구도 시리얼로 온다');
  // 콜백과 바깥 입력도 이어진다.
  bench.pins.length = 0;
  assert.equal(bench.exec(`from machine import Pin\nPin(2,Pin.OUT).value(1)\nprint(Pin(4,Pin.IN).value())`), '1\n');
  assert.equal(bench.pins.findLast((entry) => entry[0] === 2)?.[1], HIGH);
});

const wifi = { ssid: 'bbcode-wifi', password: '12345678', nearby: [{ ssid: '옆집', channel: 1 }] };

test('deepsleep(1000)이 1초 뒤에 깨고 크리스털 경고가 없다', async () => {
  const bench = await Bench.boot();
  assert.doesNotMatch(bench.text, /XTAL/);
  bench.start('import machine\nprint("sleep")\nmachine.deepsleep(1000)');
  bench.until('sleep\r\n');
  const slept = bench.sim.nanos;
  bench.until('DEEPSLEEP_RESET', 3);
  const seconds = (bench.sim.nanos - slept) / 1e9;
  assert.ok(seconds > 0.98 && seconds < 1.05, `${seconds}초`);
  bench.until('>>> ', 3);
  assert.match(bench.exec('import machine\nprint(machine.reset_cause() == machine.DEEPSLEEP_RESET)'), /True/);
});

test('machine.WDT에 먹이를 주지 않으면 정한 시간에 재부팅한다', async () => {
  const bench = await Bench.boot();
  bench.start('import machine\nw = machine.WDT(timeout=1000)\nprint("go")\nwhile True: pass');
  bench.until('go\r\n');
  const armed = bench.sim.nanos;
  bench.until('rst:0x', 3);
  const seconds = (bench.sim.nanos - armed) / 1e9;
  assert.ok(seconds > 0.98 && seconds < 1.2, `${seconds}초`);
  assert.match(bench.text, /Task watchdog got triggered/);
  bench.until('>>> ', 3);
  assert.match(bench.exec('import machine\nprint(machine.reset_cause() == machine.WDT_RESET)'), /True/);
});

test('machine.WDT에 먹이를 주면 재부팅하지 않는다', async () => {
  const bench = await Bench.boot();
  const output = bench.exec('import machine, time\nw = machine.WDT(timeout=1000)\nfor i in range(8):\n  time.sleep_ms(500)\n  w.feed()\nprint("alive")', 6);
  assert.equal(output, 'alive\n');
});

test('인터럽트를 막고 멈추면 인터럽트 watchdog이 재부팅한다', async () => {
  const bench = await Bench.boot();
  bench.start('import machine\nmachine.disable_irq()\nwhile True: pass');
  bench.until(/Interrupt wdt timeout|rst:0x/, 3);
  bench.until('>>> ', 5);
  assert.match(bench.exec('import machine\nprint(machine.reset_cause() == machine.WDT_RESET)'), /True/);
});

/** SPI 전송과 핀 알림을 온 순서대로 적는다. 받은 바이트의 비트를 뒤집어 답한다. */
function spiLog(bench: Bench, cs: number): unknown[] {
  const log: unknown[] = [];
  bench.parts.onPin = (pin, state) => { if (pin === cs) log.push(state === LOW ? 'CS LOW' : 'CS HIGH'); };
  bench.parts.spiTransfer = (pins, sent, receive) => {
    log.push([pins.sclk, pins.mosi, pins.miso, pins.low.has(cs), [...sent], receive]);
    return sent.map((byte) => ~byte);
  };
  return log;
}

test('machine.SPI의 쓰기와 읽기가 CS의 알림 사이에 부품에 닿는다', async () => {
  const bench = await Bench.boot();
  // SPI(2)의 기본 핀은 IO_MUX로, 25~27은 GPIO matrix로 이어진다.
  for (const [id, sck, mosi, miso] of [[2, 18, 23, 19], [1, 25, 26, 27]] as const) {
    bench.exec(`from machine import Pin,SPI\ncs=Pin(5,Pin.OUT,value=1)\ns=SPI(${id},1000000,sck=Pin(${sck}),mosi=Pin(${mosi}),miso=Pin(${miso}))`);
    const log = spiLog(bench, 5);
    assert.equal(bench.exec(`cs(0)
s.write(b'\\x9f\\x01')
print(s.read(2,0x55))
b=bytearray(3)
s.write_readinto(b'abc',b)
cs(1)
print(b)`), `b'\\xaa\\xaa'\nbytearray(b'\\x9e\\x9d\\x9c')\n`);
    const route = [sck, mosi, miso, true];
    assert.deepEqual(log, ['CS LOW', [...route, [0x9f, 1], 2], [...route, [0x55, 0x55], 2], [...route, [97, 98, 99], 3], 'CS HIGH']);
  }
});

test('긴 SPI 전송도 순서대로 온다', async () => {
  const bench = await Bench.boot();
  const got: number[] = [];
  bench.parts.spiTransfer = (_pins, sent) => { got.push(...sent); return sent; };
  assert.equal(bench.exec(`from machine import Pin,SPI
s=SPI(2,20000000)
a=bytes(i*7&255 for i in range(5000))
b=bytearray(5000)
s.write_readinto(a,b)
print(a==b)`), 'True\n');
  assert.deepEqual(got, Array.from({ length: 5000 }, (_, i) => i * 7 & 255));
});

test('SPI의 짧은 쓰기는 받는 수가 보낸 수와 같고 5바이트부터 0이다', async () => {
  const bench = await Bench.boot();
  const got: [number, number][] = [];
  bench.parts.spiTransfer = (_pins, sent, receive) => { got.push([sent.length, receive]); return undefined; };
  bench.exec(`from machine import SPI\ns=SPI(2,1000000)\nfor n in (1,4,5,200): s.write(bytes(n))\ns.read(5)`);
  assert.deepEqual(got, [[1, 1], [4, 4], [5, 0], [200, 0], [5, 5]]);
});

test('SPI에 답하지 않으면 0xff를 읽는다', async () => {
  const bench = await Bench.boot();
  const read = `from machine import Pin,SPI\nprint(SPI(2,1000000).read(3))`;
  assert.equal(bench.exec(read), `b'\\xff\\xff\\xff'\n`);
  bench.parts.spiTransfer = () => [1, 0x102];
  assert.equal(bench.exec(read), `b'\\x01\\x02\\xff'\n`, '모자란 바이트');
  bench.parts.spiTransfer = () => { throw new Error('부품'); };
  assert.throws(() => bench.exec(read), /부품/);
  bench.until(/\x04>/);
  assert.match(bench.text, /b'\\xff\\xff\\xff'/);
});

test('machine.SDCard로 SD 카드에 쓴 파일을 새 칩에서 읽는다', async () => {
  const card = new SdCard(5);
  const parts = { spiTransfer: card.transfer.bind(card) };
  const mount = 'import machine,os\nsd=machine.SDCard(slot=2)\n';
  const lines = `''.join('줄 %d\\n'%i for i in range(2000))`;
  const bench = await Bench.boot(parts);
  assert.equal(bench.exec(`${mount}os.VfsFat.mkfs(sd)
os.mount(sd,'/sd')
with open('/sd/a.txt','w') as f: print(f.write(${lines}))
os.umount('/sd')
print(sd.info())`, 20), '16890\n(8388608, 512)\n');
  assert.ok(card.commands.includes(25) && card.blocks.size > 33, '파일이 카드의 블록에 있다');
  const again = await Bench.boot(parts);
  assert.equal(again.exec(`${mount}os.mount(sd,'/sd')\nprint(os.listdir('/sd'),open('/sd/a.txt').read()==${lines})`, 20), `['a.txt'] True\n`);
});

test('machine.UART의 바이트가 부품에 가고 부품의 답이 돌아온다', async () => {
  const bench = await Bench.boot();
  // UART2의 기본 핀은 IO_MUX로, 25와 26은 GPIO matrix로 이어진다.
  for (const [id, tx, rx, baud] of [[2, 17, 16, 9600], [1, 25, 26, 115200]] as const) {
    let line = '', asked = 0;
    bench.parts.onUart = (pins, byte, rate, nanos) => {
      assert.deepEqual([...pins], [tx]);
      assert.ok(Math.abs(rate! / baud - 1) < 0.01, `${rate}`);
      line += String.fromCharCode(byte);
      if (byte !== 10) return;
      asked = nanos;
      bench.sim.sendUart(rx, new TextEncoder().encode('OK\r\n'), baud);
    };
    const output = bench.exec(`from machine import UART
import time
u=UART(${id},${baud},tx=${tx},rx=${rx})
u.write('AT\\r\\n')
t=time.ticks_us()
while u.any()<4: pass
print(time.ticks_diff(time.ticks_us(),t),u.read())`);
    assert.equal(line, 'AT\r\n');
    const [, micros] = /^(\d+) b'OK\\r\\n'\n$/.exec(output) ?? assert.fail(output);
    // 네 바이트가 선을 지나는 시간이다. 드라이버는 바이트가 끊긴 뒤에 넘긴다.
    assert.ok(Number(micros) >= 40e6 / baud * 0.9 && Number(micros) < 40e6 / baud + 12_000, `${baud}: ${micros} us`);
    assert.ok(asked > 0);
  }
});

test('FIFO보다 긴 UART 답도 잃지 않고, 속도가 다르면 읽히지 않는다', async () => {
  const bench = await Bench.boot();
  const setup = `from machine import UART\nimport time\nu=UART(2,115200,tx=17,rx=16,rxbuf=2048)\n`;
  const data = Array.from({ length: 1000 }, (_, i) => i * 7 & 255);
  bench.parts.onUart = (_pins, byte) => bench.sim.sendUart(16, data, byte === 1 ? 115200 : 9600);
  assert.equal(bench.exec(`${setup}u.write(b'\\x01')\ntime.sleep_ms(200)\nprint(u.read()==bytes(i*7&255 for i in range(1000)))`), 'True\n');
  assert.equal(bench.exec(`${setup}u.write(b'\\x02')\ntime.sleep_ms(1100)\nprint(u.read())`), 'None\n');
  assert.throws(() => bench.sim.sendUart(16, [1], 0), RangeError);
  assert.throws(() => bench.sim.sendUart(40, [1], 9600), RangeError);
});

test('machine.DAC의 전압을 바뀔 때만 알린다', async () => {
  const bench = await Bench.boot();
  const told: [number, number | null][] = [];
  bench.parts.onDac = (pin, volts) => told.push([pin, volts]);
  bench.exec(`from machine import DAC,Pin\nd=DAC(Pin(25))\ne=DAC(Pin(26))\nd.write(128)\nd.write(128)\ne.write(255)\nd.write(0)`);
  assert.deepEqual(told, [[25, 0], [26, 0], [25, 1.656], [26, 3.3], [25, 0]]);
  told.length = 0;
  bench.start('import machine\nmachine.reset()');
  bench.until('>>> ');
  assert.deepEqual(told, [], 'RTC 영역이라 리셋 뒤에도 이어진다');
});

test('lightsleep은 정한 시간이나 EXT0에 깨어 다음 줄을 이어서 돈다', async () => {
  const bench = await Bench.boot();
  bench.exec('import machine, esp32, time\nfrom machine import Pin\nkept=[1,2,3]\nled=Pin(2,Pin.OUT,value=1)');
  const changes = bench.pins.filter(([pin]) => pin === 2).length;
  const start = bench.sim.nanos;
  const [slept, ticks] = bench.exec('a=time.ticks_us()\nmachine.lightsleep(1000)\nb=time.ticks_us()\nt=time.ticks_ms()\ntime.sleep_ms(100)\nprint(time.ticks_diff(b,a), time.ticks_diff(time.ticks_ms(),t))').split(' ').map(Number);
  const real = (bench.sim.nanos - start) / 1e9;
  // ESP-IDF는 깨는 데 드는 시간만큼 알람을 당긴다. 에뮬레이터는 곧바로 깨므로 그만큼 이르다.
  assert.ok(slept! > 995_000 && slept! < 1_005_000, `코드가 잰 시간 ${slept} us`);
  assert.ok(ticks! >= 99 && ticks! <= 101, `깬 뒤의 sleep_ms(100)은 ${ticks} ms`);
  assert.ok(real > 1.1 && real < 1.25, `시뮬레이터 시간 ${real}초`);
  assert.equal(bench.exec('print(kept, led.value(), machine.wake_reason())').trim(), '[1, 2, 3] 1 4', '변수와 핀이 남고 깨운 것은 TIMER_WAKE다');
  assert.equal(bench.pins.filter(([pin]) => pin === 2).length, changes, '자는 동안 출력은 그대로다');

  bench.sim.setInput(4, false);
  bench.start('esp32.wake_on_ext0(Pin(4,Pin.IN), esp32.WAKEUP_ANY_HIGH)\nmachine.lightsleep()\nprint("awake", machine.wake_reason())');
  bench.run(3);
  assert.doesNotMatch(bench.text, /awake|rst:/, '시간을 정하지 않으면 핀이 바뀔 때까지 잔다');
  bench.sim.setInput(4, true);
  bench.until(/awake 2/, 0.5);
});

test('pinFunction은 켠 기능을 알리고 끄면 되돌아간다', async () => {
  const bench = await Bench.boot();
  const read = (...pins: number[]) => pins.map((pin) => bench.sim.pinFunction(pin));
  assert.deepEqual(read(1, 3, 25), ['uart', 'uart', 'none'], '켠 직후. GPIO1과 3은 REPL이다');
  for (const [name, on, pins, active, off, after] of [
    ['출력', 'p=Pin(2,Pin.OUT)', [2], 'gpio', 'p.init(Pin.IN)', 'gpio'],
    ['PWM', 'p=PWM(Pin(4),freq=1000,duty=512)', [4], 'pwm', 'p.deinit()', 'gpio'],
    ['I2C', 'i=I2C(0,scl=Pin(22),sda=Pin(21))\ntry: i.scan()\nexcept OSError: pass', [21, 22], 'i2c', 'Pin(21,Pin.IN);Pin(22,Pin.IN)', 'gpio'],
    ['SoftI2C', 'i=SoftI2C(scl=Pin(22),sda=Pin(21))\ni.scan()', [21, 22], 'gpio', 'pass', 'gpio'],
    ['SPI(IO_MUX)', 's=SPI(2,1000000,sck=Pin(18),mosi=Pin(23),miso=Pin(19))\ns.write(b"a")', [18, 23, 19], 'spi', 's.deinit()\nfor n in (18,23,19): Pin(n,Pin.IN)', 'gpio'],
    ['SPI(matrix)', 's=SPI(1,1000000,sck=Pin(25),mosi=Pin(26),miso=Pin(27))\ns.write(b"a")', [25, 26, 27], 'spi', 's.deinit()\nfor n in (25,26,27): Pin(n,Pin.IN)', 'gpio'],
    ['UART', 'u=UART(2,9600,tx=17,rx=16)', [17, 16], 'uart', 'u.deinit()\nfor n in (17,16): Pin(n,Pin.IN)', 'gpio'],
    ['네오픽셀', 'neopixel.NeoPixel(Pin(13),1).write()', [13], 'gpio', 'pass', 'gpio'],
    ['ADC', 'a=ADC(Pin(34))\na.read()', [34], 'none', 'Pin(34,Pin.IN)', 'gpio'],
    ['터치', 't=TouchPad(Pin(4))\nt.read()', [4], 'none', 'Pin(4,Pin.OUT)', 'gpio'],
    ['DAC', 'd=DAC(Pin(25))\nd.write(9)', [25], 'analog', 'Pin(25,Pin.OUT)', 'gpio'],
  ] as [string, string, number[], string, string, string][]) {
    bench.exec(`from machine import *\nimport neopixel\n${on}`);
    assert.deepEqual(read(...pins), pins.map(() => active), name);
    bench.exec(off);
    assert.deepEqual(read(...pins), pins.map(() => after), `${name}을 끈 뒤`);
  }
  assert.throws(() => bench.sim.pinFunction(40), RangeError);
  bench.parts.onPin = () => { bench.sim.pinFunction(2); };
  assert.throws(() => bench.exec('Pin(2,Pin.OUT).value(1)'), /콜백 안에서는 pinFunction/);
});

test('copyFlash로 켠 새 칩에 저장한 파일이 남고 GPIO와 Wi-Fi는 처음 상태다', async () => {
  const bench = await Bench.boot({}, { wifi });
  bench.exec(`from machine import Pin\nimport network,time\nPin(2,Pin.OUT).value(1)\nwith open('memo.txt','w') as f:\n f.write('안녕')\nw=network.WLAN()\nw.active(True)\nw.connect('bbcode-wifi','12345678')\nwhile not w.isconnected():\n time.sleep_ms(20)`, 10);
  assert.equal(bench.sim.wifiState, 'connected');
  const flash = bench.sim.copyFlash();
  assert.equal(flash.length, 4 << 20);
  bench.pins.length = 0;
  bench.powerOn({ firmware: undefined, flash, wifi });
  assert.equal(bench.sim.wifiState, 'off');
  assert.ok(!bench.pins.some((entry) => entry[0] === 2 && entry[1] === HIGH));
  assert.equal(bench.exec(`import network\nfrom machine import mem32\nprint(open('memo.txt').read(),mem32[0x3ff44020]>>2&1,network.WLAN().active(),network.WLAN().isconnected())`), '안녕 0 False False\n');
});

test('없는 공유기 이름은 unknown_ssid, 이름을 고치면 connected다', async () => {
  const bench = await Bench.boot({}, { wifi });
  const follow = (end: string) => { for (let i = 0; i < 2500 && bench.sim.wifiState !== end; i++) bench.sim.run(4 * MS); assert.equal(bench.sim.wifiState, end); };
  bench.start(`import network\nw=network.WLAN()\nw.active(True)\nw.connect('bbcode-wife','12345678')`);
  follow('unknown_ssid');
  // MicroPython은 스스로 다시 찾는다. 그동안 상태가 흔들리지 않는다.
  for (let i = 0; i < 1000; i++) { bench.sim.run(4 * MS); assert.equal(bench.sim.wifiState, 'unknown_ssid'); }
  bench.start(`w.disconnect()\nw.connect('bbcode-wifi','12345678')`);
  follow('connected');
  // 검색에만 나오는 이웃 공유기에는 붙을 수 없다. 비밀번호가 틀린 때와 같이 끝난다.
  bench.start(`w.disconnect()\nw.connect('옆집','12345678')`);
  follow('wrong_password');
  // 펌웨어가 다시 검색해도 그대로다.
  for (let i = 0; i < 2000; i++) { bench.sim.run(4 * MS); assert.equal(bench.sim.wifiState, 'wrong_password'); }
});

test('connected는 isconnected()가 True가 되기 바로 앞에 온다. 다시 접속해도 같다', async () => {
  const bench = await Bench.boot({}, { wifi });
  bench.exec(`from machine import Pin\nimport network,time\np=Pin(2,Pin.OUT,value=0)\nw=network.WLAN()\nw.active(True)`);
  for (let round = 0; round < 4; round++) {
    bench.pins.length = 0;
    bench.start(`p.value(0)\nw.disconnect()\ntime.sleep_ms(500)\nw.connect('bbcode-wifi','12345678')\nwhile not w.isconnected():\n pass\np.value(1)`);
    // isconnected()를 본 게스트가 곧바로 올린 핀의 시각과 견준다.
    const high = () => bench.pins.find(([pin, state]) => pin === 2 && state === HIGH)?.[2];
    let connected: number | undefined;
    for (let i = 0; i < 20_000 && high() === undefined; i++) {
      bench.sim.run(1 * MS);
      if (bench.sim.wifiState !== 'connected') connected = undefined;
      else connected ??= bench.sim.nanos;
    }
    const gap = high()! - connected!;
    // 1 ms 조각의 끝에서 읽으므로 -1 ms까지는 같은 때다.
    assert.ok(gap > -1 * MS && gap < 20 * MS, `${round}번째 접속: isconnected()보다 ${gap / MS} ms 앞`);
  }
});

test('틀린 비밀번호는 wrong_password, 맞으면 connected다', async () => {
  const bench = await Bench.boot({}, { wifi });
  const states = new Set<string>();
  const follow = (end: string) => { for (let i = 0; i < 2500 && bench.sim.wifiState !== end; i++) { bench.sim.run(4 * MS); states.add(bench.sim.wifiState); } };
  assert.equal(bench.exec(`import network\nw=network.WLAN()\nw.active(True)\nprint(sorted((a[0].decode(),a[2]) for a in w.scan()))`, 10), `[('bbcode-wifi', 6), ('옆집', 1)]\n`);
  assert.equal(bench.sim.wifiState, 'off');
  bench.start(`w.connect('bbcode-wifi','87654321')`);
  follow('wrong_password');
  assert.deepEqual([...states], ['off', 'connecting', 'wrong_password']);
  bench.start(`w.disconnect()\nw.connect('bbcode-wifi','12345678')`);
  follow('connected');
  assert.equal(bench.sim.wifiState, 'connected');
});
