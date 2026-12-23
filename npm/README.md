# @bbcode/esp32sim

ESP32 에뮬레이터. MicroPython 펌웨어를 고치지 않고 브라우저에서 돌린다. 핀, 네오픽셀, I2C, 시리얼, Wi-Fi를 콜백과 함수로 잇는다.

- Chrome 84부터 돈다. SIMD(Chrome 91)가 없으면 JIT을 끄고 해석해서 돈다.
- 동기 함수로 계산하므로 Web Worker에서 쓴다.
- 런타임 의존성은 없다.

## 들어 있지 않은 것

- 펌웨어: `ESP32_GENERIC-20260824-v1.29.0.bin`(micropython.org)으로 시험했다. 저장소의 `tools/fetch-micropython.sh`가 받는다.
- 부트 ROM: `esp32_rev300_rom.elf`(`espressif/esp-rom-elfs`). 저장소의 `tools/fetch-rom-elfs.sh 폴더`가 받는다.
- 부품(LED, 센서, LCD), 회로, 인터넷 서버. 쓰는 쪽이 만든다.

## 예시

GPIO2의 LED를 켜고 끄는 프로그램을 돌린다. Vite의 Web Worker 기준이다. 다른 도구에서는 `esp32sim.wasm`의 주소를 얻는 줄만 바꾼다.

```ts
import { Esp32Sim } from '@bbcode/esp32sim';
import wasmUrl from '@bbcode/esp32sim/esp32sim.wasm?url';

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

- 콜백 안에서 쓸 수 있는 것: `setInput`, `setDue`, `nanos`, `setAnalogVolts`, `takeReadPins`, `sendSerial`, `wifiState`. 다른 함수는 오류를 던진다.
- 콜백 안의 `nanos`와 `setInput`은 그 콜백의 시각을 쓴다. `setAnalogVolts`는 1 ms 안에 적용된다.
- 나중에 입력을 바꾸려면 `setDue(시각)`을 맡기고 `onDue`에서 `setInput`을 부른다. 예약은 하나라서 여러 개면 쓰는 쪽이 가장 이른 시각을 맡긴다.
- 콜백이 던진 오류는 `run`이나 `powerOn`이 하던 일을 마친 뒤 다시 던진다. 칩은 그대로라 이어서 돌 수 있다.
- **`i2cStop`은 오지 않을 수 있다.** `i2cStart`를 받으면 그 버스의 부품 상태를 새로 시작한다.
- `onPin`의 상태는 0 LOW, 1 HIGH, 2 입력, 3 풀업 입력, 4 풀다운 입력이다. 리셋 직후 GPIO2는 4다.

## 수명

- `powerOn`은 새 칩을 켠다. 몇 번이고 부를 수 있고 시각은 0부터다. 저장한 파일을 이어 쓰려면 `copyFlash()`의 결과를 `flash`로 준다.
- `run`이 `Esp32StoppedError`를 던지면 칩이 멈춘 것이다. `powerOn`으로 다시 켠다.
- 콜백이 던지지 않은 `WebAssembly.RuntimeError`가 나오면 그 객체는 쓸 수 없다. `Esp32Sim.create`로 새로 만든다.

## 개발

저장소 루트에서 실행한다. Node 24로 확인했다.

```sh
npm ci --prefix npm
sh tools/wasm-build-host.sh
tools/fetch-micropython.sh && tools/fetch-rom-elfs.sh web/wasm/fw
npm test --prefix npm
```
