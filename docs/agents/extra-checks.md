# 검사 명령

변경 영역별로 실행할 명령이다. 언제 어디까지 돌리는지는 [검증 게이트](./workflow-shared.md#검증-게이트)가 정한다. 모두 저장소 루트에서 실행한다. 전체 목록은 [ci.yml](../../.github/workflows/ci.yml)과 [host.yml](../../.github/workflows/host.yml)이다.

## 준비

새 clone에서 한 번 한다.

```sh
rustup update stable && rustup target add wasm32-unknown-unknown
npm ci --prefix npm
tools/fetch-demo-assets.sh --no-linux   # ROM, MicroPython, ESP32-P4 이미지를 web/wasm/fw/에 받는다
```

`ESP32SIM_ROM_DIR`은 절대 경로로 준다. `cargo test`는 크레이트마다 다른 폴더에서 돈다.

## 문서

```sh
git diff --check
node tools/check-evidence-privacy.mjs
```

- 고친 문서의 상대 링크와 `#제목` 링크가 있는 곳을 가리키는지 확인한다.
- 개인정보 검사는 Git이 추적하는 `docs/evidence/`만 본다. 다른 문서와 새 파일은 직접 확인한다.

## Rust

Clippy. `host-board`를 켠 코드는 아래 두 줄에서만 검사된다.

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --release --target wasm32-unknown-unknown -p esp32sim-wasm --features jit-tests -- -D warnings
cargo clippy -p esp32 --all-targets --features host-board -- -D warnings
cargo clippy --release --target wasm32-unknown-unknown -p esp32sim-host-wasm -- -D warnings
```

시험. 첫 줄은 golden을 포함하고, `host-board`의 시험은 둘째 줄에서만 돈다.

```sh
ESP32SIM_ROM_DIR=$PWD/web/wasm/fw cargo test --release --workspace -- --include-ignored --skip external_
cargo test --release -p esp32 --features host-board
```

- WSL2의 `networkingMode=mirrored`에서는 `nat::tests::udp_datagrams_over_the_mtu_are_dropped_both_ways`가 실패한다. loopback이 1,472바이트를 넘는 UDP를 버리기 때문이다. 실패가 이것 하나면 CI 결과로 판정하고 보고에 적는다.
- 앞에 `CARGO_PROFILE_RELEASE_LTO=off CARGO_TARGET_DIR=target/lto-off`를 붙이면 빌드가 짧다. CI도 LTO를 끄고 돌린다. 폴더를 나누지 않으면 다른 빌드와 번갈아 다시 컴파일한다. 속도를 잴 때는 끄지 않는다.
- `cargo test`는 실패한 시험 파일에서 멈춘다. 나머지까지 보려면 `--` 앞에 `--no-fail-fast`를 붙인다.
- 원본의 wasm이나 JIT을 고쳤으면 `tools/wasm-build.sh`와 `tools/wasm-jit-test.sh`도 돌린다.

## npm 패키지와 host wasm

```sh
sh tools/wasm-build-host.sh        # Rust를 고쳤거나 npm/dist/esp32sim.wasm이 없을 때
node tools/host-wasm-test.mjs
npm test --prefix npm
```

`npm test`는 wasm을 다시 만들지 않는다. Rust를 고치고 첫 줄을 빼면 옛 wasm을 시험한다.

게시 전 검사는 위의 전부에 Chromium 84를 더한다. 받는 곳은 `tools/host-wasm-chrome-test.mjs`의 머리에 있다.

```sh
ESP32SIM_CHROME84=/경로/chrome-linux/chrome npm run verify --prefix npm
```

빌드 스크립트, Rust 버전, Binaryen, `npm/src/`의 worker 동작, `package.json`의 진입점을 바꾸면 게시하지 않아도 실행한다. 최신 Node와 브라우저는 새 wasm 기능을 받아들여 이 결함을 찾지 못한다.

게시를 막는 `tools/host-ci-gate.mjs`나 워크플로의 `paths-ignore`를 고치면 `node --test tools/host-ci-gate.test.mjs`를 돌린다.

## 재현 가능한 빌드

`tools/wasm-build-host.sh`, `Cargo.lock`, `npm/package-lock.json`을 바꾸면 [같은 wasm 만들기](../host-board.md#같은-wasm-만들기)의 조건을 확인한다. 같은 커밋의 로컬 SHA-256과 CI 로그의 SHA-256이 같아야 한다.

## 속도

버스, `device_set!`, 인터럽트 연결, tick마다 도는 코드를 고치면 [CONTRIBUTING.md](../../CONTRIBUTING.md)의 "Speed"대로 main과 비교한다. 다른 작업이 도는 컴퓨터에서 잰 값은 부하를 함께 적고, 차이가 흔들림보다 작으면 결론을 내지 않는다.

## CI 확인

push한 뒤 결과를 확인한다. 바뀐 파일에 따라 도는 워크플로가 다르다([CI](../host-board.md#ci)). push하지 않은 변경에 CI 통과를 적지 않는다.

```sh
gh run list -R cp949/esp32sim -L 5
gh run view <실행 ID> -R cp949/esp32sim --log-failed
```
