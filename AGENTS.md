# 이 저장소의 작업 규칙

이 절은 `cp949/esp32sim`에만 있는 규칙이다. 아래의 영어 절은 원본 `mikroverk/esp32sim`의 규칙이고 함께 적용한다. 브랜치, 병합, 승인이 서로 다르면 이 절을 따른다.

- 이 저장소가 원본에서 바꾼 것은 [README.md](README.md), 파일별 이유와 원본 병합, npm 게시 절차는 [docs/host-board.md](docs/host-board.md)에 있다.
- 작업 문서에는 도구 이름보다 실행할 동작과 판정 기준을 쓴다.

## Agent skills

### Issue tracker

이슈는 `cp949/esp32sim` GitHub Issues에 둔다. `gh`에는 항상 `-R cp949/esp32sim`을 붙인다. [이슈 추적](docs/agents/issue-tracker.md)

### Triage labels

상태 라벨 5개와 `bug`, `enhancement` 분류를 쓴다. [분류 라벨](docs/agents/triage-labels.md)

### Domain docs

에뮬레이터, `host` 보드, npm 패키지가 한 컨텍스트를 공유한다. 용어는 [GLOSSARY.md](GLOSSARY.md)에 있다. [도메인 문서 규칙](docs/agents/domain.md)

## 글, 시험, 검사

- 주석과 문서를 쓸 때: [글쓰기 지침](docs/agents/writing-styles.md). 문서를 둘 위치도 여기서 정한다.
- 시험을 쓰거나 고칠 때: [시험 작성과 유지](docs/agents/testing.md)
- 변경 영역별 명령: [검사 명령](docs/agents/extra-checks.md)
- 원본 파일을 고칠 때: [원본 파일을 고칠 때](docs/agents/workflow-shared.md#원본-파일을-고칠-때). `docs/host-board.md`의 표를 같은 커밋에서 맞춘다.

## 브랜치와 커밋

- 레인을 승인받은 작업은 `dev`에서 만든 임시 브랜치에서 한다. 절차는 [공통 워크플로](docs/agents/workflow-shared.md#git-규칙)를 따른다.
- 레인 없는 작은 변경은 `dev`나 작업 브랜치에서 한다. 변경에 해당하는 파일만 커밋한다.
- `main`의 커밋과 병합, push, 태그, 게시는 그 행동을 승인받은 경우에만 한다. 전체 목록은 [승인 경계](docs/agents/workflow-shared.md#승인-경계)에 있다.

## 작업 레인

| 레인 | 적용 범위 |
| --- | --- |
| [qq-workflow](docs/agents/qq-workflow.md) | 독립 결과 하나, DELTA 하나 규모 |
| [roadmap-workflow](docs/agents/roadmap-workflow.md) | 결과 단위(RD)를 나눠 검증할 더 큰 작업 |

- 사용자가 레인을 지정하면 그 절차와 템플릿을 따른다. 레인 없이 워크플로를 요청하면 예상 변경 범위에 맞춰 고른다.
- 워크플로를 요청하지 않은 변경에는 레인과 작업 폴더를 만들지 않는다.

# Checks before a pull request

- Run what CI runs, with the newest stable Rust (`rustup update stable`): CI lints and tests with it, so an older local toolchain can pass where CI fails. [CONTRIBUTING.md](CONTRIBUTING.md) lists the commands; [.github/workflows/ci.yml](.github/workflows/ci.yml) is the full set.
- Both Clippy steps must pass with warnings denied: `cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy --release --target wasm32-unknown-unknown -p esp32sim-wasm --features jit-tests -- -D warnings`. Clippy runs before the tests in CI, so a lint failure hides every test result.
- Run the tests as CI does, ignored tests included: `ESP32SIM_ROM_DIR=<roms> cargo test --release --workspace -- --include-ignored --skip external_`.
- A test that needs inputs only a developer machine has (a local firmware build, an objdump listing, hardware) gets both `#[ignore = "<the input it needs>"]` and an `external_*` name, and fails with a message naming what it needs. The ignore keeps a plain `cargo test` green; the name keeps it out of CI, which runs ignored tests and skips only `external_*`. Keep `external` out of every other test's name: `--skip` matches substrings, so CI would skip that test silently.
- Golden outputs are bit-identical. Regenerate them (`UPDATE_GOLDENS=1`) only for an intentional change, and say in the pull request which goldens changed and why.
- In the pull request, list the checks you ran and their results.
- Register, bit, interrupt-source and clock values cite the Espressif header and its ESP-IDF version, checked against the version the firmware uses (Arduino-ESP32 2.x = IDF 4.4, 3.x = IDF 5.x); say where versions differ. Copied code keeps no "verified on silicon" notes from another chip.
- Code not in use costs nothing: with a feature flag off, instruction counts and console output are unchanged. After touching the bus, `device_set!`, interrupt routing or per-tick work, compare median CPU time against main on the hello demos (and pocket-tank for the S3 core) with identical instruction counts; CONTRIBUTING.md has the command.
- Code style: see "Code style" in CONTRIBUTING.md. Never run rustfmt on whole files (the tree isn't rustfmt-formatted); match the dense style of the file you edit, and never let guest-controlled values panic the emulator.
- Before adding a shared piece (a register block such as IO_MUX, a `device_set!` entry, a `Board` method), check open pull requests that touch the same files; build on the one that adds it rather than adding a copy.

# Maintaining pull requests

- Small, clearly correct review fixes may go straight onto the contributor's branch (maintainer edits) instead of a review round trip. Add commits; never force-push a contributor's branch.
- After 14 days with no reply or push following a review, a maintainer may finish the pull request: small fixes on the contributor's branch; larger rework merged and fixed in a follow-up, or redone in a new pull request that keeps their commits or adds a `Co-authored-by:` trailer. Leave a note on the pull request saying what changed and why.
- After 90 days without activity, close the pull request with a note; it can be reopened. A contributor asking for more time stops the clock.
- Changes to a contributor's pull request go through the same checks and claim verification as a review.

# Experiment history

- Before proposing, implementing or benchmarking an ESP32-S3 execution, browser-speed or timing experiment, search [docs/experiments.md](docs/experiments.md) by mechanism and aliases.
- Cite the existing experiment ID and say what materially differs before retrying: mechanism, workload, correctness contract or measurement quality. A renamed branch is not a new experiment. Inspect preserved patches before rebuilding them.
- Record the outcome in the same entry, keeping earlier results, with revisions, inputs, exact work and output checks, conditions, uncertainty, adoption and a receipt. Negative results count. Use a new stable ID only for a materially different idea and cross-reference related IDs. Do not start a second list.

# Evidence retention and privacy

- Keep curated evidence needed to reproduce or challenge a conclusion: source revisions, commands, inputs, artifact hashes, numeric samples, correctness checks, relevant machine/software configuration and limitations. Retain negative results.
- Minimize personal information before committing. Omit application/process inventories, command lines unrelated to the experiment, login names, hostnames, email addresses, device identifiers and session details. Keep aggregate load or anonymous CPU samples when needed to explain measurement noise. `/Users/alice` and `/home/alice` are normalized labels, not host identities.
- Review text, JSON, scripts and compressed profiles. Require caller-supplied remote targets in reusable harnesses. Do not retain raw private captures just because they were collected; do not add private originals or backups to Git.
- Evidence is reproducible facts: commands, inputs, hashes, numbers, outcomes. No agent-session narrative; cite commits that exist in this repository or name the public repository. A new `docs/experiments.md` row goes directly below the previous one (a blank line ends the table).
- Document redactions and their effect on evidence. Preserve measured values and historical artifact hashes; when sanitizing an existing receipt, record its original and sanitized file hashes so provenance remains explicit. Follow [the evidence guide](docs/evidence/README.md) and run `node tools/check-evidence-privacy.mjs` before publishing. The pattern check supplements manual review.

# GitHub pull request stacks

- Use `gh stack` when one pull request depends on another. Setting a PR's base branch alone does not register a native GitHub stack. If GitHub reports stacked pull requests as disabled for the repository, stack by ancestry and name the base pull request at the top of each description.
- For existing PRs, use `gh stack link --remote origin --base main <bottom-PR-URL> <top-PR-URL>` in dependency order, bottom to top. Follow any explicitly requested remote or base instead.
- For new stacks, use `gh stack init` and `gh stack submit`; inspect their current `--help` before acting.
- After linking existing PRs remotely, use `gh stack checkout <stack-number>` to import local tracking, then `gh stack view --json` to verify it. An untracked-branch error from `view` alone does not prove that the remote stack is absent.
- Verify the native GitHub stack registration before describing PRs as stacked. Distinguish branch ancestry from GitHub's stack feature.
- Do not rewrite published branch history merely to register an existing stack.
- If merge commits prevent `gh stack modify`, preserve published history and use `gh stack link` to add new PRs. When local tracking needs a clean refresh, use `gh stack unstack --local` followed by `gh stack checkout <stack-number>`; the `--local` flag leaves the GitHub stack intact.
