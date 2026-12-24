<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" alt="patgr 로고: 번호가 붙은 청구항 문서">

# patgr

발명 설명에서 선행기술 근거를 갖춘 한국어 특허 명세서 초안까지 만드는 명령줄 도구입니다. 일하다 발견한 문제만 있어도 가능한 해결책을 비교한 뒤 초안을 만들 수 있습니다.

[English](README.md) · Rust 2021

[![license](https://img.shields.io/github/license/elfenomenokim/patgr)](LICENSE)

[설치](#설치) · [5분 시작](#5분-시작) · [왜 patgr인가](#왜-patgr인가) · [명령어](#명령어) · [제약](#제약)

</div>

미국 청구항 스냅숏에는 공보 37,869,964건이 있고 그중 19,088,576건에 영문 청구항이 있습니다(버전 20261219T040542Z).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-dark.gif">
    <img width="880" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-light.gif" alt="patgr draft로 화분 사례의 진행 상태와 가장 가까운 문헌, 남은 차이점을 확인하고 명세서를 만든 뒤 청구항 1을 읽는 화면">
  </picture>
</p>

## 설치

최신 안정 Rust와 C 컴파일러를 준비한 뒤 실행하세요.

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --version    # patgr 0.13.1
```

저장소를 받아 둔 경우에는 `cargo install --path . --locked`를 씁니다. crates.io에는 올리지 않았습니다.
이번 릴리스는 Apple silicon macOS에서 직접 실행했습니다. CI는 공개용으로 낸 트리를 macOS, Linux, Windows에서 빌드하고 테스트합니다.

## 5분 시작

### 1. 미국 검색 인덱스 받기

```sh
patgr index fetch
```

기본값은 `--what bm25,citations`이며, Hugging Face의 공개
[patgr-data/us-patent-prior-art](https://huggingface.co/datasets/patgr-data/us-patent-prior-art)
데이터셋에서 약 32GB를 받습니다. Hugging Face 계정은 필요 없습니다. 모든 파일의 SHA-256을 확인한 뒤에만 위치를 `patgr/config.toml`에 기록합니다.
다운로드가 끊기면 같은 명령을 다시 실행해 이어 받으세요. 다른 디스크를 쓰려면 `--dir PATH`를 붙이세요.

청구항 확인과 날짜 검사까지 완전히 오프라인으로 하려면 다음 구성 요소도 받으세요.

```sh
patgr index fetch --what claims    # 약 19GB
```

이 구성 요소가 없으면 `check`는 필요한 청구항만 공개 청구항 데이터셋에서 읽습니다. `--offline`을 주면 원격 읽기를 하지 않습니다.

### 2. 아이디어 검토하기

```sh
printf '%s\n' 'A plant pot comprising a water reservoir, a soil moisture sensor, and a pump that waters the soil when the sensor reads dry.' > idea.txt
patgr check --idea idea.txt --date 2020-01-01 --top 3 --out chart.json --report chart.md | jq .record.verdict
jq -r '.evidence[] | [.element, .reference, .status, .quote[:62]] | @tsv' chart.json
```

전체 미국 인덱스로 실행한 결과입니다.

```text
"candidates-found"
E1      US2010139160A1  partial A plant pot according to claim 4 wherein said soil moisture se
E2      US2010139160A1  partial (a) a soil moisture sensor adapted to be embedded in the soil
E1      US9084397B2     partial The temperature control system as recited in claim 1, further
E2      US9084397B2     missing
E1      US8836504B2     partial mounting a mobile, self-powered sensor clip or sensor unit on
E2      US8836504B2     missing
```

`chart.md`가 읽기 쉬운 청구항 대조표입니다. `chart.json`에는 문헌 번호, 날짜, 청구항 스냅숏, 위치와 해시가 남아 나중에 다시 검사할 수 있습니다.

```sh
patgr check verify chart.json --offline | jq -c '.record | {verified, verified_quotes}'
{"verified":true,"verified_quotes":4}
```

인덱스가 없으면 빈 성공 결과 대신 오류를 냅니다. `patgr index fetch`를 실행하거나 기존 BM25 디렉터리를 `--index DIR`로 지정하세요.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dark.gif">
    <img width="880" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/light.gif" alt="patgr check가 화분 아이디어를 미국 특허 세 건과 대조해 요소마다 원문 인용이나 missing을 보여 주고 저장한 대조표를 오프라인으로 검사하는 화면">
  </picture>
</p>

### 3. 한국어 명세서 초안 만들기

일하다 발견한 문제나 발명 설명을 `disclosure.txt`에 저장하세요. 전체 과정을 따라 해 보려면 [가상 화분 예제](docs/draft-quick-start.md)를 보세요.

```sh
patgr draft new --idea disclosure.txt --date 2020-01-01 --dir case
patgr draft next case | jq '.record | {step, instructions, output_schema}'
```

안내에 나온 단계 이름으로 `draft put`을 실행해 답안을 제출하세요. `patgr draft status case`로 완료한 단계를 볼 수 있습니다. `next`에 `review_ready`가 나오면 `patgr draft render case --out output`을 실행하세요.

발명 설명이 길면 기술 요소를 최대 12개로 추려 원문을 붙입니다. `search`에서는 사람이나 에이전트가 직접 검색하고, 검색어와 각 후보를 남기거나 뺀 이유를 기록합니다. patgr는 남긴 공개번호로 청구항을 조회하고 원문 인용을 대조합니다. 비교표부터 차이점, 개발 후보, 질문, 청구항, 명세서, 도면, 요약까지 다음 단계의 답안을 안내하지만 대신 쓰지는 않습니다. 비공개 발명 내용은 검색창에 넣지 말고 작업 폴더도 Git 밖에 두세요.

로컬 미국 BM25 인덱스는 영어 검색어만 대조합니다. `query_en.txt`에 짧고 일반적인 영어 검색어를 적어 실행하세요.

```sh
patgr check --idea query_en.txt --top 10 --verify-top 3 --offline --out chart_en.json --report chart_en.md
```

남길 공개번호를 `search`에 기록합니다. 영어 검색어가 없거나 모든 요소의 결과가 0건이라는 경고가 나오면 검색어를 바꿔 다시 확인하세요. 결과가 없다고 선행기술이 없는 것은 아닙니다.

앞 단계 답안을 고치면 뒷 단계 답안은 삭제되지 않고 `stale`로 남습니다. `next`에서 이전 답안을 보거나 `patgr draft show case --step spec`으로 꺼내 수정하세요. 다시 제출해 검증을 통과한 답안만 출력에 반영됩니다.

일하다 발견한 문제만으로도 시작할 수 있습니다. `develop`에는 검색한 개선 후보와 기존 기술과의 차이, 확인할 시험을 적습니다. 발명자가 실시할 수 있다고 직접 확인한 내용을 `inventor.txt`에 적고 `patgr draft develop case --accept D2 --note inventor.txt`로 선택하거나 `--none`으로 넘어갑니다. 선택하면 새 요소를 포함해 비교를 다시 합니다. 근거 있는 차이점이 남지 않으면 `--review`로 검토본만 만듭니다. 선행문헌에 이미 있거나 선택하지 않은 안은 명세서에 넣지 않습니다.

[화분 예제](docs/draft-quick-start.md)의 실제 검토 결과입니다. 수분 임계값으로 펌프를 켜는 기술은 이미 알려져 있어, 건조를 연속으로 두 번 확인한 뒤에만 펌프를 켜는 조건을 남겼습니다.

```text
- 가장 가까운 비교 문헌: KR102033649B1
- 남은 차이: 수분 센서의 두 건조 측정값이 연속일 때에만 펌프를 기동시키는 조건. — 한 번의 일시적인 건조 측정값만으로는 펌프가 기동하지 않도록 한다.
```

해결할 문제(`problem`)와 기술 특징(`feature`)은 구분합니다. 선행기술과 대조하는 것은 기술 특징입니다. 청구항은 무엇을 청구하는지 끝에 적고, 종속항은 인용한 항과 같은 대상을 적습니다.

```text
【청구항 1】
저수조; 수분 센서; 펌프; 및 상기 수분 센서의 연속한 두 측정값이 모두 건조 기준을 충족할 때에만 상기 펌프를 기동하는 급수 제어기를 포함하는 자동 급수 화분.

【청구항 2】
제1항에 있어서, 상기 저수조의 저수위가 검출되면 상기 급수 제어기가 상기 펌프의 기동을 금지하는 자동 급수 화분.
```

출력물은 `명세서.hwpx`, `명세서.md`, `검토.md`, SVG/TIFF 도면입니다. 도면을 만들려면 Noto Sans CJK KR 같은 한국어 글꼴을 설치하세요. 블록도에는 부품을, 방법 흐름도에는 동작 단계와 판단을 적습니다. 단계 번호는 `S100`처럼 붙이거나 생략하고, 판단 노드의 두 출구에는 서로 다른 이름을 붙이세요. 화분 예제의 HWPX는 손대지 않고 명세서작성기(MOIP-Editor 1.1.0.9)에서 HLZ로 변환했으며 출원하지는 않았습니다. 새 파일은 각각 확인하세요. `명세서.md`의 `【NNNN】`은 검토용으로, 작성기가 붙이는 문단 번호와 다릅니다.

<p align="center">
  <img width="400" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dish-rack-flow.png" alt="patgr로 만든 가상 식기건조대 흐름도. 수위가 오르면 사이펀 배수를 시작하고, 수위가 내려가면 배수를 멈춘다.">
</p>

*가상 식기건조대 초안의 도 2입니다. 동작을 설명하는 흐름도이며 기계 제도는 아닙니다.*

### 4. 선택: 한국 결과 추가하기

[KIPRIS Plus](https://plus.kipris.or.kr)에 가입하고 검색·서지·청구항에 필요한 "특허·실용 공개·등록공보" 상품 이용 승인을 받으세요. 키는 환경변수에 넣거나 `~/.config/patgr/config.toml`에 `kipris_api_key = "…"`로 적고 본인만 읽을 수 있게 권한을 좁히세요. 명령 인수로 전달하지 마세요.

```sh
export KIPRIS_API_KEY='your-key'
patgr auth status | jq -c .record
patgr check --idea idea.txt --jurisdiction KR --date 2020-01-01
# 미국과 한국을 함께 검색하고 후보를 번갈아 보기:
patgr check --idea idea.txt --jurisdiction ALL --date 2020-01-01
```

KR 모드에는 한국어로 적은 아이디어가 필요하며, 한국어 낱말이 없는 요소는 `not_searched`에 적힙니다. 생성한 검색어와 청구항을 조회할 출원번호를 KIPRIS로 전송합니다. US 모드에는 KIPRIS 키가 필요 없습니다.

## 하는 일

### 명세서 초안 만들기

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/draft-flow.ko.dark.png">
    <img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/draft-flow.ko.light.png" width="560" alt="업무에서 찾은 문제나 발명을 공개된 청구항과 대조합니다. 발명자가 개선안을 고르면 다시 대조합니다. 차이가 남으면 청구항, 명세서, 도면을 변리사가 검토할 HWPX로 만들고, 남지 않으면 검토 보고서만 만듭니다.">
  </picture>
</p>

- **초안:** 업무 문제나 발명 설명에서 시작해 검색과 대조 근거를 남기고, 한국어 청구항·명세서·도면·검토 보고서를 만듭니다. 더 넓게 쓰려다 제외한 문구와 독립항에 넣지 않은 차이점도 확인할 수 있습니다.

### 선행기술 근거 확인하기

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.ko.dark.png">
    <img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.ko.light.png" width="560" alt="아이디어, 청구항, 코드를 요소로 나눕니다. 미국 특허는 내 디스크에서, 한국 특허는 원할 때만 KIPRIS에서 찾습니다. 기준일 전에 공개된 청구항을 읽어 요소마다 원문 인용이나 missing을 적고, 대조표는 오프라인으로 다시 검사할 수 있습니다. 검색하지 못한 것은 따로 적고, 아무것도 검색하지 못하면 오류로 알립니다.">
  </picture>
</p>

- **입력 정리:** 아이디어를 편집 가능한 요소로 나누고, 번호가 붙은 청구항과 의존 관계를 읽습니다. Rust, Python, JavaScript, TypeScript, C/C++ 저장소는 코드를 실행하지 않고 살핍니다.
- **후보 검색:** 로컬 미국 BM25 인덱스를 검색하고 피인용·인용 관계를 한 단계 따라갑니다. 필요하면 KIPRIS 결과를 더합니다. 기본 설정은 `bm25,citations`이며 밀집 검색은 켜지 않습니다.
- **근거 대조:** 해당 청구항을 읽고 날짜를 확인한 뒤 원문 인용을 그대로 보존해 요소별 대조표를 만듭니다. 일부 용어만 맞으면 전체 공개가 아니라 `partial`로 표시합니다.
- **검토와 재실행:** JSON과 Markdown 보고서를 저장하고, 오프라인에서 내용이 맞는지 다시 검사하며, 검증된 보고서를 CSV로도 바꿉니다. 검색하지 못한 부분도 적습니다([결과와 오류](#결과와-오류)).

검색 전에 요소를 직접 고치려면 `--plan-only`를 쓰세요.

```sh
patgr check --idea idea.txt --plan-only | jq .record > plan.json
# plan.json을 편집한 뒤:
patgr check --elements plan.json --date 2020-01-01 --out chart.json --report chart.md
```

## 왜 patgr인가

선행기술을 찾은 뒤 초안까지 만들려면 `draft`를 쓰세요. 비교 결과와 발명자가 내린 결정을 한국어 초안과 함께 남깁니다. 어떤 청구항의 어느 문구가 맞았는지만 확인하려면 `check`의 대조표를 쓰세요.

| 다른 도구 | 그 도구가 더 나은 점 | patgr가 맡는 일 |
| --- | --- | --- |
| 검색 도구와 문서 편집기 | 자유로운 조사와 문서 작성 | `draft`는 문헌 대조 결과와 발명자의 결정을 남기고 한국어 초안을 출력 |
| [Google Patents](https://patents.google.com) | 전 세계 전문 검색, 도면, 패밀리, 번역 | 로컬 미국 검색, 재현 가능한 JSON, 정확한 청구항 인용, 오프라인 재검사 |
| [PQAI](https://projectpq.ai/) | 특허와 기술 문헌에 대한 의미 기반 웹 검색 | 결정론적 로컬 BM25와 인용 확장, 저장된 근거 |
| KIPRIS Plus 직접 호출 | 승인받은 모든 상품과 필드 | 한국 후보와 청구항 조회, 호출 간격·캐시, 같은 형식의 대조표 |

측정 비교는 규모가 작아 일반적인 우열을 말하지 않습니다. [제약](#제약)과 [RESULTS.md](RESULTS.md)를 함께 보세요.

## 데이터와 네트워크

- `index fetch`는 Hugging Face에서 공개 인덱스 파일을 받습니다. 이후 미국 BM25와 인용 검색은 로컬에서 실행됩니다.
- 미국 청구항과 날짜 확인은 로컬 청구항 인덱스가 있으면 그것을 읽습니다. 없으면 선택한 공보 번호만 공개 Hugging Face 청구항 인덱스에서 읽습니다. `--offline`은 원격 읽기를 막습니다.
- KR 모드는 검색어와 선택한 출원번호를 `plus.kipris.or.kr`에 HTTPS로 전송합니다. 다른 KIPRIS 명령도 요청한 검색어나 특허 번호를 전송합니다.
- Google Patents는 해당 명령을 명시하거나, 미국 외 문헌의 대체 경로, 또는 문서에 적힌 `--refresh`를 쓸 때만 호출합니다. 호출 간격을 지키고 응답은 캐시합니다.
- 아이디어·청구항·저장소 내용을 기본으로 LLM에 전송하지 않습니다. `--llm auto`를 명시하면 원본 파일과 경로는 빼고 도출한 특징 표현만 설정한 제공자에 전송할 수 있습니다. 별도 실험 옵션인 `PATGR_RETRIEVAL=model`과 `PATGR_QUERY_LIVE=1`을 함께 켜면 아이디어 문장을 Gemini로 전송합니다. 둘 다 기본 검토 경로가 아닙니다.

## 명령어

### 초안 명령어

| 명령어 | 하는 일 |
| --- | --- |
| `patgr draft new --idea FILE --dir CASE` | 업무 문제나 발명 설명으로 로컬 작업 폴더를 만듭니다. |
| `patgr draft next CASE` | 다음 단계 안내와 답안 형식을 보여 줍니다. |
| `patgr draft put CASE --step STEP --file FILE` | 답안을 검사해 저장하고, 영향을 받는 뒷단계는 다시 확인하도록 표시합니다. |
| `patgr draft show CASE --step STEP` | 해당 단계의 현재 답안이나 재확인이 필요한 이전 답안을 보여 줍니다. |
| `patgr draft status CASE` | 진행 상태, 확인하지 못한 문헌과 미답변 질문을 보여 줍니다. |
| `patgr draft develop CASE --accept ID --note FILE` 또는 `patgr draft develop CASE --none` | 발명자의 선택을 기록합니다. 개선안을 선택하면 문헌 대조를 다시 합니다. |
| `patgr draft lint FILE` | 한국어 청구항 파일의 형식을 검사합니다. |
| `patgr draft render CASE --out DIR` | 초안과 검토 보고서를 만듭니다. `--review`를 붙이면 검토 보고서만 만듭니다. |
| `patgr draft restore CASE --reference ID` | 제외했던 공보를 되살립니다. 영향을 받는 대조 단계부터 다시 진행하세요. |

### 검색·대조 명령어

```sh
patgr check --idea idea.txt [--jurisdiction US|KR|ALL] [--date YYYY-MM-DD]
patgr check --claims claims.txt [--jurisdiction US|KR|ALL]
patgr check --repo ./my-project --include 'src/**' --exclude '**/generated/**'
patgr check verify chart.json --offline
patgr check export chart.json --format csv --out chart.csv
patgr intake ./my-project --plan-only
patgr index fetch [--what bm25,citations,claims] [--dir PATH]
patgr index status
```

| 옵션 | 효과 |
| --- | --- |
| `--index DIR` | 설정 대신 사용할 BM25 디렉터리 |
| `--top N` | 요소마다 날짜가 맞는 후보를 최대 N건 유지, 기본 50 |
| `--verify-top N` | 요소마다 최대 N건의 청구항 조회, 기본 10 |
| `--date DATE` | 아이디어 또는 우선일보다 엄밀히 먼저 공개된 문헌만 유지 |
| `--offline` | 로컬 인덱스만 사용, KR만 선택했을 때는 네트워크가 필요하다는 안내 출력 |
| `--out FILE`, `--report FILE` | 대조표 JSON과 Markdown 저장 |
| `--json`, `--yaml` | 출력 형식 선택, stdout에는 항상 문서 하나만 출력 |

### 결과와 오류

결과가 비어 있으면 `complete`부터 보세요. 종료 코드는 `"ok": true`일 때 0, `error.code`가 있는 오류는 1, 명령줄을 해석할 수 없으면 2, 저장한 보고서가 `check verify`를 통과하지 못하면 4입니다.

| `patgr check`의 답 | 뜻 |
| --- | --- |
| `"complete": true`, `insufficient-evidence` | 요청한 검색을 모두 했고 충분한 근거를 찾지 못함 |
| `"complete": false` | 일부를 실행하지 못함. `record.not_searched`에 경로, 요소, 이유가 있고 읽지 못한 청구항은 `record.warnings`에 있음 |
| 판정이 `not-searched` | 그 부분은 검색하지 않았으므로 선행기술이 있는지 알 수 없음 |
| 오류 `unsupported_jurisdiction` | 유럽 특허(`--jurisdiction EP`)는 검색할 수 없음. US, KR, ALL 중에서 선택 |
| 오류 `not_searched` | 쓸 수 있는 검색어가 없음. KR은 한국어, US는 영어 낱말이 필요 |
| 오류 `dates_unavailable` | `--date`를 지정했지만 후보의 공개일을 하나도 읽지 못함 |
| 오류 `index_unavailable`, `missing_key`, `offline_unavailable` | 인덱스, KIPRIS 키, 네트워크가 없음 |

오류가 나면 보고서 파일을 만들지 않습니다. Markdown과 CSV 보고서는 검색하지 못한 부분과 경고를 맨 앞에 적습니다.

### 특허 조회

특허 번호를 바로 조회하는 명령도 있습니다.

```sh
patgr search 고대역폭메모리 --rows 3                 # KIPRIS
patgr search 'high bandwidth memory' --source google
patgr applicant 한국전자통신연구원 --rows 10
patgr show US11234567B2
patgr claims US11234567B2
patgr status 1020240074287
patgr citations US11234567B2
patgr auth status
patgr cache stats
```

| 환경변수 | 용도 |
| --- | --- |
| `KIPRIS_API_KEY` | KIPRIS 자격증명, `config.toml`의 `kipris_api_key`로 대체 가능 |
| `PATGR_PRIOR_ART_INDEX` | BM25 디렉터리 지정 |
| `PATGR_CITATION_TABLE` | 인용 테이블 파일 지정 |
| `PATGR_INDEX_DIR` | 로컬 청구항 인덱스 디렉터리 지정 |
| `PATGR_INDEX_URL` | 다른 청구항 호스트 지정, 빈 값이면 원격 청구항 인덱스 끔 |
| `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` | `~/.config`과 `~/.cache` 위치 변경 |

미국 청구항 자료는 IFI CLAIMS Patent Services와 Google의 Google Patents Public Data이며 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)입니다. 인덱스를 공유할 때 [NOTICE](NOTICE)의 출처 표시를 유지하세요.

## 제약

- **측정 회상률이 낮습니다.** 고정된 S7 평가에서 심사관 인용 회상률은 순위 20과 50 모두 **US 2/38**, **KR 1/43**이었습니다. 같은 US 질의에서 Google Patents는 두 깊이 모두 **1/38**, PQAI 무료 웹은 순위 20에서 **0/38**을 찾았습니다. US 25건과 KR 25건을 재는 한 번의 측정이며 일반적인 품질 보장이 아닙니다. [RESULTS.md](RESULTS.md)를 참고하세요.
- **문헌 근접도 비교는 미국 출원 6건에 한정됩니다.** 6건 모두 반복 검색에서 고른 문헌이 일회 검색 상위 3건과 심사관 인용보다 가까웠으나, 2건은 어느 문헌도 핵심 구성에 가깝지 않았습니다. 청구항과 초록만 평가했고, 평가자 1명에게 검색 출처가 드러날 여지가 있었습니다. 검색 기회가 달랐고 일부 자료는 번역본이거나 잘려 있었습니다. 검색의 재현율이나 심사관 인용의 적절성을 검증한 결과가 아닙니다. [평가 방법](docs/draft-quick-start.md#closeness-study)을 참고하세요.
- **변리사 검토가 필요합니다.** 검색은 누락이 있을 수 있습니다. SVG/TIFF는 블록도와 흐름도이며, 출원에 필요한 기계 제도는 별도로 준비해야 합니다. 파일을 만들었다고 출원에 접수되는 것은 아닙니다.
- **법률 자문이나 판정이 아닙니다.** 신규성, 진보성, 특허 가능성, 유효성, 침해, 실시 자유를 판단하지 않습니다. `insufficient-evidence`나 빈 결과가 선행기술이 없다는 뜻은 아닙니다. 증거와 출원 기한은 자격을 갖춘 특허 전문가와 검토하세요.
- **검색 범위가 제한됩니다.** 기본은 어휘 기반 BM25와 한 단계 인용 확장이며 밀집 검색이 아닙니다. 다른 표현으로 쓴 문헌이나 인용되지 않은 문헌을 놓칠 수 있습니다. 유럽 특허(`--jurisdiction EP`)는 검색할 수 없어 오류로 거절하고 `patgr family`도 오류를 냅니다. `patgr status`는 한국 출원만 조회합니다.
- **원천 자료의 제약이 있습니다.** KIPRIS 청구항은 확인된 공보 단계가 아니라 출원에 연결됩니다. Google Patents는 비공식 경로이며 호출이 제한될 수 있습니다. 1976년 이전 미국 청구항은 불완전할 수 있습니다. 의존하는 내용은 공식 기록과 대조하세요.
- **오프라인 제약이 있습니다.** 미국 검색에는 로컬 BM25가, 인용과 날짜를 검증하려면 로컬 청구항 구성 요소가 필요합니다. KR만 선택한 검토는 네트워크가 필요합니다.
- **선택 연동은 별도 설정이 필요합니다.** 저장소 표현 선택과 실험적 모델 검색은 제공자를 쓸 수 없으면 로컬 결과로 대체하거나 형식 있는 오류를 냅니다. 기본 결정론적 경로에는 필요 없습니다.

[기여 안내](CONTRIBUTING.md) · `cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked` · [MIT](LICENSE) · [데이터 출처](NOTICE)

비공식 도구입니다. 특허청, KIPRIS, Google, IFI CLAIMS, PQAI, EPO와 관계가 없습니다.
