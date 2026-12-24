# 이슈 추적: GitHub

이슈는 `cp949/esp32sim`의 GitHub Issues에 둔다. 조작은 [`gh`](https://cli.github.com/) CLI로 한다.

**모든 `gh` 명령에 `-R cp949/esp32sim`을 붙인다.** [원본을 다시 합치기](../host-board.md#원본을-다시-합치기)대로 `upstream` 원격을 더하면 `gh`는 원본 `mikroverk/esp32sim`을 고른다. 빠뜨리면 원본 저장소에 이슈나 댓글이 올라간다.

## 명령

- 생성: `gh issue create -R cp949/esp32sim --title "..." --body "..."`. 여러 줄은 `--body-file -`과 heredoc을 쓴다.
- 조회: `gh issue view <번호> -R cp949/esp32sim --comments`. 기계 판독은 `--json title,body,labels,assignees,comments`.
- 목록: `gh issue list -R cp949/esp32sim --json number,title,labels,assignees`. `--label`로 거른다.
- 댓글: `gh issue comment <번호> -R cp949/esp32sim --body "..."`.
- 라벨: `gh issue edit <번호> -R cp949/esp32sim --add-label "..."` / `--remove-label "..."`.
- 종료: `gh issue close <번호> -R cp949/esp32sim --comment "<사유>"`. 사유를 댓글로 남기며 닫는다.
- 풀 리퀘스트(PR): `gh pr create`, `gh pr view`, `gh pr comment`. 같은 `-R`을 붙인다.

## 상태 규칙

- 분류 대기: open + 라벨 `needs-triage`, 또는 상태 라벨 없음.
- 분류 끝: open + [상태 라벨](./triage-labels.md#상태-역할) 하나.
- 진행 중: 분류 끝 상태에서 담당자(assignee)를 지정한다. 상태 라벨은 그대로 둔다.
- 보류: open + 라벨 `deferred`. 본문에 재개 조건을 적는다.
- 하지 않음: closed + 라벨 `wontfix`. 이유를 댓글로 남긴다.
- 완료: closed. 고친 커밋을 댓글로 남긴다.

## 등록 기준

재현 가능한 문제 또는 명확한 사용자 시나리오와 관찰 가능한 완료 기준이 있는 후속 작업만 등록한다. 가설인 문제는 관찰 증거와 재개 조건을 남겨 `deferred`로 둔다.

칩 동작의 결함에는 다음을 적는다.

- 재현 프로그램. MicroPython이면 REPL에 붙여 넣을 수 있는 코드.
- 펌웨어 파일 이름, `@cp949/esp32sim` 버전 또는 커밋.
- 에뮬레이터의 결과와 기대하는 결과. 기대의 근거: 실물 측정, ESP-IDF 헤더, TRM 가운데 무엇인지.
- 원본에도 있는 결함인지. `host-board` 없이 재현되면 원본의 결함이다. 확인하지 않았으면 그렇게 적는다.

이미 [알려진 한계](../host-board.md#한계)에 있는 항목은 해결할 작업으로 정했을 때 등록한다.

## 공개 범위

이 저장소와 이슈는 공개다. 비공개 저장소의 이름, 경로, 코드와 [개인정보](../evidence/README.md#privacy-and-curation)를 적지 않는다. 앱에서 찾은 결함은 이 패키지만으로 재현되게 줄여서 적는다.

## 원본의 이슈와 PR

- 조회는 `-R mikroverk/esp32sim`으로 한다.
- 원본에 이슈, 댓글, PR을 올리는 일은 사용자가 그 건을 지시한 경우에만 한다.
- 이 저장소의 글에서 원본의 번호는 `mikroverk/esp32sim#<번호>`로 적는다. `#<번호>`는 이 저장소의 번호다.

## 외부 PR

PR을 요청 접수 경로로 사용: 아니오. 외부 PR을 기능 요청으로 다루려면 이 값을 `예`로 바꾼다.

## 용어 대응

- "이슈 트래커에 게시": GitHub 이슈를 생성한다.
- "관련 티켓 조회": `gh issue view <번호> -R cp949/esp32sim --comments`를 실행한다.
- 인계·보고의 이슈 번호는 `#<번호>`로 적는다. GitHub은 이슈와 PR 번호를 함께 센다.
