//! Read-only repository feature intake shared by `intake` and `check --repo`.

mod code;
mod feature;
mod repo;
mod reverse;
mod wording;

use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    cli::{IntakeArgs, LlmMode},
    error::Result,
};

pub(crate) struct Observation {
    pub text: String,
    alternative: Option<String>,
    pub source: Value,
}

pub(crate) struct Report {
    pub input: Value,
    pub elements: Vec<Observation>,
    pub warnings: Vec<String>,
}

fn hash(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

pub(crate) fn collect(
    root: &Path,
    include: &[String],
    exclude: &[String],
    llm: LlmMode,
    plan_only: bool,
    offline: bool,
) -> Result<Report> {
    let mut report = repo::snapshot(root, include, exclude)?;
    for (rank, item) in report.elements.iter_mut().enumerate() {
        item.source["rank"] = json!(rank + 1);
    }
    report.input["llm"] = match (llm, plan_only, offline) {
        (LlmMode::None, _, _) => json!({"mode":"none","network_calls":0}),
        (LlmMode::Auto, true, _) => json!({"mode":"auto","status":"deferred","network_calls":0}),
        (LlmMode::Auto, false, true) => json!({"mode":"auto","status":"offline","network_calls":0}),
        (LlmMode::Auto, false, false) => wording::apply(&mut report.elements, &mut report.warnings),
    };
    Ok(report)
}

pub(crate) fn element_json(id: &str, text: &str, source: &Value) -> Value {
    let mut element = json!({"id":id,"text":text,"source":source});
    if let Some(spans) = source.get("spans") {
        element["spans"] = spans.clone();
        element["rank"] = source["rank"].clone();
    }
    element
}

pub fn run(args: &IntakeArgs) -> Result<Value> {
    let report = collect(
        &args.repo,
        &args.include,
        &args.exclude,
        args.llm,
        args.plan_only,
        false,
    )?;
    let elements: Vec<_> = report
        .elements
        .iter()
        .enumerate()
        .map(|(i, obs)| element_json(&format!("R{}", i + 1), &obs.text, &obs.source))
        .collect();
    Ok(json!({
        "schema":"patgr-check-elements/1", "input":report.input,
        "elements":elements, "warnings":report.warnings,
        "note":"Editable features observed in code, not verified technical effects. Save .record and pass that file to patgr check --elements.",
    }))
}
