//! Patent figures (§5.1.3). Fonts are loaded locally; SVG contains shaped
//! outlines and TIFF is a one-bit, self-contained 300 dpi facsimile.
use super::{
    spec::{Drawing, Kind, Shape, Spec},
    xml,
};
use crate::error::{Error, Result};
use resvg::{
    tiny_skia::{Color, Pixmap, PremultipliedColorU8, Transform},
    usvg::{self, fontdb, Tree},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::PathBuf,
};

const WIDTH: u32 = 164;
const CX: f32 = 82.0;
const LEFT: f32 = 42.0;
const RIGHT: f32 = 122.0;
const HALF: f32 = 9.0;
const PITCH: u32 = 24;
const MARGIN: u32 = 14;
const FONT_MM: f32 = 4.8;

pub(super) struct FigureImage {
    pub number: u32,
    pub width_mm: u32,
    pub height_mm: u32,
    pub svg: String,
    pub tiff: Vec<u8>,
    pub png: Vec<u8>,
}

fn drawing_error(message: impl Into<String>) -> Error {
    Error::with_message("drawing_render", message.into())
}

fn font() -> Result<(usvg::Options<'static>, String)> {
    const FAMILIES: &[&str] = &[
        "Noto Sans CJK KR",
        "Noto Sans KR",
        "Malgun Gothic",
        "맑은 고딕",
        "Apple SD Gothic Neo",
        "AppleGothic",
        "NanumGothic",
        "Nanum Gothic",
    ];
    let mut options = usvg::Options::default();
    let db = options.fontdb_mut();
    let family = if let Some(path) = std::env::var_os("PATGR_DRAWING_FONT") {
        db.load_font_file(PathBuf::from(path)).map_err(|_| drawing_error("Cannot read PATGR_DRAWING_FONT. Use a local Korean OTF/TTF/TTC font."))?;
        db.faces().next().and_then(|f|f.families.first()).map(|(name,_)|name.clone())
    } else {
        db.load_system_fonts();
        FAMILIES.iter().find(|name| db.query(&fontdb::Query { families:&[fontdb::Family::Name(name)],..Default::default() }).is_some()).map(|name| (*name).to_owned())
    }.ok_or_else(|| drawing_error("No Korean drawing font found. Install Noto Sans CJK KR or set PATGR_DRAWING_FONT to a local font file."))?;
    db.set_sans_serif_family(&family);
    options.font_family.clone_from(&family);
    Ok((options, family))
}

fn center(i: usize) -> f32 {
    f32::from(u16::try_from(i).expect("bounded nodes")) * 24.0 + 14.0
}

const LINE_WIDTH: u32 = 1500;

fn glyph_width(ch: char) -> u32 {
    if ch.is_ascii() && !matches!(ch, 'W' | 'M' | 'w' | 'm') {
        73
    } else {
        100
    }
}

fn wrap(text: &str) -> Vec<String> {
    // Bound the text width even for full-width Hangul; do not shrink the font.
    let mut lines = vec![String::new()];
    let mut width = 0;
    for ch in text.trim().chars() {
        let w = glyph_width(ch);
        if width + w > LINE_WIDTH {
            lines.push(String::new());
            width = 0;
        }
        if width > 0 || !ch.is_whitespace() {
            lines.last_mut().unwrap().push(ch);
            width += w;
        }
    }
    lines
}

fn wrap_step(text: &str, number: &str) -> Vec<String> {
    let mut lines = wrap(text);
    let suffix = format!(" ({number})");
    let last = lines.last_mut().expect("wrap always returns a line");
    if last
        .chars()
        .chain(suffix.chars())
        .map(glyph_width)
        .sum::<u32>()
        <= LINE_WIDTH
    {
        last.push_str(&suffix);
    } else {
        lines.push(suffix.trim_start().to_owned());
    }
    lines
}

#[cfg(test)]
#[test]
fn step_numeral_stays_on_one_line() {
    let label = "작동 수위에 도달했는가?";
    assert_eq!(
        wrap_step(label, "S200"),
        vec![label.to_owned(), "(S200)".into()]
    );
    assert_eq!(wrap_step("배수 정지", "S700"), vec!["배수 정지 (S700)"]);
}

fn label(svg: &mut String, ids: &mut BTreeSet<String>, text: &str, x: f32, y: f32) {
    let id = format!("label-{}", ids.len());
    let _ = write!(
        svg,
        r#"<text id="{id}" x="{x}" y="{y}" font-size="{FONT_MM}" text-anchor="middle" stroke="none" fill="black">{}</text>"#,
        xml(text.trim())
    );
    ids.insert(id);
}

fn arrow(svg: &mut String, x: f32, y: f32, dx: f32, dy: f32) {
    let base_x = x - dx * 2.5;
    let base_y = y - dy * 2.5;
    let _ = write!(
        svg,
        r#"<path fill="black" stroke="none" d="M{x},{y} L{},{} L{},{} Z"/>"#,
        base_x + dy * 1.05,
        base_y - dx * 1.05,
        base_x - dy * 1.05,
        base_y + dx * 1.05
    );
}

fn port(
    drawing: &Drawing,
    i: usize,
    side: usize,
    used: &mut BTreeMap<(usize, usize), u16>,
    totals: &BTreeMap<(usize, usize), u16>,
) -> (f32, f32) {
    let slot = used.entry((i, side)).or_default();
    let count = totals[&(i, side)];
    let dy = if count == 1 {
        0.0
    } else {
        -5.0 + 10.0 * f32::from(*slot) / f32::from(count - 1)
    };
    *slot += 1;
    let inset = match (&drawing.kind, drawing.nodes[i].shape) {
        (Kind::Flowchart, Shape::Decision) => 6.0 * dy.abs() / HALF,
        (Kind::Flowchart, Shape::Terminator) => {
            let d = (dy.abs() - 1.0).max(0.0);
            8.0 - (64.0 - d * d).sqrt()
        }
        _ => 0.0,
    };
    (
        if side == 0 {
            LEFT + inset
        } else {
            RIGHT - inset
        },
        center(i) + dy,
    )
}

fn source(drawing: &Drawing, spec: &Spec) -> Result<(String, u32, BTreeSet<String>)> {
    let height =
        (u32::try_from(drawing.nodes.len()).expect("bounded nodes") - 1) * PITCH + MARGIN * 2;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}mm" height="{height}mm" viewBox="0 0 {WIDTH} {height}"><rect width="{WIDTH}" height="{height}" fill="white"/><g fill="none" stroke="black" stroke-width="0.4" stroke-linejoin="round" stroke-linecap="round">"#
    );
    let indexes: BTreeMap<_, _> = drawing
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut labels = Vec::new();
    let mut ids = BTreeSet::new();
    let mut channels = [0u16; 2];
    let mut labelled_sides = BTreeSet::new();
    let mut totals = BTreeMap::new();
    let mut routes = Vec::new();
    for edge in &drawing.edges {
        let a = indexes[edge.from.as_str()];
        let b = indexes[edge.to.as_str()];
        let (ay, by) = (center(a), center(b));
        if b == a + 1 {
            let (y0, y1) = (ay + HALF, by - HALF);
            let _ = write!(svg, r#"<path d="M{CX},{y0} V{y1}"/>"#);
            arrow(&mut svg, CX, y1, 0.0, 1.0);
            if let Some(text) = edge.label.as_deref() {
                labels.push((text, CX + 14.0, (y0 + y1) / 2.0 + 1.6));
            }
            continue;
        }
        let preferred = usize::from(channels[0] > channels[1]);
        let side = if edge.label.is_some() && labelled_sides.contains(&(a, preferred)) {
            1 - preferred
        } else {
            preferred
        };
        if edge.label.is_some() && !labelled_sides.insert((a, side)) {
            return Err(drawing_error(format!(
                "도 {}: node '{}' has too many labelled side branches; split the drawing.",
                drawing.number, edge.from
            )));
        }
        routes.push((a, b, side, channels[side], edge.label.as_deref()));
        channels[side] += 1;
        *totals.entry((a, side)).or_default() += 1;
        *totals.entry((b, side)).or_default() += 1;
    }
    let mut used = BTreeMap::new();
    for (a, b, side, index, text) in routes {
        let (ax, ay) = port(drawing, a, side, &mut used, &totals);
        let (bx, by) = port(drawing, b, side, &mut used, &totals);
        let shift = 1.05 * f32::from(index);
        let (channel, dx, tx) = if side == 0 {
            (16.0 - shift, 1.0, 28.5)
        } else {
            (148.0 + shift, -1.0, 135.5)
        };
        let _ = write!(svg, r#"<path d="M{ax},{ay} H{channel} V{by} H{bx}"/>"#);
        arrow(&mut svg, bx, by, dx, 0.0);
        if let Some(text) = text {
            labels.push((text, tx, center(a) - 6.3));
        }
    }
    for (i, node) in drawing.nodes.iter().enumerate() {
        let y = center(i);
        let top = y - HALF;
        let bottom = y + HALF;
        match (&drawing.kind, node.shape) {
            (Kind::Flowchart, Shape::Decision) => {
                let a = LEFT + 6.0;
                let b = RIGHT - 6.0;
                let _ = write!(
                    svg,
                    r#"<path fill="white" d="M{a},{top} H{b} L{RIGHT},{y} L{b},{bottom} H{a} L{LEFT},{y} Z"/>"#
                );
            }
            _ => {
                let r = if matches!(
                    (&drawing.kind, node.shape),
                    (Kind::Flowchart, Shape::Terminator)
                ) {
                    8
                } else {
                    0
                };
                let _ = write!(
                    svg,
                    r#"<rect x="{LEFT}" y="{top}" width="{}" height="{}" rx="{r}" fill="white"/>"#,
                    RIGHT - LEFT,
                    HALF * 2.0
                );
            }
        }
        let lines = if let Some(step) = &node.step_numeral {
            wrap_step(node.label.as_deref().unwrap_or(""), step)
        } else {
            wrap(&node.caption(spec))
        };
        let len = f32::from(u16::try_from(lines.len()).expect("bounded label"));
        for (j, text) in lines.iter().enumerate() {
            label(
                &mut svg,
                &mut ids,
                text,
                CX,
                y + 1.7
                    + (f32::from(u16::try_from(j).expect("bounded label")) - (len - 1.0) / 2.0)
                        * 4.6,
            );
        }
    }
    for (text, x, y) in labels {
        label(&mut svg, &mut ids, text, x, y);
    }
    svg.push_str("</g></svg>");
    Ok((svg, height, ids))
}

// Baseline TIFF (TIFF 6.0), one uncompressed strip: WhiteIsZero, 1 bit/sample,
// MSB first in each byte, XResolution=YResolution=300 inches.
fn tiff(pixmap: &Pixmap) -> Vec<u8> {
    let (w, h) = (pixmap.width(), pixmap.height());
    let stride = w.div_ceil(8);
    let bytes = stride * h;
    const ENTRIES: u16 = 12;
    const RATIONALS: u32 = 8 + 2 + 12 * ENTRIES as u32 + 4;
    const STRIP: u32 = RATIONALS + 16;
    let mut out = Vec::with_capacity(usize::try_from(STRIP + bytes).unwrap());
    out.extend(b"II*\0\x08\0\0\0");
    out.extend(ENTRIES.to_le_bytes());
    for (tag, kind, count, value) in [
        (256u16, 4u16, 1u32, w),
        (257, 4, 1, h),
        (258, 3, 1, 1),
        (259, 3, 1, 1),
        (262, 3, 1, 0),
        (273, 4, 1, STRIP),
        (277, 3, 1, 1),
        (278, 4, 1, h),
        (279, 4, 1, bytes),
        (282, 5, 1, RATIONALS),
        (283, 5, 1, RATIONALS + 8),
        (296, 3, 1, 2),
    ] {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    for v in [0u32, 300, 1, 300, 1] {
        out.extend(v.to_le_bytes());
    }
    for row in pixmap.pixels().chunks_exact(usize::try_from(w).unwrap()) {
        for span in row.chunks(8) {
            out.push(span.iter().enumerate().fold(0u8, |byte, (i, p)| {
                byte | (u8::from(p.red() == 0) << (7 - i))
            }));
        }
    }
    out
}

pub(super) fn pixels(mm: u32) -> u32 {
    (mm * 3000 + 127) / 254
}

pub(super) fn images(drawings: &[Drawing], spec: &Spec) -> Result<(Vec<FigureImage>, String)> {
    let (options, family) = font()?;
    let mut result = Vec::with_capacity(drawings.len());
    for drawing in drawings {
        let (svg, h, labels) = source(drawing, spec)?;
        let tree = Tree::from_str(&svg, &options)
            .map_err(|e| drawing_error(format!("도 {}: {e}", drawing.number)))?;
        if labels.iter().any(|id| !matches!(tree.node_by_id(id),Some(usvg::Node::Text(t)) if !t.flattened().children().is_empty())) {
            return Err(drawing_error(format!("도 {}: the local font could not shape a drawing label.",drawing.number)));
        }
        let (w_px, h_px) = (pixels(WIDTH), pixels(h));
        let mut pixmap = Pixmap::new(w_px, h_px)
            .ok_or_else(|| drawing_error("Cannot allocate the drawing raster."))?;
        pixmap.fill(Color::WHITE);
        // Scale SVG pixels to its physically sized 300 dpi raster.
        #[allow(clippy::cast_precision_loss)] // each dimension is below 2700 px
        let scale = Transform::from_scale(
            w_px as f32 / tree.size().width(),
            h_px as f32 / tree.size().height(),
        );
        resvg::render(&tree, scale, &mut pixmap.as_mut());
        for pixel in pixmap.pixels_mut() {
            let v = if pixel.red() < 128 { 0 } else { 255 };
            *pixel = PremultipliedColorU8::from_rgba(v, v, v, 255).expect("opaque grayscale");
        }
        let mut paths = tree.to_string(&usvg::WriteOptions::default());
        // usvg writes its normalised 96-dpi user coordinates, so retain those
        // coordinates but restore the explicit physical width and height.
        let open = paths
            .find('>')
            .ok_or_else(|| drawing_error("Missing SVG root."))?;
        paths.replace_range(..=open,&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}mm" height="{h}mm" viewBox="0 0 {} {}">"#,tree.size().width(),tree.size().height()));
        let png = pixmap
            .encode_png()
            .map_err(|e| drawing_error(e.to_string()))?;
        result.push(FigureImage {
            number: drawing.number,
            width_mm: WIDTH,
            height_mm: h,
            svg: paths,
            tiff: tiff(&pixmap),
            png,
        });
    }
    result.sort_by_key(|image| image.number);
    Ok((result, family))
}
