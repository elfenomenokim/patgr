# Retrieval results

Measured on 2026-12-20 with the release-default BM25 and citation configuration. These numbers describe candidate retrieval on one frozen evaluation set, not patentability or the probability of finding all prior art.

## Examiner-citation recall

The S7 set contains 25 US and 25 KR cases. A hit must be a dated, pre-cutoff reference cited by the examiner for that case. Recall is micro-averaged over case/reference pairs: 38 eligible pairs for the US cohort and 43 for the KR cohort. The US run was offline; the KR run used KIPRIS Plus. Both tables used `--top 50 --verify-top 2` and the same claims, BM25 and citation snapshots.

| Search | Cases | Recall@20 | Recall@50 | MRR@50 |
| --- | ---: | ---: | ---: | ---: |
| patgr, US | 25 | 2/38 (5.26%) | 2/38 (5.26%) | 0.00711 |
| patgr, KR | 25 | 1/43 (2.33%) | 1/43 (2.33%) | 0.00667 |

The two US hits ranked 9 and 15; the KR hit ranked 6. All 100 final reports passed saved-evidence replay. That checks report consistency, not provider authenticity, legal correctness or search completeness.

## External search comparison

The same frozen idea paragraphs were entered into Google Patents and PQAI's free web interface. Google results were read through rank 50; PQAI results through rank 20. The date boundary was rechecked where a site's inclusive filter initially admitted a publication on the cutoff.

| Search | Cohort | Cases | Recall@20 | Recall@50 |
| --- | --- | ---: | ---: | ---: |
| Google Patents | US | 25 | 1/38 (2.63%) | 1/38 (2.63%) |
| PQAI free web | US | 25 | 0/38 (0.00%) | not measured |

Google's US hit ranked 18. These are measurements of the exact frozen queries in each interface, not the best results possible with hand-tuned queries, other indexes or unlabeled prior art.

## Interpretation

The measured recall is low. An empty result or an `insufficient-evidence` report does not show that an idea is new, patentable, valid or safe to file. patgr is a review aid: it exposes the queries, retained candidates, source IDs, dates and claim quotations so a person can inspect the evidence and decide what to search next.
