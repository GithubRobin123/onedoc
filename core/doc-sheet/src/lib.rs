//! Spreadsheets: XLSX reading, a sparse cell store, and safe cell editing.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.6.
//!
//! ## Scope
//!
//! There **is** a formula engine — see [`formula`]. It implements the core of
//! what §12.6 calls for: *"not all 500+ Excel functions [but] the ~150 that
//! cover 99% of real spreadsheets"*. Formulas are parsed, evaluated in
//! dependency order, and recalculated whenever a cell changes, with circular
//! references reported as `#REF!` rather than hanging.
//!
//! What is **not** here: cross-sheet references, array formulas with spill
//! ranges, and the long tail of specialist functions. A formula we cannot
//! parse keeps the value Excel cached in the file and is marked stale, so the
//! user sees the last known-good number rather than a confidently wrong one.
//!
//! ## The data structure matters
//!
//! §12.6: *"A '1 million row' sheet is typically 99% empty. Never allocate a
//! dense grid."* Cells live in a `BTreeMap` keyed by `(row, col)`, so memory
//! tracks the populated cell count, and iteration is in natural row-major
//! order for free.
//!
//! ## Editing safety
//!
//! Edited cells are written as **inline strings** or numbers, so
//! `xl/sharedStrings.xml` is never mutated — mutating a shared string would
//! change every other cell referencing it. Every part we do not model is
//! copied through byte for byte via the §15.3 provenance machinery.

pub mod autofill;

#[cfg(test)]
mod formatting_tests;
pub mod formula;
pub mod ops;
pub mod structure;
pub mod styles;

use std::collections::BTreeMap;

use doc_io::{escape, Event, Limits, XmlReader, ZipArchive, ZipWriter};
use doc_model::{
    CellError, CellRange, CellRef, CellValue, DocError, DocResult, EditScope, Fidelity, Provenance,
    SaveDecision, UnknownPart, UnknownReason,
};
use styles::{CellStyle, StyleTable};

const WORKBOOK_PART: &str = "xl/workbook.xml";
const SHARED_STRINGS_PART: &str = "xl/sharedStrings.xml";
const STYLES_PART: &str = "xl/styles.xml";

/// One cell as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub value: CellValue,
    /// The formula text without its leading `=`, when the cell has one.
    pub formula: Option<String>,
    /// True when this cell's displayed value came from the file's cache and
    /// may now be stale because a dependency was edited.
    pub stale: bool,
    /// Index into the workbook's style table (`s="N"` on the cell).
    pub style: u32,
}

/// One worksheet.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub name: String,
    /// ZIP part path, e.g. `xl/worksheets/sheet1.xml`.
    pub part: String,
    /// Populated cells only.
    pub cells: BTreeMap<(u32, u32), Cell>,
    /// Merged regions, as `(top, left, bottom, right)` inclusive.
    pub merges: Vec<(u32, u32, u32, u32)>,
    /// Column widths in Excel's character units, for columns that set one.
    pub col_widths: BTreeMap<u32, f64>,
    /// Row heights in points, for rows that set one.
    pub row_heights: BTreeMap<u32, f64>,
}

impl Sheet {
    pub fn get(&self, row: u32, col: u32) -> Option<&Cell> {
        self.cells.get(&(row, col))
    }

    /// Populated extent, or `None` for an empty sheet.
    pub fn used_range(&self) -> Option<CellRange> {
        let mut it = self.cells.keys();
        let first = it.next()?;
        let (mut min_r, mut min_c, mut max_r, mut max_c) = (first.0, first.1, first.0, first.1);
        for &(r, c) in self.cells.keys() {
            min_r = min_r.min(r);
            max_r = max_r.max(r);
            min_c = min_c.min(c);
            max_c = max_c.max(c);
        }
        Some(CellRange {
            start: CellRef {
                row: min_r,
                col: min_c,
            },
            end: CellRef {
                row: max_r,
                col: max_c,
            },
        })
    }

    /// Formatted text for display.
    pub fn display(&self, row: u32, col: u32) -> String {
        match self.get(row, col).map(|c| &c.value) {
            None | Some(CellValue::Empty) => String::new(),
            Some(CellValue::Text(s)) => s.clone(),
            Some(CellValue::Bool(b)) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            Some(CellValue::Error(e)) => e.as_str().to_string(),
            Some(CellValue::Number(n)) | Some(CellValue::DateTime(n)) => format_number(*n),
        }
    }
}

/// Render a number the way a spreadsheet does: no trailing `.0`, and no
/// exponent for ordinary magnitudes.
pub(crate) fn format_number(n: f64) -> String {
    if !n.is_finite() {
        return "#NUM!".to_string();
    }
    if n == n.trunc() && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let s = format!("{n}");
    s
}

/// Convert `A1` / `BC12` to zero-based `(row, col)`.
pub fn parse_ref(s: &str) -> Option<(u32, u32)> {
    let mut col: u32 = 0;
    let mut seen_letter = false;
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        let c = bytes[i].to_ascii_uppercase() - b'A' + 1;
        col = col.checked_mul(26)?.checked_add(c as u32)?;
        seen_letter = true;
        i += 1;
    }
    if !seen_letter || i >= bytes.len() {
        return None;
    }
    let row: u32 = s[i..].parse().ok()?;
    if row == 0 {
        return None;
    }
    Some((row - 1, col - 1))
}

/// Convert zero-based `(row, col)` back to `A1` notation.
pub fn format_ref(row: u32, col: u32) -> String {
    let mut name = String::new();
    let mut n = col as i64;
    loop {
        name.insert(0, (b'A' + (n % 26) as u8) as char);
        n = n / 26 - 1;
        if n < 0 {
            break;
        }
    }
    format!("{name}{}", row + 1)
}

/// An XLSX workbook opened for reading and cell editing.
/// Everything an edit can change, kept together so undo is one clone.
///
/// The original bytes and the provenance record are deliberately *not* in
/// here: neither is ever mutated, and the original can be tens of megabytes,
/// which would make every keystroke cost a full copy of the file.
#[derive(Debug, Clone)]
pub(crate) struct EditState {
    pub(crate) sheets: Vec<Sheet>,
    /// (sheet index, row, col) -> new value.
    pub(crate) edits: BTreeMap<(usize, u32, u32), CellValue>,
    /// True when an edit may have invalidated cached formula results.
    formulas_stale: bool,
    /// (sheet, row, col) -> formula text the user entered.
    formula_edits: BTreeMap<(usize, u32, u32), String>,
    /// The workbook style table, preserved and extended (see [`styles`]).
    styles: StyleTable,
}

/// How many undo steps to keep. Matches the Word side.
const UNDO_DEPTH: usize = 200;

pub struct SheetDocument {
    original: Vec<u8>,
    provenance: Provenance,
    pub(crate) state: EditState,
    undo: Vec<EditState>,
    redo: Vec<EditState>,
    /// Depth of the current grouped edit; see [`SheetDocument::grouped`].
    group_depth: usize,
}

impl SheetDocument {
    pub fn open(bytes: &[u8], limits: Limits) -> DocResult<Self> {
        let archive = ZipArchive::open(bytes, limits).map_err(|e| DocError::Damaged {
            detail: e.to_string(),
        })?;

        let workbook = archive.read(WORKBOOK_PART).map_err(|e| DocError::Damaged {
            detail: format!("this XLSX has no readable {WORKBOOK_PART}: {e}"),
        })?;
        let workbook_xml = String::from_utf8_lossy(&workbook).into_owned();

        let rels = archive
            .read("xl/_rels/workbook.xml.rels")
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let rel_targets = parse_rels(&rels);

        let shared = archive
            .read(SHARED_STRINGS_PART)
            .ok()
            .map(|b| parse_shared_strings(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();

        // The style table is now modelled rather than copied blind, so cell
        // formatting can be read and written (section 12.6).
        let style_table = archive
            .read(STYLES_PART)
            .ok()
            .map(|b| StyleTable::parse(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();

        let mut sheets = Vec::new();
        for (name, rid) in parse_workbook_sheets(&workbook_xml) {
            // Resolve the relationship, falling back to the conventional path
            // so a workbook with odd rels still opens (§16.1 rule 7).
            let part = rel_targets
                .get(&rid)
                .map(|t| normalise_part(t))
                .unwrap_or_else(|| format!("xl/worksheets/{}.xml", sheet_file_guess(&sheets)));

            let cells = match archive.read(&part) {
                Ok(raw) => parse_sheet(&String::from_utf8_lossy(&raw), &shared),
                // A sheet we cannot read is shown as empty rather than
                // failing the whole workbook.
                Err(_) => BTreeMap::new(),
            };
            let raw_xml = archive
                .read(&part)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            sheets.push(Sheet {
                name,
                part,
                cells,
                merges: parse_merges(&raw_xml),
                col_widths: parse_col_widths(&raw_xml),
                row_heights: parse_row_heights(&raw_xml),
            });
        }

        if sheets.is_empty() {
            return Err(DocError::Damaged {
                detail: "this workbook declares no worksheets".into(),
            });
        }

        let mut modelled: Vec<&str> = sheets.iter().map(|s| s.part.as_str()).collect();
        modelled.push(STYLES_PART);
        let mut provenance = Provenance {
            original_len: bytes.len() as u64,
            unknown: Vec::new(),
            known_producer: false,
        };
        for entry in archive.entries() {
            if !modelled.contains(&entry.name.as_str()) {
                provenance.record(UnknownPart {
                    path: entry.name.clone(),
                    span: None,
                    reason: if entry.name.ends_with("vbaProject.bin") {
                        UnknownReason::IntentionallyIgnored
                    } else {
                        UnknownReason::NotImplemented
                    },
                });
            }
        }

        let mut doc = Self {
            original: bytes.to_vec(),
            provenance,
            state: EditState {
                sheets,
                edits: BTreeMap::new(),
                formulas_stale: false,
                formula_edits: BTreeMap::new(),
                styles: style_table,
            },
            undo: Vec::new(),
            redo: Vec::new(),
            group_depth: 0,
        };

        // Evaluate every formula up front so the grid shows live values from
        // the moment it opens, not the file's cached ones.
        for i in 0..doc.state.sheets.len() {
            doc.recalculate(i);
        }
        Ok(doc)
    }

    pub fn sheets(&self) -> &[Sheet] {
        &self.state.sheets
    }

    pub fn sheet(&self, index: usize) -> Option<&Sheet> {
        self.state.sheets.get(index)
    }

    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    pub fn fidelity(&self) -> Fidelity {
        self.provenance.fidelity()
    }

    // --- undo ---------------------------------------------------------------

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Take a restore point, unless a grouped edit already took one.
    ///
    /// Every mutating method calls this *after* its validation, so a call that
    /// is going to fail does not leave an undo step that restores nothing —
    /// pressing undo and watching the sheet not change is worse than having
    /// no undo at all.
    fn checkpoint(&mut self) {
        if self.group_depth > 0 {
            return;
        }
        self.undo.push(self.state.clone());
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Run `f` as a single undoable step.
    ///
    /// Autofill and sort write hundreds of cells through the ordinary setters;
    /// without this, undoing a fill would take one press per cell. Nesting is
    /// counted, so a grouped operation calling another still yields one step.
    pub fn grouped<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        if self.group_depth == 0 {
            self.undo.push(self.state.clone());
            if self.undo.len() > UNDO_DEPTH {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.group_depth += 1;
        let out = f(self);
        self.group_depth -= 1;
        out
    }

    /// Step back one edit. False when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.state, prev);
        self.redo.push(current);
        true
    }

    /// Step forward again. False when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.state, next);
        self.undo.push(current);
        true
    }

    pub fn is_dirty(&self) -> bool {
        !self.state.edits.is_empty()
    }

    /// True when an edit may have left cached formula values stale.
    ///
    /// There is no recalculation engine (§12.6), so this is surfaced to the
    /// user rather than papered over.
    pub fn formulas_may_be_stale(&self) -> bool {
        self.state.formulas_stale
    }

    /// The warning to show before saving, if any.
    /// Formulas we understand now recalculate live, so they need no warning.
    /// This reports only the ones we could *not* parse — cross-sheet
    /// references and array formulas — whose displayed value is still the one
    /// cached in the file.
    pub fn edit_warning(&self) -> Option<String> {
        let unparsed: usize = self
            .state
            .sheets
            .iter()
            .map(|s| {
                s.cells
                    .values()
                    .filter(|c| c.formula.is_some() && c.stale)
                    .count()
            })
            .sum();
        if unparsed == 0 {
            return None;
        }
        Some(format!(
            "{unparsed} formula{} use{} features this version does not \
             evaluate (cross-sheet references or array formulas). {} showing \
             the value saved in the file; Excel recalculates on open.",
            if unparsed == 1 { "" } else { "s" },
            if unparsed == 1 { "s" } else { "" },
            if unparsed == 1 { "It is" } else { "They are" },
        ))
    }

    /// Set a cell from text the user typed, the way a spreadsheet does.
    ///
    /// A leading `=` makes it a formula: it is parsed, stored, and the whole
    /// sheet is recalculated in dependency order so every dependent cell
    /// updates immediately. Anything else becomes a literal.
    ///
    /// A formula we cannot parse (cross-sheet reference, array syntax) is
    /// still *stored* — losing what the user typed would be worse — but it
    /// evaluates to `#NAME?` rather than pretending to have a value.
    pub fn set_cell_input(
        &mut self,
        sheet: usize,
        row: u32,
        col: u32,
        input: &str,
    ) -> DocResult<()> {
        let trimmed = input.trim();
        if let Some(body) = trimmed.strip_prefix('=') {
            // Validate before touching anything, so the checkpoint below is
            // only taken for an edit that is actually going to happen — and
            // so no mutable borrow is alive when it is taken.
            let sheet_count = self.state.sheets.len();
            if sheet >= sheet_count {
                return Err(DocError::Unsupported {
                    what: format!("sheet {sheet} of {sheet_count}"),
                });
            }
            if row >= 1_048_576 || col >= 16_384 {
                return Err(DocError::Unsupported {
                    what: format!("cell {} is outside Excel's grid", format_ref(row, col)),
                });
            }
            self.checkpoint();

            let s = self
                .state
                .sheets
                .get_mut(sheet)
                .ok_or(DocError::Unsupported {
                    what: format!("sheet {sheet} of {sheet_count}"),
                })?;
            let keep_style = s.get(row, col).map(|c| c.style).unwrap_or(0);
            s.cells.insert(
                (row, col),
                Cell {
                    // Replaced by recalculation below.
                    value: CellValue::Empty,
                    formula: Some(body.to_string()),
                    stale: false,
                    style: keep_style,
                },
            );
            self.state.edits.insert((sheet, row, col), CellValue::Empty);
            self.state
                .formula_edits
                .insert((sheet, row, col), body.to_string());
            self.recalculate(sheet);
            return Ok(());
        }

        self.set_cell(sheet, row, col, Self::parse_input(input))
    }

    /// Recalculate every formula on a sheet, in dependency order.
    ///
    /// This is what makes the grid behave like a spreadsheet rather than a
    /// table of frozen numbers: editing one cell updates everything that
    /// depends on it, transitively.
    pub fn recalculate(&mut self, sheet: usize) {
        let Some(s) = self.state.sheets.get(sheet) else {
            return;
        };

        let mut wb = formula::Workbook::new();
        let mut unparseable: Vec<(u32, u32)> = Vec::new();

        for (&(r, c), cell) in &s.cells {
            match &cell.formula {
                Some(src) => match formula::parse(src) {
                    Some(expr) => {
                        wb.formulas.insert((r, c), expr);
                    }
                    // Keep the cached value for formulas we do not model,
                    // rather than blanking a cell the file had a value for.
                    None => unparseable.push((r, c)),
                },
                None => {
                    wb.literals.insert((r, c), cell.value.clone());
                }
            }
        }
        // Unparseable formulas act as literals holding their cached value, so
        // dependents at least see the number Excel last computed.
        for &(r, c) in &unparseable {
            if let Some(cell) = s.cells.get(&(r, c)) {
                wb.literals.insert((r, c), cell.value.clone());
            }
        }

        wb.recalculate();

        let computed: Vec<((u32, u32), CellValue)> =
            wb.computed.iter().map(|(&k, v)| (k, v.clone())).collect();

        let Some(s) = self.state.sheets.get_mut(sheet) else {
            return;
        };
        for ((r, c), v) in computed {
            if let Some(cell) = s.cells.get_mut(&(r, c)) {
                cell.value = v;
                cell.stale = false;
            }
        }
        // Anything we could not parse still shows its cached value, and is
        // marked so the UI can say so rather than implying it is live.
        for (r, c) in unparseable {
            if let Some(cell) = s.cells.get_mut(&(r, c)) {
                cell.stale = true;
            }
        }
    }

    /// Set a cell's value.
    pub fn set_cell(
        &mut self,
        sheet: usize,
        row: u32,
        col: u32,
        value: CellValue,
    ) -> DocResult<()> {
        // Read the count before taking the mutable borrow: the error message
        // needs it and the borrow checker will not allow both at once.
        let sheet_count = self.state.sheets.len();
        if sheet >= sheet_count {
            return Err(DocError::Unsupported {
                what: format!("sheet {sheet} of {sheet_count}"),
            });
        }
        // Excel's own limits. Beyond these a file will not open at all.
        if row >= 1_048_576 || col >= 16_384 {
            return Err(DocError::Unsupported {
                what: format!("cell {} is outside Excel's grid", format_ref(row, col)),
            });
        }
        self.checkpoint();

        let s = self
            .state
            .sheets
            .get_mut(sheet)
            .ok_or(DocError::Unsupported {
                what: format!("sheet {sheet} of {sheet_count}"),
            })?;

        let existing_style = s.get(row, col).map(|c| c.style).unwrap_or(0);

        let had_formula = s
            .get(row, col)
            .map(|c| c.formula.is_some())
            .unwrap_or(false);
        let any_formula = s.cells.values().any(|c| c.formula.is_some());

        s.cells.insert(
            (row, col),
            Cell {
                value: value.clone(),
                // Overwriting a formula cell with a literal removes the
                // formula; that is what the user asked for.
                formula: None,
                stale: false,
                // Formatting belongs to the cell, not its contents, so it
                // survives a value change — as it does in Excel.
                style: existing_style,
            },
        );
        if had_formula || any_formula {
            self.state.formulas_stale = true;
        }

        self.state.edits.insert((sheet, row, col), value);
        self.state.formula_edits.remove(&(sheet, row, col));
        // Editing a literal changes every formula that reads it, so the whole
        // dependency graph is re-evaluated. This is what makes the grid feel
        // live rather than frozen.
        self.recalculate(sheet);
        Ok(())
    }

    /// Parse user input the way a spreadsheet does: numbers become numbers,
    /// `TRUE`/`FALSE` become booleans, everything else is text.
    pub fn parse_input(input: &str) -> CellValue {
        let t = input.trim();
        if t.is_empty() {
            return CellValue::Empty;
        }
        match t.to_ascii_uppercase().as_str() {
            "TRUE" => return CellValue::Bool(true),
            "FALSE" => return CellValue::Bool(false),
            _ => {}
        }
        // Accept thousands separators, which people type constantly.
        let cleaned = t.replace(',', "");
        if let Ok(n) = cleaned.parse::<f64>() {
            if n.is_finite() {
                return CellValue::Number(n);
            }
        }
        CellValue::Text(input.to_string())
    }

    // --- formatting --------------------------------------------------------

    /// The formatting a cell displays with.
    pub fn style_of(&self, sheet: usize, row: u32, col: u32) -> CellStyle {
        let idx = self
            .state
            .sheets
            .get(sheet)
            .and_then(|s| s.get(row, col))
            .map(|c| c.style)
            .unwrap_or(0);
        self.state.styles.style_at(idx as usize)
    }

    /// Apply formatting to a cell, creating the style entry if needed.
    ///
    /// Works on an empty cell too, so a blank cell can be coloured the way
    /// Excel allows.
    pub fn set_style(
        &mut self,
        sheet: usize,
        row: u32,
        col: u32,
        style: &CellStyle,
    ) -> DocResult<()> {
        if row >= 1_048_576 || col >= 16_384 {
            return Err(DocError::Unsupported {
                what: format!("cell {} is outside Excel's grid", format_ref(row, col)),
            });
        }
        if sheet >= self.state.sheets.len() {
            return Err(DocError::Unsupported {
                what: format!("sheet {sheet} of {}", self.state.sheets.len()),
            });
        }
        self.checkpoint();

        let idx = self.state.styles.intern(style);
        let sheet_count = self.state.sheets.len();
        let s = self
            .state
            .sheets
            .get_mut(sheet)
            .ok_or(DocError::Unsupported {
                what: format!("sheet {sheet} of {sheet_count}"),
            })?;
        s.cells
            .entry((row, col))
            .or_insert_with(|| Cell {
                value: CellValue::Empty,
                formula: None,
                stale: false,
                style: 0,
            })
            .style = idx;
        self.state.edits.insert((sheet, row, col), CellValue::Empty);
        Ok(())
    }

    // --- merges ------------------------------------------------------------

    /// Merge a rectangular region into one cell.
    ///
    /// Excel keeps only the top-left value, so the rest are cleared —
    /// otherwise the file would carry data that is not visible anywhere.
    pub fn merge_cells(
        &mut self,
        sheet: usize,
        top: u32,
        left: u32,
        bottom: u32,
        right: u32,
    ) -> DocResult<()> {
        if top > bottom || left > right {
            return Err(DocError::Unsupported {
                what: "merge region is inverted".into(),
            });
        }
        let sheet_count = self.state.sheets.len();
        if sheet >= sheet_count {
            return Err(DocError::Unsupported {
                what: format!("sheet {sheet} of {sheet_count}"),
            });
        }
        self.checkpoint();

        let s = self
            .state
            .sheets
            .get_mut(sheet)
            .ok_or(DocError::Unsupported {
                what: format!("sheet {sheet} of {sheet_count}"),
            })?;

        // Drop any overlapping region, so merges cannot nest.
        s.merges
            .retain(|&(t, l, b, r)| !(t <= bottom && b >= top && l <= right && r >= left));

        for r in top..=bottom {
            for c in left..=right {
                if (r, c) == (top, left) {
                    continue;
                }
                if let Some(cell) = s.cells.get_mut(&(r, c)) {
                    cell.value = CellValue::Empty;
                    cell.formula = None;
                }
            }
        }
        s.merges.push((top, left, bottom, right));
        self.state
            .edits
            .insert((sheet, top, left), CellValue::Empty);
        self.recalculate(sheet);
        Ok(())
    }

    /// Remove any merge covering a cell. Returns true if one was removed.
    pub fn unmerge_at(&mut self, sheet: usize, row: u32, col: u32) -> bool {
        // Nothing to undo unless a merge is actually removed, so look first.
        let covered = self.state.sheets.get(sheet).is_some_and(|s| {
            s.merges
                .iter()
                .any(|&(t, l, b, r)| row >= t && row <= b && col >= l && col <= r)
        });
        if !covered {
            return false;
        }
        self.checkpoint();

        let Some(s) = self.state.sheets.get_mut(sheet) else {
            return false;
        };
        let before = s.merges.len();
        s.merges
            .retain(|&(t, l, b, r)| !(row >= t && row <= b && col >= l && col <= r));
        let removed = s.merges.len() != before;
        if removed {
            self.state.edits.insert((sheet, row, col), CellValue::Empty);
        }
        removed
    }

    /// The merge region covering a cell, if any.
    pub fn merge_at(&self, sheet: usize, row: u32, col: u32) -> Option<(u32, u32, u32, u32)> {
        self.state
            .sheets
            .get(sheet)?
            .merges
            .iter()
            .copied()
            .find(|&(t, l, b, r)| row >= t && row <= b && col >= l && col <= r)
    }

    /// Set a column width in Excel's character units.
    pub fn set_col_width(&mut self, sheet: usize, col: u32, width: f64) {
        if sheet >= self.state.sheets.len() {
            return;
        }
        self.checkpoint();
        if let Some(s) = self.state.sheets.get_mut(sheet) {
            s.col_widths.insert(col, width.clamp(0.0, 255.0));
            self.state.edits.insert((sheet, 0, col), CellValue::Empty);
        }
    }

    /// Set a row height in points. Excel's own limit is 409.5.
    pub fn set_row_height(&mut self, sheet: usize, row: u32, height: f64) {
        if sheet >= self.state.sheets.len() {
            return;
        }
        self.checkpoint();
        if let Some(s) = self.state.sheets.get_mut(sheet) {
            s.row_heights.insert(row, height.clamp(0.0, 409.5));
            self.state.edits.insert((sheet, row, 0), CellValue::Empty);
        }
    }

    pub fn save_decision(&self) -> SaveDecision {
        let scope = if self.state.edits.is_empty() {
            EditScope::default()
        } else {
            let touched: Vec<&str> = self
                .state
                .edits
                .keys()
                .filter_map(|(s, _, _)| self.state.sheets.get(*s).map(|sh| sh.part.as_str()))
                .collect();
            EditScope::touching(&touched)
        };
        self.provenance.decide_save(&scope)
    }

    /// Serialise to a new XLSX, copying every unmodelled part verbatim.
    pub fn to_bytes(&self, limits: Limits) -> DocResult<Vec<u8>> {
        if let SaveDecision::Refuse { reason } = self.save_decision() {
            return Err(DocError::UnsafeSave { reason });
        }

        let archive = ZipArchive::open(&self.original, limits).map_err(|e| DocError::Damaged {
            detail: e.to_string(),
        })?;

        let mut writer = ZipWriter::new();
        for (i, entry) in archive.entries().iter().enumerate() {
            if entry.name == STYLES_PART {
                writer.add(&entry.name, self.state.styles.to_xml().as_bytes());
                continue;
            }
            if let Some(sheet) = self.state.sheets.iter().find(|s| s.part == entry.name) {
                let raw = archive.read_at(i).map_err(|e| DocError::UnsafeSave {
                    reason: format!("cannot read sheet '{}': {e}", entry.name),
                })?;
                let xml = String::from_utf8_lossy(&raw).into_owned();
                writer.add(&entry.name, rewrite_sheet(&xml, sheet).as_bytes());
                continue;
            }
            let data = archive.read_at(i).map_err(|e| DocError::UnsafeSave {
                reason: format!("cannot reproduce part '{}': {e}", entry.name),
            })?;
            writer.add(&entry.name, &data);
        }
        if !archive.contains(STYLES_PART) {
            // The workbook had no styles part. Formatting needs one, so add it.
            writer.add(STYLES_PART, self.state.styles.to_xml().as_bytes());
        }
        Ok(writer.finish())
    }
}

impl std::fmt::Debug for SheetDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SheetDocument")
            .field("sheets", &self.state.sheets.len())
            .field(
                "cells",
                &self
                    .state
                    .sheets
                    .iter()
                    .map(|s| s.cells.len())
                    .sum::<usize>(),
            )
            .field("fidelity", &self.fidelity())
            .field("dirty", &self.is_dirty())
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

fn normalise_part(target: &str) -> String {
    let t = target.trim_start_matches('/');
    if t.starts_with("xl/") {
        t.to_string()
    } else {
        format!("xl/{t}")
    }
}

fn sheet_file_guess(existing: &[Sheet]) -> String {
    format!("sheet{}", existing.len() + 1)
}

/// `rId` -> target from `xl/_rels/workbook.xml.rels`.
fn parse_rels(xml: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut reader = XmlReader::new(xml);
    while let Some(Ok(ev)) = reader.next_event() {
        if let Event::Start { name, attrs, .. } = ev {
            if name.ends_with("Relationship") {
                let id = attrs
                    .iter()
                    .find(|(k, _)| k == "Id")
                    .map(|(_, v)| v.clone());
                let target = attrs
                    .iter()
                    .find(|(k, _)| k == "Target")
                    .map(|(_, v)| v.clone());
                if let (Some(id), Some(target)) = (id, target) {
                    out.insert(id, target);
                }
            }
        }
    }
    out
}

/// `(name, rId)` for each `<sheet>` in the workbook.
fn parse_workbook_sheets(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut reader = XmlReader::new(xml);
    while let Some(Ok(ev)) = reader.next_event() {
        if let Event::Start { name, attrs, .. } = ev {
            if name == "sheet" || name.ends_with(":sheet") {
                let n = attrs
                    .iter()
                    .find(|(k, _)| k == "name")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_else(|| format!("Sheet{}", out.len() + 1));
                let rid = attrs
                    .iter()
                    .find(|(k, _)| k.ends_with("id") || k.ends_with("Id"))
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                out.push((n, rid));
            }
        }
    }
    out
}

/// `xl/sharedStrings.xml` into an indexable table.
///
/// A `<si>` may contain several `<t>` runs (rich text); they concatenate.
fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut reader = XmlReader::new(xml);
    let mut in_si = false;
    let mut in_t = false;
    let mut current = String::new();

    while let Some(Ok(ev)) = reader.next_event() {
        match ev {
            Event::Start {
                name, self_closing, ..
            } => match name.as_str() {
                "si" => {
                    in_si = true;
                    current.clear();
                }
                "t" if !self_closing => in_t = true,
                _ => {}
            },
            Event::End { name } => match name.as_str() {
                "si" => {
                    in_si = false;
                    out.push(std::mem::take(&mut current));
                }
                "t" => in_t = false,
                _ => {}
            },
            Event::Text(t) if in_si && in_t => current.push_str(&t),
            _ => {}
        }
    }
    out
}

/// One worksheet's cells.
fn parse_sheet(xml: &str, shared: &[String]) -> BTreeMap<(u32, u32), Cell> {
    let mut cells = BTreeMap::new();
    let mut reader = XmlReader::new(xml);

    let mut cell_ref: Option<(u32, u32)> = None;
    let mut cell_type = String::new();
    let mut cell_style: u32 = 0;
    let mut in_v = false;
    let mut in_t = false;
    let mut in_f = false;
    let mut value_text = String::new();
    let mut formula_text = String::new();
    let mut inline_text = String::new();

    while let Some(Ok(ev)) = reader.next_event() {
        match ev {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match name.as_str() {
                "c" => {
                    cell_ref = attrs
                        .iter()
                        .find(|(k, _)| k == "r")
                        .and_then(|(_, v)| parse_ref(v));
                    cell_type = attrs
                        .iter()
                        .find(|(k, _)| k == "t")
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default();
                    cell_style = attrs
                        .iter()
                        .find(|(k, _)| k == "s")
                        .and_then(|(_, v)| v.parse().ok())
                        .unwrap_or(0);
                    value_text.clear();
                    formula_text.clear();
                    inline_text.clear();

                    // `<c r="A1" s="3"/>` is a styled but empty cell, and is
                    // exactly how a coloured blank cell is stored. There is no
                    // matching End event for a self-closing element, so it has
                    // to be recorded here or the formatting is lost on reload.
                    if self_closing {
                        if let Some((r, col)) = cell_ref.take() {
                            if cell_style != 0 {
                                cells.insert(
                                    (r, col),
                                    Cell {
                                        value: CellValue::Empty,
                                        formula: None,
                                        stale: false,
                                        style: cell_style,
                                    },
                                );
                            }
                        }
                    }
                }
                "v" if !self_closing => in_v = true,
                "f" if !self_closing => in_f = true,
                "t" if !self_closing => in_t = true,
                _ => {}
            },
            Event::End { name } => match name.as_str() {
                "v" => in_v = false,
                "f" => in_f = false,
                "t" => in_t = false,
                "c" => {
                    if let Some((r, col)) = cell_ref.take() {
                        let value = decode_cell(&cell_type, &value_text, &inline_text, shared);
                        let formula = if formula_text.is_empty() {
                            None
                        } else {
                            Some(formula_text.clone())
                        };
                        // A cell with no value but a style is meaningful — it
                        // is how a coloured-but-empty cell is stored. Keeping
                        // only non-empty cells would silently drop formatting.
                        if value != CellValue::Empty || formula.is_some() || cell_style != 0 {
                            cells.insert(
                                (r, col),
                                Cell {
                                    value,
                                    formula,
                                    stale: false,
                                    style: cell_style,
                                },
                            );
                        }
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                if in_v {
                    value_text.push_str(&t);
                } else if in_f {
                    formula_text.push_str(&t);
                } else if in_t {
                    inline_text.push_str(&t);
                }
            }
        }
    }
    cells
}

fn decode_cell(
    cell_type: &str,
    value_text: &str,
    inline_text: &str,
    shared: &[String],
) -> CellValue {
    match cell_type {
        // Shared string: the value is an index.
        "s" => value_text
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|i| shared.get(i).cloned())
            .map(CellValue::Text)
            .unwrap_or(CellValue::Empty),
        // Inline string, or a formula returning a string.
        "inlineStr" | "str" => {
            let s = if !inline_text.is_empty() {
                inline_text
            } else {
                value_text
            };
            if s.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text(s.to_string())
            }
        }
        "b" => CellValue::Bool(value_text.trim() == "1"),
        "e" => CellValue::Error(parse_cell_error(value_text.trim())),
        // No type, or "n": a number.
        _ => {
            let t = value_text.trim();
            if t.is_empty() {
                if inline_text.is_empty() {
                    CellValue::Empty
                } else {
                    CellValue::Text(inline_text.to_string())
                }
            } else {
                t.parse::<f64>()
                    .map(CellValue::Number)
                    .unwrap_or_else(|_| CellValue::Text(t.to_string()))
            }
        }
    }
}

fn parse_cell_error(s: &str) -> CellError {
    match s {
        "#DIV/0!" => CellError::Div0,
        "#N/A" => CellError::NA,
        "#VALUE!" => CellError::Value,
        "#REF!" => CellError::Ref,
        "#NAME?" => CellError::Name,
        "#NULL!" => CellError::Null,
        "#SPILL!" => CellError::Spill,
        _ => CellError::Num,
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Rewrite a worksheet's `<sheetData>` from our cell store.
///
/// Everything outside `<sheetData>` — column widths, merges, conditional
/// formatting, autofilter, data validation — is preserved verbatim, because
/// those are the parts we do not model and must not destroy (§15.3).
fn rewrite_sheet(xml: &str, sheet: &Sheet) -> String {
    // Strip the elements we regenerate. OOXML is order-sensitive: <cols>
    // must precede <sheetData> and <mergeCells> must follow it, so they are
    // removed here and re-inserted at the right positions below.
    let xml = &remove_element(xml, "cols");
    let xml = &remove_element(xml, "mergeCells");

    let open = xml.find("<sheetData");
    let Some(open_at) = open else {
        // No sheetData at all: leave the part completely alone rather than
        // guessing where to put one.
        return xml.to_string();
    };

    // Handle `<sheetData/>` as well as `<sheetData>...</sheetData>`.
    let after_open = &xml[open_at..];
    let (body_start, body_end) = match after_open.find('>') {
        Some(gt) if after_open.as_bytes().get(gt.saturating_sub(1)) == Some(&b'/') => {
            (open_at + gt + 1, open_at + gt + 1)
        }
        Some(gt) => {
            let start = open_at + gt + 1;
            match xml[start..].find("</sheetData>") {
                Some(close) => (start, start + close),
                None => return xml.to_string(),
            }
        }
        None => return xml.to_string(),
    };

    let mut out = String::with_capacity(xml.len() + sheet.cells.len() * 48);
    // If the original was self-closing, we must now emit a real open tag.
    if body_start == body_end {
        out.push_str(&xml[..open_at]);
        out.push_str(&render_cols(&sheet.col_widths));
        out.push_str("<sheetData>");
    } else {
        out.push_str(&xml[..open_at]);
        out.push_str(&render_cols(&sheet.col_widths));
        out.push_str(&xml[open_at..body_start]);
    }

    // BTreeMap iterates in (row, col) order, so grouping by row is a single
    // pass with no sorting.
    //
    // A row that carries a custom height but holds no cells still has to be
    // written, or resizing an empty row would be silently lost on save. Those
    // are merged into the walk in row order so `<sheetData>` stays sorted,
    // which Excel requires.
    let mut empty_sized: Vec<u32> = sheet
        .row_heights
        .keys()
        .copied()
        .filter(|r| !sheet.cells.keys().any(|(cr, _)| cr == r))
        .collect();
    empty_sized.reverse(); // popped from the back, so lowest row comes first

    let mut current_row: Option<u32> = None;
    for (&(row, col), cell) in &sheet.cells {
        if current_row != Some(row) {
            if current_row.is_some() {
                out.push_str("</row>");
            }
            while empty_sized.last().is_some_and(|&e| e < row) {
                let e = empty_sized.pop().expect("checked by the condition above");
                out.push_str(&render_row_open(e, sheet.row_heights.get(&e).copied()));
                out.push_str("</row>");
            }
            out.push_str(&render_row_open(row, sheet.row_heights.get(&row).copied()));
            current_row = Some(row);
        }
        out.push_str(&render_cell(row, col, cell));
    }
    if current_row.is_some() {
        out.push_str("</row>");
    }
    while let Some(e) = empty_sized.pop() {
        out.push_str(&render_row_open(e, sheet.row_heights.get(&e).copied()));
        out.push_str("</row>");
    }

    if body_start == body_end {
        out.push_str("</sheetData>");
        out.push_str(&render_merges(&sheet.merges));
        out.push_str(&xml[body_start..]);
    } else {
        out.push_str("</sheetData>");
        out.push_str(&render_merges(&sheet.merges));
        // Skip the original closing tag; we have just written our own.
        out.push_str(&xml[body_end + "</sheetData>".len()..]);
    }
    out
}

/// Remove every `<name>...</name>` (or `<name/>`) from a fragment.
fn remove_element(xml: &str, name: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    let open = format!("<{name}");
    let close = format!("</{name}>");

    while let Some(at) = rest.find(&open) {
        // Only a whole tag name, so "cols" does not match "colsomething".
        let after = rest.as_bytes().get(at + open.len());
        if !matches!(after, Some(b'>') | Some(b'/') | Some(b' ')) {
            let (head, tail) = rest.split_at(at + open.len());
            out.push_str(head);
            rest = tail;
            continue;
        }
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(gt) = tail.find('>') else {
            rest = "";
            break;
        };
        if tail.as_bytes()[gt - 1] == b'/' {
            rest = &tail[gt + 1..];
        } else if let Some(end) = tail.find(&close) {
            rest = &tail[end + close.len()..];
        } else {
            rest = &tail[gt + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// One `<c>` element.
///
/// Strings are written **inline**, never as shared-string indices: adding to
/// `sharedStrings.xml` would require renumbering, and mutating an existing
/// entry would change every other cell that references it.
fn render_cell(row: u32, col: u32, cell: &Cell) -> String {
    let r = format_ref(row, col);
    // The style index travels as an attribute on the cell element.
    let st = if cell.style != 0 {
        format!(r#" s="{}""#, cell.style)
    } else {
        String::new()
    };

    // A formula cell writes <f> plus the value we computed as its cache, so
    // Excel shows the right number immediately and recalculates on open.
    if let Some(f) = &cell.formula {
        let body = escape(f);
        return match &cell.value {
            CellValue::Text(s) => format!(
                "<c r=\"{r}\"{st} t=\"str\"><f>{body}</f><v>{}</v></c>",
                escape(s)
            ),
            CellValue::Bool(b) => format!(
                "<c r=\"{r}\"{st} t=\"b\"><f>{body}</f><v>{}</v></c>",
                if *b { 1 } else { 0 }
            ),
            CellValue::Error(e) => format!(
                "<c r=\"{r}\"{st} t=\"e\"><f>{body}</f><v>{}</v></c>",
                escape(e.as_str())
            ),
            CellValue::Number(n) | CellValue::DateTime(n) => {
                format!(
                    "<c r=\"{r}\"{st}><f>{body}</f><v>{}</v></c>",
                    render_f64(*n)
                )
            }
            CellValue::Empty => format!("<c r=\"{r}\"{st}><f>{body}</f></c>"),
        };
    }

    match &cell.value {
        // A cell with no value but a style still has to be emitted, or its
        // formatting would vanish on save.
        CellValue::Empty if cell.style != 0 => format!("<c r=\"{r}\"{st}/>"),
        CellValue::Empty => String::new(),
        CellValue::Number(n) | CellValue::DateTime(n) => {
            format!("<c r=\"{r}\"{st}><v>{}</v></c>", render_f64(*n))
        }
        CellValue::Bool(b) => {
            format!(
                "<c r=\"{r}\"{st} t=\"b\"><v>{}</v></c>",
                if *b { 1 } else { 0 }
            )
        }
        CellValue::Error(e) => {
            format!("<c r=\"{r}\"{st} t=\"e\"><v>{}</v></c>", escape(e.as_str()))
        }
        CellValue::Text(s) => format!(
            "<c r=\"{r}\"{st} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
            escape(s)
        ),
    }
}

/// Write a float the way OOXML expects: plain decimal, no exponent for
/// ordinary magnitudes, and no trailing `.0` on integers.
fn render_f64(n: f64) -> String {
    if !n.is_finite() {
        return "0".to_string();
    }
    if n == n.trunc() && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_xlsx(sheet_data: &str, shared: Option<&str>) -> Vec<u8> {
        let mut w = ZipWriter::new();
        w.add("[Content_Types].xml", br#"<?xml version="1.0"?><Types/>"#);
        w.add(
            WORKBOOK_PART,
            br#"<?xml version="1.0"?><workbook xmlns:r="http://x"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        );
        w.add(
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0"?><Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        let sheet = format!(
            r#"<?xml version="1.0"?><worksheet><cols><col min="1" max="1" width="20"/></cols><sheetData>{sheet_data}</sheetData></worksheet>"#
        );
        w.add("xl/worksheets/sheet1.xml", sheet.as_bytes());
        if let Some(s) = shared {
            w.add(SHARED_STRINGS_PART, s.as_bytes());
        }
        w.add("xl/styles.xml", br#"<?xml version="1.0"?><styleSheet/>"#);
        w.finish()
    }

    #[test]
    fn parses_cell_references_both_ways() {
        assert_eq!(parse_ref("A1"), Some((0, 0)));
        assert_eq!(parse_ref("B2"), Some((1, 1)));
        assert_eq!(parse_ref("Z1"), Some((0, 25)));
        assert_eq!(parse_ref("AA1"), Some((0, 26)));
        assert_eq!(parse_ref("XFD1048576"), Some((1_048_575, 16_383)));
        assert_eq!(parse_ref("A0"), None, "rows are 1-based");
        assert_eq!(parse_ref("1"), None);
        assert_eq!(parse_ref(""), None);
        assert_eq!(parse_ref("AB"), None);

        assert_eq!(format_ref(0, 0), "A1");
        assert_eq!(format_ref(0, 25), "Z1");
        assert_eq!(format_ref(0, 26), "AA1");
        assert_eq!(format_ref(1_048_575, 16_383), "XFD1048576");
    }

    #[test]
    fn reference_round_trips() {
        for (r, c) in [
            (0u32, 0u32),
            (5, 3),
            (99, 26),
            (1000, 701),
            (1_048_575, 16_383),
        ] {
            let s = format_ref(r, c);
            assert_eq!(parse_ref(&s), Some((r, c)), "round trip failed for {s}");
        }
    }

    #[test]
    fn reads_numbers_and_shared_strings() {
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42</v></c></row>
               <row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"><v>3.5</v></c></row>"#,
            Some(r#"<?xml version="1.0"?><sst><si><t>Widget</t></si><si><t>Gadget</t></si></sst>"#),
        );
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert_eq!(doc.sheets().len(), 1);
        assert_eq!(doc.sheets()[0].name, "Data");

        let s = &doc.sheets()[0];
        assert_eq!(s.display(0, 0), "Widget");
        assert_eq!(s.display(0, 1), "42", "an integer must not show as 42.0");
        assert_eq!(s.display(1, 0), "Gadget");
        assert_eq!(s.display(1, 1), "3.5");
    }

    #[test]
    fn reads_inline_strings_booleans_and_errors() {
        let xlsx = make_xlsx(
            r#"<row r="1">
                 <c r="A1" t="inlineStr"><is><t>inline</t></is></c>
                 <c r="B1" t="b"><v>1</v></c>
                 <c r="C1" t="b"><v>0</v></c>
                 <c r="D1" t="e"><v>#DIV/0!</v></c>
               </row>"#,
            None,
        );
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        let s = &doc.sheets()[0];
        assert_eq!(s.display(0, 0), "inline");
        assert_eq!(s.display(0, 1), "TRUE");
        assert_eq!(s.display(0, 2), "FALSE");
        assert_eq!(s.display(0, 3), "#DIV/0!");
    }

    #[test]
    fn reads_formulas_with_their_cached_value() {
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>3</v></c>
               <c r="C1"><f>A1+B1</f><v>5</v></c></row>"#,
            None,
        );
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        let s = &doc.sheets()[0];
        let c = s.get(0, 2).expect("C1 present");
        assert_eq!(c.formula.as_deref(), Some("A1+B1"));
        assert_eq!(s.display(0, 2), "5", "the cached value is displayed");
    }

    #[test]
    fn sparse_storage_holds_only_populated_cells() {
        // A cell way out at Z1000 must not allocate the intervening grid.
        let xlsx = make_xlsx(r#"<row r="1000"><c r="Z1000"><v>1</v></c></row>"#, None);
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert_eq!(doc.sheets()[0].cells.len(), 1, "only one cell is stored");
        let range = doc.sheets()[0].used_range().unwrap();
        assert_eq!(range.start, CellRef { row: 999, col: 25 });
    }

    #[test]
    fn a_styled_empty_cell_is_kept_but_a_plain_one_is_not() {
        // This test previously asserted that styled empty cells were dropped,
        // which was correct when style indices were ignored. Now that
        // formatting is modelled, discarding them would lose a cell's fill
        // colour on every save — so a styled blank cell is retained, while a
        // genuinely empty one still costs nothing.
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1" s="3"/><c r="B1"><v>1</v></c><c r="C1"/></row>"#,
            None,
        );
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        let sheet = &doc.sheets()[0];

        assert!(sheet.get(0, 0).is_some(), "styled blank cell is retained");
        assert!(sheet.get(0, 2).is_none(), "unstyled blank cell is not");
        assert_eq!(sheet.cells.len(), 2);
        assert_eq!(sheet.display(0, 0), "", "but it still displays as empty");
    }

    #[test]
    fn used_range_of_an_empty_sheet_is_none() {
        let xlsx = make_xlsx("", None);
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert!(doc.sheets()[0].used_range().is_none());
    }

    #[test]
    fn parses_user_input_like_a_spreadsheet() {
        assert_eq!(SheetDocument::parse_input("42"), CellValue::Number(42.0));
        assert_eq!(SheetDocument::parse_input("3.5"), CellValue::Number(3.5));
        assert_eq!(SheetDocument::parse_input("-7"), CellValue::Number(-7.0));
        assert_eq!(
            SheetDocument::parse_input("1,234"),
            CellValue::Number(1234.0)
        );
        assert_eq!(SheetDocument::parse_input("TRUE"), CellValue::Bool(true));
        assert_eq!(SheetDocument::parse_input("false"), CellValue::Bool(false));
        assert_eq!(SheetDocument::parse_input(""), CellValue::Empty);
        assert_eq!(
            SheetDocument::parse_input("hello"),
            CellValue::Text("hello".into())
        );
        // Not a number, despite starting like one.
        assert_eq!(
            SheetDocument::parse_input("12abc"),
            CellValue::Text("12abc".into())
        );
    }

    #[test]
    fn edits_round_trip_through_save_and_reopen() {
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42</v></c></row>"#,
            Some(r#"<?xml version="1.0"?><sst><si><t>Widget</t></si></sst>"#),
        );
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert!(!doc.is_dirty());

        doc.set_cell(0, 0, 0, CellValue::Text("Sprocket".into()))
            .unwrap();
        doc.set_cell(0, 0, 1, CellValue::Number(99.5)).unwrap();
        assert!(doc.is_dirty());

        let saved = doc.to_bytes(Limits::default()).unwrap();
        let reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        let s = &reopened.sheets()[0];
        assert_eq!(s.display(0, 0), "Sprocket");
        assert_eq!(s.display(0, 1), "99.5");
    }

    #[test]
    fn undo_and_redo_walk_the_edit_history() {
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert!(!doc.can_undo(), "a freshly opened file has nothing to undo");
        assert!(!doc.can_redo());

        doc.set_cell_input(0, 0, 0, "7").unwrap();
        doc.set_cell_input(0, 0, 0, "8").unwrap();
        assert_eq!(doc.sheets()[0].display(0, 0), "8");

        assert!(doc.undo());
        assert_eq!(doc.sheets()[0].display(0, 0), "7");
        assert!(doc.undo());
        assert_eq!(doc.sheets()[0].display(0, 0), "1", "back to the original");
        assert!(!doc.undo(), "and no further");

        assert!(doc.redo());
        assert_eq!(doc.sheets()[0].display(0, 0), "7");
        assert!(doc.redo());
        assert_eq!(doc.sheets()[0].display(0, 0), "8");
        assert!(!doc.redo());
    }

    #[test]
    fn a_new_edit_discards_the_redo_branch() {
        // Standard editor behaviour: once you undo and then type something
        // else, the future you undid away is gone.
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_cell_input(0, 0, 0, "2").unwrap();
        doc.undo();
        assert!(doc.can_redo());
        doc.set_cell_input(0, 0, 0, "3").unwrap();
        assert!(!doc.can_redo());
        assert_eq!(doc.sheets()[0].display(0, 0), "3");
    }

    #[test]
    fn a_fill_is_one_undo_step_not_one_per_cell() {
        use crate::ops::{CellRange, FillDirection};
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
            None,
        );
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.autofill_range(0, CellRange::new(0, 0, 1, 0), 4, FillDirection::Down)
            .unwrap();
        assert_eq!(doc.sheets()[0].display(5, 0), "6", "the series continued");

        assert!(doc.undo());
        assert_eq!(
            doc.sheets()[0].display(5, 0),
            "",
            "one undo must clear the whole fill"
        );
        assert_eq!(
            doc.sheets()[0].display(1, 0),
            "2",
            "the source is untouched"
        );
        assert!(!doc.can_undo(), "and it was a single step");
    }

    #[test]
    fn a_sort_undoes_in_one_step() {
        use crate::ops::CellRange;
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>3</v></c></row>
               <row r="2"><c r="A2"><v>1</v></c></row>
               <row r="3"><c r="A3"><v>2</v></c></row>"#,
            None,
        );
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.sort_range(0, CellRange::new(0, 0, 2, 0), 0, true, false)
            .unwrap();
        assert_eq!(doc.sheets()[0].display(0, 0), "1");

        assert!(doc.undo());
        assert_eq!(doc.sheets()[0].display(0, 0), "3");
        assert_eq!(doc.sheets()[0].display(1, 0), "1");
        assert_eq!(doc.sheets()[0].display(2, 0), "2");
        assert!(!doc.can_undo());
    }

    #[test]
    fn a_rejected_edit_leaves_no_empty_undo_step() {
        // Pressing undo and seeing nothing happen is worse than no undo, so a
        // call that fails validation must not push a restore point.
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert!(doc.set_cell_input(9, 0, 0, "x").is_err(), "no such sheet");
        assert!(
            doc.set_cell_input(0, 2_000_000, 0, "x").is_err(),
            "off grid"
        );
        assert!(doc.merge_cells(0, 5, 5, 1, 1).is_err(), "inverted");
        assert!(!doc.unmerge_at(0, 0, 0), "nothing merged there");
        assert!(!doc.can_undo(), "none of those changed anything");
    }

    #[test]
    fn undo_restores_formatting_merges_and_sizes_too() {
        use crate::styles::CellStyle;
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();

        let bold = CellStyle {
            bold: true,
            ..Default::default()
        };
        doc.set_style(0, 0, 0, &bold).unwrap();
        assert!(doc.style_of(0, 0, 0).bold);
        assert!(doc.undo());
        assert!(
            !doc.style_of(0, 0, 0).bold,
            "formatting is part of the state"
        );

        doc.merge_cells(0, 0, 0, 1, 1).unwrap();
        assert!(doc.merge_at(0, 1, 1).is_some());
        assert!(doc.undo());
        assert!(doc.merge_at(0, 1, 1).is_none(), "so are merges");

        doc.set_row_height(0, 3, 44.0);
        assert!(doc.undo());
        assert_eq!(doc.sheets()[0].row_heights.get(&3), None, "and row sizes");
    }

    #[test]
    fn a_row_height_survives_a_save_and_reopen() {
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_row_height(0, 0, 34.5);
        // A row with nothing in it must keep its height too, or dragging an
        // empty row taller would quietly do nothing once the file is saved.
        doc.set_row_height(0, 4, 60.0);

        let saved = doc.to_bytes(Limits::default()).unwrap();
        let reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        assert_eq!(
            reopened.sheets()[0].row_heights.get(&0).copied(),
            Some(34.5)
        );
        assert_eq!(
            reopened.sheets()[0].row_heights.get(&4).copied(),
            Some(60.0)
        );
        // The cell that was there is still there, in the right place.
        assert_eq!(reopened.sheets()[0].display(0, 0), "1");
    }

    #[test]
    fn rows_stay_in_order_when_an_empty_sized_row_sits_between_two_full_ones() {
        // Excel requires <sheetData> rows in ascending order; a height-only
        // row spliced in at the wrong point would produce a file it rejects.
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="5"><c r="A5"><v>5</v></c></row>"#,
            None,
        );
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_row_height(0, 2, 40.0);
        let saved = doc.to_bytes(Limits::default()).unwrap();

        let a = ZipArchive::open(&saved, Limits::default()).unwrap();
        let xml = String::from_utf8(a.read("xl/worksheets/sheet1.xml").unwrap()).unwrap();
        let at = |r: &str| xml.find(r).unwrap_or_else(|| panic!("no {r} in {xml}"));
        assert!(
            at(r#"<row r="1""#) < at(r#"<row r="3""#),
            "row 3 must follow row 1"
        );
        assert!(
            at(r#"<row r="3""#) < at(r#"<row r="5""#),
            "row 3 must precede row 5"
        );

        let reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        assert_eq!(reopened.sheets()[0].display(4, 0), "5");
    }

    #[test]
    fn a_cached_auto_fit_height_is_not_mistaken_for_a_deliberate_one() {
        // `ht` without `customHeight` is Excel's cached auto-fit result.
        // Treating it as a set height would freeze every row on open.
        let xlsx = make_xlsx(
            r#"<row r="1" ht="18.75"><c r="A1"><v>1</v></c></row>
               <row r="2" ht="30" customHeight="1"><c r="A2"><v>2</v></c></row>"#,
            None,
        );
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert_eq!(doc.sheets()[0].row_heights.get(&0), None);
        assert_eq!(doc.sheets()[0].row_heights.get(&1).copied(), Some(30.0));
    }

    #[test]
    fn saving_preserves_shared_strings_and_styles_verbatim() {
        let shared = r#"<?xml version="1.0"?><sst><si><t>Widget</t></si></sst>"#;
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c></row>"#,
            Some(shared),
        );
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_cell(0, 5, 5, CellValue::Number(1.0)).unwrap();
        let saved = doc.to_bytes(Limits::default()).unwrap();

        let a = ZipArchive::open(&saved, Limits::default()).unwrap();
        assert_eq!(
            a.read(SHARED_STRINGS_PART).unwrap(),
            shared.as_bytes(),
            "sharedStrings must be byte-identical - mutating it would change other cells"
        );
        assert!(a.contains("xl/styles.xml"));
    }

    #[test]
    fn saving_preserves_the_non_sheetdata_parts_of_a_worksheet() {
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_cell(0, 0, 0, CellValue::Number(2.0)).unwrap();
        let saved = doc.to_bytes(Limits::default()).unwrap();

        let a = ZipArchive::open(&saved, Limits::default()).unwrap();
        let xml = String::from_utf8(a.read("xl/worksheets/sheet1.xml").unwrap()).unwrap();
        // <cols> is regenerated from the parsed model rather than copied, so
        // the width survives but its spelling is normalised.
        assert!(
            xml.contains(r#"<col min="1" max="1" width="20.00""#),
            "the column width must survive a save: {xml}"
        );
        let reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        assert_eq!(
            reopened.sheets()[0].col_widths.get(&0).copied(),
            Some(20.0),
            "and must read back as the same number"
        );
    }

    #[test]
    fn editing_a_dependency_recalculates_instead_of_warning() {
        // This replaces an earlier test that asserted the opposite. Before the
        // formula engine existed, editing A1 left B1 showing a stale cached
        // value and the only honest response was a warning. Now B1 is
        // recomputed, so a warning would be noise.
        let xlsx = make_xlsx(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1*2</f><v>4</v></c></row>"#,
            None,
        );
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert_eq!(doc.sheets()[0].display(0, 1), "4");

        doc.set_cell(0, 0, 0, CellValue::Number(10.0)).unwrap();
        assert_eq!(doc.sheets()[0].display(0, 1), "20", "B1 must recalculate");
        assert!(
            doc.edit_warning().is_none(),
            "a formula we can evaluate needs no warning"
        );
    }

    #[test]
    fn a_workbook_without_formulas_gives_no_warning() {
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_cell(0, 0, 0, CellValue::Number(2.0)).unwrap();
        assert!(doc.edit_warning().is_none());
    }

    #[test]
    fn special_characters_survive_a_save() {
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_cell(0, 0, 0, CellValue::Text("a < b & \"c\"".into()))
            .unwrap();
        let saved = doc.to_bytes(Limits::default()).unwrap();
        let reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        assert_eq!(reopened.sheets()[0].display(0, 0), "a < b & \"c\"");
    }

    #[test]
    fn leading_spaces_in_a_cell_survive() {
        let xlsx = make_xlsx(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        doc.set_cell(0, 0, 0, CellValue::Text("  indented".into()))
            .unwrap();
        let saved = doc.to_bytes(Limits::default()).unwrap();
        let reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        assert_eq!(reopened.sheets()[0].display(0, 0), "  indented");
    }

    #[test]
    fn rejects_cells_outside_excels_grid() {
        let xlsx = make_xlsx("", None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert!(doc
            .set_cell(0, 1_048_576, 0, CellValue::Number(1.0))
            .is_err());
        assert!(doc.set_cell(0, 0, 16_384, CellValue::Number(1.0)).is_err());
        assert!(doc
            .set_cell(0, 1_048_575, 16_383, CellValue::Number(1.0))
            .is_ok());
    }

    #[test]
    fn out_of_range_sheet_is_an_error() {
        let xlsx = make_xlsx("", None);
        let mut doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        assert!(doc.set_cell(9, 0, 0, CellValue::Number(1.0)).is_err());
    }

    #[test]
    fn records_unmodelled_parts_and_allows_a_splice() {
        let xlsx = make_xlsx("", Some(r#"<sst/>"#));
        let doc = SheetDocument::open(&xlsx, Limits::default()).unwrap();
        let names: Vec<_> = doc
            .provenance()
            .unknown
            .iter()
            .map(|u| u.path.as_str())
            .collect();
        assert!(names.contains(&WORKBOOK_PART));
        assert!(
            !names.contains(&STYLES_PART),
            "styles.xml became a modelled part once formatting was implemented"
        );
        assert!(
            !names.contains(&"xl/worksheets/sheet1.xml"),
            "the sheet IS modelled"
        );
        assert_eq!(doc.fidelity(), Fidelity::Partial);
        assert_eq!(doc.save_decision(), SaveDecision::Splice);
    }

    #[test]
    fn a_non_xlsx_zip_is_rejected_with_a_useful_message() {
        let mut w = ZipWriter::new();
        w.add("hello.txt", b"not a workbook");
        let zip = w.finish();
        match SheetDocument::open(&zip, Limits::default()) {
            Err(DocError::Damaged { detail }) => {
                assert!(detail.contains("xl/workbook.xml"), "got {detail:?}");
            }
            other => panic!("expected Damaged, got {other:?}"),
        }
    }

    #[test]
    fn garbage_input_is_rejected_not_panicked() {
        assert!(SheetDocument::open(b"not a zip", Limits::default()).is_err());
        assert!(SheetDocument::open(b"", Limits::default()).is_err());
    }

    #[test]
    fn number_formatting_avoids_spurious_decimals() {
        assert_eq!(format_number(42.0), "42");
        assert_eq!(format_number(-7.0), "-7");
        assert_eq!(format_number(3.5), "3.5");
        assert_eq!(format_number(0.0), "0");
        assert_eq!(render_f64(42.0), "42");
        assert_eq!(render_f64(f64::NAN), "0");
    }
}

#[cfg(test)]
mod live_formula_tests {
    use super::*;

    fn make_xlsx(sheet_data: &str) -> Vec<u8> {
        let mut w = ZipWriter::new();
        w.add(
            WORKBOOK_PART,
            br#"<workbook xmlns:r="x"><sheets><sheet name="S1" r:id="rId1"/></sheets></workbook>"#,
        );
        w.add(
            "xl/_rels/workbook.xml.rels",
            br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        let sheet = format!(r#"<worksheet><sheetData>{sheet_data}</sheetData></worksheet>"#);
        w.add("xl/worksheets/sheet1.xml", sheet.as_bytes());
        w.finish()
    }

    fn open(data: &str) -> SheetDocument {
        SheetDocument::open(&make_xlsx(data), Limits::default()).unwrap()
    }

    #[test]
    fn formulas_are_evaluated_on_open_not_just_read_from_cache() {
        // The cached <v> says 999, which is wrong. A real engine must compute
        // 2+3=5 rather than trusting the stale cache.
        let doc = open(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>3</v></c>
               <c r="C1"><f>A1+B1</f><v>999</v></c></row>"#,
        );
        assert_eq!(doc.sheets()[0].display(0, 2), "5");
    }

    #[test]
    fn editing_a_dependency_updates_the_formula_immediately() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>3</v></c>
               <c r="C1"><f>A1+B1</f><v>5</v></c></row>"#,
        );
        doc.set_cell_input(0, 0, 0, "10").unwrap();
        assert_eq!(doc.sheets()[0].display(0, 2), "13", "C1 must follow A1");
    }

    #[test]
    fn a_chain_of_formulas_all_update() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>1</v></c>
               <c r="B1"><f>A1*2</f><v>2</v></c>
               <c r="C1"><f>B1*2</f><v>4</v></c>
               <c r="D1"><f>C1*2</f><v>8</v></c></row>"#,
        );
        doc.set_cell_input(0, 0, 0, "5").unwrap();
        let s = &doc.sheets()[0];
        assert_eq!(s.display(0, 1), "10");
        assert_eq!(s.display(0, 2), "20");
        assert_eq!(s.display(0, 3), "40", "the whole chain must follow");
    }

    #[test]
    fn typing_a_formula_creates_one() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>4</v></c><c r="B1"><v>6</v></c></row>"#);
        doc.set_cell_input(0, 0, 2, "=A1+B1").unwrap();
        assert_eq!(doc.sheets()[0].display(0, 2), "10");
        assert_eq!(
            doc.sheets()[0].get(0, 2).unwrap().formula.as_deref(),
            Some("A1+B1")
        );
    }

    #[test]
    fn sum_over_a_range_works_end_to_end() {
        let mut doc = open(
            r#"<row r="1"><c r="A1"><v>1</v></c></row>
               <row r="2"><c r="A2"><v>2</v></c></row>
               <row r="3"><c r="A3"><v>3</v></c></row>"#,
        );
        doc.set_cell_input(0, 3, 0, "=SUM(A1:A3)").unwrap();
        assert_eq!(doc.sheets()[0].display(3, 0), "6");

        doc.set_cell_input(0, 1, 0, "20").unwrap();
        assert_eq!(
            doc.sheets()[0].display(3, 0),
            "24",
            "SUM must follow the edit"
        );
    }

    #[test]
    fn division_by_zero_shows_the_excel_error() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>0</v></c></row>"#);
        doc.set_cell_input(0, 0, 1, "=10/A1").unwrap();
        assert_eq!(doc.sheets()[0].display(0, 1), "#DIV/0!");
    }

    #[test]
    fn circular_reference_shows_ref_error_rather_than_hanging() {
        let mut doc = open("");
        doc.set_cell_input(0, 0, 0, "=B1+1").unwrap();
        doc.set_cell_input(0, 0, 1, "=A1+1").unwrap();
        assert_eq!(doc.sheets()[0].display(0, 0), "#REF!");
        assert_eq!(doc.sheets()[0].display(0, 1), "#REF!");
    }

    #[test]
    fn formulas_survive_save_and_reopen_and_still_recalculate() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>3</v></c></row>"#);
        doc.set_cell_input(0, 0, 1, "=A1*7").unwrap();
        assert_eq!(doc.sheets()[0].display(0, 1), "21");

        let saved = doc.to_bytes(Limits::default()).unwrap();
        let mut reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        assert_eq!(
            reopened.sheets()[0].get(0, 1).unwrap().formula.as_deref(),
            Some("A1*7"),
            "the formula itself must be written to the file"
        );
        assert_eq!(reopened.sheets()[0].display(0, 1), "21");

        // And it is still live after the round trip.
        reopened.set_cell_input(0, 0, 0, "10").unwrap();
        assert_eq!(reopened.sheets()[0].display(0, 1), "70");
    }

    #[test]
    fn an_unparseable_formula_keeps_its_cached_value_and_warns() {
        // A cross-sheet reference: we cannot evaluate it, so the cached value
        // must survive rather than the cell going blank or wrong.
        let doc = open(r#"<row r="1"><c r="A1"><f>Sheet2!B7</f><v>1234</v></c></row>"#);
        assert_eq!(doc.sheets()[0].display(0, 0), "1234");
        let w = doc
            .edit_warning()
            .expect("should warn about the unparsed formula");
        assert!(w.contains("does not"), "got {w:?}");
    }

    #[test]
    fn a_workbook_of_plain_values_produces_no_warning() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
        doc.set_cell_input(0, 0, 1, "=A1+1").unwrap();
        assert!(
            doc.edit_warning().is_none(),
            "formulas we can evaluate need no warning"
        );
    }

    #[test]
    fn text_functions_work_through_the_document_api() {
        let mut doc = open("");
        doc.set_cell_input(0, 0, 0, "hello").unwrap();
        doc.set_cell_input(0, 0, 1, "=UPPER(A1)").unwrap();
        doc.set_cell_input(0, 0, 2, "=LEN(A1)").unwrap();
        let s = &doc.sheets()[0];
        assert_eq!(s.display(0, 1), "HELLO");
        assert_eq!(s.display(0, 2), "5");
    }

    #[test]
    fn overwriting_a_formula_with_a_literal_removes_it() {
        let mut doc = open(r#"<row r="1"><c r="A1"><v>2</v></c></row>"#);
        doc.set_cell_input(0, 0, 1, "=A1*2").unwrap();
        assert!(doc.sheets()[0].get(0, 1).unwrap().formula.is_some());

        doc.set_cell_input(0, 0, 1, "99").unwrap();
        assert!(doc.sheets()[0].get(0, 1).unwrap().formula.is_none());
        assert_eq!(doc.sheets()[0].display(0, 1), "99");
    }
}

/// Build a minimal but fully valid empty workbook.
///
/// Plan reference: §3.2 — "C" (create) for XLSX.
///
/// Every part Excel requires is present: content types, the package and
/// workbook relationships, the workbook itself and one worksheet. Written with
/// [`ZipWriter`], so entries are STORED — valid ZIP, and Excel opens it.
pub fn empty_workbook(sheet_name: &str) -> Vec<u8> {
    let name = escape(if sheet_name.is_empty() {
        "Sheet1"
    } else {
        sheet_name
    });

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets><sheet name="{name}" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#
    );

    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let sheet = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>"#;

    // A styles part with the one mandatory default of each kind. Excel
    // tolerates a lot, but not a missing cellXfs.
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="1"><fill><patternFill patternType="none"/></fill></fills>
<borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf/></cellStyleXfs>
<cellXfs count="1"><xf xfId="0"/></cellXfs>
</styleSheet>"#;

    let mut w = ZipWriter::new();
    w.add("[Content_Types].xml", content_types.as_bytes());
    w.add("_rels/.rels", root_rels.as_bytes());
    w.add(WORKBOOK_PART, workbook.as_bytes());
    w.add("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes());
    w.add("xl/worksheets/sheet1.xml", sheet.as_bytes());
    w.add("xl/styles.xml", styles.as_bytes());
    w.finish()
}

#[cfg(test)]
mod create_tests {
    use super::*;

    #[test]
    fn creates_an_empty_workbook_we_can_reopen() {
        let bytes = empty_workbook("Budget");
        let doc = SheetDocument::open(&bytes, Limits::default()).unwrap();
        assert_eq!(doc.sheets().len(), 1);
        assert_eq!(doc.sheets()[0].name, "Budget");
        assert!(doc.sheets()[0].cells.is_empty());
        assert!(doc.sheets()[0].used_range().is_none());
    }

    #[test]
    fn a_new_workbook_is_immediately_editable_and_saveable() {
        let bytes = empty_workbook("Sheet1");
        let mut doc = SheetDocument::open(&bytes, Limits::default()).unwrap();
        doc.set_cell_input(0, 0, 0, "10").unwrap();
        doc.set_cell_input(0, 1, 0, "20").unwrap();
        doc.set_cell_input(0, 2, 0, "=SUM(A1:A2)").unwrap();
        assert_eq!(doc.sheets()[0].display(2, 0), "30");

        let saved = doc.to_bytes(Limits::default()).unwrap();
        let reopened = SheetDocument::open(&saved, Limits::default()).unwrap();
        assert_eq!(reopened.sheets()[0].display(2, 0), "30");
    }

    #[test]
    fn a_blank_sheet_name_falls_back_to_a_default() {
        let doc = SheetDocument::open(&empty_workbook(""), Limits::default()).unwrap();
        assert_eq!(doc.sheets()[0].name, "Sheet1");
    }

    #[test]
    fn the_new_workbook_declares_the_parts_excel_requires() {
        let bytes = empty_workbook("S");
        let a = ZipArchive::open(&bytes, Limits::default()).unwrap();
        for part in [
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
            "xl/worksheets/sheet1.xml",
            "xl/styles.xml",
        ] {
            assert!(a.contains(part), "missing required part {part}");
        }
    }

    #[test]
    fn a_sheet_name_with_xml_special_characters_is_escaped() {
        let doc =
            SheetDocument::open(&empty_workbook("Q1 <Draft> & Co"), Limits::default()).unwrap();
        assert_eq!(doc.sheets()[0].name, "Q1 <Draft> & Co");
    }
}

/// Merged regions from `<mergeCells>`, as inclusive `(top, left, bottom, right)`.
fn parse_merges(xml: &str) -> Vec<(u32, u32, u32, u32)> {
    let mut out = Vec::new();
    let mut reader = XmlReader::new(xml);
    while let Some(Ok(ev)) = reader.next_event() {
        if let Event::Start { name, attrs, .. } = ev {
            if name != "mergeCell" {
                continue;
            }
            let Some((_, r)) = attrs.iter().find(|(k, _)| k == "ref") else {
                continue;
            };
            if let Some((a, b)) = r.split_once(':') {
                if let (Some(s), Some(e)) = (parse_ref(a), parse_ref(b)) {
                    out.push((s.0.min(e.0), s.1.min(e.1), s.0.max(e.0), s.1.max(e.1)));
                }
            }
        }
    }
    out
}

/// Column widths from `<cols>`. A `<col>` spans `min..=max`, so one element
/// can set the width of many columns at once.
fn parse_col_widths(xml: &str) -> BTreeMap<u32, f64> {
    let mut out = BTreeMap::new();
    let mut reader = XmlReader::new(xml);
    while let Some(Ok(ev)) = reader.next_event() {
        if let Event::Start { name, attrs, .. } = ev {
            if name != "col" {
                continue;
            }
            let get = |k: &str| attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
            let (Some(min), Some(max), Some(w)) = (get("min"), get("max"), get("width")) else {
                continue;
            };
            let (Ok(min), Ok(max), Ok(w)) =
                (min.parse::<u32>(), max.parse::<u32>(), w.parse::<f64>())
            else {
                continue;
            };
            // Guard against a `<col max="16384">` filling the map with 16k
            // entries for what is really a sheet-wide default.
            if max.saturating_sub(min) > 512 {
                continue;
            }
            for c in min..=max {
                if c >= 1 {
                    out.insert(c - 1, w);
                }
            }
        }
    }
    out
}

/// Render `<mergeCells>` for a sheet, or an empty string when there are none.
fn render_merges(merges: &[(u32, u32, u32, u32)]) -> String {
    if merges.is_empty() {
        return String::new();
    }
    let mut s = format!(r#"<mergeCells count="{}">"#, merges.len());
    for &(t, l, b, r) in merges {
        s.push_str(&format!(
            r#"<mergeCell ref="{}:{}"/>"#,
            format_ref(t, l),
            format_ref(b, r)
        ));
    }
    s.push_str("</mergeCells>");
    s
}

/// Render `<cols>` for a sheet, or an empty string when no width is set.
/// The opening `<row>` tag, carrying a custom height when one is set.
///
/// `customHeight` is what tells Excel the number is deliberate rather than the
/// cached result of an auto-fit; without it the row springs back to whatever
/// the content wants.
fn render_row_open(row: u32, height: Option<f64>) -> String {
    match height {
        Some(h) => format!(r#"<row r="{}" ht="{:.2}" customHeight="1">"#, row + 1, h),
        None => format!(r#"<row r="{}">"#, row + 1),
    }
}

/// Row heights, from the `ht` attribute on each `<row>`.
///
/// Only rows Excel marked `customHeight` are taken. A bare `ht` is the
/// cached result of auto-fitting to the content, and treating that as a
/// deliberate height would freeze every row at whatever size it happened to
/// have when the file was written.
fn parse_row_heights(xml: &str) -> BTreeMap<u32, f64> {
    let mut out = BTreeMap::new();
    let mut reader = XmlReader::new(xml);
    while let Some(Ok(ev)) = reader.next_event() {
        // `self_closing` covers `<row r="3" ht="30" customHeight="1"/>`, which
        // is how Excel writes a resized row that holds no cells.
        let Event::Start { name, attrs, .. } = ev else {
            continue;
        };
        if name != "row" {
            continue;
        }
        let get = |k: &str| attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        let custom = get("customHeight").is_some_and(|v| v == "1" || v == "true");
        if !custom {
            continue;
        }
        let (Some(r), Some(ht)) = (get("r"), get("ht")) else {
            continue;
        };
        let (Ok(r), Ok(ht)) = (r.parse::<u32>(), ht.parse::<f64>()) else {
            continue;
        };
        if r >= 1 {
            out.insert(r - 1, ht);
        }
    }
    out
}

fn render_cols(widths: &BTreeMap<u32, f64>) -> String {
    if widths.is_empty() {
        return String::new();
    }
    let mut s = String::from("<cols>");
    for (&c, &w) in widths {
        s.push_str(&format!(
            r#"<col min="{}" max="{}" width="{:.2}" customWidth="1"/>"#,
            c + 1,
            c + 1,
            w
        ));
    }
    s.push_str("</cols>");
    s
}
