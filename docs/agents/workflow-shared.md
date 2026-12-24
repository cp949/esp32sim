# 공통 워크플로 계약

[qq-workflow](./qq-workflow.md)와 [roadmap-workflow](./roadmap-workflow.md)가 공유하는 실행 계약이다. 각 흐름의 절차와 산출물은 각 문서가 소유한다. 레인 선택은 [AGENTS.md](../../AGENTS.md)의 "작업 레인"이 소유한다.

## DELTA 크기 규칙

qq-workflow에 맞는 크기인지, roadmap-workflow의 DELTA 하나가 알맞은지 판정한다. 기준은 변경 diff의 추가+삭제 줄 수다.

- 목표: 1,000줄 이하.
- 상한: 2,000줄. 1,000줄을 조금 넘는다는 이유로 나누지 않는다.
- 하한: 검증 가능한 완료 조건이 1개 이상이어야 한다. 못 미치면 앞뒤 작업에 합친다.
- 측정: `git diff <기준 커밋> --shortstat`과 새 파일 `wc -l`의 합. 시험을 포함한다.
- 제외: `Cargo.lock`, `npm/package-lock.json`, `tests/golden/`, `docs/evidence/`의 결과 파일, 생성한 파일.

상한을 넘을 때의 처리는 각 흐름 문서가 정한다. 원본을 합치는 작업에는 이 규칙을 적용하지 않는다.

## Git 규칙

### 브랜치의 역할

| 브랜치 | 역할 |
| --- | --- |
| `main` | 게시하는 기준. `npm-v*` 태그의 커밋은 여기 있어야 한다 |
| `dev` | 끝난 작업을 모으는 곳. `main`보다 앞설 수 있고 뒤처지면 안 된다 |
| `<커밋 타입>/<작업 slug>` | 작업 하나의 임시 브랜치. 예: `feat/spi-parts` |

### 작업 브랜치

계획 승인 직후 `dev`에서 만든다.

```bash
git status --short                                  # 깨끗해야 한다
git switch dev 2>/dev/null || git switch -c dev main   # dev가 없으면 main에서 만든다
git merge --ff-only main                            # main에 직접 들어간 커밋(게시 준비 등)을 따라잡는다
git rev-parse dev                                   # 착수 커밋
git switch -c <커밋 타입>/<작업 slug>
```

- `git status --short`에 이번 작업이 아닌 변경이 있으면 멈추고 보고한다. 기존 변경은 사용자 작업으로 보고 보존한다.
- `git merge --ff-only main`이 실패하면 `dev`와 `main`이 갈라진 것이다. 멈추고 보고한다.
- 작업 브랜치에서는 필요할 때마다 커밋한다. `git add`는 이번 작업의 파일 경로를 지정한다. `git add -A`, `git add .`를 쓰지 않는다.
- 이어받는 작업은 기존 작업 브랜치와 `01-계획.md`의 착수 커밋을 그대로 쓴다.

### 착수 커밋

- 값: 작업 브랜치를 만든 시점의 `git rev-parse dev`. 전체 40자.
- 기록 위치: `01-계획.md`의 `착수 커밋` 절. 한 번 적고 바꾸지 않는다.
- 용도: 작업 브랜치 전체 변경의 비교 기준. `origin/dev`나 `dev`의 현재 위치와 비교하지 않는다.
- 값을 잃어버렸으면 `git merge-base dev <작업 브랜치>`로 다시 구한다.
- roadmap-workflow에는 두 값이 더 있다. 둘 다 작업 브랜치의 `HEAD`를 기록한다.
  - `DELTA 착수 커밋`: DELTA 파일에 적는다. DELTA 리뷰와 크기 측정의 기준이다.
  - `RD 착수 커밋`: RD 파일에 적는다. 첫 DELTA의 착수 시점이며 RD 통합 리뷰의 기준이다.

### 리뷰 대상 diff

리뷰는 기준 커밋과 작업 트리를 비교한다. 커밋하지 않은 변경도 포함한다.

```bash
git diff <기준 커밋>      # 기준 커밋 이후의 모든 변경(미커밋 포함)
git status --short       # untracked 파일
```

- 기준 커밋은 qq-workflow가 착수 커밋, DELTA 리뷰가 `DELTA 착수 커밋`, RD 통합 리뷰가 `RD 착수 커밋`이다.
- `git diff`는 untracked 파일을 보여주지 않는다. 리뷰어에게 목록을 함께 넘기고 전문을 읽게 한다.

### 병합

완료 조건 대조, 리뷰, `dev` 병합 직전 검증을 통과하면 묻지 않고 병합한다.

1. `git switch dev`
2. `git merge --squash <작업 브랜치>`
3. 변경을 논리 단위로 커밋한다. 기본은 커밋 1개다. 서로 독립인 변경이 섞였으면 경로를 지정해 나눈다.
4. `git diff dev <작업 브랜치> --stat`이 비었는지 확인한 뒤 `git branch -D <작업 브랜치>`로 지운다. squash 병합은 작업 브랜치를 병합된 것으로 표시하지 않아 `-d`는 실패한다.
5. `git status --short`가 깨끗한지 확인한다.

**원본을 합치는 브랜치(`chore/merge-upstream`)는 squash하지 않는다.** 병합 커밋이 원본의 커밋을 부모로 가져야 다음 병합에서 공통 조상을 찾는다. `git merge --no-ff --no-edit chore/merge-upstream`으로 `dev`에 넣는다. 절차는 [원본을 다시 합치기](../host-board.md#원본을-다시-합치기)를 따른다.

`dev`를 `main`에 넣을 때는 `git switch main && git merge --ff-only dev`를 쓴다. 게시 준비처럼 `main`에 직접 커밋할 때는 `dev`를 먼저 `main`에 넣고, 커밋한 뒤 `dev`에서 `git merge --ff-only main`을 한다. `dev`가 앞선 채 `main`에 커밋하면 두 브랜치가 갈라진다.

### 승인 경계

| 묻지 않고 한다 | 사용자가 그 세션에서 지시한 경우에만 한다 |
| --- | --- |
| `dev`가 없을 때 로컬에 만들기 | 모든 브랜치의 push, PR 생성 |
| 작업 브랜치 생성, 커밋, 삭제 | `main`의 커밋과 병합 |
| `dev`로 병합 | 태그 만들기. `npm-v*` 태그의 push는 되돌릴 수 없는 게시다 |
| 이 저장소의 이슈 조회 | 원본 저장소에 쓰기 |

이슈의 생성과 수정은 사용자가 요청했거나 승인한 계획에 있을 때 한다.

### 금지

- 편집기를 여는 git 명령(`git rebase -i`, `-m` 없는 `git commit`, `--no-edit` 없는 `git merge`). 입력 없이 조용히 성공할 수 있다.
- `dev`와 `main`에 들어간 커밋을 고치는 것. 수정은 새 커밋으로 한다.
- `git reset --hard`, `git stash`, 강제 push, 넓은 범위의 `git clean`. `git clean -xd`는 받아 둔 ROM과 `_works/`, `_tmp/`까지 지운다.
- worktree 생성. 사용자가 그 세션에서 요청한 경우만 예외다.

## 작업 폴더 보관

작업 폴더는 `_works/<yyyyMMdd>-<seq>-<한글작업명>/`이다. Git이 추적하지 않는다.

- `<seq>`는 두 자리다. `_works/`와 `_works/_completed/`의 같은 날짜 폴더를 모두 보고 정한다.
- 작업이 끝나면 묻지 않고 `_works/_completed/`로 옮긴다. `dev` 병합과 결과 기록을 마친 뒤, 완료 보고 직전에 한다.
- 명령: `mkdir -p _works/_completed && mv -n _works/<작업 폴더> _works/_completed/`. 같은 이름이 이미 있으면 옮기지 않고 보고한다.
- 리뷰 게이트에서 멈췄거나 병합하지 않았으면 옮기지 않는다.
- 폴더 인자는 앞부분만 줘도 `_works/` 직속에서 하나로 정해지면 그 폴더로 본다. 없거나 둘 이상이면 후보를 출력하고 멈춘다. 완료한 폴더는 `_works/_completed/<작업 폴더>` 전체 경로로 지정한다.

`_works/`는 이 컴퓨터에만 있다. 남겨야 할 결정과 근거는 병합 전에 `docs/`, 주석, 커밋 메시지로 옮긴다.

## 검증 게이트

명령은 [검사 명령](./extra-checks.md)에 있다. 변경 영역에 해당하는 행만 돌린다.

| 시점 | 바꾼 것 | 검증 |
| --- | --- | --- |
| 구현 중 | 전부 | 계획서의 검증 명령. 고친 파일의 시험만 돌린다. 예: `cargo test --release -p esp32 --features host-board fast_wait` |
| `dev` 병합 직전 | 문서만 | 문서 검사 |
| `dev` 병합 직전 | Rust | Clippy 네 가지와 Rust 시험 두 가지. golden을 포함한다 |
| `dev` 병합 직전 | `host` 보드에 닿는 Rust, `npm/`, `tools/*host*` | 위에 더해 npm 패키지와 host wasm |
| `dev` push 직전 | `npm/`, host wasm | Chromium 84를 포함한 `npm run verify --prefix npm` |
| push 뒤 | 전부 | CI 결과 확인 |

- `host` 보드에 닿는 Rust는 `host-wasm`, `esp32`, `wasm/src/nat.rs`와 이들이 쓰는 `esp-soc`, `esp-periph`, `emu-core`, `xtensa-lx7`이다.
- Rust 시험을 바뀐 크레이트로 좁히지 않는다. 공용 크레이트의 변경이 다른 칩의 golden을 바꿀 수 있다.
- 리뷰를 맡은 쪽에는 시험 실행을 시키지 않는다. 소스, 검색, diff를 읽는 대조로 본다.
- 실패가 있으면 기존 실패와 이번 변경이 만든 실패를 구분하고, 성공으로 보고하지 않는다.
- 의도하지 않은 `Cargo.lock`, `npm/package-lock.json` 변경이 없는지 `git status --short`로 본다.

golden이 바뀌면 다시 만들기 전에 멈춘다. 원인과 바뀐 파일을 사용자에게 보고하고, 의도한 변경이라는 답을 받은 뒤 `UPDATE_GOLDENS=1`을 쓴다. 승인한 계획에 그 golden이 적혀 있으면 묻지 않는다.

## 원본 파일을 고칠 때

- 새 파일이나 `host-board` feature 뒤에서 할 수 있으면 그렇게 한다. 원본 파일에는 부르는 곳만 둔다.
- 원본 파일을 고치면 같은 커밋에서 [원본에서 고친 곳](../host-board.md#원본에서-고친-곳)의 표를 맞춘다. 원본을 합칠 때 이 표로 충돌을 푼다.
- 결함을 고치기 전에 원본이 이미 고쳤는지 `mikroverk/esp32sim`의 main과 열린 PR을 본다. 있으면 계획서에 번호를 적고 그 방식을 따를지 정한다.

## 시험 정리

구현을 마친 뒤 리뷰에 넘기기 전에 한다. 기준은 [완료 전 정리](./testing.md#완료-전-정리)다.

- 리뷰 수정으로 시험을 더하거나 고쳤으면 그 뒤에도 한 번 한다.
- 정리한 시험 파일만 1회 돌린다.
- 새로 더한 시험의 제목을 기록한다. 지우거나 합친 시험마다 보호하던 약속과 대체 검증을 한 줄로 남긴다. 없으면 "정리 대상 없음"과 확인한 파일을 적는다.
- 기록 위치는 qq가 `01-계획.md`의 `결정` 절, roadmap이 DELTA 파일의 `결과` 절이다.

## 리뷰 기록 규칙

심각도:

- `blocker`: 진행하면 잘못된 결과나 사고로 이어진다. 요구사항 오해, 범위 충돌, 데이터 손실, 보안, 원격 쓰기, 사용자 결정 필요.
- `major`: 기능 결함, 회귀, 결함을 놓치게 만드는 검증 누락.
- `minor`: 이름, 문구, 문서 간 불일치, 중복이거나 약한 시험.

기록:

- 형식은 [REVIEW-NN.md](./templates/REVIEW-NN.md)를 따른다. 재리뷰는 다음 번호로 새 파일을 만들고 앞 파일을 고치지 않는다.
- 발견마다 위치, 문제, 조치만 적는다. 문제없음을 확인한 내역은 적지 않는다.
- blocker와 major는 고치고 같은 범위를 다시 검증한다. 다음 리뷰는 고친 영역으로 한정한다.
- minor는 고치거나, 고치지 않는 이유를 한 줄로 적는다.
- `남은 위험`은 비워 두지 않는다. 없으면 어디를 확인했는지 적는다.

## 독립 리뷰

결함은 구현한 대화를 모르는 읽기 전용 리뷰어나 새 세션이 찾는다.

- diff 범위, 참고 지침서, `AGENTS.md`와 [글쓰기 지침](./writing-styles.md)을 준다.
- 계획서의 목적과 완료 조건은 주지 않는다. 계획의 사각지대를 물려받지 않기 위해서다.
- 다음을 확인하게 한다.
  - 콜백 안에서 `Emu`를 다시 부르는 길이 생겼는지([콜백 안에서 다시 부르기](../host-board.md#콜백-안에서-다시-부르기)).
  - 게스트가 정하는 값이 panic, 끝나지 않는 반복, 큰 할당으로 이어지는지.
  - `host-board`를 끈 빌드와 다른 칩의 동작이 바뀌는지.
- 결과는 파일 경로, 줄 번호, 근거와 함께 받는다.
- 완료 조건 대조는 구현한 쪽이 직접 한다.
