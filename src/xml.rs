use crate::error::{Error, Result};
use roxmltree::{Document, Node};
use serde_json::{json, Map, Value};

pub fn node<'a, 'i>(parent: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    parent.descendants().find(|n| n.has_tag_name(name))
}

pub fn text<'a>(root: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node(root, tag).map(|n| n.text().unwrap_or_default().trim())
}

pub fn parse(xml: &str) -> Result<Document<'_>> {
    let invalid = || Error::new("http_error", "KIPRIS did not return a valid XML response.");
    let doc = Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            nodes_limit: 250_000,
            ..Default::default()
        },
    )
    .map_err(|_| invalid())?;
    // Bound recursion in tree() even when the source supplies unexpected nesting.
    if doc
        .descendants()
        .any(|n| n.ancestors().take(66).count() > 65)
    {
        return Err(invalid());
    }
    Ok(doc)
}

pub fn validate(root: Node<'_, '_>) -> Result<()> {
    let code = text(root, "resultCode").or_else(|| text(root, "returnReasonCode"));
    let message = text(root, "resultMsg")
        .or_else(|| text(root, "returnAuthMsg"))
        .or_else(|| text(root, "errMsg"))
        .unwrap_or_default()
        .to_ascii_uppercase();
    let populated = node(root, "body").is_some_and(|b| {
        b.descendants()
            .filter(Node::is_text)
            .any(|n| n.text().is_some_and(|value| !value.trim().is_empty()))
    });
    if matches!(code, Some("00" | "0"))
        || (matches!(code, None | Some("")) && message.is_empty() && populated)
    {
        return Ok(());
    }
    // Never forward provider error text, which may contain the request URL.
    let error = if code == Some("22") || message.contains("LIMITED_NUMBER_OF_SERVICE_REQUESTS") {
        Error::new(
            "quota_exceeded",
            "KIPRIS reports a request quota limit. Check the product allowance.",
        )
    } else if message.contains("SERVICE_KEY_IS_NOT_ACTIVATED") {
        Error::new(
            "key_pending",
            "KIPRIS reports that the key is not active yet.",
        )
    } else if matches!(code, Some("20" | "21" | "30" | "31" | "32"))
        || ["KEY", "AUTH", "DENIED", "ACCESS"]
            .iter()
            .any(|w| message.contains(w))
    {
        Error::new(
            "auth_error",
            "KIPRIS denied access. Check the key and product subscription.",
        )
    } else if matches!(code, Some("03" | "12"))
        || message.contains("NODATA")
        || message.contains("NO_DATA")
    {
        Error::new("not_found", "KIPRIS returned no data for the request.")
    } else if code.is_none() {
        Error::new(
            "http_error",
            "The KIPRIS response is missing its result code.",
        )
    } else {
        Error::new("http_error", "KIPRIS reported an unsuccessful result.")
    };
    Err(error)
}

fn field(root: Node<'_, '_>, names: &[&str]) -> Option<String> {
    let mut values = Vec::new();
    for n in root.descendants().filter(Node::is_element) {
        if names
            .iter()
            .any(|s| n.tag_name().name().eq_ignore_ascii_case(s))
        {
            if let Some(value) = first_text(n).filter(|s| !s.is_empty() && !values.contains(s)) {
                values.push(value);
            }
        }
    }
    (!values.is_empty()).then(|| values.join("|"))
}

// Like ElementTree's .text: only text before the first child element.
fn first_text<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.first_child()
        .filter(Node::is_text)
        .and_then(|t| t.text())
        .map(str::trim)
}

fn compact(value: Option<String>, length: usize) -> Option<String> {
    value.map(|value| {
        let digits: String = value
            .chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '.' | '-' | '/'))
            .collect();
        if digits.len() == length && digits.bytes().all(|b| b.is_ascii_digit()) {
            digits
        } else {
            value
        }
    })
}

pub fn normalized(root: Node<'_, '_>) -> Value {
    let identity = node(root, "biblioSummaryInfo").unwrap_or(root);
    let abstract_text = field(root, &["abstract", "astrtCont"]).unwrap_or_default();
    let end = abstract_text
        .char_indices()
        .nth(600)
        .map(|(index, _)| index);
    let applicant = field(root, &["applicant", "applicantName"]).or_else(|| {
        let names = root
            .descendants()
            .filter(|n| n.has_tag_name("applicantInfo"))
            .flat_map(|n| n.children().filter(|c| c.has_tag_name("name")))
            .filter_map(first_text)
            .collect::<Vec<_>>()
            .join("|");
        (!names.is_empty()).then_some(names)
    });
    json!({
        "applicant": applicant,
        "applicationNumber": compact(field(identity, &["applicationNumber"]), 13),
        "applicationDate": compact(field(identity, &["applicationDate"]), 8),
        "inventionTitle": field(identity, &["inventionTitle", "inventionName"]),
        "registerStatus": field(identity, &["registerStatus", "registrationStatus"]),
        "IPC": field(root, &["ipcNumber", "internationalPatentClassificationNumber"]),
        "openDate": compact(field(identity, &["openDate", "openingDate"]), 8),
        "registerDate": compact(field(identity, &["registerDate", "registrationDate"]), 8),
        "publicationDate": compact(field(identity, &["publicationDate", "publicDate"]), 8),
        "abstract": &abstract_text[..end.unwrap_or(abstract_text.len())],
        "abstractTruncated": end.is_some(),
    })
}

pub fn total(root: Node<'_, '_>) -> Result<Option<u64>> {
    field(root, &["totalCount", "totalSearchCount"])
        .map(|v| {
            v.parse()
                .map_err(|_| Error::new("http_error", "KIPRIS returned an invalid result count."))
        })
        .transpose()
}

fn qualified(namespace: Option<&str>, name: &str) -> String {
    namespace.map_or_else(|| name.to_owned(), |ns| format!("{{{ns}}}{name}"))
}

pub fn tree(root: Node<'_, '_>) -> Value {
    let tag = |n: Node<'_, '_>| qualified(n.tag_name().namespace(), n.tag_name().name());
    let children = root.children().filter(Node::is_element);
    let leaf = children.clone().next().is_none();
    let attrs = root.attributes();
    let plain = first_text(root).unwrap_or_default();
    if leaf && attrs.len() == 0 {
        return json!(plain);
    }
    // Keep the legacy element-name tree for ordinary content. Mixed content
    // cannot be grouped by name without losing text/element order.
    let mut object = Map::new();
    for a in attrs {
        object.insert(
            format!("@{}", qualified(a.namespace(), a.name())),
            json!(a.value()),
        );
    }
    if leaf {
        object.insert("#text".into(), json!(plain));
    } else if root
        .children()
        .any(|c| c.is_text() && c.text().is_some_and(|t| !t.trim().is_empty()))
    {
        let ordered: Vec<_> = root
            .children()
            .filter_map(|child| {
                if child.is_element() {
                    Some(json!({tag(child): tree(child)}))
                } else {
                    child.text().filter(|_| child.is_text()).map(|t| json!(t))
                }
            })
            .collect();
        object.insert("#content".into(), json!(ordered));
    } else {
        for child in children {
            let name = tag(child);
            let value = tree(child);
            match object.get_mut(&name) {
                Some(Value::Array(list)) => list.push(value),
                Some(first) => *first = json!([std::mem::take(first), value]),
                None => {
                    object.insert(name, value);
                }
            }
        }
    }
    Value::Object(object)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_populated_empty_header_but_not_missing_data_or_errors() {
        for xml in [
            "<response><resultCode/><resultMsg/><body><x>1</x></body></response>",
            "<response><body><x>1</x></body></response>",
            "<response><resultCode>00</resultCode></response>",
        ] {
            validate(parse(xml).unwrap().root_element()).unwrap();
        }
        for (xml, code) in [
            ("<response><body/></response>", "http_error"),
            (
                "<response><resultCode>22</resultCode></response>",
                "quota_exceeded",
            ),
            (
                "<response><resultCode>99</resultCode><resultMsg>KEY denied</resultMsg></response>",
                "auth_error",
            ),
            (
                "<response><resultCode>99</resultCode><resultMsg>NO_DATA</resultMsg></response>",
                "not_found",
            ),
        ] {
            assert_eq!(
                validate(parse(xml).unwrap().root_element())
                    .unwrap_err()
                    .code,
                code
            );
        }
    }

    #[test]
    fn groups_repeated_elements_and_keeps_attributes_and_mixed_content() {
        let doc = parse("<body><x>a</x><x>b</x><b a='1'>x<i>y</i>z</b></body>").unwrap();
        assert_eq!(
            tree(doc.root_element()),
            json!({"x":["a","b"],"b":{"@a":"1","#content":["x",{"i":"y"},"z"]}})
        );
    }

    #[test]
    fn counts_unicode_characters_at_abstract_limit() {
        for length in [599, 600, 601] {
            let xml = format!("<item><abstract>{}</abstract></item>", "한".repeat(length));
            let out = normalized(parse(&xml).unwrap().root_element());
            assert_eq!(
                out["abstract"].as_str().unwrap().chars().count(),
                length.min(600)
            );
            assert_eq!(out["abstractTruncated"], length > 600);
        }
    }
}
