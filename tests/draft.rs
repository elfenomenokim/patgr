#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::{fs, io::ErrorKind, net::TcpListener, path::Path, process::Command};

const IDEA: &str = "화분에 햇빛을 감지하는 센서를 둔다. 토양이 마르면 물을 공급하는 펌프를 둔다.";
const REF: &str = "US11234567B2";
const RESTORE: &str = "EP3000000A1";

struct Fixture {
    dir: tempfile::TempDir,
    network: TcpListener,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let network = TcpListener::bind("127.0.0.1:0").unwrap();
        network.set_nonblocking(true).unwrap();
        let result = Self { dir, network };
        result.write("idea.txt", IDEA);
        let _ = result.run(&["cache", "stats"]);
        let db =
            rusqlite::Connection::open(result.dir.path().join("cache/patgr/cache.db")).unwrap();
        db.execute(
            "INSERT INTO responses VALUES ('google','document',?1,1700000000,1800000000,?2)",
            rusqlite::params![REF, include_str!("fixtures/google/US11234567B2.html")],
        )
        .unwrap();
        db.execute(
            "INSERT INTO responses VALUES ('google','document',?1,1700000000,1800000000,?2)",
            rusqlite::params![RESTORE, include_str!("fixtures/google/EP3000000A1.html").replace("<time itemprop=\"publicationDate\"", "<dd itemprop=\"publicationNumber\">EP3000000A1</dd><time itemprop=\"publicationDate\"")],
        )
        .unwrap();
        result
    }

    fn run(&self, args: &[&str]) -> Value {
        let endpoint = format!("http://{}", self.network.local_addr().unwrap());
        let output = Command::new(env!("CARGO_BIN_EXE_patgr"))
            .current_dir(self.dir.path())
            .env_remove("KIPRIS_API_KEY")
            .env_remove("PATGR_INDEX_DIR")
            .env_remove("PATGR_PRIOR_ART_INDEX")
            .env_remove("PATGR_CITATION_TABLE")
            .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
            .env("XDG_CACHE_HOME", self.dir.path().join("cache"))
            .env("PATGR_INDEX_URL", "")
            .env("PATGR_QUERY_LIVE", "1") // draft must not consult query generation at all
            .env("http_proxy", &endpoint)
            .env("https_proxy", &endpoint)
            .env("HTTP_PROXY", &endpoint)
            .env("HTTPS_PROXY", &endpoint)
            .env("no_proxy", "")
            .env("NO_PROXY", "")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            self.network.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.success(), value["ok"] == true, "{value}");
        value
    }

    fn ok(&self, args: &[&str]) -> Value {
        let result = self.run(args);
        assert_eq!(result["ok"], true, "{result}");
        result["record"].clone()
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.dir.path().join(path), text).unwrap();
    }

    fn put(&self, step: &str, value: &Value) -> Value {
        self.write("answer.json", &value.to_string());
        self.run(&[
            "draft",
            "put",
            "case",
            "--step",
            step,
            "--file",
            "answer.json",
        ])
    }

    fn state(&self) -> String {
        fs::read_to_string(self.dir.path().join("case/case.json")).unwrap()
    }

    fn put_ok(&self, step: &str, value: &Value) -> Value {
        if step == "questions" && self.ok(&["draft", "next", "case"])["step"] == "develop" {
            self.ok(&["draft", "develop", "case", "--none"]);
        }
        let result = self.put(step, value);
        assert_eq!(result["ok"], true, "{result}");
        result["record"].clone()
    }

    fn reject(&self, step: &str, value: &Value, code: &str, location: &str) {
        let before = self.state();
        let result = self.put(step, value);
        let issues = issues(&result);
        assert!(
            issues.iter().any(|issue| issue["code"] == code
                && issue["location"].as_str().unwrap().starts_with(location)),
            "want {code} at {location}, got {issues:?}"
        );
        assert_eq!(self.state(), before);
    }

    fn create(&self) -> Value {
        let created = self.ok(&[
            "draft",
            "new",
            "--idea",
            "idea.txt",
            "--reference",
            REF,
            "--reference",
            "US 11234567 B2",
            "--dir",
            "case",
            "--date",
            "2025-01-01",
        ]);
        let refs = created["status"]["references"].as_array().unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0]["date_check"], "before_date");
        assert_eq!(refs[0]["supplied_by_user"], true);
        assert_eq!(self.ok(&["draft", "next", "case"])["step"], "search");
        self.skip_search();
        let packet = self.ok(&["draft", "next", "case"]);
        assert_eq!(packet["step"], "match");
        assert_eq!(packet["confidential"], true);
        packet
    }

    fn skip_search(&self) {
        self.put_ok("search",&json!({"queries":[],"candidates":[],"not_searched":[{"engine":"Google Patents","reason":"오프라인 테스트"}],"stop_reason":"지정 문헌만 사용하는 테스트"}));
    }
}

fn issues(result: &Value) -> Vec<Value> {
    assert_eq!(result["error"]["code"], "draft_validation", "{result}");
    serde_json::from_str(result["error"]["message"].as_str().unwrap()).unwrap()
}

fn matches(packet: &Value) -> Value {
    let claim = &packet["inputs"]["references"][0]["claims"][0];
    let quote = claim[1]
        .as_str()
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    json!([
        {"element":"E1","reference":REF,"status":"missing","reason":"화분의 햇빛 센서는 이 문헌 청구항에서 확인되지 않음."},
        {"element":"E2","reference":REF,"status":"partial","claim":claim[0],"quote":quote,"reason":"테스트용 정확 인용구."}
    ])
}

fn diff() -> Value {
    json!({"closest_reference":REF,"differences":[{"element":"E2","effect":"건조할 때 물을 공급한다.","basis":{"kind":"idea","quote":"토양이 마르면 물을 공급하는 펌프"}}]})
}

fn questions() -> Value {
    json!([{"id":"Q1","question":"센서가 햇빛을 어떻게 감지합니까?","answer":null},
        {"id":"Q2","question":"펌프가 연결된 곳은 어디입니까?","answer":"물통과 화분 사이입니다."}])
}

fn claim(n: u32, text: &str, id: &str) -> Value {
    json!({"number":n,"limitations":[{"text":text,"source":{"kind":"element","id":id}}]})
}

const ONE: &str = "햇빛 센서와 펌프를 포함하고, 토양이 마르면 상기 펌프를 작동시키는 화분.";
const TWO: &str = "제1항에 있어서, 상기 햇빛 센서가 햇빛을 감지하는 화분.";

#[test]
fn both_claim_routes_require_a_subject_and_link_multiple_parts() {
    let f = Fixture::new();
    f.put_ok("match", &matches(&f.create()));
    f.put_ok("difference", &diff());
    f.put_ok("questions", &questions());
    for (text, code) in [
        ("센서와 펌프를 설치하는 것", "claim_subject_required"),
        ("센서와 펌프를 포함하는", "claim_subject_required"),
        (
            "수분 센서; 토양에 물을 공급하는 화분.",
            "claim_link_required",
        ),
        (
            "수분 센서; 급수 펌프; 수분 센서를 포함하는 펌프.",
            "claim_ends_in_part",
        ),
    ] {
        f.reject("claims", &json!([claim(1, text, "E2")]), code, "claims[0]");
        f.write("form.txt", &format!("【청구항 1】\n{text}\n"));
        assert!(issues(&f.run(&["draft", "lint", "form.txt"]))
            .iter()
            .any(|e| e["code"] == code));
    }
    f.reject(
        "claims",
        &json!([
            claim(1, "센서를 포함하는 급수 장치.", "E2"),
            claim(2, "제1항에 있어서, 센서가 작동하는 검사 장치.", "E2")
        ]),
        "different_claim_ending",
        "claims[1]",
    );
    let parent = "수분 센서와 펌프를 포함하는 화분.";
    let dependent = "제1항에 있어서, 수분 센서가 토양에 닿는 것을 특징으로 하는 화분.";
    f.put_ok(
        "claims",
        &json!([claim(1, parent, "E2"), claim(2, dependent, "E2")]),
    );
    f.reject(
        "claims",
        &json!([
            claim(1, parent, "E2"),
            claim(2, "제1항에 있어서, 물을 공급하는 것.", "E2")
        ]),
        "claim_subject_required",
        "claims[1]",
    );
}

#[test]
fn problem_elements_are_background_not_match_rows_differences_or_claim_sources() {
    let f = Fixture::new();
    f.create();
    let elements = json!([{"text":"토양이 마른다","kind":"problem","quotes":["토양이 마르면"]},
        {"text":"건조할 때 물을 공급하는 펌프","kind":"feature","quotes":["토양이 마르면 물을 공급하는 펌프"]}]);
    f.put_ok("elements", &elements);
    f.skip_search();
    let p = f.ok(&["draft", "next", "case"]);
    assert_eq!(p["inputs"]["elements"].as_array().unwrap().len(), 1);
    assert_eq!(p["inputs"]["elements"][0]["id"], "E2");
    let base = matches(&p);
    f.reject("match", &base, "unknown_element", "match[0].element");
    f.put_ok("match", &json!([base[1]]));
    let mut bad = diff();
    bad["differences"][0]["element"] = json!("E1");
    f.reject(
        "difference",
        &bad,
        "invalid_difference_element",
        "difference.differences[0].element",
    );
    f.put_ok("difference", &diff());
    f.put_ok("questions", &json!([]));
    let p = f.ok(&["draft", "next", "case"]);
    assert_eq!(p["inputs"]["elements"].as_array().unwrap().len(), 1);
    f.reject(
        "claims",
        &json!([claim(1, ONE, "E1")]),
        "limitation_without_source",
        "claims[0]",
    );
    let r = f.ok(&["draft", "render", "case", "--out", "review", "--review"]);
    let md = fs::read_to_string(f.dir.path().join(r["review_path"].as_str().unwrap())).unwrap();
    assert!(md.contains("| E1 | 배경(문제) | 토양이 마른다"));
    assert!(!md.contains("남은 차이: 토양이 마른다"));
}

#[test]
fn dish_rack_antecedents_inherit_in_lint_and_put_with_parent_diagnostics() {
    let f = Fixture::new();
    f.put_ok("match", &matches(&f.create()));
    f.put_ok("difference", &diff());
    f.put_ok("questions", &questions());
    let parent = json!({"number":1,"limitations":[{"text":"물받이 트레이 안에서 수위에 따라 상승하는 부표", "source":{"kind":"element","id":"E2"}},{"text":"상기 부표에 연결된 사이펀 관을 포함하는 물받이 장치.","source":{"kind":"element","id":"E2"}}]});
    let child = "제1항에 있어서, 상기 부표가 상승하면 상기 사이펀 관의 끝이 열리는 물받이 장치.";
    f.write(
        "dish.txt",
        &format!(
            "【청구항 1】\n{}\n{}\n【청구항 2】\n{child}\n",
            parent["limitations"][0]["text"].as_str().unwrap(),
            parent["limitations"][1]["text"].as_str().unwrap()
        ),
    );
    assert_eq!(f.ok(&["draft", "lint", "dish.txt"])["valid"], true);
    f.put_ok("claims", &json!([parent, claim(2, child, "E2")]));
    for (wording, diagnostic) in [
        (
            child.replace("상기 부표가", "상기 플런저가"),
            "Parent claims searched: 1",
        ),
        (
            child.replace("제1항에 있어서, ", ""),
            "No parent claims were cited",
        ),
    ] {
        let r = f.put("claims", &json!([parent, claim(2, &wording, "E2")]));
        assert!(issues(&r).iter().any(|e| e["code"] == "missing_antecedent"
            && e["message"].as_str().unwrap().contains(diagnostic)));
    }
}

#[test]
fn matches_reject_invented_quotes_unknown_references_and_missing_cells() {
    let f = Fixture::new();
    let packet = f.create();
    assert_eq!(packet["inputs"]["references"][0]["claims_language"], "en");
    let mut m = matches(&packet);
    m[1]["quote_language"] = json!("en");
    let valid = m.clone();
    m[1]["quote_language"] = json!("ko");
    let errs = issues(&f.put("match", &m));
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0]["code"], "invalid_quote_language");
    m = valid.clone();
    m[1]["quote"] = json!("이 문장은 저장된 청구항에 없습니다.");
    f.reject("match", &m, "unverified_quote", "match[1].quote");
    m = valid.clone();
    m[1]["reference"] = json!("US9999999B2");
    f.reject("match", &m, "unknown_reference", "match[1].reference");
    f.reject("match", &json!([valid[0]]), "missing_cell", "match[E2,");
    f.put_ok("match", &valid);
    let mut no_basis = diff();
    no_basis["differences"][0]["basis"]["quote"] = json!("실제로 말하지 않은 기술 효과");
    f.reject(
        "difference",
        &no_basis,
        "effect_without_basis",
        "difference.differences[0].basis",
    );
    let mut contradicted = valid;
    contradicted[1]["status"] = json!("disclosed");
    f.put_ok("match", &contradicted);
    f.reject(
        "difference",
        &diff(),
        "contradicted_difference",
        "difference.differences[0].element",
    );
}

#[test]
fn put_rejects_each_claim_lint_error_and_unsupported_limitations_without_overwriting() {
    let f = Fixture::new();
    f.put_ok("match", &matches(&f.create()));
    f.put_ok("difference", &diff());
    f.put_ok("questions", &questions());
    let one = claim(1, ONE, "E2");
    let two = claim(2, TWO, "E1");
    let good = json!([one, two]);
    f.put_ok("claims", &good);
    let mut bad_source = good.clone();
    bad_source[0]["limitations"][0]
        .as_object_mut()
        .unwrap()
        .remove("source");
    f.reject(
        "claims",
        &bad_source,
        "limitation_without_source",
        "claims[0].limitations[0].source",
    );
    bad_source[0]["limitations"][0]["source"] = json!({"kind":"answered_question","id":"Q1"});
    f.reject(
        "claims",
        &bad_source,
        "limitation_without_source",
        "claims[0].limitations[0].source",
    );
    f.reject(
        "claims",
        &json!([claim(1, ONE, "E1")]),
        "claim_one_without_difference",
        "claims[0]",
    );
    for (text, code) in [
        ("제2항에 있어서, 펌프가 작동하는 화분.", "self_reference"),
        (
            "제9항에 있어서, 펌프가 작동하는 화분.",
            "missing_claim_reference",
        ),
        (
            "제3항에 있어서, 펌프가 작동하는 화분.",
            "later_claim_reference",
        ),
        (
            "제1항에 있어서, 펌프를 작동시키는 방법.",
            "different_claim_ending",
        ),
        (
            "제1항에 있어서, 상기 밸브를 개방하는 화분.",
            "missing_antecedent",
        ),
        (
            "제1항에 있어서, 수온이 20 ℃ 이상인 화분.",
            "one_sided_range",
        ),
        (
            "제1항에 있어서, 수온이 20 ℃ 이하인 화분.",
            "one_sided_range",
        ),
    ] {
        f.reject(
            "claims",
            &json!([one, claim(2, text, "E1"), claim(3, TWO, "E1")]),
            code,
            "claims[1].limitations[0].text:1:",
        );
    }
    f.reject(
        "claims",
        &json!([
            one,
            two,
            claim(3, "제1항 및 제2항에 있어서, 펌프가 작동하는 화분.", "E1")
        ]),
        "non_alternative_reference",
        "claims[2]",
    );
    let multi = claim(
        3,
        "제1항 내지 제2항 중 어느 한 항에 있어서, 펌프가 작동하는 화분.",
        "E1",
    );
    let via = claim(4, "제3항에 있어서, 펌프가 작동하는 화분.", "E1");
    f.reject(
        "claims",
        &json!([
            one,
            two,
            multi,
            claim(4, "제1항 또는 제3항에 있어서, 펌프가 작동하는 화분.", "E1")
        ]),
        "multiple_on_multiple",
        "claims[3]",
    );
    f.reject(
        "claims",
        &json!([
            one,
            two,
            multi,
            via,
            claim(5, "제1항 또는 제4항에 있어서, 펌프가 작동하는 화분.", "E1")
        ]),
        "multiple_on_multiple",
        "claims[4]",
    );
    let warning = f.put_ok(
        "claims",
        &json!([
            one,
            claim(
                2,
                "제1항에 있어서, 수온이 약 18 ℃ 이상 25 ℃ 이하인 화분.",
                "E1"
            )
        ]),
    );
    assert_eq!(warning["warnings"][0]["code"], "unclear_wording");
    f.reject(
        "claims",
        &json!([
            one,
            two,
            claim(
                3,
                "제2항 내지 제1항 중 어느 한 항에 있어서, 펌프를 가진 화분.",
                "E1"
            )
        ]),
        "invalid_reference_range",
        "claims[2]",
    );
    f.reject(
        "claims",
        &json!([one, claim(3, TWO, "E1")]),
        "nonsequential_claim",
        "claims[1].number",
    );
    f.reject(
        "claims",
        &json!([one, two, claim(2, TWO, "E1")]),
        "claim_number_order",
        "claims[2]",
    );
    f.reject(
        "claims",
        &json!([one,{"number":2,"limitations":[]}]),
        "empty_claim",
        "claims[1]",
    );
    f.reject("claims", &json!([]), "no_claims", "claims");
}

#[test]
fn render_revalidates_records_and_replacing_earlier_steps_resets_dependents() {
    let f = Fixture::new();
    let m = matches(&f.create());
    assert_eq!(
        f.run(&["draft", "render", "case", "--out", "review"])["ok"],
        false
    );
    assert_eq!(
        f.ok(&["draft", "render", "case", "--out", "review", "--review"])["review_path"],
        Path::new("review").join("검토용.md").to_str().unwrap()
    );
    f.put_ok("match", &m);
    f.put_ok("difference", &diff());
    f.put_ok("questions", &questions());
    let mut two = claim(
        2,
        "제1항에 있어서, 상기 펌프가 물통과 화분 사이에 연결된 화분.",
        "E2",
    );
    two["limitations"][0]["source"] = json!({"kind":"answered_question","id":"Q2"});
    f.put_ok("claims", &json!([claim(1, ONE, "E2"), two]));
    let next = f.ok(&["draft", "next", "case"]);
    assert_eq!(next["step"], "spec");
    assert_eq!(next["state"], "ready");
    let rendered = f.ok(&["draft", "render", "case", "--out", "review", "--review"]);
    let md =
        fs::read_to_string(f.dir.path().join(rendered["review_path"].as_str().unwrap())).unwrap();
    for word in [
        "【확인 필요】",
        "사용자 지정",
        "【청구항 2】",
        "비특허문헌",
        "HWPX",
    ] {
        assert!(md.contains(word), "{word}");
    }
    assert!(Path::new(&f.dir.path().join("case/idea.txt")).is_file());
    f.put_ok("match", &m);
    let p = f.ok(&["draft", "next", "case"]);
    assert_eq!(p["step"], "difference");
    assert_eq!(p["stale_answer"], diff());
    let old = f.ok(&["draft", "show", "case", "--step", "claims"]);
    assert_eq!(old["state"], "stale");
    assert_eq!(old["answer"].as_array().unwrap().len(), 2);
    let rendered = f.ok(&[
        "draft",
        "render",
        "case",
        "--out",
        "stale-review",
        "--review",
    ]);
    let md =
        fs::read_to_string(f.dir.path().join(rendered["review_path"].as_str().unwrap())).unwrap();
    assert!(!md.contains("【청구항 2】"));
    let mut tampered: Value = serde_json::from_str(&f.state()).unwrap();
    tampered["references"][0]["claims"][0][1] = json!("위조된 문헌");
    f.write("case/case.json", &tampered.to_string());
    assert_eq!(
        f.run(&["draft", "next", "case"])["error"]["code"],
        "draft_input"
    );
}

#[test]
fn no_verified_reference_cannot_be_passed_as_a_difference() {
    let f = Fixture::new();
    f.ok(&["draft", "new", "--idea", "idea.txt", "--dir", "case"]);
    f.skip_search();
    f.put_ok("match", &json!([]));
    f.put_ok(
        "difference",
        &json!({"closest_reference":null,"differences":[]}),
    );
    assert_eq!(f.ok(&["draft", "next", "case"])["step"], "develop");
    assert_eq!(
        f.ok(&["draft", "develop", "case", "--none"])["state"],
        "development_stop"
    );
    assert_eq!(f.put("claims", &json!([claim(1, ONE, "E2")]))["ok"], false);
    let result = f.ok(&["draft", "render", "case", "--out", "review", "--review"]);
    let md =
        fs::read_to_string(f.dir.path().join(result["review_path"].as_str().unwrap())).unwrap();
    assert!(md.contains("근거가 있는 차이점이 남지 않아 청구항을 작성하지 않습니다."));
}

#[test]
fn lint_accepts_editor_numbering_alternatives_deleted_claims_and_paired_bounds() {
    let f = Fixture::new();
    f.write("claims.txt", "【청구항 1】\n온도 센서와 펌프를 포함하는 화분.\n【청구항 2】\n제1항에 있어서, 압축약제를 담는 용기를 포함하는 화분.\n【청구항 3】\n삭제\n【청구항 4】\n제1항 또는 제2항에 있어서, 상기 펌프를 5초 이상 10초 이하로 작동시키는 화분.\n");
    let lint = f.ok(&["draft", "lint", "claims.txt"]);
    assert_eq!(lint, json!({"valid":true,"warnings":[]}));
    f.write("claims.txt", "【청구항 1】 상한센서부와 하한센서부를 포함하는 화분.\n【청구항 2】 제1항에 있어서, 상기 각 센서부가 작동하는 화분.\n【청구항 3】 제1항에 있어서, 5초 이상\n10초 미만 동안 표시하는 화분.\n【청구항 4】 제1항, 제2항 또는 제3항에 있어서, 펌프를 포함하는 화분.\n");
    assert_eq!(
        f.ok(&["draft", "lint", "claims.txt"]),
        json!({"valid":true,"warnings":[]})
    );
    f.write("claims.txt", "【청구항 1】 펌프를 포함하는 화분.\n【청구항 2】 삭제\n【청구항 3】 제2항에 있어서, 펌프를 감싸는 화분.\n");
    let issues = issues(&f.run(&["draft", "lint", "claims.txt"]));
    assert_eq!(issues[0]["code"], "missing_claim_reference");
    assert!(issues[0]["location"]
        .as_str()
        .unwrap()
        .starts_with("line 3 (claim 3)"));
}

#[test]
fn korean_particles_and_cross_category_citations() {
    let f = Fixture::new();
    let base = "【청구항 1】 목표유량까지 밸브를 열고 상기 목표유량으로 물을 보내는 제어 방법.\n";
    f.write(
        "claims.txt",
        &format!("{base}【청구항 2】 제1항의 제어 방법을 수행하는 명령을 저장한 기록매체.\n"),
    );
    let lint = f.ok(&["draft", "lint", "claims.txt"]);
    assert_eq!(lint["warnings"][0]["code"], "cross_category_reference");
    f.write(
        "claims.txt",
        &format!("{base}【청구항 2】 제1항에 있어서, 물을 보내기 위한 명령을 저장한 기록매체.\n"),
    );
    assert_eq!(
        issues(&f.run(&["draft", "lint", "claims.txt"]))[0]["code"],
        "different_claim_ending"
    );
}

fn spec_fixture(f: &Fixture) -> Value {
    let m = matches(&f.create());
    f.put_ok("match", &m);
    f.put_ok("difference", &diff());
    f.put_ok("questions", &questions());
    f.put_ok("claims", &json!([claim(1, ONE, "E2")]));
    json!({"title":"화분 및 급수 방법","title_en":"Flowerpot and Watering Method","field":"이 발명은 화분의 급수 기술에 관한 것이다.","background":"종래 화분은 수동으로 물을 공급한다.",
        "prior_art":[REF],"problem":"토양에 물을 공급한다.","solution":"센서 신호에 따라 펌프를 작동시킨다.","effects":[{"claim":1,"limitation":1,"feature":"펌프를 작동시키는","text":"토양에 물을 공급한다."}],
        "figures":[{"number":1,"description":"화분의 급수 경로를 나타낸 블록도이다.","numerals":[10,20]}],
        "detail":["햇빛 센서(10)와 펌프(20)가 화분의 토양에 물을 공급한다."],
        "numerals":[{"number":10,"part":"햇빛 센서"},{"number":20,"part":"펌프"}],
        "claim_terms":[{"claim":1,"limitation":1,"terms":["햇빛 센서","펌프","화분","토양"],"paragraphs":[1]}]})
}

fn drawing_fixture() -> Value {
    json!([{"number":1,"kind":"block_diagram","nodes":[{"id":"sensor","numeral":10},{"id":"pump","numeral":20}],"edges":[{"from":"sensor","to":"pump"}]}])
}

#[test]
fn e_266_spec_put_requires_an_english_title_without_hangul() {
    let f = Fixture::new();
    let spec = spec_fixture(&f);
    let next = f.ok(&["draft", "next", "case"]);
    assert!(next["output_schema"]["required"]
        .as_array()
        .unwrap()
        .contains(&json!("title_en")));
    let mut missing = spec.clone();
    missing.as_object_mut().unwrap().remove("title_en");
    f.reject("spec", &missing, "E-266", "spec.title_en");
    for title in [
        "Watering Method 급수",
        "Test ㅎ",
        "{Watering Method}",
        "Watering\nMethod",
        " ",
    ] {
        let mut invalid = spec.clone();
        invalid["title_en"] = json!(title);
        f.reject("spec", &invalid, "E-266", "spec.title_en");
    }
    f.put_ok("spec", &spec);
    assert_eq!(f.ok(&["draft", "next", "case"])["step"], "drawings");
}

#[test]
fn spec_rejects_missing_sections_claim_terms_duplicate_or_undrawn_numerals_and_unknown_art() {
    let f = Fixture::new();
    let spec = spec_fixture(&f);
    let packet = f.ok(&["draft", "next", "case"]);
    let prompt = packet["instructions"].as_str().unwrap();
    for text in [
        "publication ID only",
        "copy each claim_terms term",
        "appears literally in at least one of the cited detail paragraphs",
    ] {
        assert!(prompt.contains(text));
    }
    let mut invalid = spec.clone();
    invalid["prior_art"][0] = json!(format!("{REF} (2022-02-01)"));
    f.reject("spec", &invalid, "invalid_citation", "spec.prior_art[0]");
    invalid = spec.clone();
    invalid["claim_terms"][0]["terms"][0] = json!("토양 수분 센서");
    f.reject(
        "spec",
        &invalid,
        "term_not_in_claim",
        "spec.claim_terms[0].terms[0]",
    );
    invalid = spec.clone();
    invalid["effects"] = json!(" ");
    f.reject("spec", &invalid, "missing_section", "spec.effects");
    invalid = spec.clone();
    invalid["effects"][0]["feature"] = json!("잎 두께 센서");
    f.reject(
        "spec",
        &invalid,
        "unlinked_effect",
        "spec.effects[0].feature",
    );
    invalid = spec.clone();
    invalid["claim_terms"][0]["paragraphs"] = json!([]);
    f.reject(
        "spec",
        &invalid,
        "limitation_without_passage",
        "spec.claim_terms[0].paragraphs",
    );
    invalid = spec.clone();
    invalid["detail"]
        .as_array_mut()
        .unwrap()
        .push(json!("화분을 지지한다."));
    invalid["claim_terms"][0]["paragraphs"] = json!([2]);
    f.reject(
        "spec",
        &invalid,
        "limitation_without_passage",
        "spec.claim_terms[0].terms",
    );
    invalid = spec.clone();
    invalid["detail"][0] = json!("햇빛 센서(10)와 펌프(20)가 화분에 물을 공급한다.");
    f.reject(
        "spec",
        &invalid,
        "claim_term_absent",
        "spec.claim_terms[0].terms[3]",
    );
    invalid = spec.clone();
    invalid["numerals"]
        .as_array_mut()
        .unwrap()
        .push(json!({"number":10,"part":"온도 센서"}));
    f.reject(
        "spec",
        &invalid,
        "duplicate_numeral",
        "spec.numerals[2].number",
    );
    invalid = spec.clone();
    invalid["figures"][0]["numerals"] = json!([10]);
    f.reject(
        "spec",
        &invalid,
        "numeral_missing_from_drawings",
        "spec.numerals[1].number",
    );
    invalid = spec.clone();
    invalid["prior_art"][0] = json!("KR100123456B1");
    f.reject("spec", &invalid, "invalid_citation", "spec.prior_art[0]");
    for field in ["field", "background", "problem", "solution"] {
        let mut fragment = spec.clone();
        fragment[field] = json!("물을 고정하는 구조.");
        f.reject(
            "spec",
            &fragment,
            "spec_sentence_required",
            &format!("spec.{field}"),
        );
    }
    let mut fragment = spec.clone();
    fragment["figures"][0]["description"] = json!("화분의 블록도");
    f.reject(
        "spec",
        &fragment,
        "spec_sentence_required",
        "spec.figures[0].description",
    );
    fragment = spec.clone();
    fragment["effects"][0]["text"] = json!("누수 감소.");
    f.reject(
        "spec",
        &fragment,
        "spec_sentence_required",
        "spec.effects[0].text",
    );
    let mut cites = spec.clone();
    cites["detail"][0] = json!("제2항에서 햇빛 센서(10)와 펌프(20)가 화분의 토양에 물을 공급한다.");
    assert_eq!(
        f.put_ok("spec", &cites)["warnings"][0]["code"],
        "detail_claim_reference"
    );
    invalid = spec.clone();
    invalid["background"] = json!("특허문헌 KR102640943B1은 이런 구성을 설명한다.");
    f.reject("spec", &invalid, "invalid_citation", "spec.background@");
    invalid = spec.clone();
    invalid["detail"][0] = json!("온도 센서(10)와 펌프(20)가 화분의 토양에 물을 공급한다.");
    f.reject("spec", &invalid, "numeral_part_mismatch", "spec.detail[0]@");
    f.put_ok("spec", &spec);
    assert_eq!(f.ok(&["draft", "next", "case"])["step"], "drawings");
}

#[test]
fn drawings_require_a_round_trip_numeral_inventory_and_abstract_checks_the_figure() {
    let f = Fixture::new();
    let spec = spec_fixture(&f);
    f.put_ok("spec", &spec);
    let good = drawing_fixture();
    let packet = f.ok(&["draft", "next", "case"]);
    let properties = &packet["output_schema"]["items"]["properties"];
    assert_eq!(properties["nodes"]["minItems"], 1);
    assert_eq!(properties["nodes"]["maxItems"], 8);
    assert_eq!(
        properties["nodes"]["items"]["properties"]["label"]["maxLength"],
        36
    );
    assert_eq!(
        properties["edges"]["items"]["properties"]["label"]["maxLength"],
        4
    );
    let mut duplicate = good.clone();
    duplicate[0]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"check","label":"검사"}));
    duplicate[0]["edges"] = json!([{"from":"sensor","to":"pump","label":"예"},{"from":"check","to":"pump","label":"예"}]);
    f.reject(
        "drawings",
        &duplicate,
        "duplicate_incoming_label",
        "drawings[0].edges[1]",
    );
    let mut bad = good.clone();
    bad[0]["nodes"][0]["numeral"] = json!(30);
    f.reject(
        "drawings",
        &bad,
        "drawing_numeral_not_defined",
        "drawings[0].nodes[0].numeral",
    );
    bad = good.clone();
    bad[0]["nodes"][1] = json!({"id":"pump","label":"펌프"});
    f.reject(
        "drawings",
        &bad,
        "numeral_missing_from_drawing",
        "drawings[0].nodes",
    );
    bad = good.clone();
    bad[0]["nodes"][1]["label"] = json!("수조");
    f.reject(
        "drawings",
        &bad,
        "numeral_part_mismatch",
        "drawings[0].nodes[1].label",
    );
    let mut side = good.clone();
    for i in 1..=3 {
        side[0]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":format!("side{i}"),"label":format!("가지 {i}")}));
        side[0]["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!({"from":"sensor","to":format!("side{i}"),"label":format!("곁{i}")}));
    }
    side[0]["edges"][0]["label"] = json!("직진");
    let errs = issues(&f.put("drawings", &side));
    assert!(errs.iter().any(|e| e["code"] == "drawing_side_branches"
        && e["message"].as_str().unwrap().contains("sensor")));
    side[0]["edges"].as_array_mut().unwrap().pop();
    f.put_ok("drawings", &side); // Two side branches plus one direct labelled edge.
    let mut parts_in_flow = good.clone();
    parts_in_flow[0]["kind"] = json!("flowchart");
    assert_eq!(
        f.put_ok("drawings", &parts_in_flow)["warnings"][0]["code"],
        "flowchart_parts"
    );
    f.put_ok("drawings", &good);
    assert_eq!(f.ok(&["draft", "next", "case"])["step"], "abstract");
    f.reject(
        "abstract",
        &json!({"summary":"토양에 물을 공급하는 화분.","representative_figure":2}),
        "unknown_representative_figure",
        "abstract.representative_figure",
    );
    let over = f.put_ok(
        "abstract",
        &json!({"summary":"물".repeat(401),"representative_figure":1}),
    );
    assert_eq!(over["warnings"][0]["code"], "abstract_over_400");
    let short = f.put_ok(
        "abstract",
        &json!({"summary":"토양에 물을 공급하는 화분.","representative_figure":1}),
    );
    assert_eq!(short["warnings"], json!([]));
    let ready = f.ok(&["draft", "next", "case"]);
    assert_eq!(ready["state"], "review_ready");
    assert_eq!(
        ready["commands"]["render"],
        json!(["patgr", "draft", "render", "case", "--out", "output"])
    );
    assert_eq!(ready["commands"]["review_only"][6], "--review");
    f.put_ok("claims", &json!([claim(1, ONE, "E2")]));
    let status = f.ok(&["draft", "status", "case"]);
    for step in ["spec", "drawings", "abstract"] {
        assert!(status["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["step"] == step && s["state"] == "stale"));
    }
    let next = f.ok(&["draft", "next", "case"]);
    assert_eq!(next["step"], "spec");
    let retained = next["stale_answer"].clone();
    assert_eq!(retained["detail"], spec["detail"]);
    assert_eq!(
        f.run(&["draft", "render", "case", "--out", "stale-full"])["ok"],
        false
    );
    f.put_ok("spec", &retained);
    assert_eq!(
        f.ok(&["draft", "next", "case"])["stale_answer"][0]["number"],
        1
    );
    assert_eq!(
        f.ok(&["draft", "show", "case", "--step", "spec"])["state"],
        "active"
    );
}

#[test]
fn method_flow_accepts_numbered_or_unnumbered_steps_and_two_labelled_exits() {
    let f = Fixture::new();
    let mut spec = spec_fixture(&f);
    spec["figures"][0]["numerals"] = json!([]);
    spec["numerals"] = json!([]);
    spec["detail"] = json!(["햇빛 센서와 펌프가 화분의 토양에 물을 공급한다."]);
    f.put_ok("spec", &spec);
    let mut flow = json!([{"number":1,"kind":"flowchart","nodes":[
        {"id":"test","label":"토양이 건조한가?","shape":"decision","step_numeral":"S100"},
        {"id":"water","label":"물을 공급","step_numeral":"S200"},
        {"id":"wait","label":"다음 측정까지 대기"}],"edges":[
        {"from":"test","to":"water","label":"예"},{"from":"test","to":"wait","label":"아니오"}]}]);
    assert_eq!(f.put_ok("drawings", &flow)["warnings"], json!([]));
    let mut bad = flow.clone();
    bad[0]["edges"][1]["label"] = Value::Null;
    f.reject("drawings", &bad, "decision_exits", "drawings[0].nodes[0]");
    for n in flow[0]["nodes"].as_array_mut().unwrap() {
        n.as_object_mut().unwrap().remove("step_numeral");
    }
    assert_eq!(f.put_ok("drawings", &flow)["warnings"], json!([]));
}

#[test]
fn form_intake_scope_and_unparsed_search_receipts_reach_a_grounded_review() {
    let f = Fixture::new();
    let mut disclosure = include_str!("fixtures/disclosure-workshop-nozzle.txt").to_owned();
    for i in 1..=179 {
        disclosure.push_str(&format!("양식 예비란 {i:03} / 확인자: (빈칸)\n"));
    }
    assert!(disclosure.len() >= 8000);
    f.write("form.txt", &disclosure);
    let new = f.ok(&[
        "draft",
        "new",
        "--idea",
        "form.txt",
        "--dir",
        "case",
        "--date",
        "2025-01-01",
    ]);
    let hash = new["status"]["input_hash"].clone();
    let packet = f.ok(&["draft", "next", "case"]);
    assert_eq!(packet["step"], "elements");
    assert_eq!(packet["output_schema"]["maxItems"], 12);
    assert_eq!(packet["inputs"]["idea"], disclosure);
    let dwell = "제어부는 연결관이 보관 각도 범위에 연속으로 머문 시간을 확인한다.";
    let reset = "각도 범위를 벗어나면 연속 체류 시간을 0으로 되돌려 순간적인 자세 변화를 걸러낸다.";
    let e1 = json!({"text":"연속 체류로 보관 상태를 확인하는 제어","quotes":[dwell,"제어부는 체류 조건이 충족될 때에만 보관 상태로 확정하고 차단부를 닫는다."]});
    f.reject(
        "elements",
        &json!([{"text":"임의 제어","quotes":["이 문구는 원문에 없음"]}]),
        "unverified_element_quote",
        "elements[0].quotes",
    );
    f.reject(
        "elements",
        &json!(vec![e1.clone(); 13]),
        "invalid_elements",
        "elements",
    );
    let elements = json!([e1,{"text":"범위를 벗어나면 체류 시간 초기화","quotes":[reset]}]);
    f.put_ok("elements", &elements);
    assert_eq!(
        fs::read_to_string(f.dir.path().join("case/idea.txt")).unwrap(),
        disclosure
    );
    assert_eq!(f.ok(&["draft", "status", "case"])["input_hash"], hash);
    f.put_ok("search",&search_rows(json!([
        {"id":"BRPI0406949A","round":1,"near":true,"read":"unread","decision":"kept","reason":"공개번호 형식 재확인 필요"},
        {"id":REF,"round":1,"near":true,"read":"claims","decision":"kept","reason":"회전 연결관의 보관 자세 기재"}
    ])));
    let p = f.ok(&["draft", "next", "case"]);
    assert_eq!(p["inputs"]["elements"].as_array().unwrap().len(), 2);
    assert_eq!(p["inputs"]["references"].as_array().unwrap().len(), 1);
    assert!(f.state().contains("문헌 ID 형식 미인식"));
    let text = p["inputs"]["references"][0]["claims"][0][1]
        .as_str()
        .unwrap();
    let snippet = text
        .split_whitespace()
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    f.put_ok("match",&json!([
        {"element":"E1","reference":REF,"status":"partial","claim":1,"quote":snippet,"reason":"회전 연결 구조는 있으나 체류 시간에 따른 차단은 없음"},
        {"element":"E2","reference":REF,"status":"missing","reason":"체류 시간의 초기화가 보이지 않음"}
    ]));
    f.put_ok("difference",&json!({"closest_reference":REF,"differences":[
        {"element":"E1","effect":"순간 자세 변화에 의한 흡입 차단을 막음","basis":{"kind":"idea","quote":dwell}},
        {"element":"E2","effect":"벗어난 자세의 시간을 누적하지 않음","basis":{"kind":"idea","quote":reset}}]}));
    f.ok(&["draft", "develop", "case", "--none"]);
    assert!(f.ok(&["draft", "next", "case"])["instructions"]
        .as_str()
        .unwrap()
        .contains("processor-and-memory"));
    f.put_ok("questions",&json!([{"id":"Q1","question":"프로세서와 메모리 및 기록매체를 구현에 사용하는가?","answer":null}]));
    let p = f.ok(&["draft", "next", "case"]);
    assert!(p["instructions"]
        .as_str()
        .unwrap()
        .contains("one level above"));
    assert_eq!(
        p["output_schema"]["properties"]["scope"]["required"],
        json!(["function", "reference_check", "rejected"])
    );
    let mut claims = json!({"scope":{"function":"순간 자세 변화와 지속 보관 상태를 구별한다.","reference_check":"대조한 문헌의 연결관은 두 자세를 갖지만 체류 판정은 확인되지 않는다.","rejected":[{"wording":"사용 및 보관 자세 사이에서 이동하는 연결관","reference":"BRPI0406949A","reason":"청구항 1에 나타난 회전 연결관"}]},
        "claims":[claim(1,"연결관이 보관 각도 범위에 연속으로 머무는 체류 조건이 충족될 때 차단부를 닫는 청소기 흡입구.","E1"),claim(2,"제1항에 있어서, 연결관의 각도가 보관 각도 범위를 벗어나면 연속 체류 시간을 초기화하는 청소기 흡입구.","E2")]});
    f.reject(
        "claims",
        &claims,
        "unverified_scope_rejection",
        "scope.rejected[0]",
    );
    claims["scope"]["rejected"][0]["reference"] = json!(REF);
    f.put_ok("claims", &claims);
    let p = f.ok(&["draft", "next", "case"]);
    for instruction in [
        "at least one alternative",
        "technical effect of each dependent",
        "36 characters",
        "1–8 nodes",
    ] {
        assert!(p["instructions"].as_str().unwrap().contains(instruction));
    }
    assert_eq!(
        p["output_schema"]["properties"]["figures"]["items"]["properties"]["numerals"]["minItems"],
        0
    );
    let review = f.ok(&["draft", "render", "case", "--out", "report", "--review"]);
    let md =
        fs::read_to_string(f.dir.path().join(review["review_path"].as_str().unwrap())).unwrap();
    assert!(
        md.contains("독립항 반영 여부 결정 (E2)")
            && md.contains("종속항에만 반영됨")
            && !md.contains("독립항 반영 여부 결정 (E1)")
    );
    assert!(
        md.contains("채택하지 않은 넓은 표현") && md.contains("BRPI0406949A") && md.contains(dwell)
    );
    assert!(
        md.contains("planter moisture pump")
            && !md.contains("실행한 검색 기록 없음")
            && !md.contains("식별자로 직접 지정된 문헌만 조회")
    );
    f.put_ok("elements", &elements);
    assert_eq!(f.ok(&["draft", "next", "case"])["step"], "search");
    assert!(f.ok(&["draft", "status", "case"])["references"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn development_checks_search_quote_choice_and_origin_before_reopening_match() {
    let f = Fixture::new();
    let p = f.create();
    let base = matches(&p);
    let quote = p["inputs"]["references"][0]["claims"][0][1]
        .as_str()
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    f.put_ok("match", &base);
    f.put_ok(
        "difference",
        &json!({"closest_reference":REF,"differences":[]}),
    );
    assert_eq!(f.ok(&["draft", "next", "case"])["step"], "develop");
    let candidate = |id, change, blocked| json!({"id":id,"element":"E2","change":change,"problem":"순간 신호로 잘못 기동한다.","mechanism":"조건이 유지되는지 확인한다.","reason":"비교 청구항의 구성과 대비한다.","test":"잘못 기동하는 횟수를 비교한다.","source":{"kind":"agent_proposal"},"queries":[{"engine":"Google Patents","text":"moisture pump planter","language":"en","round":1,"at":"2025-02-03T01:05:00Z"}],"nearest":{"reference":REF,"claim":1,"quote":quote},"blocked":blocked});
    let options = json!([
        candidate("D1", "대조안", true),
        candidate("D2", "연속 건조 측정으로 펌프를 기동하는 화분", false),
        candidate("D3", "미선택 다른 기구", false)
    ]);
    let mut bad = options.clone();
    bad[0]["queries"] = json!([]);
    f.reject(
        "develop",
        &bad,
        "unsearched_development",
        "develop[0].queries",
    );
    bad = options.clone();
    bad[0]["nearest"]["quote"] = json!("not in this claim");
    f.reject(
        "develop",
        &bad,
        "unverified_development_quote",
        "develop[0].nearest.quote",
    );
    bad = options.clone();
    bad[0]["source"] = json!({"kind":"disclosure","quote":"원문에 없는 제안"});
    f.reject("develop", &bad, "development_source", "develop[0].source");
    f.put_ok("develop", &options);
    assert_eq!(f.ok(&["draft", "next", "case"])["state"], "inventor_choice");
    let old = f.state();
    let before: Value = serde_json::from_str(&old).unwrap();
    assert_eq!(before["elements"].as_array().unwrap().len(), 2);
    f.write(
        "note.txt",
        "[시험 모의 선택] 연속 두 측정값이 모두 건조이면 제어기가 급수하도록 구현할 수 있습니다.\n",
    );
    assert_eq!(
        f.run(&["draft", "develop", "case", "--accept", "D1", "--note", "note.txt"])["ok"],
        false
    );
    assert_eq!(
        f.run(&["draft", "develop", "case", "--accept", "D2"])["ok"],
        false
    );
    assert_eq!(f.state(), old);
    assert_eq!(
        f.ok(&["draft", "develop", "case", "--accept", "D2", "--note", "note.txt"])["step"],
        "match"
    );
    let mut cells = base;
    cells.as_array_mut().unwrap().push(
        json!({"element":"E3","reference":REF,"status":"missing","reason":"새 기동 조건 미확인"}),
    );
    f.put_ok("match", &cells);
    let mut diff = json!({"closest_reference":REF,"differences":[{"element":"E3","effect":"짧은 신호에 기동하지 않음","basis":{"kind":"developed","candidate":"D3"}}]});
    f.reject(
        "difference",
        &diff,
        "effect_without_basis",
        "difference.differences[0]",
    );
    diff["differences"][0]["basis"]["candidate"] = json!("D2");
    f.put_ok("difference", &diff);
    f.put_ok("questions", &json!([]));
    let p = f.ok(&["draft", "next", "case"]);
    assert_eq!(p["inputs"]["accepted_development"][0]["candidate"], "D2");
    assert!(!p.to_string().contains("미선택 다른 기구"));
    f.put_ok(
        "claims",
        &json!([claim(
            1,
            "두 번 연속 건조 측정을 확인한 뒤 펌프를 기동하는 화분.",
            "E3"
        )]),
    );
    let r = f.ok(&["draft", "render", "case", "--out", "report", "--review"]);
    let md = fs::read_to_string(f.dir.path().join(r["review_path"].as_str().unwrap())).unwrap();
    assert!(
        md.contains("D1 (기존 문헌에 있음)")
            && md.contains("D2 (선택 (E3))")
            && md.contains("시험 모의 선택")
            && md.contains("AI 제안")
    );
}

#[test]
fn search_checks_the_log_fetches_keeps_and_restores_drops() {
    let f = Fixture::new();
    f.ok(&[
        "draft",
        "new",
        "--idea",
        "idea.txt",
        "--date",
        "2025-01-01",
        "--dir",
        "case",
    ]);
    assert_eq!(f.ok(&["draft", "next", "case"])["step"], "search");
    let good = json!({"queries":[{"engine":"Google Patents","text":"화분 펌프","language":"ko","round":1,"at":"2025-02-03T01:05:00Z"}],
        "candidates":[{"id":REF,"round":1,"decision":"kept","reason":"청구항을 비교한다."},
        {"id":RESTORE,"round":1,"decision":"dropped","read":"abstract","reason":"먼 분야라서 우선 제외한다."}],
        "not_searched":[{"engine":"J-PlatPat","reason":"이 테스트에서 요청하지 않았다."}],"stop_reason":"더 가까운 문헌 없음"});
    let mut bad = good.clone();
    bad["queries"][0]["round"] = json!(7);
    f.reject(
        "search",
        &bad,
        "invalid_search_round",
        "search.queries[0].round",
    );
    bad = good.clone();
    bad["queries"][0]["text"] = json!(IDEA);
    f.reject("search", &bad, "whole_idea_query", "search.queries[0].text");
    bad = good.clone();
    bad["candidates"][0]["reason"] = json!("");
    f.reject(
        "search",
        &bad,
        "missing_search_reason",
        "search.candidates[0].reason",
    );
    f.put_ok("search", &good);
    let packet = f.ok(&["draft", "next", "case"]);
    assert_eq!(packet["inputs"]["references"].as_array().unwrap().len(), 1);
    f.put_ok("match", &matches(&packet));
    assert_eq!(
        f.ok(&["draft", "restore", "case", "--reference", RESTORE])["restored"],
        true
    );
    let packet = f.ok(&["draft", "next", "case"]);
    assert_eq!(packet["step"], "match");
    assert_eq!(packet["inputs"]["references"].as_array().unwrap().len(), 2);
    let again = f.ok(&["draft", "restore", "case", "--reference", RESTORE]);
    assert_eq!(again["restored"], false);
    let review = f.ok(&["draft", "render", "case", "--out", "report", "--review"]);
    let md =
        fs::read_to_string(f.dir.path().join(review["review_path"].as_str().unwrap())).unwrap();
    assert!(md.contains("화분 펌프") && md.contains("제외 후 복원") && md.contains("J-PlatPat"));
}

#[test]
fn claim_ladder_rejects_inherited_verbatim_limitation_and_reports_unused_disclosure() {
    let f = Fixture::new();
    f.put_ok("match", &matches(&f.create()));
    let mut differences = diff();
    differences["differences"].as_array_mut().unwrap().push(json!({"element":"E1","effect":"햇빛을 감지한다.","basis":{"kind":"idea","quote":"햇빛을 감지하는 센서"}}));
    f.put_ok("difference", &differences);
    f.put_ok("questions", &questions());
    let one = claim(1, ONE, "E2");
    let repeat = claim(
        2,
        "제1항에 있어서, 토양이 마르면 상기 펌프를 작동시키는 화분.",
        "E2",
    );
    f.reject(
        "claims",
        &json!([one, repeat]),
        "repeated_parent_limitation",
        "claims[1].limitations[0].text",
    );
    let pass = f.put_ok("claims", &json!([one]));
    for code in ["unused_answer", "unused_difference"] {
        assert!(pass["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == code));
    }
}

const CN: &str = "CN207541452U";
const JP: &str = "JP2010099062A";

fn search_rows(candidates: Value) -> Value {
    json!({"queries":[{"engine":"Google Patents","text":"planter moisture pump","language":"en","round":1,"at":"2025-02-03T01:05:00Z"}],"candidates":candidates,
        "not_searched":[],"stop_reason":"테스트 후보만 검토"})
}

fn transcript() -> Value {
    json!({"url":"https://patents.example.test/zh/claims","at":"2025-01-02T01:02:03+09:00","publication_date":"2018-06-26","date_url":"https://patents.example.test/record",
        "language":"zh","translation_language":"en","claims":[{"number":1,"text":"土壤湿度传感器控制水泵","translation":"soil sensor controls pump"}]})
}

#[test]
fn near_foreign_candidates_cannot_be_dropped_for_access_and_keep_google_bilingual_claims() {
    let f = Fixture::new();
    f.ok(&[
        "draft",
        "new",
        "--idea",
        "idea.txt",
        "--dir",
        "case",
        "--date",
        "2025-01-01",
    ]);
    let mut row = json!({"id":RESTORE,"round":1,"near":false,"read":"unread","decision":"dropped","reason":"placeholder"});
    for reason in [
        "not in the US index",
        "could not read the claims",
        "색인에 없음",
        "청구항 원문 재현 미확인",
        "M4 오프라인 저장본 밖",
    ] {
        row["reason"] = json!(reason);
        f.reject(
            "search",
            &search_rows(json!([row])),
            "drop_for_access_or_proximity",
            "search.candidates[0].reason",
        );
    }
    row["near"] = json!(true);
    row["reason"] = json!("다른 장치로 보인다.");
    f.reject(
        "search",
        &search_rows(json!([row])),
        "drop_for_access_or_proximity",
        "search.candidates[0].reason",
    );
    row["decision"] = json!("kept");
    let status = f.put_ok("search", &search_rows(json!([row])));
    assert_eq!(status["status"]["references"][0]["provider"], "google");
    let packet = f.ok(&["draft", "next", "case"]);
    let r = &packet["inputs"]["references"][0];
    assert_eq!(r["publication_date"], "20160330");
    assert_eq!(r["claim_details"]["language"], "en");
    assert_eq!(r["claim_details"]["also"]["language"], "de");
    assert!(r["claim_details"]["also"]["claims"][0][1]
        .as_str()
        .unwrap()
        .contains("System zum automatischen Erkennen"));
}

#[test]
fn offline_search_claims_text_replays_literal_quotes_and_reports_only_read_candidates() {
    let f = Fixture::new();
    f.ok(&[
        "draft",
        "new",
        "--idea",
        "idea.txt",
        "--dir",
        "case",
        "--offline",
        "--date",
        "2025-01-01",
    ]);
    let search = search_rows(json!([
        {"id":CN,"round":1,"near":true,"read":"claims","decision":"kept","reason":"센서·급수 계통이 가깝다.","claims_text":transcript()},
        {"id":JP,"round":1,"near":true,"read":"unread","decision":"kept","reason":"원문 미확인"},
        {"id":REF,"round":1,"near":false,"read":"abstract","decision":"dropped","reason":"요약에서 주제가 다르다."},
        {"id":RESTORE,"round":1,"near":false,"read":"unread","decision":"dropped","reason":"제목만 읽음"}
    ]));
    for field in ["at", "date_url", "publication_date", "language", "url"] {
        let mut bad = search.clone();
        bad["candidates"][0]["claims_text"][field] = json!("");
        f.reject(
            "search",
            &bad,
            "invalid_claims_text",
            "search.candidates[0].claims_text",
        );
    }
    let status = f.put_ok("search", &search);
    let refs = &status["status"]["references"];
    assert_eq!(refs[0]["claims_fetch"], "agent_recorded");
    assert_eq!(refs[0]["comparable"], true);
    assert_eq!(refs[1]["comparable"], false);
    let rows = json!([
        {"element":"E1","reference":CN,"status":"partial","claim":1,"quote":"土壤湿度传感器","quote_language":"zh","reason":"원문"},
        {"element":"E2","reference":CN,"status":"partial","claim":1,"quote":"controls pump","quote_language":"en","reason":"번역문"},
        {"element":"E1","reference":JP,"status":"missing","reason":"읽지 못함"},
        {"element":"E2","reference":JP,"status":"missing","reason":"읽지 못함"}
    ]);
    let mut bad = rows.clone();
    bad[1]["quote_language"] = json!("zh");
    f.reject("match", &bad, "unverified_quote", "match[1].quote");
    bad[1]["quote_language"] = json!("ja");
    f.reject(
        "match",
        &bad,
        "invalid_quote_language",
        "match[1].quote_language",
    );
    f.put_ok("match", &rows);
    let mut difference = diff();
    difference["closest_reference"] = json!(CN);
    f.put_ok("difference", &difference);
    f.put_ok("questions", &questions());
    let result = f.ok(&["draft", "render", "case", "--out", "report", "--review"]);
    let md =
        fs::read_to_string(f.dir.path().join(result["review_path"].as_str().unwrap())).unwrap();
    let first = md.split("## 발명 요소").next().unwrap();
    for text in [
        "가장 가까운 비교 문헌: CN207541452U",
        "남은 차이:",
        "미답변 질문: 센서가",
        "미검토 근접 문헌",
        JP,
    ] {
        assert!(first.contains(text), "{text}");
    }
    assert!(!md.contains(RESTORE));
    assert_eq!(md.matches(JP).count(), 1);
    assert!(md.contains("청구항·요약을 읽지 않은 후보 2건"));
    assert!(md.contains("요약에서 주제가 다르다."));
    for text in [
        "https://patents.example.test/zh/claims",
        "https://patents.example.test/record",
        "2025-01-02T01:02:03+09:00",
    ] {
        assert!(md.contains(text));
    }
    assert_eq!(
        md.lines()
            .filter(|line| line.starts_with("| E")
                && line.contains(CN)
                && line.contains("에이전트 채록 · patgr 미수집"))
            .count(),
        2
    );
    assert!(md.contains("[zh] 土壤湿度传感器") && md.contains("[en] controls pump"));
    assert!(f.state().contains(RESTORE));
}

#[test]
fn translation_with_no_embedded_original_joins_the_paced_localized_page_by_identity_and_date() {
    let f = Fixture::new();
    let db = rusqlite::Connection::open(f.dir.path().join("cache/patgr/cache.db")).unwrap();
    let make_page = |date: &str, translation: &str, claim: &str| {
        format!(
            r#"<span itemprop="title">Test planter</span>
      <dd itemprop="publicationNumber">{CN}</dd><time itemprop="publicationDate">{date}</time>{translation}
      <section itemprop="claims"><div class="claim" num="1"><div class="claim-text">{claim}</div></div></section>"#
        )
    };
    let en = make_page(
        "2018-06-26",
        r#"<aside><span itemprop="translatedLanguage">Chinese</span></aside>"#,
        "soil moisture sensor",
    );
    let insert = |op, key, page: &str| {
        db.execute(
            "INSERT OR REPLACE INTO responses VALUES ('google',?1,?2,1700000000,1800000000,?3)",
            rusqlite::params![op, key, page],
        )
        .unwrap()
    };
    insert("document", CN, &en);
    insert(
        "document_original",
        "CN207541452U/zh",
        &make_page("2018-06-25", "", "土壤湿度传感器"),
    );
    let cmd = |dir, offline: bool| {
        let mut args = vec![
            "draft",
            "new",
            "--idea",
            "idea.txt",
            "--dir",
            dir,
            "--reference",
            CN,
        ];
        if offline {
            args.push("--offline");
        }
        f.ok(&args)
    };
    assert_eq!(
        cmd("bad-date", false)["status"]["references"][0]["claims_fetch"],
        "original_claims_unavailable"
    );
    insert(
        "document_original",
        "CN207541452U/zh",
        &make_page("2018-06-26", "", "土壤湿度传感器"),
    );
    assert_eq!(
        cmd("offline-case", true)["status"]["references"][0]["comparable"],
        false
    );
    assert_eq!(
        cmd("case", false)["status"]["references"][0]["publication_date"],
        "20180626"
    );
    let snapshot: Value = serde_json::from_str(&f.state()).unwrap();
    let r = &snapshot["references"][0];
    assert_eq!(r["claims"], json!([[1, "soil moisture sensor"]]));
    assert_eq!(
        r["claim_details"]["also"]["claims"],
        json!([[1, "土壤湿度传感器"]])
    );
}

#[test]
fn claims_text_flag_is_fallback_not_an_override_and_an_online_claimless_page_can_use_it() {
    let f = Fixture::new();
    f.write("text.json", &transcript().to_string());
    let db = rusqlite::Connection::open(f.dir.path().join("cache/patgr/cache.db")).unwrap();
    db.execute(
        "INSERT INTO responses VALUES ('google','document',?1,1700000000,1800000000,?2)",
        rusqlite::params![CN, "<dd itemprop='publicationNumber'>CN207541452U</dd>"],
    )
    .unwrap();
    let result = f.ok(&[
        "draft",
        "new",
        "--idea",
        "idea.txt",
        "--dir",
        "case",
        "--date",
        "2025-01-01",
        "--reference",
        REF,
        "--claims-text",
        "US11234567B2=text.json",
        "--claims-text",
        "CN207541452U=text.json",
    ]);
    assert_eq!(result["status"]["references"][0]["provider"], "google");
    assert_eq!(result["status"]["references"][1]["provider"], "agent");
    assert_eq!(
        result["status"]["references"][1]["publication_date"],
        "20180626"
    );
    let result = f.ok(&[
        "draft",
        "new",
        "--idea",
        "idea.txt",
        "--offline",
        "--dir",
        "offline-case",
        "--claims-text",
        "US11234567B2=text.json",
    ]);
    assert_eq!(result["status"]["references"][0]["provider"], "agent");
}
