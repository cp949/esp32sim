#!/bin/sh
# npm 패키지의 wasm(host-wasm/: classic ESP32와 host 보드)을 Chrome 84에서도 컴파일되게 빌드한다. web/wasm/은 건드리지 않는다.
#   npm ci --prefix npm            (처음 한 번: Binaryen)
#   sh tools/wasm-build-host.sh    -> npm/dist/esp32sim.wasm
#   node tools/host-wasm-test.mjs
set -e
cd "$(dirname "$0")/.."
WASM_OPT_BIN=npm/node_modules/.bin/wasm-opt
[ -x "$WASM_OPT_BIN" ] || { echo "Binaryen(wasm-opt)이 없습니다. 먼저 실행하세요: npm ci --prefix npm" >&2; exit 1; }
# 같은 소스에서 어디서나 같은 wasm이 나오게 버전을 고정한다. 올리는 방법은 docs/host-board.md의 "같은 wasm 만들기"에 있다.
RUST=1.100.1
rustup target list --installed --toolchain "$RUST" 2>/dev/null | grep -q wasm32-unknown-unknown \
  || rustup toolchain install "$RUST" --profile minimal --target wasm32-unknown-unknown
# tools/wasm-build.sh와 같은 이유로 rustup의 도구를 쓴다
RUSTC="$(rustup which --toolchain "$RUST" rustc)"; export RUSTC
CARGO="$(rustup which --toolchain "$RUST" cargo)"
DYLD_FALLBACK_LIBRARY_PATH="$(dirname "$(dirname "$RUSTC")")/lib${DYLD_FALLBACK_LIBRARY_PATH:+:$DYLD_FALLBACK_LIBRARY_PATH}"; export DYLD_FALLBACK_LIBRARY_PATH
# mvp에서 시작해 Chrome 84에 있는 기능만 켠다. Rust의 기본값에는 그 뒤에 나온 reference-types와 multivalue가 있다.
RUSTFLAGS="-Cllvm-args=-inline-threshold=2000 -Ctarget-cpu=mvp -Ctarget-feature=+bulk-memory,+sign-ext,+nontrapping-fptoint,+mutable-globals"; export RUSTFLAGS
# panic 위치에 소스 경로가 남는다. 게시하는 파일에 빌드한 컴퓨터의 계정 이름과 폴더가 들지 않게 바꾼다.
# rustc는 겹치는 것 가운데 뒤의 것을 쓰므로 좁은 경로를 뒤에 둔다.
# 표준 라이브러리의 경로는 rust-src가 없으면 /rustc/<커밋>이고 있으면 설치한 폴더다. 앞의 것으로 맞춰 같은 wasm이 나오게 한다.
RUST_COMMIT="$("$RUSTC" -vV | sed -n 's/^commit-hash: //p')"
RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$HOME=~ --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$("$RUSTC" --print sysroot)/lib/rustlib/src/rust=/rustc/$RUST_COMMIT --remap-path-prefix=$PWD=/esp32sim"
. ./tools/wasm-rustflags.sh
CARGO_TARGET_DIR=target/host-wasm; export CARGO_TARGET_DIR
"$CARGO" build --locked --release --target wasm32-unknown-unknown -p esp32sim-host-wasm
# 미리 컴파일된 표준 라이브러리에는 새 표기가 남는다. 같은 기능만 켜고 다시 써서 없앤다. 함수 이름(name 절)도 빠진다.
mkdir -p npm/dist
"$WASM_OPT_BIN" --mvp-features --enable-bulk-memory --enable-sign-ext --enable-nontrapping-float-to-int --enable-mutable-globals \
  -o npm/dist/esp32sim.wasm target/host-wasm/wasm32-unknown-unknown/release/esp32sim_host_wasm.wasm
# 게시 로그에 남는다. 쓰는 쪽이 받은 파일과 대조한다. macOS에는 sha256sum이 없다.
if command -v sha256sum >/dev/null 2>&1; then SHA=$(sha256sum < npm/dist/esp32sim.wasm); else SHA=$(shasum -a 256 < npm/dist/esp32sim.wasm); fi
echo "npm/dist/esp32sim.wasm: $(wc -c < npm/dist/esp32sim.wasm | tr -d ' ')바이트, SHA-256 ${SHA%% *}, Rust $RUST"
