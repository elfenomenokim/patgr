//! `patgr check`: an informational prior-art evidence chart for one idea, claim set or repo.

use crate::{
    chart::{self, ClaimDetails, ClaimLanguage, Reference, Source},
    citations::{CitationTable, DEFAULT_SEEDS},
    cli::{CheckAction, CheckArgs, CheckFormat},
    config,
    error::{Error, Result},
    expand::{expand_terms, model_queries},
    id::PatentId,
    index, intake,
    kr::{self, KrSource, Lane},
    lanes,
    prior_art::{focus_classes, Bm25Source, PriorArtSource, PriorQuery},
};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
    sync::LazyLock,
};

pub const SCHEMA: &str = "patgr-check/1";
pub const ELEMENTS_SCHEMA: &str = "patgr-check-elements/1";
pub const DISCLAIMER: &str = "This is an informational prior-art pre-check, not legal advice or a prediction that a patent will be granted. Have a qualified patent professional review the evidence and filing deadlines before acting.";

const MAX_ELEMENTS: usize = 200;
const MAX_ELEMENT_CHARS: usize = 2000;
const MIN_QUOTE_WORDS: usize = 6;
const MAX_QUERY_TERMS: usize = 80;
/// Hits scanned per element before the date filter gives up (ranked list is re-queried with a larger limit).
const MAX_SCAN: usize = 5000;
/// Claims-index lookups per element when a date cutoff is set.
const MAX_FETCH: usize = 200;
const PASSAGE_MIN_SHARED: usize = 3;
const PASSAGE_MIN_COVERAGE: f64 = 0.25;
const PASSAGE_CHARS: usize = 300;
/// Anchor terms are used only for elements with fewer content terms than this.
const ANCHOR_MAX_TERMS: usize = 3;
/// Reciprocal-rank fusion constant for the whole-idea list.
const RRF_K: f64 = 60.0;
const WHOLE_INPUT: &str = "whole";
const STOP: &[&str] = &[
    "a",
    "an",
    "and",
    "are",
    "as",
    "at",
    "be",
    "been",
    "but",
    "by",
    "can",
    "for",
    "from",
    "has",
    "have",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "of",
    "on",
    "or",
    "that",
    "the",
    "their",
    "there",
    "these",
    "this",
    "to",
    "was",
    "were",
    "which",
    "while",
    "with",
    "without",
    "within",
    "via",
    "using",
    "use",
    "used",
    "said",
    "wherein",
    "whereby",
    "thereof",
    "therein",
    "comprising",
    "comprises",
    "comprise",
    "including",
    "includes",
    "configured",
    "configuration",
    "one",
    "two",
    "first",
    "second",
    "plurality",
    "each",
    "may",
    "also",
    "such",
    "than",
    "then",
    "not",
    "no",
    "any",
];

#[derive(Clone)]
struct Element {
    id: String,
    text: String,
    source: Value,
}

impl Element {
    fn json(&self) -> Value {
        intake::element_json(&self.id, &self.text, &self.source)
    }
}

struct Intake {
    elements: Vec<Element>,
    input: Value,
    warnings: Vec<String>,
}

fn usage(message: &'static str) -> Error {
    Error::new("usage_error", message)
}

pub(crate) fn read_text(path: &Path, what: &'static str) -> Result<String> {
    fs::read_to_string(path)
        .map_err(|_| Error::with_message("input_error", format!("Cannot read the {what} file.")))
}

fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a64:{hash:016x}")
}

pub(crate) fn chart_matches_idea(doc: &Value, idea: &str) -> bool {
    match doc["input"]["kind"].as_str() {
        Some("idea") => doc["input"]["fingerprint"] == fingerprint(idea.as_bytes()),
        // An edited element chart may deliberately use paraphrases rather than byte ranges.
        Some("elements") => true,
        _ => false,
    }
}

/// Split at each break, returning trimmed (start, end) byte ranges of at least three characters.
fn segments(text: &str, is_break: impl Fn(&str, usize, char) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (at, ch) in text.char_indices() {
        let end = at + ch.len_utf8();
        if is_break(text, at, ch) || end == text.len() {
            let raw = &text[start..end];
            let lead = raw.len() - raw.trim_start().len();
            let body = raw.trim();
            if body.chars().count() >= 3 {
                out.push((start + lead, start + lead + body.len()));
            }
            start = end;
        }
    }
    out
}

static CLAUSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<semi>\s*;\s*)|(?P<ko>하고|하며|하면서|하여)\s+|\s+(?P<while>while\s+)|,\s*(?P<kw>wherein|which|further|configured)\b|\s+(?:and|that|which|wherein)\s+(?P<verb>[a-z][a-z-]*(?:s|ed))\b",
    )
    .unwrap()
});

/// Byte ranges of clauses in one sentence. A clause starts at "while", at a relative or
/// coordinated verb ("that sterilizes", "and reports") and after ";"; a piece under two words joins its neighbour.
fn clause_ranges(sentence: &str) -> Vec<(usize, usize)> {
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for caps in CLAUSE.captures_iter(sentence) {
        let Some(whole) = caps.get(0) else { continue };
        let cut = if let Some(semi) = caps.name("semi") {
            (semi.start(), semi.end())
        } else if let Some(ko) = caps.name("ko") {
            (ko.end(), whole.end())
        } else if let Some(word) = caps.name("while") {
            (whole.start(), word.start())
        } else if let Some(kw) = caps.name("kw") {
            (whole.start(), kw.start())
        } else if let Some(verb) = caps.name("verb") {
            (whole.start(), verb.start())
        } else {
            continue;
        };
        cuts.push(cut);
    }
    let mut pieces = Vec::new();
    let mut start = 0;
    for (end, next) in cuts {
        pieces.push((start, end));
        start = next;
    }
    pieces.push((start, sentence.len()));
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (s, e) in pieces {
        let raw = &sentence[s..e];
        let body = raw.trim();
        if body.is_empty() {
            continue;
        }
        let lead = raw.len() - raw.trim_start().len();
        let (a, b) = (s + lead, s + lead + body.len());
        if let Some(prev) = out.last_mut() {
            let prev_words = sentence[prev.0..prev.1].split_whitespace().count();
            if body.split_whitespace().count() < 2 || prev_words < 2 {
                prev.1 = b;
                continue;
            }
        }
        out.push((a, b));
    }
    out
}

pub(crate) fn draft_elements(text: &str) -> Result<Vec<chart::Element>> {
    let elements = cap_elements(idea_elements(text, "E"), &mut Vec::new())?;
    Ok(elements
        .into_iter()
        .map(|element| chart::Element {
            id: element.id,
            text: element.text,
            kind: chart::ElementKind::Feature,
        })
        .collect())
}

fn idea_elements(text: &str, prefix: &str) -> Vec<Element> {
    let breaks = |s: &str, at: usize, ch: char| match ch {
        ';' | '\n' | '!' | '?' => true,
        '.' => s[at + 1..].chars().next().is_none_or(char::is_whitespace),
        _ => false,
    };
    let mut out: Vec<Element> = Vec::new();
    for (start, end) in segments(text, breaks) {
        for (cs, ce) in clause_ranges(&text[start..end]) {
            let (a, b) = (start + cs, start + ce);
            let id = format!("{prefix}{}", out.len() + 1);
            out.push(Element {
                id,
                text: text[a..b].to_owned(),
                source: json!({"input": "idea", "start": a, "end": b}),
            });
        }
    }
    out
}

struct Claim {
    number: u32,
    start: usize,
    body: String,
    depends_on: Vec<u32>,
}

fn dependencies(body: &str, own: u32) -> Vec<u32> {
    static REF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bclaims?\s+(\d{1,3}(?:\s*(?:[-–]|to|through|,|or|and)\s*\d{1,3})*)")
            .unwrap()
    });
    static PRECEDING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\bany (?:one )?(?:of )?(?:the )?(?:preceding|previous|foregoing|above) claims?\b",
        )
        .unwrap()
    });
    let mut deps = BTreeSet::new();
    for cap in REF.captures_iter(body) {
        let list = cap.get(1).map_or("", |m| m.as_str());
        let nums: Vec<u32> = list
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|s| s.parse().ok())
            .collect();
        let range = list.contains(['-', '–']) || list.contains("to") || list.contains("through");
        let picked: Vec<u32> = match nums.as_slice() {
            [first, .., last] if range => (*first..=*last).collect(),
            _ => nums,
        };
        deps.extend(picked.into_iter().filter(|n| *n != own));
    }
    if PRECEDING.is_match(body) {
        deps.extend(1..own);
    }
    deps.into_iter().collect()
}

fn parse_claims(text: &str) -> Vec<Claim> {
    static MARK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*(\d{1,3})[.)][ \t]+").unwrap());
    let marks: Vec<(u32, usize, usize)> = MARK
        .captures_iter(text)
        .filter_map(|c| {
            let whole = c.get(0)?;
            let number = c.get(1)?.as_str().parse().ok()?;
            Some((number, whole.start(), whole.end()))
        })
        .collect();
    marks
        .iter()
        .enumerate()
        .map(|(i, &(number, _, end))| {
            let stop = marks.get(i + 1).map_or(text.len(), |m| m.1);
            let raw = &text[end..stop];
            let lead = raw.len() - raw.trim_start().len();
            let body = raw.trim().to_owned();
            let depends_on = dependencies(&body, number);
            Claim {
                number,
                start: end + lead,
                body,
                depends_on,
            }
        })
        .collect()
}

fn claim_intake(text: &str) -> Result<Intake> {
    let claims = parse_claims(text);
    if claims.is_empty() {
        return Err(Error::new(
            "input_error",
            "No numbered claims were found in the claims file.",
        ));
    }
    let mut warnings = Vec::new();
    if claims
        .iter()
        .enumerate()
        .any(|(i, c)| c.number as usize != i + 1)
    {
        warnings.push(
            "Claim numbers are not sequential from 1; dependencies are read as written.".to_owned(),
        );
    }
    let mut elements = Vec::new();
    for claim in claims.iter().filter(|c| c.depends_on.is_empty()) {
        let breaks = |_: &str, _: usize, ch: char| ch == ';' || ch == '\n';
        for (k, (start, end)) in segments(&claim.body, breaks).into_iter().enumerate() {
            let (abs_start, abs_end) = (claim.start + start, claim.start + end);
            elements.push(Element {
                id: format!("C{}.{}", claim.number, k + 1),
                text: claim.body[start..end].to_owned(),
                source: json!({"input": "claims", "claim": claim.number, "start": abs_start, "end": abs_end}),
            });
        }
    }
    let summary: Vec<Value> = claims
        .iter()
        .map(|c| json!({"number": c.number, "independent": c.depends_on.is_empty(), "depends_on": c.depends_on}))
        .collect();
    Ok(Intake {
        elements: cap_elements(elements, &mut warnings)?,
        input: json!({"kind": "claims", "fingerprint": fingerprint(text.as_bytes()), "claims": summary}),
        warnings,
    })
}

fn cap_elements(mut elements: Vec<Element>, warnings: &mut Vec<String>) -> Result<Vec<Element>> {
    if elements.len() > MAX_ELEMENTS {
        warnings.push(format!(
            "Only the first {MAX_ELEMENTS} elements were kept; edit the plan to choose others."
        ));
        elements.truncate(MAX_ELEMENTS);
    }
    if elements.is_empty() {
        return Err(Error::new(
            "input_error",
            "No elements were found in the input.",
        ));
    }
    Ok(elements)
}

/// Editable element list (plan output or hand-written): an array, or an object with an "elements" array.
fn override_elements(path: &Path) -> Result<Intake> {
    let raw = read_text(path, "elements")?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|_| Error::new("input_error", "The elements file is not valid JSON."))?;
    let list = value
        .as_array()
        .or_else(|| value.get("elements").and_then(Value::as_array))
        .ok_or_else(|| Error::new("input_error", "The elements file needs an elements array."))?;
    let mut elements = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let text = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if text.is_empty() || text.chars().count() > MAX_ELEMENT_CHARS {
            return Err(Error::new(
                "input_error",
                "Each element needs non-empty text of at most 2000 characters.",
            ));
        }
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map_or_else(|| format!("E{}", i + 1), str::to_owned);
        let source = item
            .get("source")
            .cloned()
            .unwrap_or_else(|| json!({"input": "elements"}));
        elements.push(Element { id, text, source });
    }
    let mut ids = BTreeSet::new();
    if elements.iter().any(|e| !ids.insert(e.id.clone())) {
        return Err(Error::new("input_error", "Element ids must be unique."));
    }
    let mut warnings = vec![];
    let elements = cap_elements(elements, &mut warnings)?;
    Ok(Intake {
        elements,
        input: json!({"kind": "elements", "fingerprint": fingerprint(raw.as_bytes())}),
        warnings,
    })
}

fn intake(args: &CheckArgs) -> Result<Intake> {
    let inputs = [
        args.idea.is_some(),
        args.claims.is_some(),
        args.repo.is_some(),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if inputs > 1 {
        return Err(usage("Give only one of --idea, --claims or --repo."));
    }
    if let Some(path) = &args.elements {
        return override_elements(path);
    }
    if let Some(path) = &args.idea {
        let text = read_text(path, "idea")?;
        let mut warnings = vec![];
        let elements = cap_elements(idea_elements(&text, "E"), &mut warnings)?;
        let input = json!({"kind": "idea", "fingerprint": fingerprint(text.as_bytes())});
        return Ok(Intake {
            elements,
            input,
            warnings,
        });
    }
    if let Some(path) = &args.claims {
        let text = read_text(path, "claims")?;
        return claim_intake(&text);
    }
    if let Some(dir) = &args.repo {
        let report = intake::collect(
            dir,
            &args.include,
            &args.exclude,
            args.llm,
            args.plan_only,
            args.offline,
        )?;
        let mut warnings = report.warnings;
        let elements = report
            .elements
            .into_iter()
            .enumerate()
            .map(|(i, obs)| Element {
                id: format!("R{}", i + 1),
                text: obs.text,
                source: obs.source,
            })
            .collect();
        return Ok(Intake {
            elements: cap_elements(elements, &mut warnings)?,
            input: report.input,
            warnings,
        });
    }
    Err(usage(
        "Give one of --idea, --claims or --repo, or --elements.",
    ))
}

/// Lowercase alphanumeric terms, English stopwords and duplicates removed (the bench query rule).
pub(crate) fn query_terms(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for term in text.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        if term.chars().count() < 2 || STOP.contains(&term) || !seen.insert(term.to_owned()) {
            continue;
        }
        out.push(term.to_owned());
        if out.len() == MAX_QUERY_TERMS {
            break;
        }
    }
    out
}

#[derive(Clone)]
enum Fetch {
    Claims {
        claims: Vec<(u32, String)>,
        date: Option<String>,
        title: Option<String>,
        source_at: i64,
        claim_details: Option<ClaimDetails>,
    },
    Failed(&'static str),
}

fn fetch(number: &str, limits: &Limits) -> Fetch {
    if number.starts_with(kr::PREFIX) {
        return match limits.kr {
            Some(lane) => match lane.claims(number) {
                Ok(claims) if !claims.text.is_empty() => Fetch::Claims {
                    claims: claims.text,
                    date: None,
                    title: None,
                    source_at: claims.retrieved_at,
                    claim_details: None,
                },
                Ok(_) => Fetch::Failed("no_claims"),
                Err(e) => Fetch::Failed(e.code),
            },
            None => Fetch::Failed("no_kr_lane"),
        };
    }
    let Ok(id) = PatentId::parse(number) else {
        return Fetch::Failed("bad_number");
    };
    fetch_index(&id, limits.offline)
}

fn fetch_index(id: &PatentId, offline: bool) -> Fetch {
    // "show" carries the claims, the publication date and the title.
    let answer = if offline {
        index::document_local(id, "show")
    } else {
        index::document(id, "show")
    };
    match answer {
        Ok(Some(answer)) => publication_claims(id, &answer.payload, answer.at),
        Ok(None) => match index::configured(!offline) {
            Ok(true) => Fetch::Failed("not_in_index"),
            Ok(false) => Fetch::Failed("no_claims_index"),
            Err(e) => Fetch::Failed(e.code),
        },
        Err(e) => Fetch::Failed(e.code),
    }
}

fn publication_claims(id: &PatentId, payload: &Value, source_at: i64) -> Fetch {
    if !payload["publication_number"]
        .as_str()
        .and_then(|n| PatentId::reference(n).ok())
        .is_some_and(|actual| id.matches_publication(&actual))
    {
        return Fetch::Failed("claims_id_mismatch");
    }
    let claims: Vec<_> = payload["claims"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some((
                u32::try_from(c["number"].as_u64()?).ok()?,
                c["text"].as_str()?.to_owned(),
            ))
        })
        .collect();
    if claims.is_empty() {
        return Fetch::Failed("no_claims");
    }
    let date = payload["publication_date"]
        .as_str()
        .map(|d| d.replace('-', ""))
        .filter(|d| valid_compact_date(d));
    let claim_details = payload["claims_language"].as_str().map(|language| {
        let originals = chart::usable_claims(
            payload["claims"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    Some((
                        u32::try_from(c["number"].as_u64()?).ok()?,
                        c["original_text"].as_str()?.to_owned(),
                    ))
                })
                .collect(),
        );
        let also = payload["original_language"]
            .as_str()
            .filter(|_| !originals.is_empty())
            .map(|lang| ClaimLanguage {
                language: lang.into(),
                claims: originals,
            });
        ClaimDetails {
            language: language.into(),
            also,
            agent: None,
        }
    });
    Fetch::Claims {
        claims,
        date,
        title: payload["title"].as_str().map(str::to_owned),
        source_at,
        claim_details,
    }
}

fn fetch_supplied(id: &PatentId, offline: bool, lane: Option<&Lane>) -> (&'static str, Fetch) {
    let number = id.canonical();
    if PatentId::kr_application(&number).is_ok() {
        let local_lane = if lane.is_none() && !offline {
            Lane::open().ok()
        } else {
            None
        };
        let limits = Limits {
            cutoff: None,
            top: 0,
            verify_top: 0,
            offline,
            kr: lane.or(local_lane.as_ref()),
        };
        return ("kipris", fetch(&number, &limits));
    }
    let indexed = fetch_index(id, offline || id.country != "US");
    if offline || matches!(indexed, Fetch::Claims { .. }) {
        return ("index", indexed);
    }
    let fetched = crate::google::Client::new(false).and_then(|mut c| c.reference(id));
    (
        "google",
        match fetched {
            Ok((payload, at)) => publication_claims(id, &payload, at),
            Err(err) => Fetch::Failed(err.code),
        },
    )
}

pub(crate) fn reference_ids(values: &[String]) -> Result<Vec<PatentId>> {
    let mut ids = Vec::<PatentId>::new();
    for (i, value) in values.iter().enumerate() {
        let id = PatentId::reference(value).map_err(|err| {
            Error::with_message(err.code, format!("--reference[{}]: {}", i + 1, err.message))
        })?;
        if !ids
            .iter()
            .any(|existing| existing.kind == id.kind && existing.matches_publication(&id))
        {
            ids.push(id);
        }
    }
    Ok(ids)
}

pub(crate) fn same_reference(id: &PatentId, canonical: &str) -> bool {
    PatentId::reference(canonical).is_ok_and(|actual| id.matches_publication(&actual))
}

pub(crate) fn supplied_snapshot(id: &PatentId, offline: bool) -> (Reference, &'static str) {
    let (provider, fetched) = fetch_supplied(id, offline, None);
    let status = match &fetched {
        Fetch::Claims { .. } => "fetched",
        Fetch::Failed(code) => *code,
    };
    let date = fetched_date(Some(&fetched));
    (
        snapshot(
            id.canonical(),
            id.country.clone(),
            provider,
            date,
            Some(fetched),
        ),
        status,
    )
}

/// Match whole words without case or punctuation, but quote the exact claim substring.
fn verify_quote(element: &str, claims: &[(u32, String)]) -> (Option<(String, u32)>, usize) {
    fn words(text: &str) -> Vec<(String, std::ops::Range<usize>)> {
        let mut out = Vec::new();
        let mut begin = None;
        for (end, ch) in text
            .char_indices()
            .chain(std::iter::once((text.len(), ' ')))
        {
            if ch.is_alphanumeric() {
                begin.get_or_insert(end);
            } else if let Some(start) = begin.take() {
                out.push((text[start..end].to_lowercase(), start..end));
            }
        }
        out
    }
    let needle = words(element);
    let (mut best_start, mut best_len, mut best) = (0, 0, None);
    for (number, text) in claims {
        let source = words(text);
        for (start, _) in needle.iter().enumerate() {
            for (at, _) in source.iter().enumerate() {
                let len = needle[start..]
                    .iter()
                    .zip(&source[at..])
                    .take_while(|((left, _), (right, _))| left == right)
                    .count();
                if len > best_len || (len == best_len && start < best_start) {
                    (best_start, best_len) = (start, len);
                    if len >= MIN_QUOTE_WORDS {
                        let span = source[at].1.start..source[at + len - 1].1.end;
                        best = Some((&text[span], *number));
                    }
                }
            }
        }
    }
    (
        best.map(|(slice, number)| (slice.to_owned(), number)),
        best_len,
    )
}

pub(crate) fn date_check(date: Option<&str>, cutoff: Option<&str>) -> &'static str {
    match (cutoff, date) {
        (None, _) => "not_assessed",
        (Some(_), None) => "unknown",
        (Some(cut), Some(d)) if d < cut => "before_date",
        (Some(_), Some(_)) => "not_before_date",
    }
}

pub(crate) fn valid_compact_date(date: &str) -> bool {
    date.len() == 8
        && date.bytes().all(|b| b.is_ascii_digit())
        && !date.starts_with("0000")
        && chrono::NaiveDate::parse_from_str(date, "%Y%m%d").is_ok()
}

pub(crate) fn parse_date(raw: &str) -> Result<String> {
    let digits = raw.replace('-', "");
    if valid_compact_date(&digits)
        && (raw == digits
            || (raw.len() == 10 && raw.as_bytes()[4] == b'-' && raw.as_bytes()[7] == b'-'))
    {
        Ok(digits)
    } else {
        Err(usage(
            "The --date value must be a real date in YYYY-MM-DD format.",
        ))
    }
}

fn open_source(index_dir: Option<&Path>, offline: bool) -> Result<Box<dyn PriorArtSource>> {
    let dir = match index_dir {
        Some(dir) => Some(dir.to_path_buf()),
        None => config::prior_art_index()?,
    };
    match dir {
        Some(dir) => Ok(Box::new(Bm25Source::open(&dir)?)),
        None if offline => Err(Error::new(
            "index_unavailable",
            "Offline US checks need a local prior-art index; run `patgr index fetch` while online, then retry.",
        )),
        None => Err(Error::new(
            "index_unavailable",
            "No US prior-art index is installed; run `patgr index fetch` or pass `--index DIR`.",
        )),
    }
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// Best claim passage by shared terms; needs enough shared terms and coverage of the element terms.
pub(crate) fn best_passage(
    terms: &[String],
    claims: &[(u32, String)],
    korean: bool,
) -> Option<(u32, usize, f64, String)> {
    if terms.is_empty() {
        return None;
    }
    let wanted: BTreeSet<&str> = terms.iter().map(String::as_str).collect();
    let min_shared = if korean { 2 } else { PASSAGE_MIN_SHARED };
    let mut best: Option<(usize, u32, f64, &str)> = None;
    for (number, text) in claims {
        for (s, e) in segments(text, |_: &str, _: usize, ch: char| {
            matches!(ch, ';' | '.' | ':')
        }) {
            let segment = &text[s..e];
            let end = segment
                .char_indices()
                .nth(PASSAGE_CHARS)
                .map_or(segment.len(), |(i, _)| i);
            let passage = &segment[..end];
            let shared = if korean {
                // Korean words carry particles, so a term counts when the passage contains it.
                let lower = passage.to_lowercase();
                wanted.iter().filter(|t| lower.contains(**t)).count()
            } else {
                let words: BTreeSet<String> = passage
                    .to_lowercase()
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| w.chars().count() >= 2)
                    .map(str::to_owned)
                    .collect();
                wanted.iter().filter(|t| words.contains(**t)).count()
            };
            let coverage = shared as f64 / wanted.len() as f64;
            let better = best.is_none_or(|b| shared > b.0);
            if shared >= min_shared && coverage >= PASSAGE_MIN_COVERAGE && better {
                best = Some((shared, *number, coverage, passage));
            }
        }
    }
    best.map(|(shared, number, coverage, passage)| (number, shared, coverage, passage.to_owned()))
}

/// The evidence cell: verified (exact run), candidate-passage (shared terms only) or unverified.
/// The bool says whether the cell is evidence a reviewer can look at.
fn cell_for(text: &str, terms: &[String], fetched: Option<&Fetch>, korean: bool) -> (Value, bool) {
    let (status, claims) = match fetched {
        Some(Fetch::Claims { claims, .. }) => ("fetched", Some(claims)),
        Some(Fetch::Failed(code)) => (*code, None),
        None => ("not_fetched", None),
    };
    let Some(claims) = claims else {
        let cell = json!({"status": "unverified", "quote": null, "claim": null, "passage": null,
            "reason": format!("claims not fetched: {status}")});
        return (cell, false);
    };
    match verify_quote(text, claims) {
        (Some((quote, claim)), _) => (
            json!({"status": "verified", "quote": quote, "claim": claim, "passage": null, "reason": null}),
            true,
        ),
        (None, longest) => match best_passage(terms, claims, korean) {
            Some((claim, shared, coverage, passage)) => (
                json!({"status": "candidate-passage", "quote": null, "claim": claim, "shared_terms": shared,
                    "coverage": round4(coverage), "passage": passage,
                    "reason": "shared terms with one claim passage; not an exact quote, needs human review"}),
                true,
            ),
            None => (
                json!({"status": "unverified", "quote": null, "claim": null, "passage": null,
                    "reason": format!("no exact run of {MIN_QUOTE_WORDS} or more words (longest {longest}) and no claim passage with enough shared terms")}),
                false,
            ),
        },
    }
}

struct Scored {
    number: String,
    score: f64,
    rank: usize,
    fetched: Option<Fetch>,
    date: Option<String>,
    title: Option<String>,
    classifications: Vec<String>,
}

struct Retrieval {
    terms: Vec<String>,
    expansions: Vec<String>,
    eligible: Vec<Scored>,
    scanned: usize,
    date_excluded: usize,
    date_unknown: usize,
    budget_hit: bool,
}

fn fetched_date(fetched: Option<&Fetch>) -> Option<String> {
    match fetched {
        Some(Fetch::Claims { date, .. }) => date.clone(),
        _ => None,
    }
}

/// Fixed options for one run: date cutoff, candidate counts and where claims are read from.
#[derive(Clone, Copy)]
struct Limits<'a> {
    cutoff: Option<&'a str>,
    top: usize,
    verify_top: usize,
    offline: bool,
    kr: Option<&'a Lane>,
}

/// Walk the ranked hits until top candidates are eligible. With a date cutoff every scanned hit is
/// looked up (the date comes from the claims index); without one only the first verify_top are.
fn retrieve(
    source: &dyn PriorArtSource,
    text: &str,
    boost: &[String],
    (variants, classification): (&[String], bool),
    limits: &Limits,
    cache: &mut HashMap<String, Fetch>,
) -> Result<Retrieval> {
    let terms = query_terms(text);
    let mut query = PriorQuery {
        expansions: expand_terms(&terms),
        terms,
        boost: boost.to_vec(),
        variants: variants.to_vec(),
        subclasses: Vec::new(),
        classification,
        cutoff: limits.cutoff.map(str::to_owned),
    };
    let mut base = scan(source, &query, limits, cache)?;
    if classification && source.name() == "bm25" {
        query.subclasses =
            focus_classes(base.eligible.iter().map(|hit| hit.classifications.clone()));
        if !query.subclasses.is_empty() {
            let focused = scan(source, &query, limits, cache)?;
            let mut seen: BTreeSet<_> = focused
                .eligible
                .iter()
                .map(|hit| hit.number.clone())
                .collect();
            base.eligible.retain(|hit| seen.insert(hit.number.clone()));
            base.eligible.splice(0..0, focused.eligible);
            base.eligible.truncate(limits.top);
            for (index, hit) in base.eligible.iter_mut().enumerate() {
                hit.rank = index + 1;
            }
            base.scanned += focused.scanned;
            base.date_excluded += focused.date_excluded;
            base.date_unknown += focused.date_unknown;
            base.budget_hit |= focused.budget_hit;
        }
    }
    Ok(base)
}

fn scan(
    source: &dyn PriorArtSource,
    query: &PriorQuery,
    limits: &Limits,
    cache: &mut HashMap<String, Fetch>,
) -> Result<Retrieval> {
    let mut out = Retrieval {
        terms: query.terms.clone(),
        expansions: query.expansions.clone(),
        eligible: Vec::new(),
        scanned: 0,
        date_excluded: 0,
        date_unknown: 0,
        budget_hit: false,
    };
    if query.terms.is_empty() {
        return Ok(out);
    }
    let mut limit = (limits.top * 4).max(200);
    let mut fetches = 0usize;
    'search: loop {
        let hits = source.search(query, limit)?;
        for (index, hit) in hits.iter().enumerate().skip(out.scanned) {
            let rank = index + 1;
            out.scanned = rank;
            // A hit that already carries its date (KIPRIS search) is date-checked without a claims lookup.
            let wanted = rank <= limits.verify_top
                || (limits.cutoff.is_some()
                    && hit.date.is_none()
                    && !hit.number.starts_with(kr::PREFIX));
            let fetched = if wanted {
                if !cache.contains_key(&hit.number) {
                    fetches += 1;
                }
                Some(
                    cache
                        .entry(hit.number.clone())
                        .or_insert_with(|| fetch(&hit.number, limits))
                        .clone(),
                )
            } else {
                None
            };
            if let Some(cut) = limits.cutoff {
                let date = hit.date.clone().or_else(|| fetched_date(fetched.as_ref()));
                match date_check(date.as_deref(), Some(cut)) {
                    "before_date" => {}
                    "unknown" => {
                        out.date_unknown += 1;
                        continue;
                    }
                    _ => {
                        out.date_excluded += 1;
                        continue;
                    }
                }
            }
            out.eligible.push(Scored {
                number: hit.number.clone(),
                score: f64::from(hit.score),
                rank,
                fetched,
                date: hit.date.clone(),
                title: hit.title.clone(),
                classifications: hit.classifications.clone(),
            });
            if out.eligible.len() >= limits.top {
                break 'search;
            }
            if limits.cutoff.is_some() && fetches >= MAX_FETCH {
                out.budget_hit = true;
                break 'search;
            }
        }
        if hits.len() < limit || limit >= MAX_SCAN {
            break;
        }
        limit *= 4;
    }
    Ok(out)
}

fn fetched_title(fetched: Option<&Fetch>) -> Option<String> {
    match fetched {
        Some(Fetch::Claims { title, .. }) => title.clone(),
        _ => None,
    }
}

fn candidate_json(
    scored: &Scored,
    text: &str,
    terms: &[String],
    query: &str,
    cutoff: Option<&str>,
) -> (Value, bool) {
    let korean = scored.number.starts_with(kr::PREFIX);
    let (claims_fetch, fetched_publication) = match scored.fetched.as_ref() {
        Some(Fetch::Claims { date, .. }) => ("fetched", date.clone()),
        Some(Fetch::Failed(code)) => (*code, None),
        None => ("not_fetched", None),
    };
    let date = scored.date.clone().or(fetched_publication);
    let title = scored
        .title
        .clone()
        .or_else(|| fetched_title(scored.fetched.as_ref()));
    let cell_terms = if korean {
        kr::keywords(terms)
    } else {
        terms.to_vec()
    };
    let (cell, evidence) = cell_for(text, &cell_terms, scored.fetched.as_ref(), korean);
    let eligibility = date_check(date.as_deref(), cutoff);
    let reviewable = evidence && eligibility != "not_before_date";
    let value = json!({
        "lane": &scored.number.get(..2).unwrap_or("US"),
        "publication_number": scored.number,
        "title": title,
        "rank": scored.rank,
        "score": round4(scored.score),
        "query": query,
        "claims_fetch": claims_fetch,
        "publication_date": date,
        "date_check": eligibility,
        "cell": cell,
        "reviewable": reviewable,
    });
    (value, reviewable)
}

fn plan_doc(intake: &Intake) -> Value {
    json!({
        "schema": ELEMENTS_SCHEMA,
        "disclaimer": DISCLAIMER,
        "input": intake.input,
        "elements": intake.elements.iter().map(Element::json).collect::<Vec<_>>(),
        "warnings": intake.warnings,
        "note": "Edit text or delete elements, then run patgr check --elements FILE.",
    })
}

fn verify_error(message: &'static str) -> Error {
    Error::new("evidence_verification_failed", message)
}

fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| verify_error("Report is missing replay data."))
}

fn ranked_references(doc: &Value) -> Result<&[Value]> {
    let selected = array(&doc["chart"])?
        .last()
        .ok_or_else(|| verify_error("Report has no retrieval chart."))?;
    array(&selected["candidates"])
}

fn assess(doc: &Value, references: &[Reference]) -> Result<(Value, Value)> {
    let original_elements = array(&doc["elements"])?;
    let elements: Vec<chart::Element> = serde_json::from_value(doc["elements"].clone())
        .map_err(|_| verify_error("Invalid saved elements."))?;
    let jurisdiction = doc["options"]["jurisdiction"]
        .as_str()
        .filter(|s| matches!(*s, "US" | "KR" | "ALL" | "EP"))
        .ok_or_else(|| verify_error("Invalid saved jurisdiction."))?;
    let cutoff = match &doc["options"]["date"] {
        Value::Null => None,
        Value::String(date) if valid_compact_date(date) => Some(date.as_str()),
        _ => return Err(verify_error("Invalid saved cutoff date.")),
    };
    let mut ids = BTreeSet::new();
    if elements.is_empty()
        || elements
            .iter()
            .any(|e| e.text.trim().is_empty() || !ids.insert(&e.id))
    {
        return Err(verify_error("Saved elements are empty or duplicated."));
    }
    let candidates = ranked_references(doc)?;
    let mut ids = BTreeSet::new();
    if candidates.len() != references.len()
        || references.iter().zip(candidates).any(|(r, c)| {
            let s = &r.source;
            !r.valid()
                || !ids.insert(&s.id)
                || c["publication_number"] != s.id
                || c["lane"] != s.jurisdiction
                || c["publication_date"] != json!(s.publication_date)
                || c["date_check"] != date_check(s.publication_date.as_deref(), cutoff)
        })
    {
        return Err(verify_error(
            "Saved reference ID, date, or source hash does not match the retrieval chart.",
        ));
    }
    let evidence = chart::cells(&elements, references);
    let not_searched = match &doc["not_searched"] {
        Value::Null => None,
        saved => Some(array(saved)?),
    };
    let findings = lanes::findings(
        jurisdiction,
        cutoff,
        &elements,
        original_elements,
        references,
        &evidence,
        not_searched,
    );
    Ok((json!(evidence), json!(findings)))
}

pub(crate) fn verify_saved(doc: &Value) -> Result<Value> {
    if doc["schema"] != SCHEMA || doc["disclaimer"] != DISCLAIMER {
        return Err(verify_error(
            "Expected a check report with the saved evidence notice.",
        ));
    }
    let references: Vec<Reference> =
        serde_json::from_value(doc["references"].clone()).map_err(|_| {
            verify_error(
                "This report has no readable source snapshots; regenerate it with this version.",
            )
        })?;
    if ranked_references(doc)?
        .iter()
        .zip(array(&doc["references"])?)
        .any(|(candidate, reference)| {
            candidate["supplied_by_user"] != reference["supplied_by_user"]
                || !matches!(
                    reference["supplied_by_user"],
                    Value::Null | Value::Bool(true)
                )
        })
    {
        return Err(verify_error(
            "Supplied reference markers do not match the retrieval chart.",
        ));
    }
    let (evidence, findings) = assess(doc, &references)?;
    if evidence != doc["evidence"] || findings != doc["findings"] {
        return Err(verify_error(
            "Stored quotes, element coverage, or findings do not match the source snapshots.",
        ));
    }
    Ok(
        json!({"verified": true, "offline": true, "references": references.len(),
        "cells": array(&evidence)?.len(), "verified_quotes": array(&evidence)?.iter().filter(|c| c["verified"] == true).count(),
        "scope": "Saved report consistency only; provider authenticity was not rechecked.", "disclaimer": DISCLAIMER}),
    )
}

pub fn saved(action: &CheckAction) -> Result<(&'static str, Value)> {
    let file = match action {
        CheckAction::Verify { file, .. } | CheckAction::Export { file, .. } => file,
    };
    let raw = read_text(file, "check report")?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|_| verify_error("The saved check is not valid JSON."))?;
    // Accept --out (bare report) and redirected stdout (patgr/1 envelope).
    let doc = if value["schema"] == "patgr/1" && value["ok"] == true {
        &value["record"]
    } else {
        &value
    };
    let verified = verify_saved(doc)?;
    match action {
        CheckAction::Verify { .. } => Ok(("check verify", verified)),
        CheckAction::Export { format, out, .. } => {
            let (format, content) = match format {
                CheckFormat::Md => ("md", crate::output::check_markdown(doc)),
                CheckFormat::Csv => ("csv", crate::output::check_csv(doc)),
            };
            let content = if let Some(path) = out {
                write_out(path, content.as_bytes())?;
                None
            } else {
                Some(content)
            };
            Ok((
                "check export",
                json!({"format": format, "content": content, "written": out.is_some(), "disclaimer": DISCLAIMER}),
            ))
        }
    }
}

fn write_out(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(|_| Error::new("output_error", "Cannot write the output file."))
}

pub fn run(args: &CheckArgs) -> Result<Value> {
    if args.jurisdiction == "EP" {
        return Err(Error::new(
            "unsupported_jurisdiction",
            "This build cannot search European patents, so nothing was searched. Use `--jurisdiction US`, `KR` or `ALL` (US and KR).",
        ));
    }
    let supplied = reference_ids(&args.references)?;
    let intake = intake(args)?;
    let doc = if args.plan_only {
        plan_doc(&intake)
    } else {
        check_doc(args, &intake, &supplied)?
    };
    if let Some(path) = &args.out {
        let text = serde_json::to_string_pretty(&doc).unwrap_or_default();
        write_out(path, text.as_bytes())?;
    }
    if let (Some(path), false) = (&args.report, args.plan_only) {
        write_out(path, crate::output::check_markdown(&doc).as_bytes())?;
    }
    Ok(doc)
}

/// Normalized term for matching: a trailing plural "s" is dropped (earbuds and earbud match).
fn normalized(term: &str) -> &str {
    term.strip_suffix('s')
        .filter(|t| t.len() > 2)
        .unwrap_or(term)
}

/// The anchor boost applies to a non-first element that has fewer than ANCHOR_MAX_TERMS terms, or
/// that shares no normalized term with the first element (a generic phrase; a heuristic).
fn anchor_applies(first_terms: &[String], terms: &[String]) -> bool {
    if terms.len() < ANCHOR_MAX_TERMS {
        return true;
    }
    let first: BTreeSet<&str> = first_terms.iter().map(|t| normalized(t)).collect();
    !terms.iter().any(|t| first.contains(normalized(t)))
}

fn element_candidates(
    found: &Retrieval,
    text: &str,
    query: &str,
    cutoff: Option<&str>,
) -> (Vec<Value>, usize, usize) {
    let (mut candidates, mut verified, mut reviewable) = (Vec::new(), 0usize, 0usize);
    for scored in &found.eligible {
        let (value, ok) = candidate_json(scored, text, &found.terms, query, cutoff);
        verified += usize::from(value["cell"]["status"] == "verified");
        reviewable += usize::from(ok);
        candidates.push(value);
    }
    (candidates, verified, reviewable)
}

/// The first quota slots come round-robin from the element lists (skipping duplicates); the rest follow
/// in the order given.
fn interleave(lists: &[(String, Vec<String>)], order: &[String], quota: usize) -> Vec<String> {
    let mut picked: Vec<String> = Vec::new();
    let depth = lists
        .iter()
        .map(|(_, numbers)| numbers.len())
        .max()
        .unwrap_or(0);
    'round: for d in 0..depth {
        for (_, numbers) in lists {
            if let Some(number) = numbers.get(d) {
                if !picked.contains(number) {
                    picked.push(number.clone());
                    if picked.len() >= quota {
                        break 'round;
                    }
                }
            }
        }
    }
    for number in order {
        if !picked.contains(number) {
            picked.push(number.clone());
        }
    }
    picked
}

type KnownDates = HashMap<String, (Option<String>, Option<String>)>;

/// The first quota slots come round-robin from the lanes (skipping duplicates), keeping each lane's top hits; the rest follow in RRF order.
fn merge_lanes(us: Vec<Value>, kr_side: Vec<Value>, limit: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let (mut a, mut b) = (us.into_iter(), kr_side.into_iter());
    loop {
        let (x, y) = (a.next(), b.next());
        if x.is_none() && y.is_none() {
            break;
        }
        for value in [x, y].into_iter().flatten() {
            let key = value["publication_number"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if out.len() < limit && seen.insert(key) {
                out.push(value);
            }
        }
    }
    out
}

/// Whole-idea list: reciprocal-rank fusion of the element lists (score = sum of 1/(RRF_K + rank)).
/// No separate search; a publication that ranks well in several elements rises naturally.
fn fuse_all(
    lists: &[(String, Vec<String>)],
    text: &str,
    query: &str,
    limits: &Limits,
    cache: &mut HashMap<String, Fetch>,
    known: &KnownDates,
) -> Vec<Value> {
    let terms = query_terms(text);
    let mut fused: HashMap<String, (f64, BTreeMap<String, usize>)> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for (id, numbers) in lists {
        for (i, number) in numbers.iter().enumerate() {
            let rank = i + 1;
            if !fused.contains_key(number) {
                order.push(number.clone());
            }
            let entry = fused
                .entry(number.clone())
                .or_insert((0.0, BTreeMap::new()));
            entry.0 += 1.0 / (RRF_K + rank as f64);
            entry.1.insert(id.clone(), rank);
        }
    }
    // Stable sort: ties keep their first-appearance order.
    order.sort_by(|a, b| fused[b].0.total_cmp(&fused[a].0));
    // The first 2 x elements slots come round-robin from the element lists; the rest follow in RRF order.
    order = interleave(lists, &order, 2 * lists.len());
    order.truncate(limits.top);
    order
        .iter()
        .enumerate()
        .map(|(i, number)| {
            let (score, ranks) = &fused[number];
            let fetched = if let Some(known_fetch) = cache.get(number) {
                Some(known_fetch.clone())
            } else if i < limits.verify_top {
                let fresh = fetch(number, limits);
                cache.insert(number.clone(), fresh.clone());
                Some(fresh)
            } else {
                None
            };
            let (date, title) = known.get(number).cloned().unwrap_or((None, None));
            let scored = Scored {
                number: number.clone(),
                score: *score,
                rank: i + 1,
                fetched,
                date,
                title,
                classifications: Vec::new(),
            };
            let (mut value, _) = candidate_json(&scored, text, &terms, query, limits.cutoff);
            value["fusion_score"] = json!(score);
            value["element_ranks"] = json!(ranks);
            value
        })
        .collect()
}

/// Add the best new families as a separate source, keeping the chart within --top.
fn add_citations(
    table: &CitationTable,
    candidates: &mut Vec<Value>,
    text: &str,
    seed_limit: usize,
    limits: &Limits,
    cache: &mut HashMap<String, Fetch>,
) -> Result<Value> {
    let numbers = || {
        candidates
            .iter()
            .filter_map(|c| c["publication_number"].as_str())
    };
    let lanes = ["US", kr::PREFIX].map(|prefix| numbers().filter(move |pn| pn.starts_with(prefix)));
    let deep = seed_limit != DEFAULT_SEEDS;
    let slots = limits
        .top
        .saturating_sub(1)
        .min(if deep { (limits.top / 5).max(2) } else { 2 });
    let source = table.expand(lanes.into_iter(), limits.cutoff, seed_limit, slots)?;
    let mut meta = table.describe();
    meta["seeds_per_lane"] = json!(seed_limit);
    meta["result"] = source.describe();
    let citation_limits = Limits {
        top: slots,
        ..*limits
    };
    let mut found = retrieve(&source, text, &[], (&[], false), &citation_limits, cache)?;
    // The table supplies an exact publication's date. Do not use conflicting
    // claims-index records as evidence or present them as eligible candidates.
    found.eligible.retain(|hit| {
        fetched_date(hit.fetched.as_ref()).is_none_or(|date| hit.date.as_ref() == Some(&date))
    });
    let query = fingerprint(found.terms.join(" ").as_bytes());
    let (added, _, _) = element_candidates(&found, text, &query, limits.cutoff);
    meta["result"]["retained"] = json!(added.len());
    candidates.truncate(limits.top - added.len());
    for mut row in added {
        let number = row["publication_number"].as_str().unwrap_or_default();
        row["citation"] = json!(source.attribution(number));
        row["rank"] = json!(candidates.len() + 1);
        candidates.push(row);
    }
    Ok(meta)
}

#[derive(Default)]
struct RetrievalStages {
    model: bool,
    classes: bool,
    kr_pairs: bool,
    seeds: Option<usize>,
}

impl RetrievalStages {
    fn read() -> Result<Self> {
        let mut stages = Self::default();
        let value = std::env::var("PATGR_RETRIEVAL").unwrap_or_default();
        for name in value.split(',') {
            match name {
                "" => {},
                "model" => stages.model = true,
                "classes" => stages.classes = true,
                "kr-pairs" => stages.kr_pairs = true,
                "citations" | "citations-20" => stages.seeds = Some(20),
                "citations-40" => stages.seeds = Some(40),
                _ => return Err(usage("Unknown PATGR_RETRIEVAL stage; use model, classes, kr-pairs, citations-20, or citations-40.")),
            }
        }
        Ok(stages)
    }
}

fn snapshot(
    id: String,
    jurisdiction: String,
    provider: &str,
    date: Option<String>,
    fetch: Option<Fetch>,
) -> Reference {
    let (claims, claims_source_at, claim_details) = match fetch {
        Some(Fetch::Claims {
            claims,
            source_at,
            claim_details,
            ..
        }) => {
            let claims = chart::usable_claims(claims);
            if claims.is_empty() {
                (None, None, None)
            } else {
                (
                    Some(claims),
                    Some(crate::output::timestamp(source_at)),
                    claim_details,
                )
            }
        }
        _ => (None, None, None),
    };
    Reference::new(Source {
        id,
        jurisdiction,
        provider: provider.to_owned(),
        publication_date: date,
        claims_source_at,
        claims,
        claim_details,
    })
}

fn add_supplied(
    selected: &mut Value,
    supplied: &[PatentId],
    text: &str,
    limits: &Limits,
    cache: &mut HashMap<String, Fetch>,
) -> Result<()> {
    let candidates = selected["candidates"]
        .as_array_mut()
        .ok_or_else(|| verify_error("Report is missing the retained candidate list."))?;
    let terms = query_terms(text);
    for id in supplied {
        let existing = candidates.iter_mut().find(|candidate| {
            candidate["publication_number"]
                .as_str()
                .is_some_and(|number| same_reference(id, number))
        });
        if existing
            .as_ref()
            .is_some_and(|candidate| candidate["supplied_by_user"] == true)
        {
            continue;
        }
        let number = existing
            .as_ref()
            .and_then(|candidate| candidate["publication_number"].as_str())
            .map_or_else(|| id.canonical(), str::to_owned);
        let (provider, fetched) = match cache.get(&number) {
            Some(fetched @ Fetch::Claims { .. }) => (
                if id.country == "KR" {
                    "kipris"
                } else {
                    "index"
                },
                fetched.clone(),
            ),
            _ => {
                let exact = PatentId::reference(&number)?;
                fetch_supplied(&exact, limits.offline, limits.kr)
            }
        };
        let date = fetched_date(Some(&fetched)).or_else(|| {
            existing
                .as_ref()
                .and_then(|c| c["publication_date"].as_str())
                .map(str::to_owned)
        });
        let title = fetched_title(Some(&fetched));
        cache.insert(number.clone(), fetched.clone());
        let (mut added, _) = candidate_json(
            &Scored {
                number,
                score: 0.0,
                rank: 0,
                date,
                title,
                classifications: Vec::new(),
                fetched: Some(fetched),
            },
            text,
            &terms,
            "supplied",
            limits.cutoff,
        );
        added["supplied_by_user"] = json!(true);
        added["claims_provider"] = json!(provider);
        if let Some(existing) = existing {
            for field in [
                "claims_fetch",
                "publication_date",
                "date_check",
                "cell",
                "reviewable",
                "supplied_by_user",
                "claims_provider",
            ] {
                existing[field] = added[field].take();
            }
        } else {
            added["rank"] = Value::Null;
            added["score"] = Value::Null;
            candidates.push(added);
        }
    }
    let verified = candidates
        .iter()
        .filter(|c| c["cell"]["status"] == "verified")
        .count();
    let reviewable = candidates
        .iter()
        .filter(|c| c["reviewable"] == true)
        .count();
    selected["retrieved"] = json!(candidates.len());
    selected["verified"] = json!(verified);
    selected["reviewable"] = json!(reviewable);
    selected["verdict"] = json!(if reviewable > 0 {
        "candidates-found"
    } else {
        "insufficient-evidence"
    });
    Ok(())
}

/// Elements a requested lane could not search, with the reason. An empty result there means nothing.
fn unsearched(elements: &[Element], use_us: bool, use_kr: bool, offline: bool) -> Vec<Value> {
    let ids = |skip: &dyn Fn(&[String]) -> bool| {
        elements
            .iter()
            .filter(|e| skip(&query_terms(&e.text)))
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    let mut add = |lane: &str, elements: Vec<&str>, reason: String| {
        if !elements.is_empty() {
            out.push(json!({"jurisdiction": lane, "elements": elements, "reason": reason}));
        }
    };
    if use_us {
        let missing = ids(&|terms| !has_english(terms));
        let reason = format!(
            "No English search terms were found for: {}. The US index matches English terms only.",
            missing.join(", ")
        );
        add("US", missing, reason);
    }
    if use_kr && offline {
        let reason = "The KR lane needs the network; --offline skipped it.".to_owned();
        add("KR", ids(&|_| true), reason);
    } else if use_kr {
        let missing = ids(&|terms| kr::keywords(terms).is_empty());
        let reason = format!(
            "No Korean search words were found for: {}. KIPRIS was not asked about them.",
            missing.join(", ")
        );
        add("KR", missing, reason);
    }
    out
}

fn has_english(terms: &[String]) -> bool {
    terms
        .iter()
        .any(|t| t.bytes().any(|b| b.is_ascii_alphabetic()))
}

fn check_doc(args: &CheckArgs, intake: &Intake, supplied: &[PatentId]) -> Result<Value> {
    let stages = RetrievalStages::read()?;
    let cutoff = args.date.as_deref().map(parse_date).transpose()?;
    let use_us = matches!(args.jurisdiction.as_str(), "US" | "ALL");
    let use_kr = matches!(args.jurisdiction.as_str(), "KR" | "ALL");
    if use_kr && !use_us && args.offline {
        return Err(Error::new(
            "offline_unavailable",
            "KR checks need network access; remove `--offline` or use `--jurisdiction US` with a local index.",
        ));
    }
    let us_source = if use_us {
        Some(open_source(args.index.as_deref(), args.offline)?)
    } else {
        None
    };
    let citation_table = if use_us {
        config::citation_table()?
            .as_deref()
            .map(CitationTable::open)
            .transpose()?
    } else {
        None
    };
    let mut warnings = intake.warnings.clone();
    let lane = if use_kr && !args.offline {
        Some(Lane::open()?)
    } else {
        None
    };
    let whole_text = intake
        .elements
        .iter()
        .map(|e| e.text.as_str())
        .collect::<Vec<_>>()
        .join(". ");
    let (plans, model_calls) = if stages.model || (stages.kr_pairs && use_kr && !args.offline) {
        if intake.input["kind"] != "idea" {
            return Err(usage("Model query generation accepts only an idea, not claims, repository code, or saved elements."));
        }
        let segments: Vec<_> = intake
            .elements
            .iter()
            .map(|element| element.text.as_str())
            .collect();
        let live = !args.offline && std::env::var("PATGR_QUERY_LIVE").as_deref() == Ok("1");
        let (plans, called) = model_queries(&segments, live)?;
        (Some(plans), u8::from(called))
    } else {
        (None, 0)
    };
    let not_searched = unsearched(&intake.elements, use_us, use_kr, args.offline);
    let is_skipped = |lane: &str, id: &str| {
        not_searched.iter().any(|row| {
            row["jurisdiction"] == lane
                && row["elements"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|v| v == id))
        })
    };
    let element_skipped =
        |id: &str| (!use_us || is_skipped("US", id)) && (!use_kr || is_skipped("KR", id));
    // Without one query there is no result to report. The US lane does run a query for
    // non-English words, so that case keeps its report and its instructions.
    let queried = intake.elements.iter().any(|e| {
        (use_us && !query_terms(&e.text).is_empty()) || (use_kr && !is_skipped("KR", &e.id))
    });
    if !queried && supplied.is_empty() {
        return Err(Error::new(
            "not_searched",
            "No usable search words were found, so nothing was searched. KR needs Korean words and US needs English ones; reword the input or change `--jurisdiction`.",
        ));
    }
    warnings.extend(
        not_searched
            .iter()
            .filter(|row| row["jurisdiction"] == "KR")
            .filter_map(|row| row["reason"].as_str().map(str::to_owned)),
    );
    let focus = kr::keywords_max(&query_terms(&whole_text), 8);
    let kr_source = lane.as_ref().map(|lane| KrSource {
        lane,
        focus: focus.clone(),
        pairs_only: false,
    });
    let mut not_checked = vec![
        "No dense retrieval was run.".to_owned(),
        "Candidate passages are shared-term overlap, not semantic matching; paraphrases can be missed.".to_owned(),
        "Anchor terms (the last two terms of the first element) are boosted at 0.3 in elements with fewer than 3 terms or with no term in common with the first element; a heuristic, not a parse of the head noun.".to_owned(),
        "Fixed synonym expansions weigh 0.5 against 1.0 for original terms.".to_owned(),
        "The base candidates in the whole-idea list (ALL) come from reciprocal-rank fusion (k=60) of the element lists.".to_owned(),
        "ALL and the per-element lists interleave the US and KR lanes; each candidate shows its lane.".to_owned(),
        "The evidence matrix covers the retained whole-idea references (or the sole element's list); the legacy chart keeps separate candidate lists for wider review.".to_owned(),
    ];
    if use_us && citation_table.is_none() {
        not_checked.push(
            "Citation expansion was not run: no local citation table is configured.".to_owned(),
        );
    }
    if !use_us {
        not_checked.push("The US lane was not run for this jurisdiction.".to_owned());
    }
    if !use_kr {
        not_checked.push("The KR (KIPRIS) lane was not run for this jurisdiction.".to_owned());
    }
    not_checked.push("EP was not searched: this build has no European search.".to_owned());
    if lane.is_some() {
        not_checked.push("KR lane: KIPRIS Plus word search (getWordSearch); optional keyword-pair and IPC-focused passes; calls are counted per month against a cap of 980.".to_owned());
    }
    if stages.classes
        && us_source
            .as_ref()
            .is_some_and(|source| source.describe()["cpc_subclass"] != true)
    {
        not_checked.push("US classification focus was not run: the index does not expose a stored, indexed cpc_subclass field.".to_owned());
    }
    if cutoff.is_some() {
        not_checked.push("The date cutoff uses publication dates from the claims index or the citation table (US), or from the KIPRIS search item (KR); a candidate with no date is excluded.".to_owned());
    }
    if args.offline {
        not_checked.push("Offline: claims and dates come only from local indexes.".to_owned());
    }
    let top = usize::from(args.top);
    let verify_top = usize::from(args.verify_top);
    let first_terms = intake
        .elements
        .first()
        .map(|e| query_terms(&e.text))
        .unwrap_or_default();
    let anchor: Vec<String> = if intake.elements.len() > 1 {
        first_terms[first_terms.len().saturating_sub(2)..].to_vec()
    } else {
        Vec::new()
    };
    let limits = Limits {
        cutoff: cutoff.as_deref(),
        top,
        verify_top,
        offline: args.offline,
        kr: lane.as_ref(),
    };
    let mut cache: HashMap<String, Fetch> = HashMap::new();
    let mut known: KnownDates = HashMap::new();
    let mut chart = Vec::new();
    let mut lists: Vec<(String, Vec<String>)> = Vec::new();
    let mut budget_hit = false;
    for (index, element) in intake.elements.iter().enumerate() {
        let element_terms = query_terms(&element.text);
        let boost: &[String] = if index == 0 || !anchor_applies(&first_terms, &element_terms) {
            &[]
        } else {
            &anchor
        };
        let variants = plans
            .as_ref()
            .map_or(&[][..], |plans| plans.elements[index].as_slice());
        let us_part = match us_source.as_deref() {
            Some(source) => Some(retrieve(
                source,
                &element.text,
                boost,
                (if stages.model { variants } else { &[] }, stages.classes),
                &limits,
                &mut cache,
            )?),
            None => None,
        };
        let kr_part = match kr_source.as_ref() {
            Some(source) => Some(retrieve(
                source,
                &element.text,
                &[],
                (if stages.kr_pairs { variants } else { &[] }, stages.classes),
                &limits,
                &mut cache,
            )?),
            None => None,
        };
        let mut sides: Vec<Vec<Value>> = Vec::new();
        let mut lane_counts = serde_json::Map::new();
        let (mut scanned, mut excluded, mut unknown) = (0usize, 0usize, 0usize);
        let mut terms_out: Vec<String> = Vec::new();
        let mut expansions: Vec<String> = Vec::new();
        for (label, part) in [("US", us_part), ("KR", kr_part)] {
            let Some(found) = part else { continue };
            budget_hit |= found.budget_hit;
            scanned += found.scanned;
            excluded += found.date_excluded;
            unknown += found.date_unknown;
            if label == "US" {
                terms_out = found.terms.clone();
                expansions = found.expansions.clone();
            } else if terms_out.is_empty() {
                terms_out = kr::keywords(&found.terms);
            }
            for scored in &found.eligible {
                known.insert(
                    scored.number.clone(),
                    (scored.date.clone(), scored.title.clone()),
                );
            }
            let query = fingerprint(found.terms.join(" ").as_bytes());
            let (values, _, _) =
                element_candidates(&found, &element.text, &query, cutoff.as_deref());
            let count = if is_skipped(label, &element.id) {
                Value::Null
            } else {
                json!(values.len())
            };
            lane_counts.insert(label.to_owned(), count);
            sides.push(values);
        }
        let mut sides = sides.into_iter();
        let merged: Vec<Value> = match (sides.next(), sides.next()) {
            (Some(us), Some(kr_side)) => merge_lanes(us, kr_side, top),
            (Some(one), None) => one.into_iter().take(top).collect(),
            _ => Vec::new(),
        };
        let verified = merged
            .iter()
            .filter(|c| c["cell"]["status"] == "verified")
            .count();
        let reviewable = merged.iter().filter(|c| c["reviewable"] == true).count();
        lists.push((
            element.id.clone(),
            merged
                .iter()
                .filter_map(|c| c["publication_number"].as_str().map(str::to_owned))
                .collect(),
        ));
        chart.push(json!({
            "element_id": element.id,
            "whole": false,
            "text": element.text,
            "source": element.source,
            "terms": terms_out,
            "boost": boost,
            "expansions": expansions,
            "lanes": Value::Object(lane_counts),
            "verdict": if reviewable > 0 { "candidates-found" } else { "insufficient-evidence" },
            "retrieved": merged.len(),
            "scanned": scanned,
            "date_excluded": excluded,
            "date_unknown": unknown,
            "verified": verified,
            "reviewable": reviewable,
            "candidates": merged,
        }));
    }
    let mut model_whole = false;
    if let Some(plans) = &plans {
        let us = us_source.as_deref().filter(|_| stages.model);
        let kr_whole = lane
            .as_ref()
            .filter(|_| stages.kr_pairs)
            .map(|lane| KrSource {
                lane,
                focus: focus.clone(),
                pairs_only: true,
            });
        let mut sides = Vec::new();
        for source in [
            us,
            kr_whole
                .as_ref()
                .map(|source| source as &dyn PriorArtSource),
        ]
        .into_iter()
        .flatten()
        {
            let whole_limits = Limits {
                verify_top: 0,
                ..limits
            };
            let found = retrieve(
                source,
                &whole_text,
                &[],
                (&plans.whole, false),
                &whole_limits,
                &mut cache,
            )?;
            let list = found
                .eligible
                .into_iter()
                .map(|scored| {
                    known.insert(scored.number.clone(), (scored.date, scored.title));
                    scored.number
                })
                .collect();
            sides.push((String::new(), list));
        }
        let list = interleave(&sides, &[], limits.top);
        if !list.is_empty() {
            lists.push(("model-whole".to_owned(), list));
            model_whole = true;
        }
    }
    if intake.elements.len() > 1 || model_whole {
        let text = whole_text.clone();
        let terms = query_terms(&text);
        let query = fingerprint(terms.join(" ").as_bytes());
        let candidates = fuse_all(&lists, &text, &query, &limits, &mut cache, &known);
        let verified = candidates
            .iter()
            .filter(|c| c["cell"]["status"] == "verified")
            .count();
        let reviewable = candidates
            .iter()
            .filter(|c| c["reviewable"] == true)
            .count();
        chart.push(json!({
            "element_id": "ALL",
            "whole": true,
            "text": text,
            "source": {"input": WHOLE_INPUT},
            "terms": terms,
            "boost": [],
            "expansions": [],
            "lanes": {},
            "fusion": if model_whole { "reciprocal rank, k=60, over the element and whole-idea query lists" } else { "reciprocal rank, k=60, over the element lists" },
            "verdict": if reviewable > 0 { "candidates-found" } else { "insufficient-evidence" },
            "retrieved": candidates.len(),
            "scanned": 0,
            "date_excluded": 0,
            "date_unknown": 0,
            "verified": verified,
            "reviewable": reviewable,
            "candidates": candidates,
        }));
    }
    let citation_meta = if let (Some(table), Some(selected)) = (citation_table, chart.last_mut()) {
        let candidates = selected["candidates"]
            .as_array_mut()
            .ok_or_else(|| verify_error("Report is missing the retained candidate list."))?;
        let meta = add_citations(
            &table,
            candidates,
            &whole_text,
            stages.seeds.unwrap_or(DEFAULT_SEEDS),
            &limits,
            &mut cache,
        )?;
        if meta["result"]["retained"] != 0 {
            let verified = candidates
                .iter()
                .filter(|c| c["cell"]["status"] == "verified")
                .count();
            let reviewable = candidates
                .iter()
                .filter(|c| c["reviewable"] == true)
                .count();
            selected["retrieved"] = json!(candidates.len());
            selected["verified"] = json!(verified);
            selected["reviewable"] = json!(reviewable);
            selected["verdict"] = json!(if reviewable > 0 {
                "candidates-found"
            } else {
                "insufficient-evidence"
            });
        }
        Some(meta)
    } else {
        None
    };
    if !supplied.is_empty() {
        if let Some(selected) = chart.last_mut() {
            add_supplied(selected, supplied, &whole_text, &limits, &mut cache)?;
        }
        not_checked.push("User-supplied references are not ranked search results. Unavailable and late supplied documents stay visible; KIPRIS application text is not tied to a publication stage.".to_owned());
    }
    if us_source.is_some() {
        let no_english = intake
            .elements
            .iter()
            .filter(|e| !has_english(&query_terms(&e.text)))
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>();
        let no_hits = chart
            .iter()
            .filter(|c| c["whole"] == false)
            .all(|c| c["lanes"]["US"].as_u64().unwrap_or(0) == 0);
        if !no_english.is_empty() || no_hits {
            let reason = if no_english.is_empty() {
                "The US index returned zero eligible hits for every element.".to_owned()
            } else {
                format!(
                    "No English search terms were found for: {}.",
                    no_english.join(", ")
                )
            };
            warnings.push(format!("{reason} The local US BM25 index matches English terms only. Put short, generic English terms in query_en.txt and run: patgr check --idea query_en.txt --top 10 --verify-top 3 --offline --out chart_en.json --report chart_en.md"));
        }
    }
    if budget_hit {
        not_checked.push(format!("The date filter stopped after {MAX_FETCH} claims-index lookups for an element, so it may show fewer than --top eligible candidates."));
    }
    let mut unread = BTreeMap::<&str, usize>::new();
    for fetched in cache.values() {
        if let Fetch::Failed(code) = fetched {
            // These say something about the document; every other code says the source was not read.
            if !matches!(
                *code,
                "not_in_index" | "no_claims" | "bad_number" | "claims_id_mismatch" | "not_found"
            ) {
                *unread.entry(code).or_default() += 1;
            }
        }
    }
    if !unread.is_empty() {
        let codes = unread.keys().copied().collect::<Vec<_>>().join(", ");
        let none_kept = chart.iter().all(|c| c["retrieved"] == 0);
        if none_kept && chart.iter().any(|c| c["date_unknown"] != 0) {
            return Err(Error::with_message(
                "dates_unavailable",
                format!("The search found candidates, but their publication dates could not be read ({codes}), so `--date` dropped all of them. This is not an empty result. Check the network, run `patgr index fetch --what claims`, or drop `--date`."),
            ));
        }
        warnings.push(format!(
            "Claims could not be read for {} candidates ({codes}); they were not compared, and with a cutoff date those without a known date were dropped.",
            unread.values().sum::<usize>()
        ));
    }
    let skipped_all = intake.elements.iter().all(|e| element_skipped(&e.id));
    for row in &mut chart {
        let skipped = if row["whole"] == true {
            skipped_all
        } else {
            row["element_id"].as_str().is_some_and(&element_skipped)
        };
        if skipped && row["retrieved"] == 0 {
            row["verdict"] = json!("not-searched");
        }
    }
    let overall = if chart.iter().any(|c| c["verdict"] == "candidates-found") {
        "candidates-found"
    } else if chart.iter().all(|c| c["verdict"] == "not-searched") {
        "not-searched"
    } else {
        "insufficient-evidence"
    };
    let complete = not_searched.is_empty() && unread.is_empty();
    let retrieval_source = match (us_source.as_ref(), lane.is_some()) {
        (Some(source), _) => source.name(),
        (None, true) => "kipris-word",
        (None, false) => "none",
    };
    let corpus = match (us_source.as_ref(), lane.as_ref()) {
        (Some(source), _) => source.describe(),
        (None, Some(lane)) => {
            json!({"kind": "kipris-word", "monthly_cap": kr::MONTHLY_CAP, "used_this_month": lane.used_this_month()})
        }
        (None, None) => json!({"kind": "none"}),
    };
    let elements: Vec<Value> = intake.elements.iter().map(Element::json).collect();
    let mut document = json!({
        "schema": SCHEMA,
        "disclaimer": DISCLAIMER,
        "input": intake.input,
        "options": {"jurisdiction": args.jurisdiction, "date": cutoff, "offline": args.offline, "top": args.top, "verify_top": args.verify_top},
        "retrieval": {"source": retrieval_source, "corpus": corpus, "terms": "lowercase alphanumeric, length 2 or more, English stopwords removed, at most 80 unique terms", "anchor_boost": if anchor.is_empty() { Value::Null } else { json!({"terms": anchor, "weight": 0.3, "applies_when": "element has fewer than 3 terms or no term in common with the first element"}) }, "fusion": "ALL = reciprocal rank (k=60) of element lists; per element, US and KR lanes interleave", "expansions": "fixed synonym table, weight 0.5 (US); Korean synonyms for KR"},
        "elements": elements,
        "verdict": overall,
        "complete": complete,
        "not_searched": not_searched,
        "chart": chart,
        "not_checked": not_checked,
        "warnings": warnings,
    });
    if let Some(plans) = plans {
        document["retrieval"]["model_queries"] = json!({"plan": plans, "calls": model_calls});
    }
    if let Some(meta) = citation_meta {
        document["retrieval"]["citations"] = meta;
    }
    let references = ranked_references(&document)?
        .iter()
        .map(|candidate| {
            let id = candidate["publication_number"].as_str().unwrap_or_default();
            let jurisdiction = candidate["lane"].as_str().unwrap_or_default();
            snapshot(
                id.to_owned(),
                jurisdiction.to_owned(),
                candidate["claims_provider"]
                    .as_str()
                    .unwrap_or(if jurisdiction == "KR" {
                        "kipris"
                    } else {
                        "index"
                    }),
                candidate["publication_date"].as_str().map(str::to_owned),
                cache.remove(id),
            )
        })
        .collect::<Vec<_>>();
    let mut serialized = json!(references);
    for (candidate, reference) in ranked_references(&document)?
        .iter()
        .zip(serialized.as_array_mut().into_iter().flatten())
    {
        if candidate["supplied_by_user"] == true {
            reference["supplied_by_user"] = json!(true);
        }
    }
    document["references"] = serialized;
    let (evidence, findings) = assess(&document, &references)?;
    document["evidence"] = evidence;
    document["findings"] = findings;
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependencies_read_ranges_lists_and_preceding() {
        assert_eq!(dependencies("The method of claim 1, wherein", 2), vec![1]);
        assert_eq!(dependencies("as in claims 1-3 above", 5), vec![1, 2, 3]);
        assert_eq!(dependencies("of claim 1 or 2", 4), vec![1, 2]);
        assert_eq!(
            dependencies("The method of any preceding claim", 4),
            vec![1, 2, 3]
        );
        assert!(dependencies("A method comprising", 1).is_empty());
    }

    #[test]
    fn quote_needs_six_exact_words_and_ignores_case_and_punctuation() {
        let claims = vec![(
            1,
            "1. A kiln comprising: a rotating drum, wherein the drum holds sand.".to_owned(),
        )];
        let (hit, len) = verify_quote("a Rotating drum, wherein THE drum holds sand", &claims);
        assert_eq!(
            hit,
            Some(("a rotating drum, wherein the drum holds sand".to_owned(), 1))
        );
        assert_eq!(len, 8);
        assert_eq!(verify_quote("a rotating drum", &claims).0, None);
    }

    #[test]
    fn query_terms_drop_stopwords_and_short_terms() {
        assert_eq!(
            query_terms("A kiln of the 3D printer, x"),
            vec!["kiln", "3d", "printer"]
        );
    }

    #[test]
    fn idea_splits_sentences_into_clauses() {
        let text = "A kiln comprising a rotating drum and a sand burner for heating sand. The drum holds sand while it turns; the burner is fixed.";
        let texts: Vec<String> = idea_elements(text, "E")
            .into_iter()
            .map(|e| e.text)
            .collect();
        assert_eq!(
            texts,
            vec![
                "A kiln comprising a rotating drum and a sand burner for heating sand.",
                "The drum holds sand",
                "while it turns",
                "the burner is fixed.",
            ]
        );
    }

    #[test]
    fn relative_and_while_clauses_become_elements() {
        let text = "A wireless earbud case that sterilizes the earbuds with UV-C LEDs while charging and reports cycle status to a phone app over Bluetooth.";
        let texts: Vec<String> = idea_elements(text, "E")
            .into_iter()
            .map(|e| e.text)
            .collect();
        assert_eq!(
            texts,
            vec![
                "A wireless earbud case",
                "sterilizes the earbuds with UV-C LEDs",
                "while charging",
                "reports cycle status to a phone app over Bluetooth.",
            ]
        );
    }

    #[test]
    fn paraphrase_gets_a_candidate_passage_not_a_verified_quote() {
        let claims = vec![(
            1,
            "1. A kiln comprising a rotating drum; a sand burner heats the sand.".to_owned(),
        )];
        let text = "kiln with rotating drum heating sand";
        let terms = query_terms(text);
        let fetched = Fetch::Claims {
            claims,
            date: None,
            title: None,
            source_at: 0,
            claim_details: None,
        };
        let (cell, evidence) = cell_for(text, &terms, Some(&fetched), false);
        assert_eq!(cell["status"], "candidate-passage", "{cell}");
        assert_eq!(cell["claim"], 1);
        assert!(evidence);
    }

    #[test]
    fn lanes_alternate_and_skip_duplicates() {
        let us = vec![
            json!({"publication_number": "US1"}),
            json!({"publication_number": "US2"}),
        ];
        let kr_side = vec![
            json!({"publication_number": "KR1"}),
            json!({"publication_number": "US1"}),
        ];
        let out: Vec<String> = merge_lanes(us, kr_side, 10)
            .iter()
            .map(|v| {
                v["publication_number"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        assert_eq!(out, vec!["US1", "KR1", "US2"]);
    }

    #[test]
    fn interleave_gives_each_element_its_top_hits_first() {
        let lists = vec![
            (
                "E1".to_owned(),
                vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
            ),
            (
                "E2".to_owned(),
                vec!["x".to_owned(), "b".to_owned(), "y".to_owned()],
            ),
        ];
        let order: Vec<String> = ["b", "a", "x", "c", "y"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let out = interleave(&lists, &order, 4);
        assert_eq!(out, vec!["a", "x", "b", "c", "y"]);
    }

    #[test]
    fn anchor_boost_needs_few_terms_or_no_shared_term() {
        let first: Vec<String> = ["wireless", "earbud", "case"]
            .iter()
            .map(|t| (*t).to_owned())
            .collect();
        let terms = |text: &str| query_terms(text);
        // E2 shares "earbuds" with E1 after plural normalization, and has four terms: no boost.
        assert!(!anchor_applies(
            &first,
            &terms("sterilizes earbuds with UV-C LEDs")
        ));
        // A generic phrase with no shared term gets the boost.
        assert!(anchor_applies(
            &first,
            &terms("reports cycle status to a phone app over Bluetooth")
        ));
        // Fewer than three terms always gets the boost.
        assert!(anchor_applies(&first, &terms("while charging")));
    }

    #[test]
    fn date_check_is_strict_and_needs_a_cutoff() {
        assert_eq!(date_check(Some("20200101"), None), "not_assessed");
        assert_eq!(
            date_check(Some("20200101"), Some("20210101")),
            "before_date"
        );
        assert_eq!(
            date_check(Some("20210101"), Some("20210101")),
            "not_before_date"
        );
        assert_eq!(date_check(None, Some("20210101")), "unknown");
    }
}
