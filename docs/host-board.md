# host 보드: classic ESP32를 JS 부품에 잇는 층

펌웨어가 바꾼 핀, 네오픽셀, I2C를 JS에 알리고 JS가 넣은 입력을 칩에 넣는다. npm 패키지 `@cp949/esp32sim`이 이 보드를 쓴다.
패키지의 사용법과 예시는 [npm/README.md](../npm/README.md)에 있다. 이 문서는 층의 규칙, 한계, 원본에서 고친 곳, 원본을 합치는 순서, 게시 순서를 적는다.

- `esp32`의 cargo feature `host-board` 뒤에 있다.
- npm의 wasm은 crate `host-wasm/`이 만든다. classic ESP32와 `host` 보드만 들어 있고 `esp32sim_new`는 보드 이름 `host`만 받는다.
- `wasm/`은 원본의 웹 페이지가 쓰는 모든 칩의 wasm이다. 원본 그대로이고 `host` 보드가 없다.
- 기준은 `mikroverk/esp32sim`의 커밋 `7b6559d7c727f5fff016cb89bc402ec668623d4d`(v0.5.0 뒤 46번째 커밋)이다.

| 파일 | 맡은 일 |
| --- | --- |
| `esp32/src/board/host.rs` | `HostSink`(칩 → 부품), `HostPort`(부품 → 칩), PWM 파형, I2C |
| `esp32/src/fast_wait.rs` | 시각만 보며 도는 기다림을 실행하지 않고 건너뛴다 |
| `host-wasm/src/host.rs` | 위 둘을 wasm import `host_*`와 export `esp32sim_host_*`로 잇는다 |
| `host-wasm/src/lib.rs` | 패키지가 쓰는 나머지 export: 켜기, 돌리기, 시리얼, Wi-Fi. NAT은 원본의 `wasm/src/nat.rs`를 그대로 가져다 쓴다 |
| `npm/src/` | JS API. 오류, 시간 조각, 시리얼, Wi-Fi 설정 |
| `tools/wasm-build-host.sh` | Chrome 84에서도 열리는 wasm을 `npm/dist/`에 만든다 |

## 규칙

### 콜백 안에서 다시 부르기

- `host_*` 안에서는 `HostPort`를 받는 함수만 부른다. 인자의 타입은 `host-wasm/src/host.rs`에 있다.
- `Emu`를 받는 함수는 부르지 않는다. `esp32sim_run`이 `&mut Emu`를 쥐고 있어 Rust의 규칙이 깨진다. `npm/src/chip.ts`가 이런 호출을 막고, `Esp32Sim`은 그 전에 오류를 내거나 다음 1 ms 조각으로 미룬다.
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

### SPI

- SPI2, SPI3의 전송 하나를 `host_spi(sclk, mosi, miso, low, tx, tx_len, rx, rx_len)`로 한 번 알린다. 핀이 없으면 -1이다. `rx`는 0xff로 채워져 온다.
- `low`는 지금 LOW를 내는 모든 핀의 비트다. 부품은 자기 CS가 들어 있을 때만 답한다. CS를 내린 `host_pin`이 전송보다 먼저 온다.
- 긴 데이터는 펌웨어가 여러 전송으로 나눈다. CS가 LOW인 동안을 하나로 본다.
- SCLK와 MOSI의 변화는 알리지 않는다.

### UART1, UART2

- 보낸 바이트를 하나씩 `host_uart(cycle, pins, baud, byte)`로 알린다. `pins`는 TX가 이어진 핀의 비트다. 속도를 설정하지 않았으면 `baud`가 0이다.
- 부품은 `esp32sim_host_uart(port, pin, baud, ptr, len)`로 보낸다. 핀마다 바이트에 10비트의 시간을 두고 순서대로 넣는다. 그래서 128바이트 FIFO가 넘치지 않는다.
- 칩의 속도와 3% 넘게 다르면 프레임 오류만 난다.

### DAC

- 전압이 바뀔 때 `host_dac(cycle, pin, millivolts)`로 알린다. 꺼지면 -1이다. RTC 영역이라 칩을 리셋해도 이어진다.

### Wi-Fi 상태(`esp32sim_wifi_state`)

| 값 | 패키지의 이름 | 뜻 |
| --- | --- | --- |
| 0 | `off` | 붙지 않았거나, 끊겼거나, 받은 주소를 잃었다(게스트가 DHCP DISCOVER, DECLINE, RELEASE를 보냈다) |
| 1 | `connecting` | 인증을 시작했고 게스트가 아직 주소를 쓰지 않는다 |
| 2 | `wrong_password` | 4단계 인증의 MIC가 맞지 않아 끊겼거나, WPA2 이웃 공유기에 인증을 보냈다. 다음 인증까지 유지한다 |
| 3 | `connected` | DHCP로 빌린 주소를 게스트가 쓰기 시작했다 |
| 4 | `unknown_ssid` | 붙어 있지 않을 때 이름을 정해 찾았는데 그런 공유기도 이웃 공유기도 없다. 맞는 이름을 찾거나 인증을 시작할 때까지 유지한다 |

- 3이 되는 때는 빌린 주소로 첫 ARP나 IPv4 프레임을 보냈을 때와 DHCP ACK에서 990 ms가 지났을 때 가운데 먼저인 쪽이다. 게스트는 ACK를 받은 뒤 약 1초 동안 ARP로 주소를 확인하고, 그동안 `isconnected()`는 `False`다. MicroPython v1.29.0에서 3은 `isconnected()`가 `True`가 되기 약 10 ms 안의 앞이었다(시작 시각을 바꾼 접속 48번에서 2.0~9.2 ms). 990 ms는 잰 값이고 펌웨어 소스로 확인하지 않았다.
- MicroPython은 스스로 다시 접속한다. 그래서 내 공유기의 비밀번호가 틀리면 상태 2는 약 2.4초만 이어지고 1로 돌아간다. 화면이 "비밀번호 틀림"을 계속 보이려면 쓰는 쪽이 기억한다.
- 이웃 공유기는 인증에 답하지 않는다. 게스트의 `status()`는 비밀번호가 틀린 때와 같은 202가 된다. 상태 2는 인증을 보낸 때 오므로 202보다 약 3.5초 빠르고 바뀌지 않는다. 비밀번호를 비우면 게스트가 인증을 보내지 않아 0에 머문다. `secure=0`인 이웃에 접속해도 0에 머문다(코드로 확인).
- 이름이 틀리면 인증을 시작하지 않는다. ESP-IDF가 접속하기 전에 이름을 적어 보내는 검색(probe request)으로 안다. MicroPython v1.29.0에서 확인했다.
- 고정 IP와 이더넷 중계에서는 1에 머문다. DHCP 임대로만 3을 판정하기 때문이다. 접속하기 전에 정한 고정 IP는 실행으로 확인했다(`isconnected()`가 `True`여도 1이다). 접속한 뒤에 고정 IP로 바꾸면 통신이 되어도 0이 되고, 주소를 빌리고 약 1초 안에 바꾸면 3이 된다. 이더넷 중계는 코드로 확인했고 실행하지 않았다.

### 짧은 `sleep_ms` 건너뛰기

MicroPython의 `sleep_ms`는 남은 시간이 FreeRTOS 틱(10 ms) 하나보다 짧으면 쉬지 않고 `mp_hal_delay_us`에서 `esp_timer_get_time()`을 되풀이해 부른다. `sleep_us`는 처음부터 그렇다. 이 함수는 TIMG0의 LACT를 읽는다. 다른 코어가 쉬는 동안 `fast_wait.rs`가 이 구간을 건너뛴다.

1. LACT의 UPDATE 쓰기가 가까이 세 번 이어지면 루프 한 바퀴를 값의 구간으로 실행한다. 펌웨어의 주소나 명령 모양은 보지 않는다.
2. LACT가 어느 값까지 늘어도 비교의 결과가 바뀌지 않고 같은 상태로 돌아오며, 바퀴마다 달라지는 레지스터를 새로 쓰면 그때까지는 돌기만 하는 것이다. 결과가 바뀌는 비교에 닿으면 나가는 비교가 아니어도 구간을 그 앞으로 줄인다. 앞 바퀴와 LACT가 같은지 묻는 비교만 예외로 두 갈래를 다 확인한다.
3. 증명한 만큼 시각을 옮긴다. `WAITI`로 쉬는 코어와 같은 길을 쓰므로 장치의 다음 일, 두 코어의 CCOMPARE, `run`의 끝에서 멈춘다. 그때 인터럽트가 걸렸거나 메모리가 바뀌었으면 증명을 버리고 실행한다.
4. 마지막 두 바퀴 넘게는 실제로 실행한다. 루프가 스스로 나간다.

다음을 만나면 건너뛰지 않고 그대로 실행한다. 느릴 뿐 결과는 같다.

- 메모리 쓰기, LACT가 아닌 장치 레지스터(GPIO 등), CCOUNT, 모르는 명령
- 도는 수를 세는 등 앞 바퀴의 값을 이어 쓰는 루프. 앞 바퀴에서 읽은 LACT의 LO만 예외다
- 시각에 따라 갈래가 바뀌는 곳. 바뀌기 전과 후는 따로 건너뛴다. `mp_hal_delay_us`는 남은 시간이 150 us보다 짧으면 처리기를 부르지 않으므로 그 경계에서 한 번 끊긴다
- 다른 코어가 일하는 중, 마스크된 인터럽트가 걸린 중, 분석기(`esp32sim_observer`)가 붙은 때

그래서 `time_pulse_us`, `while True: pass`, 계산은 빨라지지 않는다. CCOUNT를 읽으며 도는 기다림도 그대로다.

건너뛰면 루프가 시각을 읽는 순간이 달라진다. 끈 것과 비교해 잰 값이다. 증명한 상한이 아니다.

- 핀의 폭 하나와 `ticks_us`의 차이 하나: 4 us 안(`npm/test/wait.test.ts`)
- 기다림이 이어지면 쌓인다: `sleep_ms(3)`과 `sleep_us(700)`을 번갈아 24번 했을 때 9.8 us, `wait.test.ts`의 I2C 프로그램(기다림 23번)에서 13.0 us

루프 도중에 인터럽트가 걸리면 그때 레지스터에 남은 시각은 건너뛰기 전에 읽은 값이다. 그 값으로 하는 비교의 결과는 새로 읽은 값으로 한 것과 같다(아래의 예외를 뺀다). 그래서 `sleep_us`와 `sleep_ms` 중에 온 IRQ의 Python 처리기는 끈 것과 같은 쪽(기다림 안이나 뒤)에서 돈다. 끝나기 약 157~151 us 전(`sleep_us(1500)`에서 잰 띠)에 온 것은 어느 쪽이든 될 수 있다. 끈 것도 같은 띠에서 갈린다.

남은 차이가 둘 있고, 둘 다 LACT를 직접 폴링하는 기계어만 해당한다. 하나는 앞 바퀴에서 읽은 시각을 정해진 값과 견주는 루프다. 그 비교가 바뀌는 순간에 인터럽트가 함께 오면 옛 쪽 갈래로 갈 수 있다. 만든 상태로만 재현했고, `mp_hal_delay_us`와 ESP-IDF의 `esp_timer`는 그런 비교를 하지 않는다.

다른 하나는 이렇다. ISR이 직접 쓰는 메모리를 LACT와 함께 폴링하는 기계어에서, 루프가 그 메모리를 보고 시각을 다시 읽지 않은 채 나가면 옛 시각이 루프 밖에 남는다. MicroPython v1.29.0의 Python 코드로는 닿는 길을 찾지 못했다. `Pin.irq`와 `Timer`의 ISR은 처리기를 예약만 하고, 바이트코드 루프와 시험한 `native`, `viper` 루프는 건너뛰지 않는다.

시뮬레이터 1초의 CPU 시간(Node, 12코어, 부하 14~34, 2초씩 번갈아 세 번 잰 중앙값)과 실행한 명령 수:

| `while True: time.sleep_ms(n)` | 전 | 후 |
| --- | --- | --- |
| 1 | 2.26초(160.2M) | 0.22초(7.0M) |
| 5 | 2.24초(160.2M) | 0.10초(2.3M) |
| 10 | 2.24초(160.2M) | 0.09초(1.7M) |
| 20 | 0.21초(12.1M) | 0.05초(1.0M) |
| 50 | 0.12초(5.4M) | 0.05초(0.8M) |

20과 50의 앞 값은 틱과의 위상에 따라 달라진다. 앱에서는 2.12초와 1.04초로 잰 적이 있다.

이 표는 Wi-Fi와 MCPWM을 끄고 잰 값이다. 둘 중 하나가 켜지면 한 번에 옮기는 시각이 512사이클 이하로 줄어 효과가 작아진다. 켠 상태의 속도는 재지 않았다.

## 한계

### 잠들기

MicroPython v1.29.0으로 확인했다.

- `machine.lightsleep(ms)`는 된다. 원본에는 없어 이 저장소가 더했다. 깨어나 다음 줄을 이어서 돌고 변수와 핀이 남는다. `lightsleep(1000)`은 약 1 ms 이르게 깬다. ESP-IDF가 깨는 데 드는 시간을 미리 빼는데, 에뮬레이터는 곧바로 깨기 때문이다.
- **Wi-Fi를 켠 채 `lightsleep`을 쉬지 않고 되풀이하면 멈췄다가 약 1초 뒤 재부팅할 수 있다.** 20 ms씩 되풀이했을 때 50번을 넘기지 못했다. 두 코어의 교착이다.
  1. 깨면 두 코어가 함께 돌고, core 0의 Wi-Fi가 RF를 켜며 PHY의 lock(`phy_init.c`의 `s_phy_int_mux`)을 잡았다 놓기를 되풀이한다.
  2. 그 사이에 core 1이 다시 자려고 `esp_ipc_isr_stall_other_cpu`로 core 0을 세운다. lock을 쥔 채 설 수 있다.
  3. core 1은 깨어나 PLL을 켜려고 `ram_chip_i2c_writeReg`에서 같은 lock을 기다린다. RTC watchdog이 재부팅한다.
- 원인은 에뮬레이터가 아니라 ESP-IDF에 있다고 본다. `esp_light_sleep_start`는 코어를 세우기 전에 esp_timer와 RTC 시각의 lock만 미리 잡고, 나머지는 할 일(IDF-5257)로 적어 두었다(v5.5.2 `sleep_modes.c`). 실물에서 나는지, 얼마나 자주 나는지는 확인하지 않았다.
- 피하는 방법은 셋이다. ESP-IDF는 첫째를 권한다. 20 ms씩 되풀이해 첫째는 300번, 나머지는 400번을 마쳤다.
  - `w.active(False)`로 Wi-Fi를 끈다.
  - `w.config(pm=network.WLAN.PM_NONE)`으로 RF를 켜 둔다.
  - 깬 뒤 다시 자기 전에 `time.sleep_ms(10)`을 둔다. RF를 켜는 일이 끝나기를 기다릴 뿐이라 언제나 막는다고 할 수는 없다.
- `machine.deepsleep(ms)`는 된다. `rst:0x5 (DEEPSLEEP_RESET)`으로 다시 켜지고 `reset_cause()`는 4(`DEEPSLEEP_RESET`), `wake_reason()`은 4(`TIMER_WAKE`)다. `RTC().memory()`의 내용도 남는다.
- `deepsleep` 동안 부품에는 잠들기 직전의 핀 상태와 Wi-Fi 상태가 이어진다. 실물은 `hold`하지 않은 핀을 놓는다. PWM은 그 순간의 값에 멈춘다. 깨면서 리셋될 때 핀이 입력으로, Wi-Fi가 `off`로 바뀐다.
- `lightsleep` 동안 PWM, UART, 타이머, Wi-Fi가 멈춘다. 핀은 그 순간의 값을 지킨다. 부품이 `sendUart`로 보낸 바이트는 사라진다.
- 깨우는 것은 타이머와 EXT0뿐이다. EXT0은 `lightsleep`으로만 실행했다.

### 인터럽트 watchdog

인터럽트를 막고 멈춘 코드가 core 1에 있으면(MicroPython은 core 1에서 돈다) `Guru Meditation Error: Core 1 panic'ed (Interrupt wdt timeout on CPU1)`과 레지스터가 나오지 않고, 0.3초가 아니라 약 0.9초 뒤 `rst:0x8 (TG1WDT_SYS_RESET)`으로 재부팅한다. `reset_cause()`는 실물처럼 `WDT_RESET`이다.

두 코어는 명령을 64개(네이티브) 또는 256개(wasm)씩 번갈아 돈다. 같은 인터럽트를 받은 core 0이 상태를 먼저 지워 core 1이 원인을 잘못 읽고, 두 코어가 서로를 기다린다(IDF v5.5.4 `esp_system/port/soc/esp32/highint_hdl.S`, `esp_system/port/panic_handler.c`). `esp-soc/src/machine.rs`의 `QUANTUM`을 1로 바꾼 빌드에서는 panic이 나온다. 느려지고 원본의 golden이 달라지므로 바꾸지 않았다.

### 그 밖

- SPI는 전송 단위다. 비트의 시각, 속도, 모드, 비트 순서(`firstbit`)는 부품에 알리지 않고, 전송 시간은 0이다.
- 터치는 부품에 이어지지 않는다. DAC의 코사인 발생기는 꺼진 것으로 알린다.
- UART가 보낸 바이트는 FIFO에 쓴 때 알린다. 비트의 시각은 없다. 시리얼(REPL)은 UART0만이다.
- 입력을 넣지 않은 핀은 풀을 따른다. 풀이 없으면 1로 읽힌다. 실물은 정해지지 않은 값이다. 회로가 정하는 값은 켠 뒤 바로 넣는다.
- 펌웨어가 레지스터를 써서 바꾼 핀의 알림 시각은 CPU 256사이클 단위다. 코어가 한 번에 256사이클씩 돌고, 알림에는 그 차례가 시작된 시각이 붙는다. 그래서 두 알림 사이의 폭이 실제보다 80 MHz에서 최대 3.2 us, 160 MHz에서 1.6 us, 240 MHz에서 약 1.1 us 짧거나 길다. 예: 80 MHz에서 60.8 us인 LOW가 57.6~63.9 us로 온다. 짧은 폭을 재는 부품은 이만큼 여유를 둔다.
  - 단위를 64로 줄이지 않은 이유: 쉬지 않는 코드의 CPU 시간이 16~17% 늘고(계산 루프 1.93 → 2.26초, GPIO 반복 2.26 → 2.62초, 네 번 잰 평균), 두 코어가 번갈아 도는 순서가 바뀐다.
- PWM 폭은 주기의 1/65535까지 어긋난다. MicroPython의 `freq=1000`은 나눗수 때문에 998.4 Hz다.
- 접속할 공유기는 하나이고 채널은 6이다. 이름과 비밀번호에 쉼표와 줄바꿈을 쓸 수 없다.
- I2C 전송 시간이 버스 속도를 따르지 않는다. 100 kHz로 20바이트를 쓰면 게스트가 잰 시간이 50~70 us다. 실물은 계산으로 약 1.9 ms다.
- 쉬지 않는 계산은 컴퓨터에 따라 실제 시간보다 느리다. i9-14900KF의 Node 24에서 시뮬레이터 1초에 0.86~1.70초의 CPU 시간이 들었다([EX282](experiments.md#ex282)). 짧은 `sleep_ms`는 위의 건너뛰기가 맡는다.
- JIT이 메모리를 직접 읽고 쓰는 대신 처음 도는 코드는 조금 느려졌다. 같은 컴퓨터에서 켜서 프롬프트까지 0.40초가 0.45초가 됐다. 여러 스레드를 더한 CPU 시간은 0.62초가 0.84초가 됐다(세 번의 중앙값). 오래 도는 계산에서 얻는 것이 더 크다.
- wasm에 함수 이름이 없다. panic의 스택에는 번호만 나온다.
- 실물 ESP32와 비교하지 않았다. 레지스터 값은 ESP-IDF v5.5.4 헤더를 따른다. 비교할 프로그램과 에뮬레이터의 결과는 [examples/devkit-check](../examples/devkit-check/README.md)에 있다.

## npm의 wasm이 별도 crate인 이유

원본의 `wasm/`은 `esp32sim_new`가 이름으로 칩을 고르므로 일곱 칩과 그 보드가 모두 들어간다. 패키지는 classic만 쓴다.

| | `wasm/`에 `host-board`를 켠 것 | `host-wasm/` |
| --- | --- | --- |
| wasm | 5,091,855바이트 | 1,828,687바이트 |
| `gzip -9` | 1,559,266바이트 | 595,188바이트 |

- 같은 MicroPython 프로그램(GPIO, 네오픽셀, I2C, PWM, 파일, 계산, Wi-Fi 접속, `machine.reset`)을 10.2초 돌린 결과가 같다. 비교한 것은 사이클, 명령 수, 시리얼, 부품 알림, flash다.
- `wasm/`의 같은 이름 함수와 답이나 메시지가 다른 곳은 다음뿐이다.
  - `esp32sim_new`: `host`가 아닌 보드와, 0이나 4 MiB가 아닌 PSRAM에 null이다. `wasm/`은 PSRAM 크기가 맞지 않으면 PSRAM 없이 켠다.
  - `esp32sim_observer`: `irq-latency`만 받는다. 다른 이름은 로그 없이 1이다.
  - `esp32sim_in_text`: UTF-8이 아니면 버린다. `wasm/`은 빈 메시지로 넣는다.
  - 로그: 공유기를 켤 때의 `virtual AP …`와, ROM을 넣지 않고 켤 때의 `no mask ROM loaded`가 없다. 오류 로그의 문구도 일부 다르다.
  - `esp32sim_out_*`: 켤 때의 `board`와 리셋 때의 `emu` 메시지가 없다. 패키지는 UART0의 출력만 읽는다.
- 원본의 파일에 칩별 feature를 두는 방법은 쓰지 않았다. `wasm/src/`의 파일 여섯 개에 조건이 들어가 원본을 합칠 때마다 충돌할 자리가 된다.
- `host-wasm`은 다른 crate를 wasm32에서만 의존한다. 그냥 의존하면 `cargo test --workspace`가 원본의 시험까지 `host-board`를 켜고 돌린다.

## 원본에서 고친 곳

새 파일은 맨 위의 표와 `npm/`, `tools/host-wasm-test.mjs`, `tools/host-wasm-chrome-test.mjs`, `tools/test-in-app.sh`, `GLOSSARY.md`, `docs/agents/`다. 나머지는 원본 파일에 더한 것이다.

보드를 잇는 자리. 다른 보드에서는 빈 함수나 bool 검사만 남는다. Wi-Fi 상태 추적은 예외로 아래에 따로 적는다.

| 파일 | 고친 것 | 이유 |
| --- | --- | --- |
| `esp-soc/src/board.rs` | `PadState`, `BoardModel` 끝의 `uses_pad_states`, `pad_states`, `gpio_in_read`, `open_drain_pins`, `dac_outputs` | 원본의 알림은 출력 값만 준다. 입력, 풀, 열린 드레인, 읽은 핀, DAC의 전압을 알 수 없다 |
| `esp32/src/bus.rs` | 위 함수를 부르는 곳, `report_pads` | GPIO, RTC_IO, SENS의 DAC 설정, IO_MUX, LEDC 쓰기 뒤와 리셋 뒤에 알린다 |
| `esp32/src/periph.rs` | `pad_state`, `open_drain_pins` | 풀과 LEDC의 멈춤까지 본 핀 상태, PAD_DRIVER가 켜진 핀 |
| `esp-periph/src/i2c.rs` | `I2cDevice::set_route` | 부품이 어느 핀에 이어졌는지 안다 |
| `esp32/src/board/mod.rs`, `esp32/Cargo.toml`, `Cargo.toml` | 모듈, feature, `host-wasm` crate 등록 | |

Wi-Fi 상태 추적. feature와 보드에 상관없이 가상 공유기를 쓰는 모든 칩에서 돈다. 읽기만 하는 값이라 공유기의 답과 게스트가 보는 동작은 그대로다.

| 파일 | 고친 것 |
| --- | --- |
| `esp-soc/src/wifi.rs` | `WifiState`, `StationLink::wifi_state`, `follow_station`, `follow_probe`, `bad_mic`, `address_due_us`와 그것을 정하는 `net_step`, `station_tx`, 이웃 공유기에 보낸 인증을 보는 `route_station_tx` |
| `esp-soc/src/net.rs` | `leased`: DHCP 메시지로 임대 여부를 안다 |
| `esp-soc/src/wifi/tests.rs` | 접속 상태의 시험. 원본의 `dhcp_discover`는 메시지 종류를 받는 `dhcp_message`로 나눴다 |

짧은 기다림 건너뛰기. feature를 끄면 `TIMED_WAIT`가 false라 묻는 코드가 컴파일에서 빠진다. 기본 wasm의 import, export와 golden은 그대로다. 다만 `machine.rs`의 함수가 다르게 최적화되어 바이트까지 같지는 않다(271바이트 작다).

| 파일 | 고친 것 | 이유 |
| --- | --- | --- |
| `esp-soc/src/soc.rs`, `machine.rs` | `Soc::TIMED_WAIT`, `timed_wait`와 그것을 묻는 곳 | 바쁜 코어 하나를 쉬는 코어처럼 지나가게 한다 |
| `esp32/src/soc.rs`, `bus.rs`, `lib.rs` | 위 함수의 구현, `peek`, `lact_tick`, 메모리 쓰기 횟수 | |
| `esp32/src/fast_mem.rs` | `published`가 쓰기 횟수를 센다 | JIT 코드는 받은 표로 버스를 부르지 않고 메모리에 쓴다 |
| `esp32/src/bus.rs`, `lib.rs`, `soc.rs` | wasm에서 `fast_mem`을 막은 `cfg`를 지웠다 | 계산하는 코드의 CPU 시간이 18~50% 줄었다([EX282](experiments.md#ex282)) |
| `esp32/src/pin_function.rs`(새 파일), `periph.rs`의 `matrix_pad`, `direct_signal`, `input_enabled`, `rtc_pads` 공개 범위 | `esp32sim_host_pin_function`이 부르는 `Peripherals::pin_function` | 핀이 이어진 주변장치를 읽는다 |
| `esp32/src/timers.rs`, `periph.rs`, `esp-periph/src/timg.rs` | `lact`, `apb_divider`, `divisor`의 공개 범위 | 증명이 LACT의 값과 속도를 읽는다 |

결함 수정. feature와 상관없이 classic ESP32 전체에 적용된다. golden은 RTC 보정에서만 바뀌었다. `hello-classic`, `wifi-softap-classic`, `wifi-apsta-classic`의 콘솔에서 크리스털 경고가 없어졌고, `cli/tests/classic_psram_idf.rs`의 명령 수가 줄었다.

| 파일 | 고치기 전 | 고친 뒤 |
| --- | --- | --- |
| `esp32/src/periph.rs` | 열린 드레인 핀이 1을 내면 1로 읽힌다 | 선을 놓는다. 값은 바깥 신호와 풀이 정한다 |
| `esp32/src/periph.rs`, `adc.rs` | GPIO 0, 2, 4, 12~15, 25~27, 32, 33의 RTC_IO 풀을 보지 않는다 | 게스트가 그 패드의 RTC_IO를 쓴 뒤로 RUE, RDE를 따른다. 그 전에는 IO_MUX를 따른다 |
| `esp32/src/adc.rs` | RTC_IO의 리셋 값이 0이다 | 풀과 구동 세기의 리셋 값을 넣는다 |
| `esp32/src/adc.rs` | 11 dB 감쇠에서 전압을 끝까지 직선으로 바꾼다. 펌웨어는 2880부터 보정표로 되돌리므로 2.5 V 위를 낮게 읽고 3.3 V가 4095가 아니라 3920이다 | 2880부터 같은 보정표를 거꾸로 찾는다. 약 3.13 V부터 4095다 |
| `esp32/src/periph.rs` | GPIO_FUNC_OUT_SEL이 257~511이면 panic한다 | 핀을 몰지 않는다 |
| `esp32/src/timers.rs` | RTC 보정이 클럭 선택(`TIMG_RTC_CALI_CLK_SEL`)을 보지 않는다. 크리스털을 스스로 찾는 펌웨어(MicroPython)가 40 MHz를 26 MHz로 알아 `deepsleep`이 정한 시간의 0.65배에 깬다 | 고른 클럭의 주기로 답한다. 32 kHz 크리스털은 없는 것으로 답한다 |
| `esp32/src/timers.rs`, `periph.rs` | 타이머 그룹의 watchdog(MWDT)이 돌지 않는다. `machine.WDT`에 먹이를 주지 않아도, 인터럽트를 막고 멈춰도 재부팅하지 않는다 | 네 단계의 인터럽트와 리셋을 낸다. 부팅 중에만 도는 FLASHBOOT_MOD_EN은 없다 |
| `esp32/src/sleep.rs`, `bus.rs`, `soc.rs`, `periph.rs` | light sleep이 없다. `machine.lightsleep`이 깨지 않고 약 1초 뒤 RTC watchdog이 재부팅한다 | 코어와 디지털 주변장치를 세우고 RTC만 간다. RTC 타이머나 EXT0이 깨우면 멈춘 곳부터 잇는다. light sleep에서도 코어가 계속 돈다고 본 `tests/deep_sleep.rs`의 시험 하나를 고쳤다 |
| `esp-soc/src/wifi.rs`, `nat.rs` | 스테이션이 공유기를 떠나도 NAT의 연결이 120초 남는다. 응답을 닫지 않고 Wi-Fi를 껐다 켜기를 되풀이하면 새 접속이 막힌다 | 떠날 때 연결을 모두 닫고 호스트에 알린다. 게스트가 끝까지 보내고 닫은 연결은 강제(`TCP_CLOSE`의 flags 1)로 끊지 않는다. ESP-IDF도 이때 소켓을 버린다(MicroPython v1.29.0에서 `ECONNABORTED`로 확인). 다른 칩에도 적용된다 |
| `esp-soc/src/nat.rs` | 120초 동안 조용한 TCP 연결을 게스트에 알리지 않고 지운다. 메시지를 기다리는 프로그램(MQTT)이 오류 없이 메시지를 잃는다. 서버가 닫는 때에는 시각을 갱신하지 않는다 | 양쪽이 열린 연결만 2시간 4분으로 늘린다(RFC 5382 REQ-5). 연결 중이거나 한쪽이 닫은 연결은 120초 그대로다. RFC는 한쪽만 닫은 연결도 2시간 4분으로 두지만, 그렇게 늘리면 열고 닫기를 되풀이하는 게스트가 64개의 표를 채워 새 연결이 막힌다. 서버의 FIN을 보내면 그때부터 120초를 센다. 다른 칩에도 적용된다 |
| `esp32/src/wifi.rs` | 받은 프레임을 DMA 버퍼에 쓸 때 페이지 버전을 올리지 않는다. 그 페이지의 코드를 번역해 두었으면 옛 명령이 돈다. 실제 펌웨어에서 본 적은 없다 | 다른 DMA와 같이 `written`을 부른다 |
| `esp-periph/src/ledc.rs`, `esp32/src/ledc.rs`, `periph.rs` | `ledc_stop` 뒤 핀을 놓는다 | IDLE_LV로 계속 몬다(TRM v5.9 표 6.9-1) |

`docs/socket-board.md`의 GPIO 절은 위 풀의 규칙에 맞춰 고쳤다. `docs/README.md`에는 연결 두 줄을 더했다. `AGENTS.md`에는 맨 앞에 이 저장소의 작업 규칙을 더했다. 원본의 절은 그대로다. `README.md`는 이 저장소의 변경을 중심으로 새로 썼다.

`.gitattributes`의 `* -text`는 줄 끝 문자의 변환을 막는다. golden은 게스트가 낸 CR까지 비교한다. `.gitignore`는 `npm/`의 결과물을 뺀다. `.github/workflows/ci.yml`에는 건너뛸 경로, 예약 실행, 손으로 실행, 시험 단계의 LTO 끄기를, `release.yml`에는 npm 게시를 더했다. `host.yml`과 `docs.yml`은 새 파일이다([CI](#ci)). `pages.yml`은 지웠다. 이 저장소는 GitHub Pages를 쓰지 않는다.

## 원본을 다시 합치기

원본의 기준 커밋이 `main`의 조상이므로 보통의 병합으로 된다.

```sh
git remote add upstream https://github.com/mikroverk/esp32sim.git   # 처음 한 번
git config remote.upstream.tagOpt --no-tags                         # 원본의 v* 태그를 받지 않는다
git fetch upstream main
git switch -c chore/merge-upstream
git merge upstream/main
```

1. 충돌을 푼다. 위 두 표의 파일이 대상이다. 원본이 같은 결함을 고쳤으면 원본 것을 쓰고 이쪽 시험은 남긴다. 원본이 `pages.yml`을 고쳐 충돌하면 지운 채로 둔다. `README.md`가 충돌하면 이쪽 것을 쓰고, 원본에 외부 코드가 늘었으면 라이선스 표에 더한다. `AGENTS.md`가 충돌하면 맨 앞의 한글 절을 남기고 나머지는 원본을 따른다.
2. `BoardModel`과 `I2cDevice`에 원본이 함수를 더했으면 이쪽 함수를 그 뒤로 옮긴다.
3. `web/wasm/jit.mjs`가 바뀌었으면 `npm/src/jit.ts`에 같은 변경을 넣는다. 이 파일은 통계를 뺀 사본이다.
4. 원본이 `wasm/src/`의 `lib.rs`, `machine.rs`, `s3.rs`(`esp32sim_wifi`, `_wifi_nearby`)에서 classic의 켜기, `run_slice`, Wi-Fi를 고쳤으면 `host-wasm/src/lib.rs`에 옮긴다. `host-wasm/build.rs`는 `wasm/build.rs`와 같은 링크 설정을 쓴다. `nat.rs`가 `Emu`의 새 필드에 기대면 컴파일이 실패하므로 그때 맞춘다.
5. 충돌이 나지 않은 곳도 본다. 원본이 메모리에 쓰는 길을 새로 냈으면 `fast_wait.rs`의 `writes`가 그것을 세는지 확인한다. 세지 않으면 메모리가 바뀐 뒤에도 기다림을 건너뛴다. 확인할 필요를 없애는 방법은 느려져 넣지 않았다([EX283](experiments.md#ex283)).
6. [CONTRIBUTING.md](../CONTRIBUTING.md)의 검사, `host.yml`의 검사, `npm run verify --prefix npm`을 모두 돌린다. 원본의 변경이 아닌 golden 변화는 없어야 한다.
7. 이 문서와 `README.md`의 기준 커밋을 새 커밋으로 바꾼다. 병합 커밋을 squash나 rebase로 없애지 않는다. 원본이 부모로 남아 있어야 다음 병합이 된다.

## 검사와 게시

`npm run verify`는 다음을 차례로 하고 하나라도 실패하면 멈춘다. `npm publish`가 먼저 이것을 부르므로 옛 wasm을 게시할 수 없다.

1. `tools/wasm-build-host.sh`: wasm을 새로 만든다.
2. `npm run build`: JS와 타입을 만든다.
3. `tools/host-wasm-test.mjs`: import와 export의 이름, null과 잘못된 값.
4. `tools/host-wasm-chrome-test.mjs`: Chromium 84에서 컴파일하고 워커에서 연다. 브라우저 경로는 `ESP32SIM_CHROME84`로 준다. 없거나 84가 아니면 실패한다.
5. `npm run test:dist`: 실제 MicroPython으로 부품과의 약속을 시험한다.

`host.yml`은 4를 하지 않는다. 5의 펌웨어와 ROM은 받으므로 `npm test`로 돌린다. 게시하는 `release.yml`은 Chromium 84를 받아 1~5를 모두 한다.

### CI

바뀐 파일에 따라 도는 워크플로가 다르다.

| push에서 바뀐 것 | 도는 것 |
| --- | --- |
| `docs/`와 `*.md`만 | `docs.yml` |
| `npm/`과 host 빌드, 시험 스크립트까지만 | `host.yml` |
| 그 밖의 파일이 하나라도 있음 | `ci.yml`, `host.yml` |

- 건너뛸 경로를 적는 방식이다. 새 폴더는 적지 않아도 모두 검사된다.
- push 하나에서 바뀐 파일만 본다. **칩 코드의 `ci`가 실패한 뒤 문서만 push하면 마지막 커밋에는 실패가 보이지 않는다.** 게시할 때는 `tools/host-ci-gate.mjs`가 앞 커밋의 실행까지 찾아 막는다([태그로 게시](#태그로-게시)).
- Rust 시험은 `CARGO_PROFILE_RELEASE_LTO=off`로 빌드한다. 시험 파일 180여 개를 하나씩 fat LTO로 묶는 시간이 시험보다 길었다. 같은 컴퓨터(6 job)에서 빌드가 298초에서 102초로 줄었다. CI에서는 아직 재지 않았다. 배포하는 CLI와 wasm은 그대로 fat LTO로 빌드한다.
- `ci.yml`과 `host.yml`은 날마다 18:17 UTC에 `main`에서도 돈다.

### 같은 wasm 만들기

`tools/wasm-build-host.sh`는 같은 소스에서 같은 바이트의 wasm을 만든다. 끝에 크기와 SHA-256을 찍고, 게시할 때는 `release.yml`의 "검사하고 게시" 단계의 로그에 남는다. 받은 파일과 대조하려면:

```sh
sha256sum node_modules/@cp949/esp32sim/dist/esp32sim.wasm
```

- Rust는 스크립트의 `RUST`가 정한 버전을 쓴다. 없으면 `rustup`으로 받는다. 저장소의 다른 빌드와 시험은 최신 stable을 쓴다.
- Binaryen은 `npm/package-lock.json`이, crate는 `Cargo.lock`이 고정한다.
- 소스와 cargo의 폴더는 고정한 이름으로 바꿔 넣는다. 표준 라이브러리의 경로는 `/rustc/<커밋>`으로 맞춘다.
- Linux x86_64에서만 확인했다. macOS와 arm64에서 같은지는 모른다.

0.1.0과 0.1.1은 Rust 소스와 컴파일러(1.100.1)가 같지만 wasm이 다르다. 0.1.0을 만든 컴퓨터에는 `rust-src`가 있어 표준 라이브러리의 panic 위치 일부가 `/rustc/library/…`로, 0.1.1을 만든 CI에는 없어 `/rustc/<커밋>/library/…`로 들어갔다. 지금 스크립트는 `rust-src`가 있든 없든 CI와 같은 경로를 넣는다.

| 버전 | 크기(바이트) | SHA-256 |
| --- | --- | --- |
| 0.1.0 | 5,082,496 | `7e79a46593ac7d802d45ef2f2e69cbde330548b50aba772d6209f409a3b875f8` |
| 0.1.1 | 5,082,880 | `8522def9ed42b3a78f570669a6a8cdd0ed4eaaa41c0f78bd7e0b678e2c187025` |
| 0.1.2 | 1,850,877 | `0a959f87add656ddf00786384353ee0a967aab91e7b129a543d23457188f8d9a` |
| 0.2.0 | 1,851,555 | `8bdc55f93b26f8518eff8818a5e48d04876710b0c5082901a5dad0f256a8fba4` |
| 0.2.1 | 1,852,009 | `645698af6f44e12e570fb35db11b1001730a57dbc9bf663f56af67022aa4b5aa` |

Rust 버전을 올리는 방법:

1. `tools/wasm-build-host.sh`의 `RUST`를 새 버전으로 바꾼다.
2. `npm run verify --prefix npm`을 돌린다. 새 컴파일러가 Chrome 84에 없는 wasm 기능을 넣으면 Chromium 84 시험이 실패한다.
3. wasm이 바뀌므로 버전 올리기만 따로 커밋한다. 다음 게시부터 들어간다.

### 게시하기 전에 앱에서 시험

게시한 버전은 되돌릴 수 없으므로 쓰는 쪽 앱의 시험을 먼저 돌린다. 앱을 임시 폴더에 복사하고 그 안의 패키지를 `npm pack`의 결과로 바꾼다. 원래 앱을 가리키는 링크가 있으면 멈춘다. 시험이 절대 경로로 쓰는 파일은 막지 못한다.

```sh
sh tools/wasm-build-host.sh && npm run build --prefix npm
sh tools/test-in-app.sh <앱 저장소> <package.json이 있는 하위 폴더> npx vitest run
```

1. `main`의 `ci`가 통과했는지 본다. "Host board wasm" 단계의 로그에 있는 SHA-256이 위 명령이 찍은 값과 같아야 한다. 다르면 앱에서 시험한 파일과 게시할 파일이 다르다.
2. 앱의 시험이 실패하면 앱이 지금 쓰는 버전으로도 같은 시험이 실패하는지 본다. 실제 시계를 재는 시험은 바쁜 컴퓨터에서 흔들린다.

### 버전과 변경 기록

- 0.x에서 쓰던 코드를 고쳐야 하는 변경은 가운데 숫자를, 그 밖에는 끝 숫자를 올린다.
- [npm/CHANGELOG.md](../npm/CHANGELOG.md)에 `## <버전>` 절을 더한다. 없으면 `npm publish`가 멈춘다. 실행 결과가 달라지는 수정은 빠뜨리지 않는다.

### 태그로 게시

`npm-v<버전>` 태그를 push하면 `.github/workflows/release.yml`의 `npm` job이 게시한다. npm 토큰 없이 trusted publishing(OIDC)으로 인증하고 provenance를 함께 올린다. 저장소 루트의 `main`에서:

```sh
(cd npm && npm version patch --no-git-tag-version)
git commit -m "chore(npm): $(node -p "require('./npm/package.json').version") 게시를 준비한다" npm/package.json npm/package-lock.json
git tag "npm-v$(node -p "require('./npm/package.json').version")"
git push origin main "npm-v$(node -p "require('./npm/package.json').version")"
```

- `main`만 push하면 게시하지 않는다.
- 태그의 커밋이 `main`에 없거나, 태그가 `npm/package.json`의 `version`과 다르거나, `CHANGELOG.md`에 그 버전이 없거나, `verify`가 실패하면 게시하지 않는다.
- `ci.yml`이나 `host.yml`이 통과하지 않았어도 게시하지 않는다. `tools/host-ci-gate.mjs`가 태그의 커밋과 검사 대상 파일이 같은 조상 커밋의 실행을 찾아 가장 최근 것으로 판정한다. 날마다 도는 실행이 실패해도 막힌다.
- 도는 중이면 45분까지 기다린다. 실행이 없으면 5분 뒤 실패한다. 막히면 `gh workflow run <파일> -R cp949/esp32sim --ref main`으로 통과시킨 뒤 실패한 `npm` job을 다시 돌린다.
- `v*` 태그는 에뮬레이터의 바이너리를 만드는 다른 태그다. Cargo 버전을 따르므로 npm 버전에 쓰지 않는다.
- npmjs.com의 `@cp949/esp32sim` 설정에 trusted publisher로 저장소 `cp949/esp32sim`과 워크플로 파일 `release.yml`이 등록돼 있어야 한다. 파일 이름을 바꾸면 등록도 바꾼다.

### 손으로 게시

워크플로를 쓸 수 없을 때 저장소 루트에서 한다. 먼저 `npm login`이 필요하다.

```sh
npm ci --prefix npm
node tools/host-ci-gate.mjs origin/main              # 실패하면 게시하지 않는다. gh의 로그인이 필요하다
tools/fetch-micropython.sh && tools/fetch-rom-elfs.sh web/wasm/fw
export ESP32SIM_CHROME84=/경로/chrome-linux/chrome   # 받는 곳은 tools/host-wasm-chrome-test.mjs의 머리
(cd npm && npm version patch --no-git-tag-version)
sh tools/wasm-build-host.sh                          # npm pack은 wasm을 만들지 않는다. 옛 파일이 있으면 그 크기를 보인다
(cd npm && npm pack --dry-run)                       # dist의 wasm, js, d.ts와 LICENSE, LICENSE-ADC, README.md, CHANGELOG.md, package.json만 있어야 한다
(cd npm && npm publish)
```

### 게시할 때 주의할 점

- 공개 저장소인 npmjs.org에 올라간다.
- **게시한 버전은 되돌릴 수 없다.** 같은 번호로 다시 올릴 수도 없다.
- **`npm publish 파일.tgz`와 `ignore-scripts` 설정은 변경 기록 검사와 `verify`를 건너뛴다.** 폴더에서 게시하고, 먼저 `npm config get ignore-scripts`가 `false`인지 본다.
- wasm에 Apache-2.0 부분이 있어 `license`는 `MIT AND Apache-2.0`이다. 새 외부 코드나 데이터가 들어오면 `npm/README.md`의 라이선스 절도 고친다.
