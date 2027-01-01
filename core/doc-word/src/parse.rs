//! Reading `word/document.xml` into the content model.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.7, §15.3.
//!
//! Two different readers are used here on purpose:
//!
//!   - **Byte scanning** finds the span of each `<w:p>…</w:p>`, because an
//!     edit has to splice into exact source offsets. An event reader would
//!     give us the text but not where it came from.
//!   - **The XML reader** interprets what is *inside* a paragraph, where
//!     nesting and entity decoding actually matter.
//!
//! Nothing here allocates per character: the hot path over a 300-page document
//! is `paragraph_spans`, and it is a single forward pass.

use std::collections::BTreeMap;

use doc_io::{Event, XmlReader};

use crate::model::{
    Align, Block, BlockKind, ImageRef, ListKind, PageSetup, ParaFmt, Run, RunFmt, VertAlign,
};

/// Byte spans of every `<w:p>…</w:p>`, in document order, including ones
/// nested inside tables.
///
/// Found by scanning rather than by the XML reader because an edit needs exact
/// source offsets to splice into.
pub fn paragraph_spans(xml: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(rel) = xml[i..].find("<w:p") else {
            break;
        };
        let start = i + rel;
        // Reject `<w:pPr`, `<w:pStyle` and friends: only `<w:p>` or `<w:p `.
        let next = bytes.get(start + 4).copied();
        if !matches!(
            next,
            Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(b'/')
        ) {
            i = start + 4;
            continue;
        }
        // A self-closing `<w:p/>` is an empty paragraph.
        if let Some(gt) = xml[start..].find('>') {
            if bytes.get(start + gt - 1) == Some(&b'/') {
                spans.push((start, start + gt + 1));
                i = start + gt + 1;
                continue;
            }
        }
        match xml[start..].find("</w:p>") {
            Some(close) => {
                let end = start + close + "</w:p>".len();
                spans.push((start, end));
                i = end;
            }
            None => break,
        }
    }
    spans
}

/// Parse the body into reading-view blocks plus the byte span of each `<w:p>`.
///
/// `rels` maps relationship id to part name, so a picture reports the media
/// part it actually points at rather than an opaque `rId7`.
pub fn body(xml: &str, rels: &BTreeMap<String, String>) -> (Vec<Block>, Vec<(usize, usize)>) {
    let spans = paragraph_spans(xml);
    let depths = table_depths(xml, &spans);

    let blocks = spans
        .iter()
        .enumerate()
        .map(|(index, &(start, end))| {
            let mut block = paragraph(&xml[start..end], rels);
            block.source = Some(index);
            block.paragraph_index = index;
            block.table_depth = depths[index];
            block.resync();
            block
        })
        .collect();

    (blocks, spans)
}

/// How deeply each paragraph is nested in tables.
///
/// A single forward pass counting `<w:tbl>` opens and closes, rather than
/// asking "is there a `<w:tcPr>` in this paragraph" — which was wrong, because
/// the cell properties live in the *cell*, not in its paragraphs.
fn table_depths(xml: &str, spans: &[(usize, usize)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(spans.len());
    let mut cursor = 0usize;
    let mut depth: i32 = 0;

    for &(start, end) in spans {
        let between = &xml[cursor..start];
        depth += count_tag(between, "<w:tbl>") as i32 + count_tag(between, "<w:tbl ") as i32;
        depth -= count_tag(between, "</w:tbl>") as i32;
        out.push(depth.clamp(0, 255) as u8);
        cursor = end;
    }
    out
}

fn count_tag(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

/// Parse one `<w:p>` element.
pub fn paragraph(xml: &str, rels: &BTreeMap<String, String>) -> Block {
    let fmt = paragraph_format(xml);
    let (runs, complex) = runs(xml);
    let image = image_ref(xml, rels);

    let mut block = Block {
        kind: BlockKind::Paragraph,
        text: String::new(),
        runs,
        fmt,
        image,
        source: None,
        complex,
        table_depth: 0,
        paragraph_index: usize::MAX,
    };
    block.resync();
    block
}

// ---------------------------------------------------------------------------
// Paragraph properties
// ---------------------------------------------------------------------------

/// Read `<w:pPr>` into the model. Absent properties stay at their defaults,
/// which means "inherit", not "zero".
pub fn paragraph_format(paragraph_xml: &str) -> ParaFmt {
    let Some(ppr) = element(paragraph_xml, "w:pPr") else {
        return ParaFmt::default();
    };

    let mut fmt = ParaFmt {
        style_id: attr_of(&ppr, "w:pStyle", "w:val").unwrap_or_default(),
        align: attr_of(&ppr, "w:jc", "w:val").and_then(|v| Align::from_val(&v)),
        ..Default::default()
    };

    if let Some(ind) = element(&ppr, "w:ind") {
        fmt.indent_left = attr(&ind, "w:left")
            .or_else(|| attr(&ind, "w:start"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        fmt.indent_right = attr(&ind, "w:right")
            .or_else(|| attr(&ind, "w:end"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        // A hanging indent is stored as a positive number in its own
        // attribute, and means the *opposite* sign of firstLine.
        if let Some(hanging) = attr(&ind, "w:hanging").and_then(|v| v.parse::<i32>().ok()) {
            fmt.indent_first_line = -hanging;
        } else if let Some(first) = attr(&ind, "w:firstLine").and_then(|v| v.parse::<i32>().ok()) {
            fmt.indent_first_line = first;
        }
    }

    if let Some(sp) = element(&ppr, "w:spacing") {
        fmt.space_before = attr(&sp, "w:before")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        fmt.space_after = attr(&sp, "w:after")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        // `w:line` without `w:lineRule="auto"` is an exact height in twips.
        // We only model the multiple-of-single case; anything else stays
        // unset so a rewrite copies the original element through.
        let rule = attr(&sp, "w:lineRule").unwrap_or_else(|| "auto".to_string());
        if rule == "auto" {
            fmt.line_spacing = attr(&sp, "w:line")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }

    if let Some(numpr) = element(&ppr, "w:numPr") {
        fmt.list_level = attr_of(&numpr, "w:ilvl", "w:val")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(0)
            .min(8);
        // Which *kind* of list needs numbering.xml, which the caller resolves;
        // a bare numPr is reported as a bullet because that is what Word shows
        // for the overwhelmingly common default.
        fmt.list = ListKind::Bullet;
    } else if fmt.style_id.eq_ignore_ascii_case("ListParagraph") {
        fmt.list = ListKind::Bullet;
    }

    fmt
}

/// Refine list kind using the numbering part, once it is known.
///
/// Called after [`paragraph_format`] because `<w:numPr>` only carries a
/// `numId`; whether that id is a bullet or a decimal list lives in
/// `word/numbering.xml`.
pub fn refine_list_kind(paragraph_xml: &str, numbering: &NumberingIndex, fmt: &mut ParaFmt) {
    let Some(ppr) = element(paragraph_xml, "w:pPr") else {
        return;
    };
    let Some(numpr) = element(&ppr, "w:numPr") else {
        return;
    };
    let Some(num_id) = attr_of(&numpr, "w:numId", "w:val").and_then(|v| v.parse::<u32>().ok())
    else {
        return;
    };
    if let Some(kind) = numbering.kind_of(num_id) {
        fmt.list = kind;
    }
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

/// Run properties this crate models. Anything else inside `<w:rPr>` is kept
/// verbatim in [`Run::extra`] and written back untouched.
const MODELLED_RPR: [&str; 10] = [
    "w:b",
    "w:bCs",
    "w:i",
    "w:iCs",
    "w:u",
    "w:strike",
    "w:vertAlign",
    "w:rFonts",
    "w:sz",
    "w:szCs",
];

/// Split a paragraph into runs, and report whether it holds anything a
/// rewrite would lose.
pub fn runs(paragraph_xml: &str) -> (Vec<Run>, bool) {
    let mut out: Vec<Run> = Vec::new();
    let complex = paragraph_xml.contains("<w:hyperlink")
        || paragraph_xml.contains("<w:fldSimple")
        || paragraph_xml.contains("<w:instrText")
        || paragraph_xml.contains("<w:footnoteReference")
        || paragraph_xml.contains("<w:endnoteReference")
        || paragraph_xml.contains("<w:commentReference")
        || paragraph_xml.contains("<w:ins ")
        || paragraph_xml.contains("<w:del ")
        || paragraph_xml.contains("<w:sdt>")
        || paragraph_xml.contains("<w:sdt ");

    for (index, run_xml) in run_spans(paragraph_xml).iter().enumerate() {
        // Deleted text in a tracked-changes document is not content.
        if run_xml.contains("<w:delText") {
            continue;
        }
        let text = run_text(run_xml);
        // A run with a drawing but no text is the picture itself; it is
        // reported through `image_ref`, not as an empty run.
        if text.is_empty() && run_xml.contains("<w:drawing") {
            continue;
        }
        let (fmt, extra) = run_format(run_xml);
        out.push(Run {
            text,
            fmt,
            src: index as i32,
            extra,
        });
    }

    // A paragraph with no runs at all is a blank line; give it one empty run
    // so the editor has something to put a caret in and to carry formatting.
    if out.is_empty() {
        out.push(Run::plain(""));
    }
    (out, complex)
}

/// Byte-accurate `<w:r>…</w:r>` slices, including runs nested in hyperlinks.
fn run_spans(paragraph_xml: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = paragraph_xml.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(rel) = paragraph_xml[i..].find("<w:r") else {
            break;
        };
        let start = i + rel;
        // Only `<w:r>` or `<w:r `, never `<w:rPr>`.
        let next = bytes.get(start + 4).copied();
        if !matches!(
            next,
            Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(b'/')
        ) {
            i = start + 4;
            continue;
        }
        if let Some(gt) = paragraph_xml[start..].find('>') {
            if bytes.get(start + gt - 1) == Some(&b'/') {
                i = start + gt + 1;
                continue; // `<w:r/>`, an empty run
            }
        }
        match paragraph_xml[start..].find("</w:r>") {
            Some(close) => {
                let end = start + close + "</w:r>".len();
                out.push(&paragraph_xml[start..end]);
                i = end;
            }
            None => break,
        }
    }
    out
}

/// Text of one run, honouring breaks, tabs and non-breaking hyphens.
fn run_text(run_xml: &str) -> String {
    let mut reader = XmlReader::new(run_xml);
    let mut out = String::new();
    let mut in_text = false;

    while let Some(ev) = reader.next_event() {
        match ev {
            Ok(Event::Start {
                name, self_closing, ..
            }) => match name.as_str() {
                "w:t" if !self_closing => in_text = true,
                "w:br" | "w:cr" => out.push('\n'),
                "w:tab" => out.push('\t'),
                "w:noBreakHyphen" => out.push('\u{2011}'),
                "w:softHyphen" => out.push('\u{00ad}'),
                _ => {}
            },
            Ok(Event::End { name }) if name == "w:t" => in_text = false,
            Ok(Event::Text(t)) if in_text => out.push_str(&t),
            _ => {}
        }
    }
    out
}

/// Character formatting of one run, plus the `<w:rPr>` children we do not
/// model, kept verbatim so an edit can put them back.
fn run_format(run_xml: &str) -> (RunFmt, String) {
    let Some(rpr) = element(run_xml, "w:rPr") else {
        return (RunFmt::default(), String::new());
    };

    let mut fmt = RunFmt {
        bold: toggle(&rpr, "w:b"),
        italic: toggle(&rpr, "w:i"),
        strike: toggle(&rpr, "w:strike"),
        ..Default::default()
    };

    // `<w:u w:val="none"/>` is an explicit *off*, not an underline.
    if let Some(u) = element(&rpr, "w:u") {
        let val = attr(&u, "w:val").unwrap_or_else(|| "single".to_string());
        fmt.underline = val != "none";
    }

    if let Some(v) = attr_of(&rpr, "w:vertAlign", "w:val") {
        fmt.vert = match v.as_str() {
            "superscript" => VertAlign::Superscript,
            "subscript" => VertAlign::Subscript,
            _ => VertAlign::Baseline,
        };
    }

    if let Some(fonts) = element(&rpr, "w:rFonts") {
        fmt.font = attr(&fonts, "w:ascii")
            .or_else(|| attr(&fonts, "w:hAnsi"))
            .or_else(|| attr(&fonts, "w:cs"))
            .unwrap_or_default();
    }

    fmt.size_half_pt = attr_of(&rpr, "w:sz", "w:val")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    if let Some(c) = attr_of(&rpr, "w:color", "w:val") {
        // `auto` means "let the theme decide", which is not a colour we can
        // round-trip as a hex value.
        if !c.eq_ignore_ascii_case("auto") {
            fmt.color = c.trim_start_matches('#').to_ascii_uppercase();
        }
    }

    if let Some(h) = attr_of(&rpr, "w:highlight", "w:val") {
        if h != "none" {
            fmt.highlight = h;
        }
    }

    (fmt, unmodelled_children(&rpr, "w:rPr", &MODELLED_RPR))
}

/// True for a `<w:b/>`-style toggle, false when absent or `w:val="0"`.
fn toggle(rpr: &str, tag: &str) -> bool {
    let Some(el) = element(rpr, tag) else {
        return false;
    };
    match attr(&el, "w:val") {
        Some(v) => !matches!(v.as_str(), "0" | "false" | "off"),
        None => true,
    }
}

/// Children of `container` whose names are not in `known`, concatenated in
/// source order.
fn unmodelled_children(container: &str, container_tag: &str, known: &[&str]) -> String {
    // Strip the container's own tags, then walk top-level children.
    let Some(open_end) = container.find('>') else {
        return String::new();
    };
    let close = format!("</{container_tag}>");
    let inner_end = container.rfind(&close).unwrap_or(container.len());
    if open_end + 1 >= inner_end {
        return String::new();
    }
    let inner = &container[open_end + 1..inner_end];

    let mut out = String::new();
    let mut i = 0usize;
    while let Some(rel) = inner[i..].find('<') {
        let start = i + rel;
        let Some(name) = tag_name(&inner[start..]) else {
            break;
        };
        let Some(el) = element(&inner[start..], &name) else {
            break;
        };
        if !known.contains(&name.as_str()) {
            out.push_str(&el);
        }
        i = start + el.len();
    }
    out
}

/// The element name at the start of `xml`, which must begin with `<`.
fn tag_name(xml: &str) -> Option<String> {
    let rest = xml.strip_prefix('<')?;
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(rest.len());
    let name = &rest[..end];
    if name.is_empty() || name.starts_with('/') || name.starts_with('?') || name.starts_with('!') {
        return None;
    }
    Some(name.to_string())
}

// ---------------------------------------------------------------------------
// Pictures
// ---------------------------------------------------------------------------

/// The picture a paragraph holds, if it holds one.
pub fn image_ref(paragraph_xml: &str, rels: &BTreeMap<String, String>) -> Option<ImageRef> {
    if !paragraph_xml.contains("<w:drawing") && !paragraph_xml.contains("<w:pict") {
        return None;
    }

    let rel_id = element(paragraph_xml, "a:blip")
        .and_then(|b| attr(&b, "r:embed").or_else(|| attr(&b, "r:link")))
        // VML fallback, which is what Word 2003 documents still use.
        .or_else(|| element(paragraph_xml, "v:imagedata").and_then(|d| attr(&d, "r:id")))?;

    let (mut cx, mut cy) = (0i64, 0i64);
    if let Some(extent) = element(paragraph_xml, "wp:extent") {
        cx = attr(&extent, "cx")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        cy = attr(&extent, "cy")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
    }

    Some(ImageRef {
        part: rels.get(&rel_id).cloned().unwrap_or_default(),
        rel_id,
        width_emu: cx,
        height_emu: cy,
    })
}

// ---------------------------------------------------------------------------
// Section properties
// ---------------------------------------------------------------------------

/// Page geometry from the last `<w:sectPr>` in the body.
///
/// The last one is the document-level section; earlier ones belong to
/// individual sections, which this crate does not model separately.
pub fn page_setup(xml: &str) -> PageSetup {
    let mut page = PageSetup::default();
    let Some(sect) = last_element(xml, "w:sectPr") else {
        return page;
    };

    if let Some(sz) = element(&sect, "w:pgSz") {
        if let Some(w) = attr(&sz, "w:w").and_then(|v| v.parse::<i32>().ok()) {
            if w > 0 {
                page.width = w;
            }
        }
        if let Some(h) = attr(&sz, "w:h").and_then(|v| v.parse::<i32>().ok()) {
            if h > 0 {
                page.height = h;
            }
        }
        page.landscape =
            attr(&sz, "w:orient").as_deref() == Some("landscape") || page.width > page.height;
    }

    if let Some(mar) = element(&sect, "w:pgMar") {
        let get = |name: &str, fallback: i32| {
            attr(&mar, name)
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(fallback)
        };
        page.margin_left = get("w:left", page.margin_left);
        page.margin_right = get("w:right", page.margin_right);
        page.margin_top = get("w:top", page.margin_top);
        page.margin_bottom = get("w:bottom", page.margin_bottom);
    }

    page
}

// ---------------------------------------------------------------------------
// Relationships and numbering
// ---------------------------------------------------------------------------

/// Parse `word/_rels/document.xml.rels` into `rId → part path`.
///
/// Targets are resolved against `word/`, so `media/image1.png` comes back as
/// `word/media/image1.png` — the name the ZIP actually uses.
pub fn relationships(rels_xml: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut reader = XmlReader::new(rels_xml);

    while let Some(Ok(ev)) = reader.next_event() {
        let Event::Start { name, attrs, .. } = ev else {
            continue;
        };
        if name != "Relationship" {
            continue;
        }
        let mut id = String::new();
        let mut target = String::new();
        let mut external = false;
        for (k, v) in attrs {
            match k.as_str() {
                "Id" => id = v,
                "Target" => target = v,
                "TargetMode" => external = v == "External",
                _ => {}
            }
        }
        if id.is_empty() || target.is_empty() || external {
            continue;
        }
        out.insert(id, resolve_target(&target));
    }
    out
}

fn resolve_target(target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut path = format!("word/{target}");
    // Collapse `word/../x` into `x`, which is how a relationship reaches a
    // part outside the word folder.
    while let Some(at) = path.find("/../") {
        let before = &path[..at];
        let cut = before.rfind('/').map(|i| i + 1).unwrap_or(0);
        path = format!("{}{}", &path[..cut], &path[at + 4..]);
    }
    path
}

/// The highest `rIdN` in a relationships part, so a new one does not collide.
pub fn max_rel_id(rels_xml: &str) -> u32 {
    let mut max = 0u32;
    let mut i = 0usize;
    while let Some(rel) = rels_xml[i..].find("Id=\"rId") {
        let start = i + rel + "Id=\"rId".len();
        let digits: String = rels_xml[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse::<u32>() {
            max = max.max(n);
        }
        i = start;
    }
    max
}

/// What `word/numbering.xml` offers: which `numId` is a bullet list and which
/// is a numbered one.
#[derive(Debug, Clone, Default)]
pub struct NumberingIndex {
    /// `numId → ListKind` for every list we could classify.
    kinds: BTreeMap<u32, ListKind>,
    /// A usable bullet and decimal list, if the part already defines one.
    pub bullet: Option<u32>,
    pub number: Option<u32>,
    pub max_num_id: u32,
    pub max_abstract_id: u32,
}

impl NumberingIndex {
    pub fn kind_of(&self, num_id: u32) -> Option<ListKind> {
        self.kinds.get(&num_id).copied()
    }
}

/// Index `word/numbering.xml`.
///
/// Only level 0 of each abstract numbering is classified: that is what decides
/// whether the UI shows a bullet or a number, and deeper levels in real
/// documents alternate in ways no toolbar button can express anyway.
pub fn numbering(numbering_xml: &str) -> NumberingIndex {
    let mut index = NumberingIndex::default();

    // abstractNumId → kind, from the first level of each abstract numbering.
    let mut abstract_kinds: BTreeMap<u32, ListKind> = BTreeMap::new();
    for chunk in split_elements(numbering_xml, "w:abstractNum") {
        let Some(id) = attr(&chunk, "w:abstractNumId").and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        index.max_abstract_id = index.max_abstract_id.max(id);
        let fmt = element(&chunk, "w:lvl")
            .and_then(|lvl| attr_of(&lvl, "w:numFmt", "w:val"))
            .unwrap_or_default();
        let kind = if fmt == "bullet" {
            ListKind::Bullet
        } else if fmt.is_empty() {
            ListKind::None
        } else {
            ListKind::Number
        };
        abstract_kinds.insert(id, kind);
    }

    for chunk in split_elements(numbering_xml, "w:num") {
        // `<w:num>` and `<w:numFmt>` share a prefix; split_elements already
        // matched on the exact name, so this is only about ordering.
        let Some(num_id) = attr(&chunk, "w:numId").and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        index.max_num_id = index.max_num_id.max(num_id);
        let Some(abs) =
            attr_of(&chunk, "w:abstractNumId", "w:val").and_then(|v| v.parse::<u32>().ok())
        else {
            continue;
        };
        let kind = abstract_kinds.get(&abs).copied().unwrap_or(ListKind::None);
        index.kinds.insert(num_id, kind);
        match kind {
            ListKind::Bullet if index.bullet.is_none() => index.bullet = Some(num_id),
            ListKind::Number if index.number.is_none() => index.number = Some(num_id),
            _ => {}
        }
    }

    index
}

/// Every `<tag …>…</tag>` in `xml`, as owned slices.
fn split_elements(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let open = format!("<{tag}");
    while let Some(rel) = xml[i..].find(&open) {
        let start = i + rel;
        if !name_ends_here(xml, start + open.len()) {
            i = start + open.len();
            continue;
        }
        match element(&xml[start..], tag) {
            Some(el) => {
                i = start + el.len();
                out.push(el);
            }
            None => break,
        }
    }
    out
}

fn name_ends_here(xml: &str, at: usize) -> bool {
    matches!(
        xml.as_bytes().get(at).copied(),
        Some(b'>') | Some(b'/') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')
    )
}

// ---------------------------------------------------------------------------
// Small XML helpers
// ---------------------------------------------------------------------------

/// Extract `<tag …>…</tag>` or `<tag …/>` verbatim, including the tags.
///
/// Matches the *whole* element name, so asking for `w:p` never returns a
/// `w:pPr`. Nesting of the same tag is handled, which matters for `w:tbl`.
pub fn element(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let mut search = 0usize;
    let start = loop {
        let at = search + xml[search..].find(&open)?;
        if name_ends_here(xml, at + open.len()) {
            break at;
        }
        search = at + open.len();
    };

    let rest = &xml[start..];
    let first_gt = rest.find('>')?;
    if rest.as_bytes().get(first_gt.saturating_sub(1)) == Some(&b'/') {
        return Some(rest[..=first_gt].to_string()); // self-closing
    }

    // Walk forward counting nested opens of the same name.
    let close = format!("</{tag}>");
    let mut depth = 1usize;
    let mut i = first_gt + 1;
    loop {
        let next_open = rest[i..].find(&open).map(|r| i + r);
        let next_close = rest[i..].find(&close).map(|r| i + r);
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                if name_ends_here(rest, o + open.len()) {
                    // A self-closing nested tag opens and closes at once.
                    let gt = rest[o..].find('>').map(|g| o + g)?;
                    if rest.as_bytes().get(gt - 1) != Some(&b'/') {
                        depth += 1;
                    }
                }
                i = o + open.len();
            }
            (_, Some(c)) => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[..c + close.len()].to_string());
                }
                i = c + close.len();
            }
            _ => return None,
        }
    }
}

/// The last `<tag …>…</tag>` in `xml`.
pub fn last_element(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let mut found = None;
    let mut i = 0usize;
    while let Some(rel) = xml[i..].find(&open) {
        let start = i + rel;
        if !name_ends_here(xml, start + open.len()) {
            i = start + open.len();
            continue;
        }
        match element(&xml[start..], tag) {
            Some(el) => {
                i = start + el.len();
                found = Some(el);
            }
            None => break,
        }
    }
    found
}

/// The value of `name` on the element that starts `xml`.
pub fn attr(xml: &str, name: &str) -> Option<String> {
    let end = xml.find('>').unwrap_or(xml.len());
    let head = &xml[..end];
    let mut i = 0usize;
    loop {
        let rel = head[i..].find(name)?;
        let at = i + rel;
        // Must be preceded by whitespace, or it is the tail of another name.
        let before_ok = at == 0
            || head.as_bytes()[at - 1].is_ascii_whitespace()
            || head.as_bytes()[at - 1] == b'<';
        let after = head[at + name.len()..].trim_start();
        if before_ok && after.starts_with('=') {
            let value = after[1..].trim_start();
            let quote = value.chars().next()?;
            if quote != '"' && quote != '\'' {
                return None;
            }
            let body = &value[1..];
            let stop = body.find(quote)?;
            return Some(doc_io::decode_entities(&body[..stop]));
        }
        i = at + name.len();
    }
}

/// The value of `attr_name` on the child element `tag`.
pub fn attr_of(container: &str, tag: &str, attr_name: &str) -> Option<String> {
    attr(&element(container, tag)?, attr_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_rels() -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    #[test]
    fn element_matches_whole_names_only() {
        let xml = "<w:pPr><w:jc w:val=\"center\"/></w:pPr><w:p>text</w:p>";
        assert_eq!(element(xml, "w:p").unwrap(), "<w:p>text</w:p>");
    }

    #[test]
    fn element_handles_nesting_of_the_same_tag() {
        let xml = "<w:tbl><w:tbl>inner</w:tbl>outer</w:tbl>tail";
        assert_eq!(
            element(xml, "w:tbl").unwrap(),
            "<w:tbl><w:tbl>inner</w:tbl>outer</w:tbl>"
        );
    }

    #[test]
    fn attributes_are_not_matched_on_a_suffix() {
        let el = r#"<w:ind w:leftChars="10" w:left="720"/>"#;
        assert_eq!(attr(el, "w:left").as_deref(), Some("720"));
    }

    #[test]
    fn runs_keep_their_formatting() {
        let p = r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="28"/></w:rPr><w:t>bold</w:t></w:r>
                   <w:r><w:t> plain</w:t></w:r></w:p>"#;
        let (rs, complex) = runs(p);
        assert!(!complex);
        assert_eq!(rs.len(), 2);
        assert!(rs[0].fmt.bold);
        assert_eq!(rs[0].fmt.size_half_pt, 28);
        assert!(!rs[1].fmt.bold, "the second run must not inherit bold");
        assert_eq!(rs[1].text, " plain");
    }

    #[test]
    fn an_explicit_underline_of_none_is_not_an_underline() {
        let p = r#"<w:p><w:r><w:rPr><w:u w:val="none"/></w:rPr><w:t>x</w:t></w:r></w:p>"#;
        assert!(!runs(p).0[0].fmt.underline);
    }

    #[test]
    fn a_bold_toggle_set_to_zero_is_off() {
        let p = r#"<w:p><w:r><w:rPr><w:b w:val="0"/></w:rPr><w:t>x</w:t></w:r></w:p>"#;
        assert!(!runs(p).0[0].fmt.bold);
    }

    #[test]
    fn unmodelled_run_properties_are_kept_verbatim() {
        let p = r#"<w:p><w:r><w:rPr><w:b/><w:rStyle w:val="Emphasis"/><w:lang w:val="en-GB"/></w:rPr><w:t>x</w:t></w:r></w:p>"#;
        let r = &runs(p).0[0];
        assert!(r.fmt.bold);
        assert!(r.extra.contains("w:rStyle"), "extra was {:?}", r.extra);
        assert!(r.extra.contains("w:lang"));
        assert!(
            !r.extra.contains("<w:b/>"),
            "modelled props must not double up"
        );
    }

    #[test]
    fn tracked_deletions_are_not_content() {
        let p = "<w:p><w:r><w:t>kept</w:t></w:r>\
                 <w:del w:id=\"1\"><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>";
        let (rs, complex) = runs(p);
        assert_eq!(
            rs.iter().map(|r| r.text.as_str()).collect::<String>(),
            "kept"
        );
        assert!(complex, "tracked changes must be flagged");
    }

    #[test]
    fn breaks_and_tabs_become_characters() {
        let p = "<w:p><w:r><w:t>a</w:t><w:br/><w:t>b</w:t><w:tab/><w:t>c</w:t></w:r></w:p>";
        assert_eq!(runs(p).0[0].text, "a\nb\tc");
    }

    #[test]
    fn paragraph_properties_are_read() {
        let p = r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/><w:jc w:val="center"/>
                   <w:ind w:left="720" w:hanging="360"/>
                   <w:spacing w:before="120" w:after="240" w:line="360" w:lineRule="auto"/>
                   </w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#;
        let f = paragraph_format(p);
        assert_eq!(f.style_id, "Heading2");
        assert_eq!(f.align, Some(Align::Center));
        assert_eq!(f.indent_left, 720);
        assert_eq!(
            f.indent_first_line, -360,
            "hanging is a negative first line"
        );
        assert_eq!(f.space_before, 120);
        assert_eq!(f.space_after, 240);
        assert_eq!(f.line_spacing, 360);
    }

    #[test]
    fn exact_line_spacing_is_left_unmodelled() {
        let p = r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="exact"/></w:pPr></w:p>"#;
        assert_eq!(paragraph_format(p).line_spacing, 0);
    }

    #[test]
    fn table_depth_comes_from_the_table_nesting_not_the_paragraph() {
        let xml = "<w:body><w:p><w:r><w:t>before</w:t></w:r></w:p>\
                   <w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>\
                   <w:p><w:r><w:t>after</w:t></w:r></w:p></w:body>";
        let (blocks, _) = body(xml, &no_rels());
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].table_depth, 0);
        assert_eq!(blocks[1].table_depth, 1, "the cell paragraph is in a table");
        assert_eq!(blocks[1].kind, BlockKind::TableCell);
        assert_eq!(blocks[2].table_depth, 0, "the table closed again");
    }

    #[test]
    fn page_setup_reads_the_last_section() {
        let xml = r#"<w:body><w:p/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/>
                     <w:pgMar w:top="720" w:right="1080" w:bottom="720" w:left="1080"/>
                     </w:sectPr></w:body>"#;
        let p = page_setup(xml);
        assert_eq!(p.width, 12240);
        assert_eq!(p.margin_left, 1080);
        assert_eq!(p.content_width(), 12240 - 2160);
    }

    #[test]
    fn a_landscape_page_is_detected_from_its_dimensions() {
        let xml = r#"<w:sectPr><w:pgSz w:w="16838" w:h="11906"/></w:sectPr>"#;
        assert!(page_setup(xml).landscape);
    }

    #[test]
    fn relationships_resolve_to_real_part_names() {
        let rels = r#"<Relationships>
            <Relationship Id="rId4" Target="media/image1.png"/>
            <Relationship Id="rId9" Target="/customXml/item1.xml"/>
            <Relationship Id="rId5" Target="https://example.com" TargetMode="External"/>
        </Relationships>"#;
        let map = relationships(rels);
        assert_eq!(map.get("rId4").unwrap(), "word/media/image1.png");
        assert_eq!(map.get("rId9").unwrap(), "customXml/item1.xml");
        assert!(!map.contains_key("rId5"), "external targets are not parts");
        assert_eq!(max_rel_id(rels), 9);
    }

    #[test]
    fn an_image_paragraph_reports_its_part_and_size() {
        let rels = relationships(
            r#"<Relationships><Relationship Id="rId4" Target="media/pic.png"/></Relationships>"#,
        );
        let p = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/>
                   <a:graphic><a:graphicData><pic:pic><pic:blipFill>
                   <a:blip r:embed="rId4"/></pic:blipFill></pic:pic></a:graphicData></a:graphic>
                   </wp:inline></w:drawing></w:r></w:p>"#;
        let block = paragraph(p, &rels);
        assert_eq!(block.kind, BlockKind::Image);
        let img = block.image.unwrap();
        assert_eq!(img.part, "word/media/pic.png");
        assert_eq!(img.width_emu, 914_400);
    }

    #[test]
    fn numbering_classifies_bullets_and_numbers() {
        let xml = r#"<w:numbering>
          <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
          <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
          <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
        </w:numbering>"#;
        let n = numbering(xml);
        assert_eq!(n.bullet, Some(1));
        assert_eq!(n.number, Some(2));
        assert_eq!(n.kind_of(2), Some(ListKind::Number));
        assert_eq!(n.max_num_id, 2);
        assert_eq!(n.max_abstract_id, 1);
    }

    #[test]
    fn a_self_closing_paragraph_is_still_a_paragraph() {
        let (blocks, spans) = body("<w:body><w:p/></w:body>", &no_rels());
        assert_eq!(spans.len(), 1);
        assert_eq!(blocks[0].text, "");
        assert_eq!(blocks[0].runs.len(), 1, "blank lines get one empty run");
    }
}
