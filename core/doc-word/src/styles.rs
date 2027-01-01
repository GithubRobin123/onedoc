//! Reading `word/styles.xml`, because that is where a document's look lives.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.7.
//!
//! ## Why this exists
//!
//! Measure a real Word document and the result is striking: in a 312-paragraph
//! planning document written in Word, exactly **one** run carried direct
//! character formatting. Every heading's size and colour, the body font, the
//! space between paragraphs — all of it came from `styles.xml`. An editor that
//! reads only direct formatting therefore renders such a document in whatever
//! its own defaults happen to be, which is not "approximately right", it is a
//! different document on screen.
//!
//! So this part is modelled: the document defaults, each style's own
//! properties, and the `basedOn` chain that connects them. Resolution is done
//! here, once, rather than in the UI — the UI asks for a style id and gets the
//! final, inherited answer.
//!
//! ## What it is not
//!
//! Styles are read, never written. Nothing in this crate rewrites
//! `styles.xml`; it is copied through byte for byte like every other part we
//! do not author. Theme fonts and colours ARE resolved, through
//! [`crate::theme`] — without that hop a Word document renders in the wrong
//! typeface with black headings. Latent styles and conditional table
//! formatting are not modelled.

use std::collections::BTreeMap;

use crate::model::{Align, ListKind, ParaFmt, RunFmt, VertAlign};
use crate::parse::{attr, attr_of, element};
use crate::theme::Theme;

/// One style, with its properties already resolved through `basedOn`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleDef {
    /// `w:styleId`, e.g. `Heading1`.
    pub id: String,
    /// The human name, e.g. `heading 1`.
    pub name: String,
    /// What this style is based on, before resolution.
    pub based_on: String,
    /// The style applied to the paragraph *after* one in this style.
    pub next: String,
    /// True for styles Word shows in its gallery.
    pub quick: bool,
    /// True for the document's default paragraph style.
    pub default: bool,
    /// Outline level, which is what makes a style act as a heading.
    pub outline_level: Option<u8>,
    pub run: RunFmt,
    pub para: ParaFmt,
}

impl StyleDef {
    /// The heading level this style implies, from its outline level or its id.
    pub fn heading_level(&self) -> Option<u8> {
        if let Some(level) = self.outline_level {
            if level < 9 {
                return Some(level + 1);
            }
        }
        let lower = self.id.to_ascii_lowercase();
        let rest = lower.strip_prefix("heading")?;
        rest.trim().parse::<u8>().ok().map(|n| n.clamp(1, 9))
    }
}

/// Every style in a document, plus its defaults.
#[derive(Debug, Clone, Default)]
pub struct StyleTable {
    /// Resolved styles, keyed by lowercased style id so lookups are
    /// case-insensitive — `w:pStyle` values in the wild are not consistent.
    styles: BTreeMap<String, StyleDef>,
    /// `<w:docDefaults>`: what a paragraph with no style at all looks like.
    pub default_run: RunFmt,
    pub default_para: ParaFmt,
    /// The id of the default paragraph style, usually `Normal`.
    pub default_style: String,
}

impl StyleTable {
    pub fn get(&self, id: &str) -> Option<&StyleDef> {
        self.styles.get(&id.to_ascii_lowercase())
    }

    /// Every style, in a stable order for a gallery.
    pub fn all(&self) -> Vec<&StyleDef> {
        let mut out: Vec<&StyleDef> = self.styles.values().collect();
        // Quick styles first, then headings by level, then everything else by
        // name — which is roughly the order Word's own gallery uses.
        out.sort_by(|a, b| {
            let rank = |s: &StyleDef| match (s.quick, s.heading_level()) {
                (true, Some(level)) => (0, level as i32, String::new()),
                (true, None) => (1, 0, s.name.to_ascii_lowercase()),
                (false, Some(level)) => (2, level as i32, String::new()),
                (false, None) => (3, 0, s.name.to_ascii_lowercase()),
            };
            rank(a).cmp(&rank(b))
        });
        out
    }

    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    /// The character formatting a run in this style inherits.
    pub fn run_format(&self, style_id: &str) -> RunFmt {
        match self.get(style_id) {
            Some(style) => style.run.clone(),
            None => self.default_run.clone(),
        }
    }

    /// The paragraph formatting a paragraph in this style inherits.
    pub fn para_format(&self, style_id: &str) -> ParaFmt {
        match self.get(style_id) {
            Some(style) => style.para.clone(),
            None => self.default_para.clone(),
        }
    }
}

/// Parse `word/styles.xml` and resolve every `basedOn` chain.
pub fn parse(xml: &str, theme: &Theme) -> StyleTable {
    let mut table = StyleTable::default();

    // Document defaults come first: every style inherits from them.
    if let Some(defaults) = element(xml, "w:docDefaults") {
        if let Some(rpr) = element(&defaults, "w:rPrDefault") {
            table.default_run = run_format(&rpr, &RunFmt::default(), theme);
        }
        if let Some(ppr) = element(&defaults, "w:pPrDefault") {
            table.default_para = para_format(&ppr, &ParaFmt::default());
        }
    }

    // Raw styles, unresolved, keyed by lowercased id.
    let mut raw: BTreeMap<String, RawStyle> = BTreeMap::new();
    for chunk in style_elements(xml) {
        let Some(id) = attr(&chunk, "w:styleId") else {
            continue;
        };
        // Only paragraph and character styles affect what we draw; table and
        // numbering styles are read by Word, not by this view.
        let kind = attr(&chunk, "w:type").unwrap_or_else(|| "paragraph".into());
        if kind != "paragraph" && kind != "character" {
            continue;
        }
        let is_default = attr(&chunk, "w:default").as_deref() == Some("1");
        if is_default && kind == "paragraph" && table.default_style.is_empty() {
            table.default_style = id.clone();
        }

        raw.insert(
            id.to_ascii_lowercase(),
            RawStyle {
                id,
                name: attr_of(&chunk, "w:name", "w:val").unwrap_or_default(),
                based_on: attr_of(&chunk, "w:basedOn", "w:val").unwrap_or_default(),
                next: attr_of(&chunk, "w:next", "w:val").unwrap_or_default(),
                quick: chunk.contains("<w:qFormat"),
                default: is_default,
                xml: chunk,
            },
        );
    }

    // Resolve each style against its ancestors, depth first with a visited set
    // so a cyclic `basedOn` — which real files do contain — terminates.
    for key in raw.keys().cloned().collect::<Vec<_>>() {
        let resolved = resolve(&key, &raw, &table, theme, &mut Vec::new());
        if let Some(style) = resolved {
            table.styles.insert(key, style);
        }
    }

    table
}

struct RawStyle {
    id: String,
    name: String,
    based_on: String,
    next: String,
    quick: bool,
    default: bool,
    xml: String,
}

fn resolve(
    key: &str,
    raw: &BTreeMap<String, RawStyle>,
    table: &StyleTable,
    theme: &Theme,
    stack: &mut Vec<String>,
) -> Option<StyleDef> {
    let style = raw.get(key)?;

    // A style that is its own ancestor resolves against the defaults instead
    // of recursing forever.
    let (base_run, base_para) = if style.based_on.is_empty() || stack.contains(&key.to_string()) {
        (table.default_run.clone(), table.default_para.clone())
    } else {
        stack.push(key.to_string());
        let parent = resolve(
            &style.based_on.to_ascii_lowercase(),
            raw,
            table,
            theme,
            stack,
        );
        stack.pop();
        match parent {
            Some(p) => (p.run, p.para),
            None => (table.default_run.clone(), table.default_para.clone()),
        }
    };

    let ppr = element(&style.xml, "w:pPr").unwrap_or_default();
    let rpr = element(&style.xml, "w:rPr").unwrap_or_default();

    Some(StyleDef {
        id: style.id.clone(),
        name: if style.name.is_empty() {
            style.id.clone()
        } else {
            style.name.clone()
        },
        based_on: style.based_on.clone(),
        next: style.next.clone(),
        quick: style.quick,
        default: style.default,
        outline_level: attr_of(&ppr, "w:outlineLvl", "w:val").and_then(|v| v.parse().ok()),
        run: run_format(&rpr, &base_run, theme),
        para: para_format(&ppr, &base_para),
    })
}

/// Every `<w:style …>…</w:style>` in the part.
fn style_elements(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(rel) = xml[i..].find("<w:style ") {
        let start = i + rel;
        match element(&xml[start..], "w:style") {
            Some(el) => {
                i = start + el.len();
                out.push(el);
            }
            None => break,
        }
    }
    out
}

/// Character properties layered over what the style inherits.
///
/// Only properties actually present override the base: `<w:rPr>` with no
/// `<w:b>` means "whatever I inherit", not "not bold".
fn run_format(container: &str, base: &RunFmt, theme: &Theme) -> RunFmt {
    let mut fmt = base.clone();

    if let Some(b) = element(container, "w:b") {
        fmt.bold = !matches!(attr(&b, "w:val").as_deref(), Some("0" | "false" | "off"));
    }
    if let Some(i) = element(container, "w:i") {
        fmt.italic = !matches!(attr(&i, "w:val").as_deref(), Some("0" | "false" | "off"));
    }
    if let Some(s) = element(container, "w:strike") {
        fmt.strike = !matches!(attr(&s, "w:val").as_deref(), Some("0" | "false" | "off"));
    }
    if let Some(u) = element(container, "w:u") {
        fmt.underline = attr(&u, "w:val").as_deref() != Some("none");
    }
    if let Some(v) = attr_of(container, "w:vertAlign", "w:val") {
        fmt.vert = match v.as_str() {
            "superscript" => VertAlign::Superscript,
            "subscript" => VertAlign::Subscript,
            _ => VertAlign::Baseline,
        };
    }
    if let Some(fonts) = element(container, "w:rFonts") {
        // An explicit face wins; a theme reference is resolved through the
        // theme part. Word writes the latter for every default-template
        // document, so skipping it means the wrong typeface everywhere.
        let explicit = attr(&fonts, "w:ascii").or_else(|| attr(&fonts, "w:hAnsi"));
        let themed = attr(&fonts, "w:asciiTheme")
            .or_else(|| attr(&fonts, "w:hAnsiTheme"))
            .and_then(|r| theme.font(&r).map(str::to_owned));
        if let Some(name) = explicit.or(themed) {
            fmt.font = name;
        }
    }
    if let Some(sz) = attr_of(container, "w:sz", "w:val").and_then(|v| v.parse().ok()) {
        fmt.size_half_pt = sz;
    }
    if let Some(color) = element(container, "w:color") {
        // A theme colour, with its tint or shade, resolves through the theme.
        // `w:val` on the same element is the cached result Word last computed;
        // it is used only when the theme cannot answer.
        let themed = attr(&color, "w:themeColor").and_then(|name| {
            theme.resolved_color(
                &name,
                attr(&color, "w:themeTint").as_deref(),
                attr(&color, "w:themeShade").as_deref(),
            )
        });
        let literal = attr(&color, "w:val")
            .filter(|v| !v.eq_ignore_ascii_case("auto"))
            .map(|v| v.trim_start_matches('#').to_ascii_uppercase());
        if let Some(value) = themed.or(literal) {
            fmt.color = value;
        }
    }
    if let Some(h) = attr_of(container, "w:highlight", "w:val") {
        if h != "none" {
            fmt.highlight = h;
        }
    }
    fmt
}

/// Paragraph properties layered over what the style inherits.
fn para_format(container: &str, base: &ParaFmt) -> ParaFmt {
    let mut fmt = base.clone();

    if let Some(jc) = attr_of(container, "w:jc", "w:val") {
        fmt.align = Align::from_val(&jc).or(fmt.align);
    }
    if let Some(ind) = element(container, "w:ind") {
        if let Some(v) = attr(&ind, "w:left")
            .or_else(|| attr(&ind, "w:start"))
            .and_then(|v| v.parse().ok())
        {
            fmt.indent_left = v;
        }
        if let Some(v) = attr(&ind, "w:right")
            .or_else(|| attr(&ind, "w:end"))
            .and_then(|v| v.parse().ok())
        {
            fmt.indent_right = v;
        }
        if let Some(v) = attr(&ind, "w:hanging").and_then(|v| v.parse::<i32>().ok()) {
            fmt.indent_first_line = -v;
        } else if let Some(v) = attr(&ind, "w:firstLine").and_then(|v| v.parse().ok()) {
            fmt.indent_first_line = v;
        }
    }
    if let Some(sp) = element(container, "w:spacing") {
        if let Some(v) = attr(&sp, "w:before").and_then(|v| v.parse().ok()) {
            fmt.space_before = v;
        }
        if let Some(v) = attr(&sp, "w:after").and_then(|v| v.parse().ok()) {
            fmt.space_after = v;
        }
        let rule = attr(&sp, "w:lineRule").unwrap_or_else(|| "auto".to_string());
        if rule == "auto" {
            if let Some(v) = attr(&sp, "w:line").and_then(|v| v.parse().ok()) {
                fmt.line_spacing = v;
            }
        }
    }
    if element(container, "w:numPr").is_some() {
        fmt.list = ListKind::Bullet;
    }
    fmt
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault><w:rPr><w:rFonts w:ascii="Aptos"/><w:sz w:val="24"/></w:rPr></w:rPrDefault>
    <w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="278" w:lineRule="auto"/></w:pPr></w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/><w:qFormat/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/>
    <w:pPr><w:keepNext/><w:spacing w:before="360" w:after="80"/><w:outlineLvl w:val="0"/></w:pPr>
    <w:rPr><w:b/><w:color w:val="0F4761"/><w:sz w:val="40"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/><w:basedOn w:val="Heading1"/>
    <w:pPr><w:outlineLvl w:val="1"/></w:pPr>
    <w:rPr><w:sz w:val="32"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Themed">
    <w:name w:val="Themed"/><w:basedOn w:val="Normal"/>
    <w:rPr><w:color w:val="4472C4" w:themeColor="accent1"/></w:rPr>
  </w:style>
  <w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/></w:style>
</w:styles>"#;

    #[test]
    fn document_defaults_are_read() {
        let table = parse(SAMPLE, &Theme::default());
        assert_eq!(table.default_run.font, "Aptos");
        assert_eq!(table.default_run.size_half_pt, 24, "12pt");
        assert_eq!(table.default_para.space_after, 160);
        assert_eq!(table.default_para.line_spacing, 278);
        assert_eq!(table.default_style, "Normal");
    }

    #[test]
    fn a_style_inherits_the_document_defaults() {
        let table = parse(SAMPLE, &Theme::default());
        let normal = table.get("Normal").unwrap();
        assert_eq!(normal.run.font, "Aptos");
        assert_eq!(normal.run.size_half_pt, 24);
        assert!(!normal.run.bold);
    }

    #[test]
    fn based_on_chains_are_resolved() {
        let table = parse(SAMPLE, &Theme::default());
        let h2 = table.get("Heading2").unwrap();
        assert!(h2.run.bold, "inherited from Heading1");
        assert_eq!(h2.run.color, "0F4761", "inherited from Heading1");
        assert_eq!(h2.run.size_half_pt, 32, "but its own size wins");
        assert_eq!(
            h2.para.space_before, 360,
            "paragraph properties inherit too"
        );
        assert_eq!(h2.heading_level(), Some(2));
    }

    #[test]
    fn lookup_is_case_insensitive() {
        let table = parse(SAMPLE, &Theme::default());
        assert!(table.get("heading1").is_some());
        assert!(table.get("HEADING1").is_some());
    }

    #[test]
    fn a_theme_colour_resolves_through_the_theme() {
        let theme = crate::theme::parse(
            r#"<a:theme xmlns:a="x"><a:clrScheme><a:accent1><a:srgbClr val="156082"/></a:accent1></a:clrScheme></a:theme>"#,
        );
        let table = parse(SAMPLE, &theme);
        assert_eq!(
            table.get("Themed").unwrap().run.color,
            "156082",
            "the theme answers, not the cached w:val"
        );
    }

    #[test]
    fn a_theme_colour_without_a_theme_falls_back_to_the_cached_value() {
        let table = parse(SAMPLE, &Theme::default());
        assert_eq!(table.get("Themed").unwrap().run.color, "4472C4");
    }

    #[test]
    fn non_paragraph_styles_are_ignored() {
        let table = parse(SAMPLE, &Theme::default());
        assert!(table.get("TableGrid").is_none());
    }

    #[test]
    fn the_gallery_puts_quick_headings_first() {
        let table = parse(SAMPLE, &Theme::default());
        let order: Vec<&str> = table.all().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(order.first(), Some(&"Heading1"), "got {order:?}");
        assert!(
            order.iter().position(|s| *s == "Normal").unwrap()
                < order.iter().position(|s| *s == "Themed").unwrap(),
            "quick styles come before the rest: {order:?}"
        );
    }

    #[test]
    fn a_cyclic_based_on_terminates() {
        let cyclic = r#"<w:styles>
          <w:style w:type="paragraph" w:styleId="A"><w:basedOn w:val="B"/><w:rPr><w:b/></w:rPr></w:style>
          <w:style w:type="paragraph" w:styleId="B"><w:basedOn w:val="A"/><w:rPr><w:i/></w:rPr></w:style>
        </w:styles>"#;
        let table = parse(cyclic, &Theme::default());
        assert_eq!(table.len(), 2);
        assert!(table.get("A").unwrap().run.bold);
    }

    #[test]
    fn a_missing_part_is_an_empty_table_not_a_panic() {
        assert!(parse("", &Theme::default()).is_empty());
        assert!(parse("<w:styles/>", &Theme::default()).is_empty());
    }

    #[test]
    fn an_explicit_off_toggle_overrides_an_inherited_on() {
        let xml = r#"<w:styles>
          <w:style w:type="paragraph" w:styleId="Bold"><w:rPr><w:b/></w:rPr></w:style>
          <w:style w:type="paragraph" w:styleId="NotBold"><w:basedOn w:val="Bold"/><w:rPr><w:b w:val="0"/></w:rPr></w:style>
        </w:styles>"#;
        let table = parse(xml, &Theme::default());
        assert!(table.get("Bold").unwrap().run.bold);
        assert!(
            !table.get("NotBold").unwrap().run.bold,
            "an explicit off wins"
        );
    }
}
