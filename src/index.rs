//! Prebuilt publication index: a small sorted key file plus shards of individually
//! compressed records, read from a local directory or over HTTP byte ranges.
//!
//! Layout (format 1), all integers little-endian:
//! - manifest.json names every other file, so a lookup never mixes two versions.
//! - shards are concatenated zstd frames in key order. A frame, decompressed with
//!   the shared dictionary, is the JSON array [publication_number, title, claims,
//!   publication_date, grant_date, filing_date, priority_date].
//! - the key file holds zstd blocks of up to BLOCK entries (columns: varint key
//!   deltas, two-byte kinds, varint record lengths). Records are contiguous, so an
//!   offset is the block's shard offset plus the preceding lengths. A directory of
//!   DIR_ENTRY-byte rows at manifest.dir_offset locates each block.
use crate::{
    config,
    error::{Error, Result},
    google,
    id::{index_key, PatentId},
    kipris::Answer,
};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    env, fs,
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        LazyLock, Mutex,
    },
    time::Duration,
};

/// Base URL of the published index; empty until the dataset is published.
pub const DEFAULT_URL: &str =
    "https://huggingface.co/datasets/patgr-data/us-patent-claims/resolve/main";

const FORMAT: u32 = 1;
const BLOCK: usize = 4096;
const DIR_ENTRY: usize = 32;
const SHARD_LIMIT: u64 = 1_500_000_000;
const DICT_SIZE: usize = 112_640;
const FLUSH: usize = 128 * 1024;
const MAX_RECORD: u64 = 256 * 1024 * 1024;
const MANIFEST: &str = "manifest.json";
const MANIFEST_AGE: Duration = Duration::from_secs(86_400);
const SOURCE: &str = "Google Patents Public Data (patents-public-data.patents.publications), by IFI CLAIMS Patent Services and Google";
const LICENSE: &str = "CC-BY-4.0";
const NOTE: &str = "Index records are a snapshot of Google Patents Public Data (IFI CLAIMS and Google, CC BY 4.0) for screening; verify against official records.";
const PARTIAL: &str = "The index has no abstract, assignee or citations; use --refresh show to read them from Google Patents.";
const NO_CLAIMS: &str =
    "The index has no English claims for this publication; the claims command asks Google Patents.";
const GAPS: &str =
    "The dataset text skips some claim numbers here; read the official publication for the rest.";
const SINGLE: &str = "For US patents before 1976 the dataset often holds one claim of several; read the official publication for the rest.";

type Kind = [u8; 2];

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FileInfo {
    name: String,
    size: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Count {
    rows: u64,
    with_claims: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    version: String,
    created_at: i64,
    source: String,
    license: String,
    countries: BTreeMap<String, Count>,
    /// Source rows left out: an unrecognised number, or a repeat of one already kept.
    skipped: u64,
    duplicates: u64,
    dictionary: FileInfo,
    keys: FileInfo,
    dir_offset: u64,
    shards: Vec<FileInfo>,
}

fn corrupt() -> Error {
    Error::new(
        "index_corrupt",
        "The patent index is damaged or has an unsupported format; run patgr index pull again.",
    )
    .provider("index")
}
fn unavailable(message: &'static str) -> Error {
    Error::new("index_unavailable", message).provider("index")
}
fn io_error(_: io::Error) -> Error {
    unavailable("Could not read or write the local patent index files.")
}

impl Manifest {
    fn parse(raw: &[u8]) -> Result<Self> {
        let manifest: Self = serde_json::from_slice(raw).map_err(|_| corrupt())?;
        // Names come from a remote file and are joined to local paths.
        let plain = |f: &FileInfo| {
            !f.name.starts_with('.')
                && !f.name.is_empty()
                && f.name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        if manifest.format != FORMAT
            || !manifest.files().all(plain)
            || manifest.dir_offset > manifest.keys.size
            || !(manifest.keys.size - manifest.dir_offset).is_multiple_of(DIR_ENTRY as u64)
        {
            return Err(corrupt());
        }
        Ok(manifest)
    }
    fn files(&self) -> impl Iterator<Item = &FileInfo> {
        [&self.dictionary, &self.keys]
            .into_iter()
            .chain(&self.shards)
    }
}

// --- Reading -----------------------------------------------------------------

pub(crate) struct Remote {
    base: url::Url,
    agent: ureq::Agent,
}

impl Remote {
    pub(crate) fn new(base: &str) -> Result<Self> {
        let invalid = || {
            Error::new(
                "invalid_config",
                "PATGR_INDEX_URL must be an https URL (http is accepted only for a loopback host).",
            )
        };
        let mut base = url::Url::parse(base).map_err(|_| invalid())?;
        let loopback = match base.host() {
            Some(url::Host::Domain(name)) => name == "localhost",
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if base.scheme() != "https" && !(base.scheme() == "http" && loopback) {
            return Err(invalid());
        }
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let agent = ureq::Agent::config_builder()
            .https_only(!loopback)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .build()
            .into();
        Ok(Self { base, agent })
    }
    /// Read from start to the end of the file, or exactly len bytes.
    fn get(&self, name: &str, start: u64, len: Option<u64>) -> Result<impl Read> {
        self.get_checked(name, start, len, None)
    }

    /// Stream a whole file or its exact remaining range for a pinned distribution release.
    pub(crate) fn download(&self, name: &str, start: u64, total: u64) -> Result<impl Read> {
        self.get_checked(name, start, None, Some(total))
    }

    fn get_checked(
        &self,
        name: &str,
        start: u64,
        len: Option<u64>,
        total: Option<u64>,
    ) -> Result<impl Read> {
        let url = self.base.join(name).map_err(|_| corrupt())?;
        let mut request = self
            .agent
            .get(url.as_str())
            .header("User-Agent", concat!("patgr/", env!("CARGO_PKG_VERSION")))
            .header("Accept-Encoding", "identity");
        let ranged = start > 0 || len.is_some();
        if ranged {
            let end = len.map_or(String::new(), |n| (start + n - 1).to_string());
            request = request.header("Range", format!("bytes={start}-{end}"));
        }
        if len.is_some() {
            request = request
                .config()
                .timeout_global(Some(Duration::from_secs(60)))
                .build();
        }
        let response = request
            .call()
            .map_err(|_| unavailable("The remote patent index could not be reached. --refresh asks Google Patents instead."))?;
        match response.status().as_u16() {
            206 if ranged => {
                let expected = format!("bytes {start}-");
                let matches = response
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| match total {
                        Some(total) => v == format!("bytes {start}-{}/{total}", total - 1),
                        None => v.starts_with(&expected),
                    });
                if !matches {
                    return Err(unavailable("The index server returned the wrong byte range."));
                }
            }
            200 if !ranged => (),
            200 => {
                return Err(unavailable(
                    "The index server ignored a byte-range request; use a host that supports HTTP Range.",
                ))
            }
            404 => {
                return Err(Error::new(
                    "index_not_found",
                    "The remote patent index does not have the requested file.",
                )
                .provider("index"))
            }
            429 => return Err(unavailable("The index server returned HTTP 429.")),
            _ => return Err(unavailable("The index server returned an HTTP error.")),
        }
        Ok(response.into_body().into_reader())
    }
    fn range(&self, name: &str, start: u64, len: u64) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.get(name, start, Some(len))?
            .take(len + 1)
            .read_to_end(&mut data)
            .map_err(|_| unavailable("The index download was interrupted."))?;
        if data.len() as u64 != len {
            return Err(unavailable(
                "The index server returned the wrong byte range.",
            ));
        }
        Ok(data)
    }
    pub(crate) fn manifest(&self) -> Result<Vec<u8>> {
        let mut raw = Vec::new();
        self.get(MANIFEST, 0, None)?
            .take(1 << 20)
            .read_to_end(&mut raw)
            .map_err(|_| unavailable("The index download was interrupted."))?;
        Ok(raw)
    }
}

struct Index {
    dir: PathBuf,
    remote: Option<Remote>,
    manifest: Manifest,
    used_remote: Cell<bool>,
}

struct Record {
    number: String,
    title: Option<String>,
    claims: Option<String>,
    /// Publication, grant, filing and priority dates as YYYYMMDD.
    dates: [Option<String>; 4],
}

struct Hit {
    record: Record,
    others: Vec<String>,
}

struct Slot {
    key: u64,
    kind: Kind,
    shard: usize,
    offset: u64,
    len: u64,
}

/// PATGR_INDEX_DIR, else a folder (or link) at ~/.cache/patgr/index/local that holds a manifest.
fn configured_dir() -> Result<Option<PathBuf>> {
    if let Some(path) = env::var_os("PATGR_INDEX_DIR").filter(|v| !v.is_empty()) {
        return Ok(Some(PathBuf::from(path)));
    }
    if let Some(path) = config::claims_index()? {
        return Ok(Some(path));
    }
    Ok(config::cache_path().ok().and_then(|path| {
        let dir = path.with_file_name("index").join("local");
        dir.join(MANIFEST).is_file().then_some(dir)
    }))
}
fn configured_url() -> Option<String> {
    let url = env::var("PATGR_INDEX_URL").unwrap_or_else(|_| DEFAULT_URL.into());
    (!url.trim().is_empty()).then(|| url.trim().to_owned())
}
/// Each base URL has its own cache folder, so two indexes never share files.
fn mirror(base: &url::Url) -> Result<PathBuf> {
    let name: String = base
        .as_str()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    Ok(config::cache_path()?.with_file_name("index").join(name))
}
fn write_file(dir: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let part = dir.join(format!("{name}.{}.tmp", std::process::id()));
    fs::write(&part, data)?;
    fs::rename(part, dir.join(name))
}

impl Index {
    fn local(dir: PathBuf) -> Result<Self> {
        let raw = fs::read(dir.join(MANIFEST)).map_err(|_| {
            unavailable("PATGR_INDEX_DIR does not contain a readable index manifest.")
        })?;
        Ok(Self {
            manifest: Manifest::parse(&raw)?,
            dir,
            remote: None,
            used_remote: Cell::new(false),
        })
    }
    /// A remote index with its cache folder. Files that were pulled are read locally.
    fn remote(url: &str, renew: bool) -> Result<Self> {
        let remote = Remote::new(url)?;
        let dir = mirror(&remote.base)?;
        let path = dir.join(MANIFEST);
        let saved = fs::read(&path)
            .ok()
            .and_then(|raw| Manifest::parse(&raw).ok());
        let recent = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < MANIFEST_AGE);
        // A pulled index stays on its version until the next pull.
        let keep = saved.filter(|m| !renew && (recent || is_complete(&dir, &m.keys)));
        let manifest = match keep {
            Some(manifest) => manifest,
            None => {
                let raw = remote.manifest()?;
                let manifest = Manifest::parse(&raw)?;
                write_file(&dir, MANIFEST, &raw).map_err(io_error)?;
                manifest
            }
        };
        Ok(Self {
            dir,
            remote: Some(remote),
            manifest,
            used_remote: Cell::new(false),
        })
    }
    fn read(&self, file: &FileInfo, start: u64, len: u64) -> Result<Vec<u8>> {
        if len == 0 || start.checked_add(len).is_none_or(|end| end > file.size) {
            return Err(corrupt());
        }
        if is_complete(&self.dir, file) {
            let mut data = vec![0; usize::try_from(len).map_err(|_| corrupt())?];
            let mut source = fs::File::open(self.dir.join(&file.name)).map_err(io_error)?;
            source.seek(SeekFrom::Start(start)).map_err(io_error)?;
            source.read_exact(&mut data).map_err(io_error)?;
            return Ok(data);
        }
        let remote = self.remote.as_ref().ok_or_else(|| {
            unavailable("A file named by the local index manifest is missing or incomplete.")
        })?;
        self.used_remote.set(true);
        remote.range(&file.name, start, len)
    }
    /// Read a small file section that every lookup needs, keeping a remote copy.
    fn read_kept(&self, file: &FileInfo, start: u64, name: &str) -> Result<Vec<u8>> {
        let len = file.size - start;
        if !is_complete(&self.dir, file) {
            if let Ok(data) = fs::read(self.dir.join(name)) {
                if data.len() as u64 == len {
                    return Ok(data);
                }
            }
        }
        let data = self.read(file, start, len)?;
        if !is_complete(&self.dir, file) {
            write_file(&self.dir, name, &data).map_err(io_error)?;
        }
        Ok(data)
    }
    fn slots(&self, key: u64) -> Result<Vec<Slot>> {
        let keys = &self.manifest.keys;
        let dir = self.read_kept(
            keys,
            self.manifest.dir_offset,
            &format!("{}.dir", keys.name),
        )?;
        let rows = dir.as_chunks::<DIR_ENTRY>().0;
        let after = rows.partition_point(|row| u64_at(row, 0) <= key);
        let Some(row) = after.checked_sub(1).map(|i| &rows[i]) else {
            return Ok(Vec::new());
        };
        let first = u64_at(row, 0);
        let mut offset = u64_at(row, 8);
        let shard = usize::from(u16::from_le_bytes([row[28], row[29]]));
        let count = usize::from(u16::from_le_bytes([row[30], row[31]]));
        let packed = self.read(keys, u64_at(row, 16), u64::from(u32_at(row, 24)))?;
        // At most 10 + 2 + 10 bytes per entry.
        let block = zstd::bulk::decompress(&packed, count * 22).map_err(|_| corrupt())?;
        let mut rest = block.as_slice();
        let mut entries = Vec::with_capacity(count);
        let mut current = first;
        for _ in 0..count {
            current = current
                .checked_add(take_varint(&mut rest)?)
                .ok_or_else(corrupt)?;
            entries.push(current);
        }
        let (kinds, tail) = rest.split_at_checked(count * 2).ok_or_else(corrupt)?;
        rest = tail;
        let mut found = Vec::new();
        for (entry, kind) in entries.into_iter().zip(kinds.as_chunks::<2>().0) {
            let len = take_varint(&mut rest)?;
            if entry == key {
                found.push(Slot {
                    key,
                    kind: *kind,
                    shard,
                    offset,
                    len,
                });
            }
            offset = offset.checked_add(len).ok_or_else(corrupt)?;
        }
        Ok(found)
    }
    fn lookup(&self, id: &PatentId) -> Result<Option<Hit>> {
        let Some(key) = index_key(&id.country, &id.number) else {
            return Ok(None);
        };
        let all = self.slots(key)?;
        let wanted = id.kind.as_deref().map(kind_bytes);
        let (chosen, others): (Vec<_>, Vec<_>) = all
            .iter()
            .partition(|slot| wanted.is_none_or(|kind| kind == slot.kind));
        if chosen.is_empty() {
            return Ok(None);
        }
        let dictionary = &self.manifest.dictionary;
        let dictionary = self.read_kept(dictionary, 0, &dictionary.name)?;
        let mut records = Vec::new();
        for slot in chosen {
            let shard = self.manifest.shards.get(slot.shard).ok_or_else(corrupt)?;
            let packed = self.read(shard, slot.offset, slot.len)?;
            let record = unpack(&packed, &dictionary)?;
            if split_number(&record.number) != Some((slot.key, slot.kind)) {
                return Err(corrupt());
            }
            records.push(record);
        }
        // Without a kind code the original publication comes first: a later
        // correction or re-examination certificate often restates only some claims.
        records.sort_by(|a, b| {
            (a.claims.is_none(), &a.dates[0], &a.number).cmp(&(
                b.claims.is_none(),
                &b.dates[0],
                &b.number,
            ))
        });
        let record = records.remove(0);
        let others = others
            .iter()
            .map(|slot| format!("{}{}{}", id.country, id.number, kind_text(slot.kind)))
            .chain(records.iter().map(|r| r.number.replace('-', "")))
            .collect();
        Ok(Some(Hit { record, others }))
    }
}

fn is_complete(dir: &Path, file: &FileInfo) -> bool {
    fs::metadata(dir.join(&file.name)).is_ok_and(|m| m.is_file() && m.len() == file.size)
}
fn u64_at(row: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(row[at..at + 8].try_into().expect("eight bytes"))
}
fn u32_at(row: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(row[at..at + 4].try_into().expect("four bytes"))
}
fn take_varint(data: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first().ok_or_else(corrupt)?;
        *data = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Ok(value);
        }
    }
    Err(corrupt())
}
fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}
fn is_date(date: &str) -> bool {
    date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit())
}
fn kind_bytes(kind: &str) -> Kind {
    let mut bytes = kind.bytes();
    [bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)]
}
fn kind_text(kind: Kind) -> String {
    kind.iter()
        .filter(|b| **b != 0)
        .map(|b| char::from(*b))
        .collect()
}
/// Key and kind of a DOCDB number such as US-2495842-A.
fn split_number(number: &str) -> Option<(u64, Kind)> {
    let mut parts = number.split('-');
    let (country, serial) = (parts.next()?, parts.next()?);
    let kind = parts.next().unwrap_or("");
    if parts.next().is_some() || kind.len() > 2 || !kind.is_ascii() {
        return None;
    }
    Some((index_key(country, serial)?, kind_bytes(kind)))
}
fn unpack(packed: &[u8], dictionary: &[u8]) -> Result<Record> {
    let mut raw = Vec::new();
    zstd::stream::read::Decoder::with_dictionary(packed, dictionary)
        .map_err(|_| corrupt())?
        .take(MAX_RECORD)
        .read_to_end(&mut raw)
        .map_err(|_| corrupt())?;
    type Row = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let row: Row = serde_json::from_slice(&raw).map_err(|_| corrupt())?;
    Ok(Record {
        number: row.0,
        title: row.1,
        claims: row.2,
        dates: [row.3, row.4, row.5, row.6],
    })
}

// --- Claims ------------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct Claim {
    number: u32,
    text: String,
    depends_on: Vec<u32>,
}

/// Split the dataset's single claims string. Returns claims and cancelled numbers.
///
/// Claims are separated by blank lines, so a number inside a sentence is never a
/// boundary. Publications write the number as "1.", "1 .", "1 )", "1 :" or "1 /", and
/// cancelled claims as "1 - 13 . (canceled)" or "1 .- 13 . (canceled)".
fn split_claims(raw: &str) -> (Vec<Claim>, Vec<String>) {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:\A|\n[^\S\n]*\n)\s*((\d{1,4})((?:\s*(?:\.?\s*[-–]|,|and|to|through)\s*\d{1,4})*)(?:\s*[.):/]+|\s+-))(?:\s|[^\s\d])",
        )
        .expect("claim number regex")
    });
    static CANCELLED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\A\W{0,3}(?:claims?\s+)?(?:cancel|deleted)").expect("cancelled regex")
    });
    static ARTICLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\A\s+(?:An?|The)\s").expect("article regex"));
    struct Mark {
        number: u32,
        list: Option<String>,
        start: usize,
        body: usize,
    }
    let mut marks = Vec::new();
    let mut from = 0;
    while let Some(found) = MARK.captures_at(raw, from) {
        let (whole, label) = (found.get(0).expect("match"), found.get(1).expect("label"));
        from = label.end();
        let list = (!found[3].is_empty()).then(|| {
            format!("{}{}", &found[2], &found[3])
                .replace(|c: char| c.is_whitespace() || c == '.', "")
        });
        let body = &raw[label.end()..];
        // "1 - A device" is a claim; other dashes belong to formulas.
        let dash = label.as_str().ends_with('-') && !ARTICLE.is_match(body);
        if dash || (list.is_some() && !CANCELLED.is_match(body)) {
            continue;
        }
        marks.push(Mark {
            number: found[2].parse().expect("at most four digits"),
            list,
            start: whole.start(),
            body: label.end(),
        });
    }
    // A numbered paragraph inside a claim breaks the sequence: keep the longest
    // strictly increasing run and leave the other numbers in their claim's text.
    let mut best: Vec<(usize, Option<usize>)> = Vec::with_capacity(marks.len());
    for i in 0..marks.len() {
        let previous = (0..i)
            .filter(|&j| marks[j].number < marks[i].number)
            .max_by_key(|&j| (best[j].0, j));
        best.push((previous.map_or(1, |j| best[j].0 + 1), previous));
    }
    let mut at = (0..marks.len()).max_by_key(|&i| (best[i].0, std::cmp::Reverse(i)));
    let mut kept = Vec::new();
    while let Some(i) = at {
        kept.push(i);
        at = best[i].1;
    }
    kept.reverse();

    let mut claims = Vec::new();
    let mut cancelled = Vec::new();
    let lead = kept.first().map_or(raw, |&i| &raw[..marks[i].start]).trim();
    // "What is claimed is:" is not a claim; unnumbered text before claim 2 is claim 1.
    let unnumbered = kept.first().is_none_or(|&i| marks[i].number > 1);
    if unnumbered && !lead.is_empty() && !lead.ends_with(':') {
        claims.push(claim(1, lead));
    }
    for (position, &i) in kept.iter().enumerate() {
        let mark = &marks[i];
        let end = kept
            .get(position + 1)
            .map_or(raw.len(), |&n| marks[n].start);
        let body = &raw[mark.body..end];
        if CANCELLED.is_match(body) {
            cancelled.push(mark.list.clone().unwrap_or_else(|| mark.number.to_string()));
        } else if !body.trim().is_empty() {
            claims.push(claim(mark.number, body));
        }
    }
    (claims, cancelled)
}

fn claim(number: u32, body: &str) -> Claim {
    // Markup removal left "claim 1 , wherein" and, where the word itself was inside the
    // reference, "The method of  1 , wherein".
    static SPACED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(claims?\s+\d+)\s+([,;.:])").expect("spacing regex"));
    static BARE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A\s*(?:An?|The)\s[^.,;:]{1,90}?\s(?:of|in|to|by|with|from)\s{2,}(\d{1,3})\s+(?:,|wherein|further|where|in which)")
            .expect("bare reference regex")
    });
    let text = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = SPACED.replace_all(&text, "$1$2");
    let mut depends_on = google::dependencies(&text, "", number);
    if depends_on.is_empty() {
        depends_on.extend(
            BARE.captures(body)
                .and_then(|c| c[1].parse::<u32>().ok())
                .filter(|&n| n > 0 && n < number),
        );
    }
    Claim {
        number,
        text: format!("{number}. {text}"),
        depends_on,
    }
}

// --- Commands ----------------------------------------------------------------

/// Answer show or claims from the index. None means the index lacks the document
/// (or, for claims, its English claims), so another provider may be asked.
pub fn document(id: &PatentId, command: &str) -> Result<Option<Answer>> {
    lookup(id, command, true)
}

/// Like document, but reads only the local index folder: no HTTP index and no Google.
pub fn document_local(id: &PatentId, command: &str) -> Result<Option<Answer>> {
    lookup(id, command, false)
}

/// Whether a lookup has any claims index to read; without one, "not found" would be untrue.
pub fn configured(remote_allowed: bool) -> Result<bool> {
    Ok(configured_dir()?.is_some() || (remote_allowed && configured_url().is_some()))
}

fn lookup(id: &PatentId, command: &str, remote_allowed: bool) -> Result<Option<Answer>> {
    let mut seen = None;
    if let Some(dir) = configured_dir()? {
        let index = Index::local(dir)?;
        if let Some(hit) = index.lookup(id)? {
            return Ok(answer(&index, id, command, hit));
        }
        seen = Some(index.manifest.version);
    }
    if !remote_allowed {
        return Ok(None);
    }
    let Some(url) = configured_url() else {
        return Ok(None);
    };
    let mut index = Index::remote(&url, false)?;
    if seen.as_ref() == Some(&index.manifest.version) {
        return Ok(None);
    }
    let hit = match index.lookup(id) {
        // The saved manifest names files that a newer version has replaced.
        Err(e) if e.code == "index_not_found" => {
            index = Index::remote(&url, true)?;
            index.lookup(id)?
        }
        result => result?,
    };
    Ok(hit.and_then(|hit| answer(&index, id, command, hit)))
}

fn answer(index: &Index, id: &PatentId, command: &str, hit: Hit) -> Option<Answer> {
    let Hit { record, others } = hit;
    let only_claims = command == "claims";
    if only_claims && record.claims.is_none() {
        return None;
    }
    let mut warnings = vec![NOTE];
    let mut complete = only_claims;
    let mut payload = json!({"publication_number": record.number.replace('-', "")});
    if let Some(raw) = &record.claims {
        let (claims, cancelled) = split_claims(raw);
        let independent = claims.iter().filter(|c| c.depends_on.is_empty()).count();
        let last = claims.last().map_or(0, |c| c.number as usize);
        if claims.len() == 1 && record.dates[0].as_deref().is_some_and(|d| d < "19760101") {
            warnings.push(SINGLE);
            complete = false;
        } else if cancelled.is_empty() && claims.len() < last {
            warnings.push(GAPS);
            complete = false;
        }
        payload["claim_count"] = json!(claims.len());
        payload["independent_claim_count"] = json!(independent);
        payload["claims"] = claims
            .into_iter()
            .map(|c| {
                json!({"number":c.number, "text":c.text, "original_text":null, "translated_from":null,
                    "independent":c.depends_on.is_empty(), "depends_on":c.depends_on})
            })
            .collect();
        if !cancelled.is_empty() {
            payload["cancelled_claims"] = json!(cancelled);
        }
    } else {
        warnings.push(NO_CLAIMS);
        for field in ["claims", "claim_count", "independent_claim_count"] {
            payload[field] = Value::Null;
        }
    }
    if !others.is_empty() {
        payload["other_publications"] = json!(others);
    }
    if !only_claims {
        warnings.push(PARTIAL);
        let [publication, grant, filing, priority] = record.dates.each_ref().map(|date| {
            date.as_ref()
                .filter(|d| is_date(d))
                .map(|d| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]))
        });
        payload["title"] = json!(record.title);
        payload["publication_date"] = json!(publication);
        payload["grant_date"] = json!(grant);
        payload["filing_date"] = json!(filing);
        payload["priority_date"] = json!(priority);
    }
    let at = index.manifest.created_at;
    let location = if index.used_remote.get() {
        "remote"
    } else {
        "local"
    };
    Some(Answer {
        query: json!({"command":command, "id":id}),
        sources: vec![
            json!({"provider":"index", "version":index.manifest.version, "location":location,
            "retrieved_at":crate::output::timestamp(at), "cached":false}),
        ],
        at,
        cached: false,
        complete,
        warnings,
        payload,
        list: false,
    })
}

fn describe(index: &Index, url: Option<&str>) -> Value {
    let manifest = &index.manifest;
    let present = |files: &[FileInfo]| files.iter().filter(|f| is_complete(&index.dir, f)).count();
    json!({"version":manifest.version, "created_at":crate::output::timestamp(manifest.created_at),
        "source":manifest.source, "license":manifest.license,
        "publications":manifest.countries.values().map(|c| c.rows).sum::<u64>(),
        "with_claims":manifest.countries.values().map(|c| c.with_claims).sum::<u64>(),
        "countries":manifest.countries, "skipped":manifest.skipped, "duplicates":manifest.duplicates,
        "key_bytes":manifest.keys.size, "total_bytes":manifest.files().map(|f| f.size).sum::<u64>(),
        "directory":index.dir, "url":url, "key_file_local":is_complete(&index.dir, &manifest.keys),
        "shards":manifest.shards.len(), "shards_local":present(&manifest.shards)})
}

pub(crate) fn verify_install(dir: &Path) -> Result<()> {
    let index = Index::local(dir.to_owned())?;
    if index.manifest.files().any(|file| !is_complete(dir, file)) {
        return Err(corrupt());
    }
    Ok(())
}

pub fn status() -> Result<Value> {
    let mut indexes = Vec::new();
    let mut installed = crate::distribution::status()?;
    if let Some(dir) = configured_dir()? {
        let index = Index::local(dir)?;
        let description = describe(&index, None);
        installed["claims"] = json!({"path":index.dir, "installed":index.manifest.files().all(|f| is_complete(&index.dir, f)), "version":index.manifest.version});
        indexes.push(description);
    }
    let mut remote_error = None;
    if let Some(url) = configured_url() {
        match Index::remote(&url, false) {
            Ok(index) => indexes.push(describe(&index, Some(&url))),
            Err(e) => remote_error = Some(e.code),
        }
    }
    Ok(
        json!({"configured": !indexes.is_empty() || installed["bm25"]["installed"] == true
        || installed["citations"]["installed"] == true, "indexes": indexes,
        "installed": installed, "remote_error": remote_error}),
    )
}

pub fn pull(full: bool) -> Result<Value> {
    let url = configured_url().ok_or_else(|| {
        Error::new(
            "index_not_configured",
            "Set PATGR_INDEX_URL to the base URL of a published patent index.",
        )
    })?;
    let index = Index::remote(&url, true)?;
    let remote = index.remote.as_ref().expect("opened as remote");
    let wanted = if full { usize::MAX } else { 2 };
    for file in index.manifest.files().take(wanted) {
        if is_complete(&index.dir, file) {
            continue;
        }
        // An interrupted download continues from the bytes it already has.
        let part = index.dir.join(format!("{}.part", file.name));
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        let have = if have < file.size { have } else { 0 };
        let mut out = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(have == 0)
            .open(&part)
            .map_err(io_error)?;
        out.seek(SeekFrom::Start(have)).map_err(io_error)?;
        let mut body = remote.get(&file.name, have, None)?.take(file.size - have);
        io::copy(&mut body, &mut out).map_err(|_| {
            unavailable(
                "The index download was interrupted; run patgr index pull again to continue.",
            )
        })?;
        out.sync_all().map_err(io_error)?;
        if fs::metadata(&part).map_err(io_error)?.len() != file.size {
            return Err(unavailable(
                "The index download was interrupted; run patgr index pull again to continue.",
            ));
        }
        fs::rename(&part, index.dir.join(&file.name)).map_err(io_error)?;
        eprintln!("pulled {} ({} bytes)", file.name, file.size);
    }
    Ok(describe(&index, Some(&url)))
}

// --- Building ----------------------------------------------------------------

#[derive(Deserialize)]
struct Row {
    publication_number: String,
    title: Option<String>,
    claims: Option<String>,
    publication_date: Option<String>,
    grant_date: Option<String>,
    filing_date: Option<String>,
    priority_date: Option<String>,
}

fn build_error(message: String) -> Error {
    Error::with_message("index_build_failed", message)
}
fn file_error(path: &Path) -> impl Fn(io::Error) -> Error + '_ {
    move |e| build_error(format!("{}: {e}", path.display()))
}

struct Encoded {
    key: u64,
    kind: Kind,
    country: String,
    with_claims: bool,
    data: Vec<u8>,
}

/// A source row as record JSON; None for a number the key cannot represent.
fn encode(line: &[u8]) -> serde_json::Result<Option<Encoded>> {
    let row: Row = serde_json::from_slice(line)?;
    let Some((key, kind)) = split_number(&row.publication_number) else {
        return Ok(None);
    };
    let text = |value: Option<String>| {
        value
            .map(|v| html_escape::decode_html_entities(&v).into_owned())
            .filter(|v| !v.trim().is_empty())
    };
    let date = |value: Option<String>| value.filter(|d| is_date(d));
    let claims = text(row.claims);
    let data = serde_json::to_vec(&(
        &row.publication_number,
        text(row.title),
        &claims,
        date(row.publication_date),
        date(row.grant_date),
        date(row.filing_date),
        date(row.priority_date),
    ))?;
    Ok(Some(Encoded {
        key,
        kind,
        country: row.publication_number[..2].to_owned(),
        with_claims: claims.is_some(),
        data,
    }))
}

fn read_part(path: &Path, mut each: impl FnMut(usize, &[u8]) -> Result<bool>) -> Result<()> {
    let file = fs::File::open(path).map_err(file_error(path))?;
    let mut lines = BufReader::with_capacity(1 << 20, flate2::read::MultiGzDecoder::new(file));
    let mut line = Vec::new();
    for number in 1.. {
        line.clear();
        if lines
            .read_until(b'\n', &mut line)
            .map_err(file_error(path))?
            == 0
            || !each(number, &line)?
        {
            break;
        }
    }
    Ok(())
}

fn train(parts: &[PathBuf]) -> Result<Vec<u8>> {
    let mut samples = Vec::new();
    for path in parts.iter().step_by(parts.len().div_ceil(40)) {
        read_part(path, |number, line| {
            if number % 10 == 1 {
                if let Ok(Some(mut row)) = encode(line) {
                    row.data.truncate(8192);
                    samples.push(row.data);
                }
            }
            Ok(number < 5000)
        })?;
    }
    zstd::dict::from_samples(&samples, DICT_SIZE)
        .map_err(|_| build_error("The source is too small to train a dictionary.".into()))
}

/// Records wait here grouped by key range, so the final pass sorts one group at a time.
struct Spill<'a> {
    dir: &'a Path,
    groups: HashMap<u64, Vec<u8>>,
}
impl Spill<'_> {
    fn push(&mut self, key: u64, kind: Kind, record: &[u8]) -> Result<()> {
        let buffer = || Vec::with_capacity(FLUSH + FLUSH / 4);
        let group = self.groups.entry(key >> 17).or_insert_with(buffer);
        group.extend(key.to_le_bytes());
        group.extend(kind);
        group.extend((record.len() as u32).to_le_bytes());
        group.extend(record);
        if group.len() >= FLUSH {
            Self::write(self.dir, key >> 17, group)?;
            group.clear();
        }
        Ok(())
    }
    fn write(dir: &Path, group: u64, data: &[u8]) -> Result<()> {
        let path = dir.join(format!("{group:012x}"));
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(data))
            .map_err(file_error(&path))
    }
}

/// Writes shards and key blocks from records that arrive in key order.
struct Output {
    out: PathBuf,
    version: String,
    shards: Vec<FileInfo>,
    shard: BufWriter<fs::File>,
    keys: BufWriter<fs::File>,
    keys_len: u64,
    directory: Vec<u8>,
    block: Vec<(u64, Kind, u64)>,
    block_start: u64,
}
impl Output {
    fn create(out: &Path, name: &str) -> Result<BufWriter<fs::File>> {
        let path = out.join(name);
        fs::File::create(&path)
            .map(|f| BufWriter::with_capacity(1 << 20, f))
            .map_err(file_error(&path))
    }
    fn finish_file(&self, file: &mut BufWriter<fs::File>) -> Result<()> {
        file.flush()
            .and_then(|()| file.get_ref().sync_all())
            .map_err(file_error(&self.out))
    }
    fn shard_name(version: &str, number: usize) -> String {
        format!("patgr-{version}-{number:03}.shard")
    }
    fn new(out: &Path, version: &str) -> Result<Self> {
        let name = Self::shard_name(version, 0);
        Ok(Self {
            out: out.to_owned(),
            version: version.to_owned(),
            shard: Self::create(out, &name)?,
            shards: vec![FileInfo { name, size: 0 }],
            keys: Self::create(out, &format!("patgr-{version}.keys"))?,
            keys_len: 0,
            directory: Vec::new(),
            block: Vec::with_capacity(BLOCK),
            block_start: 0,
        })
    }
    fn push(&mut self, key: u64, kind: Kind, record: &[u8]) -> Result<()> {
        // One number's records never straddle a block, so a lookup reads one block.
        if self.block.last().is_some_and(|last| last.0 != key) {
            let full = self.shards.last().expect("open shard").size >= SHARD_LIMIT;
            if full || self.block.len() >= BLOCK {
                self.end_block()?;
            }
            if full {
                let name = Self::shard_name(&self.version, self.shards.len());
                let next = Self::create(&self.out, &name)?;
                let mut done = std::mem::replace(&mut self.shard, next);
                self.finish_file(&mut done)?;
                self.shards.push(FileInfo { name, size: 0 });
                self.block_start = 0;
            }
        }
        self.shard
            .write_all(record)
            .map_err(file_error(&self.out))?;
        self.shards.last_mut().expect("open shard").size += record.len() as u64;
        self.block.push((key, kind, record.len() as u64));
        Ok(())
    }
    fn end_block(&mut self) -> Result<()> {
        let Some(&(first, ..)) = self.block.first() else {
            return Ok(());
        };
        let mut raw = Vec::new();
        let mut previous = first;
        for &(key, ..) in &self.block {
            put_varint(&mut raw, key - previous);
            previous = key;
        }
        for (_, kind, _) in &self.block {
            raw.extend(kind);
        }
        for &(.., len) in &self.block {
            put_varint(&mut raw, len);
        }
        let packed = zstd::bulk::compress(&raw, 19).map_err(file_error(&self.out))?;
        self.keys
            .write_all(&packed)
            .map_err(file_error(&self.out))?;
        let count = u16::try_from(self.block.len())
            .map_err(|_| build_error("Too many records share one number.".into()))?;
        let shard = u16::try_from(self.shards.len() - 1)
            .map_err(|_| build_error("Too many shards.".into()))?;
        self.directory.extend(first.to_le_bytes());
        self.directory.extend(self.block_start.to_le_bytes());
        self.directory.extend(self.keys_len.to_le_bytes());
        self.directory.extend((packed.len() as u32).to_le_bytes());
        self.directory.extend(shard.to_le_bytes());
        self.directory.extend(count.to_le_bytes());
        self.keys_len += packed.len() as u64;
        self.block_start = self.shards.last().expect("open shard").size;
        self.block.clear();
        Ok(())
    }
}

pub fn build(src: &Path, out: &Path, threads: usize, level: i32) -> Result<Value> {
    let mut parts = Vec::new();
    for entry in fs::read_dir(src).map_err(file_error(src))? {
        let path = entry.map_err(file_error(src))?.path();
        let name = path.to_string_lossy();
        if name.ends_with(".gstmp") {
            return Err(build_error(format!(
                "{name}: the source is still downloading."
            )));
        }
        if name.ends_with(".jsonl.gz") {
            parts.push(path);
        }
    }
    parts.sort();
    if parts.is_empty() {
        return Err(build_error("The source has no .jsonl.gz parts.".into()));
    }
    fs::create_dir_all(out).map_err(file_error(out))?;
    let now = Utc::now();
    let version = now.format("%Y%m%dT%H%M%SZ").to_string();
    let temp = out.join(format!("tmp-{version}"));
    fs::create_dir(&temp).map_err(file_error(&temp))?;
    let result = build_into(
        &parts,
        out,
        &temp,
        &version,
        now.timestamp(),
        threads,
        level,
    );
    let cleaned = fs::remove_dir_all(&temp).map_err(file_error(&temp));
    let manifest = result?;
    cleaned?;
    let raw = serde_json::to_vec_pretty(&manifest).expect("manifest JSON");
    // The manifest goes last: without it the folder is not an index.
    write_file(out, MANIFEST, &raw).map_err(file_error(out))?;
    Ok(describe(&Index::local(out.to_owned())?, None))
}

#[derive(Default)]
struct Totals {
    countries: BTreeMap<String, Count>,
    skipped: u64,
}

fn build_into(
    parts: &[PathBuf],
    out: &Path,
    temp: &Path,
    version: &str,
    created_at: i64,
    threads: usize,
    level: i32,
) -> Result<Manifest> {
    let dictionary = train(parts)?;
    let prepared = zstd::dict::EncoderDictionary::copy(&dictionary, level);
    let spill = Mutex::new(Spill {
        dir: temp,
        groups: HashMap::new(),
    });
    let totals = Mutex::new(Totals::default());
    let (next, done, failed) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicBool::new(false),
    );
    let work = || -> Result<()> {
        let mut compressor =
            zstd::bulk::Compressor::with_prepared_dictionary(&prepared).map_err(file_error(out))?;
        compressor.include_checksum(true).map_err(file_error(out))?;
        while let Some(path) = parts.get(next.fetch_add(1, Ordering::Relaxed)) {
            let mut mine = Totals::default();
            let mut batch = Vec::new();
            let mut waiting = 0;
            let send = |batch: &mut Vec<(u64, Kind, Vec<u8>)>| -> Result<()> {
                let mut spill = spill.lock().expect("spill lock");
                batch
                    .drain(..)
                    .try_for_each(|(key, kind, record)| spill.push(key, kind, &record))
            };
            read_part(path, |number, line| {
                let row = encode(line)
                    .map_err(|e| build_error(format!("{} line {number}: {e}", path.display())))?;
                let Some(row) = row else {
                    if mine.skipped < 3 {
                        let text = String::from_utf8_lossy(&line[..line.len().min(120)]);
                        eprintln!("skipped: {}", text.trim_end());
                    }
                    mine.skipped += 1;
                    return Ok(true);
                };
                let count = mine.countries.entry(row.country).or_default();
                count.rows += 1;
                count.with_claims += u64::from(row.with_claims);
                let record = compressor.compress(&row.data).map_err(file_error(path))?;
                waiting += record.len();
                batch.push((row.key, row.kind, record));
                if waiting >= 1 << 20 {
                    waiting = 0;
                    send(&mut batch)?;
                }
                Ok(!failed.load(Ordering::Relaxed))
            })?;
            send(&mut batch)?;
            let mut all = totals.lock().expect("totals lock");
            all.skipped += mine.skipped;
            for (country, count) in mine.countries {
                let sum = all.countries.entry(country).or_default();
                sum.rows += count.rows;
                sum.with_claims += count.with_claims;
            }
            let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
            if finished % 50 == 0 || finished == parts.len() {
                eprintln!("compressed {finished}/{} parts", parts.len());
            }
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    work().inspect_err(|_| {
                        failed.store(true, Ordering::Relaxed);
                        next.store(parts.len(), Ordering::Relaxed);
                    })
                })
            })
            .collect();
        workers
            .into_iter()
            .try_for_each(|worker| worker.join().expect("index worker"))
    })?;

    let mut spill = spill.into_inner().expect("spill lock");
    let groups = std::mem::take(&mut spill.groups);
    let mut order: Vec<u64> = groups.keys().copied().collect();
    for (group, data) in groups {
        Spill::write(temp, group, &data)?;
    }
    order.sort_unstable();
    let mut output = Output::new(out, version)?;
    let mut duplicates = 0;
    let mut data = Vec::new();
    for group in order {
        let path = temp.join(format!("{group:012x}"));
        data.clear();
        fs::File::open(&path)
            .and_then(|mut f| f.read_to_end(&mut data))
            .map_err(file_error(&path))?;
        fs::remove_file(&path).map_err(file_error(&path))?;
        let mut entries = Vec::new();
        let mut at = 0;
        while at < data.len() {
            let len = u32_at(&data, at + 10) as usize;
            let kind = [data[at + 8], data[at + 9]];
            at += 14 + len;
            entries.push((u64_at(&data, at - 14 - len), kind, &data[at - len..at]));
        }
        // Of repeated rows keep the fullest one.
        entries.sort_unstable_by_key(|e| (e.0, e.1, std::cmp::Reverse(e.2.len())));
        let before = entries.len();
        entries.dedup_by_key(|e| (e.0, e.1));
        duplicates += (before - entries.len()) as u64;
        for (key, kind, record) in entries {
            output.push(key, kind, record)?;
        }
    }
    output.end_block()?;
    let directory = std::mem::take(&mut output.directory);
    output.keys.write_all(&directory).map_err(file_error(out))?;
    let dir_offset = output.keys_len;
    let Output {
        mut shard,
        mut keys,
        shards,
        ..
    } = output;
    for file in [&mut shard, &mut keys] {
        file.flush()
            .and_then(|()| file.get_ref().sync_all())
            .map_err(file_error(out))?;
    }
    let dictionary_name = format!("patgr-{version}.dict");
    write_file(out, &dictionary_name, &dictionary).map_err(file_error(out))?;
    let totals = totals.into_inner().expect("totals lock");
    Ok(Manifest {
        format: FORMAT,
        version: version.to_owned(),
        created_at,
        source: SOURCE.into(),
        license: LICENSE.into(),
        countries: totals.countries,
        skipped: totals.skipped,
        duplicates,
        dictionary: FileInfo {
            name: dictionary_name,
            size: dictionary.len() as u64,
        },
        keys: FileInfo {
            name: format!("patgr-{version}.keys"),
            size: dir_offset + directory.len() as u64,
        },
        dir_offset,
        shards,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(raw: &str) -> (Vec<(u32, Vec<u32>)>, Vec<String>) {
        let (claims, cancelled) = split_claims(raw);
        (
            claims
                .into_iter()
                .map(|c| (c.number, c.depends_on))
                .collect(),
            cancelled,
        )
    }

    #[test]
    fn number_styles_in_the_dataset() {
        let gap = " \n     \n     \n       ";
        for (a, b, c) in [
            ("1. ", "2. ", "3. "),
            ("1 . ", "2 . ", "3 . "),
            ("1 ) ", "2 ) ", "3 ) "),
            ("1 : ", "2 : ", "3 : "),
            ("1 / ", "2 / ", "3 / "),
            ("1.. ", "2.. ", "3.. "),
            ("1 - ", "2 - ", "3 - "),
        ] {
            let raw = format!("What is claimed is: \n     \n       {a}A tool of 2. 5 mm comprising:\n 2. a duct; and \n 3. a nozzle.{gap}{b}The tool of  claim 1 , wherein it turns.{gap}{c}A method.");
            let (claims, cancelled) = split_claims(&raw);
            assert!(cancelled.is_empty());
            assert_eq!(claims.len(), 3, "{raw}");
            assert_eq!(
                claims[0].text,
                "1. A tool of 2. 5 mm comprising: 2. a duct; and 3. a nozzle."
            );
            assert_eq!(claims[1].text, "2. The tool of claim 1, wherein it turns.");
            assert_eq!(claims[1].depends_on, [1]);
            assert!(claims[2].depends_on.is_empty());
        }
    }

    #[test]
    fn cancelled_missing_and_unnumbered_claims() {
        let raw = "1 - 13 . (Cancel)  \n     \n     \n         14 . A method.\n \n \n 15. (canceled)\n \n \n 16 . The method of  14 , wherein x.";
        assert_eq!(
            numbers(raw),
            (
                vec![(14, vec![]), (16, vec![14])],
                vec!["1-13".into(), "15".into()]
            )
        );
        assert_eq!(
            numbers("1 .- 55 . (canceled) \n \n \n 56 . A monitor.\n \n \n 2 - C 6 alkyl"),
            (vec![(56, vec![])], vec!["1-55".into()])
        );
        assert_eq!(
            numbers("The ornamental design for a lamp, as shown."),
            (vec![(1, vec![])], vec![])
        );
        // Old patents often carry one exemplary claim under its own number.
        assert_eq!(
            numbers("12. A PROCESS ACCORDING TO CLAIM 3, WHEREIN X."),
            (vec![(12, vec![3])], vec![])
        );
        assert_eq!(
            numbers("A lamp. \n \n \n 2. The lamp of claim 1."),
            (vec![(1, vec![]), (2, vec![1])], vec![])
        );
        // A numbered paragraph inside claim 2 does not hide claim 3.
        assert_eq!(
            numbers("1. A.\n \n \n 2. B by claim 1:\n \n 900. odd\n \n \n 3. C.\n \n \n 4. D."),
            (
                vec![(1, vec![]), (2, vec![1]), (3, vec![]), (4, vec![])],
                vec![]
            )
        );
        assert_eq!(numbers(" \n "), (vec![], vec![]));
    }

    #[test]
    fn manifest_names_cannot_leave_the_index_folder() {
        let raw = |name: &str| {
            json!({"format":1,"version":"v","created_at":0,"source":"s","license":"l","countries":{},
                "skipped":0,"duplicates":0,"dictionary":{"name":name,"size":1},
                "keys":{"name":"k","size":32},"dir_offset":0,"shards":[]})
            .to_string()
        };
        assert!(Manifest::parse(raw("a-1.dict").as_bytes()).is_ok());
        for name in ["../a", "/etc/a", ".a", "", "a\\b"] {
            assert_eq!(
                Manifest::parse(raw(name).as_bytes()).unwrap_err().code,
                "index_corrupt"
            );
        }
    }

    #[test]
    fn varints_round_trip_and_reject_truncation() {
        for value in [0, 1, 127, 128, 300, u64::from(u32::MAX), u64::MAX] {
            let mut data = Vec::new();
            put_varint(&mut data, value);
            assert_eq!(take_varint(&mut data.as_slice()).unwrap(), value);
            assert!(take_varint(&mut &data[..data.len() - 1]).is_err());
        }
    }
}
