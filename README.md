<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" alt="patgr logo: a page of numbered claims">

# patgr

A command-line patent review aid: turn an idea into elements, retrieve prior-art candidates, and build a claim chart with verified source quotations.

[한국어](README.ko.md) · Rust 2021

[![license](https://img.shields.io/github/license/elfenomenokim/patgr)](LICENSE)

[Install](#install) · [Quick start](#quick-start) · [Why](#why) · [Reference](#reference) · [Limits](#limits)

</div>

The US claims snapshot holds 37,869,964 publications, 19,088,576 of them with English claims (version 20261219T040542Z).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/dark.gif">
    <img width="900" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/light.gif" alt="patgr check compares a plant-pot idea with three US patents, shows exact quotes or missing for each element, then verifies the saved chart offline">
  </picture>
</p>

## Install

Install current stable Rust and a C compiler, then run:

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --version    # patgr 0.12.0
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

Output of this run against the full US index (the demo above shows the same commands and result):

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

### 3. Optional: add Korean results

Sign up for [KIPRIS Plus](https://plus.kipris.or.kr) and approve "특허·실용 공개·등록공보" for search, bibliography and claims. Set the key in your environment, or put `kipris_api_key = "…"` in `~/.config/patgr/config.toml`, readable only by you. Never pass it as a command argument.

```sh
export KIPRIS_API_KEY='your-key'
patgr auth status | jq -c .record
patgr check --idea idea.txt --jurisdiction KR --date 2020-01-01
# Search both lanes and interleave their candidates:
patgr check --idea idea.txt --jurisdiction ALL --date 2020-01-01
```

KR mode sends KIPRIS the generated search keywords and the application IDs selected for claims lookup. US-only mode needs no KIPRIS key.

## What it does

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.dark.svg">
    <img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/diagrams/check-flow.light.svg" width="480" alt="An idea is split into elements; the US index and optionally KIPRIS return candidates; claims published before the date are compared with each element; each cell holds an exact quote or is marked missing; the chart can be replayed offline">
  </picture>
</p>

- **Intake:** split an idea into editable elements, parse numbered claims and their dependencies, or inspect Rust, Python, JavaScript, TypeScript and C/C++ repositories without running them.
- **Candidates:** search a local US BM25 index, follow one hop of backward and forward citations, and optionally add KIPRIS results. The release default is `bm25,citations`; dense retrieval is not enabled.
- **Evidence:** fetch the relevant claims, check dates, preserve exact source quotations and build an element-by-reference matrix. A partial shared-term match is labelled `partial`, not presented as full disclosure.
- **Review:** save JSON and Markdown reports, replay their consistency offline, and export verified reports as CSV. The report records what was not searched.

Use `--plan-only` to edit the elements before any retrieval:

```sh
patgr check --idea idea.txt --plan-only | jq .record > plan.json
# Edit plan.json, then:
patgr check --elements plan.json --date 2020-01-01 --out chart.json --report chart.md
```

## Why

A patent search result is useful only when you can inspect why it matched. patgr keeps the path from input element to candidate, source claim and quotation in one local report instead of returning a score or a patentability answer.

| Alternative | What it does better | Where patgr fits |
| --- | --- | --- |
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
- **Not legal advice or a verdict.** patgr does not decide novelty, inventive step, patentability, validity, infringement or freedom to operate. `insufficient-evidence` and an empty result do not prove that prior art is absent. Have a qualified patent professional review the evidence and filing deadlines.
- **Incomplete coverage.** The default uses lexical BM25 and one citation hop, not dense retrieval. Paraphrases and uncited documents can be missed. EP is a stub; international family and legal-status coverage are not shipped.
- **Source limits.** KIPRIS claims are tied to an application rather than a verified publication stage. Google Patents is unofficial and can rate-limit. Pre-1976 US claims can be incomplete. Verify anything you rely on against official records.
- **Offline limits.** Offline US retrieval needs a local BM25 index; verified claim quotes and date checks need the local claims component. KR-only checks need network access.
- **Optional integrations.** Repository wording and experimental model queries fall back or stop with a typed error when their separately configured provider is unavailable. The deterministic default does not need them.

[Contributing](CONTRIBUTING.md) · `cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked` · [MIT](LICENSE) · [Data attribution](NOTICE)

Unofficial. Not affiliated with KIPO, KIPRIS, Google, IFI CLAIMS, PQAI or the EPO.
