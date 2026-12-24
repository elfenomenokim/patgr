use super::{
    develop::{self, Origin},
    search::{Decision, Kind, ReadLevel},
    steps::{known_feature, Basis, Disclosure, Issue, LimitationSource},
    Case,
};
use std::fmt::Write;

fn cell(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "&#124;")
        .replace(['\r', '\n'], " ")
}

// Imported check reports retain their original language; translate their known
// note types here so check's existing JSON/Markdown stay byte-compatible.
fn search_note(line: &str) -> &str {
    const NOTES: &[(&str, &str)] = &[
        ("No dense retrieval", "벡터 유사도 검색은 실행하지 않았습니다."),
        ("Candidate passages", "후보 문구는 공통 검색어로 찾으므로 같은 뜻의 다른 표현을 놓칠 수 있습니다."),
        ("Anchor terms", "첫 요소의 끝 두 검색어를 일부 짧거나 공통어가 없는 요소에 가중치 0.3으로 추가합니다."),
        ("Fixed synonym", "원래 검색어의 가중치는 1.0, 고정 동의어의 가중치는 0.5입니다."),
        ("The base candidates", "전체 아이디어 목록(ALL)은 각 요소 목록의 역순위 합산(k=60)으로 구성합니다."),
        ("ALL and the per-element", "전체 및 요소별 목록은 실행한 US·KR 경로의 결과를 교차 배치합니다."),
        ("The evidence matrix", "이 표는 최종 전체 목록(요소가 하나이면 그 요소의 목록)을 다룹니다. 나머지 후보는 원본 차트를 참조하십시오."),
        ("Citation expansion", "로컬 인용문헌 표가 없어 인용문헌을 확장하지 않았습니다."),
        ("The US lane", "선택한 관할에서 US 검색을 실행하지 않았습니다."),
        ("The KR (KIPRIS) lane", "선택한 관할에서 KR(KIPRIS) 검색을 실행하지 않았습니다."),
        ("KR lane:", "KR 검색은 KIPRIS Plus getWordSearch를 사용하며 설정에 따라 검색어 쌍과 IPC를 적용합니다. 월 한도는 980회입니다."),
        ("US classification", "색인에 검색 가능한 cpc_subclass 필드가 없어 US 분류 검색을 실행하지 않았습니다."),
        ("The date cutoff", "US는 청구항 색인 또는 인용문헌 표, KR은 KIPRIS 검색 결과의 공개일을 사용합니다. 기준일이 있고 공개일을 모르면 검색 후보에서 제외합니다."),
        ("Offline:", "--offline: 청구항과 날짜는 로컬 색인만 사용했습니다."),
        ("User-supplied references", "사용자 지정 문헌은 검색 순위에 포함하지 않습니다. 조회할 수 없거나 기준일 이후인 문헌도 표시하며, KIPRIS 출원 단위 청구항의 공개 단계는 확인하지 않았습니다."),
        ("The date filter stopped", "요소별 청구항 색인 조회 한도에 도달해 --top보다 적은 후보를 표시할 수 있습니다."),
        ("Jurisdiction EP", "요청한 EP 검색은 이 버전에서 제공하지 않습니다."),
        ("EP was not searched", "이 버전에는 EP 검색이 없어 EP는 검색하지 않았습니다."),
        ("No Korean search words", "KR 검색에 쓸 한국어 낱말이 없는 요소가 있어 그 요소는 KIPRIS에 묻지 않았습니다. 원본 차트의 not_searched를 확인하십시오."),
        ("No English search terms", "영어 검색어가 없는 요소가 있습니다. US 색인은 영어만 찾으므로 그 요소의 빈 결과는 검색 결과가 아닙니다."),
        ("Claims could not be read", "일부 후보는 청구항을 읽지 못해 비교하지 못했습니다. 기준일이 있으면 공개일을 모르는 후보는 빠졌습니다."),
        ("The KR lane needs", "KR 검색에 네트워크가 필요해 --offline에서 건너뛰었습니다."),
        ("Only the first", "요소 수 한도를 넘어 뒤쪽 일부 요소를 잘랐습니다. 원본 계획을 확인하십시오."),
        ("Claim numbers", "청구항 번호가 1부터 이어지지 않습니다. 종속 관계는 적힌 번호대로 읽었습니다."),
    ];
    NOTES
        .iter()
        .find_map(|(prefix, korean)| line.starts_with(prefix).then_some(*korean))
        .unwrap_or_else(|| {
            if line.starts_with("이 사례에는") {
                line
            } else {
                "원본 차트(chart.json)에 번역하지 않은 검색 참고사항이 있습니다."
            }
        })
}

const AGENT: &str = "에이전트 채록 · patgr 미수집";

fn read_level(case: &Case, c: &super::search::Candidate) -> ReadLevel {
    if c.claims_text.is_some()
        || evidence_label(case, &c.id) == AGENT
        || case
            .answers
            .matches
            .iter()
            .flatten()
            .any(|row| row.reference == c.id && row.quote.is_some())
    {
        ReadLevel::Claims
    } else {
        c.read
    }
}

fn evidence_label<'a>(case: &'a Case, id: &str) -> &'a str {
    case.references
        .iter()
        .find(|r| r.snapshot.source.id == id && r.snapshot.source.claims.is_some())
        .map_or("—", |r| {
            if r.snapshot.source.provider == "agent" {
                AGENT
            } else {
                &r.snapshot.source.provider
            }
        })
}

fn reported_reference(case: &Case, id: &str) -> bool {
    case.answers
        .agent_search
        .as_ref()
        .and_then(|s| s.candidates.iter().find(|c| c.id == id))
        .is_none_or(|c| read_level(case, c) != ReadLevel::Unread)
}

fn decision(case: &Case, out: &mut String) {
    out.push_str("\n## 먼저 볼 판단\n\n");
    let answer = case.answers.difference.as_ref();
    let closest = answer.and_then(|d| d.closest_reference.as_deref());
    let _ = writeln!(
        out,
        "- 가장 가까운 비교 문헌: {}{}",
        cell(closest.unwrap_or("미확인")),
        if closest.is_some_and(|id| evidence_label(case, id) == AGENT) {
            " (에이전트 채록 · patgr 미수집)"
        } else {
            ""
        }
    );
    let mut differences = answer
        .into_iter()
        .flat_map(|a| &a.differences)
        .filter(|d| known_feature(case, &d.element))
        .peekable();
    if differences.peek().is_some() {
        for d in differences {
            let element = case
                .elements
                .iter()
                .find(|e| e.id == d.element)
                .map_or(d.element.as_str(), |e| e.text.as_str());
            let _ = writeln!(out, "- 남은 차이: {} — {}", cell(element), cell(&d.effect));
        }
    } else {
        out.push_str("- 남은 차이: 기록 없음.\n");
    }
    for id in super::steps::unclaimed_differences(case)
        .into_iter()
        .filter(|id| known_feature(case, id))
    {
        let element = case
            .elements
            .iter()
            .find(|e| e.id == id)
            .map_or(id, |e| e.text.as_str());
        let in_claim = case
            .answers
            .claims
            .iter()
            .flatten()
            .flat_map(|c| &c.limitations)
            .any(|l| matches!(&l.source,Some(LimitationSource::Element{id:source}) if source==id));
        let placement = if in_claim {
            "종속항에만 반영됨"
        } else {
            "어떤 청구항에도 반영되지 않음"
        };
        let _ = writeln!(
            out,
            "- **독립항 반영 여부 결정 ({})**: {} — {placement}. 독립항에 넣을지 확인하십시오.",
            cell(id),
            cell(element)
        );
    }
    if let Some(scope) = &case.answers.claim_scope {
        let _ = writeln!(
            out,
            "- 상위 기능: {}\n- 선행문헌 대조: {}",
            cell(&scope.function),
            cell(&scope.reference_check)
        );
        for r in &scope.rejected {
            let provenance = if evidence_label(case, &r.reference) == AGENT {
                " · 에이전트 채록 · patgr 미수집"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "- 채택하지 않은 넓은 표현: {} — {}{provenance}: {}",
                cell(&r.wording),
                cell(&r.reference),
                cell(&r.reason)
            );
        }
    }
    development(case, out);
    let mut unanswered = case
        .answers
        .questions
        .iter()
        .flatten()
        .filter(|q| q.answer.as_deref().is_none_or(|s| s.trim().is_empty()))
        .peekable();
    if unanswered.peek().is_none() {
        out.push_str("- 미답변 질문: 기록 없음.\n");
    }
    for q in unanswered {
        let _ = writeln!(out, "- 미답변 질문: {}", cell(&q.question));
    }
    out.push_str("\n**미검토 근접 문헌** (청구항 또는 공개번호 미확인)\n\n");
    let mut near = case
        .answers
        .agent_search
        .iter()
        .flat_map(|s| &s.candidates)
        .filter(|c| {
            c.needs_review() && (c.id_note.is_some() || read_level(case, c) != ReadLevel::Claims)
        })
        .peekable();
    if near.peek().is_none() {
        out.push_str("- 해당 후보 없음.\n");
    }
    for c in near {
        let _ = writeln!(
            out,
            "- {} — {}{}",
            cell(&c.id),
            cell(&c.reason),
            c.id_note
                .as_ref()
                .map_or(String::new(), |note| format!(" ({})", cell(note)))
        );
    }
}

fn development(case: &Case, out: &mut String) {
    let Some(dev) = &case.development else { return };
    out.push_str("\n### 개발 후보와 선택\n\n");
    if develop::finished_without_difference(case) {
        out.push_str("근거가 있는 차이점이 남지 않아 청구항을 작성하지 않습니다. 시도한 후보는 아래와 같습니다.\n\n");
    }
    if dev.candidates.is_empty() {
        out.push_str("- 기록한 개발 후보 없음.\n");
    } else {
        out.push_str("| 후보 | 변경 제안 · 출처 | 비교 판단 | 가장 가까운 문헌·인용 | 확인 시험 |\n|---|---|---|---|---|\n");
        for c in &dev.candidates {
            let chosen = dev
                .decision
                .as_ref()
                .and_then(|d| d.accepted.iter().find(|a| a.candidate == c.id));
            let status = if c.blocked {
                "기존 문헌에 있음".into()
            } else if let Some(a) = chosen {
                format!("선택 ({})", cell(&a.element))
            } else if dev.decision.is_some() {
                "미선택".into()
            } else {
                "선택 전".into()
            };
            let origin = match &c.source {
                Origin::Disclosure { quote } => format!("발명 설명 인용: {}", cell(quote)),
                Origin::AgentProposal => "AI 제안".into(),
            };
            let provenance = if develop::source_is_agent(case, &c.nearest.reference) {
                " · 에이전트 채록 · patgr 미수집"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "| {} ({status}) | {} · {origin} | {} | {} 청구항 {}{provenance}: {} | {} |",
                cell(&c.id),
                cell(&c.change),
                cell(&c.reason),
                cell(&c.nearest.reference),
                c.nearest.claim,
                cell(&c.nearest.quote),
                cell(&c.test)
            );
        }
    }
    if let Some(note) = dev.decision.as_ref().and_then(|d| d.note.as_deref()) {
        let _ = writeln!(out, "\n- 선택자 확인 기록: {}", cell(note));
    }
    out.push_str("\n[한국 지식재산처 안내](https://www.kipo.go.kr/ko/kpoBultnDetail.do?ntatcSeq=20927&aprchId=BUT0000029)에 따르면 AI는 발명자로 기재할 수 없으므로, AI가 제안한 부분과 사람이 기여한 부분을 변리사에게 알리고 발명자를 확인하십시오.\n\n");
}

pub(super) fn markdown(case: &Case, errors: &[Issue], warnings: &[Issue]) -> String {
    let mut out = String::from("# 특허 초안 검토\n\n**비공개 · 출원 전 내부 검토용.** 특허성 판단이나 출원용 명세서를 대신하지 않습니다. 인용은 저장된 청구항과 대조한 것이며, 기술적 판단과 검색 범위는 별도 검토가 필요합니다.\n");
    if !errors.is_empty() && !develop::finished_without_difference(case) {
        out.push_str("\n**검토용 — 아래 미완료 단계 또는 오류를 먼저 해결하십시오.**\n");
    }
    decision(case, &mut out);
    let _ = writeln!(
        out,
        "\n원문 해시: `{}` · 기준일: {}\n",
        case.input_hash,
        case.cutoff.as_deref().unwrap_or("지정하지 않음")
    );
    if case.cutoff.is_none() {
        out.push_str("공개일을 출원·우선일과 대조하지 않았습니다.\n");
    }
    out.push_str("\n## 발명 요소\n\n| 요소 | 구분 | 내용 | 원문 근거 |\n|---|---|---|---|\n");
    for (i, e) in case.elements.iter().enumerate() {
        let quotes = case.element_quotes.get(i).map_or(String::new(), |q| {
            q.iter().map(|s| cell(s)).collect::<Vec<_>>().join(" / ")
        });
        let kind = if e.kind == crate::chart::ElementKind::Problem {
            "배경(문제)"
        } else {
            "기술 특징"
        };
        let _ = writeln!(
            out,
            "| {} | {kind} | {} | {} |",
            cell(&e.id),
            cell(&e.text),
            quotes
        );
    }
    out.push_str("\n## 문헌 및 공개일\n\n| 문헌 | 출처 | 공개일 | 기준일 비교 | 수집 경로 | 청구항 |\n|---|---|---|---|---|---|\n");
    for r in &case.references {
        let source = &r.snapshot.source;
        if r.search_only && !reported_reference(case, &source.id) {
            continue;
        }
        let date_check = match r.date_check(case.cutoff.as_deref()) {
            "before_date" => "기준일 이전",
            "not_before_date" => "기준일 이후 또는 당일 · 비교 제외",
            "unknown" => "공개일 미확인 · 비교 제외",
            _ => "기준일 미지정",
        };
        let claim_status = if r.comparable(case.cutoff.as_deref()) {
            "비교 대상"
        } else {
            "비교 제외"
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} ({}) |",
            cell(&source.id),
            if source.provider == "agent" {
                AGENT
            } else {
                &source.provider
            },
            source.publication_date.as_deref().unwrap_or("미확인"),
            date_check,
            if r.supplied_by_user {
                "사용자 지정"
            } else if r.search_only {
                "에이전트 검색"
            } else {
                "검색 차트"
            },
            claim_status,
            cell(&r.claims_fetch)
        );
    }
    for r in &case.references {
        let s = &r.snapshot.source;
        if let Some(a) = s.claim_details.as_ref().and_then(|d| d.agent.as_ref()) {
            let _ = writeln!(
                out,
                "\n- {} ({AGENT}): 청구항 출처 <{}> · 채록 시각 {} · 공개일 출처 <{}>",
                cell(&s.id),
                cell(&a.url),
                cell(s.claims_source_at.as_deref().unwrap_or_default()),
                cell(&a.date_url)
            );
        }
    }
    out.push_str("\n## 요소별 문헌 비교\n\n| 요소 | 문헌 | 판정 | 청구항 | 저장 문구 인용 | 이유 | 청구항 출처 |\n|---|---|---|---|---|---|---|\n");
    for row in case.answers.matches.iter().flatten() {
        if !known_feature(case, &row.element) {
            continue;
        }
        if case
            .references
            .iter()
            .any(|r| r.search_only && r.snapshot.source.id == row.reference)
            && !reported_reference(case, &row.reference)
        {
            continue;
        }
        let status = if !case.comparable(&row.reference) {
            "비교 제외"
        } else {
            match row.status {
                Disclosure::Disclosed => "개시",
                Disclosure::Partial => "일부 개시",
                Disclosure::Missing => "검토 범위에서 미확인",
            }
        };
        let source = case
            .references
            .iter()
            .find(|r| r.snapshot.source.id == row.reference)
            .map(|r| &r.snapshot.source);
        let language = row
            .quote_language
            .as_deref()
            .or_else(|| source.and_then(crate::chart::Source::primary_claim_language));
        let quote = row.quote.as_deref().and_then(|q| {
            let n = row.claim?;
            let claims = source?.claims_in(row.quote_language.as_deref())?;
            crate::chart::quote_hash(claims, n, q)?;
            Some(if let Some(lang) = language {
                format!("[{}] {}", cell(lang), cell(q))
            } else {
                cell(q)
            })
        });
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} |",
            cell(&row.element),
            cell(&row.reference),
            status,
            row.claim.map(|n| n.to_string()).unwrap_or_default(),
            quote.as_deref().unwrap_or("—"),
            cell(&row.reason),
            evidence_label(case, &row.reference)
        );
    }
    out.push_str("\n## 차이점과 기술 효과\n\n");
    if let Some(answer) = &case.answers.difference {
        let _ = writeln!(
            out,
            "가장 가까운 비교 문헌: {}\n",
            cell(answer.closest_reference.as_deref().unwrap_or("미확인"))
        );
        out.push_str("| 요소 | 기술 효과 | 근거 |\n|---|---|---|\n");
        for d in answer
            .differences
            .iter()
            .filter(|d| known_feature(case, &d.element))
        {
            let basis = match &d.basis {
                Basis::Idea { quote } => format!("발명 메모: {}", cell(quote)),
                Basis::Developed { candidate } => format!(
                    "선택자가 실시 가능하다고 확인한 개발 후보 {}",
                    cell(candidate)
                ),
                Basis::PersonAnswer { question, answer } => format!(
                    "사용자 답변(작성자 기록): {} → {}",
                    cell(question),
                    cell(answer)
                ),
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                cell(&d.element),
                cell(&d.effect),
                basis
            );
        }
        if answer.differences.is_empty() {
            out.push_str("\n입증 근거가 있는 차이점을 기록하지 않았습니다.\n");
        }
    }
    out.push_str("\n## 질문과 답변\n\n");
    for q in case.answers.questions.iter().flatten() {
        let _ = writeln!(
            out,
            "- {} {} — {}",
            cell(&q.id),
            cell(&q.question),
            cell(q.answer.as_deref().unwrap_or("【확인 필요】"))
        );
    }
    if case.answers.questions.as_ref().is_some_and(Vec::is_empty) {
        out.push_str("기록한 질문 없음.\n");
    }
    out.push_str("\n## 청구항 초안과 근거\n");
    for claim in case.answers.claims.iter().flatten() {
        let _ = writeln!(out, "\n### 【청구항 {}】\n", claim.number);
        for limitation in &claim.limitations {
            let source = match &limitation.source {
                Some(LimitationSource::Element { id }) => format!("발명 요소 {}", cell(id)),
                Some(LimitationSource::AnsweredQuestion { id }) => {
                    format!("질문 답변 {}", cell(id))
                }
                None => "근거 없음".into(),
            };
            let _ = writeln!(out, "- {} — {}", cell(&limitation.text), source);
        }
    }
    out.push_str("\n## 청구항 점검 및 미완료 항목\n\n");
    if errors.is_empty() && warnings.is_empty() {
        out.push_str("자동 점검에서 발견한 오류·경고 없음.\n");
    }
    for (kind, issues) in [("오류", errors), ("경고", warnings)] {
        for issue in issues {
            let _ = writeln!(
                out,
                "- {kind} `{}`: {}",
                cell(&issue.location),
                cell(&issue.message)
            );
        }
    }
    out.push_str("\n## 실행한 검색과 미검토 범위\n\n");
    if case.search["ran"] == true {
        let _ = writeln!(
            out,
            "- 가져온 차트 검색: {}.",
            cell(case.search["route"].as_str().unwrap_or("미확인")),
        );
        if let Some(time) = case.search["envelope_time"].as_str() {
            let _ = writeln!(out, "- 검색 결과 기록 시각: {}.", cell(time));
        } else {
            let _ = writeln!(
                out,
                "- 검색 실행 시각은 차트에 없음. 차트 파일 수정 시각: {}.",
                cell(case.search["chart_mtime"].as_str().unwrap_or("미확인"))
            );
        }
        let _ = writeln!(
            out,
            "- 검색 범위 및 옵션: {}.",
            cell(&case.search["options"].to_string())
        );
        if !case.search["citations"].is_null() {
            let _ = writeln!(
                out,
                "- 인용문헌 확장 결과: {}.",
                cell(&case.search["citations"].to_string())
            );
        }
        for row in case.search["queries"].as_array().into_iter().flatten() {
            let _ = writeln!(
                out,
                "- {} 검색어: {}",
                cell(row["element"].as_str().unwrap_or("?")),
                cell(&row["terms"].to_string())
            );
        }
    } else if case
        .answers
        .agent_search
        .as_ref()
        .is_none_or(|s| s.queries.is_empty())
    {
        out.push_str("- 실행한 검색 기록 없음.\n");
    }
    if let Some(search) = &case.answers.agent_search {
        let _ = writeln!(
            out,
            "\n### 에이전트 검색 기록\n\n- 종료 이유: {}\n",
            cell(&search.stop_reason)
        );
        if !search.queries.is_empty() {
            out.push_str("| 차수 | 시각 | 엔진 | 언어 | 경로 | 검색어 또는 문헌 ID |\n|---|---|---|---|---|---|\n");
            for q in &search.queries {
                let kind = match q.kind {
                    Kind::Query => "키워드·분류",
                    Kind::Backward => "후방 인용",
                    Kind::Forward => "전방 인용",
                };
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {kind} | {} |",
                    q.round,
                    cell(&q.at),
                    cell(&q.engine),
                    cell(&q.language),
                    cell(&q.text)
                );
            }
        }
        out.push_str("\n**실행하지 않은 엔진**\n\n");
        if search.not_searched.is_empty() {
            out.push_str("- 별도로 기록되지 않음.\n");
        }
        for e in &search.not_searched {
            let _ = writeln!(out, "- {}: {}", cell(&e.engine), cell(&e.reason));
        }
        out.push_str("\n**청구항 또는 요약을 읽은 후보**\n\n| 문헌 | 처음 발견한 차수 | 읽은 범위 | 상태 | 판단 근거 | 청구항 출처 |\n|---|---|---|---|---|---|\n");
        let mut unread = 0;
        for c in &search.candidates {
            let read = match read_level(case, c) {
                ReadLevel::Unread => {
                    unread += 1;
                    continue;
                }
                ReadLevel::Abstract => "요약",
                ReadLevel::Claims => "청구항",
            };
            let state = if c.restored {
                "제외 후 복원"
            } else if c.decision == Decision::Kept {
                "유지"
            } else {
                "제외"
            };
            let _ = writeln!(
                out,
                "| {} | {} | {read} | {state} | {}{} | {} |",
                cell(&c.id),
                c.round,
                cell(&c.reason),
                c.id_note
                    .as_ref()
                    .map_or(String::new(), |note| format!(" ({})", cell(note))),
                evidence_label(case, &c.id)
            );
        }
        let _=writeln!(out,"\n- 청구항·요약을 읽지 않은 후보 {unread}건: 전체 ID와 사유는 case.json에 보관했습니다.\n");
    }
    for key in ["not_checked", "warnings"] {
        for line in case.search[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
        {
            if line.starts_with("이 사례에는 검색 차트가 없습니다")
                && case
                    .answers
                    .agent_search
                    .as_ref()
                    .is_some_and(|s| !s.queries.is_empty())
            {
                continue;
            }
            let _ = writeln!(out, "- {}", cell(search_note(line)));
        }
    }
    out.push_str("- 비교하지 못한 문헌, 비특허문헌, 출원 경로·법적 예외 및 문헌 결합 가능성은 별도 검토가 필요합니다.\n- 도면 출력은 블록도·흐름도입니다. 기계적 정투상·단면·치수 도면이 필요한 경우 사람이 별도로 작성해야 합니다. HWPX가 특허로용 명세서작성기에서 열리는지와 HLZ 변환은 별도 확인이 필요합니다.\n\n## 사람이 확인할 다음 단계\n\n1. 변리사와 기술 내용, 청구범위, 선행기술 및 출원 기한 검토\n2. 특허로 출원인 코드와 인증서 확인\n3. 명세서와 도면을 준비한 뒤 명세서작성기에서 파일을 열어 점검 및 HLZ 생성\n4. 특허로에서 수수료 확인·납부 및 제출\n");
    out
}
