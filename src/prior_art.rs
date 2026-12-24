//! Prior-art candidate sources for `patgr check`. Retrieval is behind a trait so a dense or hybrid source can be added later.

use crate::error::{Error, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};
use tantivy::{
    collector::TopDocs,
    query::{BooleanQuery, BoostQuery, Occur, Query, TermQuery},
    schema::{Field, IndexRecordOption, TantivyDocument, Value as _},
    Index, IndexReader, Term,
};

/// Weight of the anchor terms (the head phrase of the first element), relative to 1.0 for query terms.
const ANCHOR_WEIGHT: f32 = 0.3;
/// Weight of synonym expansions, weaker than the original terms.
const EXPANSION_WEIGHT: f32 = 0.5;

/// One element query: original terms, anchor terms, and synonym expansions.
pub struct PriorQuery {
    pub terms: Vec<String>,
    pub boost: Vec<String>,
    pub expansions: Vec<String>,
    pub variants: Vec<String>,
    pub subclasses: Vec<String>,
    pub classification: bool,
    pub cutoff: Option<String>,
}

/// Reward independent high ranks; one vote per subclass per document, with stable ties.
pub fn focus_classes(rows: impl Iterator<Item = Vec<String>>) -> Vec<String> {
    let mut votes = HashMap::<String, usize>::new();
    for (rank, codes) in rows.take(12).enumerate() {
        let unique: BTreeSet<_> = codes
            .iter()
            .flat_map(|raw| raw.split(['|', ';', ',']))
            .filter_map(|raw| {
                let s = raw.trim().get(..4)?;
                let b = s.as_bytes();
                (matches!(b[0], b'A'..=b'H' | b'Y')
                    && b[1].is_ascii_digit()
                    && b[2].is_ascii_digit()
                    && b[3].is_ascii_uppercase())
                .then(|| s.to_owned())
            })
            .collect();
        for code in unique {
            *votes.entry(code).or_default() += 12 - rank;
        }
    }
    let mut ranked: Vec<_> = votes.into_iter().collect();
    ranked.sort_by(|(a, x), (b, y)| y.cmp(x).then_with(|| a.cmp(b)));
    ranked.into_iter().take(2).map(|(code, _)| code).collect()
}

/// Rank-only fusion keeps unlike backend scores out of the comparison.
pub fn fuse(lists: impl IntoIterator<Item = Vec<Hit>>, limit: usize) -> Vec<Hit> {
    let mut index = HashMap::new();
    let mut ranked = Vec::<(f32, Hit)>::new();
    for list in lists {
        for (rank, hit) in list.into_iter().enumerate() {
            let rank = u16::try_from(rank + 1).unwrap_or(u16::MAX);
            let score = 1.0 / (60.0 + f32::from(rank));
            if let Some(&i) = index.get(&hit.number) {
                let entry: &mut (f32, Hit) = &mut ranked[i];
                entry.0 += score;
            } else {
                index.insert(hit.number.clone(), ranked.len());
                ranked.push((score, hit));
            }
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    ranked.truncate(limit);
    ranked
        .into_iter()
        .map(|(score, mut hit)| {
            hit.score = score;
            hit
        })
        .collect()
}

#[derive(Clone)]
pub struct Hit {
    pub number: String,
    pub score: f32,
    pub date: Option<String>,
    pub title: Option<String>,
    pub classifications: Vec<String>,
}

pub trait PriorArtSource {
    fn name(&self) -> &'static str;
    fn describe(&self) -> Value;
    /// Best candidates for the query, best first.
    fn search(&self, query: &PriorQuery, limit: usize) -> Result<Vec<Hit>>;
}

/// Local tantivy BM25 index over US title and claims, built by the bench script (stored pn only).
pub struct Bm25Source {
    reader: IndexReader,
    pn: Field,
    title: Field,
    claims: Field,
    cpc: Option<Field>,
}

fn unavailable() -> Error {
    Error::new(
        "index_unavailable",
        "The prior-art index cannot be opened; run `patgr index fetch` or pass `--index DIR`.",
    )
}

impl Bm25Source {
    pub fn open(dir: &Path) -> Result<Self> {
        let index = Index::open_in_dir(dir).map_err(|_| unavailable())?;
        let schema = index.schema();
        let field = |name: &str| schema.get_field(name).map_err(|_| unavailable());
        let (pn, title, claims) = (field("pn")?, field("title")?, field("claims")?);
        let reader = index.reader().map_err(|_| unavailable())?;
        // An index without documents would answer every search with "nothing found".
        if reader.searcher().num_docs() == 0 {
            return Err(unavailable());
        }
        Ok(Self {
            reader,
            pn,
            title,
            claims,
            cpc: schema.get_field("cpc_subclass").ok().filter(|&field| {
                let entry = schema.get_field_entry(field);
                entry.is_stored() && entry.is_indexed()
            }),
        })
    }

    fn term_clauses(&self, term: &str, weight: Option<f32>) -> Vec<(Occur, Box<dyn Query>)> {
        [self.title, self.claims]
            .into_iter()
            .map(|field| {
                let query: Box<dyn Query> = Box::new(TermQuery::new(
                    Term::from_field_text(field, term),
                    IndexRecordOption::WithFreqs,
                ));
                let query = match weight {
                    Some(boost) => Box::new(BoostQuery::new(query, boost)) as Box<dyn Query>,
                    None => query,
                };
                (Occur::Should, query)
            })
            .collect()
    }

    fn search_terms(
        &self,
        terms: &[String],
        boost: &[String],
        expansions: &[String],
        subclasses: &[String],
        limit: usize,
    ) -> Result<Vec<Hit>> {
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let searcher = self.reader.searcher();
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for term in terms {
            clauses.extend(self.term_clauses(term, None));
        }
        for term in boost.iter().filter(|t| !terms.contains(t)) {
            clauses.extend(self.term_clauses(term, Some(ANCHOR_WEIGHT)));
        }
        for term in expansions
            .iter()
            .filter(|t| !terms.contains(t) && !boost.contains(t))
        {
            clauses.extend(self.term_clauses(term, Some(EXPANSION_WEIGHT)));
        }
        if let Some(field) = self.cpc.filter(|_| !subclasses.is_empty()) {
            let class = BooleanQuery::new(
                subclasses
                    .iter()
                    .map(|code| {
                        let term = Term::from_field_text(field, code);
                        (
                            Occur::Should,
                            Box::new(TermQuery::new(term, IndexRecordOption::Basic))
                                as Box<dyn Query>,
                        )
                    })
                    .collect(),
            );
            clauses = vec![
                (Occur::Must, Box::new(BooleanQuery::new(clauses))),
                (Occur::Must, Box::new(class)),
            ];
        }
        let failed = || Error::new("index_unavailable", "The prior-art index search failed.");
        let top = searcher
            .search(&BooleanQuery::new(clauses), &TopDocs::with_limit(limit))
            .map_err(|_| failed())?;
        let mut hits = Vec::with_capacity(top.len());
        for (score, address) in top {
            let doc: TantivyDocument = searcher.doc(address).map_err(|_| failed())?;
            // Older BM25 builders store lettered US series in DOCDB form
            // (US-RE40444-E); replay, claims and citation IDs use the compact form.
            let number = doc
                .get_first(self.pn)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .replace('-', "");
            if !number.is_empty() {
                hits.push(Hit {
                    number,
                    score,
                    date: None,
                    title: None,
                    classifications: self
                        .cpc
                        .into_iter()
                        .flat_map(|field| doc.get_all(field))
                        .filter_map(|value| value.as_str().map(str::to_owned))
                        .collect(),
                });
            }
        }
        Ok(hits)
    }
}

impl PriorArtSource for Bm25Source {
    fn name(&self) -> &'static str {
        "bm25"
    }

    fn describe(&self) -> Value {
        json!({"kind":"tantivy-bm25", "fields":["title","claims"], "docs":self.reader.searcher().num_docs(), "cpc_subclass":self.cpc.is_some()})
    }

    fn search(&self, query: &PriorQuery, limit: usize) -> Result<Vec<Hit>> {
        let base = self.search_terms(
            &query.terms,
            &query.boost,
            &query.expansions,
            &query.subclasses,
            limit,
        )?;
        if query.variants.is_empty() {
            return Ok(base);
        }
        let mut lists = vec![base];
        let mut seen = BTreeSet::new();
        for variant in &query.variants {
            let terms = crate::check::query_terms(variant);
            if terms != query.terms && seen.insert(terms.clone()) {
                lists.push(self.search_terms(&terms, &[], &[], &query.subclasses, limit)?);
            }
        }
        Ok(fuse(lists, limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_votes_by_rank_and_deduplicates_codes_per_hit() {
        let ranked = [
            vec!["G06F 1/00|G06F 2/00".into()],
            vec!["H04L".into()],
            vec!["H04L 9/00".into(), "bad".into()],
            vec!["G06T".into()],
        ];
        assert_eq!(focus_classes(ranked.into_iter()), ["H04L", "G06F"]);
    }

    #[test]
    fn bm25_focus_restricts_subclasses_without_matching_on_class_alone() {
        use tantivy::{
            doc,
            schema::{Schema, STORED, STRING, TEXT},
        };
        let dir = tempfile::tempdir().unwrap();
        let mut schema = Schema::builder();
        let number = schema.add_text_field("pn", STORED | STRING);
        let title = schema.add_text_field("title", TEXT);
        let _ = schema.add_text_field("claims", TEXT);
        let class = schema.add_text_field("cpc_subclass", STORED | STRING);
        let index = Index::create_in_dir(dir.path(), schema.build()).unwrap();
        let mut writer = index.writer(50_000_000).unwrap();
        for (pn, heading, cpc) in [
            ("US1A", "encoder shaft", "G01D"),
            ("US2A", "encoder motor", "H02K"),
            ("US3A", "capillary", "G01D"),
        ] {
            writer
                .add_document(doc!(number => pn, title => heading, class => cpc))
                .unwrap();
        }
        writer.commit().unwrap();
        writer.wait_merging_threads().unwrap();
        let source = Bm25Source::open(dir.path()).unwrap();
        assert_eq!(source.describe()["cpc_subclass"], true);
        assert_eq!(
            source
                .search_terms(&["encoder".into()], &[], &[], &[], 5)
                .unwrap()
                .len(),
            2
        );
        let focused = source
            .search_terms(&["encoder".into()], &[], &[], &["G01D".into()], 5)
            .unwrap();
        assert_eq!(focused.len(), 1);
        assert_eq!(focused[0].number, "US1A");
        assert_eq!(focused[0].classifications, ["G01D"]);
    }
}
