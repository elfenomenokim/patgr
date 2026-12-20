//! Agent search receipts. Only publication IDs, never query text, reach retrieval code.
use super::{
    input, invalid,
    steps::{Issue, Step},
    transcript::{self, ClaimsText},
    Case,
};
use crate::{check, error::Result, id::PatentId};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, sync::LazyLock};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Search {
    pub queries: Vec<Query>,
    pub candidates: Vec<Candidate>,
    pub not_searched: Vec<NotSearched>,
    pub stop_reason: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    pub engine: String,
    pub text: String,
    pub language: String,
    pub round: u8,
    pub at: String,
    #[serde(default)]
    pub kind: Kind,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    #[default]
    Query,
    Backward,
    Forward,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NotSearched {
    pub engine: String,
    pub reason: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Candidate {
    pub id: String,
    pub round: u8,
    pub decision: Decision,
    pub reason: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub near: bool,
    #[serde(default)]
    pub read: ReadLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claims_text: Option<ClaimsText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_note: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restored: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Decision {
    Kept,
    Dropped,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ReadLevel {
    #[default]
    Unread,
    Abstract,
    Claims,
}

const KEEP_INSTRUCTIONS: &str = "Keep the candidate. patgr fetches missing-index publications through Google Patents unless --offline; if the claims are unavailable, attach the original claims and their source/date/time using --claims-text ID=FILE or the search row's claims_text.";

fn access_drop(reason: &str) -> bool {
    static ACCESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)(?:not (?:in|indexed|available in|covered by).{0,32}(?:index|corpus)|\bnot indexed\b|outside.{0,30}(?:index|corpus)|(?:index|claims?|text).{0,16}(?:unavailable|not found|not indexed)|no (?:index (?:entry|coverage)|(?:accessible |available )?claims|full text)|(?:could\s*not|couldn.t|cannot|can.t|unable to|failed to)\s+(?:(?:reliably|successfully)\s+)?(?:read|fetch|access|find (?:the )?claims)|",
        r"(?:색인|인덱스|저장본).{0,16}(?:없|밖|미수록)|오프라인.{0,23}(?:밖|불가|없)|(?:청구항|원문).{0,30}(?:읽지 못|조회 불가|읽기 불가|가져오지 못|재현 미확인|확인 불가)|未收录|无法读取|索引外|読めなかった)"
    )).unwrap()
    });
    ACCESS.is_match(reason)
}

impl Candidate {
    pub fn kept(&self) -> bool {
        self.decision == Decision::Kept || self.restored
    }

    pub fn needs_review(&self) -> bool {
        self.near || self.kept() || access_drop(&self.reason)
    }
}

fn words(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Search {
    pub fn issues(&self, idea: &str) -> Vec<Issue> {
        let mut errors = Vec::new();
        let mut rounds = BTreeSet::new();
        let mut engines = BTreeSet::new();
        let private = words(idea);
        for (i, q) in self.queries.iter().enumerate() {
            let at = format!("search.queries[{i}]");
            if q.engine.trim().is_empty()
                || q.text.trim().is_empty()
                || q.language.trim().is_empty()
            {
                errors.push(Issue::new(
                    "incomplete_query",
                    &at,
                    "Record the engine, query terms and query language.",
                ));
            }
            if private.chars().count() >= 16 && words(&q.text).contains(&private) {
                errors.push(Issue::new(
                    "whole_idea_query",
                    format!("{at}.text"),
                    "Use search terms, not the complete idea text.",
                ));
            }
            if !(1..=6).contains(&q.round) {
                errors.push(Issue::new(
                    "invalid_search_round",
                    format!("{at}.round"),
                    "Search rounds must be 1 through 6.",
                ));
            }
            if chrono::DateTime::parse_from_rfc3339(&q.at).is_err() {
                errors.push(Issue::new(
                    "invalid_search_time",
                    format!("{at}.at"),
                    "Use RFC3339 with a time-zone offset.",
                ));
            }
            engines.insert(words(&q.engine));
            rounds.insert(q.round);
        }
        let mut ids = Vec::<PatentId>::new();
        for (i, c) in self.candidates.iter().enumerate() {
            let at = format!("search.candidates[{i}]");
            match PatentId::reference(&c.id) {
                Ok(id)
                    if !ids.iter().any(|other| {
                        other.matches_publication(&id) || id.matches_publication(other)
                    }) =>
                {
                    ids.push(id)
                }
                Err(_) => (), // Unknown publication schemes are kept as receipts, never fetched.
                Ok(_) => errors.push(Issue::new(
                    "invalid_search_candidate",
                    format!("{at}.id"),
                    "Use a real, unique publication ID; retain the first discovery round.",
                )),
            }
            if !rounds.contains(&c.round) {
                errors.push(Issue::new(
                    "unknown_search_round",
                    format!("{at}.round"),
                    "The discovery round needs a recorded search or citation follow.",
                ));
            }
            if c.reason.trim().is_empty() {
                errors.push(Issue::new(
                    "missing_search_reason",
                    format!("{at}.reason"),
                    "Explain why it was kept or dropped.",
                ));
            }
            if !c.kept() && (c.near || access_drop(&c.reason)) {
                errors.push(Issue::new(
                    "drop_for_access_or_proximity",
                    format!("{at}.reason"),
                    KEEP_INSTRUCTIONS,
                ));
            }
            if let Some(text) = &c.claims_text {
                if !c.kept() {
                    errors.push(Issue::new(
                        "claims_on_dropped_candidate",
                        format!("{at}.claims_text"),
                        KEEP_INSTRUCTIONS,
                    ));
                }
                if let Ok(id) = PatentId::reference(&c.id) {
                    if let Err(e) = text.snapshot(&id) {
                        errors.push(Issue::new(
                            "invalid_claims_text",
                            format!("{at}.claims_text"),
                            e.message,
                        ));
                    }
                }
            }
        }
        for (i, e) in self.not_searched.iter().enumerate() {
            if e.engine.trim().is_empty()
                || e.reason.trim().is_empty()
                || !engines.insert(words(&e.engine))
            {
                errors.push(Issue::new(
                    "invalid_engine_gap",
                    format!("search.not_searched[{i}]"),
                    "Name a distinct unused engine and why it was not used.",
                ));
            }
        }
        if self.stop_reason.trim().is_empty()
            || (self.queries.is_empty() && self.not_searched.is_empty())
        {
            errors.push(Issue::new(
                "search_stop_missing",
                "search.stop_reason",
                "Record why the search stopped or was skipped; identify skipped engines.",
            ));
        }
        errors
    }
}

pub(super) fn store(case: &mut Case, idea: &str, mut search: Search) -> Result<()> {
    let errors = search.issues(idea);
    if !errors.is_empty() {
        return Err(invalid(&errors));
    }
    for c in &mut search.candidates {
        match PatentId::reference(&c.id) {
            Ok(id)=>{c.id=id.canonical();c.id_note=None;}
            Err(_)=>c.id_note=Some("문헌 ID 형식 미인식 · 자동 조회 및 대조 제외. 확인한 공개번호로 검색 답변을 갱신하십시오.".into()),
        }
        c.restored = false;
    }
    // Reuse unchanged lookup results in the case, including explicit unavailable snapshots.
    let mut prior = std::mem::take(&mut case.references);
    case.references
        .extend(prior.extract_if(.., |r| !r.search_only));
    for c in search.candidates.iter().filter(|c| c.kept()) {
        let Ok(id) = PatentId::reference(&c.id) else {
            continue;
        };
        if let Some(at) = prior
            .iter()
            .position(|r| check::same_reference(&id, &r.snapshot.source.id))
        {
            case.references.push(prior.swap_remove(at));
        } else {
            case.include_reference(&id, true)?;
        }
        if let Some(text) = &c.claims_text {
            transcript::apply(case, &id, text)?;
        }
    }
    case.answers.agent_search = Some(search);
    Ok(())
}

pub(super) fn restore(case: &mut Case, id: &str) -> Result<(String, bool)> {
    let requested = PatentId::reference(id)?;
    let candidate = case
        .answers
        .agent_search
        .as_mut()
        .and_then(|s| {
            s.candidates
                .iter_mut()
                .find(|c| check::same_reference(&requested, &c.id))
        })
        .ok_or_else(|| input("Reference was not in the saved agent search."))?;
    let id = PatentId::reference(&candidate.id)?;
    if candidate.kept() {
        return Ok((id.canonical(), false));
    }
    candidate.restored = true;
    case.include_reference(&id, true)?;
    case.invalidate_after(Step::Search);
    Ok((id.canonical(), true))
}

pub(super) fn schema() -> Value {
    let s = json!({"type":"string","minLength":1});
    let round = json!({"type":"integer","minimum":1,"maximum":6});
    json!({"type":"object","additionalProperties":false,"required":["queries","candidates","not_searched","stop_reason"],"properties":{
        "queries":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["engine","text","language","round","at"],"properties":{
            "engine":s,"text":s,"language":s,"round":round,"at":{"type":"string","format":"date-time"},"kind":{"enum":["query","backward","forward"]}}}},
        "candidates":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["id","round","decision","reason","near","read"],"properties":{"id":s,"round":round,"decision":{"enum":["kept","dropped"]},"reason":s,"near":{"type":"boolean"},"read":{"enum":["unread","abstract","claims"]},"claims_text":transcript::schema()}}},
        "not_searched":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["engine","reason"],"properties":{"engine":s,"reason":s}}},"stop_reason":s}})
}
