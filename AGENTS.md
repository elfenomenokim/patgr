# patgr

## Set up for a user

1. Check `rustc --version` and `cargo --version` (current stable) and a C
   compiler (`cc --version`; Xcode Command Line Tools on macOS, build-essential
   on Debian/Ubuntu, MSVC Build Tools on Windows). If Rust is missing, install
   it from https://rustup.rs/.
2. Run `cargo install --git https://github.com/elfenomenokim/patgr --locked`
   (or `cargo install --path . --locked` in a checkout). Check that Cargo's
   bin directory is on PATH: `patgr --version` prints `patgr 0.3.0` or later.
3. Run `patgr claims US11234567B2 | jq -c '[.source[].provider, .record.claim_count]'`.
   Success is `["index",19]`. US lookups need no account.
4. Only the person can do these, for Korean data:
   - "Sign up at https://plus.kipris.or.kr and request the products
     특허·실용 공개·등록공보 (search, bibliography, claims) and
     특허·실용 행정처리 이력 (status). Tell me when they are approved."
   - "Put the key in your environment as KIPRIS_API_KEY, or in
     ~/.config/patgr/config.toml as kipris_api_key, readable only by you.
     Do not paste it to me."
5. Run `patgr auth status | jq -c .record`: `"configured":true` means a key is
   set (no network call). Then `patgr search 센서 --rows 1 | jq -c '{ok, error}'`
   should print `{"ok":true,"error":null}`.
6. When a check fails, read `error.code`:
   - `missing_key`: step 4 is not done, or the variable is not exported.
   - `auth_error` or a KIPRIS result code: the product is not approved yet or
     the key was copied wrongly; ask the person to check the KIPRIS Plus account.
   - `index_unavailable`: no network to the index host; retry later, run
     `patgr index pull`, or set `PATGR_INDEX_URL=` to fall back to Google.
   - Google `blocked` or a cooldown time: wait until that time. Do not lower
     the pacing variables to get around it.

## Development

Use `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`,
`cargo test --locked` and `cargo build --release --locked`. Tests are offline:
they read `tests/fixtures/` and set `PATGR_INDEX_URL` empty.

- `main.rs` and `cli.rs`: commands, the `patgr/1` envelope, exit codes.
- `kipris.rs`, `catalog.rs`, `kipris_operations.json`: KIPRIS Plus products.
- `google.rs`: Google Patents search, pages, pacing and cooldown.
- `index.rs`: the US claims index (format, build, pull, remote range reads).
- `id.rs`: patent number parsing. `xml.rs`: XML to JSON and normalized fields.
- `cache.rs`, `config.rs`, `error.rs`, `output.rs`: storage, settings, typed errors, JSON/YAML.

Rules a test will not catch:

- Never put the KIPRIS key in an argument, URL you print, error, cache key or fixture.
- Fixtures hold public records only, with personal fields removed.
- Keep KIPRIS on HTTPS with no redirects. Never retry a provider reply.
- Never shorten the Google interval or cooldown defaults.
- The index format is versioned; a reader must refuse a format it does not know.
- Stdout is one JSON or YAML document; nothing else goes there.
