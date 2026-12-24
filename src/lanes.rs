//! Jurisdiction-specific evidence findings, not opinions on grant or validity.

use crate::chart::{same_arrangement, Cell, Element, Reference, Status};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum FindingLabel {
    SingleReferenceAnticipationEvidence,
    // Reserved until there is an evidence-backed rationale and adequate scope, respectively.
    InventiveStepConcern,
    NoBlockingEvidenceInSearchedScope,
    InsufficientEvidence,
    NotSearched,
}

#[derive(Serialize)]
pub struct Finding<'a> {
    jurisdiction: &'a str,
    claim: Option<u64>,
    novelty_rule: &'static str,
    inventive_step_rule: &'static str,
    finding: FindingLabel,
    basis_references: Vec<&'a str>,
    date_basis: Option<&'a str>,
    closest_reference: Option<&'a str>,
    differences: Vec<Difference<'a>>,
    gaps: Vec<&'static str>,
}

#[derive(Serialize)]
struct Difference<'a> {
    element: &'a str,
    status: Status,
    claim_locator: Option<u32>,
}

pub fn findings<'a>(
    jurisdiction: &'a str,
    cutoff: Option<&'a str>,
    elements: &'a [Element],
    raw_elements: &'a [Value],
    references: &'a [Reference],
    cells: &[Cell<'a>],
    not_searched: Option<&[Value]>,
) -> Vec<Finding<'a>> {
    let jurisdictions = match (jurisdiction, not_searched) {
        // Reports saved before 0.13.1 have no not_searched list and carry an EP stub under ALL.
        ("ALL", None) => &["US", "KR", "EP"][..],
        ("ALL", Some(_)) => &["US", "KR"][..],
        _ => std::slice::from_ref(&jurisdiction),
    };
    let skipped = |lane: &str, group: &[&Element]| {
        group.iter().all(|element| {
            not_searched.into_iter().flatten().any(|row| {
                row["jurisdiction"] == lane
                    && row["elements"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|id| *id == element.id))
            })
        })
    };
    let mut groups: BTreeMap<Option<u64>, Vec<&Element>> = BTreeMap::new();
    for (element, raw) in elements.iter().zip(raw_elements) {
        let claim = raw["source"]["claim"].as_u64();
        groups.entry(claim).or_default().push(element);
    }
    jurisdictions
        .iter()
        .flat_map(|&lane| {
            let skipped = &skipped;
            groups.iter().map(move |(&claim, group)| {
                let searched = !skipped(lane, group);
                evaluate(lane, cutoff, claim, group, references, cells, searched)
            })
        })
        .collect()
}

fn evaluate<'a>(
    jurisdiction: &'a str,
    cutoff: Option<&'a str>,
    claim: Option<u64>,
    group: &[&Element],
    references: &'a [Reference],
    cells: &[Cell<'a>],
    searched: bool,
) -> Finding<'a> {
    let (novelty_rule, inventive_step_rule) = match jurisdiction {
        "US" => (
            "35 USC 102 (earlier public disclosure; AIA transition and exceptions not assessed)",
            "35 USC 103 (Graham/KSR; no combination rationale inferred)",
        ),
        "KR" => (
            "Patent Act Art. 29(1) (earlier public disclosure)",
            "Patent Act Art. 29(2) (differences for review; no combination rationale inferred)",
        ),
        _ => ("EPC Art. 54 (not assessed)", "EPC Art. 56 (not assessed)"),
    };
    let mut finding = Finding {
        jurisdiction,
        claim,
        novelty_rule,
        inventive_step_rule,
        finding: FindingLabel::InsufficientEvidence,
        basis_references: Vec::new(),
        date_basis: cutoff,
        closest_reference: None,
        differences: Vec::new(),
        gaps: Vec::new(),
    };
    if jurisdiction == "EP" {
        finding
            .gaps
            .push("EP is a stub; no EPC review or OPS retrieval was performed.");
        return finding;
    }
    if cutoff.is_none() {
        finding
            .gaps
            .push("No user cutoff was supplied; publication eligibility is not assessed.");
    }
    finding.gaps.push("Only references from this search lane are compared. Earlier-filed/later-published art, statutory exceptions, and art outside the searched scope are not assessed.");
    if jurisdiction == "KR" {
        finding.gaps.push("KIPRIS claims are tied to an application, not to a verified publication stage. An open or publication date cannot date those particular claim words.");
    }
    finding.gaps.push("Similarity or shared terms do not establish a reason to combine references, expected success, or objective evidence.");

    let considered: BTreeMap<&str, Vec<&Cell<'a>>> = cells
        .iter()
        .filter(|cell| group.iter().any(|e| e.id == cell.element))
        .fold(BTreeMap::new(), |mut map, cell| {
            map.entry(cell.reference).or_default().push(cell);
            map
        });
    let mut best = (0, 0);
    for reference in references
        .iter()
        .filter(|r| r.source.jurisdiction == jurisdiction)
    {
        let Some(rows) = considered.get(reference.source.id.as_str()) else {
            continue;
        };
        let explicit = rows.iter().filter(|c| c.status == Status::Explicit).count();
        let partial = rows.iter().filter(|c| c.status == Status::Partial).count();
        let earlier = cutoff
            .zip(reference.source.publication_date.as_deref())
            .is_some_and(|(cutoff, published)| published < cutoff);
        if (cutoff.is_none() || earlier) && (explicit, partial) > best {
            best = (explicit, partial);
            finding.closest_reference = Some(&reference.source.id);
            finding.differences = rows
                .iter()
                .map(|c| Difference {
                    element: c.element,
                    status: c.status,
                    claim_locator: c.locator,
                })
                .collect();
        }
        // Only the US index binds claim words to the particular publication that carries the date.
        if jurisdiction == "US"
            && earlier
            && explicit == group.len()
            && same_arrangement(group, reference)
        {
            finding.basis_references.push(&reference.source.id);
        }
    }
    if finding.basis_references.is_empty() && !searched {
        finding.finding = FindingLabel::NotSearched;
        finding.gaps.push("This lane was not searched for these elements; the empty result says nothing about prior art.");
    } else if finding.basis_references.is_empty() {
        finding.gaps.push("No eligible single reference was verified to reproduce all elements together in one claim.");
    } else {
        finding.finding = FindingLabel::SingleReferenceAnticipationEvidence;
    }
    finding
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{self, Source};

    #[test]
    fn evidence_never_mosaics_and_needs_a_dated_publication() {
        let elements = [
            Element {
                id: "E1".into(),
                text: "a copper sensor".into(),
                kind: chart::ElementKind::Feature,
            },
            Element {
                id: "E2".into(),
                text: "with an optical circuit".into(),
                kind: chart::ElementKind::Feature,
            },
        ];
        let group = elements.iter().collect::<Vec<_>>();
        let reference = |id: &str, country: &str, date: &str, claims: &[&str]| {
            Reference::new(Source {
                id: id.into(),
                jurisdiction: country.into(),
                provider: if country == "KR" { "kipris" } else { "index" }.into(),
                publication_date: Some(date.into()),
                claims_source_at: Some("2026-12-20T00:00:00Z".into()),
                claims: Some((1..).zip(claims.iter().map(|c| (*c).to_owned())).collect()),
                claim_details: None,
            })
        };
        let refs = [
            reference("US1A", "US", "20190101", &["a copper sensor"]),
            reference("US2A", "US", "20190101", &["with an optical circuit"]),
            reference(
                "US3A",
                "US",
                "20190101",
                &["a copper sensor", "with an optical circuit"],
            ),
            reference(
                "US4A",
                "US",
                "20200101",
                &["a copper sensor with an optical circuit"],
            ),
            reference(
                "KR1020140131978",
                "KR",
                "20160408",
                &["a copper sensor with an optical circuit"],
            ),
            reference(
                "US5A",
                "US",
                "20190101",
                &["a copper sensor with an optical circuit"],
            ),
        ];
        let check = |lane, cutoff, refs| {
            let cells = chart::cells(&elements, refs);
            let result = evaluate(lane, cutoff, None, &group, refs, &cells, true);
            serde_json::to_value(result).unwrap()
        };
        assert_eq!(
            check("US", Some("20200101"), &refs[..5])["finding"],
            "insufficient-evidence"
        );
        assert_eq!(check("US", None, &refs)["finding"], "insufficient-evidence");
        assert_eq!(
            check("KR", Some("20200101"), &refs)["finding"],
            "insufficient-evidence"
        );
        let positive = check("US", Some("20200101"), &refs);
        assert_eq!(
            positive["finding"],
            "single-reference-anticipation-evidence"
        );
        assert_eq!(positive["basis_references"], serde_json::json!(["US5A"]));
    }
}
