//! Structural Korean claim checks from MOIP-Editor §§4.14.6 and 5.1.1 나.
use super::steps::Issue;
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

pub(super) struct Claim {
    pub number: u32,
    pub text: String,
    pub location: String,
    pub limitation_starts: Vec<usize>,
    pub deleted: bool,
}

pub(super) fn plain(raw: &str) -> (Vec<Issue>, Vec<Issue>) {
    // §5.1.1 나 (7); also accept numbered plain exports (1. or 1)).
    static HEADER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?m)^[\t ]*(?:【\s*청구항\s*([0-9]+)\s*】[\t ]*|청구항[\t ]*([0-9]+)(?:[.)][\t ]*|[\t ]*\r?$)|([0-9]+)[.)][\t ]+)"
    ).unwrap()
    });
    let marks: Vec<_> = HEADER
        .captures_iter(raw)
        .filter_map(|cap| {
            let mark = cap.get(0)?;
            let n: u32 = (1..=3).find_map(|i| cap.get(i))?.as_str().parse().ok()?;
            Some((mark.start(), mark.end(), n))
        })
        .collect();
    let claims: Vec<_> = marks
        .iter()
        .enumerate()
        .map(|(i, &(start, end, number))| {
            let body = raw[end..marks.get(i + 1).map_or(raw.len(), |m| m.0)].trim();
            let deleted = matches!(
                body.trim_matches(['(', ')', '[', ']', '.', ' ']),
                "삭제" | "취소"
            );
            Claim {
                number,
                text: body.into(),
                location: format!(
                    "line {} (claim {number})",
                    raw[..start].bytes().filter(|&b| b == b'\n').count() + 1
                ),
                limitation_starts: Vec::new(),
                deleted,
            }
        })
        .collect();
    check(&claims)
}

struct Refs {
    numbers: BTreeSet<u32>,
    location: usize,
    alternatives: bool,
    reversed_range: bool,
}

fn references(text: &str) -> Refs {
    // §§4.14.6, 5.1.1 나 (3)–(6): recognise ordinary citations and inclusive ranges.
    static REF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:제\s*([0-9]{1,6})\s*항|청구항\s*([0-9]{1,6})\s*항?)").unwrap()
    });
    let mut numbers = BTreeSet::new();
    let mut start = None;
    let mut end = 0;
    let mut previous = 0;
    let mut reversed_range = false;
    let mut seen_or = false;
    let mut only_commas_or = true;
    for cap in REF.captures_iter(text) {
        let mark = cap.get(0).expect("match");
        let n: u32 = cap
            .get(1)
            .or_else(|| cap.get(2))
            .expect("number")
            .as_str()
            .parse()
            .expect("six digits");
        if start.is_none() {
            start = Some(mark.start());
        } else {
            let join = text[end..mark.start()].trim();
            if matches!(join, "내지" | "부터" | "~" | "～" | "∼" | "-" | "–") {
                if previous < n && n - previous <= 1000 {
                    numbers.extend(previous..n);
                } else {
                    reversed_range = true;
                }
            }
            let conjunction = join.trim_matches([',', '，', '、', ' ']);
            seen_or |= conjunction == "또는";
            only_commas_or &= matches!(conjunction, "" | "또는");
        }
        numbers.insert(n);
        end = mark.end();
        previous = n;
    }
    let after = text[end..].trim_start_matches(|c: char| c.is_whitespace() || c == ',');
    static ANY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A(?:까지\s*)?(?:중\s*)?(?:어느\s*하나|어느\s*한\s*항|어느\s*일\s*항|어느\s*1\s*항|하나의\s*항)").unwrap()
    });
    Refs {
        numbers,
        location: start.unwrap_or_default(),
        alternatives: (seen_or && only_commas_or) || ANY.is_match(after),
        reversed_range,
    }
}

pub(super) fn dependencies(text: &str) -> BTreeSet<u32> {
    references(text).numbers
}

fn ancestors<'a>(graph: &'a BTreeMap<u32, Refs>, start: u32) -> impl Iterator<Item = u32> + 'a {
    let mut pending = vec![start];
    let mut seen = BTreeSet::new();
    std::iter::from_fn(move || {
        while let Some(n) = pending.pop() {
            if !seen.insert(n) {
                continue;
            }
            if let Some(refs) = graph.get(&n) {
                pending.extend(refs.numbers.iter().copied().filter(|&parent| parent < n));
            }
            return Some(n);
        }
        None
    })
}

fn claim_tail(text: &str) -> &str {
    // Ignore punctuation and reference numerals when comparing endings.
    static MARKS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\([0-9][A-Za-z0-9, ]*\)|[.。])\s*$").unwrap());
    let mut tail = text.trim();
    while let Some(mark) = MARKS.find(tail) {
        tail = tail[..mark.start()].trim_end();
    }
    tail
}

fn subject(text: &str) -> &str {
    claim_tail(text)
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | ':'))
        .next_back()
        .unwrap_or("")
}

fn explicit_subject_name(text: &str) -> Option<&str> {
    static END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:는|한|된|인)\s+").unwrap());
    let clause = claim_tail(text).rsplit([',', '，', ';', '\n']).next()?;
    let verb = END.find_iter(clause).last()?;
    let name = clause[verb.end()..]
        .strip_prefix("상기 ")
        .unwrap_or(&clause[verb.end()..]);
    // Only compare short, unambiguous noun phrases. Fall back to the final
    // head for older claims with a more complex closing expression.
    (name
        .chars()
        .all(|c| c.is_alphanumeric() || c.is_whitespace())
        && (2..=5).contains(&name.split_whitespace().count()))
    .then_some(name)
}

fn form(c: &Claim, independent: bool) -> Vec<Issue> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:포함|구비|구성|결합|형성)(?:하(?:는|고|며|여)|되(?:는|고|며|어)|된)|이루어(?:지는|지고|진)|갖(?:는|고|춘)|가지(?:는|고)|것을\s*특징으로\s*하는").unwrap()
    });
    static MODIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:하는|되는|시키는|있는|없는|같은|받는|얻는|받아들이는|나타내는|형성된|배치된|연결된|저장한|인|된|거치는|물리는|개시하는|막는|는|된|한)\s+").unwrap()
    });
    let end = subject(&c.text);
    let at = c.text.rfind(end).unwrap_or_default();
    let location = location(c, at);
    if end.is_empty()
        || matches!(
            end,
            "것" | "것임" | "것을" | "것이" | "것이고" | "및" | "또는"
        )
        || !end.chars().any(char::is_alphabetic)
        || [
            "한다",
            "된다",
            "이다",
            "있다",
            "없다",
            "습니다",
            "하며",
            "하고",
            "하는",
            "되는",
            "으로",
            "것으로",
            "을",
            "를",
        ]
        .iter()
        .any(|s| end.ends_with(s))
        || (independent && !MODIFIER.is_match(&c.text) && !LINK.is_match(&c.text))
    {
        return vec![Issue::new("claim_subject_required",location,"Name the claimed subject at the end (device, method, medium, etc.), not a bare ‘것’, an object particle, or an unfinished clause.")];
    }
    if independent {
        let clauses: Vec<_> = c
            .text
            .split(['\n', ';'])
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect();
        if clauses.len() >= 2
            && clauses[..clauses.len() - 1].iter().any(|t| {
                subject(t) == end
                    && explicit_subject_name(&c.text)
                        .is_none_or(|name| claim_tail(t).ends_with(name))
            })
        {
            return vec![Issue::new("claim_ends_in_part",location,format!("‘{end}’ was already listed as a part; close with the subject that contains the parts."))];
        }
        if (clauses.len() > 1 || c.text.contains([',', '，']) || c.text.contains(" 및 "))
            && !LINK.is_match(&c.text)
        {
            return vec![Issue::new("claim_link_required",location,"Connect the parts or steps to the claimed subject with a linking expression such as ‘포함하는’, ‘구비하는’, or ‘이루어지는’.")];
        }
    }
    Vec::new()
}

// §4.14.6's ending check is for true dependents. A separate subject can
// incorporate the earlier method by reference without being that same method.
fn category_reference(text: &str, expected: &str, actual: &str) -> bool {
    static INCORPORATES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"\A제\s*[0-9]+\s*항\s*(?:에\s*따른|의)\s*[^,;\n]{0,64}?방법(?:을|의|에)?\s*[^,;\n]{0,36}?(?:실행|수행|구현)"
    ).unwrap()
    });
    expected.ends_with("방법")
        && ["기록매체", "저장매체", "매체", "프로그램", "장치", "시스템"]
            .iter()
            .any(|kind| actual.ends_with(kind))
        && INCORPORATES.is_match(text.trim_start())
}

fn location(claim: &Claim, at: usize) -> String {
    let limitation = claim
        .limitation_starts
        .partition_point(|&start| start <= at);
    let (field, start) = if limitation == 0 {
        (claim.location.clone(), 0)
    } else {
        let index = limitation - 1;
        (
            format!("{}.limitations[{index}]", claim.location),
            claim.limitation_starts[index],
        )
    };
    let before = &claim.text[start..at];
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    format!("{field}.text:{line}:{col}")
}

fn term_forms(word: &str) -> BTreeSet<String> {
    // §4.14.6: ignore punctuation and Korean particles/inflections, not arbitrary substring matches.
    const ENDS: &[&str] = &[
        "들로부터",
        "으로부터",
        "로부터",
        "들에게",
        "으로써",
        "로써",
        "에게서",
        "에게",
        "등은",
        "등의",
        "들의",
        "들은",
        "에서",
        "부터",
        "까지",
        "보다",
        "마다",
        "으로",
        "하는",
        "하도록",
        "하고",
        "하여",
        "된",
        "되는",
        "하기",
        "이며",
        "이고",
        "들과",
        "들이",
        "들을",
        "들",
        "등",
        "의",
        "가",
        "이",
        "을",
        "를",
        "은",
        "는",
        "와",
        "과",
        "로",
        "에",
        "만",
        "도",
    ];
    let mut variants = BTreeSet::from([word.to_owned()]);
    let mut rest = word;
    for _ in 0..2 {
        let Some(stem) = ENDS
            .iter()
            .find_map(|e| rest.strip_suffix(e).filter(|s| !s.is_empty()))
        else {
            break;
        };
        variants.insert(stem.to_owned());
        rest = stem;
    }
    variants
}

struct Term {
    start: usize,
    names: BTreeSet<String>,
    collective: bool,
}

fn term_at(text: &str) -> Option<Term> {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]+(?:-[\p{L}\p{N}_]+)*").unwrap());
    let mut words = WORD.find_iter(text).peekable();
    let mut at = text.len() - text.trim_start().len();
    let mut prefix = Vec::new();
    let mut collective = false;
    while let Some(word) = words.next() {
        if word.start() != at {
            return None;
        }
        let token = word.as_str();
        if matches!(token, "각" | "각각" | "각각의" | "다른" | "선택된")
            || token.ends_with("된") && words.peek().is_some()
        {
            collective |= matches!(token, "각" | "각각" | "각각의");
            at = word.end() + (text[word.end()..].len() - text[word.end()..].trim_start().len());
            continue;
        }
        if token.starts_with('제')
            && token[3..]
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_digit())
            && token.bytes().last().is_some_and(|b| b.is_ascii_digit())
        {
            prefix.push(token);
            at = word.end() + (text[word.end()..].len() - text[word.end()..].trim_start().len());
            continue;
        }
        let variants = term_forms(token)
            .into_iter()
            .map(|form| format!("{}{form}", prefix.concat()))
            .collect();
        return Some(Term {
            start: word.start(),
            names: variants,
            collective,
        });
    }
    None
}

fn contains_term(text: &str, term: &Term) -> bool {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]+(?:-[\p{L}\p{N}_]+)*").unwrap());
    let mut previous = "";
    let mut components = BTreeSet::new();
    for word in WORD.find_iter(text) {
        let forms = term_forms(word.as_str());
        if forms.iter().any(|form| {
            term.names.contains(form)
                || (!previous.is_empty() && term.names.contains(&format!("{previous}{form}")))
        }) {
            return true;
        }
        // ‘각 센서부’ may refer to separately introduced upper and lower sensor units.
        // Require two distinct compounds, not arbitrary substring matches in a singular term.
        if term.collective {
            for form in forms {
                if term.names.iter().any(|name| {
                    name.chars().count() >= 2
                        && (form.ends_with(name)
                            || form
                                .strip_suffix('부')
                                .is_some_and(|stem| stem.ends_with(name)))
                }) {
                    components.insert(form);
                }
            }
        }
        previous = if word.as_str().starts_with('제')
            && word
                .as_str()
                .bytes()
                .last()
                .is_some_and(|b| b.is_ascii_digit())
        {
            word.as_str()
        } else {
            ""
        };
    }
    components.len() >= 2
        && components.iter().any(|a| {
            components
                .iter()
                .any(|b| a != b && !a.contains(b) && !b.contains(a))
        })
}

fn introduced_in_branch(
    n: u32,
    term: &Term,
    graph: &BTreeMap<u32, Refs>,
    numbered: &BTreeMap<u32, &Claim>,
    memo: &mut BTreeMap<u32, bool>,
) -> bool {
    if let Some(found) = memo.get(&n) {
        return *found;
    }
    let found = numbered
        .get(&n)
        .is_some_and(|c| contains_term(&c.text, term))
        || graph.get(&n).is_some_and(|refs| {
            !refs.numbers.is_empty()
                && refs.numbers.iter().all(|&parent| {
                    parent < n && introduced_in_branch(parent, term, graph, numbered, memo)
                })
        });
    memo.insert(n, found);
    found
}

fn unclear(claim: &Claim, warnings: &mut Vec<Issue>, errors: &mut Vec<Issue>) {
    // §4.14.6: these expressions *may* violate Art. 42(4)2. Use word boundaries for short
    // terms (e.g. 약 ≠ 압축약제), and flag zero only in percentage/parts-by-weight ranges.
    static VAGUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?:소망에\s*따라|필요에\s*따라|예를\s*들(?:어|면)|및\s*/\s*또는|[을를]\s+제외하고|[이가]\s+아닌)",
        r"|\b(?:특히|주로|주성분으로|적합한|적합하게|적량의|적당한|적당하게|적절하게|적절한|울트라|초특급|매우|슈퍼|많은|높은|대부분의|거의|대략|약|바람직하게)\b",
        r"|\b0(?:\.0+)?\s*(?:~|～|∼|내지|–|-)\s*[0-9]+(?:\.[0-9]+)?\s*(?:[%％]|중량부|몰비)"
    )).unwrap()
    });
    for span in VAGUE.find_iter(&claim.text) {
        warnings.push(Issue::new("unclear_wording", location(claim, span.start()), format!("MOIP-Editor §4.14.6 / 특허법 제42조 제4항 제2호: 불명확할 수 있는 표현 ‘{}’. 확인이 필요합니다.", span.as_str())));
    }
    static BOUND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:[0-9](?:\s*(?:[%％℃°]|[A-Za-zµμ]+|중량부|배|개|회|도|초|분|시간|밀리미터|마이크로미터|볼트|일|개월|년))*|(?:임계|기준|최소|최대|최솟|최댓|한계|설정)\s*(?:값|치|온도|전압|시간))\s*(이상|이하|초과|미만)").unwrap()
    });
    let mut offset = 0;
    for clause in claim.text.split_inclusive([';', '。']) {
        let bounds: Vec<_> = BOUND
            .captures_iter(clause)
            .filter_map(|c| c.get(1))
            .collect();
        let has_lower = bounds.iter().any(|b| matches!(b.as_str(), "이상" | "초과"));
        let has_upper = bounds.iter().any(|b| matches!(b.as_str(), "이하" | "미만"));
        if has_lower != has_upper {
            for b in bounds
                .into_iter()
                .filter(|b| matches!(b.as_str(), "이상" | "이하"))
            {
                errors.push(Issue::new(
                    "one_sided_range",
                    location(claim, offset + b.start()),
                    "MOIP-Editor §4.14.6: 이상/이하 수치 범위의 한쪽 경계가 없습니다.",
                ));
            }
        }
        offset += clause.len();
    }
}

pub(super) fn check(claims: &[Claim]) -> (Vec<Issue>, Vec<Issue>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    if claims.iter().all(|c| c.deleted || c.text.trim().is_empty()) {
        errors.push(Issue::new(
            "no_claims",
            "claims",
            "No active numbered claims were found.",
        ));
    }
    let mut numbered = BTreeMap::new();
    let mut last = None;
    for c in claims {
        if c.number == 0 || last.is_some_and(|n| n >= c.number) {
            errors.push(Issue::new(
                "claim_number_order",
                &c.location,
                "Claim numbers must be unique, positive and in increasing order.",
            ));
        }
        last = Some(c.number);
        if c.deleted {
            continue;
        }
        if c.text.trim().is_empty() {
            errors.push(Issue::new(
                "empty_claim",
                &c.location,
                "The claim has no wording.",
            ));
        }
        numbered.insert(c.number, c);
    }
    let graph: BTreeMap<_, _> = numbered
        .iter()
        .map(|(&n, c)| (n, references(&c.text)))
        .collect();
    static SAID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"상기\s+").unwrap());
    for (&n, c) in &numbered {
        let refs = &graph[&n];
        errors.extend(form(c, refs.numbers.is_empty()));
        let loc = location(c, refs.location);
        let mut valid_parents = true;
        for &parent in &refs.numbers {
            let code = if parent == n {
                "self_reference"
            } else if !numbered.contains_key(&parent) {
                "missing_claim_reference"
            } else if parent > n {
                "later_claim_reference"
            } else {
                continue;
            };
            valid_parents = false;
            errors.push(Issue::new(
                code,
                &loc,
                format!("MOIP-Editor §§4.14.6, 5.1.1 나: claim {n} cannot cite claim {parent}."),
            ));
        }
        if refs.reversed_range {
            errors.push(Issue::new(
                "invalid_reference_range",
                &loc,
                "Invalid claim reference range.",
            ));
        }
        if refs.numbers.len() > 1 {
            if !refs.alternatives {
                errors.push(Issue::new("non_alternative_reference", &loc, "MOIP-Editor §§4.14.6, 5.1.1 나 (4): cite alternative claims with 또는 or 중 어느 한 항."));
            }
            if let Some(parent) = refs
                .numbers
                .iter()
                .filter(|&&p| p < n)
                .flat_map(|&p| ancestors(&graph, p))
                .find(|p| graph.get(p).is_some_and(|r| r.numbers.len() > 1))
            {
                errors.push(Issue::new("multiple_on_multiple", &loc, format!("MOIP-Editor §5.1.1 나 (5): multiple dependency reaches multiple-dependent claim {parent}.")));
            }
        }
        if valid_parents {
            for &root in &refs.numbers {
                let expected = subject(&numbered[&root].text);
                let actual = subject(&c.text);
                let parent_name = explicit_subject_name(&numbered[&root].text);
                let child_name = explicit_subject_name(&c.text);
                let different_name = parent_name
                    .zip(child_name)
                    .is_some_and(|(p, c)| !p.ends_with(c) && !c.ends_with(p));
                if !expected.is_empty()
                    && !actual.is_empty()
                    && (expected != actual || different_name)
                {
                    let at = location(c, c.text.rfind(actual).unwrap_or_default());
                    if category_reference(&c.text, expected, actual) {
                        warnings.push(Issue::new("cross_category_reference", at, format!("청구항 {root}의 방법을 인용하는 별도 청구 유형 ‘{actual}’. 인용 범위와 기재 형식을 확인하십시오.")));
                    } else {
                        errors.push(Issue::new(
                            "different_claim_ending",
                            at,
                            format!(
                                "MOIP-Editor §4.14.6: claim {root} ends in ‘{}’, not ‘{}’.",
                                parent_name.unwrap_or(expected),
                                child_name.unwrap_or(actual)
                            ),
                        ));
                    }
                }
            }
            for said in SAID.find_iter(&c.text) {
                let Some(term) = term_at(&c.text[said.end()..]) else {
                    continue;
                };
                if !contains_term(&c.text[..said.start()], &term)
                    && (refs.numbers.is_empty()
                        || !refs.numbers.iter().all(|&p| {
                            introduced_in_branch(p, &term, &graph, &numbered, &mut BTreeMap::new())
                        }))
                {
                    let word = c.text[said.end() + term.start..]
                        .split_whitespace()
                        .next()
                        .unwrap_or_default();
                    let parents = refs
                        .numbers
                        .iter()
                        .flat_map(|&p| ancestors(&graph, p))
                        .collect::<BTreeSet<_>>();
                    let searched = if parents.is_empty() {
                        "No parent claims were cited in the claim wording.".to_owned()
                    } else {
                        format!("Parent claims searched: {} (the term must be introduced in each alternative).", parents.iter().map(u32::to_string).collect::<Vec<_>>().join(", "))
                    };
                    errors.push(Issue::new(
                        "missing_antecedent",
                        location(c, said.start()),
                        format!("MOIP-Editor §4.14.6: no earlier antecedent for ‘상기 {word}’. {searched}"),
                    ));
                }
            }
        }
        unclear(c, &mut warnings, &mut errors);
    }
    (errors, warnings)
}
