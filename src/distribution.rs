//! Install immutable, SHA-256 verified index snapshots from the public patgr datasets.

use crate::{
    citations::CitationTable,
    cli::IndexComponent,
    config,
    error::{Error, Result},
    index::{self, Remote},
    prior_art::Bm25Source,
};
use chrono::DateTime;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
};

const BASE: &str = "https://huggingface.co/datasets";
const PRIOR: &str = "patgr-data/us-patent-prior-art";
const CLAIMS: &str = "patgr-data/us-patent-claims";

impl IndexComponent {
    fn name(self) -> &'static str {
        match self {
            Self::Bm25 => "bm25",
            Self::Citations => "citations",
            Self::Claims => "claims",
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Self::Bm25 => "prior_art_index",
            Self::Citations => "citation_table",
            Self::Claims => "claims_index",
        }
    }

    fn target(self, directory: &Path) -> PathBuf {
        match self {
            Self::Citations => directory.join("citations.bin"),
            _ => directory.to_owned(),
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    format: u32,
    built_at: String,
    source_commit: String,
    components: BTreeMap<String, Release>,
}

#[derive(Deserialize)]
struct Release {
    repo: String,
    revision: String,
    files: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    path: String,
    size: u64,
    sha256: String,
}

fn bad_manifest() -> Error {
    Error::new(
        "index_corrupt",
        "Invalid patent index distribution manifest.",
    )
}

fn file_error(_: io::Error) -> Error {
    Error::new("index_io", "Cannot access files in the index destination.")
}

fn interrupted() -> Error {
    Error::new(
        "index_unavailable",
        "The index download was interrupted; rerun patgr index fetch to resume.",
    )
}

fn is_hex(s: &str, size: usize) -> bool {
    s.len() == size
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.ends_with('.')
        && s.len() <= 127
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl Release {
    fn validate(&self, component: IndexComponent) -> Result<()> {
        let repo = if component == IndexComponent::Claims {
            CLAIMS
        } else {
            PRIOR
        };
        if self.repo != repo || !is_hex(&self.revision, 40) || self.files.is_empty() {
            return Err(bad_manifest());
        }
        let mut names = BTreeSet::new();
        for file in &self.files {
            if !(1..=i64::MAX as u64).contains(&file.size)
                || !safe_name(&file.name)
                || !is_hex(&file.sha256, 64)
                || !names.insert(file.name.to_ascii_lowercase())
            {
                return Err(bad_manifest());
            }
            let valid_path = match component {
                IndexComponent::Claims => file.path == file.name,
                _ => {
                    let parts: Vec<_> = file.path.split('/').collect();
                    matches!(parts.as_slice(), ["releases", version, group, name]
                        if safe_name(version) && *group == component.name() && *name == file.name)
                }
            };
            if !valid_path {
                return Err(bad_manifest());
            }
        }
        let required = match component {
            IndexComponent::Bm25 => names.contains("meta.json") && names.contains(".managed.json"),
            IndexComponent::Citations => names.len() == 1 && names.contains("citations.bin"),
            IndexComponent::Claims => names.contains("manifest.json"),
        };
        if !required {
            return Err(bad_manifest());
        }
        Ok(())
    }
}

fn size_if_file(path: &Path) -> Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_file() => Ok(Some(info.len())),
        Ok(_) => Err(Error::new(
            "index_io",
            "Expected a regular file in the index destination.",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(file_error(e)),
    }
}

fn matches_digest(path: &Path, asset: &Asset) -> Result<bool> {
    if size_if_file(path)? != Some(asset.size) {
        return Ok(false);
    }
    let mut file = File::open(path).map_err(file_error)?;
    let mut hash = Sha256::new();
    let read = io::copy(&mut Read::by_ref(&mut file).take(asset.size + 1), &mut hash)
        .map_err(file_error)?;
    Ok(read == asset.size && format!("{:x}", hash.finalize()) == asset.sha256)
}

fn ensure_space(dir: &Path, needed: u64) -> Result<()> {
    let free = fs4::available_space(dir).map_err(file_error)?;
    if free >= needed {
        return Ok(());
    }
    Err(Error::with_message(
        "index_disk_space",
        format!("Index needs {needed} more bytes; only {free} bytes are available."),
    ))
}

fn download(remote: &Remote, asset: &Asset, part: &Path, target: &Path) -> Result<()> {
    let have = size_if_file(part)?.unwrap_or_default();
    if have > asset.size {
        fs::remove_file(part).map_err(file_error)?;
        return Err(bad_manifest());
    }
    if have < asset.size {
        let mut stream = remote
            .download(&asset.path, have, asset.size)?
            .take(asset.size - have + 1);
        let mut out = OpenOptions::new()
            .create(true)
            .append(true)
            .open(part)
            .map_err(file_error)?;
        let received = io::copy(&mut stream, &mut out).map_err(|_| interrupted())?;
        out.sync_all().map_err(file_error)?;
        match received.cmp(&(asset.size - have)) {
            std::cmp::Ordering::Less => return Err(interrupted()),
            std::cmp::Ordering::Greater => {
                drop(out);
                fs::remove_file(part).map_err(file_error)?;
                return Err(bad_manifest());
            }
            std::cmp::Ordering::Equal => (),
        }
    }
    if !matches_digest(part, asset)? {
        fs::remove_file(part).map_err(file_error)?;
        return Err(Error::with_message(
            "index_checksum",
            format!(
                "SHA-256 verification failed for {}; rerun patgr index fetch to download it again.",
                asset.name
            ),
        ));
    }
    fs::rename(part, target).map_err(file_error)
}

fn directory(path: &Path) -> Result<PathBuf> {
    fs::create_dir_all(path).map_err(file_error)?;
    let physical = path.canonicalize().map_err(file_error)?;
    Ok(physical)
}

fn child_dir(parent: &Path, name: &str) -> Result<PathBuf> {
    let path = parent.join(name);
    let physical = directory(&path)?;
    if physical != path {
        return Err(Error::new(
            "index_io",
            "Index release folders must not be symlinks.",
        ));
    }
    Ok(physical)
}

pub fn fetch(what: Vec<IndexComponent>, destination: Option<&Path>) -> Result<Value> {
    let raw = Remote::new(&format!("{BASE}/{PRIOR}/resolve/main/"))?.manifest()?;
    let manifest: Manifest = serde_json::from_slice(&raw).map_err(|_| bad_manifest())?;
    if manifest.format != 1
        || !is_hex(&manifest.source_commit, 40)
        || DateTime::parse_from_rfc3339(&manifest.built_at).is_err()
    {
        return Err(bad_manifest());
    }
    let default = config::cache_path()?.with_file_name("datasets");
    let root = directory(destination.unwrap_or(&default))?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".patgr-fetch.lock"))
        .map_err(file_error)?;
    fs4::FileExt::try_lock_exclusive(&lock).map_err(|_| {
        Error::new(
            "index_busy",
            "Another fetch is using this index destination.",
        )
    })?;

    let mut installs = Vec::new();
    let mut pending = Vec::new();
    for component in BTreeSet::from_iter(what) {
        let release = manifest
            .components
            .get(component.name())
            .ok_or_else(bad_manifest)?;
        release.validate(component)?;
        let dir = child_dir(&child_dir(&root, &release.revision)?, component.name())?;
        let partials = child_dir(&dir, ".partial")?;
        let remote = Remote::new(&format!(
            "{BASE}/{}/resolve/{}/",
            release.repo, release.revision
        ))?;
        for asset in &release.files {
            let target = dir.join(&asset.name);
            if matches_digest(&target, asset)? {
                continue;
            }
            let part = partials.join(&asset.name);
            let partial = size_if_file(&part)?.unwrap_or_default();
            pending.push((
                asset,
                part,
                target,
                asset.size.saturating_sub(partial),
                installs.len(),
            ));
        }
        installs.push((component, release, dir, remote));
    }
    let needed = pending
        .iter()
        .try_fold(0_u64, |sum, (_, _, _, bytes, _)| sum.checked_add(*bytes))
        .ok_or_else(bad_manifest)?;
    ensure_space(&root, needed)?;
    // A few independent transfers keep the multi-gigabyte segment files from
    // serializing the whole install. Every transfer owns a different part file.
    pending.sort_unstable_by_key(|(_, _, _, remaining, _)| *remaining);
    let workers = pending.len().min(4);
    let queue = Mutex::new(pending);
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..workers {
            handles.push(scope.spawn(|| -> Result<()> {
                loop {
                    let next = queue.lock().expect("download queue").pop();
                    let Some((asset, part, target, _, owner)) = next else {
                        return Ok(());
                    };
                    if let Err(err) = download(&installs[owner].3, asset, &part, &target) {
                        queue.lock().expect("download queue").clear();
                        return Err(err);
                    }
                    eprintln!("verified {} ({} bytes)", asset.path, asset.size);
                }
            }));
        }
        let mut result = Ok(());
        for handle in handles {
            result = result.and(handle.join().expect("download worker"));
        }
        result
    })?;

    let mut updates = Vec::new();
    let mut installed = BTreeMap::new();
    for (component, release, dir, _) in &installs {
        let target = component.target(dir);
        match component {
            IndexComponent::Bm25 => {
                Bm25Source::open(&target)?;
            }
            IndexComponent::Citations => {
                CitationTable::open(&target)?;
            }
            IndexComponent::Claims => index::verify_install(&target)?,
        }
        installed.insert(
            component.name(),
            json!({"path":target, "revision":release.revision, "files":release.files.len()}),
        );
        updates.push((component.setting(), target));
    }
    config::install_index_paths(
        &updates
            .iter()
            .map(|(key, path)| (*key, path.as_path()))
            .collect::<Vec<_>>(),
    )?;
    Ok(
        json!({"built_at":manifest.built_at, "source_commit":manifest.source_commit, "installed":installed}),
    )
}

pub fn status() -> Result<Value> {
    let bm25 = config::prior_art_index()?;
    let citations = config::citation_table()?;
    Ok(json!({
        "bm25": {"path":bm25, "installed":bm25.as_deref().is_some_and(|p| Bm25Source::open(p).is_ok())},
        "citations": {"path":citations, "installed":citations.as_deref().is_some_and(|p| CitationTable::open(p).is_ok())},
        "claims": {"path":null, "installed":false}
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    fn serve(range: &'static str, body: &'static str) -> (Remote, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let remote = Remote::new(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut input = BufReader::new(&mut socket);
            let mut ranged = false;
            loop {
                let mut line = String::new();
                if input.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                ranged |= line.trim().eq_ignore_ascii_case("range: bytes=3-");
            }
            assert!(ranged);
            write!(socket, "HTTP/1.1 206 Partial Content\r\nContent-Range: {range}\r\nContent-Length: 3\r\nConnection: close\r\n\r\n{body}").unwrap();
        });
        (remote, server)
    }

    #[test]
    fn resume_verifies_the_whole_file_before_renaming() {
        let home = tempfile::tempdir().unwrap();
        let part = home.path().join("part");
        let target = home.path().join("index");
        let asset = Asset {
            name: "index".into(),
            path: "index".into(),
            size: 6,
            sha256: format!("{:x}", Sha256::digest(b"abcdef")),
        };
        for (range, body, expected) in [
            ("bytes 3-5/7", "def", Some("index_unavailable")),
            ("bytes 3-5/6", "XYZ", Some("index_checksum")),
            ("bytes 3-5/6", "def", None),
        ] {
            fs::write(&part, b"abc").unwrap();
            let (remote, server) = serve(range, body);
            let result = download(&remote, &asset, &part, &target);
            server.join().unwrap();
            assert_eq!(result.err().map(|e| e.code), expected);
            assert_eq!(target.exists(), expected.is_none());
            assert_eq!(part.exists(), expected == Some("index_unavailable"));
        }
        assert_eq!(fs::read(&target).unwrap(), b"abcdef");
        assert_eq!(
            ensure_space(home.path(), u64::MAX).unwrap_err().code,
            "index_disk_space"
        );
    }
}
