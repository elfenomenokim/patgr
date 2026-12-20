#![forbid(unsafe_code)]

use std::{fs, path::Path, process::Command};

use serde_json::Value;
use sha2::{Digest, Sha256};

fn run(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_patgr"))
        .args(args)
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        output.status.success(),
        answer["ok"].as_bool().unwrap(),
        "{answer}"
    );
    answer
}

fn fixture(root: &Path, path: &str, contents: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn elements(answer: &Value) -> &[Value] {
    assert_eq!(answer["ok"], true, "{answer}");
    answer["record"]["elements"].as_array().unwrap()
}

#[test]
fn code_observations_in_each_language_and_exact_hashed_spans() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    let fixtures = [
        ("src/rust_pipeline.rs", "Rust", "fn gather(value: i32) -> i32 {\n    let sample = read(value);\n    if sample > 0 { return sample; }\n    value\n}\n"),
        ("src/python_pipeline.py", "Python", "def gather(value):\n    sample = read(value)\n    if sample > 0:\n        return sample\n    return value\n"),
        ("src/js_pipeline.js", "JavaScript", "const gather = (value) => {\n    const sample = read(value);\n    if (sample > 0) return sample;\n    return value;\n};\n"),
        ("src/ts_pipeline.ts", "TypeScript", "function gather(value: number): number {\n    const sample = read(value);\n    if (sample > 0) return sample;\n    return value;\n}\n"),
        ("src/c_pipeline.c", "C", "int gather(int value) {\n    int sample = read(value);\n    if (sample > 0) return sample;\n    return value;\n}\n"),
        ("src/cpp_pipeline.cpp", "C++", "int gather(int value) {\n    auto sample = read(value);\n    if (sample > 0) return sample;\n    return value;\n}\n"),
    ];
    for (path, _, code) in fixtures {
        fixture(&repo, path, code);
    }
    fixture(
        &repo,
        "README.md",
        "# Overview\n\nA secondary note describes the sensor input pipeline.\n",
    );

    let args = [
        "intake",
        repo.to_str().unwrap(),
        "--plan-only",
        "--llm",
        "none",
        "--json",
    ];
    let plan = run(temp.path(), &args, &[]);
    let observed = elements(&plan);
    assert_eq!(observed.len(), 6, "{plan}");
    assert!(observed.iter().all(|e| e["source"]["kind"] == "feature"));
    assert_eq!(plan["record"]["input"]["llm"]["network_calls"], 0);
    for (path, language, code) in fixtures {
        let element = observed
            .iter()
            .find(|e| e["source"]["path"] == path)
            .unwrap();
        let span = &element["spans"][0];
        assert_eq!(span["symbol"], "gather");
        assert_eq!(span["language"], language);
        assert_eq!(span["start_line"], 1);
        assert_eq!(span["end_line"], 5);
        assert_eq!(span["hash"], format!("sha256:{:x}", Sha256::digest(code)));
        let text = element["text"].as_str().unwrap();
        assert!(
            text.contains("module that defines operations for gather"),
            "{language}: {text}"
        );
        let flow = span["flow"].to_string();
        for fact in [
            "calls named read",
            "read to sample",
            "branches on conditions",
            "contains an explicit return",
        ] {
            assert!(flow.contains(fact), "{language}: {flow}");
        }
    }
    let again = run(temp.path(), &args, &[]);
    assert_eq!(again["record"], plan["record"]);
    assert!(!temp.path().join("cache").exists());
}

#[test]
fn filters_redact_before_hashing_and_never_follow_symlinks() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fixture(&repo, ".gitignore", "ignored.rs\n");
    fixture(&repo, "src/input.rs", "fn input(n: u32) -> u32 { n + 1 }\n");
    fixture(&repo, "src/.env", "KIPRIS_API_KEY=not-a-real-test-secret\n");
    fixture(&repo, "src/unsafe_example.rs", "const API_KEY: &str = \"synthetic-key-do-not-render\";\nfn hypothetical(n: u32) -> u32 { n }\n");
    fixture(&repo, "src/ignored.rs", "fn ignored(n: u32) -> u32 { n }\n");
    fixture(
        &repo,
        "src/excluded.rs",
        "fn exclude(n: u32) -> u32 { n }\n",
    );
    fixture(&repo, "other.rs", "fn other(n: u32) -> u32 { n }\n");
    fixture(
        temp.path(),
        "outside.rs",
        "fn outside(n: u32) -> u32 { n }\n",
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(temp.path().join("outside.rs"), repo.join("src/linked.rs")).unwrap();
    let answer = run(
        temp.path(),
        &[
            "intake",
            repo.to_str().unwrap(),
            "--include",
            "src/**",
            "--exclude",
            "**/excluded.rs",
            "--plan-only",
            "--llm",
            "auto",
        ],
        &[],
    );
    let observed = elements(&answer);
    assert_eq!(observed.len(), 1, "{answer}");
    assert_eq!(observed[0]["source"]["path"], "src/input.rs");
    assert_eq!(answer["record"]["input"]["files_excluded_secret_like"], 2);
    assert_eq!(answer["record"]["input"]["llm"]["status"], "deferred");
    let serialized = answer.to_string();
    for hidden in [
        "synthetic-key-do-not-render",
        "not-a-real-test-secret",
        "ignored.rs",
        "excluded.rs",
        "other.rs",
        "linked.rs",
        "outside.rs",
        "unsafe_example.rs",
    ] {
        assert!(
            !serialized.contains(hidden),
            "leaked {hidden}: {serialized}"
        );
    }
}

#[test]
fn repo_check_ranks_modules_and_excludes_bench_tests_and_generated_source() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fixture(
        &repo,
        "src/sensor/mod.rs",
        "//! Samples temperature inputs.\n",
    );
    let operation = "pub fn captureSamples(x: u32) -> u32 { read(x) }\n";
    fixture(&repo, "src/sensor/device.rs", operation);
    fixture(&repo, "src/sensor/duplicate.rs", operation);
    fixture(
        &repo,
        "src/sensor/filter.rs",
        "pub fn filter_noise(x: u32) -> u32 { smooth(x) }\n",
    );
    for path in [
        "tests/load.rs",
        "bench/load.rs",
        "vendor/load.rs",
        "target/load.rs",
        "node_modules/load.js",
        "src/load.test.js",
        "src/load.generated.rs",
    ] {
        fixture(&repo, path, operation);
    }
    fixture(
        &repo,
        "src/generated_header.rs",
        "// Code generated by a test. Do not edit.\npub fn filler(x: u32) -> u32 { x }\n",
    );
    let args = [
        "check",
        "--repo",
        repo.to_str().unwrap(),
        "--plan-only",
        "--llm",
        "none",
    ];
    let plan = run(temp.path(), &args, &[]);
    let grouped = elements(&plan);
    assert_eq!(grouped.len(), 1, "{plan}");
    assert_eq!(grouped[0]["rank"], 1);
    assert_eq!(grouped[0]["source"]["module"], "src/sensor");
    let text = grouped[0]["text"].as_str().unwrap();
    assert_eq!(text.matches("capture samples").count(), 1, "{text}");
    assert!(text.contains("filter noise"));
    let spans = grouped[0]["spans"].as_array().unwrap();
    assert_eq!(spans.len(), 2);
    assert!(spans
        .iter()
        .all(|span| span["path"] != "src/sensor/duplicate.rs"));
    assert_eq!(
        plan["record"]["input"]["files"].as_array().unwrap().len(),
        4
    );
}

#[test]
fn patgr_repo_plan_has_twelve_or_fewer_distinct_cited_features() {
    let temp = tempfile::tempdir().unwrap();
    let repo = env!("CARGO_MANIFEST_DIR");
    let checked = run(
        temp.path(),
        &["check", "--repo", repo, "--plan-only", "--llm", "none"],
        &[],
    );
    let items = elements(&checked);
    assert!(items.len() <= 12);
    for (topic, path) in [
        ("claims index", "src/index.rs"),
        ("KIPRIS search", "src/kipris.rs"),
        ("BM25 prior-art", "src/prior_art.rs"),
        ("evidence chart", "src/chart.rs"),
    ] {
        let feature = items.iter().find(|e| {
            e["text"].as_str().unwrap().contains(topic)
                && e["spans"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|span| span["path"] == path)
        });
        assert!(
            feature.is_some(),
            "Missing {topic} cited to {path}: {items:?}"
        );
    }
    let mut distinct = std::collections::BTreeSet::new();
    for (rank, e) in items.iter().enumerate() {
        assert_eq!(e["rank"], rank + 1);
        assert!(distinct.insert(e["text"].as_str().unwrap()));
        for span in e["spans"].as_array().unwrap() {
            let path = span["path"].as_str().unwrap();
            assert!(!["tests/", "bench/", "target/"]
                .iter()
                .any(|p| path.starts_with(p)));
            let source = fs::read_to_string(Path::new(repo).join(path)).unwrap();
            let start = usize::try_from(span["start_line"].as_u64().unwrap()).unwrap();
            let end = usize::try_from(span["end_line"].as_u64().unwrap()).unwrap();
            let exact: String = source
                .split_inclusive('\n')
                .skip(start - 1)
                .take(end - start + 1)
                .collect();
            assert_eq!(span["hash"], format!("sha256:{:x}", Sha256::digest(exact)));
        }
    }
    assert_eq!(checked["record"]["input"]["llm"]["network_calls"], 0);
}

#[test]
fn editable_output_remains_accepted_by_check() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fixture(
        &repo,
        "sensor.c",
        "int measure(int n) { if (n) return sample(n); return 0; }\n",
    );
    let plan = run(temp.path(), &["intake", repo.to_str().unwrap()], &[]);
    let recorded = elements(&plan);
    let saved = temp.path().join("plan.json");
    fs::write(&saved, plan["record"].to_string()).unwrap();
    let replay = run(
        temp.path(),
        &[
            "check",
            "--elements",
            saved.to_str().unwrap(),
            "--plan-only",
        ],
        &[],
    );
    assert_eq!(recorded, elements(&replay));
}

#[cfg(unix)]
#[test]
fn optional_wording_accepts_only_known_choices_and_reuses_cache() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fixture(
        &repo,
        "unit.rs",
        "fn measure(n: i32) -> i32 { sample(n) }\n",
    );
    fixture(
        &repo,
        "README.md",
        "This document text must not appear in the outbound request.\n",
    );
    let tools = temp.path().join("tools");
    let executable = tools.join("python3");
    fixture(
        &tools,
        "python3",
        concat!(
            "#!/bin/sh\n",
            "IFS= read -r payload || :\n",
            "case \"$payload\" in *unit.rs*|*document*|*sha256*) exit 2;; esac\n",
            ": > \"$MARKER\"\n",
            "printf '%s\\n' \"$REPLY\"\n",
        ),
    );
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let marker = temp.path().join("called");
    let args = ["intake", repo.to_str().unwrap(), "--llm", "auto"];
    let invalid = r#"{"provider":"mistral","model":"mistral-5-flash","usage":{},"result":{"choices":{"invented-id":1}}}"#;
    let valid = r#"{"provider":"mistral","model":"mistral-5-flash","usage":{},"result":{"choices":{"R1":1}}}"#;
    let envs = |reply| {
        [
            ("PATH", tools.to_str().unwrap()),
            ("MARKER", marker.to_str().unwrap()),
            ("REPLY", reply),
        ]
    };
    let rejected = run(temp.path(), &args, &envs(invalid));
    assert_eq!(rejected["record"]["input"]["llm"]["status"], "unavailable");
    assert_eq!(elements(&rejected)[0]["source"]["wording"], Value::Null);
    let selected = run(temp.path(), &args, &envs(valid));
    assert!(marker.exists());
    assert_eq!(elements(&selected)[0]["source"]["wording"], "derived");
    assert_eq!(
        elements(&selected)[0]["source"]["hash"],
        elements(&rejected)[0]["source"]["hash"]
    );
    fs::remove_file(&marker).unwrap();
    let cached = run(temp.path(), &args, &envs(invalid));
    assert!(!marker.exists());
    assert_eq!(cached["record"]["input"]["llm"]["cached"], true);
    assert_eq!(cached["record"]["input"]["llm"]["network_calls"], 0);
    assert_eq!(elements(&cached), elements(&selected));
}
