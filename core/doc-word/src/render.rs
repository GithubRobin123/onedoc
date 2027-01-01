//! Writing the content model back out as OOXML.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.7, §15.3.
//!
//! ## Why this patches rather than regenerates
//!
//! A paragraph the user edited is rebuilt from the model, but its `<w:pPr>` is
//! **patched**, not replaced: properties this crate models are overwritten and
//! everything else — frame properties, borders, shading, tab stops, East Asian
//! typography — is carried through untouched. Replacing the whole thing would
//! be less code and would quietly destroy documents.
//!
//! ## Child order is not decorative
//!
//! `CT_PPr` and `CT_RPr` are XSD *sequences*, not `xs:all`. Word will refuse
//! to open a file whose `<w:jc>` precedes its `<w:spacing>`, so every writer
//! here sorts children into schema order (see [`PPR_ORDER`], [`RPR_ORDER`]).
//! Elements we do not know keep their position relative to the known element
//! before them, which is the best guess available and never reorders a run of
//! unknown siblings among themselves.

use doc_io::escape;

use crate::model::{Block, ListKind, Media, PageSetup, ParaFmt, Run, RunFmt, VertAlign};
use crate::parse;

/// `CT_PPr` child order, from ECMA-376 Part 1 §17.3.1.26.
const PPR_ORDER: [&str; 34] = [
    "w:pStyle",
    "w:keepNext",
    "w:keepLines",
    "w:pageBreakBefore",
    "w:framePr",
    "w:widowControl",
    "w:numPr",
    "w:suppressLineNumbers",
    "w:pBdr",
    "w:shd",
    "w:tabs",
    "w:suppressAutoHyphens",
    "w:kinsoku",
    "w:wordWrap",
    "w:overflowPunct",
    "w:topLinePunct",
    "w:autoSpaceDE",
    "w:autoSpaceDN",
    "w:bidi",
    "w:adjustRightInd",
    "w:snapToGrid",
    "w:spacing",
    "w:ind",
    "w:contextualSpacing",
    "w:mirrorIndents",
    "w:suppressOverlap",
    "w:jc",
    "w:textDirection",
    "w:textAlignment",
    "w:textboxTightWrap",
    "w:outlineLvl",
    "w:divId",
    "w:cnfStyle",
    "w:rPr",
];

/// `CT_RPr` child order, from ECMA-376 Part 1 §17.3.2.27.
const RPR_ORDER: [&str; 38] = [
    "w:rStyle",
    "w:rFonts",
    "w:b",
    "w:bCs",
    "w:i",
    "w:iCs",
    "w:caps",
    "w:smallCaps",
    "w:strike",
    "w:dstrike",
    "w:outline",
    "w:shadow",
    "w:emboss",
    "w:imprint",
    "w:noProof",
    "w:snapToGrid",
    "w:vanish",
    "w:webHidden",
    "w:color",
    "w:spacing",
    "w:w",
    "w:kern",
    "w:position",
    "w:sz",
    "w:szCs",
    "w:highlight",
    "w:u",
    "w:effect",
    "w:bdr",
    "w:shd",
    "w:fitText",
    "w:vertAlign",
    "w:rtl",
    "w:cs",
    "w:em",
    "w:lang",
    "w:eastAsianLayout",
    "w:specVanish",
];

/// One `<w:pPr>` or `<w:rPr>` child, kept whole.
struct Child {
    name: String,
    xml: String,
}

/// Split a properties element into its children.
fn children_of(container_xml: &str, tag: &str) -> Vec<Child> {
    let mut out = Vec::new();
    let Some(open_end) = container_xml.find('>') else {
        return out;
    };
    if container_xml[..=open_end].ends_with("/>") {
        return out; // `<w:pPr/>` has no children
    }
    let close = format!("</{tag}>");
    let inner_end = container_xml.rfind(&close).unwrap_or(container_xml.len());
    if open_end + 1 >= inner_end {
        return out;
    }
    let inner = &container_xml[open_end + 1..inner_end];

    let mut i = 0usize;
    while let Some(rel) = inner[i..].find('<') {
        let start = i + rel;
        let Some(name) = element_name(&inner[start..]) else {
            break;
        };
        let Some(xml) = parse::element(&inner[start..], &name) else {
            break;
        };
        i = start + xml.len();
        out.push(Child { name, xml });
    }
    out
}

fn element_name(xml: &str) -> Option<String> {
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

/// Sort children into schema order, leaving unknown ones next to the known
/// element they followed.
fn sort_by_schema(children: &mut Vec<Child>, order: &[&str]) {
    let rank_of = |name: &str| order.iter().position(|o| *o == name);

    // Give every child a rank: known ones their own, unknown ones the rank of
    // the previous known sibling (or -1, so they stay at the front).
    let mut ranked: Vec<(i64, usize, &Child)> = Vec::with_capacity(children.len());
    let mut last_known: i64 = -1;
    for (i, c) in children.iter().enumerate() {
        let rank = match rank_of(&c.name) {
            Some(r) => {
                last_known = r as i64;
                last_known
            }
            None => last_known,
        };
        ranked.push((rank, i, c));
    }
    // Stable by (rank, original position): equal ranks keep source order.
    ranked.sort_by_key(|(rank, i, _)| (*rank, *i));

    let sorted: Vec<Child> = ranked
        .into_iter()
        .map(|(_, _, c)| Child {
            name: c.name.clone(),
            xml: c.xml.clone(),
        })
        .collect();
    *children = sorted;
}

/// Replace the child named `name`, or remove it when `xml` is `None`, or add
/// it when it is not there.
fn set_child(children: &mut Vec<Child>, name: &str, xml: Option<String>) {
    let at = children.iter().position(|c| c.name == name);
    match (at, xml) {
        (Some(i), Some(x)) => children[i].xml = x,
        (Some(i), None) => {
            children.remove(i);
        }
        (None, Some(x)) => children.push(Child {
            name: name.to_string(),
            xml: x,
        }),
        (None, None) => {}
    }
}

// ---------------------------------------------------------------------------
// Paragraph properties
// ---------------------------------------------------------------------------

/// Build `<w:pPr>` for `fmt`, patching `base` when the paragraph came from the
/// source document.
///
/// `list_num_id` is the `numId` to reference for a bullet or numbered list;
/// `None` removes the numbering entirely.
pub fn paragraph_properties(fmt: &ParaFmt, base: Option<&str>, list_num_id: Option<u32>) -> String {
    let mut children = base.map(|b| children_of(b, "w:pPr")).unwrap_or_default();

    set_child(
        &mut children,
        "w:pStyle",
        (!fmt.style_id.is_empty())
            .then(|| format!(r#"<w:pStyle w:val="{}"/>"#, escape(&fmt.style_id))),
    );

    set_child(
        &mut children,
        "w:jc",
        fmt.align.map(|a| format!(r#"<w:jc w:val="{}"/>"#, a.val())),
    );

    set_child(
        &mut children,
        "w:numPr",
        match (fmt.list, list_num_id) {
            (ListKind::None, _) | (_, None) => None,
            (_, Some(id)) => Some(format!(
                r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{id}"/></w:numPr>"#,
                fmt.list_level
            )),
        },
    );

    set_child(&mut children, "w:ind", indent_element(fmt));
    set_child(&mut children, "w:spacing", spacing_element(fmt));

    if children.is_empty() {
        return String::new();
    }
    sort_by_schema(&mut children, &PPR_ORDER);

    let mut out = String::with_capacity(64 + children.iter().map(|c| c.xml.len()).sum::<usize>());
    out.push_str("<w:pPr>");
    for c in &children {
        out.push_str(&c.xml);
    }
    out.push_str("</w:pPr>");
    out
}

fn indent_element(fmt: &ParaFmt) -> Option<String> {
    if fmt.indent_left == 0 && fmt.indent_right == 0 && fmt.indent_first_line == 0 {
        return None;
    }
    let mut el = String::from("<w:ind");
    if fmt.indent_left != 0 {
        el.push_str(&format!(r#" w:left="{}""#, fmt.indent_left));
    }
    if fmt.indent_right != 0 {
        el.push_str(&format!(r#" w:right="{}""#, fmt.indent_right));
    }
    // Word stores a hanging indent as a positive number in its own attribute.
    if fmt.indent_first_line > 0 {
        el.push_str(&format!(r#" w:firstLine="{}""#, fmt.indent_first_line));
    } else if fmt.indent_first_line < 0 {
        el.push_str(&format!(r#" w:hanging="{}""#, -fmt.indent_first_line));
    }
    el.push_str("/>");
    Some(el)
}

fn spacing_element(fmt: &ParaFmt) -> Option<String> {
    if fmt.space_before == 0 && fmt.space_after == 0 && fmt.line_spacing == 0 {
        return None;
    }
    let mut el = String::from("<w:spacing");
    if fmt.space_before != 0 {
        el.push_str(&format!(r#" w:before="{}""#, fmt.space_before));
    }
    if fmt.space_after != 0 {
        el.push_str(&format!(r#" w:after="{}""#, fmt.space_after));
    }
    if fmt.line_spacing != 0 {
        el.push_str(&format!(
            r#" w:line="{}" w:lineRule="auto""#,
            fmt.line_spacing
        ));
    }
    el.push_str("/>");
    Some(el)
}

// ---------------------------------------------------------------------------
// Run properties
// ---------------------------------------------------------------------------

/// Build `<w:rPr>` for `fmt`, re-inserting the unmodelled children in `extra`.
pub fn run_properties(fmt: &RunFmt, extra: &str) -> String {
    // `extra` is a bare list of children; wrap it so it can be split.
    let mut children = if extra.is_empty() {
        Vec::new()
    } else {
        children_of(&format!("<w:rPr>{extra}</w:rPr>"), "w:rPr")
    };

    set_child(
        &mut children,
        "w:rFonts",
        (!fmt.font.is_empty()).then(|| {
            let f = escape(&fmt.font);
            format!(r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:cs="{f}"/>"#)
        }),
    );
    set_child(&mut children, "w:b", fmt.bold.then(|| "<w:b/>".to_string()));
    set_child(
        &mut children,
        "w:bCs",
        fmt.bold.then(|| "<w:bCs/>".to_string()),
    );
    set_child(
        &mut children,
        "w:i",
        fmt.italic.then(|| "<w:i/>".to_string()),
    );
    set_child(
        &mut children,
        "w:iCs",
        fmt.italic.then(|| "<w:iCs/>".to_string()),
    );
    set_child(
        &mut children,
        "w:strike",
        fmt.strike.then(|| "<w:strike/>".to_string()),
    );
    set_child(
        &mut children,
        "w:color",
        (!fmt.color.is_empty()).then(|| format!(r#"<w:color w:val="{}"/>"#, escape(&fmt.color))),
    );
    set_child(
        &mut children,
        "w:sz",
        (fmt.size_half_pt > 0).then(|| format!(r#"<w:sz w:val="{}"/>"#, fmt.size_half_pt)),
    );
    set_child(
        &mut children,
        "w:szCs",
        (fmt.size_half_pt > 0).then(|| format!(r#"<w:szCs w:val="{}"/>"#, fmt.size_half_pt)),
    );
    set_child(
        &mut children,
        "w:highlight",
        (!fmt.highlight.is_empty())
            .then(|| format!(r#"<w:highlight w:val="{}"/>"#, escape(&fmt.highlight))),
    );
    set_child(
        &mut children,
        "w:u",
        fmt.underline
            .then(|| r#"<w:u w:val="single"/>"#.to_string()),
    );
    set_child(
        &mut children,
        "w:vertAlign",
        (fmt.vert != VertAlign::Baseline)
            .then(|| format!(r#"<w:vertAlign w:val="{}"/>"#, fmt.vert.val())),
    );

    if children.is_empty() {
        return String::new();
    }
    sort_by_schema(&mut children, &RPR_ORDER);

    let mut out = String::from("<w:rPr>");
    for c in &children {
        out.push_str(&c.xml);
    }
    out.push_str("</w:rPr>");
    out
}

// ---------------------------------------------------------------------------
// Runs and paragraphs
// ---------------------------------------------------------------------------

/// Serialise one run.
///
/// Newlines become `<w:br/>` and tabs `<w:tab/>`, because a literal newline
/// inside `<w:t>` is whitespace to Word, not a line break. `xml:space` is
/// always set, or leading and trailing spaces are silently eaten.
pub fn run(r: &Run) -> String {
    if r.text.is_empty() {
        return String::new();
    }
    let props = run_properties(&r.fmt, &r.extra);
    let mut out = String::with_capacity(r.text.len() + props.len() + 48);
    out.push_str("<w:r>");
    out.push_str(&props);

    for (i, line) in r.text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<w:br/>");
        }
        for (j, piece) in line.split('\t').enumerate() {
            if j > 0 {
                out.push_str("<w:tab/>");
            }
            if piece.is_empty() {
                continue;
            }
            out.push_str(r#"<w:t xml:space="preserve">"#);
            out.push_str(&escape(piece));
            out.push_str("</w:t>");
        }
    }
    out.push_str("</w:r>");
    out
}

/// Serialise a whole paragraph.
///
/// `base` is the original `<w:p>` when this paragraph came from the source
/// document: its opening tag attributes and its unmodelled paragraph
/// properties are preserved.
pub fn paragraph(block: &Block, base: Option<&str>, list_num_id: Option<u32>) -> String {
    let base_ppr = base.and_then(|b| parse::element(b, "w:pPr"));
    let props = paragraph_properties(&block.fmt, base_ppr.as_deref(), list_num_id);

    // Preserve attributes on the original `<w:p …>`. A blank paragraph is
    // written `<w:p/>`, and copying that verbatim would emit `<w:p/>…</w:p>` —
    // malformed, and Word refuses the file. Convert it to a real open tag.
    let open = match base.and_then(|b| b.find('>').map(|i| &b[..=i])) {
        Some(tag) => match tag.strip_suffix("/>") {
            Some(head) => format!("{head}>"),
            None => tag.to_string(),
        },
        None => "<w:p>".to_string(),
    };

    let mut out = String::with_capacity(block.text.len() * 2 + props.len() + 64);
    out.push_str(&open);
    out.push_str(&props);

    // An image paragraph keeps its drawing; the runs around it are text the
    // user may have typed next to the picture.
    if let Some(existing) = base.and_then(drawing_of) {
        out.push_str(&existing);
    }
    for r in &block.runs {
        out.push_str(&run(r));
    }
    out.push_str("</w:p>");
    out
}

/// The `<w:r>` wrapping a `<w:drawing>` in a paragraph, if there is one.
fn drawing_of(paragraph_xml: &str) -> Option<String> {
    let drawing_at = paragraph_xml.find("<w:drawing")?;
    // Walk back to the `<w:r>` that contains it so the run properties survive.
    let run_start = paragraph_xml[..drawing_at].rfind("<w:r>")?;
    parse::element(&paragraph_xml[run_start..], "w:r")
}

// ---------------------------------------------------------------------------
// Pictures
// ---------------------------------------------------------------------------

/// A paragraph holding one inline picture.
///
/// Every namespace is declared on the element that uses it, so this is valid
/// in a document whose root only declares `w:` — which is exactly what
/// [`crate::empty_document`] writes.
pub fn image_paragraph(rel_id: &str, id: u32, cx: i64, cy: i64, name: &str) -> String {
    let cx = cx.max(1);
    let cy = cy.max(1);
    let safe = escape(name);

    const NS_WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
    const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
    const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
    const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    let mut out = String::with_capacity(1400);
    out.push_str(r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:drawing>"#);
    out.push_str(&format!(
        r#"<wp:inline xmlns:wp="{NS_WP}" distT="0" distB="0" distL="0" distR="0">"#
    ));
    out.push_str(&format!(r#"<wp:extent cx="{cx}" cy="{cy}"/>"#));
    out.push_str(r#"<wp:effectExtent l="0" t="0" r="0" b="0"/>"#);
    out.push_str(&format!(r#"<wp:docPr id="{id}" name="{safe}"/>"#));
    out.push_str(&format!(
        r#"<wp:cNvGraphicFramePr><a:graphicFrameLocks xmlns:a="{NS_A}" noChangeAspect="1"/></wp:cNvGraphicFramePr>"#
    ));
    out.push_str(&format!(r#"<a:graphic xmlns:a="{NS_A}">"#));
    out.push_str(&format!(r#"<a:graphicData uri="{NS_PIC}">"#));
    out.push_str(&format!(r#"<pic:pic xmlns:pic="{NS_PIC}">"#));
    out.push_str(&format!(
        r#"<pic:nvPicPr><pic:cNvPr id="{id}" name="{safe}"/><pic:cNvPicPr/></pic:nvPicPr>"#
    ));
    out.push_str(&format!(
        r#"<pic:blipFill><a:blip xmlns:r="{NS_R}" r:embed="{rel_id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#
    ));
    out.push_str(&format!(
        r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#
    ));
    out.push_str("</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>");
    out
}

// ---------------------------------------------------------------------------
// Package parts
// ---------------------------------------------------------------------------

/// Add relationships for newly inserted media to a relationships part.
pub fn with_relationships(rels_xml: &str, media: &[Media]) -> String {
    if media.is_empty() {
        return rels_xml.to_string();
    }
    let mut added = String::new();
    for m in media {
        let target = m.part.strip_prefix("word/").unwrap_or(&m.part);
        added.push_str(&format!(
            r#"<Relationship Id="{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="{}"/>"#,
            m.rel_id,
            escape(target)
        ));
    }
    match rels_xml.rfind("</Relationships>") {
        Some(at) => format!("{}{}{}", &rels_xml[..at], added, &rels_xml[at..]),
        // No closing tag means the part is not what we think it is; leaving it
        // alone is the only safe answer, and the save gate refuses separately.
        None => rels_xml.to_string(),
    }
}

/// Ensure `[Content_Types].xml` declares a default for every extension used
/// by newly inserted media, plus an override for a numbering part we added.
pub fn with_content_types(xml: &str, media: &[Media], numbering: bool) -> String {
    let mut added = String::new();

    for ext in media
        .iter()
        .map(|m| m.ext.to_ascii_lowercase())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let needle = format!(r#"Extension="{ext}""#);
        if xml.contains(&needle) || added.contains(&needle) {
            continue;
        }
        let ct = content_type_for(&ext);
        added.push_str(&format!(
            r#"<Default Extension="{ext}" ContentType="{ct}"/>"#
        ));
    }

    if numbering && !xml.contains("/word/numbering.xml") {
        added.push_str(
            r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#,
        );
    }

    if added.is_empty() {
        return xml.to_string();
    }
    match xml.rfind("</Types>") {
        Some(at) => format!("{}{}{}", &xml[..at], added, &xml[at..]),
        None => xml.to_string(),
    }
}

/// The media type for an image extension.
pub fn content_type_for(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        _ => "application/octet-stream",
    }
}

/// Add a relationship to the numbering part when the document has none.
pub fn with_numbering_relationship(rels_xml: &str, rel_id: &str) -> String {
    if rels_xml.contains("/numbering") {
        return rels_xml.to_string();
    }
    let added = format!(
        r#"<Relationship Id="{rel_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#
    );
    match rels_xml.rfind("</Relationships>") {
        Some(at) => format!("{}{}{}", &rels_xml[..at], added, &rels_xml[at..]),
        None => rels_xml.to_string(),
    }
}

/// A numbering part defining one bullet list and one numbered list.
///
/// `base` ids are chosen by the caller from what the document already uses, so
/// this never collides with a list the document defines itself.
pub fn numbering_part(
    bullet_num: u32,
    number_num: u32,
    bullet_abs: u32,
    number_abs: u32,
) -> String {
    let levels = |fmt: &str, font: &str| {
        (0..9)
            .map(|i| {
                let indent = 720 * (i + 1);
                let glyph = if fmt == "bullet" {
                    // Word cycles bullet glyphs by level; so do we.
                    ["\u{f0b7}", "o", "\u{f0a7}"][(i as usize) % 3].to_string()
                } else {
                    format!("%{}.", i + 1)
                };
                let mut lvl = String::with_capacity(240);
                lvl.push_str(&format!(
                    r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/>"#
                ));
                lvl.push_str(&format!(
                    r#"<w:lvlText w:val="{}"/><w:lvlJc w:val="left"/>"#,
                    escape(&glyph)
                ));
                lvl.push_str(&format!(
                    r#"<w:pPr><w:ind w:left="{indent}" w:hanging="360"/></w:pPr>{font}</w:lvl>"#
                ));
                lvl
            })
            .collect::<String>()
    };

    let bullet_font =
        r#"<w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol" w:hint="default"/></w:rPr>"#;

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:abstractNum w:abstractNumId="{bullet_abs}">{}</w:abstractNum>
<w:abstractNum w:abstractNumId="{number_abs}">{}</w:abstractNum>
<w:num w:numId="{bullet_num}"><w:abstractNumId w:val="{bullet_abs}"/></w:num>
<w:num w:numId="{number_num}"><w:abstractNumId w:val="{number_abs}"/></w:num>
</w:numbering>"#,
        levels("bullet", bullet_font),
        levels("decimal", ""),
    )
}

/// Append our bullet and decimal definitions to an existing numbering part.
pub fn extend_numbering(
    existing: &str,
    bullet_num: u32,
    number_num: u32,
    bullet_abs: u32,
    number_abs: u32,
) -> String {
    let fresh = numbering_part(bullet_num, number_num, bullet_abs, number_abs);
    let Some(body_start) = fresh.find("<w:abstractNum") else {
        return existing.to_string();
    };
    let Some(body_end) = fresh.rfind("</w:numbering>") else {
        return existing.to_string();
    };
    let additions = &fresh[body_start..body_end];

    // `<w:abstractNum>` must precede `<w:num>`, so insert the abstract
    // definitions before the first `<w:num ` and the concrete ones at the end.
    let Some(split) = additions.find("<w:num ") else {
        return existing.to_string();
    };
    let (abstracts, nums) = additions.split_at(split);

    let with_abstracts = match existing.find("<w:num ") {
        Some(at) => format!("{}{}{}", &existing[..at], abstracts, &existing[at..]),
        None => match existing.rfind("</w:numbering>") {
            Some(at) => format!("{}{}{}", &existing[..at], abstracts, &existing[at..]),
            None => return existing.to_string(),
        },
    };

    match with_abstracts.rfind("</w:numbering>") {
        Some(at) => format!("{}{}{}", &with_abstracts[..at], nums, &with_abstracts[at..]),
        None => with_abstracts,
    }
}

/// Apply page setup to the body XML by patching the final `<w:sectPr>`.
///
/// A document with no section properties gets one, because Word treats its
/// absence as "whatever the application defaults to" and that is not something
/// the user can see or control.
pub fn with_page_setup(document_xml: &str, page: &PageSetup) -> String {
    let pg_sz = format!(
        r#"<w:pgSz w:w="{}" w:h="{}"{}/>"#,
        page.width,
        page.height,
        if page.landscape {
            r#" w:orient="landscape""#
        } else {
            ""
        }
    );
    let pg_mar = format!(
        r#"<w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="708" w:footer="708" w:gutter="0"/>"#,
        page.margin_top, page.margin_right, page.margin_bottom, page.margin_left
    );

    let Some(sect) = parse::last_element(document_xml, "w:sectPr") else {
        let block = format!("<w:sectPr>{pg_sz}{pg_mar}</w:sectPr>");
        return match document_xml.rfind("</w:body>") {
            Some(at) => format!("{}{}{}", &document_xml[..at], block, &document_xml[at..]),
            None => document_xml.to_string(),
        };
    };

    let mut children = children_of(&sect, "w:sectPr");
    set_child(&mut children, "w:pgSz", Some(pg_sz));
    set_child(&mut children, "w:pgMar", Some(pg_mar));
    // `<w:pgSz>` precedes `<w:pgMar>`; everything else keeps its order, and
    // both are near the front of the sequence in any real document.
    sort_by_schema(
        &mut children,
        &[
            "w:headerReference",
            "w:footerReference",
            "w:footnotePr",
            "w:endnotePr",
            "w:type",
            "w:pgSz",
            "w:pgMar",
            "w:paperSrc",
            "w:pgBorders",
            "w:lnNumType",
            "w:pgNumType",
            "w:cols",
            "w:formProt",
            "w:vAlign",
            "w:noEndnote",
            "w:titlePg",
            "w:textDirection",
            "w:bidi",
            "w:rtlGutter",
            "w:docGrid",
            "w:printerSettings",
        ],
    );

    let mut rebuilt = String::from("<w:sectPr");
    // Keep attributes on the original `<w:sectPr …>` (rsid bookkeeping).
    if let Some(gt) = sect.find('>') {
        let head = &sect[..gt];
        if let Some(attrs) = head.strip_prefix("<w:sectPr") {
            rebuilt.push_str(attrs.trim_end_matches('/'));
        }
    }
    rebuilt.push('>');
    for c in &children {
        rebuilt.push_str(&c.xml);
    }
    rebuilt.push_str("</w:sectPr>");

    document_xml.replacen(&sect, &rebuilt, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Align, Block};

    #[test]
    fn paragraph_properties_land_in_schema_order() {
        let fmt = ParaFmt {
            style_id: "Heading1".into(),
            align: Some(Align::Center),
            indent_left: 720,
            space_after: 120,
            ..Default::default()
        };
        let ppr = paragraph_properties(&fmt, None, None);
        let style = ppr.find("w:pStyle").unwrap();
        let spacing = ppr.find("w:spacing").unwrap();
        let ind = ppr.find("<w:ind").unwrap();
        let jc = ppr.find("w:jc").unwrap();
        assert!(style < spacing, "pStyle precedes spacing");
        assert!(spacing < ind, "spacing precedes ind");
        assert!(ind < jc, "ind precedes jc");
    }

    #[test]
    fn unmodelled_paragraph_properties_survive_a_rewrite() {
        let base = r#"<w:pPr><w:pStyle w:val="Normal"/><w:pBdr><w:top w:val="single"/></w:pBdr><w:jc w:val="left"/></w:pPr>"#;
        let fmt = ParaFmt {
            align: Some(Align::Right),
            ..Default::default()
        };
        let out = paragraph_properties(&fmt, Some(base), None);
        assert!(out.contains("w:pBdr"), "borders must survive: {out}");
        assert!(
            out.contains(r#"<w:jc w:val="right"/>"#),
            "alignment updated"
        );
        assert!(
            !out.contains("w:pStyle"),
            "an empty style id clears the style"
        );
    }

    #[test]
    fn run_properties_keep_unmodelled_children_and_order() {
        let fmt = RunFmt {
            bold: true,
            size_half_pt: 28,
            color: "FF0000".into(),
            ..Default::default()
        };
        let rpr = run_properties(
            &fmt,
            r#"<w:rStyle w:val="Emphasis"/><w:lang w:val="en-GB"/>"#,
        );
        assert!(rpr.find("w:rStyle").unwrap() < rpr.find("<w:b/>").unwrap());
        assert!(rpr.find("w:color").unwrap() < rpr.find("<w:sz ").unwrap());
        assert!(rpr.contains("w:lang"), "unmodelled props survive");
    }

    #[test]
    fn a_plain_run_gets_no_properties_element() {
        assert_eq!(run_properties(&RunFmt::default(), ""), "");
    }

    #[test]
    fn newlines_and_tabs_become_breaks() {
        let xml = run(&Run::plain("a\nb\tc"));
        assert!(xml.contains("<w:br/>"));
        assert!(xml.contains("<w:tab/>"));
        assert!(xml.contains(r#"xml:space="preserve""#));
    }

    #[test]
    fn text_is_escaped() {
        assert!(run(&Run::plain("a < b & c")).contains("a &lt; b &amp; c"));
    }

    #[test]
    fn a_self_closing_source_paragraph_becomes_a_real_element() {
        let block = Block::new(ParaFmt::default(), vec![Run::plain("hello")]);
        let out = paragraph(&block, Some("<w:p/>"), None);
        assert!(out.starts_with("<w:p>"), "got {out}");
        assert!(out.ends_with("</w:p>"));
        assert!(!out.contains("<w:p/>"));
    }

    #[test]
    fn paragraph_attributes_are_preserved() {
        let block = Block::new(ParaFmt::default(), vec![Run::plain("x")]);
        let out = paragraph(&block, Some(r#"<w:p w:rsidR="00A1"></w:p>"#), None);
        assert!(out.starts_with(r#"<w:p w:rsidR="00A1">"#));
    }

    #[test]
    fn an_image_run_survives_editing_the_paragraph_text() {
        let base = r#"<w:p><w:r><w:drawing><wp:inline/></w:drawing></w:r></w:p>"#;
        let block = Block::new(ParaFmt::default(), vec![Run::plain("caption")]);
        let out = paragraph(&block, Some(base), None);
        assert!(
            out.contains("<w:drawing>"),
            "the picture must survive: {out}"
        );
        assert!(out.contains("caption"));
    }

    #[test]
    fn content_types_gain_one_default_per_extension() {
        let media = |ext: &str| Media {
            part: format!("word/media/x.{ext}"),
            rel_id: "rId99".into(),
            ext: ext.into(),
            bytes: std::sync::Arc::new(Vec::new()),
        };
        let xml = r#"<Types><Default Extension="xml" ContentType="application/xml"/></Types>"#;
        let out = with_content_types(xml, &[media("png"), media("png"), media("jpeg")], false);
        assert_eq!(out.matches(r#"Extension="png""#).count(), 1);
        assert!(out.contains("image/jpeg"));
    }

    #[test]
    fn page_setup_patches_the_existing_section() {
        let xml = r#"<w:body><w:p/><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:cols w:space="708"/></w:sectPr></w:body>"#;
        let page = PageSetup {
            width: 12240,
            height: 15840,
            margin_left: 720,
            ..PageSetup::default()
        };
        let out = with_page_setup(xml, &page);
        assert!(out.contains(r#"w:w="12240""#));
        assert!(out.contains(r#"w:left="720""#));
        assert!(out.contains("w:cols"), "unmodelled section props survive");
        assert_eq!(out.matches("<w:sectPr").count(), 1);
    }

    #[test]
    fn page_setup_is_added_when_the_document_has_none() {
        let out = with_page_setup("<w:body><w:p/></w:body>", &PageSetup::default());
        assert!(out.contains("<w:sectPr>"));
        assert!(out.find("<w:sectPr>").unwrap() < out.find("</w:body>").unwrap());
    }

    #[test]
    fn an_image_paragraph_declares_every_namespace_it_uses() {
        let xml = image_paragraph("rId7", 1, 914_400, 457_200, "Picture 1");
        for prefix in ["xmlns:wp=", "xmlns:a=", "xmlns:pic=", "xmlns:r="] {
            assert!(xml.contains(prefix), "missing {prefix} in {xml}");
        }
        assert!(xml.contains(r#"r:embed="rId7""#));
        assert!(!xml.contains('\\'), "no stray line-continuation marks");
    }

    #[test]
    fn extending_numbering_keeps_abstracts_before_nums() {
        let existing = r#"<w:numbering><w:abstractNum w:abstractNumId="0"/><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;
        let out = extend_numbering(existing, 900, 901, 900, 901);
        let last_abstract = out.rfind("<w:abstractNum ").unwrap();
        let first_num = out.find("<w:num ").unwrap();
        assert!(last_abstract < first_num, "got {out}");
        assert!(out.contains(r#"w:numId="900""#));
    }
}
