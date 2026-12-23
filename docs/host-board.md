# host 보드: classic ESP32를 JS 부품에 잇는 층

펌웨어가 바꾼 핀, 네오픽셀, I2C를 JS에 알리고 JS가 넣은 입력을 칩에 넣는다. npm 패키지 `@bbcode/esp32sim`이 이 보드를 쓴다.
패키지의 사용법과 예시는 [npm/README.md](../npm/README.md)에 있다. 이 문서는 층의 규칙, 한계, 원본에서 고친 곳, 원본을 합치는 순서, 게시 순서를 적는다.

- cargo feature `host-board` 뒤에 있다. 끈 빌드의 wasm import와 export는 그대로다.
- `esp32sim_new`에 보드 이름 `host`를 준다. classic ESP32만 된다.
- 기준은 `mikroverk/esp32sim`의 커밋 `df873fe5de8746952d4bb556fe1c7d1fa2d6b2dc`(v0.5.0)이다.

| 파일 | 맡은 일 |
| --- | --- |
| `esp32/src/board/host.rs` | `HostSink`(칩 → 부품), `HostPort`(부품 → 칩), PWM 파형, I2C |
| `wasm/src/host.rs` | 위 둘을 wasm import `host_*`와 export `esp32sim_host_*`로 잇는다 |
| `npm/src/` | JS API. 오류, 시간 조각, 시리얼, Wi-Fi 설정 |
| `tools/wasm-build-host.sh` | Chrome 84에서도 열리는 wasm을 `npm/dist/`에 만든다 |

## 규칙

### 콜백 안에서 다시 부르기

- `host_*` 안에서는 `HostPort`를 받는 함수만 부른다: `esp32sim_host_edge`, `_set_due`, `_take_read`, `_open_drain`, `_now`.
- `Emu`를 받는 함수는 부르지 않는다. `esp32sim_run`이 `&mut Emu`를 쥐고 있어 Rust의 규칙이 깨진다. 패키지는 이런 호출을 오류로 막거나 다음 1 ms 조각으로 미룬다.
- `esp32sim_host_now(port)`는 콜백 안의 지금 사이클이다. `host_i2c`는 시각을 주지 않고 `esp32sim_cycles`는 `Emu`가 필요해서 따로 있다.
- 포트는 `esp32sim_delete`까지 유효하다. 칩이 리셋돼도 같은 포트다.
- 처음 상태를 알리는 `host_pin`은 `esp32sim_new` 안에서 온다. 그때 JS에는 포트가 없다. 패키지는 모아 두었다가 `powerOn` 끝에 0초로 알린다.

### 시각

- 사이클은 CPU 클럭과 상관없이 240 MHz로 센다. JS에는 f64로 넘긴다.
- 예약 입력(`edge`)은 시각 순서로 넣는다. 같은 시각이면 부른 순서다. 지난 시각이면 다음 전달 때 넣는다.
- `due`는 하나다. 부르기 전에 지우므로 안에서 다시 맡길 수 있다. CPU가 40 MHz일 때 최대 1,536 사이클(6.4 us) 늦는다.
- 부품의 예약과 입력은 칩 리셋 뒤에도 남는다.

### 핀 상태

| 값 | 뜻 |
| --- | --- |
| 0, 1 | LOW, HIGH로 몬다 |
| 2 | 입력이거나 놓은 핀. 풀이 없다 |
| 3, 4 | 풀업 입력, 풀다운 입력 |

- 상태가 바뀔 때만 알린다. 처음에는 모든 핀이 2라고 본다.
- 켜면 0초에 GPIO 0, 1, 3, 5~11, 15가 3, GPIO 2, 4, 12가 4로 온다. 리셋 값이 그렇다. 부품은 2, 3, 4를 모두 "칩이 몰지 않는다"로 다룬다.
- 열린 드레인 핀이 1을 내면 풀에 따라 2, 3, 4다. 열린 드레인 핀의 PWM은 예외로 HIGH 구간이 1이다.
- `open_drain(pin)`은 게스트가 쓴 `GPIO_PINn_REG`의 PAD_DRIVER 그대로다. 놓은 열린 드레인 핀과 보통 입력은 알림의 값이 같아서 따로 읽는다.
- PAD_DRIVER만 바뀌면 알리지 않는다. 콜백 안에서는 그 알림을 낸 레지스터 쓰기까지의 값이다. ESP-IDF의 `gpio_set_direction`은 출력을 켜고 끈 뒤에 PAD_DRIVER를 쓰므로, 방향을 바꾸는 알림에서는 앞의 설정이 보일 수 있다.
- `take_read`는 레지스터 단위다. GPIO_IN을 한 번 읽으면 그 레지스터의 입력 핀이 모두 들어 있다.

### PWM

- LEDC와 MCPWM이 모는 핀은 상승과 하강을 하나씩 알린다. 듀티와 주파수는 1 ms마다 다시 읽는다.
- 듀티를 바꾸면 그 주기의 길이가 달라질 수 있다. 각 폭은 옛 폭과 새 폭 가운데 짧은 것보다 짧아지지 않는다.
- 100 kHz를 넘으면 주기를 정수배로 늘려 같은 듀티로 알린다. 20 MHz를 그대로 알리면 콜백이 1초에 4천만 번이다.
- `ledc_stop`(MicroPython의 `PWM.deinit()`) 뒤에는 idle 값으로 고정된 0이나 1이다. 2가 아니다.

### RMT(네오픽셀)

- 비트 묶음을 `host_pixels`로 한 번 알린다. 시각은 전송이 끝난 때다.
- 이 핀은 `host_pin`으로 오지 않는다. SPI, UART, 하드웨어 I2C가 내는 신호도 그렇다. 그동안 부품에는 마지막으로 알린 상태가 남는다.

### I2C

- 부품이 모든 주소에 답한다. 시작에서 0을 돌려주면 NACK이고 다음 시작까지 부르지 않는다.
- 시작마다 컨트롤러가 이어진 실제 SDA, SCL 번호를 준다. 이어지지 않았으면 -1이다.
- **정지(Stop)는 보장되지 않는다.** 주소나 데이터가 NACK이거나, 전송 중에 핀을 옮기거나, 칩이 리셋되거나, 정지 없이 다시 시작하면 오지 않는다. 부품은 시작을 받을 때마다 상태를 새로 시작한다.
- 시작이 아닌 호출은 마지막 시작의 주소로 온다.

### Wi-Fi 상태(`esp32sim_wifi_state`)

| 값 | 패키지의 이름 | 뜻 |
| --- | --- | --- |
| 0 | `off` | 붙지 않았거나, 끊겼거나, 받은 주소를 잃었다(게스트가 DHCP DISCOVER, DECLINE, RELEASE를 보냈다) |
| 1 | `connecting` | 인증을 시작했고 주소가 없다 |
| 2 | `wrong_password` | 4단계 인증의 MIC가 맞지 않아 끊겼다. 다음 인증까지 유지한다 |
| 3 | `connected` | DHCP로 주소를 받았다 |

- MicroPython은 스스로 다시 접속한다. 그래서 상태 2는 약 2.4초만 이어지고 1로 돌아간다. 화면이 "비밀번호 틀림"을 계속 보이려면 쓰는 쪽이 기억한다.
- 이름이 틀리면 인증을 시작하지 않으므로 0에 머문다.
- 고정 IP와 이더넷 중계에서는 1에 머문다. DHCP 임대로만 3을 판정하기 때문이다. 코드로 확인했고 실행하지 않았다.

## 한계

### 잠들기

원본의 한계다. 기준 커밋의 CLI(`--chip esp32 --board none`)에서도 같다. MicroPython v1.29.0으로 확인했다.

- **`machine.lightsleep(ms)`는 깨어나지 않고 약 1초 뒤 재부팅한다.** 시리얼에 `rst:0x10 (RTCWDT_RTC_RESET)`이 나오고 `reset_cause()`는 3(`WDT_RESET`)이다. 에뮬레이터에 light sleep이 없어 깨어남 표시가 오지 않고, ESP-IDF가 켜 둔 RTC watchdog이 칩을 리셋한다.
- `machine.deepsleep(ms)`는 된다. `rst:0x5 (DEEPSLEEP_RESET)`으로 다시 켜지고 `reset_cause()`는 4(`DEEPSLEEP_RESET`), `wake_reason()`은 4(`TIMER_WAKE`)다. `RTC().memory()`의 내용도 남는다.
- 다만 정한 시간의 약 0.65배에 깬다. `deepsleep(1000)`은 약 0.65초, `deepsleep(3000)`은 약 1.95초다. `esp-periph/src/timg.rs`가 RTC 보정의 클럭 선택(`TIMG_RTC_CALI_CLK_SEL`)을 보지 않아 ESP-IDF가 크리스털을 40 MHz가 아니라 26 MHz로 잘못 안다. 부팅 때의 `Bogus XTAL freq: 8MHz`가 이것이다. `time.sleep_ms`와 `ticks_us`는 맞다.
- 자는 동안 부품에는 잠들기 직전의 핀 상태와 Wi-Fi 상태가 이어진다. 실물은 `hold`하지 않은 핀을 놓는다. PWM은 그 순간의 값에 멈춘다. 깨면서 리셋될 때 핀이 입력으로, Wi-Fi가 `off`로 바뀐다.
- 깨우는 것은 타이머와 EXT0뿐이다. EXT0은 이 패키지로 실행하지 않았다.

### 그 밖

- SPI, UART1·2, DAC, 터치는 부품에 이어지지 않는다. 시리얼은 UART0만이다.
- 입력을 넣지 않은 핀은 풀을 따른다. 풀이 없으면 1로 읽힌다. 실물은 정해지지 않은 값이다. 회로가 정하는 값은 켠 뒤 바로 넣는다.
- PWM 폭은 주기의 1/65535까지 어긋난다. MicroPython의 `freq=1000`은 나눗수 때문에 998.4 Hz다.
- 접속할 공유기는 하나이고 채널은 6이다. 이름과 비밀번호에 쉼표와 줄바꿈을 쓸 수 없다.
- I2C 전송 시간이 버스 속도를 따르지 않는다. 100 kHz로 20바이트를 쓰면 게스트가 잰 시간이 50~70 us다. 실물은 계산으로 약 1.9 ms다.
- 쉬지 않는 계산은 실제 시간보다 느리다. 다른 작업이 도는 컴퓨터에서 시뮬레이터 1초에 약 1.7초가 걸렸다.
- wasm에 함수 이름이 없다. panic의 스택에는 번호만 나온다.
- 실물 ESP32와 비교하지 않았다. 레지스터 값은 ESP-IDF v5.5.4 헤더를 따른다.

## 원본에서 고친 곳

새 파일은 맨 위의 표와 `npm/`, `tools/host-wasm-test.mjs`, `tools/host-wasm-chrome-test.mjs`다. 나머지는 원본 파일에 더한 것이다.

보드를 잇는 자리. 다른 보드에서는 빈 함수나 bool 검사만 남는다. Wi-Fi 상태 추적은 예외로 아래에 따로 적는다.

| 파일 | 고친 것 | 이유 |
| --- | --- | --- |
| `esp-soc/src/board.rs` | `PadState`, `BoardModel` 끝의 `uses_pad_states`, `pad_states`, `gpio_in_read`, `open_drain_pins` | 원본의 알림은 출력 값만 준다. 입력, 풀, 열린 드레인, 읽은 핀을 알 수 없다 |
| `esp32/src/bus.rs` | 위 함수를 부르는 곳, `report_pads` | GPIO, RTC_IO, IO_MUX, LEDC 쓰기 뒤와 리셋 뒤에 알린다 |
| `esp32/src/periph.rs` | `pad_state`, `open_drain_pins` | 풀과 LEDC의 멈춤까지 본 핀 상태, PAD_DRIVER가 켜진 핀 |
| `esp-periph/src/i2c.rs` | `I2cDevice::set_route` | 부품이 어느 핀에 이어졌는지 안다 |
| `esp32/src/board/mod.rs`, `esp32/Cargo.toml`, `wasm/Cargo.toml`, `wasm/src/lib.rs` | 모듈과 feature 등록, `Emu::host` | |

Wi-Fi 상태 추적. feature와 보드에 상관없이 가상 공유기를 쓰는 모든 칩에서 돈다. 읽기만 하는 값이라 공유기의 답과 게스트가 보는 동작은 그대로다.

| 파일 | 고친 것 |
| --- | --- |
| `esp-soc/src/wifi.rs` | `WifiState`, `StationLink::wifi_state`, `follow_station`, `bad_mic` |
| `esp-soc/src/net.rs` | `leased`: DHCP 메시지로 임대 여부를 안다 |
| `esp-soc/src/wifi/tests.rs` | 새 시험 4개. 원본의 `dhcp_discover`는 메시지 종류를 받는 `dhcp_message`로 나눴다 |

결함 수정. feature와 상관없이 classic ESP32 전체에 적용된다. golden은 하나도 바뀌지 않았다.

| 파일 | 고치기 전 | 고친 뒤 |
| --- | --- | --- |
| `esp32/src/periph.rs` | 열린 드레인 핀이 1을 내면 1로 읽힌다 | 선을 놓는다. 값은 바깥 신호와 풀이 정한다 |
| `esp32/src/periph.rs`, `adc.rs` | GPIO 0, 2, 4, 12~15, 25~27, 32, 33의 RTC_IO 풀을 보지 않는다 | 게스트가 그 패드의 RTC_IO를 쓴 뒤로 RUE, RDE를 따른다. 그 전에는 IO_MUX를 따른다 |
| `esp32/src/adc.rs` | RTC_IO의 리셋 값이 0이다 | 풀과 구동 세기의 리셋 값을 넣는다 |
| `esp32/src/periph.rs` | GPIO_FUNC_OUT_SEL이 257~511이면 panic한다 | 핀을 몰지 않는다 |
| `esp-periph/src/ledc.rs`, `esp32/src/ledc.rs`, `periph.rs` | `ledc_stop` 뒤 핀을 놓는다 | IDLE_LV로 계속 몬다(TRM v5.9 표 6.9-1) |

`docs/socket-board.md`의 GPIO 절은 위 풀의 규칙에 맞춰 고쳤다. `README.md`와 `docs/README.md`에는 연결 한 줄과 camera_fifo의 라이선스 한 줄을 더했다.

`.gitattributes`의 `* -text`는 줄 끝 문자의 변환을 막는다. golden은 게스트가 낸 CR까지 비교한다. `.gitignore`는 `npm/`의 결과물을 뺀다. `.github/workflows/ci.yml`에는 host 보드의 단계를 더했다.

## 원본을 다시 합치기

이 저장소에는 원본의 이력이 없다. 공통 조상이 없어 git이 병합을 거절한다. 첫 커밋 `445751c`를 기준 커밋에 이어 붙인 뒤 병합한다.

```sh
git remote add upstream https://github.com/mikroverk/esp32sim.git
git fetch upstream main df873fe5de8746952d4bb556fe1c7d1fa2d6b2dc
git replace --graft 445751c df873fe5de8746952d4bb556fe1c7d1fa2d6b2dc   # 이 컴퓨터에만 남는다
git switch -c chore/merge-upstream
git merge upstream/main
```

1. 충돌을 푼다. 위 두 표의 파일이 대상이다. 원본이 같은 결함을 고쳤으면 원본 것을 쓰고 이쪽 시험은 남긴다.
2. `BoardModel`과 `I2cDevice`에 원본이 함수를 더했으면 이쪽 함수를 그 뒤로 옮긴다.
3. `web/wasm/jit.mjs`가 바뀌었으면 `npm/src/jit.ts`에 같은 변경을 넣는다. 이 파일은 통계를 뺀 사본이다.
4. `wasm/src/lib.rs`의 export 모양이 바뀌었는지 본다. `npm/src/Esp32Sim.ts`의 `Exports`가 쓰는 함수다.
5. [CONTRIBUTING.md](../CONTRIBUTING.md)의 검사, CI의 host 보드 단계, `npm run verify --prefix npm`을 모두 돌린다. 원본의 변경이 아닌 golden 변화는 없어야 한다.
6. 이 문서의 기준 커밋을 새 커밋으로 바꾼다. 병합 커밋이 원본을 부모로 가지므로 다음부터 `git replace`가 필요 없다.

원본에 새 커밋이 없어 실제 충돌은 겪지 않았다. 위 명령은 버리는 clone에서 가짜 원본 커밋으로 확인했다.

## 검사와 게시

`npm run verify`는 다음을 차례로 하고 하나라도 실패하면 멈춘다. `npm publish`가 먼저 이것을 부르므로 옛 wasm을 게시할 수 없다.

1. `tools/wasm-build-host.sh`: wasm을 새로 만든다.
2. `npm run build`: JS와 타입을 만든다.
3. `tools/host-wasm-test.mjs`: import와 export의 이름, null과 잘못된 값.
4. `tools/host-wasm-chrome-test.mjs`: Chromium 84에서 컴파일하고 워커에서 연다. 브라우저 경로는 `ESP32SIM_CHROME84`로 준다. 없거나 84가 아니면 실패한다.
5. `npm run test:dist`: 실제 MicroPython으로 부품과의 약속을 시험한다.

CI는 4를 하지 않는다. 옛 브라우저가 없다. 5의 펌웨어와 ROM은 CI가 받으므로 `npm test`로 돌린다.

게시 순서(저장소 루트에서):

```sh
npm ci --prefix npm
tools/fetch-micropython.sh && tools/fetch-rom-elfs.sh web/wasm/fw
export ESP32SIM_CHROME84=/경로/chrome-linux/chrome   # 받는 곳은 tools/host-wasm-chrome-test.mjs의 머리
(cd npm && npm version patch --no-git-tag-version)   # 처음 게시할 때는 0.1.0 그대로 두고 건너뛴다
sh tools/wasm-build-host.sh                          # npm pack은 wasm을 만들지 않는다. 옛 파일이 있으면 그 크기를 보인다
(cd npm && npm pack --dry-run)                       # dist의 wasm, js, d.ts와 LICENSE, LICENSE-ADC, README.md, package.json만 있어야 한다
(cd npm && npm publish)
```

- **게시한 버전은 되돌릴 수 없다.** 같은 번호로 다시 올릴 수도 없다.
- `npm publish 파일.tgz`는 `verify`를 부르지 않는다. 폴더에서 게시한다.
- wasm에 Apache-2.0 부분이 있어 `license`는 `MIT AND Apache-2.0`이다. 새 외부 코드나 데이터가 들어오면 `npm/README.md`의 라이선스 절도 고친다.
