//! Agent-recorded publication evidence, never treated as a patgr fetch.
use super::{input, parse, Case};
use crate::{
    chart::{AgentOrigin, ClaimDetails, ClaimLanguage, Reference, Source},
    check,
    error::Result,
    id::PatentId,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClaimsText {
    pub url: String,
    pub at: String,
    pub publication_date: String,
    pub date_url: String,
    pub language: String,
    pub translation_language: Option<String>,
    pub claims: Vec<Claim>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Claim {
    pub number: u32,
    pub text: String,
    pub translation: Option<String>,
}

impl ClaimsText {
    pub(super) fn snapshot(&self, id: &PatentId) -> Result<Reference> {
        if id.kind.is_none() {
            return Err(input(
                "Claims text needs a publication ID with a kind code.",
            ));
        }
        if !crate::chart::valid_source_url(&self.url)
            || !crate::chart::valid_source_url(&self.date_url)
        {
            return Err(input(
                "Claims text needs HTTPS claims and publication date source URLs.",
            ));
        }
        let date = check::parse_date(&self.publication_date)?;
        if self.language.trim().is_empty()
            || chrono::DateTime::parse_from_rfc3339(&self.at).is_err()
        {
            return Err(input(
                "Record the claims language and an RFC3339 capture time.",
            ));
        }
        let mut seen = BTreeSet::new();
        let mut originals = Vec::new();
        let mut translations = Vec::new();
        for c in &self.claims {
            if c.number == 0 || !seen.insert(c.number) || c.text.trim().is_empty() {
                return Err(input(
                    "Claims text must have uniquely numbered, nonempty original claims.",
                ));
            }
            originals.push((c.number, c.text.clone()));
            if let Some(text) = &c.translation {
                if text.trim().is_empty() {
                    return Err(input("Omit blank translations."));
                }
                translations.push((c.number, text.clone()));
            }
        }
        if originals.is_empty() {
            return Err(input("No original claims were supplied."));
        }
        let also = if translations.is_empty() {
            None
        } else {
            let language = self
                .translation_language
                .as_deref()
                .filter(|s| {
                    !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case(self.language.trim())
                })
                .ok_or_else(|| {
                    input("Translations need a language different from the original.")
                })?;
            Some(ClaimLanguage {
                language: language.trim().into(),
                claims: translations,
            })
        };
        Ok(Reference::new(Source {
            id: id.canonical(),
            jurisdiction: id.country.clone(),
            provider: "agent".into(),
            publication_date: Some(date),
            claims_source_at: Some(self.at.clone()),
            claims: Some(originals),
            claim_details: Some(ClaimDetails {
                language: self.language.trim().into(),
                also,
                agent: Some(AgentOrigin {
                    url: self.url.clone(),
                    date_url: self.date_url.clone(),
                }),
            }),
        }))
    }
}

pub(super) fn apply(case: &mut Case, id: &PatentId, text: &ClaimsText) -> Result<()> {
    let mut candidate = text.snapshot(id)?;
    let r = case
        .references
        .iter_mut()
        .find(|r| check::same_reference(id, &r.snapshot.source.id))
        .ok_or_else(|| input("Attach claims only to an explicit case reference."))?;
    if r.snapshot.source.claims.is_none() || r.snapshot.source.provider == "agent" {
        if candidate.source.id != r.snapshot.source.id {
            candidate.source.id.clone_from(&r.snapshot.source.id);
            candidate = Reference::new(candidate.source);
        }
        r.snapshot = candidate;
        r.claims_fetch = "agent_recorded".into();
    }
    Ok(())
}

pub(super) fn read_flags(values: &[String]) -> Result<Vec<(PatentId, ClaimsText)>> {
    let mut out = Vec::<(PatentId, ClaimsText)>::new();
    for value in values {
        let (id, path) = value
            .split_once('=')
            .ok_or_else(|| input("Use --claims-text ID=FILE."))?;
        let id = PatentId::reference(id)?;
        if out.iter().any(|(prior, _)| prior.matches_publication(&id)) {
            return Err(input("Duplicate --claims-text ID."));
        }
        let data: ClaimsText = parse(
            &check::read_text(Path::new(path), "claims text JSON")?,
            "claims text",
        )?;
        let _ = data.snapshot(&id)?;
        out.push((id, data));
    }
    Ok(out)
}

pub(super) fn schema() -> Value {
    let s = json!({"type":"string","minLength":1});
    json!({"type":"object","additionalProperties":false,"required":["url","at","publication_date","date_url","language","claims"],"properties":{
        "url":s,"at":{"type":"string","format":"date-time"},"publication_date":s,"date_url":s,"language":s,"translation_language":{"type":["string","null"]},
        "claims":{"type":"array","minItems":1,"items":{"type":"object","additionalProperties":false,"required":["number","text"],"properties":{"number":{"type":"integer","minimum":1},"text":s,"translation":{"type":["string","null"]}}}}
    }})
}
