# @cp949/esp32sim

ESP32 에뮬레이터. MicroPython 펌웨어를 고치지 않고 브라우저에서 돌린다. 핀, 네오픽셀, I2C, SPI, UART, DAC, 시리얼, Wi-Fi를 콜백과 함수로 잇는다.

- Chrome 84부터 돈다. SIMD(Chrome 91)가 없으면 JIT을 끄고 해석해서 돈다.
- 동기 함수로 계산하므로 Web Worker에서 쓴다.
- 런타임 의존성은 없다.
- 페이지에 CSP가 있으면 `script-src`에 `'wasm-unsafe-eval'`이 필요하다. 이 값을 모르는 옛 Chrome에는 `'unsafe-eval'`이 필요하다. 규격에 따른 내용이고 실행해 확인하지 않았다.

## 들어 있지 않은 것

- 펌웨어: `ESP32_GENERIC-20260824-v1.29.0.bin`(micropython.org)으로 시험했다. 저장소의 `tools/fetch-micropython.sh`가 받는다.
- 부트 ROM: `esp32_rev300_rom.elf`(`espressif/esp-rom-elfs`). 저장소의 `tools/fetch-rom-elfs.sh 폴더`가 받는다.
- 부품(LED, 센서, LCD), 회로, 인터넷 서버. 쓰는 쪽이 만든다.

## 예시

GPIO2의 LED를 켜고 끄는 프로그램을 돌린다. Vite의 Web Worker 기준이다. 다른 도구에서는 `esp32sim.wasm`의 주소를 얻는 줄만 바꾼다.

```ts
import { Esp32Sim } from '@cp949/esp32sim';
import wasmUrl from '@cp949/esp32sim/esp32sim.wasm?url';

const load = async (url: string) => new Uint8Array(await (await fetch(url)).arrayBuffer());

let text = '';
const sim = await Esp32Sim.create(await WebAssembly.compile(await load(wasmUrl)), {
  onPin: (pin, state, nanos) => { if (pin === 2) console.log(`${nanos / 1e6} ms: LED ${state === 1 ? '켜짐' : '꺼짐'}`); },
  onPixels: () => {},
  onDue: () => {},
  i2cStart: () => false, // 이어진 I2C 부품이 없다
  i2cWrite: () => false,
  i2cRead: () => 0xff,
  i2cStop: () => {},
  onSerial: (chunk) => { text += chunk; },
  onLog: (message) => console.debug(message),
});

sim.powerOn({ rom: await load('/fw/esp32_rev300_rom.elf'), firmware: await load('/fw/ESP32_GENERIC-20260824-v1.29.0.bin') });
while (!text.includes('>>> ')) sim.run(4e6); // 4 ms씩

const code = `
from machine import Pin
import time
led = Pin(2, Pin.OUT)
for i in range(4):
    led.value(i % 2)
    time.sleep_ms(100)
`;
sim.sendSerial(new TextEncoder().encode(`\x01${code}\x04`)); // raw REPL
sim.run(1e9);
sim.dispose();
```

시뮬레이터 시간은 `run`을 부른 만큼만 간다. 실제 시간에 맞추려면 지난 시간만큼 `run`을 부른다.

## 콜백 규칙

- 콜백 안에서 쓸 수 있는 것: `setInput`, `schedule`, `setDue`, `nanos`, `setAnalogVolts`, `takeReadPins`, `isOpenDrain`, `sendSerial`, `sendUart`, `wifiState`. 다른 함수는 오류를 던진다.
- 콜백 안의 `nanos`와 `setInput`은 그 콜백의 시각을 쓴다. `setAnalogVolts`는 1 ms 안에 적용된다. `wifiState`는 바로 앞 1 ms 조각이 끝났을 때의 값이다.
- 나중에 입력을 바꾸려면 `schedule(시각, 콜백)`을 맡기고 그 안에서 `setInput`을 부른다. 몇 개든 맡길 수 있고 돌려준 함수로 취소한다. `setDue`와 `onDue`는 하나만 맡는 앞선 방법이다.
- 콜백이 던진 오류는 `run`이나 `powerOn`이 하던 일을 마친 뒤 다시 던진다. 칩은 그대로라 이어서 돌 수 있다.
- `spiTransfer`, `onUart`, `onDac`은 없어도 된다. 그 부품이 있을 때만 준다. SPI 부품은 자기 CS가 `pins.low`에 있을 때만 답한다.
- **`i2cStop`은 오지 않을 수 있다.** `i2cStart`를 받으면 그 버스의 부품 상태를 새로 시작한다.
- `onPin`의 상태는 0 LOW, 1 HIGH, 2 입력, 3 풀업 입력, 4 풀다운 입력이다. 리셋 직후 GPIO2는 4다.
- `isOpenDrain(핀)`은 코드가 핀을 열린 드레인으로 설정했는지다. 놓은 열린 드레인 핀과 보통 입력은 `onPin`의 상태가 같으므로 이것으로 가린다. 설정만 바뀌면 `onPin`이 오지 않고, 방향을 바꾸며 온 `onPin` 안에서는 앞의 설정일 수 있다.
- `pinFunction(핀)`은 핀이 이어진 주변장치다. `run` 밖에서 부른다. `onPin`의 0과 1이 코드의 출력인지 PWM인지 가린다. 끈 주변장치의 연결은 코드가 핀을 다시 설정할 때까지 남을 수 있다.

## 네트워크

`create`의 콜백에 `net`을, `powerOn`에 `wifi`를 주면 게스트의 이름 찾기와 TCP 연결이 온다.

```ts
const net: NetEvents = {
  onResolve: (query) => query.answer(query.name === 'hello.test' ? '10.9.0.1' : null),
  onConnect: (socket) => socket.accept(),
  onData: (socket) => { // 요청의 첫 조각에 바로 답한다
    socket.write('HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nhi');
    socket.end();
  },
  onClose: () => {},
};
```

- `query.answer`와 `socket`의 함수는 콜백 안에서도, 나중에 `run` 밖에서도 부른다. 칩에는 다음 `run`에 간다.
- `onClose`는 `refuse`한 연결을 빼고 연결마다 한 번 온다. Wi-Fi가 끊기거나 칩이 리셋돼도 온다. 에뮬레이터가 망가지면 오지 않는다.
- 한꺼번에 16개까지 연다. 다 차면 `onConnect`가 오지 않고 칩의 `connect`가 시간 초과로 실패한다. `onEnd`를 주면 칩이 닫은 연결도 `end`나 `reset`을 부를 때까지 자리를 쓴다.
- UDP는 오지 않는다. 필요하면 `net`을 주지 않고 `run`마다 `takeNet()`으로 기록을 꺼내 `sendNet`으로 답한다. 꺼내지 않은 기록은 쌓여 메모리가 는다.
- `ntptime.settime()`은 먼저 `pool.ntp.org`의 이름을 찾는다. 아무 IPv4로나 답한다. 그 뒤의 SNTP는 에뮬레이터가 답한다. 없는 이름이라고 답하면 `OSError(-202,)`로 실패한다.
- `wifiState`의 `connected`는 게스트의 `isconnected()`가 `True`가 되기 바로 앞에 온다. 접속하기 전에 고정 주소를 정하면 `connecting`에 머문다. 접속한 뒤에 바꾸면 통신이 되어도 `off`가 될 수 있다.
- 공유기 이름이 틀리면 `wifiState`는 `unknown_ssid`다. `nearby`의 이름은 있는 이름이다. 그 공유기에는 접속할 수 없고 `wrong_password`가 된다.

## 수명

- `powerOn`은 새 칩을 켠다. 몇 번이고 부를 수 있고 시각은 0부터다. 옵션이 틀려 `TypeError`나 `RangeError`를 던지면 앞 칩은 그대로다. 저장한 파일을 이어 쓰려면 `copyFlash()`의 결과를 `flash`로 준다.
- `run`이 `Esp32StoppedError`를 던지면 칩이 멈춘 것이다. `powerOn`으로 다시 켠다.
- 어느 함수에서든 `Esp32BrokenError`가 나오면 그 객체는 쓸 수 없다. `Esp32Sim.create`로 새로 만든다.
- Wi-Fi를 켠 채 `machine.lightsleep()`을 되풀이하면 재부팅할 수 있다. 먼저 `active(False)`로 끈다.
- `sendSerial`로 보낸 글자는 게스트가 읽지 않는 동안(예: `time.sleep_ms(1000)`) MicroPython의 버퍼(259바이트까지 확인)를 넘으면 사라진다.

## 개발

저장소 루트에서 실행한다. Node 24로 확인했다.

```sh
npm ci --prefix npm
sh tools/wasm-build-host.sh
tools/fetch-micropython.sh && tools/fetch-rom-elfs.sh web/wasm/fw
npm test --prefix npm
```

게시 순서와 연결층의 규칙, 한계는 저장소의 `docs/host-board.md`에 있다.

## 라이선스

MIT(`LICENSE`). `esp32sim.wasm`에는 Apache-2.0인 부분이 있다. 전문은 `LICENSE-ADC`다. 모두 Rust로 옮기며 고쳤다.

- ESP-IDF v5.5의 ESP32-S3, C3, C6 ADC 보정 계수(`esp-periph/src/sar_adc.rs`). Copyright 2019-2023 Espressif Systems (Shanghai) CO LTD.
- ESP-IDF v5.5.4의 `adc_cali_line_fitting.c`에서 온 ESP32 ADC 보정표(`esp32/src/adc.rs`). Copyright 2015-2023 Espressif Systems (Shanghai) CO LTD.
- esp32-camera v2.1.4의 `ll_cam.c`에서 온 카메라 FIFO 처리(`esp32/src/camera_fifo.rs`). Copyright 2010-2020 Espressif Systems (Shanghai) PTE LTD.
