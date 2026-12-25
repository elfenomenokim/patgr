<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" height="96" alt="patgr logo: a numbered claim document">

# patgr

**Turn a few lines about your invention into a Korean patent draft, checked against real claims.**

[한국어](https://github.com/elfenomenokim/patgr/blob/main/README.ko.md) · [Install](#install) · [First use](#first-use) · [Commands and limits](https://github.com/elfenomenokim/patgr/blob/main/docs/guide.md)

[![tests](https://github.com/elfenomenokim/patgr/actions/workflows/tests.yml/badge.svg)](https://github.com/elfenomenokim/patgr/actions/workflows/tests.yml) [![license](https://img.shields.io/github/license/elfenomenokim/patgr)](https://github.com/elfenomenokim/patgr/blob/main/LICENSE)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-dark.gif">
    <img width="880" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-light.gif" alt="A plant-pot draft: the closest patent, the remaining difference and claim 1, in Korean">
  </picture>
</p>

patgr is a free command-line tool for people who file patents in Korea. Your coding agent searches the web for similar patents and writes the draft one step at a time; patgr sets the steps, fetches the claims, checks the quotes against them and keeps the record. The output is in Korean.

Try asking:

- "Use patgr to draft a patent specification from idea.txt"
- "Use patgr to read the claims of US11234567B2 and explain the independent ones"
- "Use patgr to show which patents US11234567B2 cites"

## Why use it

- **No big download to start.** patgr has no sign-up (your agent has its own plan), and once installed it reads US patent claims. The example below took about 5 minutes after install, on a Mac with Claude Sonnet.
- **Quotes are checked.** A comparison that quotes words the claim does not contain is rejected.
- **The inventor decides.** Improvements the agent proposes are labelled as proposals, and nothing moves on until you pick one or decline.
- **You get files to hand over.** A specification (HWPX for Korea's filing editor, and Markdown), block and flow drawings, and a review report with the searches and the remaining differences. The patent office's editor converted our example HWPX to its filing format; nothing was filed.

## Install

You need [Rust](https://rustup.rs/) and a C compiler: `xcode-select --install` on macOS, build-essential on Linux, MSVC Build Tools on Windows. The first build takes a few minutes.

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --version
```

A version such as `patgr 0.13.2` means it works. Drawings need a Korean font: macOS has one; elsewhere install Noto Sans CJK KR.

## First use

**1. Install it** as above. You also need Claude Code or Codex.

**2. Check that it runs.** No account is needed; this prints the 19 claims of a US patent as JSON.

```sh
patgr claims US11234567B2
```

**3. Save `idea.txt` in an empty folder,** as UTF-8. It is a made-up plant pot that waters itself only after two dry readings in a row.

```text
화분 본체, 저수조, 수분 센서, 펌프 및 급수 제어기를 포함하는 자동 급수 화분.
토양 수분의 반복 측정값으로 건조를 감지할 때 저수조의 물을 토양으로 보내는 급수 제어.
수분 센서의 두 건조 측정값이 연속일 때에만 펌프를 기동시키는 조건.
```

**4. Start `claude` or `codex` in that folder and ask.** Read each command and web search before you allow it. For a real invention, read [Before you use it](#before-you-use-it) first.

```text
Draft a Korean patent specification from idea.txt. Start with `patgr draft new` and follow the steps that `patgr draft next` gives until review_ready. The cutoff date is 2020-01-01. The invention is made up.
```

Only patents published before the cutoff date are compared; for a real invention use today or your priority date.

**5. When it stops to ask which improvement to take,** answer "none" for this example. The `output` folder then has `명세서.hwpx` (specification), `검토.md` (review) and the drawings. Cited patents and wording differ between runs.

## Before you use it

- **It is a draft.** patgr does not decide whether you can get a patent. Have a patent attorney review it before filing.
- **It misses prior art.** In a test, the built-in `check` search, which needs a downloaded index, found 2 of 38 US documents that examiners had cited. No result does not mean none exists.
- **Be careful with a real invention.** Your text goes to the Claude or Codex service. In our trial the agent also put the key feature into its web searches.
- **Wider search needs setup.** US search with `check` takes an index of about 32 GB; Korean patents need a [KIPRIS key](https://github.com/elfenomenokim/patgr/blob/main/docs/guide.md#korean-patents).
- **Tried on macOS.** Linux and Windows are only built and tested automatically.

[Commands, search setup and all limits](https://github.com/elfenomenokim/patgr/blob/main/docs/guide.md) · [The plant-pot example in full](https://github.com/elfenomenokim/patgr/blob/main/docs/draft-quick-start.md) · [Changes](https://github.com/elfenomenokim/patgr/blob/main/CHANGELOG.md) · [Contributing](https://github.com/elfenomenokim/patgr/blob/main/CONTRIBUTING.md)

---

If a blank specification has ever stopped you, a star helps the next inventor find this. Something wrong? [Open an issue](https://github.com/elfenomenokim/patgr/issues).

[MIT](https://github.com/elfenomenokim/patgr/blob/main/LICENSE) · [Data attribution](https://github.com/elfenomenokim/patgr/blob/main/NOTICE) · A personal project, not affiliated with KIPO, KIPRIS or Google.
