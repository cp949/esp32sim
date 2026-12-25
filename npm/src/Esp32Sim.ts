import { Chip, FLASH_SIZE, wifiConfig, type ChipEvents, type PadState, type PinFunction, type SpiPins, type WifiState } from './chip.js';
import { NetBridge, type NetEvents } from './net.js';
import { Reservations } from './reservations.js';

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

/** 사이클은 CPU 클럭과 상관없이 240 MHz로 센다. */
const toNanos = (cycle: number) => (cycle * 25) / 6;
const toCycles = (nanos: number) => (nanos * 6) / 25;

const FIRMWARE_AT = 0x1000;
/** 한 번에 도는 사이클(1 ms). 시리얼 출력과 콜백 안에서 맡긴 일은 이만큼 늦을 수 있다. */
const SLICE = 240_000;
/** UART FIFO 크기만큼 10 ms마다 넣는다. */
const SERIAL_CHUNK = 128;
const SERIAL_INTERVAL = 2_400_000;

function checkPin(pin: number): void {
  if (!Number.isInteger(pin) || pin < 0 || pin > 39) throw new RangeError(`GPIO 번호는 0~39의 정수여야 합니다: ${pin}`);
}

/**
 * ESP32 하나. 켜고(`powerOn`) 시간을 준다(`run`). Web Worker에서 쓴다.
 *
 * 한 객체로 몇 번이고 다시 켤 수 있다. 켤 때마다 새 칩이고 시각은 0부터다. `machine.reset()`은 칩을 바꾸지 않고 시각도 이어진다.
 */
export class Esp32Sim {
  private chip!: Chip;
  /** `run`이나 `powerOn`이 도는 중이다. 이때 부르는 쪽은 콜백이다. wasm이 돌지 않는 `onSerial`과 `net`의 콜백도 그렇다. */
  private busy = false;
  /** 콜백이 온 사이클. 콜백 밖이면 `null`이다. */
  private at: number | null = null;
  /** 콜백이 던진 첫 오류. wasm을 지나가면 Rust의 상태가 깨지므로 붙잡아 둔다. */
  private failure: { readonly error: unknown } | null = null;
  /** 마지막으로 읽은 사이클. 칩을 버리는 중의 콜백이 쓴다. */
  private lastCycle = 0;
  /** `run`이 가야 할 사이클. */
  private target = 0;
  private stopCode = 0;
  private wifi: WifiState = 'off';
  private readonly reservations = new Reservations(
    (cycle) => this.chip.setDue(cycle),
    (cycle, run) => this.callback(cycle, run, undefined),
  );
  /** `setDue`로 맡긴 예약의 취소. */
  private due: (() => void) | null = null;
  private readonly net: NetBridge | null;
  private volts: [pin: number, volts: number][] = [];
  private serialIn = new Uint8Array(0);
  private serialAt = 0;
  private serialOut = new TextDecoder();
  private disposed = false;

  private constructor(private readonly events: Esp32SimEvents) {
    this.net = events.net ? new NetBridge(events.net, (handler) => this.callback(this.at ?? this.lastCycle, handler, undefined)) : null;
  }

  static async create(wasm: WebAssembly.Module, events: Esp32SimEvents): Promise<Esp32Sim> {
    const sim = new Esp32Sim(events);
    sim.chip = await Chip.open(async (env) => (await WebAssembly.instantiate(wasm, { env })).exports, sim.chipEvents());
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
    this.alive();
    const image = flash || firmware;
    if (!rom || !image) throw new TypeError('rom과, flash나 firmware가 있어야 합니다');
    if (flash && flash.length !== FLASH_SIZE) throw new RangeError(`flash는 4 MiB여야 합니다: ${flash.length}바이트`);
    // 앞 칩을 버리기 전에 만든다. 틀리면 앞 칩이 그대로 돈다.
    const network = wifi && wifiConfig(wifi);
    this.busy = true;
    try {
      this.powerOff();
      this.chip.powerOn({ rom, image, at: flash ? 0 : FIRMWARE_AT, wifi: network });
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
    const { chip } = this;
    this.busy = true;
    try {
      let now = chip.cycles();
      while (now < this.target && this.stopCode === 0) {
        this.feedSerial(now);
        this.net?.flush(this.natEvent);
        const next = this.serialIn.length > 0 ? this.serialAt : Infinity;
        this.stopCode = chip.run(Math.ceil(Math.min(this.target - now, next - now, SLICE)));
        this.lastCycle = now = chip.cycles();
        this.drain(now);
        this.applyVolts();
        this.wifi = chip.wifiState();
        this.net?.receive(chip.natTake());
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
    return this.chip.on ? toNanos(this.now()) : 0;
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
    this.chip.sendUart(pin, Uint8Array.from(bytes), baud);
  }

  /** 바깥 회로가 핀에 거는 값. 다시 부를 때까지, `machine.reset()` 뒤에도 이어진다. 부르지 않은 핀은 칩의 풀을 따른다. `pin`은 0~39다. */
  setInput(pin: number, high: boolean): void {
    this.powered();
    checkPin(pin);
    this.chip.setInput(this.now(), pin, high);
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
    return this.chip.takeReadPins();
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
    return this.chip.isOpenDrain(pin);
  }

  /**
   * 핀이 지금 무엇에 이어졌는지. 주변장치의 신호가 이어진 상태를 말하고 신호가 흐르는지는 보지 않는다. 콜백 안에서는 부를 수 없다.
   * 입력으로 이어진 주변장치(UART의 RX, SPI의 MISO)는 그 주변장치를 끈 뒤에도, 코드가 핀을 다시 설정할 때까지 남을 수 있다.
   */
  pinFunction(pin: number): PinFunction {
    this.outsideCallback('pinFunction');
    this.powered();
    checkPin(pin);
    return this.chip.pinFunction(pin);
  }

  /** 지금 flash의 사본. 게스트가 저장한 파일이 들어 있다. `powerOn`의 `flash`로 쓴다. */
  copyFlash(): Uint8Array {
    this.outsideCallback('copyFlash');
    this.powered();
    return this.chip.copyFlash();
  }

  /** 지금 접속 상태. 콜백 안에서는 바로 앞 1 ms 조각이 끝났을 때의 값이다. 꺼졌으면 `off`다. */
  get wifiState(): WifiState {
    if (this.chip.on && !this.busy) this.wifi = this.chip.wifiState();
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
    return this.chip.natTake();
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
    return this.chip.natEvent(kind, id, arg, data);
  }

  /** 끄고 다시 쓰지 않는다. 여러 번 불러도 된다. */
  dispose(): void {
    this.outsideCallback('dispose');
    if (this.disposed || this.chip.trap) return;
    this.busy = true;
    try { this.powerOff(); } finally { this.busy = false; }
    this.disposed = true;
    this.rethrow();
  }

  /** 칩이 부르는 함수. 여기서 예외가 나가면 안 된다. 이미 못 쓰게 된 때만 던져서 돌던 wasm을 끝낸다. */
  private chipEvents(): ChipEvents {
    const { events } = this;
    return {
      pin: (cycle, pin, state) => this.callback(cycle, () => events.onPin(pin, state, toNanos(cycle)), undefined),
      pixels: (cycle, pin, bits) => this.callback(cycle, () => events.onPixels(pin, bits, toNanos(cycle)), undefined),
      due: (cycle) => this.reservations.fire(cycle),
      i2cStart: (cycle, address, read, sda, scl) => this.callback(cycle, () => events.i2cStart(address, read, sda, scl), false),
      i2cWrite: (cycle, byte) => this.callback(cycle, () => events.i2cWrite(byte), false),
      i2cRead: (cycle) => this.callback(cycle, () => events.i2cRead() & 0xff, 0xff),
      i2cStop: (cycle) => this.callback(cycle, () => events.i2cStop(), undefined),
      spi: (cycle, pins, sent, receive) => this.callback(cycle, () => {
        const reply = events.spiTransfer?.(pins, sent, receive);
        return reply ? Uint8Array.from(Array.prototype.slice.call(reply, 0, receive)) : undefined;
      }, undefined),
      uart: (cycle, pins, byte, baud) => this.callback(cycle, () => events.onUart?.(pins, byte, baud, toNanos(cycle)), undefined),
      dac: (cycle, pin, volts) => this.callback(cycle, () => events.onDac?.(pin, volts, toNanos(cycle)), undefined),
      log: (cycle, message) => this.callback(cycle, () => events.onLog(message), undefined),
      broken: () => {
        this.reservations.clear();
        this.wifi = 'off';
      },
    };
  }

  private readonly natEvent: Chip['natEvent'] = (...event) => this.chip.natEvent(...event);
  private rawNet(name: string): void {
    if (this.net) throw new Error(`net을 주면 ${name}을 쓸 수 없습니다`);
  }

  private reserve(nanos: number, run: (cycle: number) => void): () => void {
    return this.reservations.add(Math.ceil(toCycles(Math.max(nanos, 0))), run);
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
      if (this.chip.trap) throw this.chip.trap;
    }
  }
  private rethrow(): void {
    const { failure } = this;
    this.failure = null;
    if (failure) throw failure.error;
  }
  private outsideCallback(name: string): void {
    if (this.busy) throw new Error(`콜백 안에서는 ${name}을 부를 수 없습니다`);
  }
  private alive(): void {
    if (this.disposed) throw new Error('이미 dispose한 Esp32Sim입니다. Esp32Sim.create로 새로 만드세요');
    this.chip.alive();
  }
  private powered(): void {
    this.alive();
    if (!this.chip.on) throw new Error('전원이 꺼져 있습니다. 먼저 powerOn을 부르세요');
  }
  private powerOff(): void {
    this.failure = null;
    this.target = this.stopCode = this.serialAt = 0;
    this.wifi = 'off';
    this.volts = [];
    this.reservations.clear();
    this.due = null;
    this.serialIn = new Uint8Array(0);
    this.serialOut = new TextDecoder('utf-8', { ignoreBOM: true });
    this.chip.powerOff();
    // 닫힘 콜백이 던진 오류는 부른 함수가 던진다.
    this.net?.close();
  }

  private now(): number {
    return this.at ?? this.chip.cycles();
  }
  private applyVolts(): void {
    if (this.volts.length === 0) return;
    for (const [pin, volts] of this.volts) this.chip.setAnalogVolts(pin, volts);
    this.volts = [];
  }
  private feedSerial(now: number): void {
    if (this.serialIn.length === 0 || now < this.serialAt) return;
    this.chip.writeSerial(this.serialIn.subarray(0, SERIAL_CHUNK));
    this.serialIn = this.serialIn.subarray(SERIAL_CHUNK);
    this.serialAt = now + SERIAL_INTERVAL;
  }
  private drain(now: number): void {
    let text = '';
    // 조각이 글자 중간에서 잘렸으면 앞 조각에 남은 바이트와 이어 읽는다.
    for (const bytes of this.chip.readSerial()) text += this.serialOut.decode(bytes, { stream: true });
    if (text !== '') this.callback(now, () => this.events.onSerial(text), undefined);
  }
}
