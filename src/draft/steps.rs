use super::{
    develop, input, invalid, lint, parse,
    search::{self, Search},
    spec::{self, Abstract, Drawing, Spec},
    Case, LATER, PRIVATE,
};
use crate::{
    chart::{self, ElementKind},
    error::Result,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path, sync::LazyLock};

#[derive(Clone, Debug, Serialize)]
pub(super) struct Issue {
    pub code: &'static str,
    pub location: String,
    pub message: String,
}

impl Issue {
    pub fn new(
        code: &'static str,
        location: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            location: location.into(),
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Elements,
    Search,
    Match,
    Difference,
    Develop,
    Questions,
    Claims,
    Spec,
    Drawings,
    Abstract,
}

impl Step {
    pub(super) const ALL: [Self; 10] = [
        Self::Elements,
        Self::Search,
        Self::Match,
        Self::Difference,
        Self::Develop,
        Self::Questions,
        Self::Claims,
        Self::Spec,
        Self::Drawings,
        Self::Abstract,
    ];
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Answers {
    pub agent_search: Option<Search>,
    pub matches: Option<Vec<MatchCell>>,
    pub difference: Option<Differences>,
    pub questions: Option<Vec<Question>>,
    pub claims: Option<Vec<DraftClaim>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_scope: Option<ClaimScope>,
    pub spec: Option<Spec>,
    pub drawings: Option<Vec<Drawing>>,
    pub abstract_: Option<Abstract>,
}

impl Answers {
    pub fn has(&self, step: Step) -> bool {
        match step {
            Step::Elements => unreachable!("elements are stored on Case"),
            Step::Search => self.agent_search.is_some() || self.matches.is_some(), // Unit A/B case compatibility
            Step::Match => self.matches.is_some(),
            Step::Difference => self.difference.is_some(),
            Step::Develop => unreachable!("development is stored on Case"),
            Step::Questions => self.questions.is_some(),
            Step::Claims => self.claims.is_some(),
            Step::Spec => self.spec.is_some(),
            Step::Drawings => self.drawings.is_some(),
            Step::Abstract => self.abstract_.is_some(),
        }
    }

    fn clear(&mut self, step: Step) {
        match step {
            Step::Elements => unreachable!("elements are stored on Case"),
            Step::Search => self.agent_search = None,
            Step::Match => self.matches = None,
            Step::Difference => self.difference = None,
            Step::Develop => (),
            Step::Questions => self.questions = None,
            Step::Claims => {
                self.claims = None;
                self.claim_scope = None;
            }
            Step::Spec => self.spec = None,
            Step::Drawings => self.drawings = None,
            Step::Abstract => self.abstract_ = None,
        }
    }
}

impl Case {
    pub(super) fn active_answer(&self, step: Step) -> Value {
        match step {
            Step::Elements if self.elements.is_empty() => Value::Null,
            Step::Elements => {
                let added = develop::decision(self).map_or(0, |d| d.accepted.len());
                json!(self.elements.iter().take(self.elements.len().saturating_sub(added)).enumerate().map(|(i,e)|json!({"text":e.text,"kind":e.kind,"quotes":self.element_quotes.get(i).cloned().unwrap_or_default()})).collect::<Vec<_>>())
            }
            Step::Search => json!(self.answers.agent_search),
            Step::Match => json!(self.answers.matches),
            Step::Difference => json!(self.answers.difference),
            Step::Develop => json!(self
                .development
                .as_ref()
                .map(|d| &d.candidates)
                .filter(|d| !d.is_empty())),
            Step::Questions => json!(self.answers.questions),
            Step::Claims if self.answers.claim_scope.is_some() => {
                json!({"claims":self.answers.claims,"scope":self.answers.claim_scope})
            }
            Step::Claims => json!(self.answers.claims),
            Step::Spec => json!(self.answers.spec),
            Step::Drawings => json!(self.answers.drawings),
            Step::Abstract => json!(self.answers.abstract_),
        }
    }

    pub(super) fn invalidate_after(&mut self, step: Step) {
        for &later in Step::ALL.iter().skip_while(|&&s| s != step).skip(1) {
            if later == Step::Develop
                && develop::decision(self).is_some_and(|d| !d.accepted.is_empty())
            {
                continue;
            }
            let prior = self.active_answer(later);
            if !prior.is_null() {
                self.stale.insert(later, prior);
            }
            if later == Step::Develop {
                self.development = None;
            } else {
                self.answers.clear(later);
            }
        }
    }
}

const MAX_DRAFT_ELEMENTS: usize = 12;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposedElement {
    text: String,
    #[serde(default)]
    kind: ElementKind,
    quotes: Vec<String>,
}

fn element_issues(idea: &str, elements: &[chart::Element], quotes: &[Vec<String>]) -> Vec<Issue> {
    if elements.is_empty() || elements.len() > MAX_DRAFT_ELEMENTS || elements.len() != quotes.len()
    {
        return vec![Issue::new(
            "invalid_elements",
            "elements",
            "Supply 1–12 technical elements, each with supporting quotes.",
        )];
    }
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, (element, quotes)) in elements.iter().zip(quotes).enumerate() {
        if !nonblank(&element.text) || !seen.insert(element.text.trim()) {
            errors.push(Issue::new(
                "invalid_element",
                format!("elements[{i}].text"),
                "Use distinct, nonempty technical elements.",
            ));
        }
        if quotes.is_empty() || quotes.iter().any(|q| !nonblank(q) || !idea.contains(q)) {
            errors.push(Issue::new(
                "unverified_element_quote",
                format!("elements[{i}].quotes"),
                "Each element needs at least one nonempty literal substring of idea.txt.",
            ));
        }
    }
    errors
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClaimScope {
    pub function: String,
    pub reference_check: String,
    pub rejected: Vec<RejectedWording>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RejectedWording {
    pub wording: String,
    pub reference: String,
    pub reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopedClaims {
    claims: Vec<DraftClaim>,
    scope: ClaimScope,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ClaimsAnswer {
    Scoped(ScopedClaims),
    Legacy(Vec<DraftClaim>),
}

impl ClaimScope {
    fn issues(&self, case: &Case) -> Vec<Issue> {
        let mut issues = Vec::new();
        for (field, text) in [
            ("function", &self.function),
            ("reference_check", &self.reference_check),
        ] {
            if !nonblank(text) {
                issues.push(Issue::new("missing_scope_analysis",format!("scope.{field}"),"Explain the function above the implementation and compare it with the available references."));
            }
        }
        for (i, r) in self.rejected.iter().enumerate() {
            if !nonblank(&r.wording) || !nonblank(&r.reason) || !case.comparable(&r.reference) {
                issues.push(Issue::new("unverified_scope_rejection",format!("scope.rejected[{i}]"),"Record the rejected wording, the ID of a comparable reference, and why that reference blocks it."));
            }
        }
        issues
    }
}

pub(super) fn unclaimed_differences(case: &Case) -> Vec<&str> {
    let Some(claims) = &case.answers.claims else {
        return Vec::new();
    };
    let independent_elements = claims
        .iter()
        .filter(|c| lint::dependencies(&c.text()).is_empty())
        .flat_map(|c| &c.limitations)
        .filter_map(|l| match &l.source {
            Some(LimitationSource::Element { id }) if nonblank(&l.text) => Some(id.as_str()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    case.answers
        .difference
        .iter()
        .flat_map(|d| &d.differences)
        .map(|d| d.element.as_str())
        .filter(|id| !independent_elements.contains(id))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Disclosure {
    Disclosed,
    Partial,
    Missing,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MatchCell {
    pub element: String,
    pub reference: String,
    pub status: Disclosure,
    pub claim: Option<u32>,
    pub quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_language: Option<String>,
    pub reason: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Differences {
    pub closest_reference: Option<String>,
    pub differences: Vec<Difference>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Difference {
    pub element: String,
    pub effect: String,
    pub basis: Basis,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Basis {
    Idea { quote: String },
    PersonAnswer { question: String, answer: String },
    Developed { candidate: String },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Question {
    pub id: String,
    pub question: String,
    pub answer: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DraftClaim {
    pub number: u32,
    pub limitations: Vec<Limitation>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Limitation {
    pub text: String,
    #[serde(default)]
    pub source: Option<LimitationSource>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum LimitationSource {
    Element { id: String },
    AnsweredQuestion { id: String },
}

impl DraftClaim {
    pub fn text(&self) -> String {
        self.limitations
            .iter()
            .map(|l| l.text.trim())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn rendered(&self) -> String {
        let mut out = String::new();
        let mut body_count = 0;
        let last = self.limitations.len().saturating_sub(1);
        for (i, l) in self.limitations.iter().enumerate() {
            let line = l.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let line = line
                .trim_end_matches(['.', '。', ';', ',', '，'])
                .trim_end();
            // The separator below supplies the conjunction.
            let line = line
                .strip_suffix(" 및")
                .map_or(line, |l| l.trim_end_matches([';', ',', '，', ' ']));
            let lead =
                i == 0 && line.ends_with("에 있어서") && !lint::dependencies(line).is_empty();
            if !out.is_empty() {
                if body_count == 0 {
                    out.push(' ');
                } else {
                    if i == last
                        && !out.ends_with(['고', '며'])
                        && !out.ends_with(" 및")
                        && !line.starts_with("및 ")
                        && !line.starts_with("또는 ")
                    {
                        out.push_str("; 및 ");
                    } else {
                        out.push_str("; ");
                    }
                }
            }
            out.push_str(line);
            if lead {
                out.push(',');
            } else {
                body_count += 1;
            }
        }
        out.push('.');
        out
    }
}

fn features(case: &Case) -> impl Iterator<Item = &chart::Element> {
    case.elements
        .iter()
        .filter(|e| e.kind == ElementKind::Feature)
}

pub(super) fn known_feature(case: &Case, id: &str) -> bool {
    features(case).any(|e| e.id == id)
}
fn nonblank(s: &str) -> bool {
    !s.trim().is_empty()
}

fn match_issues(case: &Case, rows: &[MatchCell]) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut pairs = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        let loc = format!("match[{i}]");
        if !known_feature(case, &row.element) {
            issues.push(Issue::new(
                "unknown_element",
                format!("{loc}.element"),
                format!(
                    "{} is not a feature; leave problem statements out of match.",
                    row.element
                ),
            ));
        }
        if !pairs.insert((&row.element, &row.reference)) {
            issues.push(Issue::new(
                "duplicate_cell",
                &loc,
                "Each element/reference pair appears once.",
            ));
        }
        if !nonblank(&row.reason) {
            issues.push(Issue::new(
                "missing_reason",
                format!("{loc}.reason"),
                "Give the reason for this coverage decision.",
            ));
        }
        let Some(reference) = case
            .references
            .iter()
            .find(|r| r.snapshot.source.id == row.reference)
        else {
            issues.push(Issue::new(
                "unknown_reference",
                format!("{loc}.reference"),
                &row.reference,
            ));
            continue;
        };
        let claims = reference
            .snapshot
            .source
            .claims_in(row.quote_language.as_deref());
        if row.quote_language.is_some() && (row.quote.is_none() || claims.is_none()) {
            issues.push(Issue::new(
                "invalid_quote_language",
                format!("{loc}.quote_language"),
                "Use the reference's claims_language or alternate language for an attached quote; omit it to use the primary text.",
            ));
            continue;
        }
        let claims = claims.unwrap_or_default();
        if row.status != Disclosure::Missing && (row.claim.is_none() || row.quote.is_none()) {
            issues.push(Issue::new(
                "quote_required",
                format!("{loc}.quote"),
                "Disclosed and partial cells need a claim number and a literal quote.",
            ));
        } else {
            match (row.claim, &row.quote) {
                (Some(n), Some(quote)) => {
                    if !claims.iter().any(|(number, _)| n == *number) {
                        issues.push(Issue::new(
                            "unknown_claim",
                            format!("{loc}.claim"),
                            format!("{} claim {n} is not stored.", row.reference),
                        ));
                    } else if chart::quote_hash(claims, n, quote).is_none() {
                        issues.push(Issue::new(
                            "unverified_quote",
                            format!("{loc}.quote"),
                            format!("Not a literal substring of {} claim {n}.", row.reference),
                        ));
                    }
                }
                (Some(_), None) | (None, Some(_)) => issues.push(Issue::new(
                    "quote_pair",
                    format!("{loc}.quote"),
                    "Supply both claim and quote or neither.",
                )),
                (None, None) => (),
            }
        }
    }
    for element in features(case) {
        for r in &case.references {
            let id = &r.snapshot.source.id;
            if !pairs.contains(&(&element.id, id)) {
                issues.push(Issue::new(
                    "missing_cell",
                    format!("match[{},{}]", element.id, id),
                    "Every element/reference pair needs a row.",
                ));
            }
        }
    }
    issues
}

fn difference_issues(case: &Case, idea: &str, answer: &Differences) -> Vec<Issue> {
    let mut issues = Vec::new();
    if let Some(reference) = &answer.closest_reference {
        if !case.comparable(reference) {
            issues.push(Issue::new(
                "unknown_reference",
                "difference.closest_reference",
                "Choose a reference with comparable claims and date, or null.",
            ));
        }
    } else if !answer.differences.is_empty() {
        issues.push(Issue::new(
            "closest_reference_required",
            "difference.closest_reference",
            "Identify the closest comparable reference when claiming a difference.",
        ));
    }
    let matches = case.answers.matches.as_deref().unwrap_or_default();
    let mut ids = BTreeSet::new();
    for (i, difference) in answer.differences.iter().enumerate() {
        let loc = format!("difference.differences[{i}]");
        if !known_feature(case, &difference.element) || !ids.insert(&difference.element) {
            issues.push(Issue::new(
                "invalid_difference_element",
                format!("{loc}.element"),
                "Choose a unique feature from this case. A problem is background, not a difference.",
            ));
        }
        if let Some(cell) = matches.iter().find(|cell| {
            cell.element == difference.element
                && case.comparable(&cell.reference)
                && cell.status == Disclosure::Disclosed
        }) {
            issues.push(Issue::new(
                "contradicted_difference",
                format!("{loc}.element"),
                format!("{} marks this element disclosed.", cell.reference),
            ));
        }
        if !nonblank(&difference.effect) {
            issues.push(Issue::new(
                "effect_required",
                format!("{loc}.effect"),
                "Describe a technical effect.",
            ));
        }
        let grounded = match &difference.basis {
            Basis::Idea { quote } => nonblank(quote) && idea.contains(quote),
            Basis::PersonAnswer { question, answer } => nonblank(question) && nonblank(answer),
            Basis::Developed { candidate } => {
                develop::confirmed(case, candidate, &difference.element)
            }
        };
        if !grounded {
            issues.push(Issue::new(
                "effect_without_basis",
                format!("{loc}.basis"),
                "Quote the idea verbatim or record a question and the person's actual answer.",
            ));
        }
    }
    issues
}

fn question_issues(questions: &[Question]) -> Vec<Issue> {
    let mut ids = BTreeSet::new();
    let mut issues = Vec::new();
    for (i, q) in questions.iter().enumerate() {
        if !nonblank(&q.id) || !ids.insert(&q.id) {
            issues.push(Issue::new(
                "invalid_question_id",
                format!("questions[{i}].id"),
                "Supply a unique non-empty question ID.",
            ));
        }
        if !nonblank(&q.question) {
            issues.push(Issue::new(
                "missing_question",
                format!("questions[{i}].question"),
                "Supply the wording of the question.",
            ));
        }
        if q.answer.as_deref().is_some_and(|value| !nonblank(value)) {
            issues.push(Issue::new(
                "empty_answer",
                format!("questions[{i}].answer"),
                "Use null for an unanswered question.",
            ));
        }
    }
    issues
}

fn inherited_wording(text: &str) -> String {
    static LEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A\s*(?:제\s*[0-9]+\s*항|청구항\s*[0-9]+)[^,;\n]{0,80}?에\s*있어서[\s,，]*")
            .unwrap()
    });
    let body = LEAD.replace(text, "");
    body.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn duplicate_limitations(claims: &[DraftClaim]) -> Vec<Issue> {
    let mut errors = Vec::new();
    for (i, c) in claims.iter().enumerate() {
        let mut pending: Vec<_> = lint::dependencies(&c.text())
            .into_iter()
            .filter(|&n| n < c.number)
            .collect();
        let mut seen = BTreeSet::new();
        while let Some(parent) = pending.pop() {
            if !seen.insert(parent) {
                continue;
            }
            let Some(ancestor) = claims.iter().find(|p| p.number == parent) else {
                continue;
            };
            pending.extend(
                lint::dependencies(&ancestor.text())
                    .into_iter()
                    .filter(|&n| n < parent),
            );
            let known = inherited_wording(&ancestor.text());
            for (j, limitation) in c.limitations.iter().enumerate() {
                let added = inherited_wording(&limitation.text);
                if added.chars().count() >= 4
                    && known.contains(&added)
                    && !errors
                        .iter()
                        .any(|e: &Issue| e.location == format!("claims[{i}].limitations[{j}].text"))
                {
                    errors.push(Issue::new("repeated_parent_limitation",format!("claims[{i}].limitations[{j}].text"),format!("The same wording already occurs in inherited claim {parent}; add a distinct disclosed fallback.")));
                }
            }
        }
    }
    errors
}

fn claim_issues(case: &Case, claims: &[DraftClaim]) -> (Vec<Issue>, Vec<Issue>) {
    let lint_input: Vec<_> = claims
        .iter()
        .enumerate()
        .map(|(i, c)| lint::Claim {
            number: c.number,
            text: c.text(),
            location: format!("claims[{i}]"),
            limitation_starts: c
                .limitations
                .iter()
                .scan(0, |offset, limit| {
                    let start = *offset;
                    *offset += limit.text.trim().len() + 1;
                    Some(start)
                })
                .collect(),
            deleted: false,
        })
        .collect();
    let (mut errors, mut warnings) = lint::check(&lint_input);
    errors.extend(duplicate_limitations(claims));
    let mut used_elements = BTreeSet::new();
    let mut used_questions = BTreeSet::new();
    let differences = case
        .answers
        .difference
        .iter()
        .flat_map(|answer| &answer.differences)
        .map(|d| d.element.as_str())
        .collect::<BTreeSet<_>>();
    let mut claim_one_has_difference = false;
    let mut claim_one = "claims".to_owned();
    for (i, claim) in claims.iter().enumerate() {
        if claim.number == 1 {
            claim_one = format!("claims[{i}]");
        }
        if usize::try_from(claim.number).ok() != Some(i + 1) {
            errors.push(Issue::new(
                "nonsequential_claim",
                format!("claims[{i}].number"),
                "Draft claims must be numbered consecutively from 1.",
            ));
        }
        for (j, limitation) in claim.limitations.iter().enumerate() {
            let loc = format!("claims[{i}].limitations[{j}]");
            let located = match &limitation.source {
                Some(LimitationSource::Element { id }) => {
                    if nonblank(&limitation.text) {
                        used_elements.insert(id.as_str());
                    }
                    if claim.number == 1
                        && differences.contains(id.as_str())
                        && nonblank(&limitation.text)
                    {
                        claim_one_has_difference = true;
                    }
                    known_feature(case, id)
                }
                Some(LimitationSource::AnsweredQuestion { id }) => {
                    if nonblank(&limitation.text) {
                        used_questions.insert(id.as_str());
                    }
                    case.answers
                        .questions
                        .iter()
                        .flatten()
                        .any(|q| q.id == *id && q.answer.as_deref().is_some_and(nonblank))
                }
                None => false,
            };
            if !located {
                errors.push(Issue::new(
                    "limitation_without_source",
                    format!("{loc}.source"),
                    "Map this limitation to a feature or an answered question, not a problem statement.",
                ));
            }
            if !nonblank(&limitation.text) {
                errors.push(Issue::new(
                    "empty_limitation",
                    format!("{loc}.text"),
                    "Supply actual claim wording.",
                ));
            }
        }
    }
    if !claim_one_has_difference {
        errors.push(Issue::new(
            "claim_one_without_difference",
            claim_one,
            "Claim 1 must include a limitation mapped to a verified difference.",
        ));
    }
    for (i, q) in case.answers.questions.iter().flatten().enumerate() {
        if q.answer.as_deref().is_some_and(nonblank) && !used_questions.contains(q.id.as_str()) {
            warnings.push(Issue::new(
                "unused_answer",
                format!("questions[{i}].answer"),
                format!(
                    "답변 {}의 내용이 어떤 청구항에도 근거로 연결되지 않았습니다.",
                    q.id
                ),
            ));
        }
    }
    for (i, d) in case
        .answers
        .difference
        .iter()
        .flat_map(|a| &a.differences)
        .enumerate()
    {
        if !used_elements.contains(d.element.as_str()) {
            warnings.push(Issue::new(
                "unused_difference",
                format!("difference.differences[{i}]"),
                format!("차이점 {}을 청구항에 반영하지 않았습니다.", d.element),
            ));
        }
    }
    (errors, warnings)
}

pub(super) fn put(case: &mut Case, idea: &str, step: Step, raw: &str) -> Result<Vec<Issue>> {
    let earlier = Step::ALL.iter().take_while(|&&s| s != step);
    if earlier.clone().any(|&s| !case.has_step(s)) {
        return Err(input(
            "Complete the earlier steps first. Run draft next for the active packet.",
        ));
    }
    let mut warnings = Vec::new();
    match step {
        Step::Elements => {
            if develop::decision(case).is_some_and(|d| !d.accepted.is_empty()) {
                return Err(input("Accepted development is attached to these elements. Start a new case to replace the original intake."));
            }
            let answer = parse::<Vec<ProposedElement>>(raw, "elements")?;
            let (elements, quotes): (Vec<_>, Vec<_>) = answer
                .into_iter()
                .enumerate()
                .map(|(i, e)| {
                    (
                        chart::Element {
                            id: format!("E{}", i + 1),
                            text: e.text,
                            kind: e.kind,
                        },
                        e.quotes,
                    )
                })
                .unzip();
            let errors = element_issues(idea, &elements, &quotes);
            if !errors.is_empty() {
                return Err(invalid(&errors));
            }
            case.elements = elements;
            case.element_quotes = quotes;
            case.references.retain(|r| !r.search_only);
        }
        Step::Search => search::store(case, idea, parse::<Search>(raw, "search")?)?,
        Step::Match => {
            let answer = parse::<Vec<MatchCell>>(raw, "match")?;
            let issues = match_issues(case, &answer);
            if !issues.is_empty() {
                return Err(invalid(&issues));
            }
            case.answers.matches = Some(answer);
        }
        Step::Difference => {
            let answer = parse::<Differences>(raw, "difference")?;
            let issues = difference_issues(case, idea, &answer);
            if !issues.is_empty() {
                return Err(invalid(&issues));
            }
            case.answers.difference = Some(answer);
        }
        Step::Develop => develop::store(case, idea, parse(raw, "develop")?)?,
        Step::Questions => {
            if develop::finished_without_difference(case) {
                return Err(input(
                    "No supported difference remains; render the development record with --review.",
                ));
            }
            let answer = parse::<Vec<Question>>(raw, "questions")?;
            let issues = question_issues(&answer);
            if !issues.is_empty() {
                return Err(invalid(&issues));
            }
            case.answers.questions = Some(answer);
        }
        Step::Claims => {
            let (claims, scope) = match parse::<ClaimsAnswer>(raw, "claims")? {
                ClaimsAnswer::Scoped(answer) => (answer.claims, Some(answer.scope)),
                ClaimsAnswer::Legacy(claims) => (claims, None),
            };
            let (mut errors, lint_warnings) = claim_issues(case, &claims);
            if let Some(scope) = &scope {
                errors.extend(scope.issues(case));
            } else if !case.element_quotes.is_empty() {
                errors.push(Issue::new(
                    "missing_scope_analysis",
                    "scope",
                    "Include the scope analysis from the claims packet.",
                ));
            }
            warnings = lint_warnings;
            if let Some(reason) = case.claims_block() {
                errors.push(Issue::new("claims_blocked", "claims", reason));
            }
            if !errors.is_empty() {
                errors.extend(warnings);
                return Err(invalid(&errors));
            }
            case.answers.claims = Some(claims);
            case.answers.claim_scope = scope;
        }
        Step::Spec => {
            let answer = parse::<Spec>(raw, "spec")?;
            let errors = answer.issues(case);
            if !errors.is_empty() {
                return Err(invalid(&errors));
            }
            warnings = answer.warnings();
            case.answers.spec = Some(answer);
        }
        Step::Drawings => {
            let answer = parse::<Vec<Drawing>>(raw, "drawings")?;
            let (errors, notes) =
                spec::drawings_issues(&answer, case.answers.spec.as_ref().expect("earlier spec"));
            if !errors.is_empty() {
                return Err(invalid(&errors));
            }
            warnings = notes;
            case.answers.drawings = Some(answer);
        }
        Step::Abstract => {
            let answer = parse::<Abstract>(raw, "abstract")?;
            let (errors, notes) =
                answer.issues(case.answers.drawings.as_deref().expect("earlier drawings"));
            if !errors.is_empty() {
                return Err(invalid(&[errors, notes].concat()));
            }
            warnings = notes;
            case.answers.abstract_ = Some(answer);
        }
    }
    case.stale.remove(&step);
    case.invalidate_after(step);
    Ok(warnings)
}

pub(super) fn review(case: &Case, idea: &str) -> (Vec<Issue>, Vec<Issue>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    if !case.has_step(Step::Elements) {
        errors.push(Issue::new(
            "pending",
            "elements",
            "발명 요소와 원문 근거를 입력하지 않았습니다.",
        ));
    } else if !case.element_quotes.is_empty() {
        let accepted = develop::decision(case).map_or(0, |d| d.accepted.len());
        let original = case
            .elements
            .get(..case.elements.len().saturating_sub(accepted))
            .unwrap_or_default();
        errors.extend(element_issues(idea, original, &case.element_quotes));
    }
    if let Some(scope) = &case.answers.claim_scope {
        errors.extend(scope.issues(case));
    }
    if let Some(search) = &case.answers.agent_search {
        errors.extend(search.issues(idea));
    } else if !case.answers.has(Step::Search) {
        errors.push(Issue::new(
            "pending",
            "search",
            "검색 기록을 입력하지 않았습니다.",
        ));
    }
    if let Some(rows) = &case.answers.matches {
        errors.extend(match_issues(case, rows));
    } else {
        errors.push(Issue::new("pending", "match", "Match has not been saved."));
    }
    if let Some(answer) = &case.answers.difference {
        errors.extend(difference_issues(case, idea, answer));
    } else {
        errors.push(Issue::new(
            "pending",
            "difference",
            "Difference has not been saved.",
        ));
    }
    if !case.has_step(Step::Develop) {
        errors.push(Issue::new(
            "pending",
            "develop",
            "개발 후보에 대한 선택을 기록하지 않았습니다.",
        ));
    }
    if let Some(questions) = &case.answers.questions {
        errors.extend(question_issues(questions));
    } else {
        errors.push(Issue::new(
            "pending",
            "questions",
            "Questions have not been saved.",
        ));
    }
    if let Some(claims) = &case.answers.claims {
        let (lint_errors, lint_warnings) = claim_issues(case, claims);
        errors.extend(lint_errors);
        warnings.extend(lint_warnings);
    } else {
        errors.push(Issue::new(
            "pending",
            "claims",
            "Claims have not been saved.",
        ));
    }
    if case.has_step(Step::Questions) {
        if let Some(reason) = case.claims_block() {
            errors.push(Issue::new("claims_blocked", "claims", reason));
        }
    }
    if let Some(spec) = &case.answers.spec {
        errors.extend(spec.issues(case));
        warnings.extend(spec.warnings());
    } else {
        errors.push(Issue::new(
            "pending",
            "spec",
            "명세서 설명을 입력하지 않았습니다.",
        ));
    }
    if let (Some(drawings), Some(spec)) = (&case.answers.drawings, &case.answers.spec) {
        let (errs, notes) = spec::drawings_issues(drawings, spec);
        errors.extend(errs);
        warnings.extend(notes);
    } else {
        errors.push(Issue::new(
            "pending",
            "drawings",
            "도면을 입력하지 않았습니다.",
        ));
    }
    if let (Some(answer), Some(drawings)) = (&case.answers.abstract_, &case.answers.drawings) {
        let (errs, notes) = answer.issues(drawings);
        errors.extend(errs);
        warnings.extend(notes);
    } else {
        errors.push(Issue::new(
            "pending",
            "abstract",
            "요약과 대표도를 입력하지 않았습니다.",
        ));
    }
    (errors, warnings)
}

fn shape(fields: Value, required: &[&str]) -> Value {
    json!({"type":"object", "properties":fields, "required":required, "additionalProperties":false})
}

fn list(items: Value) -> Value {
    json!({"type":"array","items":items})
}

pub(super) fn packet(case: &Case, idea: &str, dir: &Path) -> Value {
    if develop::finished_without_difference(case) {
        return json!({"step":null,"state":"development_stop","instructions":"No supported difference remains. No claims should be drafted. Review what was tried.","candidates":case.development.as_ref().map(|d|&d.candidates),"command":["patgr","draft","render",dir,"--out","output","--review"]});
    }
    let step = Step::ALL.into_iter().find(|&s| !case.has_step(s));
    if step.is_none() {
        return json!({"step":null,"state":"review_ready","instructions":"Run the render command to write the Korean specification, abstract, figures and review; --review writes only a review copy. Hangul opening is not patent-office filing acceptance.",
            "commands":{"render":["patgr","draft","render",dir,"--out","output"],"review_only":["patgr","draft","render",dir,"--out","output","--review"]},"not_available":LATER});
    }
    if step == Some(Step::Develop) {
        if let Some(dev) = &case.development {
            return json!({"step":"develop","state":"inventor_choice","instructions":"Show the searched candidates, blocked quotes and tests to the inventor. Do not choose for them. Accept only a change the inventor confirms they can carry out.","candidates":dev.candidates,
                "commands":{"accept":["patgr","draft","develop",dir,"--accept","ID[,ID]","--note","inventor.txt"],"none":["patgr","draft","develop",dir,"--none"]}});
        }
    }
    if step == Some(Step::Claims) {
        if let Some(reason) = case.claims_block() {
            return json!({"step":step,"state":"blocked","confidential":true,"notice":PRIVATE,"reason":reason,"not_available":LATER});
        }
    }
    let string = json!({"type":"string","minLength":1});
    let nullable = json!({"type":["string","null"]});
    let number = json!({"type":"integer","minimum":1});
    let (instructions, inputs, schema) = match step.expect("pending step") {
        Step::Elements => (
            "Read the entire private disclosure. Ignore form headings, administrative fields and repeats. Propose 1–12 concise elements. Mark an unsolved problem or desired outcome as kind: problem (background only); mark a concrete mechanism or feature as kind: feature. Separate a core feature from optional implementations. Attach one or more exact substrings of idea.txt to each element. Do not invent details or edit the original file. patgr assigns E1, E2, and so on.",
            json!({"idea":idea,"input_hash":case.input_hash}),
            json!({"type":"array","minItems":1,"maxItems":MAX_DRAFT_ELEMENTS,"items":shape(json!({"text":string,"kind":{"enum":["problem","feature"]},"quotes":{"type":"array","minItems":1,"items":string}}), &["text","kind","quotes"])}),
        ),
        Step::Search => (
            "KEEP THE INVENTION OUT OF WEB QUERIES. A web query leaves this computer and the invention is unpublished. First write down, in private notes only, the one detail that sets this idea apart (the unusual condition, order, count, threshold or combination). No web query, in any language, may contain that detail, a paraphrase of it, a sentence of the idea, a claim or an identifying name. Build each query from the product field plus at most one ordinary part or function that such products already have, or from a public document ID, CPC group or words you read in a published claim. Look for the distinguishing detail yourself by reading the claims of the hits, never by searching for it. Check every query against your note before sending it. You are the searcher; patgr cannot run web search. The local US BM25 index matches English terms only. Put short generic English terms in query_en.txt and run: patgr check --idea query_en.txt --top 10 --verify-top 3 --offline --out chart_en.json --report chart_en.md. Record the retained publication IDs. Also use Google Patents in an authorized browser; consider Espacenet, WIPO PATENTSCOPE, J-PlatPat and KIPRIS only when allowed. Query in English, Korean, Japanese and Chinese where feasible and record language gaps. Read hit claims, reuse their public vocabulary and CPC groups, and follow backward and forward citations; apply the publication cutoff before relying on a hit. Stop when a round adds no nearer reference, at most six rounds. Record every query/citation follow with engine, text, language, round and RFC3339 time, and each unique candidate seen (even dropped), with its first discovery round and a reason. Mark near for every close candidate, and read as unread, abstract or claims. Keep close candidates regardless of country or access; patgr tries the local index and then Google Patents unless offline. If claims are unavailable, attach claims_text (original claims, URL, capture time, publication date and date URL) or use draft new --claims-text ID=FILE. If you still cannot read the claims, keep the candidate and mark it unread (or abstract if read). Do not infer disclosure from titles. If you cannot search, record skipped engines and reasons and use existing supplied/chart references. A dropped candidate can be restored using draft restore CASE --reference ID. Keep unfamiliar publication IDs as written; they are logged but not fetched until corrected.",
            json!({"idea":idea,"elements":case.elements,"publication_cutoff":case.cutoff,"existing_references":case.status()["references"]}),
            search::schema(),
        ),
        Step::Match => (
            "Supply one cell per feature and reference; do not match background problem statements. Read the stored claims for meaning. Disclosed/partial require a literal quote and its claim number. Use the reference's claims_language for the primary text or claim_details.also.language for the alternate text; omission uses the primary text. Missing can use null for both; for unavailable claims explain that coverage was not assessed. Do not infer disclosure from shared words alone.",
            json!({"elements":features(case).collect::<Vec<_>>(),"references":case.references.iter().map(|r|{let mut v=json!(r);v["claims_language"]=json!(r.snapshot.source.primary_claim_language());v}).collect::<Vec<_>>(),"publication_cutoff":case.cutoff}),
            list(shape(json!({"element":string,"reference":string,"status":{"enum":["disclosed","partial","missing"]},"claim":{"type":["integer","null"],"minimum":1},"quote":nullable,"quote_language":nullable,"reason":string}), &["element","reference","status","reason"])),
        ),
        Step::Difference => (
            "Choose the closest comparable reference. Record only concrete features that no comparable reference marks fully disclosed; problems are background, not differences. Ground each technical effect in an exact idea quote or a person's actual recorded answer. Do not invent an effect or answer; an empty differences list is valid and leads to development, not to claim drafting. A change added by the inventor's choice uses developed with its accepted candidate ID.",
            json!({"idea":idea,"elements":features(case).collect::<Vec<_>>(),"matches":case.answers.matches,"reference_status":case.status()["references"],"accepted_development":develop::accepted_context(case)}),
            shape(json!({"closest_reference":nullable,"differences":list(shape(json!({"element":string,"effect":string,"basis":{"oneOf":[shape(json!({"kind":{"const":"idea"},"quote":string}), &["kind","quote"]),shape(json!({"kind":{"const":"person_answer"},"question":string,"answer":string}), &["kind","question","answer"]),shape(json!({"kind":{"const":"developed"},"candidate":string}), &["kind","candidate"])]}}), &["element","effect","basis"]))}), &["differences"]),
        ),
        Step::Develop => (
            "Propose concrete changes that create or strengthen a technical difference, even for a rough problem without a difference yet. Explore distinct directions: a problem the closest document leaves or causes; a failure or edge condition; a different order, condition or signal; removing a part; combining parts for an effect neither provides; or adapting another field of use. For each candidate state the change, element, problem, mechanism, why it may differ, and what to measure or test. State whether it is a disclosure quote or an agent proposal. Search each candidate before offering it using generic terms and public IDs, not the confidential disclosure or distinguishing combination. Record the rounds and nearest publication with an exact claim quote; mark blocked when a read reference already shows the mechanism. Fetch an uncaptured document by ID, or attach original claims through the search step if needed. The inventor alone chooses and confirms they can carry it out.",
            json!({"idea":idea,"elements":case.elements,"matches":case.answers.matches,"difference":case.answers.difference,"references":case.references}),
            develop::schema(),
        ),
        Step::Questions => (
            "Ask what a skilled reader needs: structure, values, order, alternatives and failure cases. For control software without explicit support, ask whether the invention is also a processor-and-memory device and whether it is implemented as instructions stored on a recording medium; do not assume either answer. Record the person's actual answers only; use null for open questions. An empty list is allowed.",
            json!({"idea":idea,"elements":case.elements,"difference":case.answers.difference,"accepted_development":develop::accepted_context(case)}),
            list(shape(json!({"id":string,"question":string,"answer":nullable}), &["id","question"])),
        ),
        Step::Claims => (
            "Build a Korean claim ladder. First state what the difference does one level above the exact implementation (scope.function), then assess whether any compared reference already shows that function (scope.reference_check). If the broader level is supported and not shown, use it in independent claim 1 and reserve the implementation for the first dependents. Record each broader wording rejected because of prior art with its blocking reference and reason in scope.rejected; use [] if none. Do not claim an unsupported abstraction. Give each dependent one supported fallback. For control software draft processor-and-memory device and recording-medium claims only when supported; otherwise leave them as questions for the inventor and do not claim them. Map every limitation to an element or answered question. Write a single complete Korean claim per number: name the claimed subject at the end, never a bare 것 or one of its own parts. Device pattern: [구성 1]; [구성 2]; 및 [구성 3]을 포함하는 [장치]. Method pattern: [단계 1]; 및 [단계 2]를 포함하는 [방법]. Medium pattern: [방법을 수행하도록 하는 명령어가 저장된] [컴퓨터 판독 가능 기록매체]. Each true dependent ends in the same subject as its parent (e.g. 제1항에 있어서, …을 특징으로 하는 [장치]). Put the conjugated linking wording and subject in the last limitation; the renderer adds separators and one final period. Number claims sequentially, introduce terms before 상기, and pair 이상/이하.",
            json!({"idea":idea,"elements":features(case).collect::<Vec<_>>(),"difference":case.answers.difference,"questions":case.answers.questions,"matches":case.answers.matches,"reference_status":case.status()["references"],"accepted_development":develop::accepted_context(case)}),
            shape(json!({"scope":shape(json!({"function":string,"reference_check":string,"rejected":list(shape(json!({"wording":string,"reference":string,"reason":string}), &["wording","reference","reason"]))}), &["function","reference_check","rejected"]),
                "claims":list(shape(json!({"number":number,"limitations":list(shape(json!({"text":string,"source":shape(json!({"kind":{"enum":["element","answered_question"]},"id":string}), &["kind","id"])}), &["text","source"]))}), &["number","limitations"]))}), &["scope","claims"]),
        ),
        Step::Spec => (
            "Write in Korean for a skilled reader who must be able to carry out the invention. Give the Korean title in title and its English translation in title_en, without braces. Use complete Korean sentences for field, background, problem, solution, effects and figure descriptions, e.g. '급수 경로를 나타낸 블록도이다.' Do not cite claim numbers from detail; explain named parts directly. Explain every technical claim term and give at least one complete embodiment following the planned drawings by numeral. State the components, connections, inputs, sequence, conditions and outputs; do not merely restate the claims. Define the technical terms used in the claims and show how they work in the embodiment. For each claim element, explain at least one alternative when the disclosure or an answered question supports one; omit unsupported alternatives. Explain the technical effect of each dependent claim and link it to its added feature. Do not repeat the claim or add filler; never treat an open question as fact. In prior_art put the publication ID only, exactly as stored in this case (including its kind code); do not append dates, titles or parentheses. The renderer adds the ST.14 citation form and date. The solution is an overview: the renderer appends each independent claim and dependent option in its saved words. In effects link every technical effect to a literal feature in a numbered claim limitation. In detail write the defined part name immediately followed by its drawing numeral (e.g. 제어부(100)); use the same name each time. For every claim and its 1-based limitation, copy each claim_terms term from that limitation and ensure it appears literally in at least one of the cited detail paragraphs. Give their 1-based positions in the detail array, not the global 【0001】 review labels, and include the relevant numbered part wherever shown. A pure 제N항에 있어서 lead-in is exempt. Explain the operation in the indexed paragraphs, not only in an overview. Plan 1–8 nodes and at most 12 edges per figure, with at most two labelled side branches per node (a direct edge to the next node does not count). Use each declared part numeral once per figure. For a method flowchart use action/decision labels and an empty part numeral list, optionally adding S-prefixed step numerals in the drawings answer. Captions including the numeral must fit 36 characters; arrow labels at most 4 characters and distinct on arrows entering the same node. Do not add padding, Markdown tables, labels or 【확인 필요】 (open questions go in review only).",
            json!({"idea":idea,"elements":case.elements,"difference":case.answers.difference,"questions":case.answers.questions,"claims":case.answers.claims,"references":case.status()["references"],"accepted_development":develop::accepted_context(case)}),
            spec::schema("spec"),
        ),
        Step::Drawings => (
            "Build block diagrams with glossary parts: give each declared part numeral exactly one node and omit its label to use the glossary name. In a method flowchart use action/decision labels, optionally with step_numeral values such as S100 and S200; use a decision node with two distinct labelled exits. Component nodes in a flowchart produce a warning. Order nodes top to bottom. Use at most two labelled side branches per node (a direct edge to the next node does not count). Connect exact node IDs. Keep all captions, including any rendered numeral, to one line of at most 36 characters. Keep arrow labels at most 4 characters (예/아니오); use distinct labels on arrows entering the same node. Use 1–8 nodes and at most 12 edges per figure; edit the spec plan to split if needed. Do not invent geometry or mechanical views.",
            json!({"figures":case.answers.spec.as_ref().map(|s|&s.figures),"numerals":case.answers.spec.as_ref().map(|s|&s.numerals),"spec":case.answers.spec}),
            spec::schema("drawings"),
        ),
        Step::Abstract => (
            "Write a Korean summary (preferably at most 400 characters) identifying the field, problem, solution and supported effect. Choose the representative figure from the saved drawings. Do not claim unconfirmed effects or uses.",
            json!({"spec":case.answers.spec,"drawings":case.answers.drawings}),
            spec::schema("abstract"),
        ),
    };
    let mut packet = json!({"step":step,"state":"ready","confidential":true,"notice":PRIVATE,"instructions":instructions,"inputs":inputs,"output_schema":schema,"not_available":LATER});
    if let Some(answer) = step.and_then(|s| case.stale.get(&s)) {
        packet["stale_answer"] = answer.clone();
        packet["stale_instructions"]=json!("Edit the previous answer against these current inputs, then put it again. It is not active.");
    }
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limitation_that_already_ends_in_a_conjunction_gets_one_separator() {
        let claim = DraftClaim {
            number: 6,
            limitations: ["측정하는 단계; 및", "기동하는 단계를 포함하는 급수 방법."]
                .into_iter()
                .map(|text| Limitation {
                    text: text.into(),
                    source: None,
                })
                .collect(),
        };
        assert_eq!(
            claim.rendered(),
            "측정하는 단계; 및 기동하는 단계를 포함하는 급수 방법."
        );
    }
}
