//! Local, one-hop US candidates from US publication and KR application seeds.
//! `scripts/build_citations.py` writes PATCIT01, little endian: the 8-byte magic,
//! four u32 counts (US, KR, links, US-US links), then sorted 32-byte records
//! (16-byte zero-padded key, date, family, cited start, citing start). One final
//! sentinel ends both lists. Two arrays of u32 row IDs follow, cited then citing.
//! A KR application can have multiple dated records. Never use a grant's links
//! just because an earlier publication of that application is eligible.

use crate::{
    check::valid_compact_date,
    error::{Error, Result},
    prior_art::{Hit, PriorArtSource, PriorQuery},
};
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

const HEADER: u64 = 24;
const ROW: u64 = 32;
pub const DEFAULT_SEEDS: usize = 10;

fn corrupt() -> Error {
    Error::new(
        "index_corrupt",
        "Damaged or unsupported local citation table.",
    )
}

fn word(buf: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(buf[i..i + 4].try_into().expect("fixed-width field"))
}

struct Record {
    key: [u8; 16],
    date: u32,
    family: u32,
    cited: Range<u32>,
    citing: Range<u32>,
}

impl Record {
    fn eligible(&self, cutoff: Option<&str>) -> bool {
        if self.family == 0 || self.date < 10_000_000 {
            return false;
        }
        let date = self.date.to_string();
        cutoff.is_none_or(|cut| date.as_str() < cut) && valid_compact_date(&date)
    }

    fn number(&self) -> Result<String> {
        let key = std::str::from_utf8(&self.key)
            .map_err(|_| corrupt())?
            .trim_end_matches('\0');
        if !key.starts_with("US") || !key.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(corrupt());
        }
        Ok(key.to_owned())
    }
}

pub struct CitationTable {
    file: File,
    rows: u32,
    kr: u32,
    links: u32,
    us_links: u32,
}

impl CitationTable {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(|_| {
            Error::new("index_unavailable", "Cannot open the local citation table.")
        })?;
        let mut buf = [0; 24];
        file.read_exact(&mut buf).map_err(|_| corrupt())?;
        let (us, kr, links, us_links) = (
            word(&buf, 8),
            word(&buf, 12),
            word(&buf, 16),
            word(&buf, 20),
        );
        let rows = us.checked_add(kr).ok_or_else(corrupt)?;
        let size = HEADER + (u64::from(rows) + 1) * ROW + u64::from(links) * 8;
        if &buf[..8] != b"PATCIT01"
            || us == 0
            || us_links > links
            || file.metadata().map_err(|_| corrupt())?.len() != size
        {
            return Err(corrupt());
        }
        Ok(Self {
            file,
            rows,
            kr,
            links,
            us_links,
        })
    }

    pub fn describe(&self) -> Value {
        json!({"kind":"citations", "format":1, "hops":1, "seeds_per_lane":DEFAULT_SEEDS,
               "us_claims":self.rows - self.kr, "kr_seed_publications":self.kr,
               "links":self.links, "us_to_us":self.us_links,
               "source":"Google Patents Public Data (IFI CLAIMS and Google, CC BY 4.0)"})
    }

    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let mut file = &self.file;
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(buf))
            .map_err(|_| corrupt())
    }

    fn row(&self, id: u32) -> Result<Record> {
        if id >= self.rows {
            return Err(corrupt());
        }
        let mut buf = [0; 64];
        self.read(HEADER + ROW * u64::from(id), &mut buf)?;
        let range = |i| {
            let (a, b) = (word(&buf, i), word(&buf, i + 32));
            if a > b || b > self.links {
                return Err(corrupt());
            }
            Ok(a..b)
        };
        Ok(Record {
            key: buf[..16].try_into().expect("fixed-width key"),
            date: word(&buf, 16),
            family: word(&buf, 20),
            cited: range(24)?,
            citing: range(28)?,
        })
    }

    fn lookup(&self, number: &str) -> Result<Vec<Record>> {
        let compact = number.replace('-', "");
        let mut key = [0; 16];
        if compact.len() > key.len() {
            return Ok(vec![]);
        }
        key[..compact.len()].copy_from_slice(compact.as_bytes());
        let (mut lo, mut hi) = (0, self.rows);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.row(mid)?.key < key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut matches = Vec::new();
        while lo < self.rows {
            let row = self.row(lo)?;
            if row.key != key {
                break;
            }
            matches.push(row);
            lo += 1;
        }
        Ok(matches)
    }

    /// Extra candidates, never seeds for a second expansion. Each eligible seed
    /// family casts at most one vote per document, even for reciprocal links.
    pub fn expand<'a>(
        &self,
        lanes: impl Iterator<Item = impl Iterator<Item = &'a str>>,
        cutoff: Option<&str>,
        seed_limit: usize,
        limit: usize,
    ) -> Result<CitationSource> {
        if limit == 0 {
            return Ok(CitationSource { ranked: Vec::new() });
        }
        let mut blocked = BTreeSet::new();
        let mut seeds = Vec::new();
        for lane in lanes {
            for (rank, number) in lane.enumerate() {
                for row in self.lookup(number)? {
                    if row.eligible(cutoff) {
                        blocked.insert(row.family);
                        if rank < seed_limit {
                            seeds.push((rank, number, row));
                        }
                    }
                }
            }
        }
        seeds.sort_by_key(|(rank, _, _)| *rank);
        let mut votes = BTreeMap::new();
        let start = HEADER + (u64::from(self.rows) + 1) * ROW;
        for (rank, number, seed) in seeds {
            for (direction, base, ids) in [
                ("backward", 0, seed.cited),
                ("forward", self.links, seed.citing),
            ] {
                // Bound the read even for malformed offsets or highly cited seeds.
                let mut buf = [0; 4096];
                for pos in (ids.start..ids.end).step_by(buf.len() / 4) {
                    let len = usize::try_from(ids.end - pos)
                        .map_err(|_| corrupt())?
                        .min(buf.len() / 4)
                        * 4;
                    self.read(
                        start + (u64::from(base) + u64::from(pos)) * 4,
                        &mut buf[..len],
                    )?;
                    for &bytes in buf[..len].as_chunks::<4>().0 {
                        let id = u32::from_le_bytes(bytes);
                        // KR links are seed-only.
                        if id < self.kr {
                            continue;
                        }
                        if id >= self.rows {
                            return Err(corrupt());
                        }
                        let vote = votes.entry(id).or_insert_with(|| Vote {
                            rank,
                            number,
                            date: seed.date,
                            family: seed.family,
                            direction,
                            voters: BTreeSet::new(),
                        });
                        vote.voters.insert(seed.family);
                    }
                }
            }
        }
        let mut candidates = Vec::new();
        for (id, vote) in votes {
            let row = self.row(id)?;
            if row.eligible(cutoff) && !blocked.contains(&row.family) {
                candidates.push((row, vote));
            }
        }
        // Higher support, then closer seed, then more recent publication. Ties
        // remain in sorted key order. No extra votes for family duplicates.
        candidates
            .sort_by_key(|(row, vote)| (Reverse(vote.voters.len()), vote.rank, Reverse(row.date)));
        let mut ranked = Vec::new();
        for (row, vote) in candidates {
            if blocked.insert(row.family) {
                let support = u16::try_from(vote.voters.len()).map_err(|_| corrupt())?;
                let hit = Hit {
                    number: row.number()?,
                    date: Some(row.date.to_string()),
                    title: None,
                    classifications: Vec::new(),
                    score: f32::from(support),
                };
                let via = json!({"direction":vote.direction, "seed":vote.number,
                    "seed_publication_date":vote.date.to_string(), "seed_family_id":vote.family,
                    "family_id":row.family, "seed_families":support});
                ranked.push((hit, via));
                if ranked.len() >= limit {
                    break;
                }
            }
        }
        Ok(CitationSource { ranked })
    }
}

struct Vote<'a> {
    rank: usize,
    number: &'a str,
    date: u32,
    family: u32,
    direction: &'static str,
    voters: BTreeSet<u32>,
}

pub struct CitationSource {
    ranked: Vec<(Hit, Value)>,
}

impl CitationSource {
    pub fn attribution(&self, number: &str) -> Option<&Value> {
        self.ranked
            .iter()
            .find_map(|(hit, via)| (hit.number == number).then_some(via))
    }
}

impl PriorArtSource for CitationSource {
    fn name(&self) -> &'static str {
        "citations"
    }

    fn describe(&self) -> Value {
        json!({"kind":self.name(), "eligible":self.ranked.len()})
    }

    fn search(&self, _query: &PriorQuery, limit: usize) -> Result<Vec<Hit>> {
        Ok(self
            .ranked
            .iter()
            .take(limit)
            .map(|(hit, _)| hit.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_hop_filters_both_ends_and_keeps_kr_publication_dates_separate() {
        // Backward/forward edges include a sibling, a same-day publication,
        // an undated publication and a KR grant later than its application.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("citations.bin");
        let mut data = b"PATCIT01".to_vec();
        data.extend([6u32, 2, 8, 5].into_iter().flat_map(u32::to_le_bytes));
        for (key, fields) in [
            ("KR1020140131978", [20250101u32, 6, 0, 0]),
            ("KR1020140131978", [20130101, 6, 1, 0]),
            ("US11000A", [20120101, 1, 2, 1]),
            ("US12000A", [20110101, 2, 6, 4]),
            ("US13000A", [20110101, 1, 6, 5]),
            ("US14000A", [20160101, 3, 6, 6]),
            ("US15000A", [20240101, 4, 7, 7]),
            ("US16000A", [0, 5, 8, 7]),
            ("", [0, 0, 8, 8]),
        ] {
            data.extend(key.bytes());
            data.resize(data.len() + 16 - key.len(), 0);
            data.extend(fields.into_iter().flat_map(u32::to_le_bytes));
        }
        data.extend(
            [5u32, 2, 1, 3, 4, 7, 2, 2, 2, 1, 5, 6, 2, 2, 0, 2]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        std::fs::write(&path, data).unwrap();
        let table = CitationTable::open(&path).unwrap();
        let expand = |seed| {
            table
                .expand(
                    std::iter::once(std::iter::once(seed)),
                    Some("20240101"),
                    10,
                    10,
                )
                .unwrap()
        };
        let us = expand("US-11000-A");
        assert_eq!(us.ranked.len(), 2);
        assert_eq!(us.ranked[0].0.number, "US14000A");
        assert_eq!(us.ranked[0].1["direction"], "forward");
        assert_eq!(us.ranked[1].0.number, "US12000A");
        assert_eq!(us.ranked[1].1["direction"], "backward");
        assert!(expand("US15000A").ranked.is_empty());
        let kr = expand("KR1020140131978");
        assert_eq!(kr.ranked.len(), 1);
        assert_eq!(kr.ranked[0].0.number, "US11000A");
        assert_eq!(kr.ranked[0].1["seed_families"], 1);
    }
}
