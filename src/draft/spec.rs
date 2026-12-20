//! Unit B answer formats and the §5.1.1–3 cross-checks.
use super::{
    steps::{DraftClaim, Issue},
    Case,
};
use crate::{check, id::PatentId};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    pub title: String,
    #[serde(default)]
    pub title_en: String,
    pub field: String,
    pub background: String,
    pub prior_art: Vec<String>,
    pub problem: String,
    pub solution: String,
    pub effects: Effects,
    pub figures: Vec<Figure>,
    pub detail: Vec<String>,
    pub numerals: Vec<Numeral>,
    pub claim_terms: Vec<ClaimTerms>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Figure {
    pub number: u32,
    pub description: String,
    pub numerals: Vec<u32>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Numeral {
    pub number: u32,
    pub part: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClaimTerms {
    pub claim: u32,
    /// 1-based index in the stored claim's limitations.
    pub limitation: usize,
    pub terms: Vec<String>,
    #[serde(default)]
    pub paragraphs: Vec<usize>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Effects {
    Linked(Vec<EffectLink>),
    Legacy(String),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EffectLink {
    pub claim: u32,
    pub limitation: usize,
    pub feature: String,
    pub text: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Drawing {
    pub number: u32,
    pub kind: Kind,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    BlockDiagram,
    Flowchart,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Shape {
    #[default]
    Process,
    Decision,
    Terminator,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Node {
    pub id: String,
    pub numeral: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_numeral: Option<String>,
    pub label: Option<String>,
    #[serde(default)]
    pub shape: Shape,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edge {
    pub from: String,
    pub to: String,
    pub label: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Abstract {
    pub summary: String,
    pub representative_figure: u32,
}

fn text_valid(s: &str) -> bool {
    !s.trim().is_empty()
        && !s.contains(['【', '】'])
        && !s
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

fn sentence_issues(issues: &mut Vec<Issue>, path: &str, text: &str) {
    if text_valid(text)
        && text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .any(|line| !line.ends_with("다.") && !line.ends_with("다。"))
    {
        issues.push(Issue::new("spec_sentence_required",path,"Write a complete Korean sentence, e.g. ‘급수 경로를 나타낸 블록도이다.’, not a noun fragment."));
    }
}

fn title_line(s: &str) -> bool {
    text_valid(s) && !s.contains(['{', '}']) && !s.chars().any(char::is_control)
}

fn has_hangul(s: &str) -> bool {
    static HANGUL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Hangul}").unwrap());
    HANGUL.is_match(s)
}

pub(super) fn korean_title(s: &str) -> bool {
    title_line(s) && has_hangul(s)
}

pub(super) fn english_title(s: &str) -> bool {
    title_line(s) && !has_hangul(s) && s.chars().any(|c| c.is_ascii_alphabetic())
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn text_error(issues: &mut Vec<Issue>, path: impl Into<String>) {
    issues.push(Issue::new(
        "missing_section",
        path,
        "§5.1.1: supply nonempty plain text; the renderer inserts the official labels.",
    ));
}

fn prose_citations(case: &Case, path: &str, text: &str, issues: &mut Vec<Issue>) {
    // §5.1.1: a publication ID used in prose must bind to the same case
    // evidence as one in the formal prior-art list. ASCII word edges allow Korean particles.
    static CITATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?-u:\b)(?:KR|US|WO|EP|JP|CN|DE|GB|AU|CA|FR|IN|TW)\s*(?:RE|PP|D)?[0-9](?:[-/0-9]{4,}[0-9])\s*(?:[A-Z][0-9]?)?(?-u:\b)"
    ).unwrap()
    });
    for found in CITATION.find_iter(text) {
        let id = found.as_str().trim();
        if !PatentId::reference(id).is_ok_and(|id| {
            case.references
                .iter()
                .any(|r| check::same_reference(&id, &r.snapshot.source.id))
        }) {
            issues.push(Issue::new(
                "invalid_citation",
                format!("{path}@{}", found.start()),
                format!("§5.1.1: publication {id} is not in this case."),
            ));
        }
    }
}

fn claim_limitation(claims: &[DraftClaim], claim: u32, index: usize) -> Option<&str> {
    claims
        .iter()
        .find(|c| c.number == claim)?
        .limitations
        .get(index.checked_sub(1)?)
        .map(|l| l.text.as_str())
}

// MOIP-Editor §5.1.1: ST.14 citation components from the saved publication.
pub(super) fn citation_label(id: &str, date: Option<&str>, order: usize) -> String {
    let (office, number, kind) = PatentId::reference(id).ok().map_or_else(
        || (String::new(), id.to_owned(), String::new()),
        |p| {
            let raw = p.number.replace('/', "");
            let kind = p.kind.unwrap_or_default();
            let number = match (p.country.as_str(), raw.len(), kind.starts_with('A')) {
                ("US", 10 | 11, true) if raw.bytes().all(|b| b.is_ascii_digit()) => {
                    format!("{}-{:0>7}", &raw[..4], &raw[4..])
                }
                ("WO" | "JP", 10, true) if raw.bytes().all(|b| b.is_ascii_digit()) => {
                    format!("{}-{}", &raw[..4], &raw[4..])
                }
                ("KR", 13, _) => format!("{}-{}-{}", &raw[..2], &raw[2..6], &raw[6..]),
                ("KR", 9, _) => format!("{}-{}", &raw[..2], &raw[2..]),
                _ => raw,
            };
            (p.country, number, kind)
        },
    );
    let date = date
        .and_then(|raw| chrono::NaiveDate::parse_from_str(raw, "%Y%m%d").ok())
        .map_or_else(
            || "공개일 미확인".into(),
            |d| d.format("%Y. %-m. %-d.").to_string(),
        );
    format!(
        "(특허문헌 {order}) {} ({date})",
        [office, number, kind]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    )
}

impl Spec {
    pub(super) fn citations(&self, case: &Case) -> Vec<String> {
        self.prior_art
            .iter()
            .enumerate()
            .map(|(i, id)| {
                citation_label(
                    id,
                    case.references
                        .iter()
                        .find(|r| r.snapshot.source.id == *id)
                        .and_then(|r| r.snapshot.source.publication_date.as_deref()),
                    i + 1,
                )
            })
            .collect()
    }

    pub(super) fn part(&self, n: u32) -> Option<&str> {
        self.numerals
            .iter()
            .find(|item| item.number == n)
            .map(|item| item.part.as_str())
    }

    pub(super) fn issues(&self, case: &Case) -> Vec<Issue> {
        let mut issues = Vec::new();
        for (name, text) in [
            ("title", &self.title),
            ("field", &self.field),
            ("background", &self.background),
            ("problem", &self.problem),
            ("solution", &self.solution),
        ] {
            let path = format!("spec.{name}");
            if !text_valid(text) {
                text_error(&mut issues, &path);
            }
            if name != "title" {
                sentence_issues(&mut issues, &path, text);
            }
            prose_citations(case, &path, text, &mut issues);
        }
        if !korean_title(&self.title) {
            issues.push(Issue::new(
                "E-266",
                "spec.title",
                "Supply a one-line Korean title without braces or form labels.",
            ));
        }
        if !english_title(&self.title_en) {
            issues.push(Issue::new("E-266", "spec.title_en", "Supply a one-line English title without Hangul, braces or form labels. The renderer adds the braces."));
        }
        if self.detail.is_empty() {
            text_error(&mut issues, "spec.detail");
        }
        for (i, text) in self.detail.iter().enumerate() {
            let path = format!("spec.detail[{i}]");
            if !text_valid(text) {
                text_error(&mut issues, &path);
            }
            prose_citations(case, &path, text, &mut issues);
        }
        let strict = case.answers.agent_search.is_some();
        let claims = case.answers.claims.as_deref().unwrap_or_default();
        match &self.effects {
            Effects::Legacy(text) if !text_valid(text) => text_error(&mut issues, "spec.effects"),
            Effects::Legacy(_) if strict => issues.push(Issue::new(
                "unlinked_effect",
                "spec.effects",
                "Link each technical effect to literal wording in a claim limitation.",
            )),
            Effects::Legacy(text) => sentence_issues(&mut issues, "spec.effects", text),
            Effects::Linked(links) => {
                if links.is_empty() {
                    text_error(&mut issues, "spec.effects");
                }
                for (i, e) in links.iter().enumerate() {
                    let at = format!("spec.effects[{i}]");
                    if !text_valid(&e.text) {
                        text_error(&mut issues, format!("{at}.text"));
                    }
                    if !text_valid(&e.feature)
                        || !claim_limitation(claims, e.claim, e.limitation)
                            .is_some_and(|text| compact(text).contains(&compact(&e.feature)))
                    {
                        issues.push(Issue::new("unlinked_effect",format!("{at}.feature"),"The effect needs literal feature wording from the numbered claim limitation."));
                    }
                    sentence_issues(&mut issues, &format!("{at}.text"), &e.text);
                    prose_citations(case, &format!("{at}.text"), &e.text, &mut issues);
                }
            }
        }
        let mut cited = BTreeSet::new();
        for (i, id) in self.prior_art.iter().enumerate() {
            let reference = case.references.iter().find(|r| r.snapshot.source.id == *id);
            if reference.is_none() || !cited.insert(id) {
                issues.push(Issue::new(
                    "invalid_citation",
                    format!("spec.prior_art[{i}]"),
                    "§5.1.1: use a unique document ID already in the case.",
                ));
            } else if strict
                && reference.is_some_and(|r| {
                    r.snapshot.source.publication_date.is_none()
                        || r.date_check(case.cutoff.as_deref()) == "not_before_date"
                        || !PatentId::reference(id).is_ok_and(|p| p.kind.is_some())
                })
            {
                issues.push(Issue::new("citation_metadata_unverified",format!("spec.prior_art[{i}]"),"ST.14 needs a publication kind and verified date before any case cutoff; leave unverified references in review."));
            }
        }
        let mut parts = BTreeMap::new();
        let mut part_names = BTreeSet::new();
        for (i, numeral) in self.numerals.iter().enumerate() {
            if numeral.number == 0 || parts.insert(numeral.number, &numeral.part).is_some() {
                issues.push(Issue::new(
                    "duplicate_numeral",
                    format!("spec.numerals[{i}].number"),
                    "§5.1.3: each positive numeral identifies exactly one part or step.",
                ));
            }
            if !text_valid(&numeral.part) || !part_names.insert(compact(&numeral.part)) {
                issues.push(Issue::new(
                    "invalid_numeral_part",
                    format!("spec.numerals[{i}].part"),
                    "Use one unique name per part or step.",
                ));
            }
        }
        let mut declared = BTreeSet::new();
        if self.figures.is_empty() {
            text_error(&mut issues, "spec.figures");
        }
        for (i, figure) in self.figures.iter().enumerate() {
            if usize::try_from(figure.number).ok() != Some(i + 1) {
                issues.push(Issue::new(
                    "invalid_figure_number",
                    format!("spec.figures[{i}].number"),
                    "§5.1.3: number figures consecutively from 1.",
                ));
            }
            let desc = format!("spec.figures[{i}].description");
            if !text_valid(&figure.description) {
                text_error(&mut issues, &desc);
            }
            sentence_issues(&mut issues, &desc, &figure.description);
            let mut seen = BTreeSet::new();
            if figure.numerals.len() > 8 {
                issues.push(Issue::new(
                    "drawing_size",
                    format!("spec.figures[{i}].numerals"),
                    "Plan at most 8 nodes in a figure; each declared numeral needs a node.",
                ));
            }
            for (j, &n) in figure.numerals.iter().enumerate() {
                if !parts.contains_key(&n) || !seen.insert(n) {
                    issues.push(Issue::new(
                        "unknown_numeral",
                        format!("spec.figures[{i}].numerals[{j}]"),
                        "§5.1.3: use each figure numeral once and define it in 부호의 설명.",
                    ));
                }
                declared.insert(n);
            }
        }
        for (i, n) in self.numerals.iter().enumerate() {
            if !declared.contains(&n.number) {
                issues.push(Issue::new(
                    "numeral_missing_from_drawings",
                    format!("spec.numerals[{i}].number"),
                    "§5.1.3: the numeral is not declared in any drawing plan.",
                ));
            }
        }
        // Use explicit '(123)' identifiers in prose. The glossary and the drawing
        // plan are authoritative. The defined part name must be used at least once
        // with that identifier in the description, rather than an orphan number.
        static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([0-9]{1,9})\)").unwrap());
        let mut explained = BTreeSet::new();
        for (i, paragraph) in self.detail.iter().enumerate() {
            for caps in NUM.captures_iter(paragraph) {
                let n: u32 = caps[1].parse().expect("at most nine digits");
                let at = caps.get(0).unwrap().start();
                match parts.get(&n) {
                    None => issues.push(Issue::new(
                        "unknown_numeral",
                        format!("spec.detail[{i}]@{at}"),
                        format!("§5.1.3: numeral {n} is not in 부호의 설명."),
                    )),
                    Some(part) if compact(paragraph[..at].trim_end()).ends_with(&compact(part)) => {
                        explained.insert(n);
                    }
                    Some(part) => issues.push(Issue::new(
                        "numeral_part_mismatch",
                        format!("spec.detail[{i}]@{at}"),
                        format!(
                            "§5.1.3: use the defined part name ‘{part}’ immediately before ({n})."
                        ),
                    )),
                }
            }
        }
        for (i, n) in self.numerals.iter().enumerate() {
            if !explained.contains(&n.number) {
                issues.push(Issue::new("numeral_not_explained",format!("spec.numerals[{i}]"),"§5.1.3: explain this part or step and its numeral in the detailed description."));
            }
        }
        issues.extend(self.terms_issues(claims, strict));
        issues
    }

    pub(super) fn warnings(&self) -> Vec<Issue> {
        static CLAIM_NUMBER: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"제\s*[0-9]+\s*항|청구항\s*[0-9]+").unwrap());
        self.detail.iter().enumerate().filter_map(|(i,text)|CLAIM_NUMBER.find(text).map(|m|Issue::new("detail_claim_reference",format!("spec.detail[{i}]"),format!("구체적인 내용에서 ‘{}’을 인용하지 말고 해당 부품이나 동작을 직접 설명하십시오.",m.as_str())))).collect()
    }

    fn terms_issues(&self, claims: &[DraftClaim], strict: bool) -> Vec<Issue> {
        let mut issues = Vec::new();
        let mut mapped = BTreeSet::new();
        let detail: Vec<_> = self.detail.iter().map(|p| compact(p)).collect();
        for (i, row) in self.claim_terms.iter().enumerate() {
            let path = format!("spec.claim_terms[{i}]");
            let limitation = claims
                .iter()
                .find(|c| c.number == row.claim)
                .and_then(|c| c.limitations.get(row.limitation.checked_sub(1)?));
            let Some(limitation) = limitation else {
                issues.push(Issue::new(
                    "unknown_claim_limitation",
                    path,
                    "Use a real claim number and 1-based limitation index.",
                ));
                continue;
            };
            if row.terms.is_empty() || !mapped.insert((row.claim, row.limitation)) {
                issues.push(Issue::new(
                    "invalid_claim_terms",
                    &path,
                    "List actual claim terms once for this limitation.",
                ));
            }
            let selected: BTreeSet<_> = row
                .paragraphs
                .iter()
                .filter_map(|&n| n.checked_sub(1).filter(|&i| i < detail.len()))
                .collect();
            if (strict && selected.is_empty()) || selected.len() != row.paragraphs.len() {
                issues.push(Issue::new("limitation_without_passage",format!("{path}.paragraphs"),"Map the limitation to distinct existing 1-based detailed-description paragraphs."));
            }
            let within = compact(&limitation.text);
            for (j, term) in row.terms.iter().map(|s| compact(s)).enumerate() {
                let at = format!("{path}.terms[{j}]");
                if term.is_empty() || !within.contains(&term) {
                    issues.push(Issue::new(
                        "term_not_in_claim",
                        at,
                        "Copy the technical term from the stated limitation.",
                    ));
                } else if !detail.iter().any(|p| p.contains(&term)) {
                    issues.push(Issue::new(
                        "claim_term_absent",
                        at,
                        format!(
                            "§5.1.1: the detailed description does not contain ‘{}’.",
                            row.terms[j]
                        ),
                    ));
                } else if !selected.is_empty()
                    && !selected.iter().any(|&k| detail[k].contains(&term))
                {
                    issues.push(Issue::new("limitation_without_passage", at, "The term occurs elsewhere; cite a paragraph that actually contains the limitation's term."));
                } else if !selected.is_empty() {
                    for numeral in self.numerals.iter().filter(|n| compact(&n.part) == term) {
                        let named = format!("{term}({})", numeral.number);
                        if !selected.iter().any(|&k| detail[k].contains(&named)) {
                            issues.push(Issue::new("limitation_numeral_missing",format!("{path}.paragraphs"),format!("Include the mapped passage containing drawing numeral {} for this claim term.",numeral.number)));
                        }
                    }
                }
            }
        }
        static LEAD: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\A제\s*[0-9]+\s*항\s*에\s*있어서\s*[,，]?\z").unwrap());
        for claim in claims {
            for (i, limitation) in claim.limitations.iter().enumerate() {
                if !LEAD.is_match(limitation.text.trim())
                    && !mapped.contains(&(claim.number, i + 1))
                {
                    issues.push(Issue::new(
                        "limitation_terms_missing",
                        format!("spec.claim_terms[{},{}]", claim.number, i + 1),
                        "List each technical term of this claim limitation.",
                    ));
                }
            }
        }
        issues
    }
}

impl Node {
    pub(super) fn caption(&self, spec: &Spec) -> String {
        match self.numeral {
            Some(n) => format!("{} ({n})", spec.part(n).unwrap_or("")),
            None => {
                let label = self.label.as_deref().unwrap_or("");
                if let Some(step) = &self.step_numeral {
                    format!("{label} ({step})")
                } else {
                    label.to_owned()
                }
            }
        }
    }
}

pub(super) const LABELLED_SIDE_MAX: usize = 2;

pub(super) fn drawings_issues(drawings: &[Drawing], spec: &Spec) -> (Vec<Issue>, Vec<Issue>) {
    let mut issues = Vec::new();
    let mut warnings = Vec::new();
    let mut submitted = BTreeSet::new();
    for (i, drawing) in drawings.iter().enumerate() {
        let base = format!("drawings[{i}]");
        let Some(plan) = spec.figures.iter().find(|p| p.number == drawing.number) else {
            issues.push(Issue::new(
                "unknown_figure",
                format!("{base}.number"),
                "The figure is not in the specification plan.",
            ));
            continue;
        };
        if !submitted.insert(drawing.number) {
            issues.push(Issue::new(
                "duplicate_figure",
                format!("{base}.number"),
                "Submit each figure once.",
            ));
        }
        if drawing.nodes.is_empty() || drawing.nodes.len() > 8 || drawing.edges.len() > 12 {
            issues.push(Issue::new(
                "drawing_size",
                &base,
                "Use 1–8 nodes and at most 12 edges per page; split a crowded drawing.",
            ));
        }
        let mut ids = BTreeMap::new();
        let mut nums = BTreeSet::new();
        let mut steps = BTreeSet::new();
        for (j, node) in drawing.nodes.iter().enumerate() {
            let at = format!("{base}.nodes[{j}]");
            if !text_valid(&node.id) || ids.insert(&node.id, j).is_some() {
                issues.push(Issue::new(
                    "invalid_node_id",
                    format!("{at}.id"),
                    "Use a unique node ID.",
                ));
            }
            if let Some(step) = &node.step_numeral {
                if !matches!(drawing.kind, Kind::Flowchart)
                    || node.numeral.is_some()
                    || !step.strip_prefix('S').is_some_and(|n| {
                        !n.starts_with('0')
                            && n.parse::<u32>().is_ok()
                            && n.bytes().all(|b| b.is_ascii_digit())
                    })
                    || !steps.insert(step)
                {
                    issues.push(Issue::new("invalid_step_numeral",format!("{at}.step_numeral"),"Use a unique flowchart step numeral like S100, without a part numeral on that node."));
                }
            }
            if let Some(n) = node.numeral {
                if spec.part(n).is_none() || !plan.numerals.contains(&n) || !nums.insert(n) {
                    issues.push(Issue::new(
                        "drawing_numeral_not_defined",
                        format!("{at}.numeral"),
                        "§5.1.3: declare the numeral once in this drawing plan and in 부호의 설명.",
                    ));
                }
                if node
                    .label
                    .as_deref()
                    .is_some_and(|s| Some(s.trim()) != spec.part(n).map(str::trim))
                {
                    issues.push(Issue::new("numeral_part_mismatch",format!("{at}.label"),"A numbered node must use its one glossary name; omit label to insert it automatically."));
                }
            } else if !node.label.as_deref().is_some_and(text_valid) {
                issues.push(Issue::new(
                    "missing_node_label",
                    format!("{at}.label"),
                    "Give an unnumbered node a label.",
                ));
            }
            let label = node.caption(spec);
            if label.chars().count() > 36 || label.contains(['\r', '\n', '\t']) {
                issues.push(Issue::new(
                    "drawing_label_size",
                    format!("{at}.label"),
                    "Keep labels to one line of at most 36 characters (wrapped for printing).",
                ));
            }
        }
        if matches!(drawing.kind, Kind::Flowchart)
            && drawing.nodes.iter().any(|n| n.numeral.is_some())
        {
            warnings.push(Issue::new("flowchart_parts",&base,"This flowchart uses part numerals. Prefer action or decision labels with optional S-prefixed step numerals."));
        }
        if matches!(drawing.kind, Kind::BlockDiagram) && plan.numerals.is_empty() {
            issues.push(Issue::new(
                "drawing_parts_required",
                &base,
                "Use declared part numerals for a block diagram, or choose a method flowchart.",
            ));
        }
        for n in &plan.numerals {
            if !nums.contains(n) {
                issues.push(Issue::new(
                    "numeral_missing_from_drawing",
                    format!("{base}.nodes"),
                    format!("§5.1.3: add the node for declared numeral {n}."),
                ));
            }
        }
        let mut seen = BTreeSet::new();
        let mut incoming_labels = BTreeSet::new();
        let mut side_counts = BTreeMap::new();
        for (j, edge) in drawing.edges.iter().enumerate() {
            let at = format!("{base}.edges[{j}]");
            for (field, id) in [("from", &edge.from), ("to", &edge.to)] {
                if !ids.contains_key(id) {
                    issues.push(Issue::new(
                        "unknown_node",
                        format!("{at}.{field}"),
                        "Choose an existing node ID.",
                    ));
                }
            }
            if edge.from == edge.to || !seen.insert((&edge.from, &edge.to)) {
                issues.push(Issue::new(
                    "invalid_edge",
                    &at,
                    "Edges must be unique and connect distinct nodes.",
                ));
            }
            if edge.label.as_deref().is_some_and(|s| {
                !text_valid(s) || s.chars().count() > 4 || s.contains(['\r', '\n', '\t'])
            }) {
                issues.push(Issue::new(
                    "drawing_edge_label_size",
                    format!("{at}.label"),
                    "Use a short outcome label of at most four characters (e.g. 예, 아니오).",
                ));
            } else if let Some(label) = &edge.label {
                if let Some((&a, &b)) = ids.get(&edge.from).zip(ids.get(&edge.to)) {
                    if b != a + 1 {
                        let count = side_counts.entry(a).or_insert(0);
                        *count += 1;
                        if *count == LABELLED_SIDE_MAX + 1 {
                            issues.push(Issue::new("drawing_side_branches",format!("{base}.nodes[{a}]"),format!("Node '{}' ({}) has more than {LABELLED_SIDE_MAX} labelled side branches; a direct edge to the next node does not count.",edge.from,drawing.nodes[a].caption(spec))));
                        }
                    }
                }
                if !incoming_labels.insert((&edge.to, label.trim())) {
                    issues.push(Issue::new(
                        "duplicate_incoming_label",
                        format!("{at}.label"),
                        "Use distinct labels on arrows entering the same node.",
                    ));
                }
            }
        }
        if matches!(drawing.kind, Kind::Flowchart) {
            for (j, node) in drawing
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| matches!(n.shape, Shape::Decision))
            {
                let exits: Vec<_> = drawing
                    .edges
                    .iter()
                    .filter(|e| e.from == node.id)
                    .map(|e| e.label.as_deref().map(str::trim))
                    .collect();
                if !matches!(exits.as_slice(),[Some(a),Some(b)] if a!=b && !a.is_empty() && !b.is_empty())
                {
                    issues.push(Issue::new(
                        "decision_exits",
                        format!("{base}.nodes[{j}]"),
                        format!("Decision '{}' needs two distinct labelled exits.", node.id),
                    ));
                }
            }
        }
    }
    for plan in &spec.figures {
        if !submitted.contains(&plan.number) {
            issues.push(Issue::new(
                "missing_drawing",
                format!("drawings[도 {}]", plan.number),
                "§5.1.3: the planned drawing and its numerals are missing.",
            ));
        }
    }
    (issues, warnings)
}

impl Abstract {
    pub(super) fn issues(&self, drawings: &[Drawing]) -> (Vec<Issue>, Vec<Issue>) {
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        if !text_valid(&self.summary) {
            text_error(&mut errors, "abstract.summary");
        }
        if !drawings
            .iter()
            .any(|d| d.number == self.representative_figure)
        {
            errors.push(Issue::new(
                "unknown_representative_figure",
                "abstract.representative_figure",
                "§5.1.2: choose one of the saved drawing numbers.",
            ));
        }
        let chars = self.summary.chars().count();
        if chars > 400 {
            warnings.push(Issue::new(
                "abstract_over_400",
                "abstract.summary",
                format!("§5.1.2: 요약 {chars}자. 400자 이내가 권장됩니다."),
            ));
        }
        (errors, warnings)
    }
}

pub(super) fn schema(which: &str) -> Value {
    let string = json!({"type":"string","minLength":1});
    let num = json!({"type":"integer","minimum":1});
    let labels = |max| json!({"type":["string","null"],"minLength":1,"maxLength":max});
    let list = |items| json!({"type":"array","items":items});
    let object = |properties, required| json!({"type":"object","additionalProperties":false,"properties":properties,"required":required});
    match which {
        "spec" => object(
            json!({ "title":string,"title_en":string,"field":string,"background":string,"prior_art":list(string.clone()),"problem":string,"solution":string,"effects":list(object(json!({"claim":num,"limitation":num,"feature":string,"text":string}),json!(["claim","limitation","feature","text"]))),
            "figures":{"type":"array","minItems":1,"items":object(json!({"number":num,"description":string,"numerals":{"type":"array","minItems":0,"maxItems":8,"uniqueItems":true,"items":num}}),json!(["number","description","numerals"]))},
            "detail":list(string.clone()),"numerals":list(object(json!({"number":num,"part":string}),json!(["number","part"]))),
            "claim_terms":list(object(json!({"claim":num,"limitation":num,"terms":list(string.clone()),"paragraphs":list(num.clone())}),json!(["claim","limitation","terms","paragraphs"])))}),
            json!([
                "title",
                "title_en",
                "field",
                "background",
                "prior_art",
                "problem",
                "solution",
                "effects",
                "figures",
                "detail",
                "numerals",
                "claim_terms"
            ]),
        ),
        "drawings" => json!({"type":"array","minItems":1,"items":object(
            json!({"number":num,"kind":{"enum":["block_diagram","flowchart"]},
            "nodes":{"type":"array","minItems":1,"maxItems":8,"items":object(json!({"id":string,"numeral":{"type":["integer","null"],"minimum":1},"step_numeral":{"type":["string","null"],"pattern":"^S[1-9][0-9]*$"},"label":labels(36),"shape":{"enum":["process","decision","terminator"]}}),json!(["id"]))},
            "edges":{"type":"array","minItems":0,"maxItems":12,"items":object(json!({"from":string,"to":string,"label":labels(4)}),json!(["from","to"]))}}),
            json!(["number", "kind", "nodes", "edges"]),
        )}),
        _ => object(
            json!({"summary":string,"representative_figure":num}),
            json!(["summary", "representative_figure"]),
        ),
    }
}
