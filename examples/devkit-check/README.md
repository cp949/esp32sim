# 실물 ESP32와 비교하기

같은 MicroPython 프로그램을 실물 ESP32 DevKit과 `host` 보드에서 돌려 값을 견준다. 실물에서는 아직 돌리지 않았다. 아래의 "실물"은 비어 있다.

## 준비

- classic ESP32 DevKit 한 대. PSRAM이 있어도 된다.
- MicroPython v1.29.0(`ESP32_GENERIC-20260824-v1.29.0.bin`). `tools/fetch-micropython.sh`가 받는 것과 같은 파일이다.
- 점퍼선 두 가닥:

| 잇는 핀 | 쓰임 |
| --- | --- |
| GPIO18과 GPIO19 | PWM 폭, 열린 드레인 |
| GPIO25와 GPIO34 | DAC로 낸 전압을 ADC로 읽는다 |

GPIO4, 21, 22에는 아무것도 잇지 않는다. I2C는 부품이 없을 때의 시간을 잰다. 풀업은 칩 안의 것을 쓴다.

## 실물에서

```sh
mpremote cp examples/devkit-check/main.py :main.py
mpremote reset
mpremote repl --capture check.log
```

- 1분 안에 끝난다. 그동안 스스로 여러 번 다시 켜진다. `CHECK end`가 나오면 `Ctrl-]`로 끝낸다.
- 처음의 줄을 놓쳤으면 `CHECK end` 뒤에 보드의 EN(RST) 단추를 누른다. 처음부터 다시 잰다.
- 도중에 멈추거나 EN을 눌렀으면 `mpremote rm :devkit-check.json`을 하고 다시 켠다. 이 파일이 남아 있으면 중간부터 이어서 잰다.
- 다섯 번 되풀이한다. 끝나면 `mpremote rm :main.py`로 지운다.
- `grep '^CHECK ' check.log`만 저장소에 남긴다. 부팅 문구와 장치 번호는 넣지 않는다. [증거 지침](../../docs/evidence/README.md)을 따른다.

## 에뮬레이터에서

`npm/test/devkit.test.ts`가 배선을 흉내 내어 돌리고 [emulator.txt](emulator.txt)와 견준다. 실물 없이 `npm test --prefix npm`에 들어 있다. 결과가 바뀌는 변경이면 다시 만든다.

```sh
UPDATE_GOLDENS=1 node --test npm/test/devkit.test.ts
```

## 읽는 법

시간은 us, 전압은 mV, `ms`가 붙은 것은 ms다. `min`, `med`, `max`는 되풀이한 값의 최소, 중앙, 최대다.

| 줄 | 재는 것 | 에뮬레이터 | 실물 |
| --- | --- | --- | --- |
| `pwm` | `time_pulse_us`로 잰 PWM 한 쪽의 폭. 이론값은 주기 × `duty` / 65536 | 이론값과 몇 us 안 | |
| `toggle1000` | `Pin.value`를 2,000번 부른 시간. 코드의 속도다 | 약 5,690 | |
| `sleep_us` | 10, 100, 1000 us를 기다린 시간 | 18, 108, 1008 | |
| `adc` | DAC 코드마다 `read_uv`와 12비트 원시값 | 흩어짐 없음 | |
| `i2c_scan` | 부품이 없을 때 `scan()`의 시간 | 약 4,620. 속도를 따르지 않는다 | |
| `i2c_nack` | 없는 주소에 20바이트를 쓴 시간 | 약 75. 속도를 따르지 않는다 | |
| `pull`, `open_drain` | 풀과 열린 드레인의 입력 값 | 1과 0, 1과 0과 1 | |
| `deepsleep` | 2,000 ms를 자고 프로그램이 다시 돌 때까지. 부팅 시간이 들어 있다 | 2,157 | |
| `lightsleep` | 500 ms를 잔 시간 | 498 | |
| `wdt` | 2,000 ms의 `WDT`가 다시 켤 때까지. 부팅 시간이 들어 있다 | 2,394 | |

`lightsleep` 대신 `lightsleep_reset`이 나오면 깨어나지 못하고 다시 켜진 것이다. 이때 `ms`는 음수일 수 있다. RTC watchdog의 리셋은 시계까지 지운다.

실물 값과 차이가 큰 항목은 `docs/host-board.md`의 "한계"에 적거나 고친다.
