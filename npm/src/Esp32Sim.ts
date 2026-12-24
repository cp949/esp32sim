import { createJitImports, jitSupported, type JitExports } from './jit.js';
import { NetBridge, type NetEvents } from './net.js';

/** 핀 상태: 0 LOW, 1 HIGH, 2 입력, 3 풀업 입력, 4 풀다운 입력. */
export type PadState = 0 | 1 | 2 | 3 | 4;

/**
 * 에뮬레이터가 보는 접속 상태. `connected`는 DHCP로 주소를 받은 뒤다.
 * MicroPython은 비밀번호가 틀려도 스스로 다시 접속하므로 `wrong_password`는 약 2.4초 뒤 `connecting`으로 돌아간다.
 * 공유기 이름이 틀리면 접속을 시작하지 못해 `off`로 남는다.
 */
export type WifiState = 'off' | 'connecting' | 'wrong_password' | 'connected';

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

/**
 * 칩이 부품에 알리는 일. 시각(`nanos`)은 켠 때부터 잰 시뮬레이터 시간(ns)이다.
 *
 * 콜백 안에서는 `setInput`, `setDue`, `schedule`, `nanos`, `setAnalogVolts`, `takeReadPins`, `isOpenDrain`, `sendSerial`, `sendUart`, `wifiState`만 쓴다.
 * 다른 함수는 오류를 던진다. 콜백이 던진 오류는 `run`이나 `powerOn`이 하던 일을 마친 뒤 다시 던진다. 여럿이면 첫 오류다.
 */
export interface Esp32SimEvents {
  /**
   * 핀 상태가 바뀌었다. 켤 때 모든 핀은 2(입력)이고, `powerOn`은 처음부터 다른 핀을 0초에 알린다.
   * PWM은 상승과 하강을 알린다. SPI, UART, 하드웨어 I2C, RMT가 내는 신호는 알리지 않는다. 그동안은 마지막으로 알린 상태가 이어진다.
   * 핀을 이런 주변 장치에 넘길 때 입력 상태(2, 3, 4)가 올 수 있고, 그러면 그 값이 남는다.
   */
  onPin(pin: number, state: PadState, nanos: number): void;
  /** 네오픽셀 신호 장치(RMT)가 보낸 비트. 값은 0 또는 1이고 `nanos`는 끝난 시각이다. 이 핀은 `onPin`으로 오지 않는다. */
  onPixels(pin: number, bits: Uint8Array, nanos: number): void;
  /** `setDue`로 맡긴 시각이 됐다. `nanos`는 지금 시각이고 맡긴 시각보다 몇 us 늦을 수 있다. */
  onDue(nanos: number): void;
  /**
   * I2C 전송이 시작됐다. 그 주소의 부품이 있으면 `true`(ACK)를 돌려준다. `false`면 다음 시작까지 다른 I2C 콜백이 오지 않는다.
   *
   * `i2cStop`은 오지 않을 수 있다. 주소나 데이터가 NACK이거나, 중간에 핀을 옮기거나, 칩이 리셋되거나, 정지 없이 다시 시작하면 그렇다.
   * 그래서 시작을 받으면 그 버스의 부품 상태를 새로 시작한다. 쓰기, 읽기, 정지는 마지막 시작의 부품에 온 것이다.
   *
   * 전송 시간은 버스 속도를 따르지 않는다. 실물보다 훨씬 빨리 끝난다(100 kHz 20바이트가 수십 us, 실물은 계산으로 약 1.9 ms).
   *
   * @param sda 코드가 고른 GPIO 번호. 핀이 이어지지 않았으면 `null`이다.
   * @param scl `sda`와 같다.
   */
  i2cStart(address: number, read: boolean, sda: number | null, scl: number | null): boolean;
  /** 칩이 한 바이트를 보냈다. `true`가 ACK다. `false`면 대개 `i2cStop` 없이 끝난다. */
  i2cWrite(byte: number): boolean;
  /** 칩이 한 바이트를 읽는다. */
  i2cRead(): number;
  i2cStop(): void;
  /**
   * SPI2(HSPI)나 SPI3(VSPI)의 전송 하나. MicroPython의 `machine.SPI`가 여기로 온다. `SoftSPI`는 `onPin`으로 온다.
   *
   * 긴 데이터는 여러 전송으로 나뉘어 온다. 부품은 CS가 LOW인 동안의 전송을 이어진 것으로 본다. CS의 `onPin`은 그 뒤의 전송보다 먼저 온다.
   * SCLK와 MOSI의 변화는 `onPin`으로 오지 않는다. 전송은 버스 속도와 상관없이 곧바로 끝나고, 속도, 모드(polarity, phase), 비트 순서(`firstbit`)는
   * 알리지 않는다.
   *
   * @param sent 칩이 보낸 바이트.
   * @param receive 칩이 받을 바이트 수. 칩이 보내기만 하면 0이지만, MicroPython은 4바이트까지의 `write`도 보낸 수만큼 받아서 버린다. 그래서 이 값으로
   *   쓰기와 읽기를 가르지 않는다.
   * @returns 칩이 받을 바이트. MicroPython에서는 `i`번째가 `sent[i]`와 같은 때 오간다. 모자란 바이트와, 콜백이 없거나 오류를 던졌을 때는 0xff다.
   */
  spiTransfer?(pins: SpiPins, sent: Uint8Array, receive: number): ArrayLike<number> | undefined;
  /**
   * UART1이나 UART2가 보낸 한 바이트. `sendUart`로 답한다. UART0은 `onSerial`로 온다.
   *
   * 펌웨어가 송신 FIFO에 쓴 때 온다. 여러 바이트를 한꺼번에 쓰면 거의 같은 시각에 오고, 바이트가 선을 지나는 시간만큼 실물보다 이르다.
   *
   * @param pins TX가 이어진 GPIO 번호. 신호를 뒤집은 핀(`invert`)은 없다.
   * @param baud 칩이 설정한 속도. 나눗수 때문에 코드에 적은 값과 조금 다르다. 설정하지 않았으면 `null`이다.
   */
  onUart?(pins: ReadonlySet<number>, byte: number, baud: number | null, nanos: number): void;
  /** DAC(GPIO 25, 26)의 전압이 바뀌었다. `null`은 DAC가 꺼졌다는 뜻이고 처음에는 꺼져 있다. `powerOn`으로 다시 켜도 꺼진 것에서 시작하고, 그것을 따로 알리지 않는다. RTC 영역이라 `machine.reset()` 뒤에도 전압이 이어진다. 코사인 발생기의 출력은 `null`로 온다. */
  onDac?(pin: number, volts: number | null, nanos: number): void;
  /** UART0(REPL)의 출력. ROM의 부팅 문구도 온다. 글자 중간에서 잘리지 않는다. */
  onSerial(text: string): void;
  /**
   * 칩의 TCP 연결과 이름 찾기를 받는다. `powerOn`에 `wifi`를 줘야 온다. 이것을 주면 `takeNet`과 `sendNet`은 쓰지 않는다.
   * 콜백은 `run`의 1 ms 조각이 끝날 때 오고, 그 조각의 `onSerial`보다 뒤다.
   */
  readonly net?: NetEvents;
  /** 에뮬레이터가 남기는 진단. 게스트의 출력이 아니다. */
  onLog(message: string): void;
}

export interface PowerOnOptions {
  /** ESP32의 mask ROM ELF(`esp32_rev300_rom.elf`). */
  rom: Uint8Array;
  /** 4 MiB flash 전체. 없으면 firmware를 0x1000에 쓴 새 flash다. */
  flash?: Uint8Array;
  firmware?: Uint8Array;
  /** 접속할 수 있는 공유기와, 검색에만 나오는 이웃 공유기. 비밀번호가 비었으면 열린 공유기다. 이름과 비밀번호에 쉼표와 줄바꿈은 쓸 수 없다. */
  wifi?: { ssid: string; password: string; nearby: readonly { ssid: string; channel: number }[] };
}

/** 칩이 더 돌 수 없다. 다시 돌리려면 `powerOn`을 부른다. */
export class Esp32StoppedError extends Error {
  /** @param code 2 없는 명령, 3 중단점, 4 예외가 너무 많음, 5 semihosting, 6 감시점, 7 시간 모델 */
  constructor(readonly code: number) {
    super(`ESP32가 멈췄습니다(코드 ${code})`);
    this.name = 'Esp32StoppedError';
  }
}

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

/** `schedule`이나 `setDue`로 맡긴 일. */
interface Reservation {
  readonly cycle: number;
  /** 맡긴 순서. */
  readonly order: number;
  readonly run: (cycle: number) => void;
}

/** 사이클은 CPU 클럭과 상관없이 240 MHz로 센다. */
const toNanos = (cycle: number) => (cycle * 25) / 6;
const toCycles = (nanos: number) => (nanos * 6) / 25;

const FLASH_SIZE = 4 << 20;
const FIRMWARE_AT = 0x1000;
/** 한 번에 도는 사이클(1 ms). 시리얼 출력과 콜백 안에서 맡긴 일은 이만큼 늦을 수 있다. */
const SLICE = 240_000;
/** UART FIFO 크기만큼 10 ms마다 넣는다. */
const SERIAL_CHUNK = 128;
const SERIAL_INTERVAL = 2_400_000;
/** 켜기(1), 이름 찾기도 기록으로(2), 시각을 묻는 SNTP(UDP 123)는 어느 주소로 가든 에뮬레이터가 답한다(4). 서버 이름은 RESOLVE로 온다. `esp32sim_nat_relay`의 `flags`다. */
const NAT_FLAGS = 7;
const WIFI_STATES: readonly WifiState[] = ['off', 'connecting', 'wrong_password', 'connected'];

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

function checkPin(pin: number): void {
  if (!Number.isInteger(pin) || pin < 0 || pin > 39) throw new RangeError(`GPIO 번호는 0~39의 정수여야 합니다: ${pin}`);
}

/** `esp32sim_wifi`의 설정은 `키=값`을 쉼표로 잇고 한 줄이 공유기 하나다. */
function wifiSpec(fields: readonly (readonly [key: string, value: string | number])[]): string {
  return fields.map(([key, value]) => {
    if (/[,\r\n]/.test(String(value))) throw new RangeError(`Wi-Fi 이름과 비밀번호에는 쉼표와 줄바꿈을 쓸 수 없습니다: ${JSON.stringify(value)}`);
    return `${key}=${value}`;
  }).join(',');
}

/**
 * ESP32 하나. 켜고(`powerOn`) 시간을 준다(`run`). Web Worker에서 쓴다.
 *
 * 한 객체로 몇 번이고 다시 켤 수 있다. 켤 때마다 새 칩이고 시각은 0부터다. `machine.reset()`은 칩을 바꾸지 않고 시각도 이어진다.
 */
export class Esp32Sim {
  private wasm!: Exports;
  private readonly jit = jitSupported();
  /** 켜진 칩(`Emu`)과 그 입력 포트(`HostPort`)의 주소. 꺼졌으면 0이다. */
  private emu = 0;
  private port = 0;
  /** `run`이나 `powerOn`이 도는 중이다. 이때 부르는 쪽은 콜백이고, Rust가 `Emu`를 빌리고 있어 `port`만 넘길 수 있다. */
  private busy = false;
  /** 콜백이 온 사이클. 콜백 밖이면 `null`이다. */
  private at: number | null = null;
  /** 콜백이 던진 첫 오류. wasm을 지나가면 Rust의 상태가 깨지므로 붙잡아 둔다. */
  private failure: { readonly error: unknown } | null = null;
  /** `powerOn`이 끝날 때까지 미룬 `onPin`. `esp32sim_new`가 부를 때는 아직 `port`가 없다. */
  private heldPins: [pin: number, state: PadState][] | null = null;
  /** 마지막으로 읽은 사이클. 칩을 버리는 중의 콜백이 쓴다. */
  private lastCycle = 0;
  /** `run`이 가야 할 사이클. */
  private target = 0;
  private stopCode = 0;
  private wifi: WifiState = 'off';
  /** 이른 시각부터다. 같으면 맡긴 순서다. 보드에는 맨 앞의 시각만 맡긴다. */
  private readonly queue: Reservation[] = [];
  private order = 0;
  private due: (() => void) | null = null;
  private readonly net: NetBridge | null;
  private volts: [pin: number, volts: number][] = [];
  private serialIn = new Uint8Array(0);
  private serialAt = 0;
  private serialOut = new TextDecoder();
  private lastLog = '';
  /** 더 쓸 수 없는 까닭을 만든다. */
  private dead: (() => Error) | null = null;
  /** wasm에서 난 첫 trap. */
  private trap: { readonly error: Esp32BrokenError } | null = null;

  private constructor(private readonly events: Esp32SimEvents) {
    this.net = events.net ? new NetBridge(events.net, (handler) => this.callback(this.at ?? this.lastCycle, handler, undefined)) : null;
  }

  static async create(wasm: WebAssembly.Module, events: Esp32SimEvents): Promise<Esp32Sim> {
    const sim = new Esp32Sim(events);
    const instance = await WebAssembly.instantiate(wasm, { env: sim.imports() });
    sim.wasm = sim.guarded(instance.exports);
    return sim;
  }

  /**
   * 새 칩을 켠다. 앞 칩은 버린다.
   *
   * @throws {TypeError | RangeError} 옵션이 틀렸다. 앞 칩은 그대로다.
   * @throws {Error} ROM, 펌웨어, Wi-Fi 설정을 받아들이지 못했다. 이유가 들어 있고 전원은 꺼진 채다.
   * @throws 콜백이 던진 오류. 칩은 켜져 있다.
   */
  powerOn({ rom, flash, firmware, wifi }: PowerOnOptions): void {
    this.outsideCallback('powerOn');
    if (this.dead) throw this.dead();
    const image = flash || firmware;
    if (!rom || !image) throw new TypeError('rom과, flash나 firmware가 있어야 합니다');
    if (flash && flash.length !== FLASH_SIZE) throw new RangeError(`flash는 4 MiB여야 합니다: ${flash.length}바이트`);
    const network = wifi && {
      own: wifiSpec([['ssid', wifi.ssid], ...(wifi.password === '' ? [] : [['psk', wifi.password] as const]), ['chan', 6]]),
      nearby: wifi.nearby.map(({ ssid, channel }) => wifiSpec([['ssid', ssid], ['chan', channel]])).join('\n'),
    };
    const w = this.wasm;
    this.busy = true;
    try {
      this.powerOff();
      const held: [number, PadState][] = this.heldPins = [];
      const emu = this.emu = this.withBytes(encoder.encode('host'), (ptr, length) => w.esp32sim_new(ptr, length, FLASH_SIZE >> 20, 0));
      this.check(emu === 0);
      this.port = w.esp32sim_host_port(emu);
      w.esp32sim_set_jit(emu, this.jit ? 1 : 0);
      this.check(this.withBytes(rom, (ptr, length) => w.esp32sim_load(emu, 0, ptr, length)));
      this.check(this.withBytes(image, (ptr, length) => w.esp32sim_load_at(emu, flash ? 0 : FIRMWARE_AT, ptr, length)));
      if (network) {
        this.check(this.withBytes(encoder.encode(network.own), (ptr, length) => w.esp32sim_wifi(emu, ptr, length)));
        this.check(this.withBytes(encoder.encode(network.nearby), (ptr, length) => w.esp32sim_wifi_nearby(emu, ptr, length)));
        this.check(w.esp32sim_nat_relay(emu, NAT_FLAGS));
      }
      this.check(w.esp32sim_boot(emu, 0));
      this.heldPins = null;
      for (const [pin, state] of held) this.callback(0, () => this.events.onPin(pin, state, 0), undefined);
      this.applyVolts();
    } catch (error) {
      this.powerOff();
      throw error;
    } finally {
      this.busy = false;
    }
    this.rethrow();
  }

  /**
   * 시뮬레이터 시간으로 `nanos`만큼 돈다. 명령 단위로 돌아 조금 넘칠 수 있고, 넘친 만큼은 다음에 덜 돈다.
   *
   * @throws {Esp32StoppedError} 칩이 멈췄다.
   * @throws 콜백이 던진 오류. 남은 시간은 버리고, 다시 부르면 멈춘 곳부터 이어서 돈다.
   */
  run(nanos: number): void {
    this.outsideCallback('run');
    this.powered();
    if (!(nanos >= 0 && nanos < Infinity)) throw new RangeError(`시간은 0 이상의 유한한 수여야 합니다: ${nanos}`);
    if (this.stopCode !== 0) throw new Esp32StoppedError(this.stopCode);
    this.target += toCycles(nanos);
    const { wasm: w, emu } = this;
    this.busy = true;
    try {
      let now = w.esp32sim_cycles(emu);
      while (now < this.target && this.stopCode === 0) {
        this.feedSerial(now);
        this.net?.flush(this.natEvent);
        const next = this.serialIn.length > 0 ? this.serialAt : Infinity;
        this.stopCode = w.esp32sim_run(emu, Math.ceil(Math.min(this.target - now, next - now, SLICE)), Date.now());
        this.lastCycle = now = w.esp32sim_cycles(emu);
        this.drain(now);
        this.applyVolts();
        this.wifi = this.readWifi();
        this.net?.receive(this.natTake());
        if (this.failure) this.target = now;
      }
    } finally {
      this.busy = false;
    }
    this.rethrow();
    if (this.stopCode !== 0) throw new Esp32StoppedError(this.stopCode);
  }

  /** 켠 때부터의 시뮬레이터 시간(ns). 콜백 안에서는 그 콜백의 시각이다. 꺼졌으면 0이다. */
  get nanos(): number {
    return this.emu === 0 ? 0 : toNanos(this.now());
  }

  /**
   * UART0(REPL)에 넣는다. 얼마든지 한 번에 보내도 된다. `run`이 128바이트씩 10 ms마다 넣는다.
   *
   * 게스트가 읽지 않는 동안(예: `time.sleep_ms(1000)`) 온 것은 MicroPython의 버퍼가 차면 사라진다. v1.29.0에서는 259바이트까지 남았다.
   */
  sendSerial(bytes: ArrayLike<number>): void {
    this.powered();
    const joined = new Uint8Array(this.serialIn.length + bytes.length);
    joined.set(this.serialIn);
    joined.set(bytes, this.serialIn.length);
    this.serialIn = joined;
  }

  /**
   * 부품이 `pin`으로 UART 바이트를 보낸다. 그 핀에 RX를 이은 UART가 받는다. 바이트마다 10비트의 시간이 걸리고, 앞서 보낸 것이 있으면 이어서 간다.
   *
   * 칩이 설정한 속도와 3% 넘게 다르면 칩은 프레임 오류만 내고 바이트를 버린다. 받는 UART가 없으면 사라진다.
   *
   * @param baud 부품의 속도. 1 이상의 정수다.
   */
  sendUart(pin: number, bytes: ArrayLike<number>, baud: number): void {
    this.powered();
    checkPin(pin);
    if (!Number.isInteger(baud) || baud < 1 || baud > 0xffffffff) throw new RangeError(`속도는 1 이상의 정수여야 합니다: ${baud}`);
    this.withBytes(Uint8Array.from(bytes), (ptr, length) => this.wasm.esp32sim_host_uart(this.port, pin, baud, ptr, length));
  }

  /** 바깥 회로가 핀에 거는 값. 다시 부를 때까지, `machine.reset()` 뒤에도 이어진다. 부르지 않은 핀은 칩의 풀을 따른다. `pin`은 0~39다. */
  setInput(pin: number, high: boolean): void {
    this.powered();
    checkPin(pin);
    this.wasm.esp32sim_host_edge(this.port, this.now(), pin, high ? 1 : 0);
  }

  /**
   * 시각 `nanos`에 `callback`을 부른다. 몇 개든 맡길 수 있다. 시각 순서로 부르고 같은 시각이면 맡긴 순서다. 이미 지난 시각이면 곧바로 부른다.
   *
   * 다시 켜거나(`powerOn`) `dispose`하면 남은 예약은 부르지 않고 버린다. `machine.reset()`에는 이어진다.
   *
   * @param callback 맡긴 시각을 받는다. 지금 시각(`nanos`)은 그보다 몇 us 늦을 수 있다. 맡긴 시각에 더해 다시 맡기면 간격이 밀리지 않는다.
   * @returns 취소하는 함수. 이미 불렀거나 버려진 예약이면 아무 일도 하지 않는다.
   */
  schedule(nanos: number, callback: (nanos: number) => void): () => void {
    this.powered();
    if (!Number.isFinite(nanos)) throw new RangeError(`시각은 유한한 수여야 합니다: ${nanos}`);
    return this.reserve(nanos, () => callback(nanos));
  }

  /** `onDue`를 부를 시각. 하나만 맡으므로 다시 부르면 앞의 것을 대신한다. 이미 지난 시각이면 곧바로 부른다. `null`은 지운다. `schedule`의 예약과는 따로다. */
  setDue(nanos: number | null): void {
    this.powered();
    if (nanos !== null && !Number.isFinite(nanos)) throw new RangeError(`시각은 유한한 수여야 합니다: ${nanos}`);
    this.due?.();
    this.due = nanos === null ? null : this.reserve(nanos, (cycle) => { this.due = null; this.events.onDue(toNanos(cycle)); });
  }

  /** 아날로그 핀(GPIO 32~39와 ADC2의 핀)의 전압. 콜백 안에서 부르면 1 ms 안에 적용된다. ADC가 없는 핀은 무시한다. */
  setAnalogVolts(pin: number, volts: number): void {
    this.powered();
    checkPin(pin);
    if (!Number.isFinite(volts)) throw new RangeError(`전압은 유한한 수여야 합니다: ${volts}`);
    this.volts.push([pin, volts]);
    if (!this.busy) this.applyVolts();
  }

  /** 마지막으로 부른 뒤 게스트가 읽은 입력 핀. 레지스터 단위라 함께 읽힌 다른 입력 핀도 들어 있다. */
  takeReadPins(): ReadonlySet<number> {
    this.powered();
    return pinSet(this.wasm.esp32sim_host_take_read(this.port));
  }

  /**
   * 게스트가 핀을 열린 드레인으로 설정했는지. MicroPython의 `Pin.OPEN_DRAIN`, `SoftI2C`, `OneWire`가 켜고 `Pin.IN`과 `Pin.OUT`이 끈다. `pin`은 0~39다.
   *
   * 설정만 바뀌고 핀 상태가 그대로면 `onPin`은 오지 않는다. ESP-IDF는 출력을 켜고 끈 뒤에 이 설정을 바꾼다. 그래서 코드가 핀의
   * 방향을 바꿀 때 온 `onPin` 안에서는 아직 앞의 설정일 수 있다.
   */
  isOpenDrain(pin: number): boolean {
    this.powered();
    checkPin(pin);
    return this.wasm.esp32sim_host_open_drain(this.port, pin) !== 0;
  }

  /**
   * 핀이 지금 무엇에 이어졌는지. 주변장치의 신호가 이어진 상태를 말하고 신호가 흐르는지는 보지 않는다. 콜백 안에서는 부를 수 없다.
   * 입력으로 이어진 주변장치(UART의 RX, SPI의 MISO)는 그 주변장치를 끈 뒤에도, 코드가 핀을 다시 설정할 때까지 남을 수 있다.
   */
  pinFunction(pin: number): PinFunction {
    this.outsideCallback('pinFunction');
    this.powered();
    checkPin(pin);
    return PIN_FUNCTIONS[this.wasm.esp32sim_host_pin_function(this.emu, pin)] ?? 'other';
  }

  /** 지금 flash의 사본. 게스트가 저장한 파일이 들어 있다. `powerOn`의 `flash`로 쓴다. */
  copyFlash(): Uint8Array {
    this.outsideCallback('copyFlash');
    this.powered();
    return this.copy(this.wasm.esp32sim_flash_ptr(this.emu), this.wasm.esp32sim_flash_len(this.emu));
  }

  /** 지금 접속 상태. 콜백 안에서는 바로 앞 1 ms 조각이 끝났을 때의 값이다. 꺼졌으면 `off`다. */
  get wifiState(): WifiState {
    if (this.emu !== 0 && !this.busy) this.wifi = this.readWifi();
    return this.wifi;
  }

  /**
   * 마지막으로 부른 뒤 게스트의 소켓이 한 일. `wifi`를 주고 켰을 때만 온다.
   * `run`마다 꺼낸다. 꺼내지 않은 기록은 계속 쌓여 메모리가 는다.
   *
   * 기록은 `u8 op, u8 flags, u16 port, u32 id, u32 길이`(little-endian)와 데이터이고 4바이트 배수로 채운다.
   * 1 TCP_CONNECT(port, IPv4), 2 TCP_DATA, 3 TCP_SHUTDOWN, 4 TCP_CLOSE(flags 1이면 강제), 5 UDP_OPEN(port, IPv4),
   * 6 UDP_DATA, 7 UDP_CLOSE, 8 RESOLVE(port가 1이면 A, 28이면 AAAA. 데이터는 이름).
   */
  takeNet(): Uint8Array {
    this.outsideCallback('takeNet');
    this.powered();
    this.rawNet('takeNet');
    return this.natTake();
  }

  /**
   * `takeNet`의 기록에 답한다.
   *
   * `kind`: 1 CONNECTED(`arg`는 받을 수 있는 바이트), 2 FAILED(`arg` 1 거절, 2 닿지 않음, 3 막음, 4 오프라인), 3 TCP_DATA, 4 TCP_EOF,
   * 5 TCP_RESET, 6 TX_CREDIT(`arg` 바이트를 더 받는다), 7 UDP_DATA, 8 RESOLVED(`arg`는 TTL, 데이터는 IPv4들), 9 UNRESOLVED(`arg` 2 또는 3).
   *
   * `ntptime.settime()`은 먼저 `pool.ntp.org`의 RESOLVE를 낸다. 아무 IPv4로나 RESOLVED를 보낸다. 그 뒤의 SNTP는 에뮬레이터가 답한다.
   * UNRESOLVED로 답하면 `OSError(-202,)`로 실패한다.
   *
   * @returns TCP_DATA면 받은 바이트 수다. 나머지는 나중에 다시 보낸다. 다른 종류는 받았으면 1, 아니면 0이다.
   */
  sendNet(kind: number, id: number, arg: number, data: Uint8Array = new Uint8Array(0)): number {
    this.outsideCallback('sendNet');
    this.powered();
    this.rawNet('sendNet');
    return this.natEvent(kind, id, arg, data);
  }

  /** 끄고 다시 쓰지 않는다. 여러 번 불러도 된다. */
  dispose(): void {
    this.outsideCallback('dispose');
    if (this.dead) return;
    this.busy = true;
    try { this.powerOff(); } finally { this.busy = false; }
    this.dead = () => new Error('이미 dispose한 Esp32Sim입니다. Esp32Sim.create로 새로 만드세요');
    this.rethrow();
  }

  /** wasm이 부르는 함수. 여기서 예외가 나가면 안 된다. 이미 못 쓰게 된 때만 던져서 돌던 wasm을 끝낸다. */
  private imports(): WebAssembly.ModuleImports {
    const { events } = this;
    const log = (message: string) => {
      this.lastLog = message;
      this.callback(this.port === 0 ? 0 : this.wasm.esp32sim_host_now(this.port), () => events.onLog(message), undefined);
    };
    return {
      ...createJitImports(() => this.wasm, log),
      host_log: (ptr: number, length: number) => log(this.text(ptr, length)),
      host_pin: (cycle: number, pin: number, state: PadState) => {
        if (this.heldPins) this.heldPins.push([pin, state]);
        else this.callback(cycle, () => events.onPin(pin, state, toNanos(cycle)), undefined);
      },
      host_pixels: (cycle: number, pin: number, ptr: number, length: number) => {
        const bits = this.copy(ptr, length);
        this.callback(cycle, () => events.onPixels(pin, bits, toNanos(cycle)), undefined);
      },
      host_due: (cycle: number) => this.fire(cycle),
      // `op`는 esp32/src/board/host.rs의 `I2cOp`다.
      host_i2c: (op: number, address: number, byte: number, sda: number, scl: number): number =>
        this.callback(this.wasm.esp32sim_host_now(this.port), () => {
          switch (op) {
            case 0: return events.i2cStart(address, byte !== 0, sda < 0 ? null : sda, scl < 0 ? null : scl) ? 1 : 0;
            case 1: return events.i2cWrite(byte) ? 1 : 0;
            case 2: return events.i2cRead() & 0xff;
            default: events.i2cStop(); return 0;
          }
        }, op === 2 ? 0xff : 0),
      // 받을 자리는 0xff로 채워져 온다. 핀이 없으면 -1이다.
      host_spi: (sclk: number, mosi: number, miso: number, low: number, tx: number, txLength: number, rx: number, rxLength: number): void => {
        if (!events.spiTransfer) return;
        const gpio = (pin: number) => pin < 0 ? null : pin;
        const sent = this.copy(tx, txLength);
        this.callback(this.wasm.esp32sim_host_now(this.port), () => {
          const reply = events.spiTransfer?.({ sclk: gpio(sclk), mosi: gpio(mosi), miso: gpio(miso), low: pinSet(low) }, sent, rxLength);
          if (reply) this.bytes(rx, rxLength).set(Array.prototype.slice.call(reply, 0, rxLength));
        }, undefined);
      },
      host_uart: (cycle: number, pins: number, baud: number, byte: number) =>
        this.callback(cycle, () => events.onUart?.(pinSet(pins), byte, baud === 0 ? null : baud, toNanos(cycle)), undefined),
      host_dac: (cycle: number, pin: number, millivolts: number) =>
        this.callback(cycle, () => events.onDac?.(pin, millivolts < 0 ? null : millivolts / 1000, toNanos(cycle)), undefined),
    };
  }

  private natTake(): Uint8Array {
    const length = this.wasm.esp32sim_nat_take(this.emu);
    return this.copy(this.wasm.esp32sim_nat_ptr(this.emu), length);
  }
  private readonly natEvent = (kind: number, id: number, arg: number, data: Uint8Array = new Uint8Array(0)): number =>
    this.withBytes(data, (ptr, length) => this.wasm.esp32sim_nat_event(this.emu, kind, id, arg, ptr, length));
  private rawNet(name: string): void {
    if (this.net) throw new Error(`net을 주면 ${name}을 쓸 수 없습니다`);
  }

  private reserve(nanos: number, run: Reservation['run']): () => void {
    const { queue } = this;
    const entry: Reservation = { cycle: Math.ceil(toCycles(Math.max(nanos, 0))), order: this.order++, run };
    let index = queue.length;
    while (index > 0 && queue[index - 1]!.cycle > entry.cycle) index--;
    queue.splice(index, 0, entry);
    if (index === 0) this.arm();
    return () => {
      const found = queue.indexOf(entry);
      if (found < 0) return;
      queue.splice(found, 1);
      if (found === 0) this.arm();
    };
  }
  private arm(): void {
    this.wasm.esp32sim_host_set_due(this.port, this.queue[0]?.cycle ?? Infinity);
  }
  /** `cycle`까지의 예약을 부른다. 부르는 동안 맡긴 것은 지난 시각이라도 다음 차례다. 지난 시각을 되풀이해 맡겨도 칩의 시간이 간다. */
  private fire(cycle: number): void {
    const { queue, order } = this;
    for (;;) {
      const index = queue.findIndex((entry) => entry.cycle > cycle || entry.order < order);
      const entry = queue[index];
      if (!entry || entry.cycle > cycle) break;
      queue.splice(index, 1);
      this.callback(cycle, () => entry.run(cycle), undefined);
    }
    this.arm();
  }

  private callback<T>(cycle: number, call: () => T, failed: T): T {
    const outer = this.at;
    this.at = cycle;
    try {
      return call();
    } catch (error) {
      if (!this.failure) this.failure = { error };
      return failed;
    } finally {
      this.at = outer;
      // 콜백이 부른 함수에서 trap이 났다. 콜백이 그 오류를 삼켰어도 돌던 wasm을 더 돌리지 않는다.
      if (this.trap) throw this.trap.error;
    }
  }
  private rethrow(): void {
    const { failure } = this;
    this.failure = null;
    if (failure) throw failure.error;
  }
  /**
   * wasm을 부르는 하나뿐인 길. 콜백의 오류는 모두 붙잡으므로 여기로 나온 예외는 trap이다. 그 뒤로 이 인스턴스는 쓸 수 없다.
   */
  private guarded(exports: WebAssembly.Exports): Exports {
    const guarded: Record<string, unknown> = {};
    for (const [name, value] of Object.entries(exports)) {
      guarded[name] = typeof value !== 'function' ? value : (...args: number[]) => {
        if (this.dead) throw this.dead();
        try {
          return value(...args);
        } catch (error) {
          throw this.die(error);
        }
      };
    }
    return guarded as unknown as Exports;
  }
  private die(cause: unknown): Esp32BrokenError {
    if (this.trap) return this.trap.error;
    const message = `에뮬레이터가 망가졌습니다(${this.lastLog.includes('panic') ? this.lastLog : cause}). Esp32Sim.create로 새로 만드세요`;
    const error = new Esp32BrokenError(message, cause);
    this.trap = { error };
    this.dead = () => new Esp32BrokenError(message, cause);
    this.queue.length = 0;
    this.emu = this.port = 0;
    this.wifi = 'off';
    return error;
  }
  private outsideCallback(name: string): void {
    if (this.busy) throw new Error(`콜백 안에서는 ${name}을 부를 수 없습니다`);
  }
  private powered(): void {
    if (this.emu === 0) throw this.dead?.() ?? new Error('전원이 꺼져 있습니다. 먼저 powerOn을 부르세요');
  }
  /** `failed`가 0이 아니면 에뮬레이터가 마지막으로 남긴 이유를 던진다. */
  private check(failed: number | boolean): void {
    if (failed) throw new Error(`ESP32를 켜지 못했습니다: ${this.lastLog}`);
  }
  private powerOff(): void {
    const { emu } = this;
    this.emu = this.port = 0;
    this.heldPins = this.failure = null;
    this.target = this.stopCode = this.serialAt = 0;
    this.wifi = 'off';
    this.volts = [];
    this.queue.length = 0;
    this.due = null;
    this.serialIn = new Uint8Array(0);
    this.serialOut = new TextDecoder('utf-8', { ignoreBOM: true });
    if (emu !== 0) this.wasm.esp32sim_delete(emu);
    // 닫힘 콜백이 던진 오류는 부른 함수가 던진다.
    this.net?.close();
  }

  private now(): number {
    return this.at ?? this.wasm.esp32sim_cycles(this.emu);
  }
  private readWifi(): WifiState {
    return WIFI_STATES[this.wasm.esp32sim_wifi_state(this.emu)] ?? 'off';
  }
  private applyVolts(): void {
    if (this.volts.length === 0) return;
    for (const [pin, volts] of this.volts) this.wasm.esp32sim_host_adc(this.emu, pin, volts);
    this.volts = [];
  }
  private feedSerial(now: number): void {
    if (this.serialIn.length === 0 || now < this.serialAt) return;
    const message = JSON.stringify({ t: 'bytes', src: 'uart0', hex: toHex(this.serialIn.subarray(0, SERIAL_CHUNK)) });
    this.withBytes(encoder.encode(message), (ptr, length) => this.wasm.esp32sim_in_text(this.emu, ptr, length));
    this.serialIn = this.serialIn.subarray(SERIAL_CHUNK);
    this.serialAt = now + SERIAL_INTERVAL;
  }
  /** 에뮬레이터의 메시지 가운데 UART0의 출력만 쓴다. */
  private drain(now: number): void {
    const { wasm: w, emu } = this;
    let text = '';
    for (let i = 0, count = w.esp32sim_out_take(emu); i < count; i++) {
      if (w.esp32sim_out_kind(emu, i) !== 1) continue;
      const message = JSON.parse(this.text(w.esp32sim_out_ptr(emu, i), w.esp32sim_out_len(emu, i)));
      if (message.t !== 'serial' || message.src !== 'uart0') continue;
      // `hex`는 메시지가 글자 중간에서 잘렸을 때 온다. 앞 메시지에 남은 바이트와 이어 읽는다.
      text += this.serialOut.decode(message.hex === undefined ? encoder.encode(message.data) : fromHex(message.hex), { stream: true });
    }
    if (text !== '') this.callback(now, () => this.events.onSerial(text), undefined);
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
