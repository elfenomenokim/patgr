# Contributing to patgr

## Before you start

For a new command, source or output field, open an issue with an example.
For a wrong answer include the patent number, the command and the `source` block of the output.
Do not post your KIPRIS key, cache files or private paths.
Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md).

## Set up

Use current stable Rust, Cargo and a C compiler. From the repository root:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

Tests run offline. They read recorded KIPRIS responses and Google Patents pages
under `tests/fixtures/` and set `PATGR_INDEX_URL` empty, so they never reach
KIPRIS, Google or the published index.

## Send a patch

- Describe what a user can now read or what used to go wrong.
- Add a test. A new provider response becomes a small fixture with the key,
  personal fields (inventors, agents, addresses, examiners) and unrelated
  sections removed; note its source in `tests/fixtures/README.md`.
- Keep stdout one JSON document and keep errors typed (`ok: false`, a code).
- Do not add retries for provider replies or shorten the Google pacing.
- Index format changes need a new format version in `src/index.rs`.
- Update the changelog and both READMEs when behavior changes.
- List tested and untested platforms.
- Review [AGENTS.md](AGENTS.md) before submitting.
