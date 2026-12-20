//! Replayable element coverage. The legacy retrieval chart is kept separately.

use crate::{check, id::PatentId, kr};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize, Serialize)]
pub struct Source {
    pub id: String,
    pub jurisdiction: String,
    pub provider: String,
    pub publication_date: Option<String>,
    // KIPRIS response time (possibly cached), or the US index snapshot creation time.
    pub claims_source_at: Option<String>,
    pub claims: Option<Vec<(u32, String)>>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Reference {
    #[serde(flatten)]
    pub source: Source,
    pub content_hash: String,
}

impl Reference {
    pub fn new(source: Source) -> Self {
        let content_hash = source.content_hash();
        Self {
            source,
            content_hash,
        }
    }

    pub fn valid(&self) -> bool {
        let Source {
            id,
            jurisdiction,
            provider,
            publication_date,
            claims_source_at,
            claims,
        } = &self.source;
        if !PatentId::parse(id).is_ok_and(|parsed| {
            parsed.country == *jurisdiction
                && id
                    == &format!(
                        "{}{}{}",
                        parsed.country,
                        parsed.number,
                        parsed.kind.as_deref().unwrap_or("")
                    )
                && match jurisdiction.as_str() {
                    "KR" => provider == "kipris" && parsed.kind.is_none(),
                    "US" => provider == "index",
                    _ => false,
                }
        }) || publication_date
            .as_deref()
            .is_some_and(|date| !check::valid_compact_date(date))
        {
            return false;
        }
        if claims.is_some() != claims_source_at.is_some()
            || claims_source_at
                .as_deref()
                .is_some_and(|at| chrono::DateTime::parse_from_rfc3339(at).is_err())
        {
            return false;
        }
        if let Some(claims) = claims {
            let mut numbers = BTreeSet::new();
            if claims.is_empty()
                || claims
                    .iter()
                    .any(|(n, text)| *n == 0 || text.trim().is_empty() || !numbers.insert(n))
            {
                return false;
            }
        }
        self.content_hash == self.source.content_hash()
    }
}

impl Source {
    fn content_hash(&self) -> String {
        digest(&serde_json::to_vec(self).expect("source is serializable"))
    }
}

/// KIPRIS sometimes repeats a claim. Keep identical duplicates once; when one locator
/// has different text, omit that ambiguous locator rather than quoting either version.
pub fn usable_claims(claims: Vec<(u32, String)>) -> Vec<(u32, String)> {
    let mut numbered: BTreeMap<u32, Option<String>> = BTreeMap::new();
    for (n, text) in claims {
        if n == 0 || text.trim().is_empty() {
            continue;
        }
        numbered
            .entry(n)
            .and_modify(|prior| {
                if prior.as_ref() != Some(&text) {
                    *prior = None;
                }
            })
            .or_insert(Some(text));
    }
    numbered
        .into_iter()
        .filter_map(|(n, text)| text.map(|text| (n, text)))
        .collect()
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Element {
    pub id: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Explicit,
    Partial,
    Missing,
    Unverified,
}

#[derive(Serialize)]
pub struct Cell<'a> {
    pub element: &'a str,
    pub reference: &'a str,
    pub status: Status,
    pub locator: Option<u32>,
    pub quote: Option<String>,
    pub quote_hash: Option<String>,
    pub verified: bool,
    pub rationale: &'static str,
}

/// Exact whole-element substring, after whitespace normalization only. Check word edges
/// so e.g. `lock` is not taken from `unlock`. Preserve the actual source slice.
fn exact_quote(element: &str, claim: &str) -> Option<String> {
    let needles: Vec<_> = element.split_whitespace().collect();
    if needles.is_empty() || !element.chars().any(char::is_alphanumeric) {
        return None;
    }
    let mut words = Vec::new();
    let mut end = 0;
    for word in claim.split_whitespace() {
        let start = end + claim[end..].find(word)?;
        end = start + word.len();
        words.push((word, start, end));
    }
    for window in words.windows(needles.len()) {
        let mut start = window[0].1;
        let mut end = window.last()?.2;
        let matches =
            window
                .iter()
                .zip(&needles)
                .enumerate()
                .all(|(i, (&(hay, pos, _), &needle))| {
                    if hay == needle {
                        return true;
                    }
                    let hay = if i == 0 {
                        hay.trim_start_matches(['(', '[', '"', '“'])
                    } else {
                        hay
                    };
                    if i == 0 {
                        start = pos + window[0].0.len() - hay.len();
                    }
                    if i + 1 == needles.len() {
                        let Some(suffix) = hay.strip_prefix(needle) else {
                            return false;
                        };
                        if suffix
                            .chars()
                            .all(|c| matches!(c, '.' | ';' | ',' | ':' | ')' | ']' | '"' | '”'))
                        {
                            end -= suffix.len();
                            return true;
                        }
                    }
                    hay == needle
                });
        if matches {
            return Some(claim[start..end].to_owned());
        }
    }
    None
}

pub fn cells<'a>(elements: &'a [Element], references: &'a [Reference]) -> Vec<Cell<'a>> {
    let mut out = Vec::new();
    for reference in references {
        let Source {
            id,
            jurisdiction,
            claims,
            ..
        } = &reference.source;
        for element in elements {
            let mut cell = Cell {
                element: &element.id,
                reference: id,
                status: Status::Unverified,
                locator: None,
                quote: None,
                quote_hash: None,
                verified: false,
                rationale: "Claim text was not available; no coverage was assessed.",
            };
            if let Some(claims) = claims {
                if let Some((number, quote)) = claims
                    .iter()
                    .find_map(|(n, text)| exact_quote(&element.text, text).map(|quote| (*n, quote)))
                {
                    cell.status = Status::Explicit;
                    cell.locator = Some(number);
                    cell.quote = Some(quote);
                    cell.rationale = "Exact source quotation covers the complete element wording; legal arrangement is checked separately.";
                } else {
                    let korean = jurisdiction == "KR";
                    let terms = check::query_terms(&element.text);
                    let terms = if korean { kr::keywords(&terms) } else { terms };
                    if let Some((number, _, _, passage)) =
                        check::best_passage(&terms, claims, korean)
                    {
                        // Match against the stored claim, even though passage selection already returns a source slice.
                        if claims
                            .iter()
                            .any(|(n, text)| *n == number && text.contains(&passage))
                        {
                            cell.status = Status::Partial;
                            cell.locator = Some(number);
                            cell.quote = Some(passage);
                            cell.rationale = "Verified source passage with shared terms only; it does not establish the complete element.";
                        }
                    }
                    if cell.quote.is_none() {
                        cell.status = Status::Missing;
                        cell.rationale = "Fetched claims were searched; neither exact wording nor the shared-term threshold matched. Other disclosures were not assessed.";
                    }
                }
                if let Some(quote) = &cell.quote {
                    cell.verified = true;
                    cell.quote_hash = Some(digest(quote.as_bytes()));
                }
            }
            out.push(cell);
        }
    }
    out
}

/// Require the full ordered arrangement in one source claim, not fragments assembled
/// across claims, references, or even a claim with intervening alternative relationships.
pub fn same_arrangement(elements: &[&Element], reference: &Reference) -> bool {
    let subject = elements
        .iter()
        .map(|e| e.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let normalize = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let subject = normalize(subject.trim_end_matches(['.', ';']));
    reference.source.claims.as_ref().is_some_and(|claims| {
        claims
            .iter()
            .any(|(_, claim)| normalize(claim.trim().trim_end_matches(['.', ';'])) == subject)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_claims_do_not_pollute_locators() {
        assert_eq!(
            usable_claims(vec![
                (10, "same".into()),
                (10, "same".into()),
                (11, "version 1".into()),
                (11, "version 2".into())
            ]),
            vec![(10, "same".into())]
        );
    }

    #[test]
    fn whole_quote_retains_source_punctuation_and_whitespace() {
        assert_eq!(
            exact_quote("a drum, holds sand", "with a drum,\n holds sand;"),
            Some("a drum,\n holds sand".into())
        );
        assert_eq!(
            exact_quote("a drum holds sand", "with a drum, holds sand;"),
            None
        );
        assert_eq!(exact_quote("lock", "unlock"), None);
        assert_eq!(exact_quote("a Drum", "A drum;"), None);
        assert_eq!(
            exact_quote("a drum and a heater", "a drum or a heater"),
            None
        );
    }
}
