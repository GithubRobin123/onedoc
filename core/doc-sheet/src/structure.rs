//! Inserting and deleting whole rows and columns.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.6.
//!
//! This is the operation people reach for constantly and the one most likely
//! to corrupt a sheet if it is done naively, because four things have to move
//! together and stay consistent:
//!
//!   1. the cells themselves,
//!   2. every formula that *refers* to what moved — anywhere on the sheet,
//!      not just in the cells that shifted,
//!   3. merged regions, which may straddle the edit,
//!   4. row heights and column widths, which are keyed by position.
//!
//! Miss any one and the damage is silent: a lookup quietly points one row off
//! and every number downstream is wrong but plausible. So all four move here,
//! in one grouped edit that undoes as a single step.

use std::collections::BTreeMap;

use doc_model::{DocError, DocResult};

use crate::formula::{adjust_text, Axis};
use crate::{Cell, SheetDocument};

/// Excel's grid limits, past which a file will not open.
const MAX_ROWS: u32 = 1_048_576;
const MAX_COLS: u32 = 16_384;

fn limit(axis: Axis) -> u32 {
    match axis {
        Axis::Row => MAX_ROWS,
        Axis::Col => MAX_COLS,
    }
}

/// Where a coordinate lands after `count` positions are removed at `at`.
/// `None` means it was inside the removed block.
fn after_delete(v: u32, at: u32, count: u32) -> Option<u32> {
    if v < at {
        Some(v)
    } else if v < at.saturating_add(count) {
        None
    } else {
        Some(v - count)
    }
}

/// Where a coordinate lands after `count` positions are inserted at `at`.
/// `None` means it was pushed off the end of the grid.
fn after_insert(v: u32, at: u32, count: u32, max: u32) -> Option<u32> {
    if v < at {
        return Some(v);
    }
    let moved = v as u64 + count as u64;
    if moved >= max as u64 {
        None
    } else {
        Some(moved as u32)
    }
}

impl SheetDocument {
    /// Insert `count` blank rows above row `at`.
    pub fn insert_rows(&mut self, sheet: usize, at: u32, count: u32) -> DocResult<()> {
        self.restructure(sheet, Axis::Row, at, count as i64)
    }

    /// Delete `count` rows starting at row `at`.
    pub fn delete_rows(&mut self, sheet: usize, at: u32, count: u32) -> DocResult<()> {
        self.restructure(sheet, Axis::Row, at, -(count as i64))
    }

    /// Insert `count` blank columns to the left of column `at`.
    pub fn insert_cols(&mut self, sheet: usize, at: u32, count: u32) -> DocResult<()> {
        self.restructure(sheet, Axis::Col, at, count as i64)
    }

    /// Delete `count` columns starting at column `at`.
    pub fn delete_cols(&mut self, sheet: usize, at: u32, count: u32) -> DocResult<()> {
        self.restructure(sheet, Axis::Col, at, -(count as i64))
    }

    /// Delete rows in `top..=bottom` whose values in `key_cols` repeat an
    /// earlier row. Returns how many rows were removed.
    ///
    /// The first occurrence is always kept, which is the rule people expect:
    /// "remove duplicates" means "keep one of each", and keeping the *last*
    /// would reorder the data for no reason.
    pub fn remove_duplicates(
        &mut self,
        sheet: usize,
        top: u32,
        bottom: u32,
        key_cols: &[u32],
        has_header: bool,
    ) -> DocResult<u32> {
        if sheet >= self.state.sheets.len() {
            return Err(DocError::Unsupported {
                what: format!("sheet {sheet} of {}", self.state.sheets.len()),
            });
        }
        if key_cols.is_empty() || top > bottom {
            return Err(DocError::Unsupported {
                what: "remove duplicates needs at least one column".into(),
            });
        }

        let first = if has_header {
            top.saturating_add(1)
        } else {
            top
        };
        let Some(s) = self.state.sheets.get(sheet) else {
            return Ok(0);
        };

        // The key is the displayed text, so 1 and 1.0 count as the same value
        // — which is what someone looking at the sheet sees.
        let mut seen: std::collections::HashSet<Vec<String>> = std::collections::HashSet::new();
        let mut doomed: Vec<u32> = Vec::new();
        for r in first..=bottom {
            let key: Vec<String> = key_cols.iter().map(|&c| s.display(r, c)).collect();
            if !seen.insert(key) {
                doomed.push(r);
            }
        }
        if doomed.is_empty() {
            return Ok(0);
        }

        let removed = doomed.len() as u32;
        self.grouped(|doc| {
            // Bottom up, so each deletion cannot shift the rows still to go.
            for r in doomed.into_iter().rev() {
                doc.restructure(sheet, Axis::Row, r, -1)?;
            }
            Ok::<(), DocError>(())
        })?;
        Ok(removed)
    }

    /// The shared body of all four. `delta` is positive to insert, negative
    /// to delete.
    fn restructure(&mut self, sheet: usize, axis: Axis, at: u32, delta: i64) -> DocResult<()> {
        if delta == 0 {
            return Ok(());
        }
        let max = limit(axis);
        if at >= max {
            return Err(DocError::Unsupported {
                what: format!("position {at} is outside Excel's grid"),
            });
        }
        if sheet >= self.state.sheets.len() {
            return Err(DocError::Unsupported {
                what: format!("sheet {sheet} of {}", self.state.sheets.len()),
            });
        }

        self.grouped(|doc| {
            doc.move_cells(sheet, axis, at, delta);
            doc.move_merges(sheet, axis, at, delta);
            doc.move_sizes(sheet, axis, at, delta);
            doc.adjust_formulas(sheet, axis, at, delta);

            // Mark the sheet dirty at the edit point so the save gate sees it.
            let (r, c) = match axis {
                Axis::Row => (at, 0),
                Axis::Col => (0, at),
            };
            doc.state
                .edits
                .insert((sheet, r, c), doc_model::CellValue::Empty);
            doc.recalculate(sheet);
            Ok(())
        })
    }

    fn move_cells(&mut self, sheet: usize, axis: Axis, at: u32, delta: i64) {
        let Some(s) = self.state.sheets.get_mut(sheet) else {
            return;
        };
        let max = limit(axis);
        let old = std::mem::take(&mut s.cells);
        let mut moved: BTreeMap<(u32, u32), Cell> = BTreeMap::new();

        for ((row, col), cell) in old {
            let v = match axis {
                Axis::Row => row,
                Axis::Col => col,
            };
            let placed = if delta > 0 {
                after_insert(v, at, delta as u32, max)
            } else {
                after_delete(v, at, (-delta) as u32)
            };
            // A cell that was deleted, or pushed off the end of the grid, is
            // simply gone — the same thing Excel does.
            let Some(v) = placed else { continue };
            let key = match axis {
                Axis::Row => (v, col),
                Axis::Col => (row, v),
            };
            moved.insert(key, cell);
        }
        s.cells = moved;
    }

    fn move_merges(&mut self, sheet: usize, axis: Axis, at: u32, delta: i64) {
        let Some(s) = self.state.sheets.get_mut(sheet) else {
            return;
        };
        let max = limit(axis);
        let mut kept = Vec::with_capacity(s.merges.len());

        for &(top, left, bottom, right) in &s.merges {
            let (lo, hi) = match axis {
                Axis::Row => (top, bottom),
                Axis::Col => (left, right),
            };

            let (new_lo, new_hi) = if delta > 0 {
                let n = delta as u32;
                // An insert inside a merge stretches it; one above moves it.
                let l = after_insert(lo, at, n, max);
                let h = if hi >= at {
                    after_insert(hi, at, n, max)
                } else {
                    Some(hi)
                };
                match (l, h) {
                    (Some(l), Some(h)) => (l, h),
                    // Pushed off the grid; the merge cannot be kept.
                    _ => continue,
                }
            } else {
                let n = (-delta) as u32;
                let l = after_delete(lo, at, n);
                let h = after_delete(hi, at, n);
                match (l, h) {
                    (Some(l), Some(h)) => (l, h),
                    // The low edge was deleted: the merge starts where the
                    // deleted block was.
                    (None, Some(h)) => (at, h),
                    // The high edge was deleted: it ends just before it.
                    (Some(l), None) => match at.checked_sub(1) {
                        Some(h) => (l, h),
                        None => continue,
                    },
                    // Entirely inside the deleted block.
                    (None, None) => continue,
                }
            };

            if new_lo > new_hi {
                continue;
            }
            let merged = match axis {
                Axis::Row => (new_lo, left, new_hi, right),
                Axis::Col => (top, new_lo, bottom, new_hi),
            };
            // A merge that has collapsed to a single cell is not a merge.
            if merged.0 == merged.2 && merged.1 == merged.3 {
                continue;
            }
            kept.push(merged);
        }
        s.merges = kept;
    }

    fn move_sizes(&mut self, sheet: usize, axis: Axis, at: u32, delta: i64) {
        let Some(s) = self.state.sheets.get_mut(sheet) else {
            return;
        };
        let max = limit(axis);
        let old = match axis {
            Axis::Row => std::mem::take(&mut s.row_heights),
            Axis::Col => std::mem::take(&mut s.col_widths),
        };
        let mut moved = BTreeMap::new();
        for (v, size) in old {
            let placed = if delta > 0 {
                after_insert(v, at, delta as u32, max)
            } else {
                after_delete(v, at, (-delta) as u32)
            };
            if let Some(v) = placed {
                moved.insert(v, size);
            }
        }
        match axis {
            Axis::Row => s.row_heights = moved,
            Axis::Col => s.col_widths = moved,
        }
    }

    /// Rewrite every formula on the sheet so its references follow the move.
    ///
    /// Every formula, not only the ones that shifted: a formula that stayed
    /// put can still point at a row that did not.
    fn adjust_formulas(&mut self, sheet: usize, axis: Axis, at: u32, delta: i64) {
        let Some(s) = self.state.sheets.get_mut(sheet) else {
            return;
        };
        let mut rewritten: Vec<((u32, u32), String)> = Vec::new();
        for (&key, cell) in s.cells.iter() {
            let Some(src) = &cell.formula else { continue };
            // A formula we cannot parse is left exactly as the user wrote it.
            // Guessing at its references would be worse than leaving it.
            if let Some(next) = adjust_text(src, axis, at, delta) {
                if &next != src {
                    rewritten.push((key, next));
                }
            }
        }
        for (key, next) in rewritten {
            if let Some(cell) = s.cells.get_mut(&key) {
                cell.formula = Some(next);
            }
        }

        // The record of what the user typed has to move with the cells, or a
        // later save would write the old text back.
        let old = std::mem::take(&mut self.state.formula_edits);
        let max = limit(axis);
        let mut moved = BTreeMap::new();
        for ((sh, row, col), src) in old {
            if sh != sheet {
                moved.insert((sh, row, col), src);
                continue;
            }
            let v = match axis {
                Axis::Row => row,
                Axis::Col => col,
            };
            let placed = if delta > 0 {
                after_insert(v, at, delta as u32, max)
            } else {
                after_delete(v, at, (-delta) as u32)
            };
            let Some(v) = placed else { continue };
            let key = match axis {
                Axis::Row => (sh, v, col),
                Axis::Col => (sh, row, v),
            };
            let next = adjust_text(&src, axis, at, delta).unwrap_or(src);
            moved.insert(key, next);
        }
        self.state.formula_edits = moved;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::{adjust_for_structure, parse, render};
    use doc_io::{Limits, ZipWriter};

    pub(super) fn make_xlsx(sheet_data: &str) -> Vec<u8> {
        let mut w = ZipWriter::new();
        w.add("[Content_Types].xml", br#"<?xml version="1.0"?><Types/>"#);
        w.add(
            "xl/workbook.xml",
            br#"<?xml version="1.0"?><workbook xmlns:r="http://x"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        );
        w.add(
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0"?><Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        let sheet = format!(
            r#"<?xml version="1.0"?><worksheet><sheetData>{sheet_data}</sheetData></worksheet>"#
        );
        w.add("xl/worksheets/sheet1.xml", sheet.as_bytes());
        w.finish()
    }

    /// Two columns of text, for the duplicate tests next door.
    pub(super) fn two_columns(rows: &[(&str, &str)]) -> Vec<u8> {
        let mut out = String::new();
        for (i, (a, b)) in rows.iter().enumerate() {
            let r = i + 1;
            out.push_str(&format!(
                r#"<row r="{r}"><c r="A{r}" t="str"><v>{a}</v></c><c r="B{r}" t="str"><v>{b}</v></c></row>"#
            ));
        }
        make_xlsx(&out)
    }

    fn column(values: &[&str]) -> Vec<u8> {
        let mut rows = String::new();
        for (i, v) in values.iter().enumerate() {
            let r = i + 1;
            if v.is_empty() {
                continue;
            }
            rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><v>{v}</v></c></row>"#));
        }
        make_xlsx(&rows)
    }

    pub(super) fn open(bytes: &[u8]) -> SheetDocument {
        SheetDocument::open(bytes, Limits::default()).unwrap()
    }

    // --- reference adjustment ------------------------------------------------

    fn adjusted(src: &str, axis: Axis, at: u32, delta: i64) -> String {
        render(&adjust_for_structure(&parse(src).unwrap(), axis, at, delta))
    }

    #[test]
    fn an_insert_shifts_references_below_it() {
        // Row 0 is row 1 on screen, so inserting at 1 means "above row 2".
        assert_eq!(adjusted("A5", Axis::Row, 1, 1), "A6");
        assert_eq!(adjusted("A1", Axis::Row, 1, 1), "A1", "above the insert");
        assert_eq!(adjusted("B2", Axis::Col, 1, 2), "D2");
    }

    #[test]
    fn an_insert_moves_absolute_references_too() {
        // The distinction that matters: filling a formula leaves $A$1 alone,
        // but inserting a row above it does not — the cell physically moved.
        assert_eq!(adjusted("$A$5", Axis::Row, 1, 1), "$A$6");
        assert_eq!(adjusted("$A5", Axis::Row, 1, 1), "$A6");
        assert_eq!(adjusted("A$5", Axis::Row, 1, 1), "A$6");
    }

    #[test]
    fn deleting_the_referenced_cell_gives_a_ref_error() {
        assert_eq!(adjusted("A3", Axis::Row, 2, -1), "#REF!");
        assert_eq!(adjusted("A3+1", Axis::Row, 2, -1), "#REF!+1");
        assert_eq!(adjusted("A9", Axis::Row, 2, -1), "A8", "below the deletion");
        assert_eq!(adjusted("A1", Axis::Row, 2, -1), "A1", "above it");
    }

    #[test]
    fn deleting_inside_a_range_shrinks_it_rather_than_breaking_it() {
        // A1:A10 with row 3 removed is A1:A9, not #REF!. Breaking a SUM
        // because one of its rows went away would be maddening.
        assert_eq!(adjusted("SUM(A1:A10)", Axis::Row, 2, -1), "SUM(A1:A9)");
        assert_eq!(adjusted("SUM(A1:A10)", Axis::Row, 0, -3), "SUM(A1:A7)");
        assert_eq!(adjusted("SUM(A5:A10)", Axis::Row, 4, -2), "SUM(A5:A8)");
    }

    #[test]
    fn deleting_a_whole_range_does_give_a_ref_error() {
        // Excel keeps the call and poisons the argument: =SUM(#REF!), not a
        // bare #REF!. The distinction matters when the user goes to fix it.
        assert_eq!(adjusted("SUM(A3:A5)", Axis::Row, 2, -3), "SUM(#REF!)");
    }

    #[test]
    fn an_insert_inside_a_range_widens_it() {
        assert_eq!(adjusted("SUM(A1:A10)", Axis::Row, 4, 2), "SUM(A1:A12)");
    }

    // --- cells ---------------------------------------------------------------

    #[test]
    fn inserting_a_row_pushes_the_rows_below_it_down() {
        let mut doc = open(&column(&["1", "2", "3"]));
        doc.insert_rows(0, 1, 1).unwrap();
        let s = &doc.sheets()[0];
        assert_eq!(s.display(0, 0), "1");
        assert_eq!(s.display(1, 0), "", "the new blank row");
        assert_eq!(s.display(2, 0), "2");
        assert_eq!(s.display(3, 0), "3");
    }

    #[test]
    fn deleting_a_row_pulls_the_rows_below_it_up() {
        let mut doc = open(&column(&["1", "2", "3"]));
        doc.delete_rows(0, 1, 1).unwrap();
        let s = &doc.sheets()[0];
        assert_eq!(s.display(0, 0), "1");
        assert_eq!(s.display(1, 0), "3");
        assert_eq!(s.display(2, 0), "");
    }

    #[test]
    fn inserting_and_deleting_columns_works_the_same_way() {
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><v>3</v></c></row>"#,
        );
        let mut doc = open(&xlsx);
        doc.insert_cols(0, 1, 1).unwrap();
        assert_eq!(doc.sheets()[0].display(0, 0), "1");
        assert_eq!(doc.sheets()[0].display(0, 1), "");
        assert_eq!(doc.sheets()[0].display(0, 2), "2");

        doc.delete_cols(0, 1, 1).unwrap();
        assert_eq!(doc.sheets()[0].display(0, 1), "2", "back where it started");
    }

    #[test]
    fn a_formula_follows_the_cell_it_points_at() {
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>10</v></c></row>
               <row r="2"><c r="A2"><f>A1*2</f><v>20</v></c></row>"#,
        );
        let mut doc = open(&xlsx);
        doc.insert_rows(0, 0, 1).unwrap();

        // Everything moved down one: the value is now A2, the formula A3.
        assert_eq!(doc.sheets()[0].display(1, 0), "10");
        assert_eq!(
            doc.sheets()[0].get(2, 0).and_then(|c| c.formula.clone()),
            Some("A2*2".to_string()),
            "the reference must follow the value it points at"
        );
        assert_eq!(doc.sheets()[0].display(2, 0), "20", "and still evaluate");
    }

    #[test]
    fn a_sum_over_a_range_grows_when_a_row_is_inserted_into_it() {
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>1</v></c></row>
               <row r="2"><c r="A2"><v>2</v></c></row>
               <row r="3"><c r="A3"><v>3</v></c></row>
               <row r="4"><c r="A4"><f>SUM(A1:A3)</f><v>6</v></c></row>"#,
        );
        let mut doc = open(&xlsx);
        doc.insert_rows(0, 1, 1).unwrap();
        assert_eq!(
            doc.sheets()[0].get(4, 0).and_then(|c| c.formula.clone()),
            Some("SUM(A1:A4)".to_string())
        );
        // The new row is blank, so the total is unchanged until it is filled.
        assert_eq!(doc.sheets()[0].display(4, 0), "6");
        doc.set_cell_input(0, 1, 0, "10").unwrap();
        assert_eq!(doc.sheets()[0].display(4, 0), "16", "and it recalculates");
    }

    #[test]
    fn deleting_a_referenced_row_leaves_a_visible_ref_error() {
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>10</v></c></row>
               <row r="2"><c r="A2"><f>A1*2</f><v>20</v></c></row>"#,
        );
        let mut doc = open(&xlsx);
        doc.delete_rows(0, 0, 1).unwrap();
        assert_eq!(
            doc.sheets()[0].get(0, 0).and_then(|c| c.formula.clone()),
            Some("#REF!*2".to_string())
        );
        assert_eq!(
            doc.sheets()[0].display(0, 0),
            "#REF!",
            "and it must say so rather than showing a stale number"
        );
    }

    // --- merges and sizes ----------------------------------------------------

    #[test]
    fn merges_move_and_stretch_with_the_grid() {
        let mut doc = open(&column(&["1", "2", "3", "4"]));
        doc.merge_cells(0, 2, 0, 3, 1).unwrap();

        doc.insert_rows(0, 0, 1).unwrap();
        assert_eq!(doc.sheets()[0].merges, vec![(3, 0, 4, 1)], "moved down one");

        // An insert inside the merge stretches it instead.
        doc.insert_rows(0, 4, 1).unwrap();
        assert_eq!(doc.sheets()[0].merges, vec![(3, 0, 5, 1)]);
    }

    #[test]
    fn a_merge_inside_a_deleted_block_is_removed() {
        let mut doc = open(&column(&["1", "2", "3", "4"]));
        doc.merge_cells(0, 1, 0, 2, 1).unwrap();
        doc.delete_rows(0, 1, 2).unwrap();
        assert!(doc.sheets()[0].merges.is_empty());
    }

    #[test]
    fn a_merge_that_collapses_to_one_cell_is_dropped() {
        // Two rows merged, one deleted: what is left is a single cell, and a
        // one-cell merge is not a merge.
        let mut doc = open(&column(&["1", "2", "3"]));
        doc.merge_cells(0, 0, 0, 1, 0).unwrap();
        doc.delete_rows(0, 1, 1).unwrap();
        assert!(doc.sheets()[0].merges.is_empty());
    }

    #[test]
    fn row_heights_move_with_their_rows() {
        let mut doc = open(&column(&["1", "2", "3"]));
        doc.set_row_height(0, 2, 40.0);
        doc.insert_rows(0, 0, 1).unwrap();
        assert_eq!(doc.sheets()[0].row_heights.get(&3).copied(), Some(40.0));
        assert_eq!(doc.sheets()[0].row_heights.get(&2), None);
    }

    #[test]
    fn a_deleted_rows_height_goes_with_it() {
        let mut doc = open(&column(&["1", "2", "3"]));
        doc.set_row_height(0, 1, 40.0);
        doc.delete_rows(0, 1, 1).unwrap();
        assert!(doc.sheets()[0].row_heights.is_empty());
    }

    // --- undo and guards -----------------------------------------------------

    #[test]
    fn a_restructure_is_a_single_undo_step() {
        let mut doc = open(&column(&["1", "2", "3"]));
        doc.insert_rows(0, 1, 1).unwrap();
        assert_eq!(doc.sheets()[0].display(2, 0), "2");

        assert!(doc.undo());
        assert_eq!(doc.sheets()[0].display(1, 0), "2", "one press puts it back");
        assert!(!doc.can_undo(), "and it was one step");
    }

    #[test]
    fn a_bad_sheet_or_position_is_refused_without_changing_anything() {
        let mut doc = open(&column(&["1"]));
        assert!(doc.insert_rows(9, 0, 1).is_err(), "no such sheet");
        assert!(doc.insert_rows(0, MAX_ROWS, 1).is_err(), "off the grid");
        assert!(
            doc.insert_rows(0, 0, 0).is_ok(),
            "inserting nothing is fine"
        );
        assert!(!doc.can_undo(), "and none of that was an edit");
        assert_eq!(doc.sheets()[0].display(0, 0), "1");
    }

    #[test]
    fn rows_pushed_off_the_bottom_of_the_grid_are_dropped_not_wrapped() {
        // The alternative is a cell reappearing at row 1, which would be data
        // corruption that looks like a feature.
        let rows = format!(
            r#"<row r="{}"><c r="A{}"><v>9</v></c></row>"#,
            MAX_ROWS, MAX_ROWS
        );
        let mut doc = open(&make_xlsx(&rows));
        assert_eq!(doc.sheets()[0].display(MAX_ROWS - 1, 0), "9");
        doc.insert_rows(0, 0, 1).unwrap();
        assert_eq!(doc.sheets()[0].display(0, 0), "", "nothing wrapped around");
        assert_eq!(doc.sheets()[0].cells.len(), 0, "it is simply gone");
    }
}

#[cfg(test)]
mod duplicate_tests {
    use super::tests::{open, two_columns};
    use crate::SheetDocument;

    #[test]
    fn duplicates_are_removed_keeping_the_first_of_each() {
        let mut doc = open(&two_columns(&[
            ("North", "1"),
            ("South", "2"),
            ("North", "3"),
            ("East", "4"),
            ("South", "5"),
        ]));
        let removed = doc.remove_duplicates(0, 0, 4, &[0], false).unwrap();
        assert_eq!(removed, 2);
        let s = &doc.sheets()[0];
        assert_eq!(s.display(0, 0), "North");
        assert_eq!(s.display(0, 1), "1", "the first of each is what survives");
        assert_eq!(s.display(1, 0), "South");
        assert_eq!(s.display(1, 1), "2");
        assert_eq!(s.display(2, 0), "East");
        assert_eq!(s.display(3, 0), "", "and the sheet shrank");
    }

    #[test]
    fn a_header_row_is_never_treated_as_data() {
        let mut doc = open(&two_columns(&[
            ("Region", "Units"),
            ("North", "1"),
            ("North", "2"),
        ]));
        let removed = doc.remove_duplicates(0, 0, 2, &[0], true).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(doc.sheets()[0].display(0, 0), "Region");
        assert_eq!(doc.sheets()[0].display(1, 0), "North");
        assert_eq!(doc.sheets()[0].display(2, 0), "");
    }

    #[test]
    fn every_key_column_has_to_match_for_a_row_to_count_as_a_duplicate() {
        let mut doc = open(&two_columns(&[
            ("North", "1"),
            ("North", "2"),
            ("North", "1"),
        ]));
        let removed = doc.remove_duplicates(0, 0, 2, &[0, 1], false).unwrap();
        assert_eq!(removed, 1, "only the exact repeat goes");
        assert_eq!(doc.sheets()[0].display(1, 1), "2");
    }

    #[test]
    fn removing_duplicates_is_one_undo_step() {
        let mut doc = open(&two_columns(&[("a", "1"), ("a", "2"), ("a", "3")]));
        doc.remove_duplicates(0, 0, 2, &[0], false).unwrap();
        assert_eq!(doc.sheets()[0].display(1, 0), "");

        assert!(doc.undo());
        assert_eq!(doc.sheets()[0].display(2, 0), "a", "all of it comes back");
        assert!(!doc.can_undo());
    }

    #[test]
    fn nothing_to_remove_is_not_an_edit() {
        let mut doc = open(&two_columns(&[("a", "1"), ("b", "2")]));
        assert_eq!(doc.remove_duplicates(0, 0, 1, &[0], false).unwrap(), 0);
        assert!(!doc.can_undo(), "and leaves no empty undo step");
    }

    #[test]
    fn a_missing_sheet_or_no_key_column_is_refused() {
        let mut doc: SheetDocument = open(&two_columns(&[("a", "1")]));
        assert!(doc.remove_duplicates(9, 0, 0, &[0], false).is_err());
        assert!(doc.remove_duplicates(0, 0, 0, &[], false).is_err());
    }
}
