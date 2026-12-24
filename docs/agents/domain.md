# 도메인 문서 사용 규칙

이 저장소는 단일 컨텍스트다. 에뮬레이터, `host` 보드, npm 패키지는 한 칩 모델을 공유한다.

## 탐색 전에 읽을 문서

작업 영역에 해당하는 것만 읽는다.

| 작업 영역 | 문서 |
| --- | --- |
| 모든 작업 | [GLOSSARY.md](../../GLOSSARY.md): 용어 |
| `host` 보드, npm 패키지, 원본 병합, 게시 | [host-board.md](../host-board.md): 규칙, 한계, 원본에서 고친 곳 |
| 칩, 버스, 주변장치, 스케줄러 | [architecture.md](../architecture.md), [decisions.md](../decisions.md): 원본의 구조와 결정 |
| classic ESP32 | [esp32.md](../esp32.md) |
| 속도와 시간 모델 | [experiments.md](../experiments.md): 이미 해 본 실험 |

`docs/adr/`이나 `docs/design/`이 있으면 관련 문서도 읽는다.

## 용어와 결정

- 이슈, 시험, 변경 제안에는 용어집의 이름을 쓴다. 새 용어가 필요하면 기존 API, ESP-IDF, TRM의 용어부터 확인한다.
- 기존 ADR이나 `docs/decisions.md`와 충돌하는 제안은 해당 항목과 재검토 이유를 적는다.
- 새 문서의 위치는 [문서의 위치](./writing-styles.md#문서의-위치)를 따른다.
