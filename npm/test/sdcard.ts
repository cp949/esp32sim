/**
 * SPI로 이은 SDHC 카드. SD Physical Layer Simplified Specification의 7장(SPI 모드)에서 펌웨어가 쓰는 만큼이다.
 * 바이트가 하나 오갈 때마다 답을 정한다. 하나의 CS 구간이 여러 전송으로 나뉘어도 된다.
 */
import type { SpiPins } from '@cp949/esp32sim';

const BLOCK = 512;
/** 용량은 `(C_SIZE + 1) * 512 KiB`다. 8 MiB. */
const C_SIZE = 15;
const IDLE = 1, ILLEGAL = 4;

function crc7(bytes: ArrayLike<number>): number {
  let crc = 0;
  for (let i = 0; i < bytes.length; i++) for (let bit = 7; bit >= 0; bit--) {
    crc = crc << 1 | (bytes[i]! >> bit & 1);
    if (crc & 0x80) crc ^= 0x89;
  }
  for (let i = 0; i < 7; i++) { crc <<= 1; if (crc & 0x80) crc ^= 0x89; }
  return crc << 1 | 1;
}
function crc16(bytes: ArrayLike<number>): number {
  let crc = 0;
  for (let i = 0; i < bytes.length; i++) {
    crc ^= bytes[i]! << 8;
    for (let bit = 0; bit < 8; bit++) crc = (crc << 1 ^ (crc & 0x8000 ? 0x1021 : 0)) & 0xffff;
  }
  return crc;
}
function dataBlock(data: ArrayLike<number>): number[] {
  const crc = crc16(data);
  return [0xff, 0xfe, ...Array.from(data), crc >> 8, crc & 0xff];
}
/** CSD와 CID는 마지막 바이트가 앞 15바이트의 CRC7이다. */
const register = (bytes: number[]) => [...bytes, crc7(bytes)];
const CSD = register([0x40, 0x0e, 0x00, 0x32, 0x5b, 0x59, 0x00, 0, C_SIZE >> 8, C_SIZE & 0xff, 0x7f, 0x80, 0x0a, 0x40, 0x00]);
const CID = register([0x03, 0x53, 0x44, 0x54, 0x45, 0x53, 0x54, 0x31, 0x10, 0, 0, 0, 1, 0x01, 0x8a]);
/** SD 2.0, 1비트와 4비트. */
const SCR = [0x02, 0x05, 0, 0, 0, 0, 0, 0];

export class SdCard {
  /** 번호로 찾는 512바이트 블록. 쓰지 않은 블록은 0이다. */
  readonly blocks = new Map<number, Uint8Array>();
  readonly commands: number[] = [];
  readonly #cs: number;
  #ready = false;
  #app = false;
  #frame: number[] = [];
  #out: number[] = [];
  /** 이어 읽을 블록. */
  #reading: number | null = null;
  /** 받을 블록. `many`면 끝 신호까지 받는다. */
  #writing: { block: number; many: boolean; data: number[] | null } | null = null;

  constructor(cs: number) { this.#cs = cs; }

  /** `Esp32SimEvents.spiTransfer`에 준다. */
  transfer(pins: SpiPins, sent: Uint8Array): Uint8Array | undefined {
    if (!pins.low.has(this.#cs)) return undefined;
    return sent.map((byte) => this.#exchange(byte));
  }

  #exchange(byte: number): number {
    if (this.#out.length === 0 && this.#reading !== null && this.#frame.length === 0) this.#out = dataBlock(this.#block(this.#reading++));
    const answer = this.#out.shift() ?? 0xff;
    if (this.#writing) this.#receive(byte);
    else if (this.#frame.length > 0 || byte >> 6 === 1) {
      this.#frame.push(byte);
      if (this.#frame.length === 6) {
        const [command, a, b, c, d, crc] = this.#frame as [number, number, number, number, number, number];
        this.#out = crc === crc7([command, a, b, c, d]) ? [0xff, ...this.#run(command & 63, (a << 24 | b << 16 | c << 8 | d) >>> 0)] : [0xff, 8];
        this.#frame = [];
      }
    }
    return answer;
  }
  #block(block: number): Uint8Array { return this.blocks.get(block) ?? new Uint8Array(BLOCK); }

  #run(command: number, argument: number): number[] {
    this.commands.push(command);
    const app = this.#app, r1 = this.#ready ? 0 : IDLE;
    this.#app = false;
    if (app && command === 41) { this.#ready = true; return [0]; }
    if (app && command === 51) return [r1, ...dataBlock(SCR)];
    if (app && command === 13) return [r1, 0, ...dataBlock(new Uint8Array(64))];
    switch (command) {
      case 0: this.#ready = false; this.#reading = this.#writing = null; return [IDLE];
      case 8: return [r1, 0, 0, 1, argument & 0xff];
      case 9: return [r1, ...dataBlock(CSD)];
      case 10: return [r1, ...dataBlock(CID)];
      case 12: this.#reading = null; return [0xff, r1, 0, 0xff];
      case 13: return [r1, 0];
      case 16: case 59: return [r1];
      case 17: return [r1, ...dataBlock(this.#block(argument))];
      case 18: this.#reading = argument; return [r1];
      case 24: case 25: this.#writing = { block: argument, many: command === 25, data: null }; return [r1];
      case 55: this.#app = true; return [r1];
      case 58: return [r1, this.#ready ? 0xc0 : 0x40, 0xff, 0x80, 0];
      default: return [r1 | ILLEGAL];
    }
  }
  #receive(byte: number): void {
    const writing = this.#writing!;
    if (writing.data === null) {
      if (byte === (writing.many ? 0xfc : 0xfe)) writing.data = [];
      else if (writing.many && byte === 0xfd) { this.#writing = null; this.#out = [0xff, 0, 0]; }
      return;
    }
    writing.data.push(byte);
    if (writing.data.length < BLOCK + 2) return;
    const data = Uint8Array.from(writing.data.slice(0, BLOCK));
    const good = crc16(data) === (writing.data[BLOCK]! << 8 | writing.data[BLOCK + 1]!);
    if (good) this.blocks.set(writing.block++, data);
    this.#out = [good ? 0xe5 : 0xeb, 0, 0];
    writing.data = null;
    if (!writing.many) this.#writing = null;
  }
}
