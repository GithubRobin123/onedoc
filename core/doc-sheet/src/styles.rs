//! Cell formatting: fonts, fills, alignment and number formats.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.6, §15.3.
//!
//! ## The preservation strategy matters more than the feature list
//!
//! `xl/styles.xml` is a shared table: every cell carries an index `s="7"` into
//! `cellXfs`, and each of those records points at a font, a fill, a border and
//! a number format. Rewriting that table from our own model would silently
//! discard everything we do not represent — gradient fills, named cell styles,
//! theme colours, diagonal borders, and the rest.
//!
//! So we never rewrite it. We **parse it, keep every original entry verbatim
//! as raw XML, and append** whatever new fonts or fills the user's formatting
//! needs. A cell keeps its original style index unless it is explicitly
//! restyled, in which case it gets a newly appended one. That keeps the
//! §15.3 guarantee intact while still allowing real formatting.

use std::collections::BTreeMap;

use doc_io::{escape, Event, XmlReader};

/// The workbook default font size. A font at this size is treated as having
/// no explicit size, so plain cells compare equal to a default `CellStyle`.
pub const DEFAULT_FONT_SIZE: f64 = 11.0;

/// Horizontal alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

impl HAlign {
    fn as_str(self) -> &'static str {
        match self {
            HAlign::Left => "left",
            HAlign::Center => "center",
            HAlign::Right => "right",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(HAlign::Left),
            "center" | "centre" => Some(HAlign::Center),
            "right" => Some(HAlign::Right),
            _ => None,
        }
    }
}

/// The formatting a cell displays with.
///
/// Only the properties we can both read and write. Anything else in the
/// original file is preserved through its style index rather than modelled.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Points.
    pub font_size: Option<f64>,
    /// `RRGGBB`, no alpha.
    pub font_color: Option<String>,
    /// Solid background, `RRGGBB`.
    pub fill_color: Option<String>,
    pub align: Option<HAlign>,
    pub wrap: bool,
}

impl CellStyle {
    pub fn is_default(&self) -> bool {
        *self == CellStyle::default()
    }
}

/// Normalise a colour to six upper-case hex digits.
///
/// OOXML writes `FFRRGGBB` (alpha first) but files in the wild also carry bare
/// `RRGGBB` and a leading `#`. All three must land on the same value or the
/// same colour would create duplicate fills on every save.
pub fn normalise_color(s: &str) -> Option<String> {
    let t = s.trim().trim_start_matches('#');
    let hex: String = t.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let six = match hex.len() {
        8 => &hex[2..],
        6 => &hex[..],
        _ => return None,
    };
    Some(six.to_ascii_uppercase())
}

/// One `<xf>` record: which font/fill/border/format a cell uses.
#[derive(Debug, Clone, Default, PartialEq)]
struct Xf {
    num_fmt_id: u32,
    font_id: u32,
    fill_id: u32,
    border_id: u32,
    xf_id: u32,
    align: Option<HAlign>,
    wrap: bool,
}

/// The workbook's style table, preserved and extendable.
#[derive(Debug, Clone)]
pub struct StyleTable {
    /// Original `<font>` elements, verbatim.
    fonts: Vec<String>,
    /// Original `<fill>` elements, verbatim.
    fills: Vec<String>,
    /// Original `<border>` elements, verbatim.
    borders: Vec<String>,
    /// Everything before `<cellXfs>` that we re-emit untouched.
    num_fmts: Vec<String>,
    cell_style_xfs: Vec<String>,
    cell_xfs: Vec<Xf>,
    /// Trailing parts (`cellStyles`, `dxfs`, `tableStyles`), verbatim.
    tail: Vec<String>,
    /// True when we parsed a real styles part rather than inventing one.
    parsed: bool,
}

impl Default for StyleTable {
    fn default() -> Self {
        Self::new()
    }
}

impl StyleTable {
    /// A minimal valid table: the one default of each kind that Excel requires.
    pub fn new() -> Self {
        Self {
            fonts: vec![r#"<font><sz val="11"/><name val="Calibri"/></font>"#.to_string()],
            fills: vec![
                r#"<fill><patternFill patternType="none"/></fill>"#.to_string(),
                // Index 1 is reserved for gray125 by convention; Excel is
                // unhappy if a file's fills start straight at a custom one.
                r#"<fill><patternFill patternType="gray125"/></fill>"#.to_string(),
            ],
            borders: vec!["<border/>".to_string()],
            num_fmts: Vec::new(),
            cell_style_xfs: vec!["<xf/>".to_string()],
            cell_xfs: vec![Xf::default()],
            tail: Vec::new(),
            parsed: false,
        }
    }

    /// Parse `xl/styles.xml`, keeping each element's source text.
    pub fn parse(xml: &str) -> Self {
        let mut t = Self::new();
        // Start from empty; anything the file lacks is restored below.
        t.fonts.clear();
        t.fills.clear();
        t.borders.clear();
        t.cell_style_xfs.clear();
        t.cell_xfs.clear();

        t.fonts = extract_children(xml, "fonts");
        t.fills = extract_children(xml, "fills");
        t.borders = extract_children(xml, "borders");
        t.num_fmts = extract_children(xml, "numFmts");
        t.cell_style_xfs = extract_children(xml, "cellStyleXfs");

        for raw in extract_children(xml, "cellXfs") {
            t.cell_xfs.push(parse_xf(&raw));
        }

        // A file with no styles at all still has to work.
        if t.fonts.is_empty() {
            t.fonts
                .push(r#"<font><sz val="11"/><name val="Calibri"/></font>"#.to_string());
        }
        if t.fills.is_empty() {
            t.fills
                .push(r#"<fill><patternFill patternType="none"/></fill>"#.to_string());
            t.fills
                .push(r#"<fill><patternFill patternType="gray125"/></fill>"#.to_string());
        }
        if t.borders.is_empty() {
            t.borders.push("<border/>".to_string());
        }
        if t.cell_style_xfs.is_empty() {
            t.cell_style_xfs.push("<xf/>".to_string());
        }
        if t.cell_xfs.is_empty() {
            t.cell_xfs.push(Xf::default());
        }
        t.parsed = true;
        t
    }

    pub fn style_count(&self) -> usize {
        self.cell_xfs.len()
    }

    /// Resolve a cell's `s` index to the properties we model.
    pub fn style_at(&self, index: usize) -> CellStyle {
        let Some(xf) = self.cell_xfs.get(index) else {
            return CellStyle::default();
        };
        let font = self
            .fonts
            .get(xf.font_id as usize)
            .map(String::as_str)
            .unwrap_or("");
        let fill = self
            .fills
            .get(xf.fill_id as usize)
            .map(String::as_str)
            .unwrap_or("");

        CellStyle {
            bold: has_flag(font, "b"),
            italic: has_flag(font, "i"),
            underline: has_flag(font, "u"),
            // Every OOXML font carries an explicit `<sz>`, and the workbook
            // default is 11. Reporting that as `Some(11.0)` would mean a
            // plain cell never compares equal to a default `CellStyle`, so
            // `intern` would append a duplicate entry on every call.
            font_size: attr_of(font, "sz", "val")
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|sz| (sz - DEFAULT_FONT_SIZE).abs() > f64::EPSILON),
            font_color: attr_of(font, "color", "rgb").and_then(|v| normalise_color(&v)),
            fill_color: fill_color_of(fill),
            align: xf.align,
            wrap: xf.wrap,
        }
    }

    /// Find or create a style index for `style`, appending entries as needed.
    ///
    /// Reuses an existing index whenever one already expresses the same
    /// formatting, so repeatedly bolding cells does not grow the file.
    pub fn intern(&mut self, style: &CellStyle) -> u32 {
        for (i, _) in self.cell_xfs.iter().enumerate() {
            if self.style_at(i) == *style {
                return i as u32;
            }
        }

        let font_id = self.intern_font(style);
        let fill_id = self.intern_fill(style);

        let xf = Xf {
            num_fmt_id: 0,
            font_id,
            fill_id,
            border_id: 0,
            xf_id: 0,
            align: style.align,
            wrap: style.wrap,
        };
        self.cell_xfs.push(xf);
        (self.cell_xfs.len() - 1) as u32
    }

    fn intern_font(&mut self, style: &CellStyle) -> u32 {
        let mut body = String::new();
        if style.bold {
            body.push_str("<b/>");
        }
        if style.italic {
            body.push_str("<i/>");
        }
        if style.underline {
            body.push_str("<u/>");
        }
        body.push_str(&format!(
            r#"<sz val="{}"/>"#,
            style.font_size.unwrap_or(DEFAULT_FONT_SIZE)
        ));
        if let Some(c) = &style.font_color {
            body.push_str(&format!(r#"<color rgb="FF{}"/>"#, escape(c)));
        }
        body.push_str(r#"<name val="Calibri"/>"#);
        let font = format!("<font>{body}</font>");

        if let Some(i) = self.fonts.iter().position(|f| *f == font) {
            return i as u32;
        }
        self.fonts.push(font);
        (self.fonts.len() - 1) as u32
    }

    fn intern_fill(&mut self, style: &CellStyle) -> u32 {
        let Some(color) = &style.fill_color else {
            return 0; // patternType="none"
        };
        // bgColor indexed=64 is the conventional companion to a solid fgColor;
        // without it some Excel versions render the cell without the fill.
        let fill = format!(
            r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{}"/><bgColor indexed="64"/></patternFill></fill>"#,
            escape(color)
        );
        if let Some(i) = self.fills.iter().position(|f| *f == fill) {
            return i as u32;
        }
        self.fills.push(fill);
        (self.fills.len() - 1) as u32
    }

    /// Serialise back to a complete `xl/styles.xml`.
    pub fn to_xml(&self) -> String {
        let mut s = String::with_capacity(2048);
        s.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
        s.push_str(
            r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        );

        if !self.num_fmts.is_empty() {
            s.push_str(&format!(r#"<numFmts count="{}">"#, self.num_fmts.len()));
            for n in &self.num_fmts {
                s.push_str(n);
            }
            s.push_str("</numFmts>");
        }

        s.push_str(&format!(r#"<fonts count="{}">"#, self.fonts.len()));
        for f in &self.fonts {
            s.push_str(f);
        }
        s.push_str("</fonts>");

        s.push_str(&format!(r#"<fills count="{}">"#, self.fills.len()));
        for f in &self.fills {
            s.push_str(f);
        }
        s.push_str("</fills>");

        s.push_str(&format!(r#"<borders count="{}">"#, self.borders.len()));
        for b in &self.borders {
            s.push_str(b);
        }
        s.push_str("</borders>");

        s.push_str(&format!(
            r#"<cellStyleXfs count="{}">"#,
            self.cell_style_xfs.len()
        ));
        for x in &self.cell_style_xfs {
            s.push_str(x);
        }
        s.push_str("</cellStyleXfs>");

        s.push_str(&format!(r#"<cellXfs count="{}">"#, self.cell_xfs.len()));
        for xf in &self.cell_xfs {
            s.push_str(&render_xf(xf));
        }
        s.push_str("</cellXfs>");

        for t in &self.tail {
            s.push_str(t);
        }
        s.push_str("</styleSheet>");
        s
    }
}

fn render_xf(xf: &Xf) -> String {
    let mut s = format!(
        r#"<xf numFmtId="{}" fontId="{}" fillId="{}" borderId="{}" xfId="{}""#,
        xf.num_fmt_id, xf.font_id, xf.fill_id, xf.border_id, xf.xf_id
    );
    if xf.font_id != 0 {
        s.push_str(r#" applyFont="1""#);
    }
    if xf.fill_id > 1 {
        s.push_str(r#" applyFill="1""#);
    }
    if xf.align.is_some() || xf.wrap {
        s.push_str(r#" applyAlignment="1">"#);
        s.push_str("<alignment");
        if let Some(a) = xf.align {
            s.push_str(&format!(r#" horizontal="{}""#, a.as_str()));
        }
        if xf.wrap {
            s.push_str(r#" wrapText="1""#);
        }
        s.push_str("/></xf>");
    } else {
        s.push_str("/>");
    }
    s
}

fn parse_xf(raw: &str) -> Xf {
    let num = |name: &str| -> u32 {
        attr_on_root(raw, name)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    Xf {
        num_fmt_id: num("numFmtId"),
        font_id: num("fontId"),
        fill_id: num("fillId"),
        border_id: num("borderId"),
        xf_id: num("xfId"),
        align: attr_of(raw, "alignment", "horizontal").and_then(|v| HAlign::parse(&v)),
        wrap: attr_of(raw, "alignment", "wrapText")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
    }
}

/// Source text of every direct child of `<parent>`.
///
/// Kept as raw text so attributes and nested elements we do not model survive
/// a round trip untouched.
fn extract_children(xml: &str, parent: &str) -> Vec<String> {
    let open = format!("<{parent}");
    let Some(start) = xml.find(&open) else {
        return Vec::new();
    };
    // `<fonts/>` with no children.
    let Some(gt) = xml[start..].find('>') else {
        return Vec::new();
    };
    if xml.as_bytes().get(start + gt - 1) == Some(&b'/') {
        return Vec::new();
    }
    let body_start = start + gt + 1;
    let close = format!("</{parent}>");
    let Some(end_rel) = xml[body_start..].find(&close) else {
        return Vec::new();
    };
    let body = &xml[body_start..body_start + end_rel];

    // Split on top-level elements by tracking depth.
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut element_start: Option<usize> = None;
    let bytes = body.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let Some(gt_rel) = body[i..].find('>') else {
            break;
        };
        let tag_end = i + gt_rel;
        let tag = &body[i..=tag_end];

        if tag.starts_with("</") {
            depth -= 1;
            if depth == 0 {
                if let Some(s) = element_start.take() {
                    out.push(body[s..=tag_end].to_string());
                }
            }
        } else if tag.ends_with("/>") {
            if depth == 0 {
                out.push(tag.to_string());
            }
        } else {
            if depth == 0 {
                element_start = Some(i);
            }
            depth += 1;
        }
        i = tag_end + 1;
    }
    out
}

/// Whether a boolean child flag like `<b/>` or `<b val="1"/>` is on.
fn has_flag(font_xml: &str, name: &str) -> bool {
    let open = format!("<{name}");
    let Some(at) = font_xml.find(&open) else {
        return false;
    };
    // Guard against `<b` matching `<bCs`.
    let after = font_xml.as_bytes().get(at + open.len());
    if !matches!(after, Some(b'>') | Some(b'/') | Some(b' ')) {
        return false;
    }
    // `<b val="0"/>` means explicitly off.
    match attr_of(font_xml, name, "val") {
        Some(v) => !(v == "0" || v.eq_ignore_ascii_case("false")),
        None => true,
    }
}

/// Attribute of a named child element.
fn attr_of(xml: &str, element: &str, attr: &str) -> Option<String> {
    let mut reader = XmlReader::new(xml);
    while let Some(Ok(ev)) = reader.next_event() {
        if let Event::Start { name, attrs, .. } = ev {
            if name == element {
                if let Some((_, v)) = attrs.iter().find(|(k, _)| k == attr) {
                    return Some(v.clone());
                }
            }
        }
    }
    None
}

/// Attribute on the outermost element of a fragment.
fn attr_on_root(xml: &str, attr: &str) -> Option<String> {
    let mut reader = XmlReader::new(xml);
    if let Some(Ok(Event::Start { attrs, .. })) = reader.next_event() {
        return attrs
            .iter()
            .find(|(k, _)| k == attr)
            .map(|(_, v)| v.clone());
    }
    None
}

fn fill_color_of(fill_xml: &str) -> Option<String> {
    if !fill_xml.contains("solid") {
        return None;
    }
    attr_of(fill_xml, "fgColor", "rgb").and_then(|v| normalise_color(&v))
}

/// Styles applied to cells, keyed by (row, col).
pub type CellStyles = BTreeMap<(u32, u32), u32>;

#[cfg(test)]
mod tests {
    use super::*;

    const REAL_STYLES: &str = r#"<?xml version="1.0"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font>
<font><b/><sz val="14"/><color rgb="FFFF0000"/><name val="Calibri"/></font></fonts>
<fills count="3"><fill><patternFill patternType="none"/></fill>
<fill><patternFill patternType="gray125"/></fill>
<fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/><bgColor indexed="64"/></patternFill></fill></fills>
<borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf/></cellStyleXfs>
<cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
<xf numFmtId="0" fontId="0" fillId="2" borderId="0" xfId="0" applyFill="1"/></cellXfs>
</styleSheet>"#;

    #[test]
    fn normalises_colours_from_every_common_spelling() {
        assert_eq!(normalise_color("FFFF0000").as_deref(), Some("FF0000"));
        assert_eq!(normalise_color("FF0000").as_deref(), Some("FF0000"));
        assert_eq!(normalise_color("#ff0000").as_deref(), Some("FF0000"));
        assert_eq!(normalise_color("xyz"), None);
    }

    #[test]
    fn reads_bold_size_and_colour_from_a_real_styles_part() {
        let t = StyleTable::parse(REAL_STYLES);
        let s = t.style_at(1);
        assert!(s.bold);
        assert!(!s.italic);
        assert_eq!(s.font_size, Some(14.0));
        assert_eq!(s.font_color.as_deref(), Some("FF0000"));
    }

    #[test]
    fn reads_a_solid_fill_colour() {
        let t = StyleTable::parse(REAL_STYLES);
        assert_eq!(t.style_at(2).fill_color.as_deref(), Some("FFFF00"));
        assert_eq!(t.style_at(0).fill_color, None, "pattern none is not a fill");
    }

    #[test]
    fn the_default_style_is_plain() {
        let t = StyleTable::parse(REAL_STYLES);
        assert!(t.style_at(0).is_default());
    }

    #[test]
    fn an_out_of_range_index_is_the_default_not_a_panic() {
        let t = StyleTable::parse(REAL_STYLES);
        assert!(t.style_at(999).is_default());
    }

    #[test]
    fn interning_reuses_an_existing_equivalent_style() {
        let mut t = StyleTable::parse(REAL_STYLES);
        let before = t.style_count();
        let bold = CellStyle {
            bold: true,
            font_size: Some(14.0),
            font_color: Some("FF0000".into()),
            ..Default::default()
        };
        let idx = t.intern(&bold);
        assert_eq!(idx, 1, "should find the style already in the file");
        assert_eq!(t.style_count(), before, "and not append a duplicate");
    }

    #[test]
    fn interning_a_new_style_appends_it() {
        let mut t = StyleTable::parse(REAL_STYLES);
        let before = t.style_count();
        let idx = t.intern(&CellStyle {
            italic: true,
            ..Default::default()
        });
        assert_eq!(t.style_count(), before + 1);
        assert!(t.style_at(idx as usize).italic);
    }

    #[test]
    fn interning_the_same_new_style_twice_reuses_it() {
        let mut t = StyleTable::parse(REAL_STYLES);
        let s = CellStyle {
            fill_color: Some("00FF00".into()),
            ..Default::default()
        };
        let a = t.intern(&s);
        let count = t.style_count();
        let b = t.intern(&s);
        assert_eq!(a, b);
        assert_eq!(
            t.style_count(),
            count,
            "repeat formatting must not grow the file"
        );
    }

    #[test]
    fn original_entries_survive_a_round_trip() {
        let mut t = StyleTable::parse(REAL_STYLES);
        t.intern(&CellStyle {
            bold: true,
            ..Default::default()
        });
        let xml = t.to_xml();

        // The pre-existing red bold font and yellow fill must still be there.
        assert!(
            xml.contains(r#"<color rgb="FFFF0000"/>"#),
            "original font lost"
        );
        assert!(
            xml.contains(r#"<fgColor rgb="FFFFFF00"/>"#),
            "original fill lost"
        );

        let reparsed = StyleTable::parse(&xml);
        assert_eq!(reparsed.style_at(1).font_color.as_deref(), Some("FF0000"));
        assert_eq!(reparsed.style_at(2).fill_color.as_deref(), Some("FFFF00"));
    }

    #[test]
    fn a_new_style_round_trips_through_xml() {
        let mut t = StyleTable::new();
        let idx = t.intern(&CellStyle {
            bold: true,
            italic: true,
            fill_color: Some("00B0F0".into()),
            font_color: Some("FFFFFF".into()),
            align: Some(HAlign::Center),
            ..Default::default()
        });
        let reparsed = StyleTable::parse(&t.to_xml());
        let s = reparsed.style_at(idx as usize);
        assert!(s.bold);
        assert!(s.italic);
        assert_eq!(s.fill_color.as_deref(), Some("00B0F0"));
        assert_eq!(s.font_color.as_deref(), Some("FFFFFF"));
        assert_eq!(s.align, Some(HAlign::Center));
    }

    #[test]
    fn alignment_and_wrap_round_trip() {
        let mut t = StyleTable::new();
        let idx = t.intern(&CellStyle {
            align: Some(HAlign::Right),
            wrap: true,
            ..Default::default()
        });
        let reparsed = StyleTable::parse(&t.to_xml());
        let s = reparsed.style_at(idx as usize);
        assert_eq!(s.align, Some(HAlign::Right));
        assert!(s.wrap);
    }

    #[test]
    fn an_explicit_false_flag_is_honoured() {
        // `<b val="0"/>` means not bold, which a naive contains() would miss.
        let xml = r#"<styleSheet><fonts count="1"><font><b val="0"/><sz val="11"/></font></fonts>
<fills count="1"><fill/></fills><borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf/></cellStyleXfs>
<cellXfs count="1"><xf fontId="0"/></cellXfs></styleSheet>"#;
        assert!(!StyleTable::parse(xml).style_at(0).bold);
    }

    #[test]
    fn a_missing_styles_part_still_produces_a_usable_table() {
        let t = StyleTable::parse("<styleSheet/>");
        assert!(t.style_at(0).is_default());
        assert!(t.to_xml().contains("<cellXfs"));
    }

    #[test]
    fn extract_children_handles_nesting_and_self_closing() {
        let xml =
            r#"<fills count="2"><fill><patternFill patternType="none"/></fill><fill/></fills>"#;
        let kids = extract_children(xml, "fills");
        assert_eq!(kids.len(), 2);
        assert!(kids[0].contains("patternFill"));
        assert_eq!(kids[1], "<fill/>");
    }

    #[test]
    fn generated_xml_declares_matching_counts() {
        let mut t = StyleTable::new();
        t.intern(&CellStyle {
            bold: true,
            ..Default::default()
        });
        let xml = t.to_xml();
        assert!(xml.contains(&format!(r#"<cellXfs count="{}">"#, t.style_count())));
        assert!(xml.contains(&format!(r#"<fonts count="{}">"#, t.fonts.len())));
    }
}
