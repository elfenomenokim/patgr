#![forbid(unsafe_code)]

use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn patgr(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_patgr"));
    cmd.env_remove("KIPRIS_API_KEY")
        .env_remove("PATGR_INDEX_DIR")
        .env("PATGR_INDEX_URL", "") // empty turns off the published default index
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", root.join("cache"));
    cmd
}

#[test]
fn google_live_smoke_only_when_requested() {
    if std::env::var("PATGR_LIVE").as_deref() != Ok("1") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let output = patgr(dir.path())
        .args([
            "search",
            "high bandwidth memory TSV repair",
            "--source",
            "google",
        ])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{value}");
    assert!(value["query"]["totalCount"].as_u64().unwrap() > 0);
    assert_eq!(value["items"].as_array().unwrap().len(), 10);
}

#[test]
fn google_expired_cache_beats_fresh_and_cooldown_but_refresh_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache/patgr");
    fs::create_dir_all(&cache).unwrap();
    let db = rusqlite::Connection::open(cache.join("cache.db")).unwrap();
    db.execute_batch("CREATE TABLE responses (provider TEXT NOT NULL, operation TEXT NOT NULL, args TEXT NOT NULL, fetched_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, xml TEXT NOT NULL, PRIMARY KEY(provider, operation, args))").unwrap();
    db.execute(
        "INSERT INTO responses VALUES ('google','document','US11234567B2',100,101,?1)",
        [include_str!("fixtures/google/US11234567B2.html")],
    )
    .unwrap();
    let until = chrono::Utc::now().timestamp_millis() + 3_600_000;
    fs::write(
        cache.join("cache.google-cooldown.json"),
        format!(r#"{{"until_ms":{until},"code":"rate_limited"}}"#),
    )
    .unwrap();
    for args in [
        vec!["show", "US11234567B2"],
        vec!["--fresh", "show", "US11234567B2"],
    ] {
        let output = patgr(dir.path()).args(args).output().unwrap();
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(output.status.success(), "{value}");
        assert_eq!(value["cached"], true);
    }
    let output = patgr(dir.path())
        .args(["--refresh", "show", "US11234567B2"])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(!output.status.success());
    assert_eq!(value["error"]["code"], "rate_limited");
}

#[test]
fn google_cooldown_survives_process_restart() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache/patgr");
    fs::create_dir_all(&cache).unwrap();
    let until = chrono::Utc::now().timestamp_millis() + 3_600_000;
    fs::write(
        cache.join("cache.google-cooldown.json"),
        format!(r#"{{"until_ms":{until},"code":"rate_limited"}}"#),
    )
    .unwrap();
    for _ in 0..2 {
        let output = patgr(dir.path())
            .args(["search", "example", "--source", "google"])
            .output()
            .unwrap();
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(!output.status.success());
        assert_eq!(value["error"]["code"], "rate_limited");
        assert!(value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("cooldown ends at"));
    }
}

#[test]
fn auth_status_reports_only_the_credential_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let configuration = path.join("config/patgr");
    fs::create_dir_all(&configuration).unwrap();
    let placeholder = "mock-not-a-provider-key";
    fs::write(
        configuration.join("config.toml"),
        format!("kipris_api_key = '{placeholder}'\n"),
    )
    .unwrap();
    for source in ["config", "environment"] {
        let mut cmd = patgr(path);
        if source == "environment" {
            cmd.env("KIPRIS_API_KEY", placeholder);
        }
        let output = cmd.args(["auth", "status"]).output().unwrap();
        assert!(output.status.success() && output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!text.contains(placeholder));
        let data: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(data["schema"], "patgr/1");
        assert_eq!(data["record"]["configured"], true);
        assert_eq!(data["record"]["configured_by"], source);
        assert_eq!(data["record"]["checked_live"], false);
    }
}

#[test]
fn typed_errors_have_no_items_or_untrusted_argument_text() {
    let dir = tempfile::tempdir().unwrap();
    for (args, code, status) in [
        (vec!["search", "high bandwidth memory"], "missing_key", 1),
        (
            vec!["search", "high bandwidth memory", "--source", "kipris"],
            "missing_key",
            1,
        ),
        (vec!["search", "메모리"], "missing_key", 1),
        (vec!["status", "US11234567B2"], "unsupported_provider", 1),
        (vec!["family", "EP1234567A1"], "unsupported_provider", 1),
        (vec!["search", "키워드", "--rows", "501"], "usage_error", 2),
        (vec!["applicant", "name", "--page", "0"], "usage_error", 2),
        (vec!["show", "1020230175484"], "missing_key", 1),
        (
            vec![
                "call",
                "patUtiModInfoSearchSevice",
                "getWordSearch",
                "--param",
                "bad=untrusted_marker",
            ],
            "invalid_params",
            1,
        ),
    ] {
        let output = patgr(dir.path()).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(status));
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!text.contains("untrusted_marker"));
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], code);
        assert!(value.get("items").is_none() && value.get("record").is_none());
    }
}
