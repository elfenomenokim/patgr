# Changelog

## Unreleased

- Record the demo from a real `patgr check` run against the full US index and use the same example in the Quick start.
- Add a flow diagram of `patgr check` in English and Korean.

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
