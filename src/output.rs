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
