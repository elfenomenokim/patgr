use crate::error::{Error, Result};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

pub const PATENT: &str = "patUtiModInfoSearchSevice";
pub const ADMIN: &str = "RelatedDocsonfilePatService";
pub const ORIGIN: &str = "https://plus.kipris.or.kr";
pub type Params = BTreeMap<String, String>;

#[derive(Deserialize)]
pub struct Operation {
    pub id: String,
    pub service: String,
    pub service_code: String,
    pub path: String,
    pub auth: String,
    pub params: Vec<String>,
    pub required: Vec<String>,
    pub sample: Params,
}

impl Operation {
    pub fn name(&self) -> &str {
        self.id.split_once('/').expect("catalog operation ID").1
    }

    pub fn url(&self) -> String {
        format!("{ORIGIN}{}", self.path)
    }

    pub fn paged(&self) -> bool {
        self.params.iter().any(|name| {
            matches!(
                name.as_str(),
                "pageNo" | "docsStart" | "numOfRows" | "docsCount"
            )
        })
    }

    pub fn raw_params(&self, provided: &[String]) -> Result<Params> {
        if provided.is_empty() {
            return Ok(self.sample.clone());
        }
        let mut params = Params::new();
        for arg in provided {
            let bad = || {
                Error::new(
                    "invalid_params",
                    "Pass registered parameters as NAME=VALUE, without credentials or duplicates.",
                )
            };
            let (name, value) = arg.split_once('=').ok_or_else(bad)?;
            if !self.params.iter().any(|param| param == name)
                || super::kipris::credential_name(name)
                || params.insert(name.to_owned(), value.to_owned()).is_some()
            {
                return Err(bad());
            }
        }
        for name in &self.required {
            if params.get(name).is_none_or(String::is_empty) {
                return Err(Error::new("missing_params", "A required registered operation parameter is missing; see the KIPRIS product specification."));
            }
        }
        Ok(params)
    }
}

fn operations() -> &'static [Operation] {
    // Snapshot of the registered KIPRIS Plus operations.
    static OPS: LazyLock<Vec<Operation>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("kipris_operations.json"))
            .expect("checked KIPRIS registry snapshot")
    });
    &OPS
}

pub fn resolve(product: &str, operation: &str) -> Result<&'static Operation> {
    operations()
        .iter()
        .find(|entry| {
            entry.name() == operation
                && (entry.id.split_once('/').is_some_and(|(p, _)| p == product)
                    || entry.service == product
                    || entry.service_code == product)
        })
        .ok_or_else(|| {
            Error::new(
                "not_found",
                "Unknown KIPRIS product or operation. See the registered product specification.",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_operations_use_the_fixed_https_host_and_expected_auth() {
        let mut ids = std::collections::BTreeSet::new();
        for entry in operations() {
            assert!(ids.insert(&entry.id));
            let url = url::Url::parse(&entry.url()).unwrap();
            assert_eq!(url.scheme(), "https");
            assert_eq!(url.host_str(), Some("plus.kipris.or.kr"));
            assert!(url.query().is_none() && url.fragment().is_none());
            assert!(matches!(entry.auth.as_str(), "ServiceKey" | "accessKey"));
            assert!(entry
                .required
                .iter()
                .all(|key| entry.sample.contains_key(key)));
            assert!(entry
                .params
                .iter()
                .chain(entry.sample.keys())
                .all(|key| !super::super::kipris::credential_name(key)));
        }
        assert_eq!(ids.len(), 212);
    }

    #[test]
    fn legacy_product_aliases_and_safe_parameters() {
        let a = resolve(PATENT, "getWordSearch").unwrap();
        let b = resolve(&a.service_code, "getWordSearch").unwrap();
        let c = resolve(&a.service, "getWordSearch").unwrap();
        assert_eq!((&a.id, &b.id), (&c.id, &c.id));
        assert_eq!(a.raw_params(&[]).unwrap()["word"], "센서");
        assert_eq!(
            a.raw_params(&["word=센서".into()]).unwrap_err().code,
            "missing_params"
        );
        assert_eq!(
            a.raw_params(&["ServiceKey=sensitive".into()])
                .unwrap_err()
                .code,
            "invalid_params"
        );
        assert_eq!(
            a.raw_params(&["year=0".into(), "word=a=b".into()]).unwrap()["word"],
            "a=b"
        );
    }
}
