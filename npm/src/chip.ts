/**
 * wasm 인스턴스 하나와 거기 켜진 칩. 주소, 메모리, 값의 약속, trap을 여기서 끝낸다. 밖에서는 바이트, 핀 번호, 사이클만 주고받는다.
 *
 * 함수는 두 가지다. `HostPort`만 만지는 것은 `ChipEvents` 안에서도 부른다. `Emu`를 만지는 것은 wasm이 도는 중에 부르면 던진다.
 */
import { createJitImports, jitSupported, type JitExports } from './jit.js';

/** 핀 상태: 0 LOW, 1 HIGH, 2 입력, 3 풀업 입력, 4 풀다운 입력. */
export type PadState = 0 | 1 | 2 | 3 | 4;

/**
 * 에뮬레이터가 보는 접속 상태. `connected`는 게스트가 DHCP로 빌린 주소를 쓰기 시작한 때이고 `isconnected()`가 `True`가 되기 바로 앞이다. 접속하기 전에 고정 주소를 정하면 `connecting`에 머물고, 접속한 뒤에 바꾸면 `off`가 될 수 있다.
 * MicroPython은 비밀번호가 틀려도 스스로 다시 접속하므로 `wrong_password`는 약 2.4초 뒤 `connecting`으로 돌아간다. `nearby`의 공유기에 접속해도 `wrong_password`이고 바뀌지 않는다.
 * `unknown_ssid`는 코드가 찾는 이름의 공유기가 없는 것이다. 맞는 이름을 찾을 때까지 이어진다.
 */
export type WifiState = 'off' | 'connecting' | 'wrong_password' | 'connected' | 'unknown_ssid';

/**
 * 핀이 이어진 곳. `none`은 디지털 입출력이 모두 꺼진 핀(MicroPython의 `ADC`와 `TouchPad`가 쓰는 핀도 그렇다), `gpio`는 코드가 직접 읽거나 쓰는 핀(`SoftI2C`, `SoftSPI`도 그렇다),
 * `analog`는 켜진 DAC와 RTC 쪽에 넘긴 핀, `other`는 그 밖의 주변장치(내장 flash의 핀, I2S 등)다.
 */
export type PinFunction = (typeof PIN_FUNCTIONS)[number];
/** 순서는 esp32/src/pin_function.rs의 `PinFunction`이다. */
const PIN_FUNCTIONS = ['none', 'gpio', 'pwm', 'i2c', 'spi', 'uart', 'rmt', 'analog', 'other'] as const;

/** SPI 전송 하나가 쓰는 핀의 GPIO 번호. 이어지지 않은 신호는 `null`이다. */
export interface SpiPins {
  sclk: number | null;
  mosi: number | null;
  miso: number | null;
  /** 칩이 지금 LOW를 내는 모든 핀. 부품은 자기 CS가 여기 있을 때만 답한다. CS가 아닌 핀도 들어 있다. */
  low: ReadonlySet<number>;
}

/** 칩이 알리는 일. 던지면 오류가 wasm을 지나가 칩을 못 쓰게 된다. 받는 쪽이 붙잡는다. 시각은 사이클이다. */
export interface ChipEvents {
  pin(cycle: number, pin: number, state: PadState): void;
  pixels(cycle: number, pin: number, bits: Uint8Array): void;
  due(cycle: number): void;
  i2cStart(cycle: number, address: number, read: boolean, sda: number | null, scl: number | null): boolean;
  i2cWrite(cycle: number, byte: number): boolean;
  i2cRead(cycle: number): number;
  i2cStop(cycle: number): void;
  /** 답이 `receive`보다 짧거나 없으면 나머지는 0xff다. */
  spi(cycle: number, pins: SpiPins, sent: Uint8Array, receive: number): Uint8Array | undefined;
  /** `baud`를 설정하지 않았으면 `null`이다. */
  uart(cycle: number, pins: ReadonlySet<number>, byte: number, baud: number | null): void;
  /** 꺼지면 `null`이다. */
  dac(cycle: number, pin: number, volts: number | null): void;
  log(cycle: number, message: string): void;
  /** trap이 났다. 한 번만 온다. 이 뒤로는 모든 함수가 던진다. */
  broken(): void;
}

export interface ChipOptions {
  rom: Uint8Array;
  /** flash의 `at`부터 쓴다. */
  image: Uint8Array;
  at: number;
  wifi?: WifiConfig | undefined;
}
/** `wifiConfig`가 만든다. */
export interface WifiConfig { readonly own: string; readonly nearby: string }

/**
 * 에뮬레이터(wasm)가 망가졌다. 이 `Esp32Sim`은 더 쓸 수 없고 `Esp32Sim.create`로 새로 만든다. 처음 망가진 호출과 그 뒤의 모든 호출이 던진다.
 * 부품의 콜백이 던진 오류는 이것으로 바뀌지 않고 던진 그대로 온다. `cause`는 처음 난 오류다.
 */
export class Esp32BrokenError extends WebAssembly.RuntimeError {
  constructor(message: string, readonly cause: unknown) {
    super(message);
    this.name = 'Esp32BrokenError';
  }
}

export const FLASH_SIZE = 4 << 20;
/** 켜기(1), 이름 찾기도 기록으로(2), 시각을 묻는 SNTP(UDP 123)는 어느 주소로 가든 에뮬레이터가 답한다(4). 서버 이름은 RESOLVE로 온다. `esp32sim_nat_relay`의 `flags`다. */
const NAT_FLAGS = 7;
const WIFI_STATES: readonly WifiState[] = ['off', 'connecting', 'wrong_password', 'connected', 'unknown_ssid'];

interface Exports extends JitExports {
  esp32sim_alloc(length: number): number;
  esp32sim_free(ptr: number, length: number): void;
  esp32sim_new(board: number, boardLength: number, flashMb: number, psramMb: number): number;
  esp32sim_delete(emu: number): void;
  esp32sim_load(emu: number, kind: number, ptr: number, length: number): number;
  esp32sim_load_at(emu: number, offset: number, ptr: number, length: number): number;
  esp32sim_set_jit(emu: number, on: number): void;
  esp32sim_wifi(emu: number, ptr: number, length: number): number;
  esp32sim_wifi_nearby(emu: number, ptr: number, length: number): number;
  esp32sim_wifi_state(emu: number): number;
  esp32sim_nat_relay(emu: number, flags: number): number;
  esp32sim_nat_take(emu: number): number;
  esp32sim_nat_ptr(emu: number): number;
  esp32sim_nat_event(emu: number, kind: number, id: number, arg: number, ptr: number, length: number): number;
  esp32sim_boot(emu: number, appDirect: number): number;
  esp32sim_run(emu: number, cycles: number, unixMs: number): number;
  esp32sim_cycles(emu: number): number;
  esp32sim_out_take(emu: number): number;
  esp32sim_out_kind(emu: number, index: number): number;
  esp32sim_out_ptr(emu: number, index: number): number;
  esp32sim_out_len(emu: number, index: number): number;
  esp32sim_in_text(emu: number, ptr: number, length: number): void;
  esp32sim_flash_ptr(emu: number): number;
  esp32sim_flash_len(emu: number): number;
  esp32sim_host_port(emu: number): number;
  esp32sim_host_now(port: number): number;
  esp32sim_host_edge(port: number, cycle: number, pin: number, level: number): void;
  esp32sim_host_set_due(port: number, cycle: number): void;
  esp32sim_host_take_read(port: number): number;
  esp32sim_host_uart(port: number, pin: number, baud: number, ptr: number, length: number): void;
  esp32sim_host_open_drain(port: number, pin: number): number;
  esp32sim_host_pin_function(emu: number, pin: number): number;
  esp32sim_host_adc(emu: number, pin: number, volts: number): void;
}

/** `HostPort`나 메모리만 만지는 export. 나머지는 모두 `Emu`를 빌리므로 wasm이 도는 중에 부르면 Rust의 규칙이 깨진다. */
const REENTRANT: ReadonlySet<string> = new Set<keyof Exports>([
  'esp32sim_alloc', 'esp32sim_free', 'esp32sim_host_now', 'esp32sim_host_edge', 'esp32sim_host_set_due', 'esp32sim_host_take_read', 'esp32sim_host_uart', 'esp32sim_host_open_drain',
]);

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** GPIO n이 비트 n인 수를 푼다. 비트 연산은 32비트까지라 나눗셈으로 한다. */
function pinSet(bits: number): Set<number> {
  const pins = new Set<number>();
  for (let pin = 0; pin < 40; pin++) if (Math.floor(bits / 2 ** pin) % 2 === 1) pins.add(pin);
  return pins;
}

function toHex(bytes: Uint8Array): string {
  let hex = '';
  for (const byte of bytes) hex += (byte < 16 ? '0' : '') + byte.toString(16);
  return hex;
}
function fromHex(hex: string): Uint8Array {
  const bytes = new Uint8Array(hex.length / 2);
  for (let i = 0; i < bytes.length; i++) bytes[i] = parseInt(hex.slice(2 * i, 2 * i + 2), 16);
  return bytes;
}

/** 이어지지 않은 핀은 -1로 온다. */
const gpio = (pin: number) => pin < 0 ? null : pin;

/** `esp32sim_wifi`의 설정은 `키=값`을 쉼표로 잇고 한 줄이 공유기 하나다. */
function wifiSpec(fields: readonly (readonly [key: string, value: string | number])[]): string {
  return fields.map(([key, value]) => {
    if (/[,\r\n]/.test(String(value))) throw new RangeError(`Wi-Fi 이름과 비밀번호에는 쉼표와 줄바꿈을 쓸 수 없습니다: ${JSON.stringify(value)}`);
    return `${key}=${value}`;
  }).join(',');
}

/** @throws {RangeError} 이름이나 비밀번호에 쓸 수 없는 글자가 있다. */
export function wifiConfig({ ssid, password, nearby }: { ssid: string; password: string; nearby: readonly { ssid: string; channel: number }[] }): WifiConfig {
  return {
    own: wifiSpec([['ssid', ssid], ...(password === '' ? [] : [['psk', password] as const]), ['chan', 6]]),
    nearby: nearby.map(({ ssid, channel }) => wifiSpec([['ssid', ssid], ['chan', channel]])).join('\n'),
  };
}

export class Chip {
  private wasm!: Exports;
  private readonly jit = jitSupported();
  /** 켜진 칩(`Emu`)과 그 입력 포트(`HostPort`)의 주소. 꺼졌으면 0이다. */
  private emu = 0;
  private port = 0;
  /** `Emu`를 만지는 export가 도는 중이다. */
  private running = false;
  /** `powerOn`이 끝날 때까지 미룬 `pin`. `esp32sim_new`가 부를 때는 아직 `port`가 없다. */
  private heldPins: [pin: number, state: PadState][] | null = null;
  private lastLog = '';
  private failed: Esp32BrokenError | null = null;

  private constructor(private readonly events: ChipEvents) {}

  /** @param instantiate `imports`를 `env`로 주어 만든 인스턴스의 export를 돌려준다. */
  static async open(instantiate: (imports: WebAssembly.ModuleImports) => Promise<WebAssembly.Exports>, events: ChipEvents): Promise<Chip> {
    const chip = new Chip(events);
    chip.wasm = chip.guarded(await instantiate(chip.imports()));
    return chip;
  }

  get on(): boolean { return this.emu !== 0; }
  /** wasm에서 난 첫 trap. */
  get trap(): Esp32BrokenError | null { return this.failed; }
  /** @throws {Esp32BrokenError} 앞서 trap이 났다. */
  alive(): void {
    if (this.failed) throw new Esp32BrokenError(this.failed.message, this.failed.cause);
  }

  /** 앞 칩을 버리고 새 칩을 켠다. 켜는 동안 온 핀 상태는 끝에 0초로 알린다. 실패하면 `powerOff`를 불러야 한다. */
  powerOn({ rom, image, at, wifi }: ChipOptions): void {
    this.powerOff();
    const { wasm: w } = this, held: [number, PadState][] = this.heldPins = [];
    const emu = this.emu = this.withBytes(encoder.encode('host'), (ptr, length) => w.esp32sim_new(ptr, length, FLASH_SIZE >> 20, 0));
    this.check(emu === 0);
    this.port = w.esp32sim_host_port(emu);
    w.esp32sim_set_jit(emu, this.jit ? 1 : 0);
    this.check(this.withBytes(rom, (ptr, length) => w.esp32sim_load(emu, 0, ptr, length)));
    this.check(this.withBytes(image, (ptr, length) => w.esp32sim_load_at(emu, at, ptr, length)));
    if (wifi) {
      this.check(this.withBytes(encoder.encode(wifi.own), (ptr, length) => w.esp32sim_wifi(emu, ptr, length)));
      this.check(this.withBytes(encoder.encode(wifi.nearby), (ptr, length) => w.esp32sim_wifi_nearby(emu, ptr, length)));
      this.check(w.esp32sim_nat_relay(emu, NAT_FLAGS));
    }
    this.check(w.esp32sim_boot(emu, 0));
    this.heldPins = null;
    for (const [pin, state] of held) this.events.pin(0, pin, state);
  }
  powerOff(): void {
    this.idle('powerOff');
    const { emu } = this;
    this.emu = this.port = 0;
    this.heldPins = null;
    if (emu !== 0) this.wasm.esp32sim_delete(emu);
  }

  /** @returns 정지 코드. 0이면 더 돌 수 있다. */
  run(cycles: number): number { return this.wasm.esp32sim_run(this.emu, cycles, Date.now()); }
  cycles(): number { return this.wasm.esp32sim_cycles(this.emu); }

  setInput(cycle: number, pin: number, high: boolean): void { this.wasm.esp32sim_host_edge(this.port, cycle, pin, high ? 1 : 0); }
  /** `due`를 부를 시각. 하나만 맡는다. `Infinity`면 지운다. */
  setDue(cycle: number): void { this.wasm.esp32sim_host_set_due(this.port, cycle); }
  takeReadPins(): Set<number> { return pinSet(this.wasm.esp32sim_host_take_read(this.port)); }
  isOpenDrain(pin: number): boolean { return this.wasm.esp32sim_host_open_drain(this.port, pin) !== 0; }
  sendUart(pin: number, bytes: Uint8Array, baud: number): void {
    this.withBytes(bytes, (ptr, length) => this.wasm.esp32sim_host_uart(this.port, pin, baud, ptr, length));
  }

  setAnalogVolts(pin: number, volts: number): void { this.wasm.esp32sim_host_adc(this.emu, pin, volts); }
  pinFunction(pin: number): PinFunction { return PIN_FUNCTIONS[this.wasm.esp32sim_host_pin_function(this.emu, pin)] ?? 'other'; }
  copyFlash(): Uint8Array { return this.copy(this.wasm.esp32sim_flash_ptr(this.emu), this.wasm.esp32sim_flash_len(this.emu)); }
  wifiState(): WifiState { return WIFI_STATES[this.wasm.esp32sim_wifi_state(this.emu)] ?? 'off'; }
  natTake(): Uint8Array {
    const length = this.wasm.esp32sim_nat_take(this.emu);
    return this.copy(this.wasm.esp32sim_nat_ptr(this.emu), length);
  }
  natEvent(kind: number, id: number, arg: number, data: Uint8Array = new Uint8Array(0)): number {
    return this.withBytes(data, (ptr, length) => this.wasm.esp32sim_nat_event(this.emu, kind, id, arg, ptr, length));
  }

  /** UART0에 넣는다. */
  writeSerial(bytes: Uint8Array): void {
    const message = JSON.stringify({ t: 'bytes', src: 'uart0', hex: toHex(bytes) });
    this.withBytes(encoder.encode(message), (ptr, length) => this.wasm.esp32sim_in_text(this.emu, ptr, length));
  }
  /** 앞서 읽은 뒤 UART0이 낸 바이트. 조각은 글자 중간에서 잘릴 수 있다. */
  readSerial(): Uint8Array[] {
    const { wasm: w, emu } = this, chunks: Uint8Array[] = [];
    for (let i = 0, count = w.esp32sim_out_take(emu); i < count; i++) {
      if (w.esp32sim_out_kind(emu, i) !== 1) continue;
      const message = JSON.parse(this.text(w.esp32sim_out_ptr(emu, i), w.esp32sim_out_len(emu, i)));
      if (message.t !== 'serial' || message.src !== 'uart0') continue;
      // `hex`는 메시지가 글자 중간에서 잘렸을 때 온다.
      chunks.push(message.hex === undefined ? encoder.encode(message.data) : fromHex(message.hex));
    }
    return chunks;
  }

  private imports(): WebAssembly.ModuleImports {
    const { events } = this;
    const now = () => this.wasm.esp32sim_host_now(this.port);
    const log = (message: string) => {
      this.lastLog = message;
      events.log(this.port === 0 ? 0 : now(), message);
    };
    return {
      ...createJitImports(() => this.wasm, log),
      host_log: (ptr: number, length: number) => log(this.text(ptr, length)),
      host_pin: (cycle: number, pin: number, state: PadState) => {
        if (this.heldPins) this.heldPins.push([pin, state]);
        else events.pin(cycle, pin, state);
      },
      host_pixels: (cycle: number, pin: number, ptr: number, length: number) => events.pixels(cycle, pin, this.copy(ptr, length)),
      host_due: (cycle: number) => events.due(cycle),
      // `op`는 esp32/src/board/host.rs의 `I2cOp`다.
      host_i2c: (op: number, address: number, byte: number, sda: number, scl: number): number => {
        switch (op) {
          case 0: return events.i2cStart(now(), address, byte !== 0, gpio(sda), gpio(scl)) ? 1 : 0;
          case 1: return events.i2cWrite(now(), byte) ? 1 : 0;
          case 2: return events.i2cRead(now());
          default: events.i2cStop(now()); return 0;
        }
      },
      // 받을 자리는 0xff로 채워져 온다.
      host_spi: (sclk: number, mosi: number, miso: number, low: number, tx: number, txLength: number, rx: number, rxLength: number): void => {
        const reply = events.spi(now(), { sclk: gpio(sclk), mosi: gpio(mosi), miso: gpio(miso), low: pinSet(low) }, this.copy(tx, txLength), rxLength);
        if (reply) this.bytes(rx, rxLength).set(reply.subarray(0, rxLength));
      },
      host_uart: (cycle: number, pins: number, baud: number, byte: number) => events.uart(cycle, pinSet(pins), byte, baud === 0 ? null : baud),
      host_dac: (cycle: number, pin: number, millivolts: number) => events.dac(cycle, pin, millivolts < 0 ? null : millivolts / 1000),
    };
  }

  /** wasm을 부르는 하나뿐인 길. `ChipEvents`가 오류를 붙잡으므로 여기로 나온 예외는 trap이다. 그 뒤로 이 인스턴스는 쓸 수 없다. */
  private guarded(exports: WebAssembly.Exports): Exports {
    const guarded: Record<string, unknown> = {};
    for (const [name, value] of Object.entries(exports)) {
      if (typeof value !== 'function') { guarded[name] = value; continue; }
      const enter = (...args: number[]) => {
        this.alive();
        try { return value(...args); } catch (error) { throw this.die(error); }
      };
      guarded[name] = REENTRANT.has(name) ? enter : (...args: number[]) => {
        this.idle(name);
        this.running = true;
        try { return enter(...args); } finally { this.running = false; }
      };
    }
    return guarded as unknown as Exports;
  }
  private idle(name: string): void {
    if (this.running) throw new Error(`wasm이 도는 중에는 ${name}을 부를 수 없습니다`);
  }
  private die(cause: unknown): Esp32BrokenError {
    if (this.failed) return this.failed;
    this.failed = new Esp32BrokenError(`에뮬레이터가 망가졌습니다(${this.lastLog.includes('panic') ? this.lastLog : cause}). Esp32Sim.create로 새로 만드세요`, cause);
    this.emu = this.port = 0;
    this.events.broken();
    return this.failed;
  }
  /** `failed`가 0이 아니면 에뮬레이터가 마지막으로 남긴 이유를 던진다. */
  private check(failed: number | boolean): void {
    if (failed) throw new Error(`ESP32를 켜지 못했습니다: ${this.lastLog}`);
  }

  // wasm의 메모리는 어느 호출에서나 늘 수 있고, 늘면 앞서 만든 배열이 빈다. 쓸 때마다 새로 만든다.
  private bytes(ptr: number, length: number): Uint8Array {
    return new Uint8Array(this.wasm.memory.buffer, ptr, length);
  }
  private copy(ptr: number, length: number): Uint8Array {
    return this.bytes(ptr, length).slice();
  }
  private text(ptr: number, length: number): string {
    return decoder.decode(this.bytes(ptr, length));
  }
  private withBytes<T>(bytes: Uint8Array, use: (ptr: number, length: number) => T): T {
    const ptr = this.wasm.esp32sim_alloc(bytes.length);
    this.bytes(ptr, bytes.length).set(bytes);
    const result = use(ptr, bytes.length);
    this.wasm.esp32sim_free(ptr, bytes.length);
    return result;
  }
}
