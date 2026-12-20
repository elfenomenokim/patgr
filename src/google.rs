use crate::{
    cache::{Cache, DAY, WEEK},
    cli::Paging,
    config,
    error::{Error, Result},
    id::PatentId,
    kipris::Answer,
};
use chrono::Utc;
use scraper::{ElementRef, Html, Selector};
use serde_json::{json, Value};
use std::{collections::BTreeSet, sync::LazyLock, time::Duration};

const NOTE: &str =
    "Google Patents is an unofficial source for screening; verify against official records.";
fn shape() -> Error {
    Error::new(
        "provider_shape_changed",
        "Google Patents returned an unexpected response shape; do not treat this as no results.",
    )
}
fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}
fn text(e: ElementRef<'_>) -> String {
    e.text()
        .collect::<Vec<_>>()
        .join("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn claim_text(element: ElementRef<'_>, skip_source: bool) -> String {
    let mut result = String::new();
    for node in element.descendants() {
        if skip_source
            && node.ancestors().any(|a| {
                a.value()
                    .as_element()
                    .is_some_and(|e| e.classes().any(|c| c == "google-src-text"))
            })
        {
            continue;
        }
        if let Some(e) = node.value().as_element() {
            if matches!(e.name(), "br" | "div" | "claim-text") {
                result.push(' ');
            }
        } else if let Some(t) = node.value().as_text() {
            result.push_str(t);
        }
    }
    result.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn dependencies(text: &str, original: &str, number: u32) -> Vec<u32> {
    static EN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\bclaims?\s+(\d+(?:\s*(?:,|and|or|to|through|[-–])\s*\d+)*)")
            .expect("dependency regex")
    });
    static DIGITS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\d+").expect("digit regex"));
    static JA: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"請求項\s*(\d+(?:\s*(?:乃至|ないし|又は|または|及び|および|[〜～-])\s*\d+)*)",
        )
        .expect("Japanese dependency regex")
    });
    let mut deps = BTreeSet::new();
    let normalized: String = original
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).expect("digit"),
            _ => c,
        })
        .collect();
    for captures in EN.captures_iter(text).chain(JA.captures_iter(&normalized)) {
        let part = &captures[1];
        let nums: Vec<u32> = DIGITS
            .find_iter(part)
            .filter_map(|m| m.as_str().parse().ok())
            .collect();
        let is_range = part.contains(" to ")
            || part.contains(" through ")
            || part.contains('-')
            || part.contains('–')
            || part.contains("乃至")
            || part.contains("ないし")
            || part.contains('〜')
            || part.contains('～');
        if is_range && nums.len() == 2 && nums[0] <= nums[1] {
            let end = nums[1].min(number.saturating_sub(1));
            if end.saturating_sub(nums[0]) <= 10_000 {
                deps.extend(nums[0]..=end);
            } else {
                deps.extend([nums[0], end]);
            }
        } else {
            deps.extend(nums);
        }
    }
    static EARLIER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(any\s+)?(?:preceding|previous)\s+claim(s?)\b")
            .expect("earlier claim regex")
    });
    for captures in EARLIER.captures_iter(text) {
        // "the preceding claim" is the one before; "any preceding claim" is all of them.
        let all = captures.get(1).is_some() || !captures[2].is_empty();
        if all && number <= 10_001 {
            deps.extend(1..number);
        } else {
            deps.insert(number.saturating_sub(1));
        }
    }
    deps.retain(|&n| n > 0 && n < number);
    deps.into_iter().collect()
}

fn google_locale(language: &str) -> Option<&'static str> {
    match language.to_ascii_lowercase().as_str() {
        "chinese" => Some("zh"),
        "japanese" => Some("ja"),
        "korean" => Some("ko"),
        "german" => Some("de"),
        "french" => Some("fr"),
        "spanish" => Some("es"),
        "portuguese" => Some("pt"),
        "russian" => Some("ru"),
        "italian" => Some("it"),
        "dutch" => Some("nl"),
        "swedish" => Some("sv"),
        "danish" => Some("da"),
        "polish" => Some("pl"),
        "finnish" => Some("fi"),
        "norwegian" => Some("no"),
        _ => None,
    }
}

fn original_language_sample(locale: &str, text: &str) -> bool {
    // Avoid saving an English localization fallback as an East Asian original.
    match locale {
        "zh" => text.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}')),
        "ja" => text.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}')),
        "ko" => text.chars().any(|c| matches!(c, '\u{ac00}'..='\u{d7af}')),
        _ => !text.trim().is_empty(),
    }
}

fn first(doc: &Html, selector: &str) -> Option<String> {
    doc.select(&sel(selector))
        .next()
        .map(text)
        .filter(|s| !s.is_empty())
}
fn source(at: i64, cached: bool) -> Value {
    json!({"provider":"google", "retrieved_at":crate::output::timestamp(at), "cached":cached})
}

pub struct Client {
    cache: Cache,
    fresh: bool,
}
impl Client {
    pub fn new(fresh: bool) -> Result<Self> {
        Ok(Self {
            cache: Cache::open(&config::cache_path()?)?,
            fresh,
        })
    }
    fn fetch(
        &mut self,
        operation: &str,
        args: &str,
        url: &str,
        ttl: i64,
        valid: impl Fn(&str) -> Result<Value>,
    ) -> Result<(Value, i64, bool)> {
        let now = Utc::now().timestamp();
        if !self.fresh {
            if let Some((at, body)) = self.cache.get_google(operation, args, now)? {
                return Ok((valid(&body)?, at, true));
            }
        }
        let mut target = url::Url::parse(url).map_err(|_| shape())?;
        let mut body = None;
        for _ in 0..5 {
            match self.cache.google_request(|| http_get(target.as_str()))? {
                Response::Body(value) => {
                    body = Some(value);
                    break;
                }
                Response::Redirect(location) => {
                    let next = target.join(&location).map_err(|_| shape())?;
                    if next.scheme() != "https" || next.host_str() != Some("patents.google.com") {
                        return Err(Error::new(
                            "http_error",
                            "Google Patents redirected outside its HTTPS host.",
                        ));
                    }
                    target = next;
                }
            }
        }
        let body =
            body.ok_or_else(|| Error::new("http_error", "Too many Google Patents redirects."))?;
        let parsed = valid(&body)?;
        let at = Utc::now().timestamp();
        self.cache.put_google(operation, args, at, ttl, &body)?;
        Ok((parsed, at, false))
    }
    pub fn search(&mut self, query: &str, page: Paging) -> Result<Answer> {
        let mut inner = url::form_urlencoded::Serializer::new(String::new());
        inner
            .append_pair("q", query)
            .append_pair("num", &page.rows.to_string())
            .append_pair("page", &(page.page - 1).to_string());
        let mut url = url::Url::parse("https://patents.google.com/xhr/query").expect("static URL");
        url.query_pairs_mut().append_pair("url", &inner.finish());
        let args = url.to_string();
        let (data, at, cached) = self.fetch("search", &args, &args, DAY, parse_search)?;
        let total = data["totalCount"].as_u64().ok_or_else(shape)?;
        let items = data["items"].clone();
        Ok(Answer {
            query: json!({"command":"search", "text":query, "page":page.page, "rows":page.rows, "totalCount":total}),
            sources: vec![source(at, cached)],
            at,
            cached,
            complete: page.page == 1 && total <= items.as_array().map_or(0, |x| x.len()) as u64,
            warnings: vec![NOTE],
            payload: items,
            list: true,
        })
    }
    /// Publication-stage claims for a supplied reference; do not trust the URL after a redirect.
    pub fn reference(&mut self, id: &PatentId) -> Result<(Value, i64)> {
        let key = id.canonical();
        let url = format!("https://patents.google.com/patent/{key}/en");
        let parse = |body: &str| -> Result<Value> {
            let doc = Html::parse_document(body);
            let actual = first(&doc, "dd[itemprop=publicationNumber]")
                .and_then(|number| PatentId::reference(&number).ok())
                .filter(|number| id.matches_publication(number))
                .ok_or_else(|| {
                    Error::new(
                        "claims_id_mismatch",
                        "Publication identity could not be verified.",
                    )
                })?;
            let mut value = parse_document(body)?;
            value["publication_number"] = json!(actual.canonical());
            value["page_translated_from"] =
                json!(first(&doc, "aside [itemprop=translatedLanguage]"));
            Ok(value)
        };
        let (mut value, at, _) = self.fetch("document", &key, &url, WEEK, parse)?;
        let reported = value["translated_from"]
            .as_str()
            .or_else(|| value["page_translated_from"].as_str());
        let locale = reported.and_then(google_locale);
        let original_language = locale.or(reported).map(str::to_owned);
        let all_originals = |v: &Value| {
            v["claims"]
                .as_array()
                .is_some_and(|cs| cs.iter().all(|c| c["original_text"].as_str().is_some()))
        };
        if let Some(language) = original_language {
            if let Some(locale) = locale.filter(|_| !all_originals(&value)) {
                let original_url = format!("https://patents.google.com/patent/{key}/{locale}");
                if let Ok((original, _, _)) = self.fetch(
                    "document_original",
                    &format!("{key}/{locale}"),
                    &original_url,
                    WEEK,
                    parse,
                ) {
                    if original["publication_number"] == value["publication_number"]
                        && original["publication_date"] == value["publication_date"]
                        && original["page_translated_from"].is_null()
                    {
                        let originals = original["claims"].as_array().into_iter().flatten();
                        for c in value["claims"].as_array_mut().into_iter().flatten() {
                            if c["original_text"].is_null() {
                                if let Some(o) =
                                    originals.clone().find(|o| o["number"] == c["number"])
                                {
                                    if let Some(text) = o["text"]
                                        .as_str()
                                        .filter(|text| original_language_sample(locale, text))
                                    {
                                        c["original_text"] = json!(text);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !all_originals(&value) {
                return Err(Error::new(
                    "original_claims_unavailable",
                    "Google Patents returned a translation without all original claims.",
                ));
            }
            value["original_language"] = json!(language);
            value["claims_language"] = json!("en");
        }
        Ok((value, at))
    }

    pub fn document(&mut self, id: &PatentId, command: &str) -> Result<Answer> {
        let key = format!(
            "{}{}{}",
            id.country,
            id.number.replace('/', ""),
            id.kind.as_deref().unwrap_or("")
        );
        let url = format!("https://patents.google.com/patent/{key}/en");
        let (data, at, cached) = self.fetch("document", &key, &url, WEEK, parse_document)?;
        let payload = match command {
            "claims" => {
                json!({"claims":data["claims"], "claim_count":data["claim_count"], "independent_claim_count":data["independent_claim_count"]})
            }
            "citations" => json!({"cited":data["cited"], "citing":data["citing"]}),
            _ => data,
        };
        Ok(Answer {
            query: json!({"command":command,"id":id}),
            sources: vec![source(at, cached)],
            at,
            cached,
            complete: true,
            warnings: vec![NOTE],
            payload,
            list: false,
        })
    }
}
enum Response {
    Body(String),
    Redirect(String),
}

fn http_get(url: &str) -> Result<Response> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header(
            "User-Agent",
            concat!(
                "patgr/",
                env!("CARGO_PKG_VERSION"),
                " (patent research screening)"
            ),
        )
        .call()
        .map_err(|_| Error::new("connection_error", "Google Patents request failed."))?;
    match response.status().as_u16() {
        403 => return Err(Error::new("blocked", "Google Patents returned HTTP 403.")),
        429 => {
            return Err(Error::new(
                "rate_limited",
                "Google Patents returned HTTP 429.",
            ))
        }
        503 => {
            return Err(Error::new(
                "rate_limited",
                "Google Patents returned HTTP 503.",
            ))
        }
        200..=299 => (),
        300..=399 => {
            let location = response
                .headers()
                .get("location")
                .and_then(|h| h.to_str().ok())
                .ok_or_else(shape)?;
            return Ok(Response::Redirect(location.to_owned()));
        }
        404 => {
            return Err(Error::new(
                "not_found",
                "Google Patents did not find the document.",
            ))
        }
        _ => {
            return Err(Error::new(
                "http_error",
                "Google Patents returned an HTTP error.",
            ))
        }
    }
    response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map(Response::Body)
        .map_err(|_| shape())
}
fn parse_search(raw: &str) -> Result<Value> {
    let v: Value = serde_json::from_str(raw).map_err(|_| shape())?;
    let results = v
        .get("results")
        .and_then(Value::as_object)
        .ok_or_else(shape)?;
    let total = results
        .get("total_num_results")
        .and_then(Value::as_u64)
        .ok_or_else(shape)?;
    let mut items = Vec::new();
    if let Some(clusters) = results.get("cluster").and_then(Value::as_array) {
        for cluster in clusters {
            for item in cluster
                .get("result")
                .and_then(Value::as_array)
                .ok_or_else(shape)?
            {
                let patent = item
                    .get("patent")
                    .and_then(Value::as_object)
                    .ok_or_else(shape)?;
                let mut record = serde_json::Map::new();
                for field in [
                    "publication_number",
                    "title",
                    "snippet",
                    "assignee",
                    "inventor",
                    "priority_date",
                    "filing_date",
                    "publication_date",
                    "grant_date",
                ] {
                    if let Some(s) = patent.get(field).and_then(Value::as_str) {
                        let fragment = Html::parse_fragment(s);
                        let clean = fragment
                            .root_element()
                            .text()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        record.insert(field.into(), json!(clean));
                    }
                }
                if !record.contains_key("publication_number") {
                    return Err(shape());
                }
                items.push(Value::Object(record));
            }
        }
    } else if total != 0 {
        return Err(shape());
    }
    if total > 0 && items.is_empty() {
        return Err(shape());
    }
    Ok(json!({"totalCount":total,"items":items}))
}
fn parse_document(raw: &str) -> Result<Value> {
    let doc = Html::parse_document(raw);
    let title = first(&doc, "span[itemprop=title]").ok_or_else(shape)?;
    let claims_section = doc
        .select(&sel("section[itemprop=claims]"))
        .next()
        .ok_or_else(shape)?;
    let translated_from = claims_section
        .select(&sel("aside [itemprop=translatedLanguage]"))
        .next()
        .map(text)
        .filter(|s| !s.is_empty());
    let mut claims = Vec::new();
    for claim in claims_section.select(&sel("div.claim[num], claim[num]")) {
        // A numbered wrapper containing another numbered claim is not itself a claim.
        if claim
            .select(&sel("div.claim[num], claim[num]"))
            .next()
            .is_some()
        {
            continue;
        }
        let number = claim
            .value()
            .attr("num")
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(shape)?;
        let body = claim
            .select(&sel("claim-text, div.claim-text"))
            // A parent claim-text already contains its nested claim-text content.
            .filter(|part| {
                !part
                    .ancestors()
                    .take_while(|a| a.id() != claim.id())
                    .any(|a| {
                        a.value().as_element().is_some_and(|e| {
                            e.name() == "claim-text"
                                || (e.name() == "div" && e.classes().any(|c| c == "claim-text"))
                        })
                    })
            })
            .map(|part| claim_text(part, true))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if body.is_empty() {
            return Err(shape());
        }
        let original = claim
            .select(&sel("span.google-src-text"))
            .map(|part| claim_text(part, false))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let mut deps: BTreeSet<u32> = claim
            .select(&sel("claim-ref[idref]"))
            .filter_map(|r| {
                r.value()
                    .attr("idref")
                    .and_then(|s| s.rsplit(|c: char| !c.is_ascii_digit()).next())
                    .and_then(|s| s.parse().ok())
            })
            .collect();
        deps.extend(dependencies(&body, &original, number));
        let deps: Vec<_> = deps.into_iter().collect();
        let original_text = if original.is_empty() {
            None
        } else {
            Some(original)
        };
        claims.push(json!({"number":number,"text":body,"original_text":original_text,"translated_from":translated_from,"depends_on":deps,"independent":deps.is_empty()}));
    }
    if claims.is_empty() {
        return Err(shape());
    }
    let cited = refs(&doc, "backwardReferencesOrig");
    let citing = refs(&doc, "forwardReferencesOrig");
    let independent = claims.iter().filter(|x| x["independent"] == true).count();
    Ok(
        json!({"title":title,"abstract":first(&doc,"section[itemprop=abstract] [itemprop=content]"), "assignee":first(&doc,"dd[itemprop=assigneeOriginal]"), "priority_date":first(&doc,"time[itemprop=priorityDate]"), "filing_date":first(&doc,"time[itemprop=filingDate]"), "publication_date":first(&doc,"time[itemprop=publicationDate]"), "grant_date":doc.select(&sel("meta[name='DC.date'][scheme=issue]")).next().and_then(|e| e.value().attr("content")), "translated_from":translated_from,"claims":claims,"claim_count":claims.len(),"independent_claim_count":independent,"cited":cited,"citing":citing}),
    )
}
fn refs(doc: &Html, prop: &str) -> Vec<String> {
    let query = format!("tr[itemprop={prop}] [itemprop=publicationNumber]");
    doc.select(&sel(&query))
        .map(text)
        .filter(|s| !s.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_fixture_is_used_before_network_unless_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(&dir.path().join("cache.db")).unwrap();
        let fixture = include_str!("../tests/fixtures/google/US11234567B2.html");
        cache
            .put_google("document", "fixture", 100, 1, fixture)
            .unwrap();
        let mut client = Client {
            cache,
            fresh: false,
        };
        let (_, at, cached) = client
            .fetch("document", "fixture", "not a URL", WEEK, parse_document)
            .unwrap();
        assert!(cached);
        assert_eq!(at, 100);
        client.fresh = true;
        assert_eq!(
            client
                .fetch("document", "fixture", "not a URL", WEEK, parse_document)
                .unwrap_err()
                .code,
            "provider_shape_changed"
        );
    }

    #[test]
    fn unnumbered_references_to_earlier_claims() {
        let deps = |text| dependencies(text, "", 4);
        assert_eq!(deps("A unit according to the preceding claim"), [3]);
        assert_eq!(deps("A unit according to any preceding claim"), [1, 2, 3]);
        assert_eq!(deps("A unit of one of the previous claims"), [1, 2, 3]);
        assert!(deps("A unit").is_empty());
        assert!(dependencies("The preceding claim", "", 1).is_empty());
    }

    #[test]
    fn recorded_search_and_bad_shapes() {
        let value = parse_search(include_str!("../tests/fixtures/google/search.json")).unwrap();
        assert_eq!(value["totalCount"], 18833);
        assert_eq!(value["items"].as_array().unwrap().len(), 10);
        for raw in ["not json", "{}", r#"{"results":{"total_num_results":3}}"#] {
            assert_eq!(
                parse_search(raw).unwrap_err().code,
                "provider_shape_changed"
            );
        }
    }

    #[test]
    fn ocr_and_nested_patent_office_fixtures() {
        let wo =
            parse_document(include_str!("../tests/fixtures/google/WO2020123456A1.html")).unwrap();
        assert_eq!(wo["claim_count"], 19);
        let first = wo["claims"][0]["text"].as_str().unwrap();
        assert!(first.starts_with("1. An assembly comprising: a frame"));
        assert!(first.contains("a printed circuit board having a voltage terminal"));
        assert_eq!(wo["claims"][1]["depends_on"], json!([1]));
        assert!(wo["claims"][0]["original_text"].is_null());
        let cn =
            parse_document(include_str!("../tests/fixtures/google/CN110000000A.html")).unwrap();
        assert_eq!(cn["claim_count"], 5);
        assert_eq!(cn["claims"][0]["number"], 1);
        let first = cn["claims"][0]["text"].as_str().unwrap();
        assert!(first.contains("plate vibration feeding Device (3)"));
        assert!(first.ends_with("rejected."));
        assert!(cn["claims"][1]["text"]
            .as_str()
            .unwrap()
            .starts_with("2. chilli powder"));
        assert_eq!(cn["claims"][1]["depends_on"], json!([1]));
        let nested = r#"<span itemprop="title">Synthetic</span><section itemprop="claims"><div class="claim" num="99"><claim num="1"><div class="claim-text">first <div class="claim-text">second</div></div><div class="claim-text">third</div></claim></div></section>"#;
        let value = parse_document(nested).unwrap();
        assert_eq!(value["claim_count"], 1);
        assert_eq!(value["claims"][0]["number"], 1);
        assert_eq!(value["claims"][0]["text"], "first second third");
    }

    #[test]
    fn translated_fixtures_keep_language_and_dependencies() {
        let ep = parse_document(include_str!("../tests/fixtures/google/EP3000000A1.html")).unwrap();
        assert_eq!(ep["claim_count"], 22);
        assert_eq!(ep["translated_from"], "German");
        assert_eq!(ep["claims"][0]["translated_from"], "German");
        let first = ep["claims"][0]["text"].as_str().unwrap();
        assert!(first.contains("at least one memory unit"));
        assert!(first.contains("at least one output unit"));
        assert!(!first.contains("Speichereinheit"));
        assert!(ep["claims"][0]["original_text"]
            .as_str()
            .unwrap()
            .contains("Speichereinheit"));
        assert_eq!(ep["claims"][1]["depends_on"], json!([1]));
        assert_eq!(ep["claims"][2]["depends_on"], json!([1, 2]));
        assert_eq!(ep["claims"][3]["depends_on"], json!([1, 2, 3]));
        assert_eq!(
            ep["claims"][9]["depends_on"],
            json!([1, 2, 3, 4, 5, 6, 7, 8, 9])
        );
        let jp =
            parse_document(include_str!("../tests/fixtures/google/JP2020123456A.html")).unwrap();
        assert_eq!(jp["claim_count"], 16);
        assert_eq!(jp["translated_from"], "Japanese");
        let english = jp["claims"][0]["text"].as_str().unwrap();
        assert!(english.contains("second exterior material; An electrode body"));
        assert!(!english.contains("外装材"));
        let original = jp["claims"][0]["original_text"].as_str().unwrap();
        assert!(original.contains("外装材"));
        assert!(original.contains("外装体と、 前記第１外装材"));
        assert_eq!(jp["claims"][1]["depends_on"], json!([1]));
        // Google omitted this dependency in English, but retained it in Japanese.
        assert_eq!(jp["claims"][5]["depends_on"], json!([1, 2, 3, 4, 5]));
        assert_eq!(jp["claims"][7]["depends_on"], json!([6, 7]));
    }

    #[test]
    fn recorded_document_retains_full_claim_and_references() {
        let value =
            parse_document(include_str!("../tests/fixtures/google/US11234567B2.html")).unwrap();
        assert_eq!(value["title"], "Vacuum cleaner tool having a rotatable duct for moving between a use position and storage position on a vacuum cleaner");
        assert_eq!(value["claim_count"], 19);
        assert_eq!(value["independent_claim_count"], 2);
        assert_eq!(value["assignee"], "SharkNinja Operating LLC");
        assert_eq!(value["priority_date"], "2017-09-01");
        assert!(value["claims"][0]["text"]
            .as_str()
            .unwrap()
            .contains("second, generally opposite end; a rotatable duct"));
        assert!(value["claims"][0]["independent"].as_bool().unwrap());
        assert_eq!(value["claims"][1]["depends_on"], json!([1]));
        assert_eq!(
            parse_document("<html></html>").unwrap_err().code,
            "provider_shape_changed"
        );
    }
}
