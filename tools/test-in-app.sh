#!/bin/sh
# 게시하기 전에 npm/의 패키지로 쓰는 쪽 앱의 시험을 돌린다. 앱은 사본에서만 돌리고 원래 폴더는 고치지 않는다.
#   sh tools/wasm-build-host.sh && npm run build --prefix npm
#   sh tools/test-in-app.sh <앱 저장소> <package.json이 있는 하위 폴더> <명령…>
#   예: sh tools/test-in-app.sh ../my-app apps/main npx vitest run
# 앱의 의존성은 미리 설치돼 있어야 한다. package.json의 버전 범위는 보지 않는다.
set -e
[ $# -ge 3 ] || { sed -n '2,6s/^# \{0,1\}//p' "$0" >&2; exit 2; }
REPO=$(cd "$(dirname "$0")/.." && pwd -P)
APP=$(cd "$1" && pwd -P); SUB=$2; shift 2
[ -f "$REPO/npm/dist/esp32sim.wasm" ] || { echo "npm/dist/esp32sim.wasm이 없습니다. 먼저 실행하세요: sh tools/wasm-build-host.sh" >&2; exit 1; }
TMP=$(cd "$(mktemp -d)" && pwd -P); trap 'rm -rf "$TMP"' EXIT; trap 'exit 1' INT TERM
mkdir "$TMP/app" "$TMP/new"
(cd "$REPO/npm" && npm pack --silent --pack-destination "$TMP" >/dev/null)
tar xzf "$TMP"/*.tgz -C "$TMP/new"
tar cf - -C "$APP" --exclude=./.git . | tar xf - -C "$TMP/app"
# 심볼릭 링크를 따라간 끝이 사본 밖이면 원래 앱을 고치게 되므로 멈춘다.
PKG=$(cd "$TMP/app/$SUB/node_modules/@cp949/esp32sim" && pwd -P)
case "$PKG" in "$TMP/app/"*) ;; *) echo "패키지가 사본 밖에 있습니다: $PKG" >&2; exit 1 ;; esac
rm -rf "$PKG"; mv "$TMP/new/package" "$PKG"
if command -v sha256sum >/dev/null 2>&1; then SHA=$(sha256sum < "$PKG/dist/esp32sim.wasm"); else SHA=$(shasum -a 256 < "$PKG/dist/esp32sim.wasm"); fi
echo "시험하는 wasm: SHA-256 ${SHA%% *}"
cd "$TMP/app/$SUB"
"$@"
