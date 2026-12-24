#!/bin/sh
# 게시하기 전에 npm/의 패키지로 쓰는 쪽 앱의 시험을 돌린다. 앱은 사본에서만 돌리고 원래 폴더는 고치지 않는다.
#   sh tools/wasm-build-host.sh && npm run build --prefix npm
#   sh tools/test-in-app.sh <앱 저장소> <package.json이 있는 하위 폴더> <명령…>
#   예: sh tools/test-in-app.sh ../my-app apps/main npx vitest run
# 앱의 의존성은 미리 설치돼 있어야 한다. package.json의 버전 범위는 보지 않는다.
# 명령이 절대 경로로 쓰는 파일은 막지 못한다.
set -e
[ $# -ge 3 ] || { sed -n '2,7s/^# \{0,1\}//p' "$0" >&2; exit 2; }
REPO=$(cd "$(dirname "$0")/.." && pwd -P)
APP=$(cd "$1" && pwd -P); SUB=$2; shift 2
[ -f "$REPO/npm/dist/esp32sim.wasm" ] || { echo "npm/dist/esp32sim.wasm이 없습니다. 먼저 실행하세요: sh tools/wasm-build-host.sh" >&2; exit 1; }
# mktemp은 따로 부른다. `cd "$(mktemp -d)"`로 합치면 mktemp이 실패해도 멈추지 않고 TMP가 지금 폴더가 되어 trap이 그 폴더를 지운다.
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT; trap 'exit 1' HUP INT TERM
TMP=$(cd "$TMP" && pwd -P)
case "$TMP/" in "$APP/"*) echo "임시 폴더가 앱 안에 있습니다. TMPDIR을 앱 밖으로 바꾸세요: $TMP" >&2; exit 1 ;; esac
mkdir "$TMP/app" "$TMP/new"
(cd "$REPO/npm" && npm pack --silent --pack-destination "$TMP" >/dev/null)
tar xzf "$TMP"/*.tgz -C "$TMP/new"
# Vite가 미리 묶어 둔 의존성은 뺀다. lockfile이 같으면 다시 묶지 않아 옛 패키지를 시험하게 된다.
# 파이프에서는 앞의 실패가 묻힌다. 시험 파일이 빠진 채 통과하지 않게 따로 남긴다.
{ tar cf - -C "$APP" --exclude=./.git --exclude=node_modules/.vite . || : > "$TMP/copy-failed"; } | tar xf - -C "$TMP/app"
[ ! -e "$TMP/copy-failed" ] || { echo "앱을 다 복사하지 못했습니다: $APP" >&2; exit 1; }
# 원래 앱을 가리키는 링크가 사본에 남으면 시험이 그 링크로 원래 파일을 고칠 수 있다.
LINKS=$(find "$TMP/app" -type l -exec readlink -f {} + | APP="$APP" awk 'index($0 "/", ENVIRON["APP"] "/") == 1')
[ -z "$LINKS" ] || { printf '사본의 심볼릭 링크가 원래 앱을 가리킵니다:\n%s\n' "$LINKS" >&2; exit 1; }
# 심볼릭 링크를 따라간 끝이 사본 밖이면 앱 밖의 폴더를 지우게 되므로 멈춘다.
PKG=$(cd "$TMP/app/$SUB/node_modules/@cp949/esp32sim" && pwd -P)
case "$PKG" in "$TMP/app/"*) ;; *) echo "패키지가 사본 밖에 있습니다: $PKG" >&2; exit 1 ;; esac
rm -rf "$PKG"; mv "$TMP/new/package" "$PKG"
if command -v sha256sum >/dev/null 2>&1; then SHA=$(sha256sum < "$PKG/dist/esp32sim.wasm"); else SHA=$(shasum -a 256 < "$PKG/dist/esp32sim.wasm"); fi
echo "시험하는 wasm: SHA-256 ${SHA%% *}"
cd "$TMP/app/$SUB"
"$@"
