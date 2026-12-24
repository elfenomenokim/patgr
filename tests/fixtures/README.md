# Recorded responses

KIPRIS Plus responses were recorded over HTTPS from `plus.kipris.or.kr` on
2026-12-19. No key is stored in these files. Response headers were reduced to
result fields; the detail fixture keeps the bibliography summary, IPC, abstract,
claims and applicant names and omits examiner, inventor, agent and address
fields and unrelated sections. XML indentation was normalized.

| Fixture | Operation | Input |
|---|---|---|
| `search-hbm.xml` | `getWordSearch` | 고대역폭메모리, 3 rows, page 1 |
| `applicant-etri.xml` | `applicantNameSearchInfo` | 한국전자통신연구원, 3 rows, start row 1 |
| `detail-etri.xml` | `getBibliographyDetailInfoSearch` | 1020240074287 |
| `raw-claim.xml` | `patentClaimInfo` | 2020040000782 |
| `raw-admin.xml` | `relatedDocsonfileInfo` | 1020240074287 |
| `raw-legal.xml` | `patentLegalStatusInfo` | 1020240074287 |

`normalized.json` holds the normalized rows, item and pagination fields an
independent Python reference reader produced for the first three fixtures.
`check-0.13.0-all.json` is a report that patgr 0.13.0 wrote for a four-document test index
with `--jurisdiction ALL --offline`; it checks that older reports still replay.
`google/` holds public Google Patents pages and one search response.
Offline tests do not connect to KIPRIS, Google or the index.
