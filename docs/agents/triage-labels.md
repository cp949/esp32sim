# 분류 라벨

이슈 분류는 역할 이름으로 말한다. GitHub의 라벨 문자열은 역할 이름과 같다.

## 상태 역할

| 라벨 | 의미 |
| --- | --- |
| `needs-triage` | 관리자가 평가해야 한다 |
| `needs-info` | 보고자의 추가 정보를 기다린다 |
| `ready-for-agent` | 명세가 끝나 에이전트가 단독으로 맡는다 |
| `ready-for-human` | 사람이 해야 한다. 실물 ESP32의 측정, npmjs.com 설정이 해당한다 |
| `wontfix` | 처리하지 않는다 |

## 분류 역할

| 라벨 | 의미 |
| --- | --- |
| `bug` | 동작이 깨졌다. 실물이나 문서의 약속과 다르다 |
| `enhancement` | 새 기능 또는 개선이다 |

## 규칙

- 분류가 끝난 이슈는 상태 라벨 하나와 분류 라벨 하나를 가진다.
- `ready-for-agent`는 재현 방법과 완료 기준이 본문에 있을 때만 붙인다.
- `deferred`는 분류 역할이 아니다. 보류 규칙은 [상태 규칙](./issue-tracker.md#상태-규칙)을 따른다.
- 저장소에 라벨이 없으면 `gh label create <라벨> -R cp949/esp32sim --color RRGGBB --description "..."`로 먼저 만든다.
