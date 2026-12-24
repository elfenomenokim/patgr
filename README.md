<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" alt="patgr logo: a page of numbered claims">

# patgr

A command-line tool for turning an invention disclosure into a Korean patent specification draft with cited prior art. You can start with a rough problem from work and compare possible solutions before drafting.

[한국어](README.ko.md) · Rust 2021

[![license](https://img.shields.io/github/license/elfenomenokim/patgr)](LICENSE)

[Install](#install) · [Quick start](#quick-start) · [Why](#why) · [Reference](#reference) · [Limits](#limits)

</div>

The US claims snapshot holds 37,869,964 publications, 19,088,576 of them with English claims (version 20261219T040542Z).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-dark.gif">
    <img width="880" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-light.gif" alt="patgr draft checks the completed plant-pot case, shows its closest publication and remaining difference, renders the draft, and displays Korean claim 1">
  </picture>
</p>

## Install

Install current stable Rust and a C compiler, then run:

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --version    # patgr 0.13.1
```

From a checkout, use `cargo install --path . --locked`. patgr is not on crates.io.
We ran this release on Apple-silicon macOS. CI builds and tests the exported tree on macOS, Linux and Windows.

## Quick start

### 1. Install the US search indexes

```sh
patgr index fetch
```

The default is `--what bm25,citations`: about 32 GB from the public
[patgr-data/us-patent-prior-art](https://huggingface.co/datasets/patgr-data/us-patent-prior-art)
dataset on Hugging Face. No Hugging Face account is needed. Files are SHA-256 verified before their paths are saved in `patgr/config.toml`.
Rerun the same command to resume an interrupted download. Use `--dir PATH` for another disk.

For fully offline claim verification and date checks, also run:

```sh
patgr index fetch --what claims    # about 19 GB
```

Without that component, `check` reads only the needed claims from the public claims dataset. `--offline` never makes those remote reads.

### 2. Check an idea

```sh
printf '%s\n' 'A plant pot comprising a water reservoir, a soil moisture sensor, and a pump that waters the soil when the sensor reads dry.' > idea.txt
patgr check --idea idea.txt --date 2020-01-01 --top 3 --out chart.json --report chart.md | jq .record.verdict
jq -r '.evidence[] | [.element, .reference, .status, .quote[:62]] | @tsv' chart.json
```

Output of this run against the full US index:

```text
"candidates-found"
E1      US2010139160A1  partial A plant pot according to claim 4 wherein said soil moisture se
E2      US2010139160A1  partial (a) a soil moisture sensor adapted to be embedded in the soil
E1      US9084397B2     partial The temperature control system as recited in claim 1, further
E2      US9084397B2     missing
E1      US8836504B2     partial mounting a mobile, self-powered sensor clip or sensor unit on
E2      US8836504B2     missing
```

`chart.md` is the readable claim chart. `chart.json` retains source IDs, dates, claim snapshots, locators and hashes for replay:

```sh
patgr check verify chart.json --offline | jq -c '.record | {verified, verified_quotes}'
{"verified":true,"verified_quotes":4}
```

A missing index is an error, not an empty success. Run `patgr index fetch`, or pass an existing BM25 folder with `--index DIR`.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dark.gif">
    <img width="880" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/light.gif" alt="patgr check compares a plant-pot idea with three US patents, shows exact quotes or missing for each element, then verifies the saved chart offline">
  </picture>
</p>

### 3. Draft a Korean specification

Save the work problem or disclosure to `disclosure.txt`. Use the [invented plant-pot walkthrough](docs/draft-quick-start.md) to try the full sequence.

```sh
patgr draft new --idea disclosure.txt --date 2020-01-01 --dir case
patgr draft next case | jq '.record | {step, instructions, output_schema}'
```

Submit each answer with `draft put` using the step named in the packet. Run `patgr draft status case` to see which steps are complete. Once `next` reports `review_ready`, run `patgr draft render case --out output`.

For a long disclosure, start by selecting up to 12 technical elements and quoting the original text. In `search`, you or your agent search and record the queries and candidate decisions. patgr looks up retained public IDs, then checks literal quotes as you work through comparison, differences, development, questions, claims, specification, drawings and abstract. It does not write the answers for you. Keep private text out of public queries and the case folder out of Git.

The local US BM25 index matches English terms only. Save short, generic English terms in `query_en.txt`, then run:

```sh
patgr check --idea query_en.txt --top 10 --verify-top 3 --offline --out chart_en.json --report chart_en.md
```

Log the retained IDs in `search`. If `check` warns that it found no English terms or no hits, revise the query; an empty result does not rule out prior art.

Changing an earlier answer marks later answers stale. `next` shows the previous answer for editing, or retrieve it with `patgr draft show case --step spec`. Re-submit each stale answer before rendering.

You can start with a rough work problem. `develop` records searched technical changes, why they might differ, and what to test. A person chooses with `patgr draft develop case --accept D2 --note inventor.txt` (the inventor's own confirmation that they can carry out the change) or `--none`. Accepting restarts comparison; if no supported difference remains, render only the review with `--review`. Blocked and unchosen ideas do not enter the draft.

This is the verdict excerpt from the [plant-pot draft walkthrough](docs/draft-quick-start.md). A bare moisture threshold was already known; the draft retained two consecutive dry readings as the pump-start condition:

```text
- 가장 가까운 비교 문헌: KR102033649B1
- 남은 차이: 수분 센서의 두 건조 측정값이 연속일 때에만 펌프를 기동시키는 조건. — 한 번의 일시적인 건조 측정값만으로는 펌프가 기동하지 않도록 한다.
```

Mark an unsolved problem as `problem` and an implemented mechanism as `feature`. Only features enter claim comparison. A device claim names the complete subject at the end; a true dependent closes with that same subject. For example:

```text
【청구항 1】
저수조; 수분 센서; 펌프; 및 상기 수분 센서의 연속한 두 측정값이 모두 건조 기준을 충족할 때에만 상기 펌프를 기동하는 급수 제어기를 포함하는 자동 급수 화분.

【청구항 2】
제1항에 있어서, 상기 저수조의 저수위가 검출되면 상기 급수 제어기가 상기 펌프의 기동을 금지하는 자동 급수 화분.
```

Rendering writes `명세서.hwpx`, `명세서.md`, `검토.md`, and SVG/TIFF drawings. Install a local Korean font such as Noto Sans CJK KR to render the figures. Use parts for block diagrams and action labels for method flowcharts, with optional `S100`-style step numerals and two labelled exits per decision. The unedited plant-pot example converted to HLZ in MOIP-Editor 1.1.0.9; nothing was filed. Check each new file separately. The `【NNNN】` numbers in `명세서.md` are for review and differ from the editor-assigned paragraph numbers.

<p align="center">
  <img width="400" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dish-rack-flow.png" alt="patgr-rendered method flowchart for an invented dish rack: check the water level, start siphon drainage when it rises, and stop drainage when it falls">
</p>

*Figure 2 from the invented dish-rack draft. This is a rendered method flowchart, not a mechanical drawing.*

### 4. Optional: add Korean results

Sign up for [KIPRIS Plus](https://plus.kipris.or.kr) and approve "특허·실용 공개·등록공보" for search, bibliography and claims. Set the key in your environment, or put `kipris_api_key = "…"` in `~/.config/patgr/config.toml`, readable only by you. Never pass it as a command argument.

```sh
export KIPRIS_API_KEY='your-key'
patgr auth status | jq -c .record
patgr check --idea idea.txt --jurisdiction KR --date 2020-01-01
# Search both lanes and interleave their candidates:
patgr check --idea idea.txt --jurisdiction ALL --date 2020-01-01
```

KR mode needs Korean words in the idea; elements without any are listed under `not_searched`. It sends KIPRIS the generated search keywords and the application IDs selected for claims lookup. US-only mode needs no KIPRIS key.

## What it does

### Draft a specification

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/draft-flow.dark.png">
    <img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/draft-flow.light.png" width="560" alt="Your problem or invention is compared with published claims. The inventor can accept a searched change, which restarts the comparison. If a difference is left, patgr writes the claims, description and drawings as an HWPX file for an attorney to review. If nothing is left, you get a review report only.">
  </picture>
</p>

- **Draft:** take a work problem or disclosure through a search receipt and comparison to Korean claims, a specification, drawings and a review report. See rejected broader wording and differences left out of the independent claims.

### Check prior-art evidence

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.dark.png">
    <img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.light.png" width="560" alt="An idea, claims or code is split into parts. US patents are searched on your disk, Korean ones through KIPRIS if you ask. Claims published before your date are read; each part gets an exact quote or is marked missing in a claim chart you can check again offline. What could not be searched is named; if nothing could be searched, you get an error.">
  </picture>
</p>

- **Intake:** split an idea into editable elements, parse numbered claims and their dependencies, or inspect Rust, Python, JavaScript, TypeScript and C/C++ repositories without running them.
- **Candidates:** search a local US BM25 index, follow one hop of backward and forward citations, and optionally add KIPRIS results. The release default is `bm25,citations`; dense retrieval is not enabled.
- **Evidence:** fetch the relevant claims, check dates, preserve exact source quotations and build an element-by-reference matrix. A partial shared-term match is labelled `partial`, not presented as full disclosure.
- **Review:** save JSON and Markdown reports, replay their consistency offline, and export verified reports as CSV. The report names what was not searched, see [Results and errors](#results-and-errors).

Use `--plan-only` to edit the elements before any retrieval:

```sh
patgr check --idea idea.txt --plan-only | jq .record > plan.json
# Edit plan.json, then:
patgr check --elements plan.json --date 2020-01-01 --out chart.json --report chart.md
```

## Why

Use `draft` after finding prior art: it keeps the comparison and the person's choices with the Korean draft. Use `check` when you only need a report that traces each match back to a source claim and quotation.

| Alternative | What it does better | Where patgr fits |
| --- | --- | --- |
| Search tools + a document editor | free-form research and drafting | `draft` records the comparison and choices before rendering the Korean packet |
| [Google Patents](https://patents.google.com) | worldwide full-text search, drawings, families and translations | local US retrieval, reproducible JSON, exact claim quotes and offline replay |
| [PQAI](https://projectpq.ai/) | semantic web search over patents and technical literature | deterministic local BM25 and citation expansion with saved evidence |
| KIPRIS Plus called directly | every approved product and field | one command for Korean candidates, claims, pacing, caching and a shared chart |

The measured comparison is small and does not establish general superiority; see [Limits](#limits) and [RESULTS.md](RESULTS.md).

## Data and network use

- `index fetch` downloads public index files from Hugging Face. US BM25 and citation searches then run locally.
- US claim and date verification reads the local claims index when installed. Otherwise it asks the public Hugging Face claims index for the selected publication numbers; `--offline` forbids remote reads.
- KR mode sends search keywords and selected application IDs to `plus.kipris.or.kr` over HTTPS. Other KIPRIS commands send the query or patent ID you request.
- Google Patents is used only for its explicit commands, non-US document fallbacks, or `--refresh` where documented. Google requests are paced and cached.
- No idea, claim or repository content goes to an LLM by default. `--llm auto` explicitly permits derived feature wordings to go to the configured wording provider, without raw source files or paths. The separate experimental `PATGR_RETRIEVAL=model` and `PATGR_QUERY_LIVE=1` opt-ins send idea segments to Gemini; neither is part of the default check.

## Reference

### Draft commands

| Command | What it does |
| --- | --- |
| `patgr draft new --idea FILE --dir CASE` | Create a local case from the work problem or disclosure. |
| `patgr draft next CASE` | Read the next step, its instructions and answer schema. |
| `patgr draft put CASE --step STEP --file FILE` | Validate and save an answer; mark affected later answers stale. |
| `patgr draft show CASE --step STEP` | Read the current or stale answer for one step. |
| `patgr draft status CASE` | See step states, reference gaps and unanswered questions. |
| `patgr draft develop CASE --accept ID --note FILE` or `patgr draft develop CASE --none` | Record the inventor's choice; accepting sends the case back to comparison. |
| `patgr draft lint FILE` | Check standalone Korean claim text. |
| `patgr draft render CASE --out DIR` | Write the draft and review; add `--review` for the review only. |
| `patgr draft restore CASE --reference ID` | Bring back a dropped publication and redo the affected comparison steps. |

### Search and evidence commands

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

| Option | Effect |
| --- | --- |
| `--index DIR` | use this BM25 folder instead of the configured one |
| `--top N` | retain up to N eligible candidates per element, default 50 |
| `--verify-top N` | fetch claims for up to N eligible candidates per element, default 10 |
| `--date DATE` | retain only publications strictly before this idea or priority date |
| `--offline` | use local indexes only; KR-only checks instead explain that network access is required |
| `--out FILE`, `--report FILE` | save chart JSON and Markdown |
| `--json`, `--yaml` | select output format; stdout is always one document |

### Results and errors

Read `complete` before an empty result. Exit code 0 comes with `"ok": true`, 1 with a typed `error.code`, 2 when the command line cannot be parsed and 4 when a saved report fails `check verify`.

| Answer of `patgr check` | Meaning |
| --- | --- |
| `"complete": true`, `insufficient-evidence` | every requested search ran; no sufficient match was found |
| `"complete": false` | part of it did not run: `record.not_searched` names lane, elements and reason, `record.warnings` says which claims could not be read |
| `not-searched` as finding or verdict | nothing was searched there, so it says nothing about prior art |
| error `unsupported_jurisdiction` | European patents (`--jurisdiction EP`) cannot be searched; use US, KR or ALL |
| error `not_searched` | no usable words: KR needs Korean words, US needs English ones |
| error `dates_unavailable` | `--date` was set, but no publication date of the candidates could be read |
| error `index_unavailable`, `missing_key`, `offline_unavailable` | the index, the KIPRIS key or the network is missing |

After an error no report file is written. Markdown and CSV reports list the unsearched parts and the warnings first.

### Patent lookup

Patent lookup commands are also available:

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

| Variable | Purpose |
| --- | --- |
| `KIPRIS_API_KEY` | KIPRIS credential; `kipris_api_key` in `config.toml` is the alternative |
| `PATGR_PRIOR_ART_INDEX` | override the BM25 folder |
| `PATGR_CITATION_TABLE` | override the citation table file |
| `PATGR_INDEX_DIR` | use a local claims index folder |
| `PATGR_INDEX_URL` | alternate claims host; empty disables the remote claims index |
| `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` | move `~/.config` and `~/.cache` |

US claims data comes from Google Patents Public Data by IFI CLAIMS Patent Services and Google, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Keep the attribution in [NOTICE](NOTICE) when sharing an index.

## Limits

- **Low measured recall.** On the frozen S7 set, examiner-citation recall was **2/38 for US** and **1/43 for KR** at both rank 20 and rank 50. On the same US queries, Google Patents found **1/38** at both depths and PQAI's free web interface found **0/38** at rank 20. This is one 25-US/25-KR-case measurement, not a general quality guarantee. See [RESULTS.md](RESULTS.md).
- **Small closeness study.** In six US cases, the iterative agent search ranked nearer than both the saved one-shot top three and the examiner references in all six; no document was genuinely close in two. The result uses claim and abstract excerpts, one scorer, imperfect blinding, unequal search exposure and some translated or truncated records. It is not a recall result or a judgment of examiner citations. See the [study notes](docs/draft-quick-start.md#closeness-study).
- **Drafts need review.** Have a patent attorney review the disclosure, scope and search. Search is not exhaustive. SVG/TIFF drawings cover block diagrams and flowcharts, not filing-ready mechanical views. A local render is not filing acceptance.
- **Not legal advice or a verdict.** patgr does not decide novelty, inventive step, patentability, validity, infringement or freedom to operate. `insufficient-evidence` and an empty result do not prove that prior art is absent. Have a qualified patent professional review the evidence and filing deadlines.
- **Incomplete coverage.** The default uses lexical BM25 and one citation hop, not dense retrieval. Paraphrases and uncited documents can be missed. European patents (`--jurisdiction EP`) cannot be searched and are refused, `patgr family` returns an error, and `patgr status` answers for Korean applications only.
- **Source limits.** KIPRIS claims are tied to an application rather than a verified publication stage. Google Patents is unofficial and can rate-limit. Pre-1976 US claims can be incomplete. Verify anything you rely on against official records.
- **Offline limits.** Offline US retrieval needs a local BM25 index; verified claim quotes and date checks need the local claims component. KR-only checks need network access.
- **Optional integrations.** Repository wording and experimental model queries fall back or stop with a typed error when their separately configured provider is unavailable. The deterministic default does not need them.

[Contributing](CONTRIBUTING.md) · `cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked` · [MIT](LICENSE) · [Data attribution](NOTICE)

Unofficial. Not affiliated with KIPO, KIPRIS, Google, IFI CLAIMS, PQAI or the EPO.
