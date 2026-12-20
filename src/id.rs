use crate::error::{Error, Result};
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PatentId {
    pub country: String,
    pub number: String,
    pub kind: Option<String>,
}

impl PatentId {
    pub fn parse(input: &str) -> Result<Self> {
        static ID: LazyLock<Regex> = LazyLock::new(|| {
            // US designs, reissues, plants and similar series carry letters in the number.
            Regex::new(
                r"\A(?:([A-Z]{2})?([0-9]+(?:/[0-9]+)?)|(US)((?:D|PP|RE|RX|H|T|X|AI|B)[0-9]+))([A-Z][0-9]?)?\z",
            )
            .expect("static patent ID expression")
        });
        let compact: String = input
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-' && *c != ',')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let invalid = || {
            Error::new(
                "invalid_id",
                "Expected a patent identifier, e.g. KR 10-2024-0074287.",
            )
        };
        let parts = ID.captures(&compact).ok_or_else(invalid)?;
        let country = parts.get(1).or(parts.get(3)).map_or("KR", |m| m.as_str());
        let number = parts.get(2).or(parts.get(4)).ok_or_else(invalid)?.as_str();
        let kind = parts.get(5).map(|m| m.as_str().to_owned());
        if (country == "KR" && (number.len() != 13 || number.contains('/')))
            || (country != "WO" && number.contains('/'))
        {
            return Err(invalid());
        }
        Ok(Self {
            country: country.to_owned(),
            number: number.to_owned(),
            kind,
        })
    }

    /// Published Korean IDs and Japanese era spellings are not KIPRIS application IDs.
    pub fn reference(input: &str) -> Result<Self> {
        Self::parse(input).or_else(|err| {
            static KOREAN: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"\A(?:KR)?(?:(?P<grant>(?:10|20)[0-9]{7})(?P<grant_kind>[BUY][12]?)?|(?P<public>[0-9]{11})(?P<public_kind>[AU][0-9]?))\z").unwrap()
            });
            static SERIES: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"\A(?:(JP)((?:[SHR]|WO)[0-9]{5,10})|(IT)(UB[0-9]{8}))([A-Z][0-9]?)?\z").unwrap()
            });
            let compact: String = input
                .chars()
                .filter(|c| !c.is_whitespace() && !matches!(c, '-' | ','))
                .map(|c| c.to_ascii_uppercase())
                .collect();
            static US_PUBLICATION: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"\AUS[0-9]{4}/[0-9]{6,7}(?:[A-Z][0-9]?)?\z").unwrap());
            if US_PUBLICATION.is_match(&compact) {
                return Self::parse(&compact.replace('/', ""));
            }
            if let Some(c) = SERIES.captures(&compact) {
                return Ok(Self {
                    country: c.get(1).or_else(||c.get(3)).expect("matched country").as_str().into(),
                    number: c.get(2).or_else(||c.get(4)).expect("matched series").as_str().into(),
                    kind: c.get(5).map(|k| k.as_str().into()),
                });
            }
            let c = KOREAN.captures(&compact).ok_or(err)?;
            Ok(Self {
                country: "KR".into(),
                number: c.name("grant").or_else(||c.name("public")).expect("publication number").as_str().into(),
                kind: c.name("grant_kind").or_else(||c.name("public_kind")).map(|kind| kind.as_str().to_owned()),
            })
        })
    }

    pub fn canonical(&self) -> String {
        format!(
            "{}{}{}",
            self.country,
            self.number.replace('/', ""),
            self.kind.as_deref().unwrap_or("")
        )
    }

    pub fn matches_publication(&self, actual: &Self) -> bool {
        self.country == actual.country
            && index_key(&actual.country, &actual.number)
                .is_some_and(|key| Some(key) == index_key(&self.country, &self.number))
            && self
                .kind
                .as_ref()
                .is_none_or(|kind| actual.kind.as_ref() == Some(kind))
    }

    pub fn kr_application(input: &str) -> Result<Self> {
        let id = Self::parse(input)?;
        if id.country != "KR" {
            return Err(Error::new(
                "unsupported_office",
                "Phase 1 supports only Korean applications.",
            ));
        }
        if id.kind.is_some() {
            return Err(Error::new(
                "invalid_id",
                "Use the Korean application number, not a publication kind code.",
            ));
        }
        Ok(id)
    }
}

/// Sort key shared by every spelling of a publication number, without its kind code.
///
/// The bulk dataset writes US applications as year + six digits (2003172029) where
/// the office writes year + seven (20030172029); leading zeros never matter.
pub fn index_key(country: &str, number: &str) -> Option<u64> {
    let letter = |b: u8| b.is_ascii_uppercase().then(|| u64::from(b - b'A') + 1);
    let &[c1, c2] = country.as_bytes() else {
        return None;
    };
    let compact = number.replace('/', "");
    let digits = compact.trim_start_matches(|c: char| c.is_ascii_uppercase());
    let series = &compact.as_bytes()[..compact.len() - digits.len()];
    if series.len() > 2 || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut value: u64 = digits.parse().ok()?;
    if country == "US" && series.is_empty() && digits.len() == 10 {
        value = value / 1_000_000 * 10_000_000 + value % 1_000_000;
    }
    let series = series
        .iter()
        .try_fold(0, |sum, &b| Some(sum << 5 | letter(b)?))?;
    (value < 1 << 44).then_some(letter(c1)? << 59 | letter(c2)? << 54 | series << 44 | value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_keys_join_spellings_and_separate_series() {
        let key = |id: &str| {
            let id = PatentId::parse(id).unwrap();
            index_key(&id.country, &id.number).unwrap()
        };
        assert_eq!(
            key("US2003172029A1"),
            key("US 2003/0172029 A1".replace('/', "").as_str())
        );
        assert_eq!(key("US 2,495,842"), key("US2495842A"));
        assert_eq!(key("WO2024/123456"), key("WO2024123456A1"));
        assert_eq!(key("EP0001137A1"), key("EP1137"));
        assert_eq!(key("USRE15034E"), key("USRE015034"));
        let all = [
            "US442199",
            "USD442199S1",
            "USPP442199",
            "EP442199",
            "USH442199",
        ]
        .map(key);
        let mut unique = all.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
        assert_eq!(index_key("US", "12X34"), None);
        assert_eq!(index_key("USA", "1234"), None);
    }

    #[test]
    fn supplied_published_ids_do_not_change_application_routing() {
        let grant = PatentId::reference("KR 10-2640943 B1").unwrap();
        assert_eq!(grant.canonical(), "KR102640943B1");
        assert!(PatentId::kr_application(&grant.canonical()).is_err());
        for publication in [
            "KR20170024266A",
            "JPWO2000062596A1",
            "ITUB20150618A1",
            "JPS62118833A",
        ] {
            let id = PatentId::reference(publication).unwrap();
            assert_eq!(id.canonical(), publication);
            assert!(id.matches_publication(&id));
        }
        let application = PatentId::reference("US 2003/0172029 A1").unwrap();
        assert!(application.matches_publication(&PatentId::reference("US2003172029A1").unwrap()));
        assert!(!application.matches_publication(&PatentId::reference("US2003172029A9").unwrap()));
    }

    #[test]
    fn supported_identifier_forms() {
        for input in [
            "KR 10-2024-0074287",
            "1020240074287",
            " 10-2024-0074287 ",
            "10 - 2024 - 0074287",
        ] {
            assert_eq!(
                PatentId::kr_application(input).unwrap(),
                PatentId {
                    country: "KR".into(),
                    number: "1020240074287".into(),
                    kind: None,
                }
            );
        }
    }

    #[test]
    fn foreign_identifiers_parse_but_do_not_route() {
        for (input, country, number, kind) in [
            ("US11234567B2", "US", "11234567", Some("B2")),
            ("US 11,234,567", "US", "11234567", None),
            ("JP2020123456A", "JP", "2020123456", Some("A")),
            ("WO2024123456A1", "WO", "2024123456", Some("A1")),
            ("EP1234567A1", "EP", "1234567", Some("A1")),
            ("WO2024/123456", "WO", "2024/123456", None),
            ("CN112345678A", "CN", "112345678", Some("A")),
        ] {
            assert_eq!(
                PatentId::parse(input).unwrap(),
                PatentId {
                    country: country.into(),
                    number: number.into(),
                    kind: kind.map(str::to_owned),
                }
            );
            assert_eq!(
                PatentId::kr_application(input).unwrap_err().code,
                "unsupported_office"
            );
        }
    }

    #[test]
    fn refuses_malformed_or_non_application_ids() {
        for input in [
            "",
            "not an identifier",
            "KR 10",
            "KR1020240074287A1",
            "1020240074287/1",
        ] {
            assert_eq!(
                PatentId::kr_application(input).unwrap_err().code,
                "invalid_id"
            );
        }
    }
}
