#![forbid(unsafe_code)]

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{ErrorKind, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
};

fn patgr(root: &Path, vars: &[(&str, &str)], args: &[&str]) -> Value {
    patgr_bin(Path::new(env!("CARGO_BIN_EXE_patgr")), root, vars, args)
}

fn patgr_bin(bin: &Path, root: &Path, vars: &[(&str, &str)], args: &[&str]) -> Value {
    let output = Command::new(bin)
        .env_remove("KIPRIS_API_KEY")
        .env_remove("PATGR_INDEX_DIR")
        .env_remove("PATGR_PRIOR_ART_INDEX")
        .env_remove("PATGR_CITATION_TABLE")
        .env("PATGR_INDEX_URL", "") // no remote claims index in tests
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .envs(vars.iter().copied())
        .args(args)
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!("not JSON: {}", String::from_utf8_lossy(&output.stdout));
    })
}

fn write_file(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    path
}

const IDEA: &str = "A kiln comprising a rotating drum and a sand burner for heating sand. The drum holds sand while it turns; the burner is fixed.";

#[test]
fn idea_plan_works_without_an_index_but_retrieval_explains_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let idea = write_file(dir.path(), "idea.txt", IDEA);
    let plan = patgr(
        dir.path(),
        &[],
        &["check", "--idea", idea.to_str().unwrap(), "--plan-only"],
    );
    assert_eq!(plan["ok"], true, "{plan}");
    let record = &plan["record"];
    assert_eq!(record["schema"], "patgr-check-elements/1");
    let elements = record["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 4, "{record}");
    assert_eq!(elements[0]["id"], "E1");
    assert_eq!(elements[0]["source"]["input"], "idea");

    // An edited plan still replaces the split, but retrieval without an index is an actionable error.
    let mut edited = record.clone();
    edited["elements"] = json!([{"id": "X1", "text": "A kiln comprising a rotating drum"}]);
    let plan_file = write_file(dir.path(), "plan.json", &edited.to_string());
    let out = dir.path().join("chart.json");
    let report = dir.path().join("chart.md");
    let checked = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--elements",
            plan_file.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
        ],
    );
    assert_eq!(checked["ok"], false, "{checked}");
    assert_eq!(checked["error"]["code"], "index_unavailable");
    assert!(checked["error"]["message"]
        .as_str()
        .unwrap()
        .contains("patgr index fetch"));
    assert!(!out.exists());
    assert!(!report.exists());

    let offline = patgr(
        dir.path(),
        &[],
        &["check", "--idea", idea.to_str().unwrap(), "--offline"],
    );
    assert_eq!(offline["error"]["code"], "index_unavailable");
    assert!(offline["error"]["message"]
        .as_str()
        .unwrap()
        .contains("while online"));
}

#[test]
fn claims_split_independent_claims_and_record_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let claims = write_file(
        dir.path(),
        "claims.txt",
        "1. A kiln comprising: a drum; a burner.\n2. The kiln of claim 1, wherein the drum rotates.\n3. The kiln of any preceding claim, wherein sand is held.\n4. A method of claims 1-3 using the kiln.\n",
    );
    let plan = patgr(
        dir.path(),
        &[],
        &["check", "--claims", claims.to_str().unwrap(), "--plan-only"],
    );
    assert_eq!(plan["ok"], true, "{plan}");
    let record = &plan["record"];
    let ids: Vec<&str> = record["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["C1.1", "C1.2"], "{record}");
    assert_eq!(record["elements"][0]["source"]["claim"], 1);
    let summary = &record["input"]["claims"];
    assert_eq!(summary[1]["depends_on"], json!([1]));
    assert_eq!(summary[2]["depends_on"], json!([1, 2]));
    assert_eq!(summary[3]["depends_on"], json!([1, 2, 3]));
    assert_eq!(summary[3]["independent"], false);
}

#[test]
fn repo_summary_is_read_only_and_leaves_out_secret_like_files() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    let readme = "# Kiln tool\n\nThe kiln tool heats sand with a rotating drum.\n\n~~~\nlet hidden = 1;\n~~~\n";
    write_file(&repo, "README.md", readme);
    write_file(&repo, ".env", "SECRET=supersecretvalue\n");
    write_file(&repo, "signing.pem", "PRIVATE KEY MATERIAL\n");
    write_file(&repo, "src/lib.rs", "fn main() {}\n");
    let plan = patgr(
        dir.path(),
        &[],
        &["check", "--repo", repo.to_str().unwrap(), "--plan-only"],
    );
    assert_eq!(plan["ok"], true, "{plan}");
    let record = &plan["record"];
    assert_eq!(record["input"]["files_excluded_secret_like"], 2);
    assert_eq!(record["input"]["text_source"], "README.md");
    let elements = record["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 1, "{record}");
    assert_eq!(elements[0]["source"]["path"], "README.md");
    assert_eq!(elements[0]["source"]["line"], 3);
    let whole = record.to_string();
    assert!(!whole.contains("supersecretvalue"));
    assert!(!whole.contains("PRIVATE KEY"));
    assert_eq!(fs::read_to_string(repo.join("README.md")).unwrap(), readme);
    assert!(repo.join(".env").exists() && repo.join("signing.pem").exists());
}

fn build_bm25(dir: &Path) -> PathBuf {
    use tantivy::{
        doc,
        schema::{Schema, STORED, STRING, TEXT},
        Index,
    };
    let out = dir.join("bm25");
    fs::create_dir_all(&out).unwrap();
    let mut builder = Schema::builder();
    let pn = builder.add_text_field("pn", STRING | STORED);
    let title = builder.add_text_field("title", TEXT);
    let claims = builder.add_text_field("claims", TEXT);
    let index = Index::create_in_dir(&out, builder.build()).unwrap();
    let mut writer = index.writer(15_000_000).unwrap();
    writer
        .add_document(doc!(
            pn => "US1000001A",
            title => "Rotary kiln for sand",
            claims => "A kiln comprising a rotating drum and a sand burner"
        ))
        .unwrap();
    writer
        .add_document(doc!(
            pn => "US2000002A",
            title => "Kiln with a rotating drum",
            claims => "A kiln comprising a rotating drum, a bracket and a spring"
        ))
        .unwrap();
    writer
        .add_document(doc!(
            pn => "US3000003A",
            title => "Kiln kiln kiln",
            claims => "A kiln kiln kiln with a rotating drum and sand burner"
        ))
        .unwrap();
    writer
        .add_document(doc!(
            pn => "US-RE40444-E",
            title => "Rotary kiln with axial flow",
            claims => "Heating sand by circulation through a kiln"
        ))
        .unwrap();
    writer.commit().unwrap();
    out
}

fn build_claims(root: &Path) -> PathBuf {
    use flate2::{write::GzEncoder, Compression};
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    let mut rows = vec![
        json!({"publication_number": "US-1000001-A", "country_code": "US", "title": "Rotary kiln for sand",
            "claims": "1. A kiln comprising a rotating drum and a sand burner.\n\n2. The kiln of claim 1, wherein the drum turns.",
            "publication_date": "20191231", "grant_date": "0", "filing_date": "20180101", "priority_date": "20180101"}),
        json!({"publication_number": "US-2000002-A", "country_code": "US", "title": "Kiln with a rotating drum",
            "claims": "1. A kiln comprising a rotating drum, a bracket and a spring.",
            "publication_date": "20200601", "grant_date": "0", "filing_date": "20190101", "priority_date": "20190101"}),
        json!({"publication_number": "US-3000003-A", "country_code": "US", "title": "Kiln kiln kiln",
            "claims": "1. A kiln kiln kiln with a rotating drum and sand burner.",
            "publication_date": "20210101", "grant_date": "0", "filing_date": "20200101", "priority_date": "20200101"}),
        json!({"publication_number": "US-RE40444-E", "country_code": "US", "title": "Rotary kiln with axial flow",
            "claims": "1. Heating sand by circulation through a kiln.",
            "publication_date": "20190801", "grant_date": "0", "filing_date": "20180101", "priority_date": "20180101"}),
    ];
    // The index builder needs a corpus large enough to train its dictionary.
    for n in 0..9000 {
        rows.push(json!({"publication_number": format!("US-{}-A", 5_000_000 + n), "country_code": "US",
            "title": format!("Widget {n}"), "claims": format!("1. A widget number {n} comprising part {}.", n * 7919 % 1013),
            "publication_date": "20191001", "grant_date": "0", "filing_date": "20180101", "priority_date": "20180101"}));
    }
    let file = fs::File::create(src.join("part-000000000000.jsonl.gz")).unwrap();
    let mut gz = GzEncoder::new(file, Compression::fast());
    for row in rows {
        writeln!(gz, "{row}").unwrap();
    }
    gz.finish().unwrap();
    let out = root.join("claims-index");
    let built = patgr(
        root,
        &[],
        &[
            "index",
            "build",
            "--src",
            src.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert_eq!(built["ok"], true, "{built}");
    out
}

#[test]
fn local_us_search_warns_for_no_english_terms_or_no_hits() {
    let dir = tempfile::tempdir().unwrap();
    let index = build_bm25(dir.path());
    for (idea, expected) in [
        (
            "물받이 트레이가 가득 차면 자동으로 배수한다.",
            "No English search terms",
        ),
        ("quasar xenolith", "zero eligible hits for every element"),
    ] {
        let input = write_file(dir.path(), "query.txt", idea);
        let value = patgr(
            dir.path(),
            &[],
            &[
                "check",
                "--idea",
                input.to_str().unwrap(),
                "--index",
                index.to_str().unwrap(),
                "--offline",
            ],
        );
        assert_eq!(value["ok"], true, "{value}");
        let warnings = value["record"]["warnings"].to_string();
        assert!(
            warnings.contains(expected)
                && warnings.contains("English terms only")
                && warnings.contains("patgr check --idea query_en.txt"),
            "{warnings}"
        );
    }
}

#[test]
fn bm25_candidates_get_verified_quotes_and_date_checks_offline() {
    let dir = tempfile::tempdir().unwrap();
    let bm25 = build_bm25(dir.path());
    let claims_index = build_claims(dir.path());
    let idea = write_file(
        dir.path(),
        "idea.txt",
        "A kiln comprising a rotating drum and a sand burner for heating sand.",
    );
    let index_dir = claims_index.to_str().unwrap();
    // G1: any accidental HTTP/HTTPS request, even with the remote index configured,
    // would hit this loopback listener instead of an external provider. It serves no data.
    let sentinel = TcpListener::bind("127.0.0.1:0").unwrap();
    sentinel.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}", sentinel.local_addr().unwrap());
    let out = dir.path().join("gate.json");
    let run = |date: &str, top: &str, bin: &Path| {
        patgr_bin(
            bin,
            dir.path(),
            &[
                ("PATGR_INDEX_DIR", index_dir),
                ("PATGR_INDEX_URL", &endpoint),
                ("HTTP_PROXY", &endpoint),
                ("http_proxy", &endpoint),
                ("HTTPS_PROXY", &endpoint),
                ("https_proxy", &endpoint),
                ("NO_PROXY", ""),
                ("no_proxy", ""),
            ],
            &[
                "check",
                "--idea",
                idea.to_str().unwrap(),
                "--index",
                bm25.to_str().unwrap(),
                "--offline",
                "--jurisdiction",
                "ALL",
                "--date",
                date,
                "--top",
                top,
                "--out",
                out.to_str().unwrap(),
            ],
        )
    };

    let bin = Path::new(env!("CARGO_BIN_EXE_patgr"));
    let before = run("2020-06-01", "50", bin);
    let first_hash = Sha256::digest(fs::read(&out).unwrap());
    let again = run("2020-06-01", "50", bin);
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(Sha256::digest(fs::read(&out).unwrap()), first_hash);
    if let Some(baseline) = std::env::var_os("PATGR_BASELINE_BIN") {
        let report = run("2020-06-01", "50", Path::new(&baseline));
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(
            Sha256::digest(fs::read(&out).unwrap()),
            first_hash,
            "saved check chart changed without --reference"
        );
        eprintln!("saved check bytes equal installed baseline on BM25/date/claims fixture");
    }
    assert_eq!(sentinel.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(before["ok"], true, "{before}");
    let doc = &before["record"];
    assert_eq!(doc["retrieval"]["source"], "bm25");
    assert_eq!(doc["verdict"], "candidates-found", "{doc}");
    // One sentence is one element; no whole-idea query is added for a single element.
    let chart = doc["chart"].as_array().unwrap();
    assert_eq!(chart.len(), 1, "{doc}");
    let first = &chart[0];
    assert_eq!(
        first["text"],
        "A kiln comprising a rotating drum and a sand burner for heating sand."
    );
    let top = &first["candidates"][0];
    assert_eq!(top["publication_number"], "US1000001A");
    assert_eq!(top["claims_fetch"], "fetched");
    assert_eq!(top["publication_date"], "20191231");
    assert_eq!(top["date_check"], "before_date");
    assert_eq!(top["cell"]["status"], "verified");
    assert_eq!(top["cell"]["claim"], 1);
    assert_eq!(
        top["cell"]["quote"],
        "A kiln comprising a rotating drum and a sand burner"
    );
    assert_eq!(top["title"], "Rotary kiln for sand");
    assert_eq!(top["reviewable"], true);
    // Six matching words are still only a legacy candidate signal, not whole-element proof.
    assert_eq!(doc["evidence"][0]["status"], "partial");
    assert_eq!(doc["evidence"][0]["verified"], true);
    assert_eq!(doc["findings"][0]["closest_reference"], "US1000001A");
    assert_eq!(doc["findings"][0]["differences"][0]["status"], "partial");
    assert_eq!(doc["findings"][0]["finding"], "insufficient-evidence");
    // G0: check the actual JSON wording in addition to the rendered exports below.
    assert_eq!(doc["disclaimer"], "This is an informational prior-art pre-check, not legal advice or a prediction that a patent will be granted. Have a qualified patent professional review the evidence and filing deadlines before acting.");
    let check_wording = |text: &str| {
        let wording = text.to_lowercase();
        assert!(!wording.contains("patentable") && !wording.contains("probabilit"));
    };
    check_wording(&doc.to_string());
    for finding in doc["findings"].as_array().unwrap() {
        assert!(matches!(
            finding["finding"].as_str().unwrap(),
            "single-reference-anticipation-evidence"
                | "inventive-step-concern"
                | "no-blocking-evidence-in-searched-scope"
                | "insufficient-evidence"
                | "not-searched"
        ));
    }
    let references = doc["references"].as_array().unwrap();
    assert!(references.iter().any(|r| r["id"] == "USRE40444E"));
    let stored = |id: &Value, locator: &Value, quote: &str| {
        let reference = references.iter().find(|r| r["id"] == *id).unwrap();
        assert!(
            reference["claims"].as_array().unwrap().iter().any(|claim| {
                claim[0] == *locator && claim[1].as_str().unwrap().contains(quote)
            }),
            "{id} claim {locator} does not contain {quote:?}"
        );
    };
    // G2: cover both quote surfaces. This fixture emits both, so neither loop is vacuous.
    for entry in doc["evidence"].as_array().unwrap() {
        if let Some(quote) = entry["quote"].as_str() {
            stored(&entry["reference"], &entry["locator"], quote);
        }
    }
    for candidate in first["candidates"].as_array().unwrap() {
        let cell = &candidate["cell"];
        if let Some(quote) = cell["quote"].as_str() {
            stored(&candidate["publication_number"], &cell["claim"], quote);
        }
    }
    // G3: two otherwise matching publications are exactly at and after the
    // cutoff, respectively; the 2019 kiln above must still be retained.
    for published in first["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["publication_date"])
        .chain(references.iter().map(|r| &r["publication_date"]))
    {
        assert!(published.as_str().unwrap() < "20200601", "{published}");
    }

    let file = write_file(dir.path(), "check.json", &before.to_string());
    let file = file.to_str().unwrap();
    let replay = patgr(dir.path(), &[], &["check", "verify", file, "--offline"]);
    assert_eq!(replay["record"]["verified"], true, "{replay}");
    let csv = patgr(
        dir.path(),
        &[],
        &["check", "export", file, "--format", "csv"],
    );
    let csv = csv["record"]["content"].as_str().expect("exported CSV");
    assert!(csv.contains("\"E1\",\"US1000001A\",\"partial\""), "{csv}");
    assert!(csv.contains(doc["disclaimer"].as_str().unwrap()));
    check_wording(csv);
    let md = dir.path().join("export.md");
    let exported = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "export",
            file,
            "--format",
            "md",
            "--out",
            md.to_str().unwrap(),
        ],
    );
    assert_eq!(exported["record"]["written"], true, "{exported}");
    let md = fs::read_to_string(md).unwrap();
    assert!(md.contains("## Evidence") && md.contains("## US") && md.contains("US1000001A"));
    assert!(md.contains(doc["disclaimer"].as_str().unwrap()));
    check_wording(&md);

    for (section, key, replacement) in [
        ("evidence", "quote", "invented quote"),
        ("references", "id", "US123A"),
        ("references", "publication_date", "20190231"),
        (
            "findings",
            "finding",
            "single-reference-anticipation-evidence",
        ),
    ] {
        let mut changed = doc.clone();
        changed[section][0][key] = json!(replacement);
        let path = write_file(dir.path(), "changed.json", &changed.to_string());
        let result = patgr(
            dir.path(),
            &[],
            &["check", "verify", path.to_str().unwrap()],
        );
        assert_eq!(
            result["error"]["code"], "evidence_verification_failed",
            "{section} {key}: {result}"
        );
    }
    // Candidates published after the cutoff never reach the chart.
    assert!(first["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["date_check"] == "before_date"));
    assert_eq!(first["date_excluded"], 2, "{first}");

    // Nothing is published before 2019-06-01, so no candidate is eligible.
    let after = run("2019-06-01", "50", bin);
    let doc = &after["record"];
    assert_eq!(doc["verdict"], "insufficient-evidence", "{doc}");
    let first = &doc["chart"][0];
    assert_eq!(first["candidates"].as_array().unwrap().len(), 0);
    assert!(first["date_excluded"].as_u64().unwrap() >= 2, "{first}");

    // --top counts eligible candidates only: the post-cutoff kiln document ranks first but is skipped.
    let narrow = write_file(
        dir.path(),
        "narrow.txt",
        "A kiln comprising a rotating drum.",
    );
    let one = patgr(
        dir.path(),
        &[("PATGR_INDEX_DIR", index_dir)],
        &[
            "check",
            "--idea",
            narrow.to_str().unwrap(),
            "--index",
            bm25.to_str().unwrap(),
            "--offline",
            "--date",
            "2020-01-01",
            "--top",
            "1",
        ],
    );
    let first = &one["record"]["chart"][0];
    let shown = first["candidates"].as_array().unwrap();
    assert_eq!(shown.len(), 1, "{first}");
    assert_eq!(shown[0]["publication_number"], "US1000001A");
    assert!(first["date_excluded"].as_u64().unwrap() >= 1, "{first}");

    let supplied_out = dir.path().join("supplied.json");
    let supplied = patgr(
        dir.path(),
        &[("PATGR_INDEX_DIR", index_dir)],
        &[
            "check",
            "--idea",
            narrow.to_str().unwrap(),
            "--index",
            bm25.to_str().unwrap(),
            "--offline",
            "--date",
            "2020-01-01",
            "--top",
            "1",
            "--out",
            supplied_out.to_str().unwrap(),
            "--reference",
            "US 1,000,001 A",
            "--reference",
            "US2000002A",
            "--reference",
            "USRE40444E",
        ],
    );
    assert_eq!(supplied["ok"], true, "{supplied}");
    let doc = &supplied["record"];
    let candidates = doc["chart"][0]["candidates"].as_array().unwrap();
    assert_eq!(
        candidates.len(),
        3,
        "deduplicated ranked reference plus two unranked"
    );
    assert!(candidates
        .iter()
        .all(|candidate| candidate["supplied_by_user"] == true));
    assert_eq!(candidates[1]["date_check"], "not_before_date");
    assert_eq!(candidates[1]["reviewable"], false);
    assert_eq!(candidates[2]["date_check"], "before_date");
    assert_eq!(
        doc["evidence"][1]["quote"],
        "A kiln comprising a rotating drum, a bracket and a spring."
    );
    assert_eq!(doc["evidence"][1]["verified"], true);
    let replay = patgr(
        dir.path(),
        &[],
        &["check", "verify", supplied_out.to_str().unwrap()],
    );
    assert_eq!(replay["record"]["verified"], true, "{replay}");

    // Without a claims index folder nothing can be verified and no date is assessed.
    let no_claims = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--index",
            bm25.to_str().unwrap(),
            "--offline",
        ],
    );
    let doc = &no_claims["record"];
    assert_eq!(doc["verdict"], "insufficient-evidence");
    for item in doc["chart"].as_array().unwrap() {
        for candidate in item["candidates"].as_array().unwrap() {
            assert_eq!(candidate["cell"]["status"], "unverified");
            assert_eq!(candidate["date_check"], "not_assessed");
        }
    }
}

#[test]
fn index_folder_can_come_from_the_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let bm25 = build_bm25(dir.path());
    let claims_index = build_claims(dir.path());
    let idea = write_file(
        dir.path(),
        "idea.txt",
        "A kiln comprising a rotating drum and a sand burner for heating sand.",
    );
    let config = dir.path().join("config/patgr");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("config.toml"),
        format!("prior_art_index = '{}'\n", bm25.display()),
    )
    .unwrap();
    let record = patgr(
        dir.path(),
        &[("PATGR_INDEX_DIR", claims_index.to_str().unwrap())],
        &["check", "--idea", idea.to_str().unwrap(), "--offline"],
    );
    assert_eq!(record["ok"], true, "{record}");
    assert_eq!(record["record"]["retrieval"]["source"], "bm25", "{record}");
    // The environment variable wins over the config file.
    let none = patgr(
        dir.path(),
        &[(
            "PATGR_PRIOR_ART_INDEX",
            dir.path().join("missing").to_str().unwrap(),
        )],
        &["check", "--idea", idea.to_str().unwrap(), "--offline"],
    );
    assert_eq!(none["error"]["code"], "index_unavailable", "{none}");
}

#[test]
fn bad_arguments_and_missing_index_are_typed_errors() {
    let dir = tempfile::tempdir().unwrap();
    let idea = write_file(dir.path(), "idea.txt", IDEA);
    let both = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--repo",
            dir.path().to_str().unwrap(),
        ],
    );
    assert_eq!(both["ok"], false);
    let date = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--date",
            "2020/01/01",
        ],
    );
    assert_eq!(date["error"]["code"], "usage_error");
    let impossible = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--date",
            "2020-02-30",
        ],
    );
    assert_eq!(impossible["error"]["code"], "usage_error");
    let missing = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--index",
            dir.path().join("nope").to_str().unwrap(),
        ],
    );
    assert_eq!(missing["error"]["code"], "index_unavailable");
    assert!(!missing.to_string().contains("nope"));
}

#[test]
fn kr_lane_without_a_key_is_a_typed_error() {
    let dir = tempfile::tempdir().unwrap();
    let idea = write_file(
        dir.path(),
        "idea.txt",
        "충전하면서 UV-C LED로 이어폰을 살균하고 무선 이어폰 케이스",
    );
    let record = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--jurisdiction",
            "KR",
        ],
    );
    assert_eq!(record["ok"], false, "{record}");
    assert_eq!(record["error"]["code"], "missing_key", "{record}");
    assert!(record["error"]["message"]
        .as_str()
        .unwrap()
        .contains("KIPRIS_API_KEY"));

    let offline = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--jurisdiction",
            "KR",
            "--offline",
        ],
    );
    assert_eq!(offline["error"]["code"], "offline_unavailable");
    assert!(offline["error"]["message"]
        .as_str()
        .unwrap()
        .contains("remove `--offline`"));
}

#[test]
fn unsearched_jurisdictions_never_look_like_an_empty_search() {
    let dir = tempfile::tempdir().unwrap();
    let index = build_bm25(dir.path());
    let index = index.to_str().unwrap();
    let kiln = write_file(dir.path(), "kiln.txt", "A kiln with a rotating drum.");
    let kiln = kiln.to_str().unwrap();
    let out = dir.path().join("chart.json");
    let report = dir.path().join("chart.md");
    let files = [
        "--out",
        out.to_str().unwrap(),
        "--report",
        report.to_str().unwrap(),
    ];
    let check = |args: &[&str]| {
        let mut all = vec!["check", "--idea", kiln, "--index", index];
        all.extend(args);
        all.extend(files);
        patgr(dir.path(), &[], &all)
    };

    // Nothing was searched at all: an error, and no report that could be read as a result.
    for (lane, code) in [("EP", "unsupported_jurisdiction"), ("KR", "not_searched")] {
        let refused = check(&["--jurisdiction", lane]);
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(refused["complete"], false, "{refused}");
        assert_eq!(refused["error"]["code"], code, "{refused}");
        assert!(refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("nothing was searched"));
        assert!(!out.exists() && !report.exists());
    }
    let undated = check(&["--date", "2020-01-01", "--offline"]);
    assert_eq!(undated["error"]["code"], "dates_unavailable", "{undated}");
    assert!(!out.exists());

    // One lane ran and the other could not: the report names the gap in every format.
    for (offline, reason) in [
        (false, "No Korean search words"),
        (true, "--offline skipped"),
    ] {
        let mut args = vec!["--jurisdiction", "ALL"];
        if offline {
            args.push("--offline");
        }
        let partial = check(&args);
        assert_eq!(partial["ok"], true, "{partial}");
        assert_eq!(partial["complete"], false, "{partial}");
        let doc = &partial["record"];
        assert_eq!(doc["not_searched"][0]["jurisdiction"], "KR", "{doc}");
        assert!(doc["not_searched"][0]["reason"]
            .as_str()
            .unwrap()
            .contains(reason));
        assert!(doc["chart"][0]["lanes"]["KR"].is_null(), "{doc}");
        assert!(doc["chart"][0]["lanes"]["US"].as_u64().unwrap() > 0);
        let labels = doc["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| (f["jurisdiction"].as_str(), f["finding"].as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                (Some("US"), Some("insufficient-evidence")),
                (Some("KR"), Some("not-searched"))
            ]
        );
        let text = fs::read_to_string(&report).unwrap();
        assert!(
            text.contains("## Not searched") && text.contains(reason),
            "{text}"
        );
        assert!(text.contains("- Finding: **not-searched**"), "{text}");
        let saved = out.to_str().unwrap();
        let replay = patgr(dir.path(), &[], &["check", "verify", saved]);
        assert_eq!(replay["record"]["verified"], true, "{replay}");
        let csv = patgr(
            dir.path(),
            &[],
            &["check", "export", saved, "--format", "csv"],
        );
        assert!(csv["record"]["content"]
            .as_str()
            .unwrap()
            .contains("\"not_searched\",\"KR\""));
    }

    // Korean words cannot match the English US index.
    let korean = write_file(dir.path(), "ko.txt", "물받이 트레이가 가득 차면 배수한다.");
    let korean = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            korean.to_str().unwrap(),
            "--index",
            index,
            "--offline",
        ],
    );
    assert_eq!(korean["complete"], false, "{korean}");
    assert_eq!(korean["record"]["verdict"], "not-searched", "{korean}");
    assert_eq!(korean["record"]["findings"][0]["finding"], "not-searched");

    // An index without documents is not a search with no hits.
    let empty = dir.path().join("empty-index");
    fs::create_dir_all(&empty).unwrap();
    let mut schema = tantivy::schema::Schema::builder();
    for field in ["pn", "title", "claims"] {
        schema.add_text_field(field, tantivy::schema::TEXT | tantivy::schema::STORED);
    }
    tantivy::Index::create_in_dir(&empty, schema.build()).unwrap();
    let nothing = patgr(
        dir.path(),
        &[],
        &["check", "--idea", kiln, "--index", empty.to_str().unwrap()],
    );
    assert_eq!(nothing["error"]["code"], "index_unavailable", "{nothing}");
}

#[test]
fn a_complete_us_search_without_hits_stays_an_ordinary_result() {
    let dir = tempfile::tempdir().unwrap();
    let index = build_bm25(dir.path());
    let idea = write_file(dir.path(), "idea.txt", "quasar xenolith");
    let value = patgr(
        dir.path(),
        &[],
        &[
            "check",
            "--idea",
            idea.to_str().unwrap(),
            "--index",
            index.to_str().unwrap(),
            "--offline",
        ],
    );
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["complete"], true, "{value}");
    assert_eq!(value["record"]["not_searched"], json!([]));
    assert_eq!(value["record"]["verdict"], "insufficient-evidence");
    assert_eq!(value["record"]["chart"][0]["lanes"]["US"], 0);
}

#[test]
fn a_report_saved_by_an_older_version_still_replays_and_names_ep_as_not_searched() {
    let dir = tempfile::tempdir().unwrap();
    let saved = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/check-0.13.0-all.json"
    );
    let replay = patgr(dir.path(), &[], &["check", "verify", saved]);
    assert_eq!(replay["record"]["verified"], true, "{replay}");
    let text = patgr(
        dir.path(),
        &[],
        &["check", "export", saved, "--format", "md"],
    );
    let text = text["record"]["content"].as_str().unwrap();
    let ep = text.split("## EP").nth(1).unwrap();
    assert!(ep.contains("Finding: **not-searched**"), "{text}");
}
