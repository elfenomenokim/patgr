//! Korean prior-art lane: KIPRIS Plus word search (getWordSearch) through the existing kipris client.
//! Calls are counted per month against a local cap (1,000 per product, minus 2%); cached answers are free.

use crate::{
    cli::Paging,
    config,
    error::{Error, Result},
    id::PatentId,
    kipris::Client,
    prior_art::{focus_classes, Hit, PriorArtSource, PriorQuery},
};
use chrono::Utc;
use regex::Regex;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::LazyLock};

/// Prefix of Korean candidate numbers ("KR" plus the 13-digit application number).
pub const PREFIX: &str = "KR";
/// 1,000 calls per product per month, minus 2%.
pub const MONTHLY_CAP: u64 = 980;
const SEARCH_ROWS: u16 = 50;
/// A second, broader query runs when the first returns fewer than this many items.
const BROAD_BELOW: usize = 10;
const MAX_KEYWORDS: usize = 4;

/// English technical terms mapped to Korean search words (English ideas only).
const EN_KO: &[(&str, &str)] = &[
    ("uv", "자외선"),
    ("ultraviolet", "자외선"),
    ("led", "발광다이오드"),
    ("leds", "발광다이오드"),
    ("sterilize", "살균"),
    ("sterilizes", "살균"),
    ("sterilizing", "살균"),
    ("sterilization", "살균"),
    ("sterilizer", "살균기"),
    ("disinfect", "소독"),
    ("disinfects", "소독"),
    ("earbud", "이어폰"),
    ("earbuds", "이어폰"),
    ("earphone", "이어폰"),
    ("earphones", "이어폰"),
    ("headset", "헤드셋"),
    ("case", "케이스"),
    ("charging", "충전"),
    ("charge", "충전"),
    ("wireless", "무선"),
    ("bluetooth", "블루투스"),
    ("phone", "스마트폰"),
    ("smartphone", "스마트폰"),
    ("app", "앱"),
    ("status", "상태"),
    ("vacuum", "진공"),
    ("cleaner", "청소기"),
    ("duct", "덕트"),
];

/// Broader Korean words for the second query: the first keyword's synonym replaces it.
const SYNONYMS: &[(&str, &[&str])] = &[
    ("살균", &["소독", "멸균"]),
    ("자외선", &["UV", "자외선살균"]),
    ("발광다이오드", &["LED"]),
    ("이어폰", &["이어버드", "무선이어폰"]),
    ("충전", &["충전기"]),
    ("케이스", &["하우징", "거치대"]),
    ("블루투스", &["무선통신"]),
    ("스마트폰", &["휴대폰", "단말기"]),
    ("소독", &["살균", "멸균"]),
    ("청소기", &["진공청소기"]),
];

/// Generic words that carry no search value in a patent query.
const STOP: &[&str] = &[
    "있는",
    "하는",
    "되는",
    "알려",
    "주는",
    "상태",
    "정보",
    "장치",
    "방법",
    "시스템",
    "발명",
    "구성",
    "제품",
    "수단",
    "포함",
    "위한",
    "따른",
    "통해",
    "경우",
    "그리고",
    "또는",
    "및",
    "등",
    "상기",
    "것",
    "수",
    "본",
    "한",
];

/// Korean particles and endings, longest first.
const PARTICLES: &[&str] = &[
    "에서는",
    "으로서",
    "으로써",
    "에서",
    "으로",
    "로써",
    "로서",
    "하면서",
    "하고",
    "하며",
    "하여",
    "부터",
    "까지",
    "처럼",
    "보다",
    "에는",
    "에게",
    "이고",
    "이며",
    "에",
    "은",
    "는",
    "이",
    "가",
    "을",
    "를",
    "의",
    "로",
    "와",
    "과",
    "도",
    "만",
    "고",
    "며",
];

/// Strip one trailing particle when a stem of at least one character remains.
pub fn strip_particle(word: &str) -> String {
    for suffix in PARTICLES {
        if word.ends_with(suffix) && word.chars().count() > suffix.chars().count() {
            return word[..word.len() - suffix.len()].to_owned();
        }
    }
    word.to_owned()
}

/// Search keywords for an element: particles stripped, English terms mapped, generic words dropped.
pub fn keywords(terms: &[String]) -> Vec<String> {
    keywords_max(terms, MAX_KEYWORDS)
}

/// Up to `max` keywords, in order of appearance.
pub fn keywords_max(terms: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for term in terms {
        let stripped = strip_particle(term);
        let word = if stripped.is_ascii() {
            match EN_KO.iter().find(|(en, _)| *en == stripped.as_str()) {
                Some((_, ko)) => (*ko).to_owned(),
                None => continue,
            }
        } else {
            stripped
        };
        if word.chars().count() < 2 || STOP.contains(&word.as_str()) || out.contains(&word) {
            continue;
        }
        out.push(word);
        if out.len() >= max {
            break;
        }
    }
    out
}

pub fn synonyms(word: &str) -> &'static [&'static str] {
    SYNONYMS
        .iter()
        .find(|(key, _)| *key == word)
        .map_or(&[], |(_, values)| *values)
}

/// One KIPRIS search item, reduced to what the check uses.
#[derive(Clone)]
pub struct Item {
    pub text: String,
    pub number: String,
    pub title: Option<String>,
    pub date: Option<String>,
    ipc: Option<String>,
}

/// Strip KIPRIS markup (tags such as <P INDENT=...> and <br>), decode the usual entities and collapse spaces.
pub fn clean(raw: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    let no_tags = TAG.replace_all(raw, " ");
    let decoded = no_tags
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn items(payload: &Value) -> Vec<Item> {
    payload
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let application = row["applicationNumber"]
                .as_str()
                .filter(|s| !s.is_empty())?;
            // An application date alone is not evidence of public disclosure.
            let date = ["openDate", "publicationDate"].iter().find_map(|key| {
                row[*key]
                    .as_str()
                    .filter(|d| crate::check::valid_compact_date(d))
                    .map(str::to_owned)
            });
            Some(Item {
                text: clean(&format!(
                    "{} {}",
                    row["inventionTitle"].as_str().unwrap_or_default(),
                    row["astrtCont"].as_str().unwrap_or_default()
                )),
                number: format!("{PREFIX}{application}"),
                title: row["inventionTitle"].as_str().map(clean),
                ipc: row["IPC"].as_str().map(str::to_owned),
                date,
            })
        })
        .collect()
}

fn quota_path() -> Result<PathBuf> {
    Ok(config::cache_path()?.with_file_name("kipris-quota.json"))
}

fn month() -> String {
    Utc::now().format("%Y-%m").to_string()
}

/// Calls spent this month, from the counter file; an older month or a broken file counts as zero.
fn used(path: &std::path::Path, month: &str) -> u64 {
    let value: Value = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or(Value::Null);
    if value["month"].as_str() == Some(month) {
        value["calls"].as_u64().unwrap_or(0)
    } else {
        0
    }
}

fn spend(path: &std::path::Path, month: &str, calls: u64) -> Result<()> {
    fs::write(path, json!({"month": month, "calls": calls}).to_string())
        .map_err(|_| Error::new("quota_error", "Cannot write the KIPRIS call counter."))
}

/// Checks the cap before a call and counts a call only when the answer was not cached.
fn guard(path: &std::path::Path, month: &str) -> Result<()> {
    if used(path, month) >= MONTHLY_CAP {
        return Err(Error::new(
            "quota_exceeded",
            "The KIPRIS monthly call cap is reached; the Korean lane stops until next month.",
        ));
    }
    Ok(())
}

/// The KIPRIS client and its monthly counter, shared by searches and claim fetches.
pub struct Lane {
    client: Client,
    quota: PathBuf,
}

pub struct Claims {
    pub text: Vec<(u32, String)>,
    pub retrieved_at: i64,
}

impl Lane {
    pub fn open() -> Result<Self> {
        Ok(Self {
            client: Client::new(false)?,
            quota: quota_path()?,
        })
    }

    fn record(&self, cached: bool) -> Result<()> {
        if cached {
            return Ok(());
        }
        let month = month();
        spend(&self.quota, &month, used(&self.quota, &month) + 1)
    }

    pub fn used_this_month(&self) -> u64 {
        used(&self.quota, &month())
    }

    pub fn search(&self, word: &str) -> Result<Vec<Item>> {
        guard(&self.quota, &month())?;
        let paging = Paging {
            rows: SEARCH_ROWS,
            page: 1,
        };
        let answer = self.client.search(word, paging, false)?;
        self.record(answer.cached)?;
        Ok(items(&answer.payload))
    }

    fn advanced(&self, word: &str, ipc: &str) -> Result<Vec<Item>> {
        guard(&self.quota, &month())?;
        let (rows, cached) = self.client.advanced_word_search(
            word,
            ipc,
            Paging {
                rows: SEARCH_ROWS,
                page: 1,
            },
        )?;
        self.record(cached)?;
        Ok(items(&Value::Array(rows)))
    }

    /// Claims of one application, by candidate number ("KR" plus the application number).
    pub fn claims(&self, number: &str) -> Result<Claims> {
        guard(&self.quota, &month())?;
        let id = PatentId::kr_application(number.trim_start_matches(PREFIX))?;
        let answer = self.client.show(&id, true)?;
        self.record(answer.cached)?;
        let text = answer.payload["claims"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some((
                    u32::try_from(c["number"].as_u64()?).ok()?,
                    clean(c["text"].as_str()?),
                ))
            })
            .collect();
        Ok(Claims {
            text,
            retrieved_at: answer.at,
        })
    }
}

/// Adds items whose number is not yet in the list.
fn add_new(found: &mut Vec<Item>, batch: Vec<Item>) {
    for item in batch {
        if !found.iter().any(|f| f.number == item.number) {
            found.push(item);
        }
    }
}

/// Word-search source for one element: keywords as an AND query, then a broader synonym query.
pub struct KrSource<'a> {
    pub lane: &'a Lane,
    /// Keywords of the whole idea; with the element keywords they rank KIPRIS hits by coverage.
    pub focus: Vec<String>,
    pub pairs_only: bool,
}

impl PriorArtSource for KrSource<'_> {
    fn name(&self) -> &'static str {
        "kipris-word"
    }

    fn describe(&self) -> Value {
        json!({"kind": "kipris-plus-word-search", "operation": "getWordSearch", "monthly_cap": MONTHLY_CAP})
    }

    fn search(&self, query: &PriorQuery, limit: usize) -> Result<Vec<Hit>> {
        let words = keywords(&query.terms);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut found: Vec<Item> = Vec::new();
        let first: Vec<&str> = words.iter().take(2).map(String::as_str).collect();
        let word = first.join(" ");
        let mut seen_pairs = std::collections::BTreeSet::from([word.clone()]);
        if !self.pairs_only {
            add_new(&mut found, self.lane.search(&word)?);
        }
        if !self.pairs_only && found.len() < BROAD_BELOW {
            if let Some(alt) = words.first().and_then(|w| synonyms(w).first()) {
                let broad = match words.get(1) {
                    Some(second) => format!("{alt} {second}"),
                    None => (*alt).to_owned(),
                };
                add_new(&mut found, self.lane.search(&broad)?);
                seen_pairs.insert(broad);
            }
        }
        // One extra pair per list keeps the live request budget bounded. For whole-idea
        // searches the caller selects a distinct list of whole-idea variants.
        let mut extra = Vec::new();
        for variant in &query.variants {
            let tokens = crate::check::query_terms(variant);
            let keys = keywords(&tokens);
            let pair = keys.iter().take(2).cloned().collect::<Vec<_>>().join(" ");
            if keys.len() >= 2 && seen_pairs.insert(pair.clone()) {
                extra = self.lane.search(&pair)?;
                break;
            }
        }
        // Rank by how many key terms (element and whole-idea keywords, with synonyms) appear in title
        // and abstract; ties keep the KIPRIS order.
        let mut key_terms: Vec<String> = Vec::new();
        for word in words.iter().chain(self.focus.iter()) {
            for candidate in std::iter::once(word.as_str()).chain(synonyms(word).iter().copied()) {
                let lower = candidate.to_lowercase();
                if !key_terms.contains(&lower) {
                    key_terms.push(lower);
                }
            }
        }
        let rank = |items: Vec<Item>| {
            let mut ranked: Vec<(usize, Item)> = items
                .into_iter()
                .map(|item| {
                    let text = item.text.to_lowercase();
                    (
                        key_terms
                            .iter()
                            .filter(|t| text.contains(t.as_str()))
                            .count(),
                        item,
                    )
                })
                .collect();
            ranked.sort_by_key(|(coverage, _)| std::cmp::Reverse(*coverage));
            ranked.into_iter().map(|(_, item)| item).collect()
        };
        found = rank(found);
        // Vote before adding model pairs so both comparisons use the same baseline IPC seeds.
        let classes = if query.classification {
            let good_date = |item: &&Item| {
                query
                    .cutoff
                    .as_deref()
                    .is_none_or(|cut| item.date.as_deref().is_some_and(|date| date < cut))
            };
            focus_classes(
                found
                    .iter()
                    .filter(good_date)
                    .map(|item| item.ipc.clone().into_iter().collect()),
            )
        } else {
            Vec::new()
        };
        if !extra.is_empty() {
            add_new(&mut found, extra);
            found = rank(found);
        }
        if let Some(ipc) = classes.first() {
            // Keep every ordinary hit as a fallback.
            let mut focused = self.lane.advanced(&word, ipc)?;
            add_new(&mut focused, found);
            found = focused;
        }
        found.truncate(limit);
        let total = found.len();
        Ok(found
            .into_iter()
            .enumerate()
            .map(|(i, item)| Hit {
                number: item.number,
                score: (total - i) as f32,
                date: item.date,
                title: item.title,
                classifications: item.ipc.into_iter().collect(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn kipris_markup_is_removed_and_entities_decoded() {
        assert_eq!(
            clean("<P INDENT=\"0\">1. 이어폰&amp;케이스<br>끝</P>"),
            "1. 이어폰&케이스 끝"
        );
    }

    #[test]
    fn particles_and_endings_are_stripped_but_stems_survive() {
        assert_eq!(strip_particle("이어폰을"), "이어폰");
        assert_eq!(strip_particle("살균하고"), "살균");
        assert_eq!(strip_particle("충전하면서"), "충전");
        assert_eq!(strip_particle("블루투스로"), "블루투스");
        assert_eq!(
            strip_particle("앱에"),
            "앱",
            "a one-character stem is kept by the rule"
        );
        assert_eq!(strip_particle("무선"), "무선");
    }

    #[test]
    fn keywords_map_english_and_drop_generic_words() {
        let out = keywords(&words(&[
            "uv",
            "led로",
            "살균하고",
            "상태를",
            "이어폰을",
            "이어폰",
            "케이스",
        ]));
        assert_eq!(out, vec!["자외선", "발광다이오드", "살균", "이어폰"]);
    }

    #[test]
    fn quota_counts_per_month_and_resets_on_a_new_month() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kipris-quota.json");
        assert_eq!(used(&path, "2026-12"), 0);
        spend(&path, "2026-12", 5).unwrap();
        assert_eq!(used(&path, "2026-12"), 5);
        assert_eq!(used(&path, "2027-01"), 0);
        spend(&path, "2026-12", MONTHLY_CAP).unwrap();
        assert!(guard(&path, "2026-12").is_err());
        assert!(guard(&path, "2027-01").is_ok());
    }

    #[test]
    fn items_take_the_open_date_and_skip_rows_without_a_number() {
        let payload = json!([
            {"applicationNumber": "1020250071973", "inventionTitle": "UV 살균 이어폰 케이스", "openDate": "20260601", "applicationDate": "20250602"},
            {"inventionTitle": "no number"},
            {"applicationNumber": "1020240074287", "applicationDate": "20240101"}
        ]);
        let out = items(&payload);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].number, "KR1020250071973");
        assert_eq!(out[0].date.as_deref(), Some("20260601"));
        assert_eq!(out[1].date, None);
        assert_eq!(out[1].title, None);
    }
}
