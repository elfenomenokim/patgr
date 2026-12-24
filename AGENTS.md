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

## Develop a work problem and draft a Korean specification

Use a build with `patgr draft --help` (from source: `cargo build --locked`, then
use `target/debug/patgr`). Keep the case and answers in a private working folder
outside Git. Do not put a confidential idea into a web query or upload its files.
This CLI prepares a draft; it does not give a patentability opinion or file it.

1. Save the rough work problem or inventor's disclosure unchanged to `idea.txt`;
   office forms can be used as-is. Pick the inventor-confirmed cutoff if known. Create a new
   case: `patgr draft new --idea idea.txt --date YYYY-MM-DD --dir case`.
   Omit `--date` rather than guessing. With `--offline`, kept and supplied IDs
   are fetched only from the local index (`PATGR_INDEX_DIR` may point to a verified
   installed claims index, also usable from a clean HOME). Add known publications
   with repeatable `--reference ID`; an optional replayable `check --out` chart is
   passed as `--chart FILE`. The chart must be for this same idea.
2. Run `patgr draft next case | jq .record`. Read the packet and save **only its
   answer JSON**, not the `patgr/1` envelope or the packet, to `answer.json`. Run
   `patgr draft put case --step STEP --file answer.json` with the actual step
   name. Inspect `.ok`, `.record.warnings`, and `.error` rather than assuming a
   write took effect. Corrections mark later answers stale, not deleted. `next`
   gives `stale_answer` for editing, and `patgr draft show case --step spec`
   retrieves it on demand. Re-put and validate each stale answer before render.
   Repeat `next` after every put.
   For `elements`, ignore form headers and administrative fields. Propose up to
   12 technical elements with `text` and one or more verbatim `quotes` from
   `idea.txt`; patgr assigns IDs and preserves the file and its hash. Label
   background problems `problem` and concrete mechanisms `feature`. Do not
   use problem statements as matches, differences or claim limitations.
   A short plain idea may go directly to `search`.
3. `search`: the agent, not the CLI, searches using short, generic terms and
   public IDs. The local US BM25 index matches English terms only. Put generic
   English terms in `query_en.txt` and run:
   `patgr check --idea query_en.txt --top 10 --verify-top 3 --offline --out chart_en.json --report chart_en.md`.
   Read `.complete` first: `false` means a lane or some claims were not searched
   (`record.not_searched`, `record.warnings`), so its empty result is no answer.
   Use the zero-hit or no-English warning to revise the query, not as proof of
   absence. For public searches, try English, Korean, Japanese and Chinese terms; read the claims,
   reuse public vocabulary/CPC groups, follow backward/forward citations and stop
   when nothing nearer is found (at most six rounds). For a live Google Patents
   search in this workspace use one task-owned tab through `atlas-browser`.
   Record every query/citation follow (`engine`, `text`, `language`, `round`,
   `at` in RFC3339), and every distinct candidate with `id`, first discovery
   `round`, `decision` (`kept`/`dropped`), `reason`, `near` (boolean), and `read`
   (`unread`, `abstract`, `claims`). Keep near documents regardless of country
   or accessibility; an unknown publication ID stays in the receipt with a
   note and is not fetched until you confirm and correct the ID. For kept IDs missing from the index, patgr fetches the
   public Google Patents page through its paced cache unless `--offline`.
   If patgr cannot fetch the claims, attach the original text via
   `patgr draft new --claims-text ID=FILE` (repeatable, also adds the reference)
   or the kept item's `claims_text` object in the search answer. The file/object
   is JSON with `url` (claims source), `at` (RFC3339 capture time),
   `publication_date`, `date_url` (date source), `language` (e.g. `zh`), and
   `claims` entries with `number` and `text`. Keep originals; optionally include
   `translation_language` and `translation` on individual claims. These claims
   are marked `에이전트 채록 · patgr 미수집` and the URLs and time are reported.
   When claims still cannot be read, keep the ID and mark only what you read;
   it appears under `미검토 근접 문헌` at the top of `검토.md`. The candidate
   table lists only candidates whose claims or abstract were read; other hits
   are counted in the report and retained in `case.json`.
   Also record `not_searched` engine/reason entries and `stop_reason`. If public
   search is not approved, record it as skipped, leave `queries` and `candidates`
   empty and use local evidence. To reconsider a dropped ID, run
   `patgr draft restore case --reference ID`, then redo `match` onward.
4. `match` needs one cell for each element/reference in the packet; copy a quote
   literally from the stated claim for `partial` or `disclosed`. Set
   `quote_language` to the packet's `claims_language` or alternate language;
   omission uses the primary text. Keep explanations separate from exact quotes. Distinguish
   missing evidence from proof that the feature is absent. `difference` records
   the closest comparable document plus supported differences and effects.
   In `develop`, propose distinct technical changes, including when there is no
   difference yet. Search each before showing it; record the rounds, closest
   claim quote, whether it already shows the mechanism, a test and the source
   (`disclosure` quote or `agent_proposal`). Do not send the distinguishing
   combination to public search. Save the proposals with `draft put --step develop`.
   Only the person chooses: `patgr draft develop case --accept D2 --note inventor.txt`
   (the inventor's own words confirming they can carry it out), or `--none`.
   Acceptance adds elements and reopens the whole match; use `developed` and
   the accepted candidate ID as the basis of a new difference. Without a supported
   difference after the choice, write only the review (`--review`).
   [Korean IP Office guidance (2026-06-09)](https://www.kipo.go.kr/ko/kpoBultnDetail.do?ntatcSeq=20927&aprchId=BUT0000029): AI cannot be named as an inventor; tell the patent attorney which parts AI proposed and where a person contributed to creating the invention.
   `questions` records real answers (or `null` for open questions). For control software, ask whether a processor-and-memory device
   and stored recording-medium instructions are supported if not stated.
   In `claims`, return `claims` and `scope`. State the distinguishing function
   one level above its implementation, compare it with the retained references,
   and record each rejected broader wording and its blocking reference. If the
   functional level is supported and not shown by the references, use it in
   claim 1 and put the implementation in the first dependents. Add one disclosed
   fallback per dependent and map each clause to its element or answered question.
   Close each claim with its claimed subject, not a bare `것` or an individual
   component. Join the required parts or steps to the subject with wording such
   as `포함하는`. A true dependent ends with the same subject as its parent.
   Do not claim unconfirmed hardware or recording-medium categories. The review
   flags differences left outside every independent claim for a person to decide.
5. `spec`: give the Korean `title` and its English translation in `title_en`,
   without braces. If a saved case predates `title_en`, resubmit its spec with
   both titles, then reapply the drawings and abstract. Describe a working
   embodiment using the claim terms and the planned drawing numerals. In `claim_terms` map each claim and 1-based limitation to
   `terms` copied from its wording and 1-based `paragraphs` in `detail`. Each
   term must appear literally in a cited paragraph, with the part numeral where used. Define claim terms, give an alternative for each
   element where the disclosure supports one, and link each dependent claim's
   technical effect to its added feature. Use full sentences for field,
   background, problem, solution, effects and figure descriptions. Explain
   parts directly in `detail`, without referring to claim numbers. Do not add
   unsupported detail or filler.
   Plan 1–8 nodes and up to 12 edges per figure. Allow two labelled side
   branches per node, excluding the direct edge to the next node. Keep node
   labels to 36 characters including the numeral and arrow labels to 4.
   Use parts for block diagrams; method flowcharts use action labels, optional
   `step_numeral` values such as `S100`, and two labelled exits per decision.
   Provide a short `solution` overview: saved claim words are appended directly.
   In `prior_art` supply only the publication ID from the case; patgr adds
   the citation form and date. `drawings` follows the saved
   plan and its numeral glossary. `abstract` summarizes the invention and names
   the representative figure. Use `patgr draft lint FILE` for standalone Korean
   claims.
6. When `next` reports `review_ready`, run its render command (usually
   `patgr draft render case --out output`). See the [plant-pot example](docs/draft-quick-start.md).
   Provide a local Korean font (`PATGR_DRAWING_FONT=/path/to/local/font.otf` if
   autodetection fails; e.g. installed Noto Sans CJK KR). Read `검토.md`, inspect
   `명세서.md`, open `명세서.hwpx` in Hangul if available and inspect the SVG/TIFF
   drawings. For an incomplete case use `--review` to produce `검토용.md` only.
   The `【NNNN】` numbers in `명세서.md` are for review and differ from the
   paragraph numbers that the patent-office editor assigns during conversion.
7. For local HLZ conversion, get **명세서작성기 (MOIP-Editor)** from the
   [official 특허로 download page](https://www.patent.go.kr/smart/jsp/kiponet/ma/websolution/OnlineSwDown.do)
   under `전자출원SW 다운로드` → `개별설치`. Open `명세서.hwpx` with `불러오기`
   and run `제출파일(생성/변환)` (Alt+V); review any messages and verify the
   generated `.hlz` before filing. `도구` → `청구항 오류점검` is a separate
   check that sends the claims to the patent office's server. Let the person
   decide whether to use it before filing; do not run it automatically.
   The unedited plant-pot example converted to HLZ in MOIP-Editor 1.1.0.9 on
   2026-12-20; no filing was made. Check each new file separately. Inventor
   confirmation, attorney review, editor conversion and filing are separate.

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
