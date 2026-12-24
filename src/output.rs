use crate::{error::Error, kipris::Answer};
use chrono::{DateTime, SecondsFormat};
use serde_json::{json, Value};
use std::io::{self, Write};

const SCHEMA: &str = "patgr/1";

pub fn timestamp(at: i64) -> String {
    DateTime::from_timestamp(at, 0)
        .expect("retrieval timestamp in UTC")
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn answer(result: Answer) -> Value {
    let mut output = json!({"schema": SCHEMA, "ok": true, "query": result.query,
        "source": result.sources, "retrieved_at": timestamp(result.at), "cached": result.cached,
        "complete": result.complete, "warnings": result.warnings});
    let field = if result.list { "items" } else { "record" };
    output[field] = result.payload;
    output
}

pub fn local(command: &str, record: Value, now: i64) -> Value {
    json!({"schema": SCHEMA, "ok": true, "query": {"command": command}, "source": [],
        "retrieved_at": timestamp(now), "cached": false, "complete": true, "warnings": [], "record": record})
}

pub fn failure(error: &Error) -> Value {
    let sources = error
        .provider
        .map_or_else(Vec::new, |provider| vec![json!({"provider":provider})]);
    json!({"schema": SCHEMA, "ok": false, "query": null, "source": sources, "retrieved_at": null,
        "cached": false, "complete": false, "warnings": [], "error": error})
}

// YAML 1.2 accepts JSON scalars; quote untrusted text as in tgram.
fn write_yaml(out: &mut impl Write, value: &Value, indent: usize) -> io::Result<()> {
    let mut entry = |label: &str, val: &Value| -> io::Result<()> {
        write!(out, "{:indent$}{label}", "")?;
        if val.as_array().is_some_and(|a| !a.is_empty())
            || val.as_object().is_some_and(|o| !o.is_empty())
        {
            writeln!(out)?;
            write_yaml(out, val, indent + 2)
        } else {
            writeln!(out, " {val}")
        }
    };
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, val) in map {
                entry(&format!("{}:", json!(key)), val)?;
            }
        }
        Value::Array(list) if !list.is_empty() => {
            for val in list {
                entry("-", val)?;
            }
        }
        _ => writeln!(out, "{:indent$}{value}", "")?,
    }
    Ok(())
}

pub fn emit(value: &Value, compact: bool, yaml: bool) -> io::Result<()> {
    let mut out = io::stdout().lock();
    if yaml {
        writeln!(out, "---")?;
        write_yaml(&mut out, value, 0)?;
    } else {
        if compact {
            serde_json::to_writer(&mut out, value)?;
        } else {
            serde_json::to_writer_pretty(&mut out, value)?;
        }
        writeln!(out)?;
    }
    out.flush()
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn scalar(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        _ => value.to_string(),
    }
}

/// EP was never searched; reports saved before 0.13.1 label it like a searched lane.
fn finding_label(finding: &Value) -> &str {
    if finding["jurisdiction"] == "EP" {
        "not-searched"
    } else {
        string(&finding["finding"])
    }
}

pub fn check_markdown(doc: &Value) -> String {
    use std::fmt::Write as _;
    let mut out = format!(
        "# patgr check report ({})\n\n> {}\n\n",
        crate::check::SCHEMA,
        crate::check::DISCLAIMER
    );
    fn table(out: &mut String, rows: impl Iterator<Item = Vec<String>>, headings: &str) {
        use std::fmt::Write as _;
        let _ = writeln!(out, "{headings}");
        for values in rows {
            let cells = values
                .into_iter()
                .map(|s| {
                    s.replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;")
                        .replace('\\', "\\\\")
                        .replace('|', "\\|")
                        .replace(['\n', '\r'], " ")
                })
                .collect::<Vec<_>>()
                .join(" | ");
            let _ = writeln!(out, "| {cells} |");
        }
    }
    let project =
        |value: &Value, keys: &[&str]| keys.iter().map(|k| scalar(&value[k])).collect::<Vec<_>>();
    if rows(&doc["not_searched"]).next().is_some() {
        out.push_str("## Not searched\n\nAn empty result below says nothing about these:\n\n");
        for row in rows(&doc["not_searched"]) {
            let elements = rows(&row["elements"]).map(string).collect::<Vec<_>>();
            let _ = writeln!(
                out,
                "- **{}** ({}): {}",
                string(&row["jurisdiction"]),
                elements.join(", "),
                string(&row["reason"])
            );
        }
        out.push('\n');
    }
    if rows(&doc["warnings"]).next().is_some() {
        out.push_str("## Warnings\n\n");
        for line in rows(&doc["warnings"]) {
            let _ = writeln!(out, "- {}", string(line));
        }
        out.push('\n');
    }
    table(
        &mut out,
        rows(&doc["elements"]).map(|r| project(r, &["id", "text"])),
        "## Elements\n\n| Element | Wording |\n|---|---|",
    );
    table(
        &mut out,
        rows(&doc["references"]).map(|r| project(r, &["id", "jurisdiction", "publication_date"])),
        "\n## References\n\n| Reference | Source lane | Reported publication date |\n|---|---|---|",
    );
    for reference in rows(&doc["references"]).filter(|r| r["supplied_by_user"] == true) {
        let _ = writeln!(
            out,
            "\n- {}: supplied by user ({}; date check: {}).",
            string(&reference["id"]),
            string(&reference["provider"]),
            crate::check::date_check(
                reference["publication_date"].as_str(),
                doc["options"]["date"].as_str()
            )
        );
    }
    table(&mut out, rows(&doc["evidence"]).map(|r| project(r, &["element", "reference", "status", "locator", "quote", "rationale"])),
        "\n## Evidence\n\n| Element | Reference | Status | Claim locator | Verified source text | Rationale |\n|---|---|---|---|---|---|");
    for finding in rows(&doc["findings"]) {
        let group = finding["claim"]
            .as_u64()
            .map_or_else(|| "idea/element set".to_owned(), |n| format!("claim {n}"));
        let _ = writeln!(out, "\n## {} — {group}\n\n- Finding: **{}**\n- Cutoff: {}\n- Single-reference basis: {}\n- Closest reference: {}\n- Novelty: {}\n- Inventive step: {}",
            string(&finding["jurisdiction"]), finding_label(finding), finding["date_basis"].as_str().unwrap_or("not set"),
            rows(&finding["basis_references"]).map(string).collect::<Vec<_>>().join(", "),
            finding["closest_reference"].as_str().unwrap_or("none"), string(&finding["novelty_rule"]), string(&finding["inventive_step_rule"]));
        for gap in rows(&finding["gaps"]) {
            let _ = writeln!(out, "- {}", string(gap));
        }
        if !finding["differences"].as_array().is_none_or(Vec::is_empty) {
            table(
                &mut out,
                rows(&finding["differences"])
                    .map(|r| project(r, &["element", "status", "claim_locator"])),
                "\n| Element | Coverage in closest reference | Claim locator |\n|---|---|---|",
            );
        }
    }
    out.push_str("\n## Not checked\n\n");
    for line in rows(&doc["not_checked"]) {
        let _ = writeln!(out, "- {}", string(line));
    }
    out
}

pub fn check_csv(doc: &Value) -> String {
    let mut out = String::from(
        "type,jurisdiction,claim,element,reference,status,claim_locator,quote,notes\r\n",
    );
    let mut record = |fields: [&str; 9]| {
        let line = fields
            .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
            .join(",");
        out.push_str(&line);
        out.push_str("\r\n");
    };
    record([
        "notice",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        crate::check::DISCLAIMER,
    ]);
    for row in rows(&doc["not_searched"]) {
        let elements = rows(&row["elements"]).map(string).collect::<Vec<_>>();
        record([
            "not_searched",
            string(&row["jurisdiction"]),
            "",
            &elements.join("; "),
            "",
            "",
            "",
            "",
            string(&row["reason"]),
        ]);
    }
    for line in rows(&doc["warnings"]) {
        record(["warning", "", "", "", "", "", "", "", string(line)]);
    }
    for element in rows(&doc["elements"]) {
        record([
            "element",
            "",
            "",
            string(&element["id"]),
            "",
            "",
            "",
            "",
            string(&element["text"]),
        ]);
    }
    for r in rows(&doc["references"]) {
        let date = string(&r["publication_date"]);
        let note = if r["supplied_by_user"] == true {
            let date_check = crate::check::date_check(
                r["publication_date"].as_str(),
                doc["options"]["date"].as_str(),
            );
            format!("{date}; supplied by user; date check: {date_check}")
        } else {
            date.to_owned()
        };
        record([
            "reference",
            string(&r["jurisdiction"]),
            "",
            "",
            string(&r["id"]),
            "",
            "",
            "",
            &note,
        ]);
    }
    for r in rows(&doc["evidence"]) {
        record([
            "evidence",
            "",
            "",
            string(&r["element"]),
            string(&r["reference"]),
            string(&r["status"]),
            &scalar(&r["locator"]),
            string(&r["quote"]),
            string(&r["rationale"]),
        ]);
    }
    for r in rows(&doc["findings"]) {
        let lane = string(&r["jurisdiction"]);
        let claim = scalar(&r["claim"]);
        let closest = string(&r["closest_reference"]);
        let basis = rows(&r["basis_references"])
            .map(string)
            .collect::<Vec<_>>()
            .join("; ");
        let notes = format!(
            "cutoff: {}; {}; {}; {}",
            string(&r["date_basis"]),
            string(&r["novelty_rule"]),
            string(&r["inventive_step_rule"]),
            rows(&r["gaps"]).map(string).collect::<Vec<_>>().join(" ")
        );
        record([
            "finding",
            lane,
            &claim,
            "",
            &basis,
            finding_label(r),
            "",
            "",
            &notes,
        ]);
        for difference in rows(&r["differences"]) {
            record([
                "difference",
                lane,
                &claim,
                string(&difference["element"]),
                closest,
                string(&difference["status"]),
                &scalar(&difference["claim_locator"]),
                "",
                "",
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_preserves_strings_and_structure() {
        let mut out = Vec::new();
        write_yaml(&mut out, &json!({"a":["001","yes","한\nx"],"ok":true}), 0).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\"a\":\n  - \"001\"\n  - \"yes\"\n  - \"한\\nx\"\n\"ok\": true\n"
        );
    }
}
