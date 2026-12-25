# 변경 기록

버전 규칙: 0.x에서 쓰던 코드를 고쳐야 하는 변경은 가운데 숫자를, 그 밖에는 끝 숫자를 올린다. 실행 결과가 달라지는 수정은 끝 숫자를 올리고 여기에 적는다.

## 0.2.1

- 결과가 달라진다: `wifiState`의 `connected`가 게스트의 `isconnected()`가 `True`가 되기 바로 앞에 온다. 전에는 DHCP로 주소를 받은 때라 약 1초 빨랐다.
- 결과가 달라진다: `nearby`의 공유기에 접속하면 `wrong_password`다. 전에는 `unknown_ssid`였다. 게스트의 `status()`는 전과 같은 202다.
- 결과가 달라진다: 조용한 TCP 연결을 120초가 아니라 2시간 4분 뒤에 정리한다. 양쪽이 열린 연결에만 해당한다. 칩은 그동안 서버가 보낸 것을 받는다.

## 0.2.0

- 고쳐야 할 수 있다: `WifiState`에 `unknown_ssid`가 늘었다. 접속하려는 이름의 공유기가 없으면 온다. 전에는 `off`였다. 상태를 빠짐없이 나누는 코드는 갈래를 더해야 한다.

## 0.1.2

- 결과가 달라진다: `machine.deepsleep(ms)`이 정한 시간에 깬다. 전에는 0.65배에 깼다. 부팅할 때 나오던 크리스털 경고 두 줄도 없어졌다.
- 결과가 달라진다: `machine.WDT`에 먹이를 주지 않으면 정한 시간에 재부팅한다. 인터럽트를 막고 약 0.3초 넘게 멈춘 코드도 재부팅한다.
- 쉬지 않는 계산의 CPU 시간이 약 절반이 됐다(정수, 부동소수점, 문자열. 네오픽셀 계산은 18% 감소). 실행 결과와 시각은 같다.
- 결과가 달라진다: `machine.lightsleep(ms)`이 깨어나 다음 줄을 이어서 돈다. 전에는 약 1초 뒤 재부팅했다. Wi-Fi를 켠 채 되풀이하면 아직 재부팅할 수 있다.
- Wi-Fi가 끊기면 열린 TCP와 UDP 연결이 모두 닫히고 `takeNet`에 `TCP_CLOSE`, `UDP_CLOSE`가 온다. 펌웨어가 끝까지 보내고 닫은 연결이면 `TCP_CLOSE`의 flags가 0이고, 그 밖에는 1이다. 전에는 응답을 닫지 않고 Wi-Fi를 껐다 켜기를 되풀이하면 새 접속이 막혔다.
- 새 콜백 묶음 `net`: 게스트의 이름 찾기와 TCP 연결을 `NameQuery`, `TcpSocket`으로 받는다. `takeNet`과 `sendNet`의 바이너리 기록을 다루지 않아도 된다. 둘은 그대로 쓸 수 있다.
- 새 함수 `pinFunction(pin)`: 핀이 GPIO, PWM, I2C, SPI, UART, RMT 가운데 무엇에 이어졌는지 읽는다.
- 새 함수 `schedule(nanos, callback)`: 예약을 몇 개든 맡기고 취소할 수 있다. `setDue`는 그대로다.
- 새 오류 `Esp32BrokenError`: 에뮬레이터가 망가져 새로 만들어야 할 때 던진다. 부품의 콜백이 던진 오류와 가릴 수 있다. 앞서 던지던 `WebAssembly.RuntimeError`의 하위 클래스다.
- 새 콜백 `spiTransfer`: `machine.SPI`의 전송을 핀, 보낸 바이트와 함께 알리고 받을 바이트를 돌려받는다. 없어도 된다.
- 새 콜백 `onUart`와 함수 `sendUart`: `machine.UART(1)`, `UART(2)`를 부품에 잇는다. 없어도 된다.
- 새 콜백 `onDac`: `machine.DAC`의 전압이 바뀔 때 알린다. 없어도 된다.
- `esp32sim.wasm`이 5.08MB에서 1.85MB로 줄었다(`gzip -9`로 1.56MB에서 0.61MB). 패키지가 쓰지 않는 칩을 뺐다.
- 에뮬레이터의 원본 `mikroverk/esp32sim`을 `7b6559d7`까지 합쳤다.
- `onLog`에 오던 `… no NAT in the browser` 줄이 없어졌다. 이 패키지에서는 사실과 달랐다.

## 0.1.1

- 동작은 0.1.0과 같다. GitHub Actions에서 게시하고 provenance를 붙인다.

## 0.1.0

- 첫 버전.
