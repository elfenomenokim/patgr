<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" alt="patgr logo: a page of numbered claims">

# patgr

A command-line patent reader: KIPRIS Plus for Korea, a published claims index for the US, Google Patents as a paced fallback.

[한국어](README.ko.md) · Rust 2021

[![license](https://img.shields.io/github/license/elfenomenokim/patgr)](LICENSE)

[Install](#install) · [Quick start](#quick-start) · [Why](#why) · [Reference](#reference) · [Limits](#limits)

</div>

The default US index holds 37,869,964 publications, 19,088,576 of them with English claims (`patgr index status`, version 20261219T040542Z).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dark.gif">
    <img width="900" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/light.gif" alt="patgr reads 19 claims of US11234567B2 from the index, then lists three recent KIPRIS applications by an applicant">
  </picture>
</p>

## Install

With current stable Rust and a C compiler (SQLite is compiled in):

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --help
```

From a checkout, use `cargo install --path . --locked`. patgr is not on crates.io yet.
We ran it on macOS on Apple silicon. The test workflow also builds and tests it on Linux and Windows.

US `show` and `claims` need no account. Korean data needs a free
[KIPRIS Plus](https://plus.kipris.or.kr) key with the products you call approved on that account:
"특허·실용 공개·등록공보" for search, bibliography and claims, and "특허·실용 행정처리 이력" for `status`.
Set `KIPRIS_API_KEY` in your environment, or put `kipris_api_key = "…"` in
`~/.config/patgr/config.toml` and make the file readable only by you. The environment wins;
`XDG_CONFIG_HOME` moves the config folder. Never pass the key as an argument.

## Quick start

Output is one JSON document per command (`patgr/1`). These runs are from December 19, 2026; `jq` only picks fields.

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

`auth status` reads local configuration only and spends no quota. A failure is a typed error, not an empty list:

```console
$ KIPRIS_API_KEY= patgr search 센서 --fresh | jq -c '{ok, error}'
{"ok":false,"error":{"code":"missing_key","message":"Set KIPRIS_API_KEY or configure kipris_api_key in patgr/config.toml."}}
```

## Where answers come from

| Question | Source | Account |
| --- | --- | --- |
| Korean search, applicant, bibliography, claims, status | KIPRIS Plus over HTTPS | free KIPRIS Plus key |
| US bibliography and claims | the [US claims index](#us-claims-index), then Google Patents if the index has no answer | none |
| Other countries' bibliography, claims, citations | Google Patents, paced and cached | none |
| International search | Google Patents only with `--source google` | none |
| International family and legal status | EPO OPS, planned and not shipped; returns `unsupported_provider` | — |

Search goes to KIPRIS in any language unless you add `--source google`.

## Why

Patent work starts with screening: does this number exist, what do its claims say, who filed it, where is it in prosecution.
Each office answers on its own site in its own format. patgr gives one command and one JSON shape for those questions,
caches every successful answer, and tells you which source answered and whether the answer is complete.

| Tool | What it does better | What patgr adds |
| --- | --- | --- |
| [KIPRIS](https://www.kipris.or.kr) website | full text, drawings, PDFs, interactive search | scriptable output, normalized fields, a cache that spends no quota on repeats |
| KIPRIS Plus REST API called directly | every product, not only the registered ones | one client for several products, typed errors, the key kept out of arguments and output |
| [Google Patents](https://patents.google.com) | worldwide full-text search, families, machine translation | US claims without a Google request, a persisted cooldown when Google blocks |
| [Google Patents Public Data](https://github.com/google/patents-public-data) on BigQuery | SQL over every field and country | no cloud account or billing; about 8 KB fetched per US lookup |
| [EPO OPS](https://www.epo.org/en/searching-for-patents/data/web-services/ops) | official worldwide family and legal status | not a replacement; patgr plans to use OPS for those questions |

The index and Google are screening sources. Check anything you rely on against the office's official record.

## US claims index

The default index is the dataset [patgr-data/us-patent-claims](https://huggingface.co/datasets/patgr-data/us-patent-claims)
on Hugging Face (CC BY 4.0). It holds titles, dates and English claims for 22.3 million US publications,
19.1 million of them with claims (2026-12-19 build). It also stores titles and dates for 9.3 million EP and
6.3 million WO publications; `show` and `claims` do not use those yet.

```sh
patgr claims US11234567B2                 # fetches about 8 KB per lookup
patgr index status
patgr index pull                          # optional: keep the 50 MB key file locally
patgr index pull --full                   # optional: the whole index (18.9 GB), usable offline
PATGR_INDEX_DIR=/path/to/index patgr claims US2495842
```

`PATGR_INDEX_DIR` (a local folder) is read before `PATGR_INDEX_URL`. Without either variable patgr reads the
published dataset. `PATGR_INDEX_URL` points elsewhere (https with HTTP Range support; http only for a loopback
host), and an empty value turns the index off, so US lookups go to Google. The first remote lookup downloads a
0.4 MB directory and dictionary into `~/.cache/patgr/index/`. A pulled index stays on its version until the next
`pull`; older versions' files are not removed.

Google is asked only when the index does not have the publication or, for `claims`, has no English claims for it.
If a configured index cannot be read, the command returns `index_unavailable` instead of using Google;
`--refresh` goes to Google directly. Index answers have `provider: "index"`. Without a kind code the earliest
publication with claims is returned, and `other_publications` lists the rest. Cancelled claims are listed in
`cancelled_claims`, not counted. Before 1976 the dataset often holds one claim of several and sometimes skips a
number; such answers carry a warning and `complete: false`. The index has no abstract, assignee or citations,
so `show` reports `complete: false`.

To build your own, export `publication_number`, `title`, `claims`, `publication_date`, `grant_date`,
`filing_date` and `priority_date` as gzip JSON lines, then run `patgr index build --src DIR --out DIR`.
Publish every file in the output folder together. The format is described in `src/index.rs`.

Data: “Google Patents Public Data” by IFI CLAIMS Patent Services and Google, licensed under a
[Creative Commons Attribution 4.0 International License](https://creativecommons.org/licenses/by/4.0/)
([Google's dataset description](https://github.com/google/patents-public-data/blob/master/tables/dataset_Google%20Patents%20Public%20Datasets.md)).
Changes: a subset of fields, decoded HTML entities, and claims split into numbered claims on lookup.
Keep this attribution when you share an index.

## Reference

```sh
patgr search 고대역폭메모리 --rows 3
patgr search 'high bandwidth memory TSV repair' --source google
patgr applicant 한국전자통신연구원 --rows 10 --page 11
patgr show 'KR 10-2024-0074287'            # detail is an alias
patgr claims 1020240074287 --yaml
patgr status 1020240074287 --fresh
patgr show US11234567B2
patgr claims EP1234567A1
patgr citations US11234567B2
patgr call patUtiModInfoSearchSevice patentClaimInfo --param applicationNumber=2020040000782
patgr cache stats
patgr cache clear                          # deletes only patgr's cached responses
```

| Command | Answers |
| --- | --- |
| `search QUERY` | keyword search; `--source google` for Google Patents |
| `applicant NAME` | applications by applicant, newest first |
| `show ID` (`detail`) | bibliography |
| `claims ID` | numbered claims; US index answers also mark `depends_on` and `independent` |
| `status ID` | Korean administrative history and legal events, in separate arrays |
| `citations ID` | Google Patents citations |
| `family ID` | reserved for EPO OPS; returns `unsupported_provider` |
| `call PRODUCT OPERATION` | any operation in [`src/kipris_operations.json`](src/kipris_operations.json), as structured XML |
| `auth status` | whether a key is configured, without a network call |
| `index build / pull / status` | the US claims index |
| `cache stats / clear` | the local response cache |

IDs: Korean application numbers (`1020240074287`, `KR 10-2024-0074287`) and US, EP, WO, CN and JP publication
numbers, including US design, plant and reissue numbers (`USD442199S`, `USPP20566P2`, `USRE15034E`).

| Option | Effect |
| --- | --- |
| `--json` | compact JSON, also the default when piped |
| `--yaml` | YAML |
| `--rows N` | rows per request, 1–500, default 10 |
| `--page N` | word search: page number; `applicant`: 1-based starting row (`--page 11` is the second block of 10) |
| `--fresh` | skip KIPRIS cache reads |
| `--refresh` | skip every cache and the index |

| Variable | Default |
| --- | --- |
| `KIPRIS_API_KEY` | none; or `kipris_api_key` in `config.toml` |
| `PATGR_INDEX_DIR` | unset |
| `PATGR_INDEX_URL` | the published dataset; empty turns the index off |
| `PATGR_GOOGLE_MIN_INTERVAL_SECS` | 8 seconds between Google requests, across processes |
| `PATGR_GOOGLE_COOLDOWN_SECS` | 6 hours of no Google requests after a 403, 429 or 503 |
| `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` | `~/.config`, `~/.cache` |

Every answer carries `schema`, `ok`, `source` (endpoint or index version, retrieval time, cache flag),
`retrieved_at`, `cached`, `complete` and `warnings`. A list is `complete` only when the first block holds
every result the provider reports. Errors go to stdout with `ok: false`, a code and a nonzero exit status,
and are never cached.

Responses are cached in `~/.cache/patgr/cache.db`: KIPRIS search for 1 day, KIPRIS detail, claims and events for
7 days, Google until you refresh or clear them. A cache hit keeps the original retrieval time and spends no quota.

## Limits

- KIPRIS `claims` returns the original-language text from the bibliography; KIPRIS does not say which
  publication stage it is. `status` events do not establish that a right is in force.
- `status` calls two KIPRIS products on a cache miss. Requests go only to `plus.kipris.or.kr` over HTTPS,
  never follow redirects and never fall back to HTTP. A transport failure is retried once, a provider reply never.
- Google Patents is unofficial and blocks quickly. patgr never retries a 403, 429 or 503; it waits out the
  cooldown, and cached Google answers stay readable meanwhile.
- With no `--param`, `call` uses the snapshot's sample values, not rebased sample dates.
- KIPRIS data stays subject to the KIPRIS Plus product terms and your subscription.

[Contributing](CONTRIBUTING.md) · `cargo test --locked` · [MIT](LICENSE) · [Data attribution](NOTICE)

Unofficial. Not affiliated with KIPO, KIPRIS, Google, IFI CLAIMS or the EPO.
