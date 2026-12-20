//! Local Korean draft packets. Only explicitly supplied publication IDs may be fetched.
mod develop;
mod drawing;
mod hwpx;
mod lint;
mod review;
mod search;
mod spec;
mod steps;
mod transcript;

use crate::{
    chart::{self, Element, Reference},
    check,
    error::{Error, Result},
    id::PatentId,
};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use steps::{Answers, Issue, Step};

const SCHEMA: &str = "patgr-case/1";
const PRIVATE: &str = "Confidential unpublished invention. Keep this packet and its answers private; do not publish it or send it to another provider.";
const LATER: &[&str] = &["명세서작성기/HLZ 검증"];

fn xml(s: &str) -> String {
    s.chars().filter(|&c| matches!(c,'\t'|'\r'|'\n'|'\u{20}'..='\u{D7FF}'|'\u{E000}'..='\u{FFFD}'|'\u{10000}'..='\u{10FFFF}'))
        .collect::<String>().replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('"',"&quot;")
}

#[derive(Subcommand)]
pub enum Action {
    /// Set up a local case; without a chart no idea search is run
    New {
        #[arg(long, value_name = "FILE")]
        idea: PathBuf,
        #[arg(long, value_name = "FILE")]
        chart: Option<PathBuf>,
        #[arg(long = "reference", value_name = "ID")]
        references: Vec<String>,
        /// Use a provenance-bearing claims JSON file if patgr cannot fetch this publication (repeatable)
        #[arg(long, value_name = "ID=FILE")]
        claims_text: Vec<String>,
        /// Publication cutoff for references (defaults to the chart cutoff, if present)
        #[arg(long, value_name = "YYYY-MM-DD")]
        date: Option<String>,
        /// Read supplied references only from the local claims index
        #[arg(long)]
        offline: bool,
        #[arg(long, value_name = "CASE")]
        dir: PathBuf,
    },
    /// Show step state, reference gaps, and unanswered questions
    Status { case: PathBuf },
    /// Print the next packet (JSON)
    Next { case: PathBuf },
    /// Show the active answer or the retained stale answer for one step
    Show {
        case: PathBuf,
        #[arg(long, value_enum)]
        step: Step,
    },
    /// Validate and replace one answer, marking later answers stale
    Put {
        case: PathBuf,
        #[arg(long, value_enum)]
        step: Step,
        #[arg(long, value_name = "FILE")]
        file: PathBuf,
    },
    /// Human choice of searched development candidates (returns to match if accepted)
    Develop {
        case: PathBuf,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "ID[,ID]",
            conflicts_with = "none"
        )]
        accept: Vec<String>,
        #[arg(long)]
        none: bool,
        /// Inventor's own words confirming they can carry out the accepted change
        #[arg(long, value_name = "FILE")]
        note: Option<PathBuf>,
    },
    /// Restore a dropped search result and invalidate the downstream answers
    Restore {
        case: PathBuf,
        #[arg(long, value_name = "ID")]
        reference: String,
    },
    /// Render 명세서.hwpx, 명세서.md, drawings and 검토.md (or 검토용.md only with --review)
    Render {
        case: PathBuf,
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        #[arg(long)]
        review: bool,
    },
    /// Lint plain Korean claims without opening a case
    Lint { file: PathBuf },
}

#[derive(Deserialize, Serialize)]
struct Case {
    schema: String,
    input_hash: String,
    cutoff: Option<String>,
    elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    element_quotes: Vec<Vec<String>>,
    references: Vec<CaseReference>,
    search: Value,
    #[serde(default)]
    offline: bool,
    answers: Answers,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    stale: BTreeMap<Step, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    development: Option<develop::Development>,
}

#[derive(Deserialize, Serialize)]
struct CaseReference {
    #[serde(flatten)]
    snapshot: Reference,
    supplied_by_user: bool,
    claims_fetch: String,
    #[serde(default)]
    search_only: bool,
}

impl CaseReference {
    fn date_check(&self, cutoff: Option<&str>) -> &'static str {
        check::date_check(self.snapshot.source.publication_date.as_deref(), cutoff)
    }

    fn comparable(&self, cutoff: Option<&str>) -> bool {
        let source = &self.snapshot.source;
        source.claims.is_some()
            && (cutoff.is_none()
                || (source.provider != "kipris" && self.date_check(cutoff) == "before_date"))
    }
}

impl Case {
    fn has_step(&self, step: Step) -> bool {
        match step {
            Step::Elements => !self.elements.is_empty(),
            Step::Develop => develop::decision(self).is_some() || self.answers.questions.is_some(),
            Step::Search => {
                self.answers.has(step)
                    || develop::decision(self).is_some_and(|d| !d.accepted.is_empty())
            }
            _ => self.answers.has(step),
        }
    }

    fn include_reference(&mut self, id: &PatentId, search_only: bool) -> Result<()> {
        if let Some(existing) = self
            .references
            .iter_mut()
            .find(|r| check::same_reference(id, &r.snapshot.source.id))
        {
            if !search_only {
                existing.supplied_by_user = true;
                existing.search_only = false;
            }
            if existing.snapshot.source.claims.is_none() {
                let exact = PatentId::reference(&existing.snapshot.source.id)?;
                let (snapshot, fetched) = check::supplied_snapshot(&exact, self.offline);
                existing.snapshot = snapshot;
                existing.claims_fetch = fetched.into();
            }
        } else {
            let (snapshot, fetched) = check::supplied_snapshot(id, self.offline);
            self.references.push(CaseReference {
                snapshot,
                supplied_by_user: !search_only,
                claims_fetch: fetched.into(),
                search_only,
            });
        }
        Ok(())
    }

    fn comparable(&self, id: &str) -> bool {
        self.references
            .iter()
            .any(|r| r.snapshot.source.id == id && r.comparable(self.cutoff.as_deref()))
    }

    fn open_questions(&self) -> Vec<&steps::Question> {
        self.answers
            .questions
            .iter()
            .flatten()
            .filter(|q| q.answer.is_none())
            .collect()
    }

    fn status(&self) -> Value {
        let states: Vec<_> = Step::ALL.iter().map(|&step| json!({"step": step, "state": if self.has_step(step) { "complete" } else if self.stale.contains_key(&step) { "stale" } else { "pending" }})).collect();
        let refs: Vec<_> = self.references.iter().map(|r| json!({
            "id": r.snapshot.source.id, "publication_date": r.snapshot.source.publication_date,
            "supplied_by_user":r.supplied_by_user, "agent_search":r.search_only, "claims_fetch":r.claims_fetch,
            "provider":r.snapshot.source.provider, "agent_recorded":r.snapshot.source.provider == "agent",
            "date_check":r.date_check(self.cutoff.as_deref()), "comparable":r.comparable(self.cutoff.as_deref()),
        })).collect();
        json!({"schema":SCHEMA, "confidential":true, "input_hash":self.input_hash, "cutoff":self.cutoff,
            "steps":states, "references":refs, "open_questions": self.open_questions(), "development_decision":develop::decision(self), "not_available":LATER})
    }

    fn claims_block(&self) -> Option<&'static str> {
        if !self
            .references
            .iter()
            .any(|r| r.comparable(self.cutoff.as_deref()))
        {
            Some("No comparable claims were fetched. Add a verified chart or a published reference in a new case; absence of evidence is not a difference.")
        } else if self
            .answers
            .difference
            .as_ref()
            .is_some_and(|answer| answer.differences.is_empty())
        {
            Some("No supported difference was recorded. Review more evidence or confirm another feature with the person before drafting claim 1.")
        } else {
            None
        }
    }
}

fn input(message: impl Into<String>) -> Error {
    Error::with_message("draft_input", message.into())
}

fn parse<T: serde::de::DeserializeOwned>(text: &str, where_: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| input(format!("{where_}: {e}")))
}

fn invalid(issues: &[Issue]) -> Error {
    Error::with_message(
        "draft_validation",
        serde_json::to_string(issues).expect("serializable diagnostics"),
    )
}

fn save(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let fail = |_| Error::new("output_error", "Cannot write the draft file.");
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(fail)?;
    tmp.write_all(bytes).map_err(fail)?;
    if replace {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    }
    .map_err(|_| {
        Error::new(
            "output_error",
            "Cannot publish the draft file in the output directory.",
        )
    })?;
    Ok(())
}

fn save_case(dir: &Path, case: &Case, replace: bool) -> Result<()> {
    save(
        &dir.join("case.json"),
        &serde_json::to_vec_pretty(case).expect("serializable case"),
        replace,
    )
}

fn load(dir: &Path) -> Result<(Case, String)> {
    let case: Case = parse(
        &check::read_text(&dir.join("case.json"), "case")?,
        "case.json",
    )?;
    let idea = check::read_text(&dir.join("idea.txt"), "case idea")?;
    if case.schema != SCHEMA || case.input_hash != chart::digest(idea.as_bytes()) {
        return Err(input(
            "Case schema or copied idea hash mismatch. Start a new case to change the idea.",
        ));
    }
    let mut elements = BTreeSet::new();
    if case
        .cutoff
        .as_deref()
        .is_some_and(|date| !check::valid_compact_date(date))
        || (case.elements.is_empty() && case.answers.has(Step::Search))
        || case
            .elements
            .iter()
            .any(|e| e.id.trim().is_empty() || e.text.trim().is_empty() || !elements.insert(&e.id))
    {
        return Err(input("Case cutoff or element IDs and wording are invalid."));
    }
    let mut ids = BTreeSet::new();
    if case
        .references
        .iter()
        .any(|r| !r.snapshot.valid() || !ids.insert(&r.snapshot.source.id))
    {
        return Err(input(
            "A reference snapshot has an invalid or duplicate ID, date or content hash.",
        ));
    }
    Ok((case, idea))
}

fn create(
    dir: &Path,
    idea_path: &Path,
    chart_path: Option<&Path>,
    supplied: &[String],
    claims_text: &[String],
    date: Option<&str>,
    offline: bool,
) -> Result<Value> {
    if dir.symlink_metadata().is_ok() {
        return Err(input(
            "The case path already exists; choose a new directory.",
        ));
    }
    let idea = check::read_text(idea_path, "idea")?;
    if idea.trim().is_empty() {
        return Err(input("The disclosure is empty."));
    }
    let ids = check::reference_ids(supplied)?;
    let attached = transcript::read_flags(claims_text)?;
    let mut cutoff = date.map(check::parse_date).transpose()?;
    let mut references = Vec::<CaseReference>::new();
    let mut search = json!({"ran":false});
    let chart = chart_path
        .map(|path| check::read_text(path, "check chart"))
        .transpose()?;
    let elements = if let Some(raw) = &chart {
        let value: Value = parse(raw, "chart")?;
        let doc = if value["schema"] == "patgr/1" && value["ok"] == true {
            &value["record"]
        } else {
            &value
        };
        let _ = check::verify_saved(doc)?;
        if !check::chart_matches_idea(doc, &idea) {
            return Err(input(
                "The check chart was generated for a different idea. Use the original idea file.",
            ));
        }
        if cutoff.is_some()
            && doc["options"]["date"]
                .as_str()
                .is_some_and(|d| Some(d) != cutoff.as_deref())
        {
            return Err(input("--date differs from the chart's publication cutoff."));
        }
        if cutoff.is_none() {
            cutoff = doc["options"]["date"].as_str().map(str::to_owned);
        }
        let ranks = doc["chart"]
            .as_array()
            .and_then(|c| c.last())
            .and_then(|c| c["candidates"].as_array());
        for (i, r) in doc["references"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            references.push(CaseReference {
                snapshot: parse(&r.to_string(), "saved reference")?,
                supplied_by_user: r["supplied_by_user"] == true,
                search_only: false,
                claims_fetch: ranks
                    .and_then(|c| c.get(i))
                    .and_then(|c| c["claims_fetch"].as_str())
                    .unwrap_or("unknown")
                    .into(),
            });
        }
        let chart_mtime = chart_path
            .and_then(|path| fs::metadata(path).ok()?.modified().ok())
            .map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339());
        search = json!({"ran":doc["retrieval"]["source"] != "none", "route": doc["retrieval"]["source"],
            "corpus": doc["retrieval"]["corpus"], "options":doc["options"], "envelope_time":value["retrieved_at"], "chart_mtime":chart_mtime,
            "queries":doc["chart"].as_array().into_iter().flatten().map(|row| json!({"element":row["element_id"],"terms":row["terms"],"lanes":row["lanes"]})).collect::<Vec<_>>(),
            "citations":doc["retrieval"]["citations"]["result"], "not_checked":doc["not_checked"], "warnings":doc["warnings"]});
        parse(&doc["elements"].to_string(), "saved elements")?
    } else if idea.trim().lines().count() == 1 && idea.chars().count() <= 400 {
        let split = check::draft_elements(&idea)?;
        if split.len() <= 2 {
            split
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let mut case = Case {
        schema: SCHEMA.into(),
        input_hash: chart::digest(idea.as_bytes()),
        cutoff,
        elements,
        element_quotes: Vec::new(),
        references,
        search,
        offline,
        answers: Answers::default(),
        stale: BTreeMap::new(),
        development: None,
    };
    for id in &ids {
        case.include_reference(id, false)?;
    }
    for (id, text) in attached {
        if !case
            .references
            .iter()
            .any(|r| check::same_reference(&id, &r.snapshot.source.id))
        {
            case.include_reference(&id, false)?;
        }
        transcript::apply(&mut case, &id, &text)?;
    }
    #[cfg(unix)]
    let create = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let create = fs::DirBuilder::new();
    create.create(dir).map_err(|_| {
        Error::new(
            "output_error",
            "Cannot create case directory; its parent must exist.",
        )
    })?;
    save(&dir.join("idea.txt"), idea.as_bytes(), false)?;
    if let Some(raw) = chart {
        save(&dir.join("chart.json"), raw.as_bytes(), false)?;
    }
    save_case(dir, &case, false)?;
    Ok(json!({"case":dir, "status":case.status()}))
}

fn render_document(case: &Case, out: &Path) -> Result<Value> {
    let spec = case.answers.spec.as_ref().expect("validated spec");
    let drawings = case
        .answers
        .drawings
        .as_deref()
        .expect("validated drawings");
    let abstract_ = case.answers.abstract_.as_ref().expect("validated abstract");
    let claims = case.answers.claims.as_deref().expect("validated claims");
    let (images, font) = drawing::images(drawings, spec)?;
    let blocks = hwpx::blocks(spec, claims, abstract_, &spec.citations(case));
    let archive = hwpx::archive(&spec.title, &blocks, &images)?;
    let hwpx = out.join("명세서.hwpx");
    let md = out.join("명세서.md");
    let mut files = Vec::new();
    for f in images {
        let svg = out.join(format!("도-{}.svg", f.number));
        let tiff = out.join(format!("도-{}.tiff", f.number));
        save(&svg, f.svg.as_bytes(), true)?;
        save(&tiff, &f.tiff, true)?;
        files.push(json!({"number":f.number,"svg":svg,"tiff":tiff}));
    }
    save(&md, hwpx::markdown(&blocks).as_bytes(), true)?;
    save(&hwpx, &archive, true)?;
    Ok(json!({"hwpx":hwpx,"markdown":md,"drawings":files,"drawing_font":font}))
}

pub fn run(action: Action) -> Result<(&'static str, Value)> {
    Ok(match action {
        Action::New {
            idea,
            chart,
            references,
            claims_text,
            date,
            offline,
            dir,
        } => (
            "draft new",
            create(
                &dir,
                &idea,
                chart.as_deref(),
                &references,
                &claims_text,
                date.as_deref(),
                offline,
            )?,
        ),
        Action::Status { case } => ("draft status", load(&case)?.0.status()),
        Action::Next { case } => {
            let (state, idea) = load(&case)?;
            ("draft next", steps::packet(&state, &idea, &case))
        }
        Action::Show { case, step } => {
            let (state, _) = load(&case)?;
            let active = state.active_answer(step);
            let (status, answer) =
                if let Some(stale) = state.stale.get(&step).filter(|_| active.is_null()) {
                    ("stale", stale.clone())
                } else if active.is_null() {
                    ("missing", active)
                } else {
                    ("active", active)
                };
            (
                "draft show",
                json!({"step":step,"state":status,"answer":answer}),
            )
        }
        Action::Put { case, step, file } => {
            let (mut state, idea) = load(&case)?;
            let raw = check::read_text(&file, "answer")?;
            let warnings = steps::put(&mut state, &idea, step, &raw)?;
            save_case(&case, &state, true)?;
            (
                "draft put",
                json!({"stored":step,"warnings":warnings,"status":state.status()}),
            )
        }
        Action::Develop {
            case,
            accept,
            none,
            note,
        } => {
            let (mut state, idea) = load(&case)?;
            let note = note
                .map(|p| check::read_text(&p, "inventor note"))
                .transpose()?;
            develop::choose(&mut state, &accept, none, note)?;
            save_case(&case, &state, true)?;
            ("draft develop", steps::packet(&state, &idea, &case))
        }
        Action::Restore { case, reference } => {
            let (mut state, _) = load(&case)?;
            let (id, changed) = search::restore(&mut state, &reference)?;
            if changed {
                save_case(&case, &state, true)?;
            }
            (
                "draft restore",
                json!({"reference":id,"restored":changed,"status":state.status()}),
            )
        }
        Action::Render { case, out, review } => {
            let (state, idea) = load(&case)?;
            let (errors, warnings) = steps::review(&state, &idea);
            if !review && !errors.is_empty() {
                return Err(invalid(&errors));
            }
            fs::create_dir_all(&out).map_err(|_| {
                Error::new("output_error", "Cannot create review output directory.")
            })?;
            let path = out.join(if review { "검토용.md" } else { "검토.md" });
            save(
                &path,
                review::markdown(&state, &errors, &warnings).as_bytes(),
                true,
            )?;
            let mut result = json!({"review_path":path,"review_only":review,"warnings":warnings,"errors":errors,"not_available":LATER,
                "person_next":["변리사 검토", "특허로 출원인 코드 및 인증서", "명세서작성기에서 명세서 확인 및 HLZ 생성", "수수료 납부 및 제출"]});
            if !review {
                result["specification"] = render_document(&state, &out)?;
            }
            ("draft render", result)
        }
        Action::Lint { file } => {
            let text = check::read_text(&file, "claims")?;
            let (errors, warnings) = lint::plain(&text);
            if !errors.is_empty() {
                return Err(invalid(&[errors, warnings].concat()));
            }
            ("draft lint", json!({"valid":true,"warnings":warnings}))
        }
    })
}
