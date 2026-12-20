//! Local receipts and the inventor's decision, separate from claimable elements.
use super::{
    input, invalid,
    search::Query,
    steps::{Issue, Step},
    Case, CaseReference,
};
use crate::{
    chart::{quote_hash, Element},
    check,
    error::Result,
    id::PatentId,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize)]
pub(super) struct Development {
    pub candidates: Vec<Candidate>,
    references: Vec<CaseReference>,
    pub decision: Option<Decision>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Candidate {
    pub id: String,
    pub element: String,
    pub change: String,
    pub problem: String,
    pub mechanism: String,
    pub reason: String,
    pub test: String,
    pub source: Origin,
    pub queries: Vec<Query>,
    pub nearest: Evidence,
    pub blocked: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Origin {
    Disclosure { quote: String },
    AgentProposal,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    pub reference: String,
    pub claim: u32,
    pub quote: String,
    pub quote_language: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Decision {
    pub accepted: Vec<Accepted>,
    pub note: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Accepted {
    pub candidate: String,
    pub element: String,
}

pub(super) fn decision(case: &Case) -> Option<&Decision> {
    case.development.as_ref()?.decision.as_ref()
}

pub(super) fn finished_without_difference(case: &Case) -> bool {
    decision(case).is_some()
        && case
            .answers
            .difference
            .as_ref()
            .is_some_and(|d| d.differences.is_empty())
}

pub(super) fn source_is_agent(case: &Case, id: &str) -> bool {
    case.references
        .iter()
        .chain(case.development.iter().flat_map(|d| &d.references))
        .any(|r| r.snapshot.source.id == id && r.snapshot.source.provider == "agent")
}

pub(super) fn confirmed(case: &Case, candidate: &str, element: &str) -> bool {
    decision(case).is_some_and(|d| {
        d.accepted
            .iter()
            .any(|a| a.candidate == candidate && a.element == element)
    })
}

pub(super) fn accepted_context(case: &Case) -> Value {
    let Some(dev) = &case.development else {
        return json!([]);
    };
    let Some(d) = &dev.decision else {
        return json!([]);
    };
    json!(d.accepted.iter().filter_map(|a| {
        let c=dev.candidates.iter().find(|c|c.id==a.candidate)?;
        Some(json!({"candidate":c.id,"element":a.element,"change":c.change,"mechanism":c.mechanism,"source":c.source,"inventor_note":d.note}))
    }).collect::<Vec<_>>())
}

fn basic_issues(case: &Case, idea: &str, candidates: &[Candidate]) -> Vec<Issue> {
    let mut errors = Vec::new();
    if !(1..=8).contains(&candidates.len()) {
        errors.push(Issue::new(
            "development_count",
            "develop",
            "Record 1–8 searched candidates, or choose --none.",
        ));
    }
    let mut ids = BTreeSet::new();
    let whole_idea = idea
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    for (i, c) in candidates.iter().enumerate() {
        let loc = format!("develop[{i}]");
        if c.id.trim().is_empty() || c.id.contains([',', ' ']) || !ids.insert(&c.id) {
            errors.push(Issue::new(
                "development_id",
                format!("{loc}.id"),
                "Use a unique short candidate ID, e.g. D1.",
            ));
        }
        if !case.elements.iter().any(|e| e.id == c.element) {
            errors.push(Issue::new(
                "development_element",
                format!("{loc}.element"),
                "Choose an existing element or problem statement.",
            ));
        }
        for (key, value) in [
            ("change", &c.change),
            ("problem", &c.problem),
            ("mechanism", &c.mechanism),
            ("reason", &c.reason),
            ("test", &c.test),
        ] {
            if value.trim().is_empty() {
                errors.push(Issue::new(
                    "development_detail",
                    format!("{loc}.{key}"),
                    "Describe the change, problem, mechanism, comparison and test.",
                ));
            }
        }
        if let Origin::Disclosure { quote } = &c.source {
            if quote.trim().is_empty() || !idea.contains(quote) {
                errors.push(Issue::new(
                    "development_source",
                    format!("{loc}.source"),
                    "Quote the disclosure exactly or mark agent_proposal.",
                ));
            }
        }
        if c.queries.is_empty()
            || c.queries.iter().any(|q| {
                q.engine.trim().is_empty()
                    || q.text.trim().is_empty()
                    || q.language.trim().is_empty()
                    || !(1..=6).contains(&q.round)
                    || chrono::DateTime::parse_from_rfc3339(&q.at).is_err()
            })
        {
            errors.push(Issue::new(
                "unsearched_development",
                format!("{loc}.queries"),
                "Every candidate needs a dated search or citation round.",
            ));
        }
        if whole_idea.chars().count() >= 16
            && c.queries.iter().any(|q| {
                q.text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
                    .contains(&whole_idea)
            })
        {
            errors.push(Issue::new(
                "whole_idea_query",
                format!("{loc}.queries"),
                "Use generic terms or public IDs, not the complete idea.",
            ));
        }
        if PatentId::reference(&c.nearest.reference).is_err() {
            errors.push(Issue::new(
                "development_reference",
                format!("{loc}.nearest"),
                "Give a parsed publication ID and an exact stored claim quotation.",
            ));
        }
    }
    errors
}

pub(super) fn store(case: &mut Case, idea: &str, mut candidates: Vec<Candidate>) -> Result<()> {
    if decision(case).is_some() {
        return Err(input("Development choice is already recorded. Start another case to make a different choice."));
    }
    let mut errors = basic_issues(case, idea, &candidates);
    if !errors.is_empty() {
        return Err(invalid(&errors));
    }
    let mut references = Vec::<CaseReference>::new();
    for (i, c) in candidates.iter_mut().enumerate() {
        let id = PatentId::reference(&c.nearest.reference)?;
        let matches = |r: &&CaseReference| check::same_reference(&id, &r.snapshot.source.id);
        let stored = case.references.iter().chain(&references).find(matches);
        let source = if let Some(r) = stored {
            &r.snapshot.source
        } else {
            let (snapshot, fetch) = check::supplied_snapshot(&id, case.offline);
            references.push(CaseReference {
                snapshot,
                claims_fetch: fetch.into(),
                supplied_by_user: false,
                search_only: false,
            });
            &references.last().expect("added reference").snapshot.source
        };
        c.nearest.reference.clone_from(&source.id);
        if source
            .claims_in(c.nearest.quote_language.as_deref())
            .and_then(|claims| quote_hash(claims, c.nearest.claim, &c.nearest.quote))
            .is_none()
        {
            errors.push(Issue::new("unverified_development_quote",format!("develop[{i}].nearest.quote"),"Quote the numbered claim literally in its stored language. If unavailable, add the claim via the search step first."));
        }
    }
    if !errors.is_empty() {
        return Err(invalid(&errors));
    }
    case.development = Some(Development {
        candidates,
        references,
        decision: None,
    });
    Ok(())
}

pub(super) fn choose(
    case: &mut Case,
    ids: &[String],
    none: bool,
    note: Option<String>,
) -> Result<()> {
    if none != ids.is_empty() {
        return Err(input("Choose exactly one of --accept ID[,ID] or --none."));
    }
    if case.answers.difference.is_none() {
        return Err(input(
            "Complete difference before choosing development candidates.",
        ));
    }
    if decision(case).is_some() {
        return Err(input("Development choice is already recorded."));
    }
    if !none && note.as_deref().is_none_or(|s| s.trim().is_empty()) {
        return Err(input("Use --note FILE with the inventor's own words confirming they can carry out the chosen changes."));
    }
    let dev = case.development.get_or_insert_with(|| Development {
        candidates: Vec::new(),
        references: Vec::new(),
        decision: None,
    });
    let mut accepted = Vec::new();
    let mut chosen_refs = BTreeSet::new();
    let mut added = Vec::new();
    for id in ids {
        let c = dev
            .candidates
            .iter()
            .find(|c| c.id == *id && !c.blocked)
            .ok_or_else(|| {
                input("Choose a known, unblocked candidate from the saved development table.")
            })?;
        if accepted.iter().any(|a: &Accepted| a.candidate == *id) {
            return Err(input("Choose each candidate only once."));
        }
        let element = format!("E{}", case.elements.len() + added.len() + 1);
        let mut element = Element {
            id: element,
            text: c.change.clone(),
            kind: crate::chart::ElementKind::Feature,
        };
        let mut suffix = case.elements.len() + added.len() + 1;
        while case
            .elements
            .iter()
            .chain(&added)
            .any(|e| e.id == element.id)
        {
            suffix += 1;
            element.id = format!("E{suffix}");
        }
        accepted.push(Accepted {
            candidate: id.clone(),
            element: element.id.clone(),
        });
        added.push(element);
        chosen_refs.insert(c.nearest.reference.as_str());
    }
    let reopen = !accepted.is_empty();
    if reopen {
        case.elements.extend(added);
        case.references.extend(
            dev.references
                .extract_if(.., |r| chosen_refs.contains(r.snapshot.source.id.as_str())),
        );
        for reference in &mut case.references {
            if chosen_refs.contains(reference.snapshot.source.id.as_str()) {
                reference.search_only = false;
            }
        }
    }
    dev.decision = Some(Decision { accepted, note });
    case.stale.remove(&Step::Develop);
    case.invalidate_after(if reopen { Step::Search } else { Step::Develop });
    Ok(())
}

pub(super) fn schema() -> Value {
    let s = json!({"type":"string","minLength":1});
    json!({"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","additionalProperties":false,
        "required":["id","element","change","problem","mechanism","reason","test","source","queries","nearest","blocked"],
        "properties":{"id":s,"element":s,"change":s,"problem":s,"mechanism":s,"reason":s,"test":s,"blocked":{"type":"boolean"},
        "source":{"oneOf":[{"type":"object","additionalProperties":false,"required":["kind","quote"],"properties":{"kind":{"const":"disclosure"},"quote":s}},
        {"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"const":"agent_proposal"}}}]},
        "queries":{"type":"array","minItems":1,"items":super::search::schema()["properties"]["queries"]["items"]},
        "nearest":{"type":"object","additionalProperties":false,"required":["reference","claim","quote"],"properties":{"reference":s,"claim":{"type":"integer","minimum":1},"quote":s,"quote_language":{"type":["string","null"]}}}}}})
}
