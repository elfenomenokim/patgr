//! Plain OWPML archive; the same form blocks drive Markdown and Hangul output.
use super::{
    drawing::{pixels, FigureImage},
    spec::{english_title, korean_title, Abstract, Effects, Spec},
    steps::DraftClaim,
    xml,
};
use crate::error::{Error, Result};
use std::{
    fmt::Write as _,
    io::{Cursor, Write as _},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const HP: &str = "http://www.hancom.co.kr/hwpml/2011/paragraph";
const HC: &str = "http://www.hancom.co.kr/hwpml/2011/core";
const HH: &str = "http://www.hancom.co.kr/hwpml/2011/head";
const OPF: &str = "http://www.idpf.org/2007/opf/";
const DOCUMENT_KIND: &str = "SD00000001|hlz";

pub(super) enum Block {
    Heading(String, bool), // second value: start a page before the heading
    Paragraph(String),
    Numbered(usize, String),
    Figure(u32),
}

fn drawing_prefix(number: u32) -> String {
    // Korean cardinal endings: 영·일·삼·육·칠·팔 and the round-number suffixes have 받침.
    let particle = if matches!(number % 10, 0 | 1 | 3 | 6 | 7 | 8) {
        "은"
    } else {
        "는"
    };
    format!("도 {number}{particle} ")
}

pub(super) fn blocks(
    spec: &Spec,
    claims: &[DraftClaim],
    abstract_: &Abstract,
    citations: &[String],
) -> Vec<Block> {
    // §5.1.1: the named headings for an invention (not a utility model).
    let head = |s: &str| Block::Heading(format!("【{s}】"), false);
    let para = |s: &str| Block::Paragraph(s.to_owned());
    let title = format!("{}{{{}}}", spec.title.trim(), spec.title_en.trim());
    let mut out = vec![head("발명의 설명"), head("발명의 명칭"), para(&title)];
    let mut index = 0;
    let mut numbered = |out: &mut Vec<Block>, s: &str| {
        for line in s.lines().map(str::trim).filter(|p| !p.is_empty()) {
            index += 1;
            out.push(Block::Numbered(index, line.to_owned()));
        }
    };
    for (heading, text) in [
        ("기술분야", &spec.field),
        ("발명의 배경이 되는 기술", &spec.background),
    ] {
        out.push(head(heading));
        numbered(&mut out, text);
    }
    if !citations.is_empty() {
        out.extend([head("선행기술문헌"), head("특허문헌")]);
        for citation in citations {
            numbered(&mut out, citation);
        }
    }
    out.extend([head("발명의 내용"), head("해결하려는 과제")]);
    numbered(&mut out, &spec.problem);
    out.push(head("과제의 해결 수단"));
    numbered(&mut out, &spec.solution);
    // §5.1.1: the means and each narrower option follow the stored claim text.
    for c in claims {
        numbered(
            &mut out,
            &format!("청구항 {}의 구성: {}", c.number, c.rendered()),
        );
    }
    out.push(head("발명의 효과"));
    match &spec.effects {
        Effects::Legacy(text) => numbered(&mut out, text),
        Effects::Linked(links) => {
            for e in links {
                numbered(
                    &mut out,
                    &format!(
                        "청구항 {}의 ‘{}’ 구성에 따른 효과는 다음과 같다. {}",
                        e.claim, e.feature, e.text
                    ),
                );
            }
        }
    }
    out.push(head("도면의 간단한 설명"));
    for fig in &spec.figures {
        numbered(
            &mut out,
            &format!("{}{}", drawing_prefix(fig.number), fig.description.trim()),
        );
    }
    out.push(head("발명을 실시하기 위한 구체적인 내용"));
    for p in &spec.detail {
        numbered(&mut out, p);
    }
    if !spec.numerals.is_empty() {
        out.push(head("부호의 설명"));
    }
    for n in &spec.numerals {
        numbered(&mut out, &format!("{}: {}", n.number, n.part));
    }
    // On the native print path, keep the claims together instead of spilling a
    // line onto a nearly empty page immediately before the abstract.
    out.push(Block::Heading("【청구범위】".into(), true));
    for claim in claims {
        out.push(head(&format!("청구항 {}", claim.number)));
        out.push(Block::Paragraph(claim.rendered()));
    }
    // §§5.1.2–3: one representative figure number; one drawing on each page.
    out.push(Block::Heading("【요약서】".into(), true));
    out.push(head("요약"));
    out.extend(abstract_.summary.lines().map(para));
    out.push(head("대표도"));
    out.push(para(&format!("도 {}", abstract_.representative_figure)));
    out.push(Block::Heading("【도면】".into(), true));
    for (i, fig) in spec.figures.iter().enumerate() {
        out.push(Block::Heading(format!("【도 {}】", fig.number), i > 0));
        out.push(Block::Figure(fig.number));
    }
    out
}

pub(super) fn markdown(blocks: &[Block]) -> String {
    let mut out = String::from("> 【0001】 형식의 문단 번호는 검토용입니다. HWPX에는 번호를 넣지 않으며, 명세서작성기가 변환할 때 문단 번호를 부여합니다.\n\n");
    for block in blocks {
        match block {
            Block::Heading(text, _) => {
                let _ = writeln!(out, "## {text}\n");
            }
            Block::Paragraph(text) => {
                let _ = writeln!(out, "{text}\n");
            }
            Block::Numbered(index, text) => {
                let _ = writeln!(out, "【{index:04}】 {text}\n");
            }
            Block::Figure(n) => {
                let _ = writeln!(out, "![도 {n}](도-{n}.svg)\n");
            }
        }
    }
    out
}

fn header() -> String {
    // §5.1.1: one 12 pt black character style and 280% leading. HWPUNIT is 1/7200 inch.
    let mut out = format!(
        r#"{XML}<hh:head xmlns:hh="{HH}" xmlns:hc="{HC}" version="1.5" secCnt="1"><hh:beginNum page="1" footnote="1" endnote="1" pic="1" tbl="1" equation="1"/><hh:refList><hh:fontfaces itemCnt="7">"#
    );
    for lang in [
        "HANGUL", "LATIN", "HANJA", "JAPANESE", "OTHER", "SYMBOL", "USER",
    ] {
        let _ = write!(
            out,
            r#"<hh:fontface lang="{lang}" fontCnt="1"><hh:font id="0" face="함초롬바탕" type="TTF" isEmbedded="0"/></hh:fontface>"#
        );
    }
    out.push_str(r##"</hh:fontfaces><hh:borderFills itemCnt="1"><hh:borderFill id="1" threeD="0" shadow="0" centerLine="NONE" breakCellSeparateLine="0"><hh:slash type="NONE" Crooked="0" isCounter="0"/><hh:backSlash type="NONE" Crooked="0" isCounter="0"/>"##);
    for side in ["left", "right", "top", "bottom"] {
        let _ = write!(
            out,
            r##"<hh:{side}Border type="NONE" width="0.1 mm" color="#000000"/>"##
        );
    }
    out.push_str(r##"<hh:diagonal type="SOLID" width="0.1 mm" color="#000000"/></hh:borderFill></hh:borderFills><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1200" textColor="#000000" shadeColor="none" useFontSpace="0" useKerning="0" symMark="NONE" borderFillIDRef="1">"##);
    for (name, v) in [
        ("fontRef", 0),
        ("ratio", 100),
        ("spacing", 0),
        ("relSz", 100),
        ("offset", 0),
    ] {
        let _ = write!(
            out,
            r#"<hh:{name} hangul="{v}" latin="{v}" hanja="{v}" japanese="{v}" other="{v}" symbol="{v}" user="{v}"/>"#
        );
    }
    out.push_str(r##"<hh:underline type="NONE" shape="SOLID" color="#000000"/><hh:strikeout shape="NONE" color="#000000"/><hh:outline type="NONE"/><hh:shadow type="NONE" color="#C0C0C0" offsetX="0" offsetY="0"/></hh:charPr></hh:charProperties><hh:tabProperties itemCnt="1"><hh:tabPr id="0" autoTabLeft="0" autoTabRight="0"/></hh:tabProperties><hh:paraProperties itemCnt="2">"##);
    for id in 0..=1 {
        let _ = write!(
            out,
            r#"<hh:paraPr id="{id}" tabPrIDRef="0" condense="0" fontLineHeight="0" snapToGrid="0" suppressLineNumbers="1" checked="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:heading type="NONE" idRef="0" level="0"/><hh:breakSetting breakLatinWord="KEEP_WORD" breakNonLatinWord="KEEP_WORD" widowOrphan="0" keepWithNext="{id}" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/><hh:autoSpacing eAsianEng="0" eAsianNum="0"/><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="280" unit="HWPUNIT"/><hh:border borderFillIDRef="1" offsetLeft="0" offsetRight="0" offsetTop="0" offsetBottom="0" connect="0" ignoreMargin="0"/></hh:paraPr>"#
        );
    }
    out.push_str(r#"</hh:paraProperties><hh:styles itemCnt="1"><hh:style id="0" type="PARA" name="바탕글" engName="Normal" paraPrIDRef="0" charPrIDRef="0" nextStyleIDRef="0" langID="1042" lockForm="0"/></hh:styles></hh:refList><hh:compatibleDocument targetProgram="HWP201X"/></hh:head>"#);
    out
}

const fn units(mm: u32) -> u32 {
    (mm * 36_000 + 63) / 127
}

fn section_setup() -> String {
    let (w, h, left, right, top, bottom, foot) = (
        units(210),
        units(297),
        units(25),
        units(20),
        units(40),
        units(20),
        units(10),
    );
    // §5.1.1: portrait A4, 40/25/20/20 mm and centered decimal page numbers.
    format!(
        r#"<hp:secPr id="" textDirection="HORIZONTAL" spaceColumns="1134" tabStop="8000" outlineShapeIDRef="0" memoShapeIDRef="0" masterPageCnt="0"><hp:grid lineGrid="0" charGrid="0" wonggojiFormat="0"/><hp:startNum pageStartsOn="BOTH" page="0" pic="0" tbl="0" equation="0"/><hp:visibility hideFirstHeader="0" hideFirstFooter="0" hideFirstMasterPage="0" border="SHOW_ALL" fill="SHOW_ALL" hideFirstPageNum="0" hideFirstEmptyLine="0" showLineNumber="0"/><hp:lineNumberShape restartType="0" countBy="0" distance="0" startNumber="0"/><hp:pagePr landscape="WIDELY" width="{w}" height="{h}" gutterType="LEFT_ONLY"><hp:margin header="{foot}" footer="{foot}" gutter="0" left="{left}" right="{right}" top="{top}" bottom="{bottom}"/></hp:pagePr></hp:secPr><hp:ctrl><hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="1" sameSz="1" sameGap="0"/></hp:ctrl><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar=""/></hp:ctrl>"#
    )
}

fn picture(out: &mut String, fig: &FigureImage) {
    let (w, h, n) = (units(fig.width_mm), units(fig.height_mm), fig.number);
    let id = 1000 + n;
    // §5.1.3: embed the full picture. Hancom's source rectangle uses native
    // pixels at 75 HWPUNIT/px (96 dpi); its display bounds use physical mm.
    // Using the display bounds for both visibly crops the 300 dpi raster.
    let (src_w, src_h) = (pixels(fig.width_mm) * 75, pixels(fig.height_mm) * 75);
    let _ = write!(
        out,
        r#"<hp:pic id="{id}" zOrder="0" numberingType="NONE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" instid="{id}" reverse="0"><hp:offset x="0" y="0"/><hp:orgSz width="{w}" height="{h}"/><hp:curSz width="0" height="0"/><hp:flip horizontal="0" vertical="0"/><hp:rotationInfo angle="0" centerX="0" centerY="0" rotateimage="0"/><hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:scaMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></hp:renderingInfo><hc:img binaryItemIDRef="image{n}" bright="0" contrast="0" effect="REAL_PIC" alpha="0"/><hp:imgRect><hc:pt0 x="0" y="0"/><hc:pt1 x="{w}" y="0"/><hc:pt2 x="{w}" y="{h}"/><hc:pt3 x="0" y="{h}"/></hp:imgRect><hp:imgClip left="0" right="{src_w}" top="0" bottom="{src_h}"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:imgDim dimwidth="{src_w}" dimheight="{src_h}"/><hp:effects/><hp:sz width="{w}" widthRelTo="ABSOLUTE" height="{h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="0" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:shapeComment>도 {n}</hp:shapeComment></hp:pic>"#
    );
}

fn section(blocks: &[Block], figures: &[FigureImage]) -> String {
    let mut body = format!(
        r#"{XML}<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="{HP}" xmlns:hc="{HC}">"#
    );
    for (i, block) in blocks.iter().enumerate() {
        let p = u8::from(matches!(block, Block::Heading(..)));
        let brk = u8::from(matches!(block, Block::Heading(_, true)));
        let _ = write!(
            body,
            r#"<hp:p id="{i}" paraPrIDRef="{p}" styleIDRef="0" pageBreak="{brk}" columnBreak="0" merged="0"><hp:run charPrIDRef="0">"#
        );
        if i == 0 {
            body.push_str(&section_setup());
        }
        match block {
            Block::Heading(s, _) | Block::Paragraph(s) | Block::Numbered(_, s) => {
                let _ = write!(body, "<hp:t>{}</hp:t>", xml(s));
            }
            Block::Figure(n) => {
                picture(
                    &mut body,
                    figures
                        .iter()
                        .find(|f| f.number == *n)
                        .expect("validated figure"),
                );
                body.push_str("<hp:t/>");
            }
        }
        body.push_str("</hp:run></hp:p>");
    }
    body.push_str("</hs:sec>");
    body
}

/// Validate the exact XML parts that will be packed, not the input answers.
fn preflight(package: &str, section: &str, figures: &[FigureImage]) -> Result<()> {
    let error = |message: &'static str| Error::new("hwpx_preflight", message);
    let package =
        roxmltree::Document::parse(package).map_err(|_| error("Invalid content.hpf XML."))?;
    let mut description = package.descendants().filter(|n| {
        n.has_tag_name((OPF, "meta"))
            && n.attribute("name") == Some("description")
            && n.parent()
                .is_some_and(|p| p.has_tag_name((OPF, "metadata")))
    });
    if !description
        .next()
        .is_some_and(|n| n.attribute("content") == Some("text") && n.text() == Some(DOCUMENT_KIND))
        || description.next().is_some()
    {
        return Err(error(
            "MOIP-Editor document kind: missing or invalid description metadata.",
        ));
    }
    let section =
        roxmltree::Document::parse(section).map_err(|_| error("Invalid section0.xml."))?;
    let paragraphs: Vec<String> = section
        .root_element()
        .children()
        .filter(|p| p.has_tag_name((HP, "p")))
        .map(|p| {
            p.descendants()
                .filter(|t| t.has_tag_name((HP, "t")))
                .filter_map(|t| t.text())
                .collect()
        })
        .collect();
    let lines: Vec<&str> = paragraphs.iter().map(|p| p.trim()).collect();
    if lines.iter().any(|line| {
        line.split('【')
            .skip(1)
            .filter_map(|s| s.split_once('】'))
            .any(|(id, _)| id.len() >= 4 && id.bytes().all(|b| b.is_ascii_digit()))
    }) {
        return Err(error(
            "E-201: The editor assigns paragraph numbers; remove literal paragraph identifiers.",
        ));
    }
    let heading = |label| lines.iter().position(|line| *line == label);
    let below = |label| heading(label).and_then(|i| lines.get(i + 1)).copied();
    if !below("【발명의 명칭】")
        .and_then(|line| line.split_once('{'))
        .is_some_and(|(ko, en)| korean_title(ko) && en.strip_suffix('}').is_some_and(english_title))
    {
        return Err(error(
            "E-266: The title must use Korean title{English title}.",
        ));
    }
    if !heading("【요약서】")
        .zip(heading("【요약】"))
        .is_some_and(|(form, summary)| form + 1 == summary)
    {
        return Err(error("E-245: 【요약서】 must come before 【요약】."));
    }
    if !figures
        .iter()
        .any(|fig| below("【대표도】") == Some(&format!("도 {}", fig.number)))
    {
        return Err(error(
            "E-242: The representative figure must name a drawing as 도 N.",
        ));
    }
    let layout = heading("【도면의 간단한 설명】")
        .zip(heading("【발명을 실시하기 위한 구체적인 내용】"))
        .zip(heading("【도면】"));
    let Some(((caption, detail), drawings)) =
        layout.filter(|((caption, detail), drawings)| caption < detail && detail < drawings)
    else {
        return Err(error(
            "E-232: Missing or misplaced drawing description or drawing section.",
        ));
    };
    let descriptions = &lines[caption + 1..detail];
    let figure_labels: Vec<_> = lines[drawings + 1..]
        .iter()
        .copied()
        .filter(|line| line.starts_with("【도 "))
        .collect();
    if lines[..drawings].iter().any(|line| line.contains("【도 "))
        || figure_labels.len() != figures.len()
        || figures.iter().any(|fig| {
            !descriptions.iter().any(|line| {
                line.strip_prefix(&drawing_prefix(fig.number))
                    .is_some_and(|text| !text.trim().is_empty())
            }) || !figure_labels.contains(&format!("【도 {}】", fig.number).as_str())
        })
    {
        return Err(error("E-232: Use plain 도 N은/는 descriptions and standalone 【도 N】 labels only in 【도면】."));
    }
    Ok(())
}

pub(super) fn archive(title: &str, blocks: &[Block], figures: &[FigureImage]) -> Result<Vec<u8>> {
    let mut package = format!(
        r#"{XML}<opf:package xmlns:opf="{OPF}" version="" unique-identifier="" id=""><opf:metadata><opf:title>{}</opf:title><opf:language>ko</opf:language><opf:meta name="creator" content="text">patgr</opf:meta><opf:meta name="description" content="text">{DOCUMENT_KIND}</opf:meta></opf:metadata><opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/><opf:item id="section0" href="Contents/section0.xml" media-type="application/xml"/><opf:item id="settings" href="settings.xml" media-type="application/xml"/>"#,
        xml(title)
    );
    for fig in figures {
        let n = fig.number;
        let _ = write!(
            package,
            r#"<opf:item id="image{n}" href="BinData/image{n}.png" media-type="image/png" isEmbeded="1"/>"#
        );
    }
    package.push_str(r#"</opf:manifest><opf:spine><opf:itemref idref="header" linear="yes"/><opf:itemref idref="section0" linear="yes"/></opf:spine></opf:package>"#);
    let version = format!(
        r#"{XML}<hv:HCFVersion xmlns:hv="http://www.hancom.co.kr/hwpml/2011/version" tagetApplication="WORDPROCESSOR" major="5" minor="1" micro="1" buildNumber="0" os="0" xmlVersion="1.5" application="patgr" appVersion="{}"/>"#,
        env!("CARGO_PKG_VERSION")
    );
    let container = format!(
        r#"{XML}<ocf:container xmlns:ocf="urn:oasis:names:tc:opendocument:xmlns:container"><ocf:rootfiles><ocf:rootfile full-path="Contents/content.hpf" media-type="application/hwpml-package+xml"/></ocf:rootfiles></ocf:container>"#
    );
    let settings = format!(
        r#"{XML}<ha:HWPApplicationSetting xmlns:ha="http://www.hancom.co.kr/hwpml/2011/app"><ha:CaretPosition listIDRef="0" paraIDRef="0" pos="0"/></ha:HWPApplicationSetting>"#
    );
    let section = section(blocks, figures);
    preflight(&package, &section, figures)?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let err =
        |name: &str| Error::with_message("hwpx_output", format!("Cannot write HWPX part {name}."));
    let mut file = |name: &str, data: &[u8]| -> Result<()> {
        zip.start_file(name, opts).map_err(|_| err(name))?;
        zip.write_all(data).map_err(|_| err(name))
    };
    // OWPML package mimetype is first and stored, without a BOM or newline.
    file("mimetype", b"application/hwp+zip")?;
    for (name, data) in [
        ("version.xml", version),
        ("META-INF/container.xml", container),
        ("settings.xml", settings),
        ("Contents/content.hpf", package),
        ("Contents/header.xml", header()),
        ("Contents/section0.xml", section),
    ] {
        file(name, data.as_bytes())?;
    }
    for fig in figures {
        file(&format!("BinData/image{}.png", fig.number), &fig.png)?;
    }
    Ok(zip.finish().map_err(|_| err("archive"))?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn test_figure(number: u32) -> FigureImage {
        FigureImage {
            number,
            width_mm: 164,
            height_mm: 148,
            png: vec![1],
            svg: String::new(),
            tiff: Vec::new(),
        }
    }

    fn test_blocks() -> Vec<Block> {
        let spec=serde_json::from_value(serde_json::json!({
            "title":"화분","title_en":"Flowerpot", "field":"화분의 급수 기술.", "background":"화분이다.",
            "prior_art":[],"problem":"물을 공급한다.","solution":"펌프를 쓴다.","effects":"물을 보낸다.",
            "figures":[{"number":1,"description":"화분의 블록도.\n저수조의 위치를 도시한다.","numerals":[10]}, {"number":2,"description":"급수 순서의 흐름도.","numerals":[10]}],
            "detail":["화분(10)에 물을 공급한다."],"numerals":[{"number":10,"part":"화분"}],"claim_terms":[]
        })).unwrap();
        blocks(
            &spec,
            &[],
            &Abstract {
                summary: "화분에 물을 공급한다.".into(),
                representative_figure: 2,
            },
            &[],
        )
    }

    fn rendered_parts() -> (String, String, [FigureImage; 2]) {
        let figures = [test_figure(1), test_figure(2)];
        let archive = archive("화분", &test_blocks(), &figures).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
        let mut part = |path| {
            let mut s = String::new();
            zip.by_name(path).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        (
            part("Contents/content.hpf"),
            part("Contents/section0.xml"),
            figures,
        )
    }

    #[test]
    fn moip_document_kind_metadata_avoids_type_dialog() {
        let (package, section, figures) = rendered_parts();
        let required = r#"<opf:meta name="description" content="text">SD00000001|hlz</opf:meta>"#;
        assert!(package.contains(required));
        let err = preflight(&package.replace(required, ""), &section, &figures).unwrap_err();
        assert_eq!(err.code, "hwpx_preflight");
        assert!(err.message.contains("document kind"));
    }

    #[test]
    fn e_201_paragraph_numbers_are_review_only() {
        let (package, section, figures) = rendered_parts();
        assert!(!section.contains("【0001】"));
        let bad = section.replace(
            "<hp:t>화분의 급수 기술.",
            "<hp:t>【0001】 화분의 급수 기술.",
        );
        assert!(preflight(&package, &bad, &figures)
            .unwrap_err()
            .message
            .contains("E-201"));
        let md = markdown(&test_blocks());
        assert!(md.contains("【0001】 화분의 급수 기술."));
        assert!(md.contains("명세서작성기가 변환할 때 문단 번호를 부여"));
    }

    #[test]
    fn e_232_descriptions_use_plain_drawing_numbers_and_particles() {
        let (package, section, figures) = rendered_parts();
        assert!(section.contains("도 1은 화분의 블록도."));
        assert!(section.contains("도 2는 급수 순서의 흐름도."));
        assert_eq!(section.matches("【도 1】").count(), 1);
        assert!(markdown(&test_blocks()).contains("【0006】 도 1은 화분의 블록도.\n\n【0007】 저수조의 위치를 도시한다.\n\n【0008】 도 2는 급수 순서의 흐름도."));
        for bad_caption in ["【도 1】 화분의 블록도.", "도 1는 화분의 블록도."] {
            let bad = section.replace("도 1은 화분의 블록도.", bad_caption);
            assert!(preflight(&package, &bad, &figures)
                .unwrap_err()
                .message
                .contains("E-232"));
        }
        assert_eq!(drawing_prefix(10), "도 10은 ");
        assert_eq!(drawing_prefix(12), "도 12는 ");
    }

    #[test]
    fn e_266_title_contains_the_english_title_in_braces() {
        let (package, section, figures) = rendered_parts();
        assert!(section.contains("화분{Flowerpot}"));
        for title in ["화분", "화분{화분}"] {
            assert!(preflight(
                &package,
                &section.replace("화분{Flowerpot}", title),
                &figures
            )
            .unwrap_err()
            .message
            .contains("E-266"));
        }
    }

    #[test]
    fn e_245_abstract_form_precedes_summary() {
        let (package, section, figures) = rendered_parts();
        assert!(section.find("【요약서】").unwrap() < section.find("【요약】").unwrap());
        let bad = section.replace("【요약서】", "요약서");
        assert!(preflight(&package, &bad, &figures)
            .unwrap_err()
            .message
            .contains("E-245"));
    }

    #[test]
    fn e_242_representative_drawing_uses_plain_existing_number() {
        let (package, section, figures) = rendered_parts();
        assert!(section.contains("<hp:t>도 2</hp:t>"));
        for figure in ["제 2도", "도 3"] {
            let bad = section.replace("<hp:t>도 2</hp:t>", &format!("<hp:t>{figure}</hp:t>"));
            assert!(preflight(&package, &bad, &figures)
                .unwrap_err()
                .message
                .contains("E-242"));
        }
    }

    #[test]
    fn patent_citation_uses_case_publication_date_in_st14_style() {
        assert_eq!(
            super::super::spec::citation_label("US2010139160A1", Some("20100610"), 1),
            "(특허문헌 1) US 2010-0139160 A1 (2010. 6. 10.)"
        );
        assert_eq!(
            super::super::spec::citation_label("US8408229B2", Some("20130402"), 2),
            "(특허문헌 2) US 8408229 B2 (2013. 4. 2.)"
        );
    }

    #[test]
    fn embedded_300dpi_picture_separates_native_crop_from_print_bounds() {
        let zip = archive("화분", &test_blocks(), &[test_figure(1), test_figure(2)]).unwrap();
        let mut packed = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
        let picture = {
            let first = packed.by_index(0).unwrap();
            assert_eq!(first.name(), "mimetype");
            assert_eq!(first.compression(), CompressionMethod::Stored);
            drop(first);
            let mut body = String::new();
            packed
                .by_name("Contents/section0.xml")
                .unwrap()
                .read_to_string(&mut body)
                .unwrap();
            body
        };
        let doc = roxmltree::Document::parse(&picture).unwrap();
        let node = |name| doc.descendants().find(|n| n.has_tag_name(name)).unwrap();
        assert_eq!(node("sz").attribute("width"), Some("46488"));
        assert_eq!(node("imgClip").attribute("right"), Some("145275"));
        assert_eq!(node("imgDim").attribute("dimheight"), Some("131100"));
        assert_eq!(node("img").attribute("binaryItemIDRef"), Some("image1"));
        assert!(packed.by_name("BinData/image1.png").is_ok());
    }
}
