//! The content model: paragraphs, runs, formatting and page geometry.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.7.
//!
//! Everything here is deliberately *flat and owned*. A word processor UI asks
//! "what does this paragraph look like" thousands of times per frame, and an
//! arena with indices would buy nothing at document sizes that fit in memory
//! while costing every caller a lifetime.
//!
//! ## Inherit is not the same as off
//!
//! Empty strings and zeros mean **inherit from the style**, never "off". A run
//! with `size_half_pt == 0` takes its size from the paragraph style; writing
//! an explicit size instead would silently pin the text at today's value and
//! break the moment the style changes. Every writer in `render.rs` honours
//! that distinction.

use std::sync::Arc;

/// English Metric Units per inch. DrawingML measures pictures in these.
pub const EMU_PER_INCH: i64 = 914_400;

/// Twentieths of a point per inch — the unit `<w:pgSz>`, `<w:pgMar>` and
/// `<w:ind>` all use.
pub const TWIPS_PER_INCH: i32 = 1440;

/// Half-points per point. `<w:sz w:val="24"/>` is 12pt.
pub const HALF_POINTS_PER_POINT: u32 = 2;

/// What kind of block a paragraph is, inferred from its style and content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading(u8),
    ListItem,
    /// A paragraph inside a table cell, flattened into the reading view.
    TableCell,
    /// A paragraph whose content is a picture.
    Image,
}

impl BlockKind {
    /// Wire code shared with the FFI layer, with the heading level split out.
    pub fn code(self) -> (u32, u32) {
        match self {
            BlockKind::Paragraph => (0, 0),
            BlockKind::Heading(n) => (1, n as u32),
            BlockKind::ListItem => (2, 0),
            BlockKind::TableCell => (3, 0),
            BlockKind::Image => (4, 0),
        }
    }
}

/// Horizontal alignment of a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub fn from_val(v: &str) -> Option<Self> {
        match v {
            "left" | "start" => Some(Align::Left),
            "center" | "centre" => Some(Align::Center),
            "right" | "end" => Some(Align::Right),
            "both" | "justify" | "distribute" => Some(Align::Justify),
            _ => None,
        }
    }

    pub fn val(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "both",
        }
    }

    /// Wire code. 0 is reserved for "unset", which is why this starts at 1.
    pub fn code(self) -> u32 {
        match self {
            Align::Left => 1,
            Align::Center => 2,
            Align::Right => 3,
            Align::Justify => 4,
        }
    }

    pub fn from_code(c: u32) -> Option<Self> {
        match c {
            1 => Some(Align::Left),
            2 => Some(Align::Center),
            3 => Some(Align::Right),
            4 => Some(Align::Justify),
            _ => None,
        }
    }
}

/// Whether a paragraph carries a bullet, a number, or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListKind {
    #[default]
    None,
    Bullet,
    Number,
}

impl ListKind {
    pub fn code(self) -> u32 {
        match self {
            ListKind::None => 0,
            ListKind::Bullet => 1,
            ListKind::Number => 2,
        }
    }

    pub fn from_code(c: u32) -> Self {
        match c {
            1 => ListKind::Bullet,
            2 => ListKind::Number,
            _ => ListKind::None,
        }
    }
}

/// Baseline shift of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VertAlign {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

impl VertAlign {
    pub fn code(self) -> u32 {
        match self {
            VertAlign::Baseline => 0,
            VertAlign::Superscript => 1,
            VertAlign::Subscript => 2,
        }
    }

    pub fn from_code(c: u32) -> Self {
        match c {
            1 => VertAlign::Superscript,
            2 => VertAlign::Subscript,
            _ => VertAlign::Baseline,
        }
    }

    pub fn val(self) -> &'static str {
        match self {
            VertAlign::Baseline => "baseline",
            VertAlign::Superscript => "superscript",
            VertAlign::Subscript => "subscript",
        }
    }
}

/// Character formatting of one run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunFmt {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub vert: VertAlign,
    /// Typeface name, or empty to inherit.
    pub font: String,
    /// Size in half-points (24 = 12pt), or 0 to inherit.
    pub size_half_pt: u32,
    /// `RRGGBB`, or empty to inherit. Word's `auto` is normalised to empty.
    pub color: String,
    /// Word highlight colour name (`yellow`, `green`, …), or empty for none.
    pub highlight: String,
}

impl RunFmt {
    /// True when nothing is set, so `<w:rPr>` can be omitted entirely.
    pub fn is_plain(&self) -> bool {
        !self.bold
            && !self.italic
            && !self.underline
            && !self.strike
            && self.vert == VertAlign::Baseline
            && self.font.is_empty()
            && self.size_half_pt == 0
            && self.color.is_empty()
            && self.highlight.is_empty()
    }
}

/// One run of uniformly formatted text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub fmt: RunFmt,
    /// Index of the run this one came from in the *unedited* paragraph, or
    /// `-1` for text the user typed. Splitting a run to format part of it
    /// keeps the provenance on both halves, which is what lets unmodelled run
    /// properties (`<w:rStyle>`, language, kerning, …) survive an edit.
    pub src: i32,
    /// Unmodelled `<w:rPr>` children, verbatim. Never crosses the FFI
    /// boundary: it is resolved from [`Run::src`] when an edit comes back in.
    pub extra: String,
}

impl Run {
    /// A run of unformatted, user-typed text.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            src: -1,
            ..Default::default()
        }
    }

    /// A run of user-typed text carrying explicit formatting.
    pub fn styled(text: impl Into<String>, fmt: RunFmt) -> Self {
        Self {
            text: text.into(),
            fmt,
            src: -1,
            extra: String::new(),
        }
    }
}

/// Paragraph-level formatting.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParaFmt {
    /// Style id such as `Heading1`, or empty for the document default.
    pub style_id: String,
    pub align: Option<Align>,
    /// Twips. A negative first-line indent is a hanging indent.
    pub indent_left: i32,
    pub indent_right: i32,
    pub indent_first_line: i32,
    pub space_before: i32,
    pub space_after: i32,
    /// Line spacing in twentieths of a point; 240 is single, 0 is unset.
    pub line_spacing: i32,
    pub list: ListKind,
    pub list_level: u8,
}

impl ParaFmt {
    /// The style id for a heading level, matching what Word writes.
    pub fn heading(level: u8) -> Self {
        Self {
            style_id: format!("Heading{}", level.clamp(1, 9)),
            ..Default::default()
        }
    }

    /// Heading level implied by the style id, if any.
    pub fn heading_level(&self) -> Option<u8> {
        let lower = self.style_id.to_ascii_lowercase();
        let rest = lower.strip_prefix("heading")?;
        let rest = rest.trim_start_matches([' ', '-', '_']);
        match rest.parse::<u8>() {
            Ok(n) => Some(n.clamp(1, 9)),
            // `Heading` with no digit is Word's Heading 1 in practice.
            Err(_) if rest.is_empty() => Some(1),
            Err(_) => None,
        }
    }
}

/// A picture referenced by a paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImageRef {
    /// Relationship id, e.g. `rId7`.
    pub rel_id: String,
    /// Resolved part name, e.g. `word/media/image1.png`. Empty when the
    /// relationship could not be resolved — a damaged file, usually.
    pub part: String,
    pub width_emu: i64,
    pub height_emu: i64,
}

/// One block in the reading view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// Flattened text of every run, for search and plain-text export.
    pub text: String,
    pub runs: Vec<Run>,
    pub fmt: ParaFmt,
    pub image: Option<ImageRef>,
    /// Index of the source `<w:p>` this block came from, or `None` for a
    /// paragraph the user inserted.
    pub source: Option<usize>,
    /// True when the source paragraph holds something a rewrite would lose:
    /// a hyperlink, a field, a footnote reference, tracked changes. Drives
    /// the pre-save warning rather than being silently swallowed.
    pub complex: bool,
    /// Nesting depth inside tables, so the UI can indent flattened cells.
    pub table_depth: u8,
    /// The source paragraph index, or `usize::MAX` for an inserted paragraph.
    /// Retained under its original name because it is part of the crate's
    /// published API.
    pub paragraph_index: usize,
}

impl Block {
    /// A brand-new paragraph, not backed by any source XML.
    pub fn new(fmt: ParaFmt, runs: Vec<Run>) -> Self {
        let mut b = Self {
            kind: BlockKind::Paragraph,
            text: String::new(),
            runs,
            fmt,
            image: None,
            source: None,
            complex: false,
            table_depth: 0,
            paragraph_index: usize::MAX,
        };
        b.resync();
        b
    }

    /// Recompute everything derived from [`Block::runs`] and [`Block::fmt`].
    /// Called after every mutation so no caller can observe a stale `text`.
    pub fn resync(&mut self) {
        self.text = self.runs.iter().map(|r| r.text.as_str()).collect();
        self.kind = self.derive_kind();
    }

    fn derive_kind(&self) -> BlockKind {
        if self.image.is_some() {
            return BlockKind::Image;
        }
        if let Some(level) = self.fmt.heading_level() {
            return BlockKind::Heading(level);
        }
        if self.fmt.list != ListKind::None {
            return BlockKind::ListItem;
        }
        if self.table_depth > 0 {
            return BlockKind::TableCell;
        }
        BlockKind::Paragraph
    }

    /// Formatting shared by every run, for the "what is selected" readout in
    /// a toolbar. A property only counts as set when *all* runs agree, which
    /// is how a word processor greys out a mixed selection.
    pub fn common_fmt(&self) -> RunFmt {
        let mut it = self.runs.iter().filter(|r| !r.text.is_empty());
        let Some(first) = it.next() else {
            return RunFmt::default();
        };
        let mut acc = first.fmt.clone();
        for r in it {
            let f = &r.fmt;
            acc.bold &= f.bold;
            acc.italic &= f.italic;
            acc.underline &= f.underline;
            acc.strike &= f.strike;
            if acc.vert != f.vert {
                acc.vert = VertAlign::Baseline;
            }
            if acc.font != f.font {
                acc.font.clear();
            }
            if acc.size_half_pt != f.size_half_pt {
                acc.size_half_pt = 0;
            }
            if acc.color != f.color {
                acc.color.clear();
            }
            if acc.highlight != f.highlight {
                acc.highlight.clear();
            }
        }
        acc
    }
}

/// Page geometry, from the final `<w:sectPr>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSetup {
    /// Twips.
    pub width: i32,
    pub height: i32,
    pub margin_left: i32,
    pub margin_right: i32,
    pub margin_top: i32,
    pub margin_bottom: i32,
    pub landscape: bool,
}

impl Default for PageSetup {
    /// A4 portrait with one-inch margins — what [`crate::empty_document`]
    /// writes, and a sane fallback for a document with no `<w:sectPr>`.
    fn default() -> Self {
        Self {
            width: 11906,
            height: 16838,
            margin_left: 1440,
            margin_right: 1440,
            margin_top: 1440,
            margin_bottom: 1440,
            landscape: false,
        }
    }
}

impl PageSetup {
    pub const A4: PageSetup = PageSetup {
        width: 11906,
        height: 16838,
        margin_left: 1440,
        margin_right: 1440,
        margin_top: 1440,
        margin_bottom: 1440,
        landscape: false,
    };

    pub const LETTER: PageSetup = PageSetup {
        width: 12240,
        height: 15840,
        ..PageSetup::A4
    };

    pub const LEGAL: PageSetup = PageSetup {
        width: 12240,
        height: 20160,
        ..PageSetup::A4
    };

    /// Width of the text column, in twips.
    ///
    /// Floored rather than allowed to go negative: a document whose margins
    /// exceed its page width is malformed, but the UI must still lay it out
    /// instead of dividing by a negative width.
    pub fn content_width(&self) -> i32 {
        (self.width - self.margin_left - self.margin_right).max(720)
    }

    pub fn content_height(&self) -> i32 {
        (self.height - self.margin_top - self.margin_bottom).max(720)
    }

    /// Swap the page dimensions, keeping the margins with their edges.
    pub fn rotated(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
            landscape: !self.landscape,
            ..self
        }
    }
}

/// A binary part added by an edit — an inserted image.
///
/// The bytes are shared rather than cloned because every undo step snapshots
/// the media list, and a 4 MB photo copied 200 times is 800 MB.
#[derive(Debug, Clone)]
pub struct Media {
    pub part: String,
    pub rel_id: String,
    pub ext: String,
    pub bytes: Arc<Vec<u8>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_level_comes_from_the_style_id() {
        assert_eq!(ParaFmt::heading(3).heading_level(), Some(3));
        let mut f = ParaFmt {
            style_id: "Heading".into(),
            ..Default::default()
        };
        assert_eq!(f.heading_level(), Some(1), "bare Heading is Heading 1");
        f.style_id = "ListParagraph".into();
        assert_eq!(f.heading_level(), None);
        f.style_id = "Heading12".into();
        assert_eq!(f.heading_level(), Some(9), "levels are clamped to 9");
    }

    #[test]
    fn a_block_kind_follows_its_formatting() {
        let mut b = Block::new(ParaFmt::heading(2), vec![Run::plain("Title")]);
        assert_eq!(b.kind, BlockKind::Heading(2));
        assert_eq!(b.text, "Title");

        b.fmt = ParaFmt {
            list: ListKind::Bullet,
            ..Default::default()
        };
        b.resync();
        assert_eq!(b.kind, BlockKind::ListItem);
    }

    #[test]
    fn common_formatting_reports_only_what_every_run_agrees_on() {
        let bold = RunFmt {
            bold: true,
            size_half_pt: 24,
            ..Default::default()
        };
        let bold_big = RunFmt {
            bold: true,
            size_half_pt: 32,
            ..Default::default()
        };
        let b = Block::new(
            ParaFmt::default(),
            vec![Run::styled("a", bold), Run::styled("b", bold_big)],
        );
        let common = b.common_fmt();
        assert!(common.bold, "both runs are bold");
        assert_eq!(common.size_half_pt, 0, "sizes differ, so size is mixed");
    }

    #[test]
    fn empty_runs_do_not_drag_common_formatting_to_plain() {
        let bold = RunFmt {
            bold: true,
            ..Default::default()
        };
        let b = Block::new(
            ParaFmt::default(),
            vec![Run::styled("a", bold), Run::plain("")],
        );
        assert!(b.common_fmt().bold);
    }

    #[test]
    fn content_width_never_goes_negative() {
        let silly = PageSetup {
            width: 1000,
            margin_left: 900,
            margin_right: 900,
            ..PageSetup::default()
        };
        assert!(silly.content_width() > 0);
    }

    #[test]
    fn rotating_swaps_the_page_dimensions() {
        let l = PageSetup::A4.rotated();
        assert_eq!(l.width, PageSetup::A4.height);
        assert!(l.landscape);
    }
}
