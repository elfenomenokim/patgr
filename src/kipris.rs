use crate::{
    cache::{Cache, DAY, WEEK},
    catalog::{resolve, Operation, Params, ADMIN, PATENT},
    cli::Paging,
    config::{self, Credential},
    error::{Error, Result},
    id::PatentId,
    xml,
};
use chrono::Utc;
use regex::Regex;
use roxmltree::Node;
use serde_json::{json, Value};
use std::{sync::LazyLock, time::Duration};

pub struct Client {
    cache: Cache,
    fresh: bool,
    key: Option<Credential>,
}

struct Retrieved<T> {
    data: T,
    at: i64,
    cached: bool,
}

pub struct Answer {
    pub query: Value,
    pub sources: Vec<Value>,
    pub at: i64,
    pub cached: bool,
    pub complete: bool,
    pub warnings: Vec<&'static str>,
    pub payload: Value,
    pub list: bool,
}

pub fn credential_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("secret")
        || name.contains("token")
        || name.contains("password")
        || matches!(
            name.as_str(),
            "servicekey"
                | "accesskey"
                | "apikey"
                | "api_key"
                | "kipris_api_key"
                | "auth_key"
                | "authorization"
                | "crtfc_key"
                | "oc"
        )
}

fn reply_shape() -> Error {
    Error::new("http_error", "KIPRIS returned an unexpected response body.")
}

fn missing_key() -> Error {
    Error::new(
        "missing_key",
        "Set KIPRIS_API_KEY or configure kipris_api_key in patgr/config.toml.",
    )
}

fn redact_urls(xml: &str) -> String {
    static PAIR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([?&](?:amp;)?)([a-zA-Z_][a-zA-Z_0-9]*)=([^&<>\s"'#]*)"#)
            .expect("static URL parameter expression")
    });
    PAIR.replace_all(xml, |m: &regex::Captures<'_>| {
        if credential_name(&m[2]) {
            format!("{}{}=[redacted]", &m[1], &m[2])
        } else {
            m[0].to_owned()
        }
    })
    .into_owned()
}

fn contains_key(text: &str, key: &str) -> bool {
    // Decode query escaping, then check literal substrings too (some keys contain '+').
    text.contains(key)
        || url::form_urlencoded::parse(text.as_bytes())
            .any(|(name, value)| name.contains(key) || value.contains(key))
}

fn guard_echo(root: Node<'_, '_>, key: &str) -> Result<()> {
    if root.descendants().any(|n| {
        (n.is_element()
            && (contains_key(n.tag_name().name(), key)
                || n.attributes()
                    .any(|a| contains_key(a.name(), key) || contains_key(a.value(), key))))
            || n.text().is_some_and(|t| contains_key(t, key))
    }) {
        return Err(Error::new(
            "credential_echo",
            "KIPRIS echoed a credential; the response was discarded.",
        ));
    }
    Ok(())
}

fn retry_transport_once<T>(
    mut request: impl FnMut() -> std::result::Result<T, ureq::Error>,
) -> std::result::Result<T, ureq::Error> {
    match request() {
        Err(ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed | ureq::Error::Io(_)) => {
            request()
        }
        result => result,
    }
}

fn http_get(op: &Operation, params: &Params, key: &str) -> Result<String> {
    let mut url = url::Url::parse(&op.url()).expect("static KIPRIS URL");
    url.query_pairs_mut()
        .extend_pairs(params)
        .append_pair(&op.auth, key);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(25)))
        .build()
        .into();
    // Like the legacy reader, retry transport failures once, never a provider reply.
    let mut response = retry_transport_once(|| {
        agent
            .get(url.as_str())
            .header("User-Agent", concat!("patgr/", env!("CARGO_PKG_VERSION")))
            .call()
    })
    .map_err(|e| match e {
        ureq::Error::Timeout(_) => Error::new("timeout", "The KIPRIS HTTPS request timed out."),
        _ => Error::new(
            "connection_error",
            "The KIPRIS HTTPS connection failed before a response was received.",
        ),
    })?;
    let code = response.status().as_u16();
    if matches!(code, 401 | 403) {
        return Err(Error::new(
            "auth_error",
            "KIPRIS denied access. Check the key and product subscription.",
        ));
    }
    if code == 429 {
        return Err(Error::new(
            "quota_exceeded",
            "KIPRIS requested a pause; no automatic retry.",
        ));
    }
    if code == 404 {
        return Err(Error::new(
            "not_found",
            "The registered KIPRIS endpoint did not respond with a resource.",
        ));
    }
    if !(200..300).contains(&code) {
        return Err(match code {
            300..=399 => Error::new(
                "http_error",
                "KIPRIS returned a redirect; it was not followed.",
            ),
            500..=599 => Error::new("http_error", "KIPRIS returned an HTTP server error."),
            _ => Error::new("http_error", "KIPRIS returned an unexpected HTTP status."),
        });
    }
    let raw = response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| {
            Error::new(
                "http_error",
                "The KIPRIS HTTPS response body could not be read.",
            )
        })?;
    let safe = redact_urls(&raw);
    if contains_key(&safe, key) {
        return Err(Error::new(
            "credential_echo",
            "KIPRIS echoed a credential; the response was discarded.",
        ));
    }
    Ok(safe)
}

impl Client {
    pub fn new(fresh: bool) -> Result<Self> {
        Ok(Self {
            key: config::credential()?,
            cache: Cache::open(&config::cache_path()?)?,
            fresh,
        })
    }

    fn fetch<T>(
        &self,
        op: &Operation,
        params: &Params,
        ttl: i64,
        read: impl FnOnce(Node<'_, '_>) -> Result<T>,
    ) -> Result<Retrieved<T>> {
        let now = Utc::now().timestamp();
        let args = serde_json::to_string(params).expect("string map");
        let key = self.key.as_ref().map(|k| k.value.as_str());
        if key.is_some_and(|secret| params.values().any(|value| contains_key(value, secret))) {
            return Err(Error::new(
                "invalid_params",
                "Do not put credentials in command arguments.",
            ));
        }
        let previous = if self.fresh {
            None
        } else {
            self.cache.get(&op.id, &args, now)?
        };
        let cached = previous.is_some();
        let (at, response) = if let Some(hit) = previous {
            hit
        } else {
            let xml = http_get(op, params, key.ok_or_else(missing_key)?)?;
            (Utc::now().timestamp(), xml)
        };
        let doc = xml::parse(&response)?;
        let root = doc.root_element();
        if let Some(key) = key {
            guard_echo(root, key)?;
        }
        xml::validate(root)?;
        let data = read(root)?;
        if !cached {
            self.cache.put(&op.id, &args, at, ttl, &response)?;
        }
        Ok(Retrieved { data, at, cached })
    }

    pub fn search(&self, query: &str, paging: Paging, applicant: bool) -> Result<Answer> {
        let query = query.trim();
        if query.is_empty() {
            return Err(Error::new(
                "invalid_params",
                "Supply a nonempty search term or applicant name.",
            ));
        }
        let (name, command, mut params) = if applicant {
            (
                "applicantNameSearchInfo",
                "applicant",
                params(&[
                    ("applicant", query),
                    ("patent", "true"),
                    ("utility", "true"),
                    ("sortSpec", "AD"),
                    ("descSort", "true"),
                ]),
            )
        } else {
            (
                "getWordSearch",
                "search",
                params(&[("word", query), ("year", "0")]),
            )
        };
        let (rows_param, page_param) = if applicant {
            ("docsCount", "docsStart")
        } else {
            ("numOfRows", "pageNo")
        };
        params.insert(rows_param.into(), paging.rows.to_string());
        params.insert(page_param.into(), paging.page.to_string());
        let op = resolve(PATENT, name)?;
        let result = self.fetch(op, &params, DAY, |root| read_list(root, applicant, paging))?;
        let (items, total, has_next, complete) = result.data;
        let warnings = if total.is_none() {
            vec!["Provider did not report a total; pagination coverage is unknown."]
        } else {
            vec![]
        };
        Ok(Answer {
            query: json!({"command": command, "text": query, "page": paging.page, "rows": paging.rows,
                "paging_unit": if applicant { "start_row" } else { "page" },
                "start_row": start_offset(applicant, paging) + 1,
                "totalCount": total, "has_next_page": has_next}),
            sources: vec![source(op, result.cached, result.at)],
            at: result.at,
            cached: result.cached,
            complete,
            warnings,
            payload: json!(items),
            list: true,
        })
    }

    pub fn advanced_word_search(
        &self,
        word: &str,
        ipc: &str,
        paging: Paging,
    ) -> Result<(Vec<Value>, bool)> {
        let op = resolve(PATENT, "getAdvancedSearch")?;
        let mut args = params(&[
            ("word", word),
            ("ipcNumber", ipc),
            ("patent", "true"),
            ("utility", "true"),
        ]);
        args.insert("numOfRows".into(), paging.rows.to_string());
        args.insert("pageNo".into(), paging.page.to_string());
        let found = self.fetch(op, &args, DAY, |root| read_list(root, false, paging))?;
        Ok((found.data.0, found.cached))
    }

    pub fn show(&self, id: &PatentId, claims: bool) -> Result<Answer> {
        let op = resolve(PATENT, "getBibliographyDetailInfoSearch")?;
        let params = params(&[("applicationNumber", &id.number)]);
        let result = self.fetch(op, &params, WEEK, |root| {
            let record = xml::node(root, "body").ok_or_else(no_bibliography)?;
            let item = xml::normalized(record);
            if item["applicationNumber"].is_null() {
                return Err(no_bibliography());
            }
            if item["applicationNumber"].as_str() != Some(id.number.as_str()) {
                return Err(reply_shape());
            }
            Ok(json!({"item": item, "bibliography": xml::tree(record)}))
        })?;
        let (command, payload, warnings) = if claims {
            let list = claims_from_bibliography(&result.data["bibliography"])?;
            ("claims", json!({"id": id, "publication_stage": null, "language": "ko", "claims": list}),
                vec!["Claims are the original KIPRIS bibliography text; the provider does not identify their publication stage."])
        } else {
            ("show", result.data, vec![])
        };
        Ok(Answer {
            query: json!({"command": command, "id": id}),
            sources: vec![source(op, result.cached, result.at)],
            at: result.at,
            cached: result.cached,
            complete: true,
            warnings,
            payload,
            list: false,
        })
    }

    pub fn status(&self, id: &PatentId) -> Result<Answer> {
        let legal = resolve(PATENT, "patentLegalStatusInfo")?;
        let administrative = resolve(ADMIN, "relatedDocsonfileInfo")?;
        let params = params(&[("applicationNumber", &id.number)]);
        let a = self.fetch(administrative, &params, WEEK, |root| {
            status_events(root, "relateddocsonfileInfo")
        })?;
        let l = self.fetch(legal, &params, WEEK, |root| {
            status_events(root, "legalStatusInfo")
        })?;
        Ok(Answer {
            query: json!({"command": "status", "id": id}),
            sources: vec![
                source(administrative, a.cached, a.at),
                source(legal, l.cached, l.at),
            ],
            at: a.at.min(l.at),
            cached: a.cached && l.cached,
            complete: true,
            warnings: vec!["Provider event histories, not a determination of enforceability."],
            payload: json!({"id": id, "administrativeHistory": a.data, "legalEvents": l.data}),
            list: false,
        })
    }

    pub fn call(&self, op: &Operation, product: &str, args: &Params) -> Result<Answer> {
        let paged = op.paged();
        let ttl = if !paged && args.contains_key("applicationNumber") {
            WEEK
        } else {
            DAY
        };
        let result = self.fetch(op, args, ttl, |root| {
            Ok((xml::node(root, "body").is_some(), json!({"product": product, "operation": op.name(),
                "resultCode": xml::text(root, "resultCode").filter(|s| !s.is_empty()), "response": xml::tree(root)})))
        })?;
        let (has_body, payload) = result.data;
        let mut warnings = Vec::new();
        if paged {
            warnings
                .push("Raw call returns one provider page; see response for pagination fields.");
        }
        if !has_body {
            warnings.push("KIPRIS reported success but supplied no body.");
        }
        Ok(Answer {
            query: json!({"command": "call", "product": product, "operation": op.name(), "params": args}),
            sources: vec![source(op, result.cached, result.at)],
            at: result.at,
            cached: result.cached,
            complete: !paged && has_body,
            warnings,
            payload,
            list: false,
        })
    }
}

fn source(op: &Operation, cached: bool, at: i64) -> Value {
    json!({"provider": "kipris", "product": op.id.split_once('/').unwrap().0,
        "operation": op.name(), "endpoint": op.url(), "cached": cached, "retrieved_at": super::output::timestamp(at)})
}

fn params(pairs: &[(&str, &str)]) -> Params {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

type SearchPage = (Vec<Value>, Option<u64>, Option<bool>, bool);

fn start_offset(applicant: bool, paging: Paging) -> u64 {
    // KIPRIS docsStart advances one result, unlike the word search's pageNo.
    // Keep the legacy --page -> docsStart mapping, but report its actual coverage.
    u64::from(paging.page - 1) * if applicant { 1 } else { u64::from(paging.rows) }
}

fn read_list(root: Node<'_, '_>, applicant: bool, paging: Paging) -> Result<SearchPage> {
    let body = xml::node(root, "body").ok_or_else(reply_shape)?;
    let group = body.children().find(|n| n.has_tag_name("items"));
    let name = if applicant {
        "PatentUtilityInfo"
    } else {
        "item"
    };
    let items: Vec<_> = group
        .into_iter()
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name(name))
        .map(xml::normalized)
        .collect();
    let total = xml::total(root)?;
    let offset = start_offset(applicant, paging);
    let count = u64::try_from(items.len()).expect("bounded document");
    let no_more = total.is_some_and(|total| total <= offset);
    if items.is_empty() && !no_more {
        return Err(reply_shape());
    }
    let has_next = total.map(|total| total > offset + count);
    let complete = paging.page == 1 && has_next == Some(false);
    Ok((items, total, has_next, complete))
}

fn no_bibliography() -> Error {
    Error::new(
        "not_found",
        "No KIPRIS bibliography for that application number.",
    )
}

fn claims_from_bibliography(bibliography: &Value) -> Result<Vec<Value>> {
    let list = &bibliography["item"]["claimInfoArray"]["claimInfo"];
    let mut claims = Vec::new();
    let mut add = |claim: &Value| {
        if let Some(text) = claim["claim"].as_str().filter(|s| !s.is_empty()) {
            let number = text
                .split_once('.')
                .and_then(|(num, _)| num.trim().parse::<u32>().ok());
            claims.push(json!({"number": number, "text": text}));
        }
    };
    match list {
        Value::Array(rows) => rows.iter().for_each(add),
        Value::Object(_) => add(list),
        _ => (),
    }
    if claims.is_empty() {
        return Err(Error::new(
            "not_found",
            "KIPRIS bibliography does not contain claim text for that application.",
        ));
    }
    Ok(claims)
}

fn status_events(root: Node<'_, '_>, tag: &str) -> Result<Vec<Value>> {
    let body = xml::node(root, "body").ok_or_else(reply_shape)?;
    let items = body
        .children()
        .find(|n| n.has_tag_name("items"))
        .ok_or_else(reply_shape)?;
    let mut rows = Vec::new();
    for element in items.children().filter(Node::is_element) {
        if !element.has_tag_name(tag) || !element.children().any(|n| n.is_element()) {
            return Err(reply_shape());
        }
        rows.push(xml::tree(element));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_only_one_transport_failure() {
        let mut attempts = 0;
        let timeout = retry_transport_once(|| {
            attempts += 1;
            Err::<(), _>(ureq::Error::ConnectionFailed)
        });
        assert!(timeout.is_err());
        assert_eq!(attempts, 2);
        let mut attempts = 0;
        let denied = retry_transport_once(|| {
            attempts += 1;
            Err::<(), _>(ureq::Error::StatusCode(403))
        });
        assert!(denied.is_err());
        assert_eq!(attempts, 1);
    }

    #[test]
    fn removes_key_parameters_and_rejects_echoed_credentials() {
        let xml = "<item><drawing>https://example.test/?accessKey=canary%2B%2F%3D&amp;page=1</drawing></item>";
        let safe = redact_urls(xml);
        assert_eq!(
            safe,
            "<item><drawing>https://example.test/?accessKey=[redacted]&amp;page=1</drawing></item>"
        );
        assert!(!contains_key(&safe, "canary+/="));
        assert!(contains_key(
            "https://example.test/?q=canary%2b%2f%3d",
            "canary+/="
        ));
        let doc = xml::parse("<item><secret>canary&#43;/=</secret></item>").unwrap();
        assert_eq!(
            guard_echo(doc.root_element(), "canary+/=")
                .unwrap_err()
                .code,
            "credential_echo"
        );
    }

    #[test]
    fn recorded_2026_12_19_kipris_responses() {
        let expected: Value =
            serde_json::from_str(include_str!("../tests/fixtures/normalized.json")).unwrap();
        for (name, input, applicant) in [
            (
                "search-hbm",
                include_str!("../tests/fixtures/search-hbm.xml"),
                false,
            ),
            (
                "applicant-etri",
                include_str!("../tests/fixtures/applicant-etri.xml"),
                true,
            ),
        ] {
            let doc = xml::parse(input).unwrap();
            xml::validate(doc.root_element()).unwrap();
            let (items, total, next, complete) =
                read_list(doc.root_element(), applicant, Paging { page: 1, rows: 3 }).unwrap();
            assert_eq!(json!(items), expected[name]["items"]);
            assert_eq!(json!(total), expected[name]["totalCount"]);
            assert_eq!(next, Some(true));
            assert!(!complete);
        }
        let doc = xml::parse(include_str!("../tests/fixtures/detail-etri.xml")).unwrap();
        let body = xml::node(doc.root_element(), "body").unwrap();
        assert_eq!(xml::normalized(body), expected["detail-etri"]["item"]);
        let claims = claims_from_bibliography(&xml::tree(body)).unwrap();
        assert_eq!(claims.len(), 20);
        assert_eq!(claims[0]["number"], 1);
        assert_eq!(claims[19]["number"], 20);
        let d = xml::parse(include_str!("../tests/fixtures/raw-claim.xml")).unwrap();
        let tree = xml::tree(d.root_element());
        assert_eq!(
            tree["body"]["items"]["claimInfo"].as_array().unwrap().len(),
            3
        );
        assert!(tree["body"]["items"]["claimInfo"][2]["claim"]
            .as_str()
            .unwrap()
            .starts_with("3."));
        for (raw, tag, count) in [
            (
                include_str!("../tests/fixtures/raw-admin.xml"),
                "relateddocsonfileInfo",
                7,
            ),
            (
                include_str!("../tests/fixtures/raw-legal.xml"),
                "legalStatusInfo",
                6,
            ),
        ] {
            let doc = xml::parse(raw).unwrap();
            xml::validate(doc.root_element()).unwrap();
            assert_eq!(status_events(doc.root_element(), tag).unwrap().len(), count);
        }
    }

    #[test]
    fn cache_hits_work_without_key_but_fresh_requires_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut client = Client {
            cache: Cache::open(&dir.path().join("cache.db")).unwrap(),
            fresh: false,
            key: None,
        };
        let op = resolve(PATENT, "getBibliographyDetailInfoSearch").unwrap();
        let args =
            serde_json::to_string(&params(&[("applicationNumber", "1020240074287")])).unwrap();
        let at = Utc::now().timestamp() - 1;
        client
            .cache
            .put(
                &op.id,
                &args,
                at,
                WEEK,
                include_str!("../tests/fixtures/detail-etri.xml"),
            )
            .unwrap();
        let id = PatentId::kr_application("KR 10-2024-0074287").unwrap();
        let answer = client.show(&id, false).unwrap();
        assert!(answer.cached);
        assert_eq!(answer.at, at);
        client.fresh = true;
        assert!(matches!(
            client.show(&id, false),
            Err(Error {
                code: "missing_key",
                ..
            })
        ));
    }

    #[test]
    fn applicant_docs_start_is_a_row_offset() {
        let doc = xml::parse("<response><body><items><PatentUtilityInfo><ApplicationNumber>1020240074287</ApplicationNumber></PatentUtilityInfo><TotalSearchCount>3</TotalSearchCount></items></body></response>").unwrap();
        let paging = Paging { rows: 2, page: 2 };
        let (_, _, next, complete) = read_list(doc.root_element(), true, paging).unwrap();
        assert_eq!(next, Some(true));
        assert!(!complete);
        assert_eq!(start_offset(false, paging), 2);
    }

    #[test]
    fn distinguishes_empty_page_from_provider_shape_failure() {
        let paging = Paging { rows: 10, page: 2 };
        let doc =
            xml::parse("<response><body><items/></body><totalCount>4</totalCount></response>")
                .unwrap();
        let (items, total, has_next, full) = read_list(doc.root_element(), false, paging).unwrap();
        assert!(items.is_empty() && total == Some(4) && has_next == Some(false) && !full);
        assert!(read_list(doc.root_element(), false, Paging { rows: 10, page: 1 }).is_err());
    }
}
