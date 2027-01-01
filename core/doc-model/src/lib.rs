//! # Unified Document IR
//!
//! Every supported format normalises into the types in this crate. That is what
//! lets the renderer, search, selection, export and accessibility layers be
//! written **once** instead of once per format.
//!
//! See `software/MASTER-PLAN.md` §8.
//!
//! ## The three pagination models
//!
//! Naive document models assume "documents have pages" and then need rewriting
//! the day DOCX arrives. There are actually three genuinely different models,
//! and all three are represented here from day one:
//!
//! | Model    | Formats            | Page count is…                     |
//! |----------|--------------------|------------------------------------|
//! | `Fixed`  | PDF, PPTX, images  | known up front, geometry fixed     |
//! | `Flowed` | DOCX, EPUB, RTF    | a *computed result* of layout      |
//! | `Grid`   | XLSX, CSV, ODS     | not pages at all — an address space |

#![doc(html_no_source)]

pub mod display;
pub mod geom;
pub mod provenance;
pub mod text;

use std::fmt;

pub use display::{DisplayList, DrawItem, GlyphRun, ImageRef, PathData};
pub use geom::{Point, Rect, Size, Transform};
pub use provenance::{EditScope, Fidelity, Provenance, SaveDecision, UnknownPart, UnknownReason};
pub use text::{TextIndex, TextRange, TextSpan};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Every fallible core operation returns this.
///
/// Rule (§16.3): errors are typed and never swallowed. Every variant must be
/// renderable as an actionable user-facing message by the shell.
#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("format not recognised")]
    UnknownFormat,

    #[error("file is damaged: {detail}")]
    Damaged { detail: String },

    /// Partial recovery succeeded. The shell should show the document *and* a
    /// non-blocking notice. Principle §2 / §16.1 rule 7: never fail to open.
    #[error("file is damaged but partially recovered: {recovered} of {total} pages")]
    PartiallyRecovered { recovered: usize, total: usize },

    #[error("document is password protected")]
    PasswordRequired,

    #[error("incorrect password")]
    BadPassword,

    #[error("resource limit exceeded: {limit}")]
    LimitExceeded { limit: &'static str },

    #[error("operation cancelled")]
    Cancelled,

    #[error("feature not supported for this format: {what}")]
    Unsupported { what: String },

    /// Refusing to write, because we do not understand enough of the file to
    /// guarantee we would not destroy it. See §15.3.
    #[error("refusing to save in place: {reason}")]
    UnsafeSave { reason: String },

    #[error("i/o error: {0}")]
    Io(String),

    /// A panic was caught at the FFI boundary. Should never reach a user.
    #[error("internal error: {0}")]
    Internal(String),
}

pub type DocResult<T> = Result<T, DocError>;

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

/// A stable content-derived identity (BLAKE3). Decision D-019.
///
/// Used for: annotation reattachment after a file moves, dedupe, and sync.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentHash(pub [u8; 32]);

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0.iter().take(8) {
            write!(f, "{b:02x}")?;
        }
        write!(f, "…")
    }
}

/// What kind of document this is. Drives which layout model applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocKind {
    Pdf,
    Word,
    Sheet,
    Slide,
    Text,
    Image,
    Ebook,
    Archive,
}

#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub created: Option<i64>,
    pub modified: Option<i64>,
    pub page_count_hint: Option<usize>,
    pub producer: Option<String>,
    pub language: Option<String>,
}

/// What the file itself permits, plus what we detected about its protection.
#[derive(Debug, Clone, Default)]
pub struct Permissions {
    pub encrypted: bool,
    pub can_print: bool,
    pub can_copy_text: bool,
    pub can_annotate: bool,
    pub can_modify: bool,
    /// True when the file declares DRM we deliberately do not circumvent.
    pub drm: bool,
}

/// An opened document.
///
/// Note what is *not* here: no bytes buffer. Documents are memory-mapped and
/// read incrementally (§15.1). A `Document` is a handle plus lazily-computed
/// structure, never a fully materialised file.
pub struct Document {
    pub kind: DocKind,
    pub hash: ContentHash,
    pub meta: Metadata,
    pub perm: Permissions,
    pub pages: PageSource,
    /// Retained original bytes + manifest of what we did not understand.
    /// This is the mechanism behind the "never corrupt" guarantee (§15.3).
    pub provenance: Provenance,
}

impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("kind", &self.kind)
            .field("hash", &self.hash)
            .field("pages", &self.pages.describe())
            .field("fidelity", &self.provenance.fidelity())
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Pagination models
// ---------------------------------------------------------------------------

/// The three pagination models. See the crate docs.
pub enum PageSource {
    /// Page count known up front; each page has fixed geometry.
    /// PDF, PPTX, images, multipage TIFF.
    Fixed(Box<dyn FixedPages>),

    /// Pagination is a *result* of layout and changes with viewport width,
    /// font substitution and footnote placement. DOCX, EPUB, RTF.
    Flowed(Box<dyn FlowLayout>),

    /// Not paginated. An addressable grid. XLSX, CSV, ODS.
    Grid(Box<dyn GridSource>),
}

impl PageSource {
    pub fn describe(&self) -> &'static str {
        match self {
            PageSource::Fixed(_) => "Fixed",
            PageSource::Flowed(_) => "Flowed",
            PageSource::Grid(_) => "Grid",
        }
    }
}

/// Cooperative cancellation. Rule §15.2: every operation that can exceed 100 ms
/// takes one of these and checks it in its inner loop.
pub trait Cancel: Send + Sync {
    fn is_cancelled(&self) -> bool;

    fn check(&self) -> DocResult<()> {
        if self.is_cancelled() {
            Err(DocError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// A cancel token that never cancels. For tests and trivial operations.
pub struct NeverCancel;
impl Cancel for NeverCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Progress reporting for long operations (§15.2).
pub trait Progress: Send + Sync {
    /// `done`/`total`; `total == 0` means indeterminate.
    fn report(&self, done: u64, total: u64);
}

pub trait FixedPages: Send + Sync {
    fn page_count(&self) -> usize;

    /// Page size in PDF points (1/72 inch) before any view rotation.
    fn page_size(&self, index: usize) -> DocResult<Size>;

    /// Produce the display list for one page. Must be cheap enough to call
    /// during scrolling; expensive work belongs in a cache above this.
    fn display_list(&self, index: usize, cancel: &dyn Cancel) -> DocResult<DisplayList>;
}

/// Flowed documents: pagination depends on layout constraints.
pub trait FlowLayout: Send + Sync {
    /// Lay out against these constraints. Returns the pagination epoch, which
    /// invalidates every cached display list keyed against an older epoch (§9).
    fn layout(&mut self, constraints: LayoutConstraints, cancel: &dyn Cancel) -> DocResult<Epoch>;

    /// Pages laid out *so far*. Flowed layout is incremental: the first N pages
    /// are laid out synchronously and the rest continue in the background, with
    /// the count settling over time — exactly what Word does (§15.1).
    fn pages_ready(&self) -> usize;

    /// `None` until full pagination completes.
    fn total_pages(&self) -> Option<usize>;

    fn display_list(&self, index: usize, cancel: &dyn Cancel) -> DocResult<DisplayList>;

    /// A reflowed, non-paginated reading view. For user #1 on a phone this is
    /// *better* than a faithful page view (§12.7).
    fn reading_view(&self, width: f32, cancel: &dyn Cancel) -> DocResult<DisplayList>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutConstraints {
    pub page: Size,
    /// Device-independent pixels per point, for hinting decisions.
    pub scale: f32,
    /// Honour the document's own page size rather than fitting the viewport.
    pub honour_page_size: bool,
}

/// Increments on every edit or constraint change. Cache keys embed it (§9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Epoch(pub u64);

impl Epoch {
    pub fn bump(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }
}

/// Spreadsheets: an address space, not pages.
pub trait GridSource: Send + Sync {
    fn sheet_count(&self) -> usize;
    fn sheet_name(&self, sheet: usize) -> DocResult<String>;

    /// Populated extent. A "1 000 000 row" sheet is typically 99% empty, so
    /// this is the *used* range, not the theoretical maximum (§12.6).
    fn used_range(&self, sheet: usize) -> DocResult<CellRange>;

    /// Only the visible window is ever computed.
    fn window(
        &self,
        sheet: usize,
        range: CellRange,
        cancel: &dyn Cancel,
    ) -> DocResult<Vec<CellView>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRef {
    pub row: u32,
    pub col: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    pub start: CellRef,
    pub end: CellRef,
}

impl CellRange {
    pub fn rows(&self) -> u32 {
        self.end.row.saturating_sub(self.start.row) + 1
    }
    pub fn cols(&self) -> u32 {
        self.end.col.saturating_sub(self.start.col) + 1
    }
    pub fn cell_count(&self) -> u64 {
        u64::from(self.rows()) * u64::from(self.cols())
    }
}

/// A cell as the UI needs it: already formatted, plus the raw value for editing.
#[derive(Debug, Clone)]
pub struct CellView {
    pub at: CellRef,
    pub display: String,
    pub value: CellValue,
    pub style: StyleId,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    /// Excel-compatible error semantics are mandatory (§12.6).
    Error(CellError),
    /// Serial date/time; interpretation depends on the 1900/1904 date system.
    DateTime(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellError {
    Div0,
    NA,
    Value,
    Ref,
    Name,
    Null,
    Num,
    Spill,
}

impl CellError {
    /// The exact strings Excel shows. Tested against the corpus.
    pub fn as_str(self) -> &'static str {
        match self {
            CellError::Div0 => "#DIV/0!",
            CellError::NA => "#N/A",
            CellError::Value => "#VALUE!",
            CellError::Ref => "#REF!",
            CellError::Name => "#NAME?",
            CellError::Null => "#NULL!",
            CellError::Num => "#NUM!",
            CellError::Spill => "#SPILL!",
        }
    }
}

/// Styles are interned: most cells in a real sheet share very few (§12.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StyleId(pub u32);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_errors_match_excel_strings() {
        assert_eq!(CellError::Div0.as_str(), "#DIV/0!");
        assert_eq!(CellError::NA.as_str(), "#N/A");
        assert_eq!(CellError::Spill.as_str(), "#SPILL!");
    }

    #[test]
    fn range_arithmetic_is_inclusive() {
        let r = CellRange {
            start: CellRef { row: 0, col: 0 },
            end: CellRef { row: 9, col: 4 },
        };
        assert_eq!(r.rows(), 10);
        assert_eq!(r.cols(), 5);
        assert_eq!(r.cell_count(), 50);
    }

    #[test]
    fn single_cell_range_counts_one() {
        let r = CellRange {
            start: CellRef { row: 3, col: 3 },
            end: CellRef { row: 3, col: 3 },
        };
        assert_eq!(r.cell_count(), 1);
    }

    #[test]
    fn epoch_bumps_and_wraps() {
        let mut e = Epoch::default();
        e.bump();
        assert_eq!(e, Epoch(1));
        let mut max = Epoch(u64::MAX);
        max.bump();
        assert_eq!(max, Epoch(0), "must wrap rather than panic in release");
    }

    #[test]
    fn never_cancel_never_cancels() {
        assert!(!NeverCancel.is_cancelled());
        assert!(NeverCancel.check().is_ok());
    }
}
