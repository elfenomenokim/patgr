<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" alt="patgr 로고: 번호가 붙은 청구항 문서">

# patgr

아이디어를 요소로 나누고 선행기술 후보를 찾아 원문 인용이 달린 청구항 대조표를 만드는 명령줄 특허 검토 도구입니다.

[English](README.md) · Rust 2021

[![license](https://img.shields.io/github/license/elfenomenokim/patgr)](LICENSE)

[설치](#설치) · [5분 시작](#5분-시작) · [왜 patgr인가](#왜-patgr인가) · [명령어](#명령어) · [제약](#제약)

</div>

미국 청구항 스냅숏에는 공보 37,869,964건이 있고 그중 19,088,576건에 영문 청구항이 있습니다(버전 20261219T040542Z).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dark.gif">
    <img width="900" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/light.gif" alt="patgr check가 화분 아이디어를 미국 특허 세 건과 대조해 요소마다 원문 인용이나 missing을 보여 주고 저장한 대조표를 오프라인으로 검사하는 화면">
  </picture>
</p>

## 설치

최신 안정 Rust와 C 컴파일러를 준비한 뒤 실행하세요.

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --version    # patgr 0.12.0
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

전체 미국 인덱스로 실제 실행한 결과입니다. 위 데모와 명령도 결과도 같습니다.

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

### 3. 선택: 한국 결과 추가하기

[KIPRIS Plus](https://plus.kipris.or.kr)에 가입하고 검색·서지·청구항에 필요한 "특허·실용 공개·등록공보" 상품 이용 승인을 받으세요. 키는 환경변수에 넣거나 `~/.config/patgr/config.toml`에 `kipris_api_key = "…"`로 적고 본인만 읽을 수 있게 권한을 좁히세요. 명령 인수로 전달하지 마세요.

```sh
export KIPRIS_API_KEY='your-key'
patgr auth status | jq -c .record
patgr check --idea idea.txt --jurisdiction KR --date 2020-01-01
# 미국과 한국을 함께 검색하고 후보를 번갈아 보기:
patgr check --idea idea.txt --jurisdiction ALL --date 2020-01-01
```

KR 모드는 생성한 검색어와 청구항을 조회할 출원번호를 KIPRIS로 전송합니다. US 모드에는 KIPRIS 키가 필요 없습니다.

## 하는 일

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.ko.dark.svg">
    <img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.ko.light.svg" width="480" alt="아이디어를 요소로 나누고 미국 인덱스와 선택한 경우 KIPRIS에서 후보를 찾아, 기준일 전에 공개된 청구항을 요소마다 대조하고, 원문 인용이나 missing을 적은 대조표를 만들어 오프라인으로 다시 검사하는 흐름">
  </picture>
</p>

- **입력 정리:** 아이디어를 편집 가능한 요소로 나누고, 번호가 붙은 청구항과 의존 관계를 읽습니다. Rust, Python, JavaScript, TypeScript, C/C++ 저장소는 코드를 실행하지 않고 살핍니다.
- **후보 검색:** 로컬 미국 BM25 인덱스를 검색하고 피인용·인용 관계를 한 단계 따라갑니다. 필요하면 KIPRIS 결과를 더합니다. 기본 설정은 `bm25,citations`이며 밀집 검색은 켜지 않습니다.
- **근거 대조:** 해당 청구항을 읽고 날짜를 확인한 뒤 원문 인용을 그대로 보존해 요소별 대조표를 만듭니다. 일부 용어만 맞으면 전체 공개가 아니라 `partial`로 표시합니다.
- **검토와 재실행:** JSON과 Markdown 보고서를 저장하고, 오프라인에서 내용이 맞는지 다시 검사하며, 검증된 보고서를 CSV로도 바꿉니다. 무엇을 검색하지 못했는지도 기록합니다.

검색 전에 요소를 직접 고치려면 `--plan-only`를 쓰세요.

```sh
patgr check --idea idea.txt --plan-only | jq .record > plan.json
# plan.json을 편집한 뒤:
patgr check --elements plan.json --date 2020-01-01 --out chart.json --report chart.md
```

## 왜 patgr인가

검색 결과는 왜 맞았는지 확인할 수 있어야 쓸 만합니다. patgr는 점수나 특허성 답변 하나 대신 입력 요소부터 후보, 원문 청구항, 인용까지 이어지는 근거를 로컬 보고서에 남깁니다.

| 다른 도구 | 그 도구가 더 나은 점 | patgr가 맡는 일 |
| --- | --- | --- |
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

- **측정 회상률이 낮습니다.** 고정된 S7 평가에서 심사관 인용 회상률은 순위 20과 50 모두 **US 2/38**, **KR 1/43**이었습니다. 같은 US 질의에서 Google Patents는 두 깊이 모두 **1/38**, PQAI 묣료 웹은 순위 20에서 **0/38**을 찾았습니다. US 25건과 KR 25건을 재는 한 번의 측정이며 일반적인 품질 보장이 아닙니다. [RESULTS.md](RESULTS.md)를 참고하세요.
- **법률 자문이나 판정이 아닙니다.** 신규성, 진보성, 특허 가능성, 유효성, 침해, 실시 자유를 판단하지 않습니다. `insufficient-evidence`나 빈 결과가 선행기술이 없다는 뜻은 아닙니다. 증거와 출원 기한은 자격을 갖춘 특허 전문가와 검토하세요.
- **검색 범위가 제한됩니다.** 기본은 어휘 기반 BM25와 한 단계 인용 확장이며 밀집 검색이 아닙니다. 다른 표현으로 쓴 문헌이나 인용되지 않은 문헌을 놓칠 수 있습니다. EP는 자리만 있고, 해외 패밀리와 법적 상태 조회는 아직 없습니다.
- **원천 자료의 제약이 있습니다.** KIPRIS 청구항은 확인된 공보 단계가 아니라 출원에 연결됩니다. Google Patents는 비공식 경로이며 호출이 제한될 수 있습니다. 1976년 이전 미국 청구항은 불완전할 수 있습니다. 의존하는 내용은 공식 기록과 대조하세요.
- **오프라인 제약이 있습니다.** 미국 검색에는 로컬 BM25가, 인용과 날짜를 검증하려면 로컬 청구항 구성 요소가 필요합니다. KR만 선택한 검토는 네트워크가 필요합니다.
- **선택 연동은 별도 설정이 필요합니다.** 저장소 표현 선택과 실험적 모델 검색은 제공자를 쓸 수 없으면 로컬 결과로 대체하거나 형식 있는 오류를 냅니다. 기본 결정론적 경로에는 필요 없습니다.

[기여 안내](CONTRIBUTING.md) · `cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked` · [MIT](LICENSE) · [데이터 출처](NOTICE)

비공식 도구입니다. 특허청, KIPRIS, Google, IFI CLAIMS, PQAI, EPO와 관계가 없습니다.
