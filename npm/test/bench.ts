/** 실제 펌웨어를 켜고 raw REPL로 프로그램을 돌리는 시험대. */
import { existsSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { Esp32Sim, type Esp32SimEvents, type PadState, type PowerOnOptions } from '@cp949/esp32sim';

function read(path: string, command: string): Uint8Array<ArrayBuffer> {
  const file = fileURLToPath(new URL(`../../${path}`, import.meta.url));
  if (!existsSync(file)) throw new Error(`${path}이 없습니다. 저장소 루트에서 먼저 실행하세요: ${command}`);
  return new Uint8Array(readFileSync(file));
}
export const wasm = await WebAssembly.compile(read('npm/dist/esp32sim.wasm', 'npm ci --prefix npm && sh tools/wasm-build-host.sh'));
export const rom = read('web/wasm/fw/esp32_rev300_rom.elf', 'tools/fetch-rom-elfs.sh web/wasm/fw');
export const firmware = read('web/wasm/fw/ESP32_GENERIC-20260824-v1.29.0.bin', 'tools/fetch-micropython.sh');

/** 핀 상태(`PadState`)의 이름. */
export const LOW = 0, HIGH = 1, INPUT = 2, PULL_UP = 3, PULL_DOWN = 4;

export class Bench {
  text = '';
  readonly pins: [pin: number, state: PadState, nanos: number][] = [];
  readonly logs: string[] = [];
  /** 시험마다 바꾸는 부품. 기록한 뒤에 부른다. */
  parts: Partial<Esp32SimEvents> = {};
  sim!: Esp32Sim;

  /** `parts.net`은 만들 때의 것을 쓴다. */
  static async create(parts: Partial<Esp32SimEvents> = {}): Promise<Bench> {
    const bench = new Bench();
    bench.parts = parts;
    bench.sim = await Esp32Sim.create(wasm, {
      onPin: (pin, state, nanos) => { bench.pins.push([pin, state, nanos]); bench.parts.onPin?.(pin, state, nanos); },
      onPixels: (pin, bits, nanos) => bench.parts.onPixels?.(pin, bits, nanos),
      onDue: (nanos) => bench.parts.onDue?.(nanos),
      i2cStart: (address, read, sda, scl) => bench.parts.i2cStart?.(address, read, sda, scl) ?? false,
      i2cWrite: (byte) => bench.parts.i2cWrite?.(byte) ?? false,
      i2cRead: () => bench.parts.i2cRead?.() ?? 0xff,
      i2cStop: () => bench.parts.i2cStop?.(),
      spiTransfer: (pins, sent, receive) => bench.parts.spiTransfer?.(pins, sent, receive),
      onUart: (pins, byte, baud, nanos) => bench.parts.onUart?.(pins, byte, baud, nanos),
      onDac: (pin, volts, nanos) => bench.parts.onDac?.(pin, volts, nanos),
      onSerial: (text) => { bench.text += text; bench.parts.onSerial?.(text); },
      onLog: (message) => { bench.logs.push(message); bench.parts.onLog?.(message); },
      ...(parts.net && { net: parts.net }),
    });
    return bench;
  }
  /** 만들고 켜서 프롬프트까지 간다. */
  static async boot(parts: Partial<Esp32SimEvents> = {}, options: Partial<PowerOnOptions> = {}): Promise<Bench> {
    const bench = await Bench.create(parts);
    bench.powerOn(options);
    return bench;
  }
  powerOn(options: Partial<PowerOnOptions> = {}): void {
    this.text = '';
    this.sim.powerOn({ rom, firmware, ...options });
    this.until('>>> ', 3);
  }
  /** `seconds`만큼 간다. */
  run(seconds: number): void { for (let left = Math.round(seconds * 250); left > 0; left--) this.sim.run(4e6); }
  /** 시리얼에 `found`가 나올 때까지 간다. */
  until(found: string | RegExp, seconds = 5): void {
    const end = this.sim.nanos + seconds * 1e9;
    while (this.text.search(found) < 0) {
      if (this.sim.nanos > end) throw new Error(`${seconds}초 안에 ${found}이 없습니다: ${JSON.stringify(this.text.slice(-2000))}`);
      this.sim.run(4e6);
    }
  }
  send(text: string): void { this.sim.sendSerial(new TextEncoder().encode(text)); }
  /** 프로그램을 넣고 기다리지 않는다. 출력은 `text`에 쌓인다. */
  start(code: string): void { this.text = ''; this.send(`\x01${code}\x04`); }
  /** 프로그램을 끝까지 돌려 출력을 돌려준다. */
  exec(code: string, seconds = 5): string {
    this.start(code);
    const done = />OK([^]*?)\x04([^]*?)\x04>/;
    this.until(done, seconds);
    const [, output = '', error = ''] = done.exec(this.text) ?? [];
    if (error) throw new Error(error);
    return output.replaceAll('\r', '');
  }
  /** `pin`에서 이어지는 두 변화 사이의 (상태, 길이). */
  widths(pin: number): [state: PadState, nanos: number][] {
    const own = this.pins.filter((entry) => entry[0] === pin);
    return own.slice(1).map((entry, i) => [own[i]![1], entry[2] - own[i]![2]]);
  }
}
