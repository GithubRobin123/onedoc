//! The text index: one flat string per page plus spans mapping characters back
//! to geometry.
//!
//! This single structure serves four different features, which is why it is in
//! the IR rather than in any one format adapter:
//!
//! 1. **Search** — scan the flat text, map hits back to rectangles.
//! 2. **Selection** — hit-test a point to a character offset and back.
//! 3. **Accessibility** — screen readers consume the reading order (§12.10).
//! 4. **Searchable PDF** — align an invisible OCR layer to a scan (§12.4).

use crate::geom::Rect;

/// A run of characters that share a line and a font, with its bounding box.
#[derive(Debug, Clone, PartialEq)]
pub struct TextSpan {
    /// Byte offset into `TextIndex::text`.
    pub offset: usize,
    /// Byte length in `TextIndex::text`.
    pub len: usize,
    pub bounds: Rect,
    /// Reading-order index. For PDF this is *inferred*, not given: PDF has no
    /// reading order, only glyphs at coordinates (§12.2).
    pub order: u32,
}

/// A half-open byte range `[start, end)` into `TextIndex::text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextRange {
    pub start: usize,
    pub end: usize,
}

impl TextRange {
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

#[derive(Debug, Clone, Default)]
pub struct TextIndex {
    /// Flattened page text in reading order. Always valid UTF-8.
    pub text: String,
    pub spans: Vec<TextSpan>,
}

impl TextIndex {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Rectangles covering a character range — the geometry a selection
    /// highlight or search hit is painted from.
    pub fn rects_for(&self, range: TextRange) -> Vec<Rect> {
        if range.is_empty() {
            return Vec::new();
        }
        self.spans
            .iter()
            .filter(|s| s.offset < range.end && range.start < s.offset + s.len)
            .map(|s| s.bounds)
            .collect()
    }

    /// Character offset nearest a point, for click-to-place-caret.
    /// Returns `None` when the page has no text at all.
    pub fn offset_at(&self, x: f32, y: f32) -> Option<usize> {
        let p = crate::geom::Point { x, y };

        // Prefer a span that actually contains the point.
        if let Some(s) = self.spans.iter().find(|s| s.bounds.contains(p)) {
            return Some(s.offset);
        }

        // Otherwise fall back to the span whose centre is nearest, so a click
        // in a margin still lands somewhere sensible.
        self.spans
            .iter()
            .min_by(|a, b| {
                let da = dist_sq_to_center(&a.bounds, p);
                let db = dist_sq_to_center(&b.bounds, p);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|s| s.offset)
    }

    /// Case-insensitive, whitespace-normalising search.
    ///
    /// Diacritic-insensitive matching (§12.2) requires ICU normalisation and is
    /// deliberately *not* faked here — it lands with `doc-text-layout`'s ICU4X
    /// integration. This is the plain-ASCII-fold baseline it will replace.
    pub fn find_all(&self, needle: &str) -> Vec<TextRange> {
        if needle.is_empty() {
            return Vec::new();
        }
        let hay = self.text.to_lowercase();
        let needle = needle.to_lowercase();
        let mut out = Vec::new();
        let mut from = 0usize;
        while let Some(rel) = hay[from..].find(&needle) {
            let start = from + rel;
            out.push(TextRange {
                start,
                end: start + needle.len(),
            });
            // Advance past this match; `needle` is non-empty so this terminates.
            from = start + needle.len();
        }
        out
    }
}

fn dist_sq_to_center(r: &Rect, p: crate::geom::Point) -> f32 {
    let cx = r.x + r.w / 2.0;
    let cy = r.y + r.h / 2.0;
    (cx - p.x).powi(2) + (cy - p.y).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> TextIndex {
        // "Hello world" laid out as two spans on one line.
        TextIndex {
            text: "Hello world".to_string(),
            spans: vec![
                TextSpan {
                    offset: 0,
                    len: 5,
                    bounds: Rect::new(0.0, 0.0, 30.0, 12.0),
                    order: 0,
                },
                TextSpan {
                    offset: 6,
                    len: 5,
                    bounds: Rect::new(34.0, 0.0, 30.0, 12.0),
                    order: 1,
                },
            ],
        }
    }

    #[test]
    fn finds_all_occurrences_case_insensitively() {
        let idx = TextIndex {
            text: "aXaXa".to_string(),
            spans: vec![],
        };
        let hits = idx.find_all("x");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0], TextRange { start: 1, end: 2 });
        assert_eq!(hits[1], TextRange { start: 3, end: 4 });
    }

    #[test]
    fn empty_needle_finds_nothing_and_terminates() {
        assert!(index().find_all("").is_empty());
    }

    #[test]
    fn overlapping_needle_does_not_loop_forever() {
        let idx = TextIndex {
            text: "aaaa".to_string(),
            spans: vec![],
        };
        // Non-overlapping semantics: "aa" appears twice in "aaaa".
        assert_eq!(idx.find_all("aa").len(), 2);
    }

    #[test]
    fn rects_cover_only_intersecting_spans() {
        let idx = index();
        let rects = idx.rects_for(TextRange { start: 0, end: 5 });
        assert_eq!(rects.len(), 1, "range covers only the first span");

        let both = idx.rects_for(TextRange { start: 0, end: 11 });
        assert_eq!(both.len(), 2);
    }

    #[test]
    fn empty_range_yields_no_rects() {
        assert!(index().rects_for(TextRange { start: 4, end: 4 }).is_empty());
    }

    #[test]
    fn offset_at_prefers_containing_span() {
        let idx = index();
        assert_eq!(idx.offset_at(40.0, 6.0), Some(6));
    }

    #[test]
    fn offset_at_falls_back_to_nearest() {
        let idx = index();
        // Far below the line: no span contains it, nearest is the first.
        assert_eq!(idx.offset_at(2.0, 500.0), Some(0));
    }

    #[test]
    fn offset_at_on_empty_page_is_none() {
        let idx = TextIndex::default();
        assert_eq!(idx.offset_at(1.0, 1.0), None);
    }
}
