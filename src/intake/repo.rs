use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;
use regex::Regex;
use serde_json::{json, Value};

use super::{
    code::{Extractor, Language},
    feature::{self, Signal, MAX_FEATURES},
    hash, reverse, Observation, Report,
};
use crate::error::{Error, Result};

const MAX_ENTRIES: usize = 5000;
const MAX_TEXT_BYTES: u64 = 256 * 1024;
const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PER_FILE: usize = 128;
const MAX_BINARIES: usize = 4;
const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    "tests",
    "test",
    "bench",
    "benches",
    "benchmarks",
    "venv",
    "__pycache__",
    "dist",
    "build",
    "vendor",
    "generated",
    "coverage",
];

pub(super) fn secret_like(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with(".env")
        || [
            "secret",
            "credential",
            "password",
            "passwd",
            "token",
            "private",
            "apikey",
            "api_key",
            "api-key",
            "keychain",
            "cookie",
            "id_rsa",
            "id_ed25519",
        ]
        .iter()
        .any(|key| name.contains(key))
        || [
            ".pem", ".key", ".p12", ".pfx", ".kdbx", ".sqlite", ".db", ".netrc", ".npmrc",
            ".pypirc",
        ]
        .iter()
        .any(|ext| name.ends_with(ext))
        || KEY_MATERIAL.is_match(&name)
}

// Check content before hashing, parsing or copying it into evidence. No literal
// from code is rendered in an observation even when it passes the detectors.
static KEY_MATERIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
    r"(?i)-----begin [a-z0-9 ]*private key-----",
    r"|\b(?:akia|asia)[a-z0-9]{16}\b|\b(?:gh[pousr]_|github_pat_|xox[baprs]-)[a-z0-9_-]{12,}",
    r"|\b(?:sk-|AIza)[a-z0-9_-]{20,}|\b[a-z][a-z0-9+.-]*://[^/@\s]+:[^/@\s]+@",
    r"|(?m)(?:api[-_]?key|access[-_]?key|secret|password|passwd|credential|token)[\w-]*[\x22\x27]?(?:\s*:[^=\n]{0,40}=|\s*[:=])\s*[\x22\x27][^\x22\x27\r\n]{4,}[\x22\x27]",
    r"|(?m)^[\t ]*(?:export[\t ]+)?[\w.-]*(?:api[-_]?key|access[-_]?key|secret|password|passwd|credential|token)[\w.-]*[\t ]*=[\t ]*[\w+/-]{4,}"
)).expect("constant secret detector")
});

pub(super) fn has_secret(text: &str) -> bool {
    KEY_MATERIAL.is_match(text)
}

fn globs(patterns: &[String]) -> Result<GlobSet> {
    let fail = |_| Error::new("usage_error", "Invalid repo include or exclude glob.");
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        builder.add(
            GlobBuilder::new(pattern)
                .literal_separator(true)
                .build()
                .map_err(fail)?,
        );
    }
    builder.build().map_err(fail)
}

struct FileInput {
    relative: String,
    path: PathBuf,
    length: u64,
}

fn inspect_sources(
    root: &Path,
    include: &GlobSet,
    exclude: &GlobSet,
    warnings: &mut Vec<String>,
) -> (Vec<FileInput>, usize) {
    let mut walker = WalkBuilder::new(root);
    walker
        .follow_links(false)
        .max_depth(Some(12))
        .hidden(false)
        .require_git(false)
        .git_global(false)
        .sort_by_file_name(std::ffi::OsStr::cmp)
        .filter_entry(|e| {
            e.depth() == 0
                || !e.file_type().is_some_and(|ty| ty.is_dir())
                || e.file_name().to_str().is_some_and(|n| {
                    !n.starts_with('.')
                        && !secret_like(n)
                        && !SKIP_DIRS.iter().any(|dir| n.eq_ignore_ascii_case(dir))
                })
        });
    let mut files = Vec::new();
    let mut redacted = 0;
    let mut unreadable = 0;
    for (i, entry) in walker.build().enumerate() {
        if i > MAX_ENTRIES {
            warnings.push(format!(
                "Repository scan stopped after {MAX_ENTRIES} entries."
            ));
            break;
        }
        let Ok(entry) = entry else {
            unreadable += 1;
            continue;
        };
        if !entry.file_type().is_some_and(|ty| ty.is_file()) {
            continue;
        }
        let Some(name) = entry.file_name().to_str() else {
            continue;
        };
        if secret_like(name) {
            redacted += 1;
            continue;
        }
        if name.starts_with('.') || non_product_file(name) {
            continue;
        }
        let Some(relative) = entry.path().strip_prefix(root).ok().and_then(Path::to_str) else {
            continue;
        };
        if relative.chars().any(char::is_control)
            || relative.split(std::path::MAIN_SEPARATOR).any(secret_like)
        {
            continue;
        }
        let relative = relative.replace(std::path::MAIN_SEPARATOR, "/");
        if (!include.is_empty() && !include.is_match(&relative)) || exclude.is_match(&relative) {
            continue;
        }
        match entry.metadata() {
            Ok(meta) => files.push(FileInput {
                relative,
                path: entry.into_path(),
                length: meta.len(),
            }),
            Err(_) => unreadable += 1,
        }
    }
    if unreadable > 0 {
        warnings.push(format!(
            "Skipped {unreadable} unreadable repository entries."
        ));
    }
    // Prefer root README among the secondary documents. Preserve deterministic order.
    files.sort_unstable_by(|a, b| {
        (!root_readme(&a.relative), &a.relative).cmp(&(!root_readme(&b.relative), &b.relative))
    });
    (files, redacted)
}

fn non_product_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let stem = name
        .rsplit_once('.')
        .map_or(name.as_str(), |(stem, _)| stem);
    name.starts_with("test_")
        || stem.ends_with("_test")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.contains(".generated.")
        || stem.ends_with("_generated")
}

fn generated_source(text: &str) -> bool {
    text.lines().take(7).any(|line| {
        let line = line.trim_start();
        if !line.starts_with(['/', '#', '*', '<']) {
            return false;
        }
        let line = line.to_ascii_lowercase();
        [
            "@generated",
            "auto-generated",
            "autogenerated",
            "automatically generated",
            "generated by",
            "code generated",
        ]
        .iter()
        .any(|marker| line.contains(marker))
    })
}

fn module_key(relative: &str, modules: &BTreeSet<&str>) -> String {
    let mut path = relative;
    while let Some((parent, _)) = path.rsplit_once('/') {
        if modules.contains(parent) {
            return parent.to_owned();
        }
        path = parent;
    }
    relative
        .rsplit_once('.')
        .map_or(relative, |(stem, _)| stem)
        .to_owned()
}

fn root_readme(path: &str) -> bool {
    !path.contains('/')
        && Path::new(path)
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case("README"))
}

fn git_head(root: &Path) -> Option<String> {
    let value = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--verify", "HEAD"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    let text = std::str::from_utf8(&value.stdout).ok()?.trim();
    (value.status.success()
        && matches!(text.len(), 40 | 64)
        && text.bytes().all(|b| b.is_ascii_hexdigit()))
    .then(|| text.to_owned())
}

fn documental(text: &str, limit: usize) -> impl Iterator<Item = (usize, &str)> {
    let mut fence = None;
    text.lines()
        .enumerate()
        .filter_map(move |(i, line)| {
            let line = line.trim();
            let first = line.as_bytes().first().copied();
            if let Some(mark @ (b'`' | b'~')) = first {
                let length = line.bytes().take_while(|b| *b == mark).count();
                if length >= 3 {
                    match fence {
                        None => fence = Some((mark, length)),
                        Some((opened, min))
                            if mark == opened
                                && length >= min
                                && line[length..].trim().is_empty() =>
                        {
                            fence = None
                        }
                        _ => {}
                    }
                    return None;
                }
            }
            (fence.is_none()
                && !line.starts_with(['#', '|', '<'])
                && line.chars().count() >= 20
                && line.len() <= 1000
                && !line.chars().any(char::is_control))
            .then_some((i + 1, line))
        })
        .take(limit)
}

struct Locator<'a> {
    commit: &'a Option<String>,
    path: &'a str,
    file_hash: &'a str,
    lines: Vec<&'a str>,
}

impl Locator<'_> {
    fn source(&self, start: usize, end: usize, kind: &str) -> Value {
        let span = self.lines[start - 1..end].concat();
        json!({
            "input": "repo", "commit": self.commit, "path": self.path, "line": start,
            "start_line": start, "end_line": end, "hash": hash(span.as_bytes()),
            "file_hash": self.file_hash, "kind": kind, "origin": "observation",
        })
    }
}

pub(super) fn snapshot(root: &Path, include: &[String], exclude: &[String]) -> Result<Report> {
    let root = root
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .ok_or_else(|| {
            Error::new(
                "input_error",
                "The repository path is not a readable directory.",
            )
        })?;
    fs::read_dir(&root).map_err(|_| {
        Error::new(
            "input_error",
            "The repository path is not a readable directory.",
        )
    })?;
    let include = globs(include)?;
    let exclude = globs(exclude)?;
    let mut warnings = vec![];
    let (files, mut redacted) = inspect_sources(&root, &include, &exclude, &mut warnings);
    let commit = git_head(&root);
    let mut extractor = Extractor::default();
    let modules = files
        .iter()
        .filter_map(|file| {
            let (parent, name) = file.relative.rsplit_once('/')?;
            matches!(name, "mod.rs" | "__init__.py").then_some(parent)
        })
        .collect::<BTreeSet<_>>();
    let mut source_groups = BTreeMap::<String, Vec<Signal>>::new();
    let mut descriptions = Vec::new();
    let mut manifests = Vec::new();
    let mut binaries = Vec::new();
    let mut processed_bytes = 0;
    let mut skipped = 0;
    let mut text_source = None;
    for file in &files {
        let ext = file
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let language = Language::for_extension(&ext);
        let document =
            matches!(ext.as_str(), "md" | "txt" | "rst" | "adoc") || root_readme(&file.relative);
        let result = (language.is_none() && !document).then(|| {
            if binaries.len() < MAX_BINARIES {
                reverse::inspect(&file.path, &file.relative, file.length)
            } else {
                None
            }
        });
        if let Some(result) = result {
            binaries.extend(result);
            continue;
        }
        if file.length > MAX_TEXT_BYTES || processed_bytes + file.length > MAX_TOTAL_BYTES {
            skipped += 1;
            continue;
        }
        let Some(text) = read_text(&file.path).ok() else {
            skipped += 1;
            continue;
        };
        if text.contains('\0') {
            skipped += 1;
            continue;
        }
        processed_bytes += u64::try_from(text.len()).unwrap_or(MAX_TEXT_BYTES);
        if has_secret(&text) {
            redacted += 1;
            continue;
        }
        if generated_source(&text) {
            continue;
        }
        let file_hash = hash(text.as_bytes());
        manifests.push(json!({"path":file.relative,"hash":file_hash}));
        let locator = Locator {
            commit: &commit,
            path: &file.relative,
            file_hash: &file_hash,
            lines: text.split_inclusive('\n').collect(),
        };
        if let Some(language) = language {
            let signals = extractor
                .parse(language, &text, MAX_PER_FILE)
                .into_iter()
                .map(|syntax| {
                    let mut source =
                        locator.source(syntax.start_line, syntax.end_line, syntax.kind);
                    source["language"] = json!(language.label());
                    if !syntax.symbol.is_empty() {
                        source["symbol"] = json!(&syntax.symbol);
                    }
                    let terms = feature::words(&syntax.symbol)
                        .into_iter()
                        .chain(feature::words(&syntax.signature))
                        .chain(syntax.context.iter().flat_map(|part| feature::words(part)))
                        .chain(feature::words(
                            file.path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or_default(),
                        ))
                        .collect();
                    if syntax.kind == "function" {
                        source["flow"] = json!(syntax.context);
                    }
                    Signal {
                        kind: syntax.kind,
                        symbol: syntax.symbol,
                        public: syntax.public,
                        terms,
                        source,
                    }
                });
            source_groups
                .entry(module_key(&file.relative, &modules))
                .or_default()
                .extend(signals);
        } else if descriptions.len() < MAX_FEATURES {
            let docs = documental(&text, MAX_FEATURES - descriptions.len()).map(|(line, text)| {
                Observation {
                    text: text.to_owned(),
                    alternative: None,
                    source: locator.source(line, line, "documentation"),
                }
            });
            let before = descriptions.len();
            descriptions.extend(docs);
            if descriptions.len() > before {
                text_source.get_or_insert(&file.relative);
            }
        }
    }
    if skipped > 0 {
        warnings.push(format!(
            "Skipped {skipped} unreadable, non-UTF-8 or oversized source/doc files."
        ));
    }
    if binaries.len() == MAX_BINARIES {
        warnings.push(format!(
            "Inspected at most {MAX_BINARIES} native artifacts."
        ));
    }
    let mut elements = feature::rank(source_groups);
    if elements.is_empty() {
        let mut seen = BTreeSet::new();
        elements.extend(
            descriptions
                .into_iter()
                .filter(|obs| seen.insert(obs.text.clone()))
                .map(|mut obs| {
                    obs.source["spans"] = json!([obs.source.clone()]);
                    obs
                }),
        );
    }
    if elements.is_empty() && binaries.is_empty() {
        return Err(Error::new(
            "input_error",
            "No supported source or documentation elements were found in the repository.",
        ));
    }
    let fingerprint = hash(&serde_json::to_vec(&json!({"files": manifests, "binaries": binaries.iter().map(|b| (&b["path"], &b["hash"])).collect::<Vec<_>>() })).expect("JSON snapshot"));
    let input = json!({
        "kind": "repo", "git_head": commit, "text_source": text_source, "fingerprint": fingerprint,
        "files_listed": manifests.len(), "files_excluded_secret_like": redacted, "read_only": true,
        "files": manifests, "binaries": binaries,
    });
    Ok(Report {
        input,
        elements,
        warnings,
    })
}

fn read_text(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    let count = File::open(path)?
        .take(MAX_TEXT_BYTES + 1)
        .read_to_string(&mut text)?;
    if count > usize::try_from(MAX_TEXT_BYTES).expect("small constant") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text)
}
