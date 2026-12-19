#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

fn run(root: &Path, vars: &[(&str, &str)], args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_patgr"))
        .env_remove("PATGR_INDEX_DIR")
        .env("PATGR_INDEX_URL", "") // empty turns off the published default index
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .envs(vars.iter().copied())
        .args(args)
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Any request that reaches Google fails at once instead of using the network.
fn block_google(root: &Path) {
    let cache = root.join("cache/patgr");
    fs::create_dir_all(&cache).unwrap();
    let until = chrono::Utc::now().timestamp_millis() + 3_600_000;
    fs::write(
        cache.join("cache.google-cooldown.json"),
        json!({"until_ms":until, "code":"rate_limited"}).to_string(),
    )
    .unwrap();
}

fn build(root: &Path) -> PathBuf {
    let (src, out) = (root.join("src"), root.join("index"));
    fs::create_dir_all(&src).unwrap();
    let row = |number: &str, title: &str, claims: Option<&str>, date: &str| {
        json!({"publication_number":number, "country_code":&number[..2], "title":title,
            "claims":claims, "publication_date":date, "grant_date":"0",
            "filing_date":"20010203", "priority_date":"20000101"})
    };
    let mut rows = vec![
        row(
            "US-2003172029-A1",
            "Card&#39;s access",
            Some("1 / A method of 5 &lt; 6.\n \n \n 2 / The method of  claim 1 , in which X."),
            "20030911",
        ),
        row(
            "US-2003172029-A9",
            "Correction",
            Some("1. A method."),
            "20040101",
        ),
        row(
            "US-D442199-S",
            "Laminating machine",
            Some("The ornamental design, as shown."),
            "20010515",
        ),
        row(
            "US-3862887-A",
            "Waste",
            Some("2. A method of claim 1.\n \n \n 3. A kiln."),
            "19750128",
        ),
        row("US-2495842-A", "Gases", Some("1. A PROCESS."), "19500131"),
        row("US-442199-A", "Old tool", None, "18901209"),
        row("EP-0001137-A1", "Compounds", None, "19790321"),
        row("US-12345-A-9", "Bad number", None, "19790321"),
        row("US-5000007-A", "", None, "19790321"),
    ];
    for n in 0..9000 {
        rows.push(row(
            &format!("US-{}-A", 5_000_000 + n),
            &format!("Widget {n}"),
            Some(&format!("1. A widget number {n} comprising part {}.\n \n \n 2. The widget of claim 1, wherein it is {}.", n * 7919 % 1013, n * 31 % 97)),
            "19910319",
        ));
    }
    for (part, rows) in rows.chunks(3000).enumerate() {
        let file = fs::File::create(src.join(format!("part-{part:012}.jsonl.gz"))).unwrap();
        let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        for row in rows {
            writeln!(gz, "{row}").unwrap();
        }
        gz.finish().unwrap();
    }
    let built = run(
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
    let record = &built["record"];
    assert_eq!(
        record["countries"]["US"],
        json!({"rows":9007, "with_claims":9005})
    );
    assert_eq!(
        record["countries"]["EP"],
        json!({"rows":1, "with_claims":0})
    );
    assert_eq!(
        (record["skipped"].clone(), record["duplicates"].clone()),
        (json!(1), json!(1))
    );
    assert!(fs::read_dir(&out).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("tmp-")));
    out
}

/// A file server with byte ranges, behind a redirect like the Hugging Face resolve URL.
fn serve(dir: PathBuf, ranges: bool) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/resolve/main", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            reply(stream.unwrap(), &dir, ranges, &seen);
        }
    });
    (url, log)
}
fn reply(mut stream: TcpStream, dir: &Path, ranges: bool, log: &Mutex<Vec<String>>) {
    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
    let Some(Ok(first)) = lines.next() else {
        return;
    };
    let path = first.split(' ').nth(1).unwrap().to_owned();
    let mut range = None;
    for line in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
            let (a, b) = value.split_once('-').unwrap();
            range = Some((a.parse::<usize>().unwrap(), b.parse::<usize>().ok()));
        }
    }
    if let Some(name) = path.strip_prefix("/resolve/main/") {
        let head = format!("HTTP/1.1 302 Found\r\nLocation: /cdn/{name}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        return;
    }
    let name = path.rsplit('/').next().unwrap();
    let Ok(data) = fs::read(dir.join(name)) else {
        stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
        return;
    };
    let (status, extra, body) = match range.filter(|_| ranges) {
        Some((a, b)) => {
            let end = b.map_or(data.len(), |b| (b + 1).min(data.len()));
            (
                "206 Partial Content",
                format!("Content-Range: bytes {a}-{}/{}\r\n", end - 1, data.len()),
                &data[a..end],
            )
        }
        None => ("200 OK", String::new(), &data[..]),
    };
    log.lock().unwrap().push(format!("{name} {}", body.len()));
    let head = format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body));
    let _ = stream.flush();
    let _ = stream.read(&mut [0]);
}

#[test]
fn local_index_answers_us_documents_before_google() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    block_google(root);
    let out = build(root);
    let vars = [("PATGR_INDEX_DIR", out.to_str().unwrap())];
    // The office spelling and the dataset spelling are the same document.
    for id in ["US20030172029A1", "US 2003172029", "us-2003-0172029"] {
        let value = run(root, &vars, &["claims", id]);
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["source"][0]["provider"], "index");
        assert_eq!(value["source"][0]["location"], "local");
        let record = &value["record"];
        assert_eq!(record["publication_number"], "US2003172029A1");
        assert_eq!(
            (
                record["claim_count"].clone(),
                record["independent_claim_count"].clone()
            ),
            (json!(2), json!(1))
        );
        assert_eq!(record["claims"][0]["text"], "1. A method of 5 < 6.");
        assert_eq!(record["claims"][1]["depends_on"], json!([1]));
    }
    let show = run(root, &vars, &["show", "US2003172029"]);
    assert_eq!(show["record"]["title"], "Card's access");
    assert_eq!(show["record"]["publication_date"], "2003-09-11");
    assert_eq!(show["record"]["grant_date"], Value::Null);
    assert_eq!(
        show["record"]["other_publications"],
        json!(["US2003172029A9"])
    );
    assert_eq!(show["complete"], false);
    for n in [0, 7, 4095, 4096, 8191, 8999] {
        let show = run(root, &vars, &["show", &format!("US{}", 5_000_000 + n)]);
        assert_eq!(show["record"]["title"], format!("Widget {n}"));
    }
    assert_eq!(
        run(root, &vars, &["show", "USD442199S"])["record"]["title"],
        "Laminating machine"
    );
    let old = run(root, &vars, &["show", "US442199"]);
    assert_eq!(
        (
            old["record"]["title"].clone(),
            old["record"]["claims"].clone()
        ),
        (json!("Old tool"), Value::Null)
    );
    // The dataset's own omissions are never presented as the full claim set.
    for (id, warning) in [
        ("US3862887", "skips some claim"),
        ("US2495842", "before 1976"),
    ] {
        let value = run(root, &vars, &["claims", id]);
        assert_eq!(value["complete"], false);
        assert!(
            value["warnings"][1].as_str().unwrap().contains(warning),
            "{value}"
        );
    }
    // Missing number, missing claims, other offices and --refresh go to Google.
    for args in [
        vec!["show", "US4999999"],
        vec!["show", "US5000001B2"],
        vec!["claims", "US442199"],
        vec!["show", "EP0001137A1"],
        vec!["--refresh", "show", "US5000001"],
    ] {
        let value = run(root, &vars, &args);
        assert_eq!(value["source"][0]["provider"], "google", "{args:?} {value}");
        assert_eq!(value["error"]["code"], "rate_limited");
    }
    let missing = run(
        root,
        &[("PATGR_INDEX_DIR", "/nonexistent")],
        &["show", "US5000001"],
    );
    assert_eq!(missing["error"]["code"], "index_unavailable");
    assert_eq!(missing["source"][0]["provider"], "index");
}

#[test]
fn remote_lookup_reads_ranges_and_pull_makes_it_local() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    block_google(root);
    let out = build(root);
    let (url, log) = serve(out.clone(), true);
    let vars = [("PATGR_INDEX_URL", url.as_str())];
    let first = run(root, &vars, &["claims", "US5004096"]);
    assert_eq!(first["source"][0]["location"], "remote", "{first}");
    assert!(first["record"]["claims"][0]["text"]
        .as_str()
        .unwrap()
        .starts_with("1. A widget number 4096 "));
    log.lock().unwrap().clear();
    run(root, &vars, &["claims", "US5000001"]);
    let requests = log.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(requests[0].contains(".keys ") && requests[1].contains(".shard "));

    let pulled = run(root, &vars, &["index", "pull"]);
    assert_eq!(
        (
            pulled["record"]["key_file_local"].clone(),
            pulled["record"]["shards_local"].clone()
        ),
        (json!(true), json!(0))
    );
    log.lock().unwrap().clear();
    run(root, &vars, &["claims", "US5000002"]);
    assert_eq!(log.lock().unwrap().len(), 1);

    // An interrupted download resumes.
    let mirror = PathBuf::from(pulled["record"]["directory"].as_str().unwrap());
    let shard = fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "shard"))
        .unwrap();
    let bytes = fs::read(&shard).unwrap();
    let name = shard.file_name().unwrap().to_str().unwrap();
    fs::write(mirror.join(format!("{name}.part")), &bytes[..1000]).unwrap();
    log.lock().unwrap().clear();
    let full = run(root, &vars, &["index", "pull", "--full"]);
    assert_eq!(full["record"]["shards_local"], full["record"]["shards"]);
    assert!(log
        .lock()
        .unwrap()
        .contains(&format!("{name} {}", bytes.len() - 1000)));
    assert_eq!(fs::read(mirror.join(name)).unwrap(), bytes);
    log.lock().unwrap().clear();
    let local = run(root, &vars, &["claims", "US5000003"]);
    assert_eq!(local["source"][0]["location"], "local");
    assert!(log.lock().unwrap().is_empty());
    assert_eq!(
        run(root, &vars, &["index", "status"])["record"]["indexes"][0]["publications"],
        9008
    );
}

#[test]
fn remote_failures_are_typed_and_never_reach_google() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    block_google(root);
    let out = build(root);
    let (url, _) = serve(out, false);
    let value = run(
        root,
        &[("PATGR_INDEX_URL", url.as_str())],
        &["show", "US5000001"],
    );
    assert_eq!(value["error"]["code"], "index_unavailable", "{value}");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Range"));
    for (url, code) in [
        ("http://example.com/index", "invalid_config"),
        ("http://127.0.0.1:1/index", "index_unavailable"),
    ] {
        let value = run(root, &[("PATGR_INDEX_URL", url)], &["show", "US5000001"]);
        assert_eq!(value["error"]["code"], code, "{value}");
    }
    let value = run(root, &[], &["index", "pull"]);
    assert_eq!(value["error"]["code"], "index_not_configured");
}
