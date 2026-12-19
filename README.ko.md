<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" alt="patgr 로고: 번호가 붙은 청구항 문서">

# patgr

한국 특허는 KIPRIS Plus에서, 미국 청구항은 공개 인덱스에서, 그 밖의 나라는 Google Patents에서 천천히 읽어 오는 명령줄 특허 조회 도구입니다.

[English](README.md) · Rust 2021

[![license](https://img.shields.io/github/license/elfenomenokim/patgr)](LICENSE)

[설치](#설치) · [첫 조회](#첫-조회) · [다른 도구와 비교](#다른-도구와-비교) · [명령어](#명령어) · [제약](#제약)

</div>

기본 미국 인덱스에는 공보 37,869,964건이 있고 그중 19,088,576건에 영문 청구항이 있습니다(`patgr index status`, 버전 20261219T040542Z).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dark.gif">
    <img width="900" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/light.gif" alt="patgr가 인덱스에서 US11234567B2의 청구항 19개를 읽고, KIPRIS에서 한 출원인의 최근 출원 세 건을 보여 주는 화면">
  </picture>
</p>

## 설치

최신 안정 Rust와 C 컴파일러가 있으면 됩니다(SQLite를 함께 빌드합니다).

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --help
```

저장소를 받아 둔 경우에는 `cargo install --path . --locked`를 쓰세요. 아직 crates.io에는 올리지 않았습니다.
직접 돌려 본 환경은 Apple silicon macOS입니다. 테스트 워크플로가 Linux와 Windows에서도 빌드하고 테스트합니다.

미국 번호의 `show`·`claims`는 계정 없이 됩니다. 국내 자료를 보려면 무료
[KIPRIS Plus](https://plus.kipris.or.kr) 키가 필요하고, 쓰려는 상품의 이용 승인을 받아야 합니다.
검색·서지·청구항은 "특허·실용 공개·등록공보", `status`는 "특허·실용 행정처리 이력" 상품입니다.
키는 환경변수 `KIPRIS_API_KEY`에 넣거나 `~/.config/patgr/config.toml`에 `kipris_api_key = "…"`로 적고
본인만 읽을 수 있게 권한을 좁히세요. 둘 다 있으면 환경변수가 이깁니다. `XDG_CONFIG_HOME`으로 설정 폴더를
옮길 수 있습니다. 키를 명령 인수로 넘기지 마세요.

## 첫 조회

명령마다 JSON 문서 하나(`patgr/1`)를 내보냅니다. 아래는 2026년 12월 19일에 실제로 돌린 결과이며, `jq`는 필드만 골라 줍니다.

```console
$ patgr auth status | jq -c .record
{"checked_live":false,"configured":true,"configured_by":"environment","provider":"kipris"}
$ patgr claims US11234567B2 | jq -c '[.source[].provider, .record.claim_count, .record.independent_claim_count]'
["index",19,2]
$ patgr applicant 한국전자통신연구원 --rows 3 | jq -r '.items[] | [.applicationNumber, .registerStatus, .inventionTitle] | @tsv'
1020260231807	공개	신경망을 사용하여 영상에 대한 처리를 수행하는 방법, 장치 및 기록 매체
1020260218870	공개	영상 부호화/복호화 방법, 장치 및 비트스트림을 저장한 기록 매체
1020260218922	공개	촉각센서 및 촉각센서 장치
$ patgr status 1020240074287 | jq -r '.record.legalEvents[] | [.receiptDate, .documentName] | @tsv'
2024.06.07	[특허출원]특허출원서
2024.11.22	[심사청구]심사청구서·우선심사신청서
2025.06.30	의견제출통지서
2025.08.29	[거절이유 등 통지에 따른 의견]의견서·답변서·소명서
2025.08.29	[명세서등 보정]보정서
2025.09.19	등록결정서
```

`auth status`는 로컬 설정만 읽어서 호출 한도를 쓰지 않습니다. 실패하면 빈 목록 대신 오류 코드가 나옵니다.

```console
$ KIPRIS_API_KEY= patgr search 센서 --fresh | jq -c '{ok, error}'
{"ok":false,"error":{"code":"missing_key","message":"Set KIPRIS_API_KEY or configure kipris_api_key in patgr/config.toml."}}
```

## 어디서 답을 가져오나

| 질문 | 출처 | 필요한 계정 |
| --- | --- | --- |
| 국내 검색, 출원인, 서지, 청구항, 처리 이력 | KIPRIS Plus(HTTPS) | 무료 KIPRIS Plus 키 |
| 미국 서지와 청구항 | [미국 청구항 인덱스](#미국-청구항-인덱스), 없으면 Google Patents | 없음 |
| 그 밖의 나라 서지, 청구항, 인용 | Google Patents(간격 유지, 캐시) | 없음 |
| 해외 검색 | `--source google`을 줄 때만 Google Patents | 없음 |
| 해외 패밀리와 법적 상태 | EPO OPS 예정, 아직 없음. `unsupported_provider` 반환 | — |

검색은 언어와 상관없이 KIPRIS로 갑니다. Google로 검색하려면 `--source google`을 붙이세요.

## 다른 도구와 비교

특허 조사는 선별부터 합니다. 이 번호가 있는지, 청구항이 무엇인지, 누가 냈는지, 심사가 어디까지 왔는지를 봅니다.
특허청마다 사이트와 형식이 달라서 매번 따로 찾아야 합니다. patgr는 이 질문들을 명령 하나와 JSON 형식 하나로 묶고,
성공한 응답은 캐시에 두며, 어느 출처가 답했는지와 결과가 전부인지(`complete`)를 함께 알려 줍니다.

| 도구 | 그 도구가 더 나은 점 | patgr가 더하는 점 |
| --- | --- | --- |
| [KIPRIS](https://www.kipris.or.kr) 웹사이트 | 전문, 도면, PDF, 대화형 검색 | 스크립트로 쓰는 출력, 정리된 필드, 같은 조회에 한도를 쓰지 않는 캐시 |
| KIPRIS Plus REST API 직접 호출 | 등록하지 않은 상품까지 모두 호출 | 여러 상품을 한 클라이언트로, 오류 코드, 인수·출력에 키를 남기지 않음 |
| [Google Patents](https://patents.google.com) | 전 세계 전문 검색, 패밀리, 기계 번역 | Google 요청 없는 미국 청구항, 차단되면 지켜지는 대기 시간 |
| BigQuery의 [Google Patents Public Data](https://github.com/google/patents-public-data) | 모든 필드와 국가를 SQL로 조회 | 클라우드 계정·과금 없음, 미국 한 건에 약 8KB만 받음 |
| [EPO OPS](https://www.epo.org/en/searching-for-patents/data/web-services/ops) | 공식 해외 패밀리와 법적 상태 | 대체하지 않습니다. 이 질문에는 OPS를 붙일 계획입니다 |

인덱스와 Google은 선별용 자료입니다. 판단에 쓰는 내용은 특허청 공식 기록과 대조하세요.

## 미국 청구항 인덱스

기본 인덱스는 Hugging Face의 [patgr-data/us-patent-claims](https://huggingface.co/datasets/patgr-data/us-patent-claims)
데이터셋(CC BY 4.0)입니다. 2026-12-19 빌드 기준으로 미국 공보 2,233만 건의 제목, 날짜, 영문 청구항이 있고,
그중 1,909만 건에 청구항이 있습니다. EP 928만 건과 WO 626만 건의 제목·날짜도 들어 있지만 `show`·`claims`는 아직 쓰지 않습니다.

```sh
patgr claims US11234567B2                 # 한 번 조회에 약 8KB를 받음
patgr index status
patgr index pull                          # 선택: 50MB 키 파일을 로컬에 보관
patgr index pull --full                   # 선택: 전체 인덱스(18.9GB), 오프라인 사용 가능
PATGR_INDEX_DIR=/path/to/index patgr claims US2495842
```

로컬 폴더인 `PATGR_INDEX_DIR`을 `PATGR_INDEX_URL`보다 먼저 읽습니다. 둘 다 없으면 공개 데이터셋을 읽습니다.
`PATGR_INDEX_URL`로 다른 주소를 지정할 수 있고(HTTP Range를 지원하는 https, http는 로컬 호스트만), 빈 값을 주면
인덱스를 끄고 미국 번호도 Google에서 조회합니다. 첫 원격 조회 때 0.4MB의 목차와 사전을 `~/.cache/patgr/index/`에
저장합니다. `pull`로 받은 인덱스는 다시 `pull`하기 전까지 같은 버전을 쓰고, 이전 버전 파일은 지우지 않습니다.

인덱스에 해당 공보가 없거나, `claims`에서 영문 청구항이 없을 때만 Google에 묻습니다. 설정한 인덱스를 읽지 못하면
Google로 넘어가지 않고 `index_unavailable`을 돌려줍니다. Google에서 바로 받으려면 `--refresh`를 쓰세요.
인덱스 응답에는 `provider: "index"`가 붙습니다. 문헌종류 코드를 빼면 청구항이 있는 가장 이른 공보를 보여 주고 나머지는
`other_publications`에 적습니다. 취소된 청구항은 세지 않고 `cancelled_claims`에 적습니다. 1976년 이전 특허는 원본에
청구항이 하나만 있거나 번호가 빠진 경우가 많아서 경고와 `complete: false`가 붙습니다. 인덱스에는 초록, 출원인, 인용이
없으므로 `show`는 `complete: false`입니다.

직접 만들려면 `publication_number`, `title`, `claims`, `publication_date`, `grant_date`, `filing_date`,
`priority_date`를 gzip JSON Lines로 내보낸 뒤 `patgr index build --src DIR --out DIR`을 실행하세요.
결과 폴더의 파일은 모두 함께 공개해야 합니다. 형식은 `src/index.rs`에 적혀 있습니다.

데이터 출처: “Google Patents Public Data” by IFI CLAIMS Patent Services and Google,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)
([Google의 데이터셋 설명](https://github.com/google/patents-public-data/blob/master/tables/dataset_Google%20Patents%20Public%20Datasets.md)).
일부 필드만 골랐고, HTML 엔티티를 풀었으며, 조회할 때 청구항을 번호별로 나눕니다. 인덱스를 공유할 때도 이 출처 표시를 유지하세요.

## 명령어

```sh
patgr search 고대역폭메모리 --rows 3
patgr search 'high bandwidth memory TSV repair' --source google
patgr applicant 한국전자통신연구원 --rows 10 --page 11
patgr show 'KR 10-2024-0074287'            # detail로도 실행 가능
patgr claims 1020240074287 --yaml
patgr status 1020240074287 --fresh
patgr show US11234567B2
patgr claims EP1234567A1
patgr citations US11234567B2
patgr call patUtiModInfoSearchSevice patentClaimInfo --param applicationNumber=2020040000782
patgr cache stats
patgr cache clear                          # patgr의 조회 캐시만 비움
```

| 명령 | 하는 일 |
| --- | --- |
| `search 검색어` | 키워드 검색, `--source google`이면 Google Patents |
| `applicant 이름` | 출원인 검색, 최근 출원부터 |
| `show 번호` (`detail`) | 서지정보 |
| `claims 번호` | 번호별 청구항, 미국 인덱스 응답은 `depends_on`·`independent`도 표시 |
| `status 번호` | 국내 행정처리 이력과 법적 사건을 따로 나눠서 |
| `citations 번호` | Google Patents 인용 |
| `family 번호` | EPO OPS용으로 남겨 둠, 지금은 `unsupported_provider` |
| `call 상품 오퍼레이션` | [`src/kipris_operations.json`](src/kipris_operations.json)에 있는 오퍼레이션을 구조화한 XML로 |
| `auth status` | 네트워크 호출 없이 키 설정 여부만 |
| `index build / pull / status` | 미국 청구항 인덱스 |
| `cache stats / clear` | 로컬 응답 캐시 |

번호는 국내 출원번호(`1020240074287`, `KR 10-2024-0074287`)와 US, EP, WO, CN, JP 공보번호를 받습니다.
미국 디자인·식물·재발행 번호(`USD442199S`, `USPP20566P2`, `USRE15034E`)도 됩니다.

| 옵션 | 효과 |
| --- | --- |
| `--json` | 한 줄 JSON, 파이프로 보낼 때 기본값 |
| `--yaml` | YAML |
| `--rows N` | 한 번에 받을 건수, 1–500, 기본 10 |
| `--page N` | 키워드 검색은 페이지 번호, `applicant`는 1부터 세는 시작 행(`--page 11`이 두 번째 10건) |
| `--fresh` | KIPRIS 캐시를 읽지 않음 |
| `--refresh` | 모든 캐시와 인덱스를 건너뜀 |

| 환경변수 | 기본값 |
| --- | --- |
| `KIPRIS_API_KEY` | 없음, 또는 `config.toml`의 `kipris_api_key` |
| `PATGR_INDEX_DIR` | 없음 |
| `PATGR_INDEX_URL` | 공개 데이터셋, 빈 값이면 인덱스 끔 |
| `PATGR_GOOGLE_MIN_INTERVAL_SECS` | Google 요청 사이 8초, 프로세스 간 공유 |
| `PATGR_GOOGLE_COOLDOWN_SECS` | 403·429·503 뒤 6시간 동안 Google 요청 안 함 |
| `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` | `~/.config`, `~/.cache` |

모든 응답에 `schema`, `ok`, `source`(엔드포인트나 인덱스 버전, 조회 시각, 캐시 여부), `retrieved_at`, `cached`,
`complete`, `warnings`가 들어갑니다. 목록은 첫 조회에 출처가 알려 준 결과가 모두 들어왔을 때만 `complete`입니다.
오류는 `ok: false`, 오류 코드, 0이 아닌 종료 상태로 stdout에 나오고 캐시에 저장하지 않습니다.

응답은 `~/.cache/patgr/cache.db`에 저장합니다. KIPRIS 검색은 하루, 상세·청구항·이력은 7일, Google은 갱신하거나
지우기 전까지 씁니다. 캐시 응답은 원래 조회 시각을 유지하며 호출 한도를 쓰지 않습니다.

## 제약

- KIPRIS `claims`는 서지정보에 있는 청구항 원문입니다. 어느 공보 단계의 청구항인지는 KIPRIS가 알려 주지 않습니다.
  `status`의 사건만으로 권리가 살아 있는지 판단할 수는 없습니다.
- `status`는 캐시가 없으면 KIPRIS 상품 두 개를 호출합니다. 요청은 `plus.kipris.or.kr`에 HTTPS로만 보내고, 리디렉션을
  따라가거나 HTTP로 바꾸지 않습니다. 전송 실패는 한 번 다시 시도하고, 제공자가 보낸 응답은 다시 시도하지 않습니다.
- Google Patents는 비공식 경로이고 쉽게 막힙니다. 403·429·503은 다시 시도하지 않고 대기 시간을 지키며, 그동안에도
  캐시된 Google 응답은 읽을 수 있습니다.
- `call`에 `--param`을 주지 않으면 등록표의 예제 값을 그대로 씁니다. 예제 날짜를 오늘로 바꾸지 않습니다.
- KIPRIS 자료는 KIPRIS Plus 상품 약관과 이용 기간을 따릅니다.

[기여 안내](CONTRIBUTING.md) · `cargo test --locked` · [MIT](LICENSE) · [데이터 출처](NOTICE)

비공식 도구입니다. 특허청, KIPRIS, Google, IFI CLAIMS, EPO와 관계가 없습니다.
