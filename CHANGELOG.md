# Changelog

## 0.13.2 - 2026-12-26

- The search step of `draft next` now opens with the rule that keeps the invention out of web queries, and says how to build a query: the product field plus one ordinary part, never the detail that sets the idea apart. An agent can still break the rule, so read each query before you allow it.
- Rewrote both READMEs around one promise and a first use that goes from install to a draft with a coding agent, without an account or the large index. Commands, search setup, comparisons and limits moved to `docs/guide.md` and `docs/ko/guide.md`.
- Stated that the agent's service receives the invention and that the agent's web searches can carry its distinguishing feature.
- New package, repository and social preview descriptions.

## 0.13.1 - 2026-12-24

- Fix `patgr check` reporting a search that never ran as a finished one with no result:
  - `--jurisdiction EP` answered `ok: true` with an empty report. It is now refused with `unsupported_jurisdiction` (exit 1), and no report is written. `ALL` still means US and KR and no longer lists an EP finding.
  - `--jurisdiction KR` with no Korean search words never asked KIPRIS. It is now a `not_searched` error.
  - With `--date`, candidates whose publication dates could not be read (no claims index, no network) were all dropped and shown as zero hits. That is now a `dates_unavailable` error.
  - An index folder without documents is `index_unavailable`.
- When one lane or some elements could not be searched, or claims could not be read, the answer says `"complete": false`. The record lists `not_searched` with lane, elements and reason, and the finding reads `not-searched` instead of `insufficient-evidence`.
- The Markdown and CSV reports show the unsearched parts and the warnings. Reports saved by older versions still verify and export.
- `patgr check --help`, both READMEs and the check picture say what is refused and how an unsearched part is reported.

## 0.13.0 - 2026-12-20

- Require a named claim subject, a link from listed parts or steps to that subject, and matching subjects in true dependent claims. Render a punctuated claim sentence instead of a list of fragments.
- Keep problem statements as background, not evidence-chart features or claim differences. Require complete specification sentences and warn about claim-number references in the detailed description.

- Add the local `patgr draft` workflow from confidential disclosure to Korean claims, specification, abstract, HWPX, drawings and a review report.
- Develop rough work problems: compare searched changes, show blocked quotes and tests, and accept only the inventor's confirmed choices before reopening comparison.
- Ground form-style disclosures in up to 12 elements with exact quotes, without replacing the input. Record the claim's broader function, prior-art reasoning and rejected wording; surface differences left out of the independent claims.
- Keep near foreign publications, source original claims and translations separately, and preserve unrecognized publication IDs as unverified search receipts. Move the decision to the top of the review.
- Use MOIP-Editor document metadata and form headings in HWPX, with preflight validation. Keep review numbers in Markdown; the editor assigns different paragraph numbers on conversion. Verified the unedited plant-pot HWPX converted to HLZ in MOIP-Editor 1.1.0.9, without filing.
- Verify unedited dish-rack and trash-can HWPX conversions in the same editor. Both HLZ outputs retained seven claims, two figures and the abstract.
- Warn when the English-only local US index has no English query terms or returns no hits for any element.
- Keep invalidated draft answers stale and retrievable via `draft next` and `draft show`; validate again before rendering. Show the searched parent claims in antecedent errors and the stored primary language in match packets.
- Validate labelled side branches at drawing intake and support method flowcharts with optional step numerals. Clarify publication-ID-only citations and literal claim term mappings.
- Document the plant-pot walkthrough and the limitations of the six-case closeness study.
- Lead both READMEs with an actual `draft` recording, bilingual flow diagrams and an example method drawing. Add the `draft` command reference and keep the full US-index `check` recording beside its quick start.

## 0.12.0 - 2026-12-20

- Prepare the public `patgr check` release: idea, claim and repository intake; BM25 and citation retrieval; verified evidence charts; saved-report replay; and resumable Hugging Face index installs.
- Add actionable first-run errors for a missing US index, a missing KIPRIS key and offline-only KR checks.
- Document the five-minute US start, privacy boundaries and measured retrieval limits in English and Korean.
- Export the complete binary and offline integration tests; CI runs formatting, Clippy with warnings denied, tests and a release build.

## Unreleased (0.3.0)

- Add `patgr index build`, `pull` and `status`: a compressed US claims index read from a local folder (`PATGR_INDEX_DIR`) or over HTTP byte ranges (`PATGR_INDEX_URL`).
- US `show` and `claims` use a configured index before Google and report `provider: "index"`; `--refresh` still goes to Google.
- Accept US design, plant, reissue and other lettered publication numbers (USD442199S, USPP20566P2, USRE15034E).
- Count "the preceding claim" and "any preceding claim" as dependencies; such claims were reported as independent.
- Read the published index (Hugging Face `patgr-data/us-patent-claims`) by default; an empty `PATGR_INDEX_URL` turns it off.
- Replace the KIPRIS applicant and detail fixtures with public research-institute records.

## Unreleased (0.2.0)

- Add explicit Google Patents search and international bibliography, claims and citations with an unofficial-source warning and SQLite caching.
- Extend patent ID parsing and reserve family and international status for OPS in phase 2b.
- Keep Google cached results until `--refresh`, pace calls across processes, and persist a six-hour default cooldown after blocks or rate limits. Default non-Korean search reports OPS as pending rather than querying Google.

## 0.1.0 - unreleased

- Add KIPRIS Plus search, applicant search, bibliography (`show` / `detail`),
  claims, status events and registered raw operations over HTTPS.
- Normalize Korean application IDs and recognize US, EP, WO and CN patent IDs
  without routing them to KIPRIS.
- Add versioned JSON/YAML, typed errors, credential status and an expiring
  SQLite cache with `--fresh`, `cache stats` and `cache clear`.
- Add offline coverage from redacted KIPRIS responses and legacy normalized
  output snapshots.
