//! Display lists — **the single output currency of every format adapter**.
//!
//! The UI consumes only display lists. Adding a format therefore means writing
//! one adapter that emits these, and the entire viewer, search, selection and
//! export stack comes free (§8, §16.1 rule 4).
//!
//! A display list is deliberately *resolution independent*: it says "this glyph
//! run at this transform", never "these pixels". Rasterisation happens later
//! and at whatever scale the viewport needs (§9).

use crate::geom::{Rect, Transform};
use crate::text::TextIndex;

/// Interned handle into a `ResourceArena`. Fonts and images are shared: a DOCX
/// that repeats one logo 200 times must hold a single decoded copy (§8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResourceId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 255 }
    }

    pub fn is_visible(&self) -> bool {
        self.a > 0
    }
}

/// One positioned glyph. Positions are pre-shaped: shaping (HarfBuzz) has
/// already run, so the renderer never re-measures text. This is what keeps
/// layout identical across all platforms (§6.1 rationale for Flutter).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// Index into the font, *not* a Unicode codepoint.
    pub id: u16,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct GlyphRun {
    pub font: ResourceId,
    pub size: f32,
    pub color: Color,
    pub glyphs: Vec<Glyph>,
    /// Where this run's characters live in the document's text index, so that
    /// selection, search highlighting and the invisible OCR layer can map
    /// between pixels and characters (§12.4).
    pub text_offset: usize,
    pub text_len: usize,
    /// PDF text rendering mode. Mode 3 = invisible, used for the OCR layer
    /// underneath a scanned image (§12.4).
    pub invisible: bool,
}

#[derive(Debug, Clone)]
pub struct PathData {
    /// Flattened path in the item's local space.
    pub verbs: Vec<PathVerb>,
    pub fill: Option<Color>,
    pub stroke: Option<Color>,
    pub stroke_width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathVerb {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Debug, Clone)]
pub struct ImageRef {
    pub image: ResourceId,
    /// Destination rectangle in page space.
    pub dest: Rect,
    /// Set when the source is a scan, so night mode knows not to invert it
    /// (§12.2: never invert photographs).
    pub is_photographic: bool,
}

#[derive(Debug, Clone)]
pub enum DrawItem {
    Glyphs(GlyphRun),
    Path(PathData),
    Image(ImageRef),
    /// Push a clip rect; must be balanced by `PopClip`.
    PushClip(Rect),
    PopClip,
    /// Push a transform; must be balanced by `PopTransform`.
    PushTransform(Transform),
    PopTransform,
}

#[derive(Debug, Clone)]
pub struct Link {
    pub bounds: Rect,
    pub target: LinkTarget,
}

#[derive(Debug, Clone)]
pub enum LinkTarget {
    Page(usize),
    /// External URI. **Never navigated automatically** — document content must
    /// not be able to reach the network (§14.1).
    Uri(String),
    Anchor(String),
}

/// Everything needed to paint one page, and nothing more.
#[derive(Debug, Clone, Default)]
pub struct DisplayList {
    pub items: Vec<DrawItem>,
    pub text: TextIndex,
    pub links: Vec<Link>,
    pub bounds: Rect,
}

impl DisplayList {
    pub fn new(bounds: Rect) -> Self {
        Self {
            items: Vec::new(),
            text: TextIndex::default(),
            links: Vec::new(),
            bounds,
        }
    }

    pub fn push(&mut self, item: DrawItem) {
        self.items.push(item);
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Debug/consistency check: clip and transform pushes must balance.
    /// Called by the corpus runner on every page (§17) — an unbalanced list
    /// means a renderer bug that would corrupt everything painted after it.
    pub fn is_balanced(&self) -> bool {
        let mut clips: i32 = 0;
        let mut transforms: i32 = 0;
        for item in &self.items {
            match item {
                DrawItem::PushClip(_) => clips += 1,
                DrawItem::PopClip => {
                    clips -= 1;
                    if clips < 0 {
                        return false;
                    }
                }
                DrawItem::PushTransform(_) => transforms += 1,
                DrawItem::PopTransform => {
                    transforms -= 1;
                    if transforms < 0 {
                        return false;
                    }
                }
                _ => {}
            }
        }
        clips == 0 && transforms == 0
    }

    /// Total glyph count — a cheap proxy for page complexity, used by the
    /// performance harness to pick pathological pages out of the corpus.
    pub fn glyph_count(&self) -> usize {
        self.items
            .iter()
            .map(|i| match i {
                DrawItem::Glyphs(run) => run.glyphs.len(),
                _ => 0,
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(n: usize) -> DrawItem {
        DrawItem::Glyphs(GlyphRun {
            font: ResourceId(0),
            size: 12.0,
            color: Color::BLACK,
            glyphs: (0..n)
                .map(|i| Glyph {
                    id: i as u16,
                    x: i as f32 * 6.0,
                    y: 0.0,
                })
                .collect(),
            text_offset: 0,
            text_len: n,
            invisible: false,
        })
    }

    #[test]
    fn empty_list_is_balanced() {
        assert!(DisplayList::default().is_balanced());
    }

    #[test]
    fn balanced_nesting_passes() {
        let mut dl = DisplayList::new(Rect::new(0.0, 0.0, 100.0, 100.0));
        dl.push(DrawItem::PushClip(Rect::new(0.0, 0.0, 50.0, 50.0)));
        dl.push(DrawItem::PushTransform(Transform::scale(2.0, 2.0)));
        dl.push(run(3));
        dl.push(DrawItem::PopTransform);
        dl.push(DrawItem::PopClip);
        assert!(dl.is_balanced());
        assert_eq!(dl.glyph_count(), 3);
    }

    #[test]
    fn unbalanced_push_is_caught() {
        let mut dl = DisplayList::default();
        dl.push(DrawItem::PushClip(Rect::default()));
        assert!(!dl.is_balanced());
    }

    #[test]
    fn pop_without_push_is_caught() {
        let mut dl = DisplayList::default();
        dl.push(DrawItem::PopClip);
        assert!(
            !dl.is_balanced(),
            "underflow must not be treated as balanced"
        );
    }

    #[test]
    fn transparent_color_is_not_visible() {
        assert!(!Color::TRANSPARENT.is_visible());
        assert!(Color::BLACK.is_visible());
    }
}
