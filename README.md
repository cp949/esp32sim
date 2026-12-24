# esp32sim

ESP32 에뮬레이터 esp32sim에 classic ESP32를 JavaScript 부품과 잇는 기능을 더한 저장소다. MicroPython 펌웨어를 고치지 않고 브라우저에서 돌리고, LED, 센서, LCD 같은 부품은 JavaScript로 만들어 잇는다. 이 기능을 npm 패키지 `@cp949/esp32sim`으로 게시한다.

기준은 원본의 커밋 `7b6559d7`(v0.5.0 뒤 46번째 커밋)이다. 원본의 다른 칩, 보드, 명령줄 도구, 웹 화면도 그대로 들어 있다.

## 원본에서 바꾼 것

### JavaScript 부품을 잇는 `host` 보드

classic ESP32에만 있다. `esp32`의 cargo feature `host-board`를 켜야 들어간다.

| 대상 | 하는 일 |
| --- | --- |
| 핀 출력 | HIGH, LOW, 입력, 풀업, 풀다운이 바뀔 때마다 시각과 함께 알린다 |
| 핀 입력 | 디지털 값과 전압을 넣는다. 맡긴 시각에 콜백을 받아 입력을 바꿀 수 있다 |
| PWM | LEDC와 MCPWM의 상승과 하강을 하나씩 알린다 |
| 네오픽셀 | RMT로 보낸 비트 묶음을 한 번에 알린다 |
| I2C | 시작, 쓰기, 읽기, 정지를 실제 SDA, SCL 핀 번호와 함께 부품에 넘긴다 |
| 시리얼 | UART0을 주고받는다 |
| Wi-Fi | 꺼짐, 접속 중, 비밀번호 틀림, 접속됨을 알린다 |

### npm 패키지

- 위 기능을 TypeScript API로 쓴다. 런타임 의존성은 없다.
- Chrome 84에서도 열리는 wasm을 따로 빌드한다. classic ESP32만 넣어 1.85MB다(`host-wasm/`). 모든 칩을 넣으면 5.09MB다.
- 같은 소스에서 같은 바이트의 wasm이 나오게 Rust 버전과 경로를 고정했다. Linux x86_64에서 확인했다.

### 속도

MicroPython의 짧은 `sleep_ms`와 `sleep_us`는 시각만 읽으며 돈다. `host-board`를 켜면 이 구간을 실행하지 않고 건너뛴다. `time.sleep_ms(1)`을 되풀이하는 프로그램에서 시뮬레이터 1초에 드는 CPU 시간이 2.26초에서 0.22초로 줄었다. [잰 조건과 남는 시각 차이](docs/host-board.md#짧은-sleep_ms-건너뛰기)는 따로 적었다.

### classic ESP32의 결함 수정

`host-board`와 상관없이 적용된다.

- 열린 드레인 핀이 1을 내면 선을 놓는다. 전에는 늘 1로 읽혔다.
- RTC_IO로 설정한 풀업과 풀다운을 따르고, RTC_IO의 리셋 값을 넣었다.
- ADC의 11 dB 감쇠에서 약 2.5 V보다 높은 전압을 펌웨어의 보정표에 맞췄다.
- 없는 출력 신호를 고른 핀 때문에 에뮬레이터가 멈추지 않는다.
- `ledc_stop` 뒤에도 핀이 정해진 값을 계속 낸다.
- `machine.deepsleep(ms)`이 정한 시간에 깬다. 전에는 0.65배에 깼다.
- `machine.WDT`에 먹이를 주지 않거나 인터럽트를 막고 멈추면 재부팅한다. 전에는 그대로 돌았다.
- Wi-Fi가 끊기면 열린 연결을 닫는다. 전에는 응답을 닫지 않고 껐다 켜기를 되풀이하면 새 접속이 막혔다.

### 저장소 운영

- CI에 `host` 보드와 npm 패키지 검사를 더했다.
- `npm-v<버전>` 태그를 push하면 GitHub Actions가 npm에 게시한다.
- GitHub Pages 배포는 뺐다.

파일별로 고친 곳과 이유는 [docs/host-board.md](docs/host-board.md#원본에서-고친-곳)에 있다.

## 쓰는 방법

```sh
npm install @cp949/esp32sim
```

펌웨어와 부트 ROM은 패키지에 없다. 받는 방법, 예시 코드, 콜백 규칙은 [npm/README.md](npm/README.md)에 있다.

## 알려진 한계

- 터치는 JavaScript 부품에 이어지지 않는다.
- Wi-Fi를 켠 채 `machine.lightsleep()`을 되풀이하면 재부팅할 수 있다. 먼저 `active(False)`로 끈다.
- I2C 전송 시간이 버스 속도를 따르지 않는다.
- 쉬지 않는 계산은 컴퓨터에 따라 실제 시간보다 느리다.
- `host` 보드의 동작을 실물 ESP32와 비교하지 않았다.

자세한 내용은 [docs/host-board.md](docs/host-board.md#한계)에 있다.

## 개발

`rustup`과 Node 24가 필요하다. 고정한 버전의 Rust는 빌드 스크립트가 받는다. 저장소 루트에서 실행한다.

```sh
npm ci --prefix npm
sh tools/wasm-build-host.sh
tools/fetch-micropython.sh && tools/fetch-rom-elfs.sh web/wasm/fw
npm test --prefix npm
```

- [docs/host-board.md](docs/host-board.md): `host` 보드의 규칙, 원본을 다시 합치는 순서, 게시 순서
- [AGENTS.md](AGENTS.md): 작업 규칙. 이슈, 브랜치, 글쓰기, 시험의 지침은 `docs/agents/`에 있다
- [GLOSSARY.md](GLOSSARY.md): 용어
- [CONTRIBUTING.md](CONTRIBUTING.md): 전체 검사 명령(영어)
- [docs/README.md](docs/README.md): 원본에서 온 문서 목록(영어)

## 원본 프로젝트

[mikroverk/esp32sim](https://github.com/mikroverk/esp32sim). 지원하는 칩과 보드, 명령줄 도구, 데모는 원본의 README에 있다.

## 라이선스

[MIT](LICENSE). 원본의 저작권 표시를 그대로 둔다. Espressif Systems와 관계없는 비공식 프로젝트다.

다음 외부 코드와 데이터는 각자의 라이선스를 따른다.

| 대상 | 라이선스 | 위치 |
| --- | --- | --- |
| ESP-IDF의 ADC 보정 계수와 보정표(Espressif) | Apache-2.0 | `esp-periph/src/sar_adc.rs`, `esp32/src/adc.rs`. 전문은 [LICENSE-ADC](esp-periph/LICENSE-ADC) |
| esp32-camera v2.1.4의 카메라 FIFO 처리(Espressif) | Apache-2.0 | `esp32/src/camera_fifo.rs`. 전문은 위와 같다 |
| [pocket-tank](https://github.com/mediacutlet/pocket-tank)의 펌웨어 | MIT | `web/wasm/fw/public/`의 `pocket-tank-*`. 모델은 스크립트로 받는다 |
| [ORRERY](https://github.com/joakimeriksson/esp32)의 Cardputer ADV 펌웨어 | GPL-3.0 | `web/wasm/fw/public/`의 `orrery*`. 고지는 `orrery-NOTICE.txt` |
| st7789py 드라이버와 글꼴(Russ Hughes) | MIT | `examples/ttgo-tdisplay`. 고지는 `web/wasm/fw/public/tdisplay-NOTICE.txt` |
| 그 밖의 데모 펌웨어 | 파일마다 다르다 | `web/wasm/fw/public/`의 `*-NOTICE.txt` |

다음은 저장소에 없고 스크립트로 받는다.

- [부트 ROM](https://github.com/espressif/esp-rom-elfs): Apache-2.0
- [MicroPython](https://micropython.org/download/ESP32_GENERIC/): MIT
- [xterm.js](https://github.com/xtermjs/xterm.js): MIT
- [Linux 이미지](https://github.com/svermigo/Linux-on-esp32-S3): GPL-3.0
