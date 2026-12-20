//! Rank module capabilities, not individual helper declarations. Fixed role
//! descriptions are selected only when their terms occur in the cited syntax.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::Observation;

pub(super) const MAX_FEATURES: usize = 12;

pub(super) struct Signal {
    pub symbol: String,
    pub kind: &'static str,
    pub public: bool,
    pub terms: BTreeSet<String>,
    pub source: Value,
}

struct Role {
    terms: &'static [&'static str],
    operation: Option<&'static str>,
    title: &'static str,
    action: &'static str,
}

// Cues are lexical, not project paths. Every role below needs all its cues;
// the contributing spans are retained even if they are not public functions.
const ROLES: &[Role] = &[
    Role {
        terms: &["kipris", "search", "applicant"],
        operation: Some("search"),
        title: "KIPRIS search client",
        action: "searches patent records by query or applicant",
    },
    Role {
        terms: &["claims", "publication", "index", "lookup", "local"],
        operation: Some("document"),
        title: "claims index",
        action: "looks up indexed patent publications from local records",
    },
    Role {
        terms: &["bm25", "tantivy", "search"],
        operation: Some("search"),
        title: "BM25 prior-art retriever",
        action: "searches a local Tantivy BM25 index for candidates",
    },
    Role {
        terms: &["prior", "art", "check", "evidence", "chart"],
        operation: Some("run"),
        title: "prior-art check command",
        action: "prepares a prior-art evidence chart from input elements",
    },
    Role {
        terms: &["element", "coverage", "reference", "cells"],
        operation: Some("cells"),
        title: "evidence chart",
        action: "maps elements and references into coverage cells",
    },
    Role {
        terms: &["jurisdiction", "findings", "evidence"],
        operation: Some("findings"),
        title: "jurisdiction-specific evidence assessor",
        action: "produces separate findings from evidence by jurisdiction",
    },
    Role {
        terms: &["korean", "keywords", "search"],
        operation: None,
        title: "Korean patent search component",
        action: "uses Korean keywords to search for candidates",
    },
    Role {
        terms: &["google", "patent", "search"],
        operation: Some("search"),
        title: "Google Patents client",
        action: "searches Google Patents records",
    },
    Role {
        terms: &["cache", "sqlite", "expiry"],
        operation: None,
        title: "response cache",
        action: "checks response expiry in a local SQLite cache",
    },
    Role {
        terms: &["xml", "normalize", "abstract"],
        operation: None,
        title: "patent XML normalizer",
        action: "normalizes XML record fields including abstracts",
    },
];

pub(super) fn words(value: &str) -> Vec<String> {
    let chars: Vec<_> = value.chars().take(1500).collect();
    let mut current = String::new();
    let mut words = Vec::new();
    for (i, &ch) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|i| chars.get(i)).copied();
        let next = chars.get(i + 1).copied();
        if !ch.is_alphanumeric()
            || (ch.is_uppercase()
                && (prev.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit())
                    || (prev.is_some_and(char::is_uppercase)
                        && next.is_some_and(char::is_lowercase))))
        {
            if (2..=36).contains(&current.len()) {
                words.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
        if ch.is_alphanumeric() {
            current.extend(ch.to_lowercase());
        }
    }
    if (2..=36).contains(&current.len()) {
        words.push(current);
    }
    words
}

fn distinctive_fn(signal: &Signal) -> bool {
    signal.kind == "function"
        && !matches!(
            signal.symbol.as_str(),
            "new"
                | "default"
                | "main"
                | "name"
                | "fmt"
                | "get"
                | "set"
                | "from"
                | "into"
                | "test"
                | "clone"
                | "label"
                | "valid"
                | "eq"
        )
}

fn role_for(signals: &[Signal]) -> Option<&'static Role> {
    ROLES.iter().find(|role| {
        role.terms
            .iter()
            .all(|term| signals.iter().any(|s| s.terms.contains(*term)))
            && role.operation.is_none_or(|op| {
                signals
                    .iter()
                    .any(|s| s.kind == "function" && s.symbol == op)
            })
    })
}

fn cite<'a>(spans: &mut Vec<&'a Value>, signal: &'a Signal) {
    let record = &signal.source;
    if !spans.iter().any(|s| {
        s["path"] == record["path"]
            && s["start_line"] == record["start_line"]
            && s["end_line"] == record["end_line"]
    }) {
        spans.push(record);
    }
}

fn module_feature(module: &str, mut signals: Vec<Signal>) -> Option<(usize, Observation)> {
    let mut seen = BTreeSet::new();
    signals.retain(|s| seen.insert((s.kind, s.symbol.clone(), s.terms.clone())));
    let role = role_for(&signals);
    let mut operations: Vec<_> = signals.iter().filter(|s| distinctive_fn(s)).collect();
    let required = role.and_then(|role| role.operation);
    let core_operation = |s: &Signal| required == Some(s.symbol.as_str());
    operations.sort_by_key(|s| {
        (
            !core_operation(s),
            !s.public,
            std::cmp::Reverse(s.terms.len().min(10)),
        )
    });
    let has_public_api = operations.iter().any(|s| s.public);
    if has_public_api {
        operations.retain(|s| s.public || core_operation(s));
    }
    let mut seen_words = BTreeSet::new();
    let operations: Vec<_> = operations
        .into_iter()
        .filter_map(|s| {
            let name = words(&s.symbol).join(" ");
            (!name.is_empty() && seen_words.insert(name.clone())).then_some((name, s))
        })
        .take(4)
        .collect();
    let mut spans = Vec::new();
    let (title, action) = if let Some(role) = role {
        // Cite a shortest witness for each cue; one span can witness several.
        for term in role.terms {
            let witness = signals
                .iter()
                .filter(|s| s.terms.contains(*term))
                .min_by_key(|s| {
                    (
                        s.kind != "documentation",
                        s.source["end_line"]
                            .as_u64()
                            .unwrap_or_default()
                            .saturating_sub(s.source["start_line"].as_u64().unwrap_or_default()),
                    )
                });
            if let Some(witness) = witness {
                cite(&mut spans, witness);
            }
        }
        (role.title.to_owned(), Some(role.action))
    } else {
        let leaf = module.rsplit('/').next().unwrap_or(module);
        let label = words(leaf).join(" ");
        if operations.is_empty() || label.is_empty() {
            return None;
        }
        (format!("{label} module"), None)
    };
    let names = operations
        .iter()
        .map(|(name, signal)| {
            cite(&mut spans, signal);
            name.as_str()
        })
        .collect::<Vec<_>>();
    let article = if title.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "An"
    } else {
        "A"
    };
    let listing = names.join(", ");
    let (text, alternative) = match (action, names.is_empty()) {
        (Some(action), false) => (
            format!("{article} {title} that {action}. Defined operations include {listing}."),
            format!("{article} {title} with {listing} operations; it {action}."),
        ),
        (Some(action), true) => (
            format!("{article} {title} that {action}."),
            format!("{article} {title}; it {action}."),
        ),
        (None, _) => (
            format!("{article} {title} that defines operations for {listing}."),
            format!("Defined operations in the {title} include {listing}."),
        ),
    };
    let mut source = (*spans.first()?).clone();
    source["kind"] = json!("feature");
    source["module"] = json!(module);
    source["spans"] = json!(spans);
    let score = usize::from(role.is_some()) * 100
        + usize::from(has_public_api) * 10
        + usize::from(module.starts_with("src/")) * 5
        + operations.len();
    Some((
        score,
        Observation {
            text,
            alternative: Some(alternative),
            source,
        },
    ))
}

pub(super) fn rank(groups: BTreeMap<String, Vec<Signal>>) -> Vec<Observation> {
    let mut features: Vec<_> = groups
        .into_iter()
        .filter_map(|(name, signals)| module_feature(&name, signals))
        .collect();
    features.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut seen = BTreeSet::new();
    features
        .into_iter()
        .filter_map(|(_, feature)| seen.insert(feature.text.clone()).then_some(feature))
        .take(MAX_FEATURES)
        .collect()
}
