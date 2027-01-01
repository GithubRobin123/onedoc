//! Range operations: autofill application, sorting, and clearing.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.6.
//!
//! These sit above the cell store and below the UI: each takes a range and
//! rewrites it, going through the normal edit path so that recalculation and
//! the §15.3 save gate both still apply.

use doc_model::{CellValue, DocError, DocResult};

use crate::autofill::{self, SourceCell};
use crate::{format_ref, SheetDocument};

/// An inclusive rectangle of cells.
///
/// Introduced where the argument lists grew long enough that four bare `u32`s
/// in a row stopped being readable: `(top, left, bottom, right)` and
/// `(top, bottom, left, right)` are both plausible orders, and getting them
/// the wrong way round would silently operate on the wrong cells. The shorter
/// range operations still take them positionally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
}

impl CellRange {
    pub fn new(top: u32, left: u32, bottom: u32, right: u32) -> Self {
        Self {
            top,
            left,
            bottom,
            right,
        }
    }

    /// True when the corners are the wrong way round, which every caller
    /// treats as a bad argument rather than an empty range.
    fn is_inverted(self) -> bool {
        self.top > self.bottom || self.left > self.right
    }
}

/// Which way a fill handle was dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillDirection {
    Down,
    Up,
    Right,
    Left,
}

impl FillDirection {
    fn delta(self) -> (i64, i64) {
        match self {
            FillDirection::Down => (1, 0),
            FillDirection::Up => (-1, 0),
            FillDirection::Right => (0, 1),
            FillDirection::Left => (0, -1),
        }
    }
}

impl SheetDocument {
    /// Continue the pattern in `(top,left)..=(bottom,right)` over `count` more
    /// cells in `direction`.
    ///
    /// This is the fill handle. The source block is read in the direction of
    /// travel so that a column of numbers dragged down sees them in order.
    pub fn autofill_range(
        &mut self,
        sheet: usize,
        range: CellRange,
        count: usize,
        direction: FillDirection,
    ) -> DocResult<()> {
        // One fill is one undo step, however many cells it writes.
        self.grouped(|doc| doc.autofill_range_inner(sheet, range, count, direction))
    }

    fn autofill_range_inner(
        &mut self,
        sheet: usize,
        range: CellRange,
        count: usize,
        direction: FillDirection,
    ) -> DocResult<()> {
        let CellRange {
            top,
            left,
            bottom,
            right,
        } = range;
        if count == 0 {
            return Ok(());
        }
        if range.is_inverted() {
            return Err(DocError::Unsupported {
                what: "fill source is inverted".into(),
            });
        }
        let Some(s) = self.state.sheets.get(sheet) else {
            return Err(DocError::Unsupported {
                what: format!("sheet {sheet}"),
            });
        };

        let (dr, dc) = direction.delta();
        let vertical = dr != 0;

        // Each "lane" is a column when filling down, a row when filling across.
        // Every lane continues its own series, which is what makes dragging a
        // two-column table extend both columns correctly.
        let lanes: Vec<u32> = if vertical {
            (left..=right).collect()
        } else {
            (top..=bottom).collect()
        };

        let mut writes: Vec<(u32, u32, String)> = Vec::new();

        for lane in lanes {
            // Read the source in travel order: reversed when dragging up/left,
            // so the "last" value the series continues from is the nearest one.
            let along: Vec<u32> = if vertical {
                (top..=bottom).collect()
            } else {
                (left..=right).collect()
            };
            let ordered: Vec<u32> = if dr < 0 || dc < 0 {
                along.iter().rev().copied().collect()
            } else {
                along
            };

            let source: Vec<SourceCell> = ordered
                .iter()
                .map(|&pos| {
                    let (r, c) = if vertical { (pos, lane) } else { (lane, pos) };
                    match s.get(r, c) {
                        Some(cell) => SourceCell {
                            value: cell.value.clone(),
                            formula: cell.formula.clone(),
                        },
                        None => SourceCell::literal(CellValue::Empty),
                    }
                })
                .collect();

            let values = autofill::fill(&source, count, dr, dc);

            // Targets start one step past the edge the drag left from.
            let edge = if vertical {
                if dr > 0 {
                    bottom
                } else {
                    top
                }
            } else if dc > 0 {
                right
            } else {
                left
            };

            for (i, v) in values.into_iter().enumerate() {
                let step = (i as i64 + 1) * if dr != 0 { dr } else { dc };
                let (r, c) = if vertical {
                    (edge as i64 + step, lane as i64)
                } else {
                    (lane as i64, edge as i64 + step)
                };
                if r < 0 || c < 0 || r >= 1_048_576 || c >= 16_384 {
                    continue;
                }
                writes.push((r as u32, c as u32, v));
            }
        }

        for (r, c, v) in writes {
            self.set_cell_input(sheet, r, c, &v)?;
        }
        Ok(())
    }

    /// Sort rows in a range by one column.
    ///
    /// Moves whole rows within the range so the other columns stay aligned
    /// with their key — sorting one column in isolation would scramble the
    /// data, which is the classic spreadsheet footgun.
    ///
    /// Formulas are moved verbatim rather than re-translated: their references
    /// travel with the row, matching Excel.
    pub fn sort_range(
        &mut self,
        sheet: usize,
        range: CellRange,
        key_col: u32,
        ascending: bool,
        has_header: bool,
    ) -> DocResult<()> {
        self.grouped(|doc| doc.sort_range_inner(sheet, range, key_col, ascending, has_header))
    }

    fn sort_range_inner(
        &mut self,
        sheet: usize,
        range: CellRange,
        key_col: u32,
        ascending: bool,
        has_header: bool,
    ) -> DocResult<()> {
        let CellRange {
            top,
            left,
            bottom,
            right,
        } = range;
        if range.is_inverted() {
            return Err(DocError::Unsupported {
                what: "sort range is inverted".into(),
            });
        }
        if key_col < left || key_col > right {
            return Err(DocError::Unsupported {
                what: format!("sort key {} is outside the range", format_ref(top, key_col)),
            });
        }
        let Some(s) = self.state.sheets.get(sheet) else {
            return Err(DocError::Unsupported {
                what: format!("sheet {sheet}"),
            });
        };

        let first = if has_header { top + 1 } else { top };
        if first > bottom {
            return Ok(());
        }

        // Snapshot each row as (key, cells) before anything is written.
        let mut rows: Vec<(CellValue, Vec<Option<crate::Cell>>)> = (first..=bottom)
            .map(|r| {
                let key = s
                    .get(r, key_col)
                    .map(|c| c.value.clone())
                    .unwrap_or(CellValue::Empty);
                let cells = (left..=right).map(|c| s.get(r, c).cloned()).collect();
                (key, cells)
            })
            .collect();

        rows.sort_by(|a, b| {
            let ord = compare_values(&a.0, &b.0);
            if ascending {
                ord
            } else {
                ord.reverse()
            }
        });

        // Write back through the normal edit path so recalculation runs.
        let mut writes: Vec<(u32, u32, Option<crate::Cell>)> = Vec::new();
        for (i, (_, cells)) in rows.into_iter().enumerate() {
            let r = first + i as u32;
            for (j, cell) in cells.into_iter().enumerate() {
                writes.push((r, left + j as u32, cell));
            }
        }

        let Some(s) = self.state.sheets.get_mut(sheet) else {
            return Ok(());
        };
        for (r, c, cell) in &writes {
            match cell {
                Some(cell) => {
                    s.cells.insert((*r, *c), cell.clone());
                }
                None => {
                    s.cells.remove(&(*r, *c));
                }
            }
        }
        for (r, c, _) in writes {
            self.state.edits.insert((sheet, r, c), CellValue::Empty);
        }
        self.recalculate(sheet);
        Ok(())
    }

    /// Clear values (but not formatting) across a range.
    pub fn clear_range(
        &mut self,
        sheet: usize,
        top: u32,
        left: u32,
        bottom: u32,
        right: u32,
    ) -> DocResult<()> {
        self.grouped(|doc| {
            for r in top..=bottom {
                for c in left..=right {
                    doc.set_cell_input(sheet, r, c, "")?;
                }
            }
            Ok(())
        })
    }
}

/// Sort ordering: blanks last, then numbers, then text, then booleans — which
/// is Excel's ordering, and keeps empty rows out of the middle of the data.
fn compare_values(a: &CellValue, b: &CellValue) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    fn rank(v: &CellValue) -> u8 {
        match v {
            CellValue::Number(_) | CellValue::DateTime(_) => 0,
            CellValue::Text(_) => 1,
            CellValue::Bool(_) => 2,
            CellValue::Error(_) => 3,
            CellValue::Empty => 4,
        }
    }

    let (ra, rb) = (rank(a), rank(b));
    if ra != rb {
        return ra.cmp(&rb);
    }
    match (a, b) {
        (
            CellValue::Number(x) | CellValue::DateTime(x),
            CellValue::Number(y) | CellValue::DateTime(y),
        ) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (CellValue::Text(x), CellValue::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
        _ => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use doc_io::{Limits, ZipWriter};

    use super::*;
    use crate::{SheetDocument, WORKBOOK_PART};

    fn open(data: &str) -> SheetDocument {
        let mut w = ZipWriter::new();
        w.add(
            WORKBOOK_PART,
            br#"<workbook xmlns:r="x"><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>"#,
        );
        w.add(
            "xl/_rels/workbook.xml.rels",
            br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        let sheet = format!(r#"<worksheet><sheetData>{data}</sheetData></worksheet>"#);
        w.add("xl/worksheets/sheet1.xml", sheet.as_bytes());
        SheetDocument::open(&w.finish(), Limits::default()).unwrap()
    }

    fn col(doc: &SheetDocument, rows: std::ops::RangeInclusive<u32>, c: u32) -> Vec<String> {
        rows.map(|r| doc.sheets()[0].display(r, c)).collect()
    }

    // --- autofill ---

    #[test]
    fn dragging_one_two_down_continues_the_series() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
        );
        doc.autofill_range(0, CellRange::new(0, 0, 1, 0), 3, FillDirection::Down)
            .unwrap();
        assert_eq!(col(&doc, 0..=4, 0), vec!["1", "2", "3", "4", "5"]);
    }

    #[test]
    fn dragging_across_fills_each_row_independently() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row>
               <row r="2"><c r="A2"><v>10</v></c><c r="B2"><v>20</v></c></row>"#,
        );
        doc.autofill_range(0, CellRange::new(0, 0, 1, 1), 2, FillDirection::Right)
            .unwrap();
        assert_eq!(doc.sheets()[0].display(0, 2), "3");
        assert_eq!(doc.sheets()[0].display(0, 3), "4");
        assert_eq!(
            doc.sheets()[0].display(1, 2),
            "30",
            "second row keeps its own step"
        );
        assert_eq!(doc.sheets()[0].display(1, 3), "40");
    }

    #[test]
    fn dragging_a_two_column_block_extends_both_columns() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>100</v></c></row>
               <row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>200</v></c></row>"#,
        );
        doc.autofill_range(0, CellRange::new(0, 0, 1, 1), 2, FillDirection::Down)
            .unwrap();
        assert_eq!(col(&doc, 2..=3, 0), vec!["3", "4"]);
        assert_eq!(col(&doc, 2..=3, 1), vec!["300", "400"]);
    }

    #[test]
    fn dragging_upward_continues_backwards() {
        // Source in rows 5-6; dragging up should count down.
        let mut doc = open(
            r#"<row r="5"><c r="A5"><v>10</v></c></row><row r="6"><c r="A6"><v>20</v></c></row>"#,
        );
        doc.autofill_range(0, CellRange::new(4, 0, 5, 0), 2, FillDirection::Up)
            .unwrap();
        // Reading upward the series is 20, 10 -> step -10, so A4=0, A3=-10.
        assert_eq!(doc.sheets()[0].display(3, 0), "0");
        assert_eq!(doc.sheets()[0].display(2, 0), "-10");
    }

    #[test]
    fn filling_formulas_shifts_their_references() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>3</v></c>
               <c r="C1"><f>A1+B1</f><v>5</v></c></row>
               <row r="2"><c r="A2"><v>4</v></c><c r="B2"><v>6</v></c></row>"#,
        );
        doc.autofill_range(0, CellRange::new(0, 2, 0, 2), 1, FillDirection::Down)
            .unwrap();
        assert_eq!(
            doc.sheets()[0].get(1, 2).unwrap().formula.as_deref(),
            Some("A2+B2")
        );
        assert_eq!(doc.sheets()[0].display(1, 2), "10", "and it evaluates");
    }

    #[test]
    fn filling_weekdays_works_end_to_end() {
        let mut doc = open(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Mon</t></is></c></row>"#);
        doc.autofill_range(0, CellRange::new(0, 0, 0, 0), 3, FillDirection::Down)
            .unwrap();
        assert_eq!(col(&doc, 1..=3, 0), vec!["Tue", "Wed", "Thu"]);
    }

    #[test]
    fn a_zero_count_fill_changes_nothing() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
        doc.autofill_range(0, CellRange::new(0, 0, 0, 0), 0, FillDirection::Down)
            .unwrap();
        assert_eq!(doc.sheets()[0].cells.len(), 1);
    }

    // --- sort ---

    #[test]
    fn sorting_moves_whole_rows_not_just_the_key_column() {
        // The classic footgun: sorting one column alone scrambles the data.
        let mut doc = open(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>c</t></is></c><c r="B1"><v>3</v></c></row>
               <row r="2"><c r="A2" t="inlineStr"><is><t>a</t></is></c><c r="B2"><v>1</v></c></row>
               <row r="3"><c r="A3" t="inlineStr"><is><t>b</t></is></c><c r="B3"><v>2</v></c></row>"#,
        );
        doc.sort_range(0, CellRange::new(0, 0, 2, 1), 0, true, false)
            .unwrap();
        assert_eq!(col(&doc, 0..=2, 0), vec!["a", "b", "c"]);
        assert_eq!(
            col(&doc, 0..=2, 1),
            vec!["1", "2", "3"],
            "the companion column must travel with its key"
        );
    }

    #[test]
    fn sorting_descending_reverses() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>2</v></c></row><row r="2"><c r="A2"><v>3</v></c></row>
               <row r="3"><c r="A3"><v>1</v></c></row>"#,
        );
        doc.sort_range(0, CellRange::new(0, 0, 2, 0), 0, false, false)
            .unwrap();
        assert_eq!(col(&doc, 0..=2, 0), vec!["3", "2", "1"]);
    }

    #[test]
    fn a_header_row_stays_put() {
        let mut doc = open(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c></row>
               <row r="2"><c r="A2" t="inlineStr"><is><t>zoe</t></is></c></row>
               <row r="3"><c r="A3" t="inlineStr"><is><t>amy</t></is></c></row>"#,
        );
        doc.sort_range(0, CellRange::new(0, 0, 2, 0), 0, true, true)
            .unwrap();
        assert_eq!(col(&doc, 0..=2, 0), vec!["Name", "amy", "zoe"]);
    }

    #[test]
    fn blanks_sort_to_the_end_rather_than_the_middle() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>5</v></c></row>
               <row r="3"><c r="A3"><v>1</v></c></row>"#,
        );
        doc.sort_range(0, CellRange::new(0, 0, 2, 0), 0, true, false)
            .unwrap();
        assert_eq!(col(&doc, 0..=2, 0), vec!["1", "5", ""]);
    }

    #[test]
    fn numbers_sort_before_text() {
        let mut doc = open(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>apple</t></is></c></row>
               <row r="2"><c r="A2"><v>42</v></c></row>"#,
        );
        doc.sort_range(0, CellRange::new(0, 0, 1, 0), 0, true, false)
            .unwrap();
        assert_eq!(col(&doc, 0..=1, 0), vec!["42", "apple"]);
    }

    #[test]
    fn text_sorting_is_case_insensitive() {
        let mut doc = open(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Banana</t></is></c></row>
               <row r="2"><c r="A2" t="inlineStr"><is><t>apple</t></is></c></row>"#,
        );
        doc.sort_range(0, CellRange::new(0, 0, 1, 0), 0, true, false)
            .unwrap();
        assert_eq!(col(&doc, 0..=1, 0), vec!["apple", "Banana"]);
    }

    #[test]
    fn a_key_outside_the_range_is_rejected() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
        assert!(doc
            .sort_range(0, CellRange::new(0, 0, 1, 0), 5, true, false)
            .is_err());
    }

    #[test]
    fn sorting_preserves_formatting_with_its_row() {
        use crate::styles::CellStyle;
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>2</v></c></row><row r="2"><c r="A2"><v>1</v></c></row>"#,
        );
        doc.set_style(
            0,
            1,
            0,
            &CellStyle {
                bold: true,
                ..Default::default()
            },
        )
        .unwrap();
        doc.sort_range(0, CellRange::new(0, 0, 1, 0), 0, true, false)
            .unwrap();
        // The value 1 moved to row 0 and must bring its bold with it.
        assert_eq!(doc.sheets()[0].display(0, 0), "1");
        assert!(doc.style_of(0, 0, 0).bold);
    }

    // --- clear ---

    #[test]
    fn clearing_a_range_empties_values() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row>"#);
        doc.clear_range(0, 0, 0, 0, 1).unwrap();
        assert_eq!(doc.sheets()[0].display(0, 0), "");
        assert_eq!(doc.sheets()[0].display(0, 1), "");
    }
}
