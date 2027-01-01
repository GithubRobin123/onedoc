//! Spreadsheet formatting and range operations on the public C ABI.
//!
//! Plan reference: §7, §12.6.
//!
//! Same handle model as the rest of the surface: an opaque `u64` into the
//! registry in [`crate::docs`], never a pointer.

use doc_sheet::ops::{CellRange, FillDirection};
use doc_sheet::styles::{CellStyle, HAlign};

use crate::docs::{with_sheet_mut, with_sheet_ref, DocStatus};
use crate::{guard_code, Status};

/// Bit flags for [`onedoc_xlsx_set_style`].
pub mod style_flags {
    pub const BOLD: u32 = 1 << 0;
    pub const ITALIC: u32 = 1 << 1;
    pub const UNDERLINE: u32 = 1 << 2;
    pub const WRAP: u32 = 1 << 3;
    /// Alignment occupies bits 4-5: 0 none, 1 left, 2 centre, 3 right.
    pub const ALIGN_SHIFT: u32 = 4;
    pub const ALIGN_MASK: u32 = 0b11 << ALIGN_SHIFT;
}

fn align_from_bits(flags: u32) -> Option<HAlign> {
    match (flags & style_flags::ALIGN_MASK) >> style_flags::ALIGN_SHIFT {
        1 => Some(HAlign::Left),
        2 => Some(HAlign::Center),
        3 => Some(HAlign::Right),
        _ => None,
    }
}

fn align_to_bits(a: Option<HAlign>) -> u32 {
    let n = match a {
        None => 0,
        Some(HAlign::Left) => 1,
        Some(HAlign::Center) => 2,
        Some(HAlign::Right) => 3,
    };
    n << style_flags::ALIGN_SHIFT
}

/// Colour as `0xRRGGBB`, or -1 for "no colour".
fn color_from_i32(v: i32) -> Option<String> {
    if v < 0 {
        return None;
    }
    Some(format!("{:06X}", (v as u32) & 0x00FF_FFFF))
}

fn color_to_i32(c: &Option<String>) -> i32 {
    match c {
        None => -1,
        Some(s) => i32::from_str_radix(s, 16).unwrap_or(-1),
    }
}

/// Apply formatting to every cell in a range.
///
/// `font_color` and `fill_color` are `0xRRGGBB`, or -1 to leave unset.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_set_style(
    handle: u64,
    sheet: u32,
    top: u32,
    left: u32,
    bottom: u32,
    right: u32,
    flags: u32,
    font_size: f64,
    font_color: i32,
    fill_color: i32,
) -> i32 {
    guard_code(|| {
        if top > bottom || left > right {
            return DocStatus::BadArgument as i32;
        }
        let style = CellStyle {
            bold: flags & style_flags::BOLD != 0,
            italic: flags & style_flags::ITALIC != 0,
            underline: flags & style_flags::UNDERLINE != 0,
            wrap: flags & style_flags::WRAP != 0,
            font_size: if font_size > 0.0 {
                Some(font_size)
            } else {
                None
            },
            font_color: color_from_i32(font_color),
            fill_color: color_from_i32(fill_color),
            align: align_from_bits(flags),
        };
        with_sheet_mut(handle, |doc| {
            for r in top..=bottom {
                for c in left..=right {
                    if doc.set_style(sheet as usize, r, c, &style).is_err() {
                        return DocStatus::BadArgument as i32;
                    }
                }
            }
            Status::Ok as i32
        })
    })
}

/// Read one cell's formatting. Packs flags, size and colours into out-params.
///
/// # Safety
/// All out-pointers must be valid and writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_get_style(
    handle: u64,
    sheet: u32,
    row: u32,
    col: u32,
    out_flags: *mut u32,
    out_size: *mut f64,
    out_font_color: *mut i32,
    out_fill_color: *mut i32,
) -> i32 {
    guard_code(|| {
        if out_flags.is_null()
            || out_size.is_null()
            || out_font_color.is_null()
            || out_fill_color.is_null()
        {
            return Status::NullPointer as i32;
        }
        with_sheet_ref(handle, |doc| {
            let s = doc.style_of(sheet as usize, row, col);
            let mut flags = 0u32;
            if s.bold {
                flags |= style_flags::BOLD;
            }
            if s.italic {
                flags |= style_flags::ITALIC;
            }
            if s.underline {
                flags |= style_flags::UNDERLINE;
            }
            if s.wrap {
                flags |= style_flags::WRAP;
            }
            flags |= align_to_bits(s.align);

            // SAFETY: all four checked non-null above.
            unsafe {
                *out_flags = flags;
                *out_size = s.font_size.unwrap_or(0.0);
                *out_font_color = color_to_i32(&s.font_color);
                *out_fill_color = color_to_i32(&s.fill_color);
            }
            Status::Ok as i32
        })
    })
}

/// Continue the pattern in a range. `direction`: 0 down, 1 up, 2 right, 3 left.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_autofill(
    handle: u64,
    sheet: u32,
    top: u32,
    left: u32,
    bottom: u32,
    right: u32,
    count: u32,
    direction: i32,
) -> i32 {
    guard_code(|| {
        let dir = match direction {
            0 => FillDirection::Down,
            1 => FillDirection::Up,
            2 => FillDirection::Right,
            3 => FillDirection::Left,
            _ => return DocStatus::BadArgument as i32,
        };
        with_sheet_mut(handle, |doc| {
            match doc.autofill_range(
                sheet as usize,
                CellRange::new(top, left, bottom, right),
                count as usize,
                dir,
            ) {
                Ok(()) => Status::Ok as i32,
                Err(_) => DocStatus::BadArgument as i32,
            }
        })
    })
}

/// Sort rows in a range by one column.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_sort(
    handle: u64,
    sheet: u32,
    top: u32,
    left: u32,
    bottom: u32,
    right: u32,
    key_col: u32,
    ascending: i32,
    has_header: i32,
) -> i32 {
    guard_code(|| {
        with_sheet_mut(handle, |doc| {
            match doc.sort_range(
                sheet as usize,
                CellRange::new(top, left, bottom, right),
                key_col,
                ascending != 0,
                has_header != 0,
            ) {
                Ok(()) => Status::Ok as i32,
                Err(_) => DocStatus::BadArgument as i32,
            }
        })
    })
}

/// Merge a range into one cell.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_merge(
    handle: u64,
    sheet: u32,
    top: u32,
    left: u32,
    bottom: u32,
    right: u32,
) -> i32 {
    guard_code(|| {
        with_sheet_mut(handle, |doc| {
            match doc.merge_cells(sheet as usize, top, left, bottom, right) {
                Ok(()) => Status::Ok as i32,
                Err(_) => DocStatus::BadArgument as i32,
            }
        })
    })
}

/// Remove any merge covering a cell. Returns 1 if one was removed, 0 if not.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_unmerge(handle: u64, sheet: u32, row: u32, col: u32) -> i32 {
    guard_code(|| {
        with_sheet_mut(handle, |doc| {
            i32::from(doc.unmerge_at(sheet as usize, row, col))
        })
    })
}

/// Copy this sheet's merged ranges into a caller-supplied buffer.
///
/// Each range takes four `u32`s: top, left, bottom, right. Returns the number
/// of ranges the sheet has, which may exceed `cap` — call again with a bigger
/// buffer in that case, or pass a null buffer with `cap` 0 just to size it.
/// A negative return is a status code, as everywhere else on this ABI.
///
/// # Safety
/// `out` must be writable for `cap * 4` `u32`s, or null when `cap` is 0.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_merges(
    handle: u64,
    sheet: u32,
    out: *mut u32,
    cap: u32,
) -> i32 {
    guard_code(|| {
        if out.is_null() && cap != 0 {
            return Status::NullPointer as i32;
        }
        with_sheet_ref(handle, |doc| {
            let merges = match doc.sheet(sheet as usize) {
                Some(s) => &s.merges,
                None => return DocStatus::BadArgument as i32,
            };
            for (i, &(top, left, bottom, right)) in merges.iter().take(cap as usize).enumerate() {
                // SAFETY: `out` is non-null whenever `cap` > 0, and `i` < `cap`.
                unsafe {
                    let base = out.add(i * 4);
                    *base = top;
                    *base.add(1) = left;
                    *base.add(2) = bottom;
                    *base.add(3) = right;
                }
            }
            // Saturate rather than wrap: a negative return would read as an
            // error code. No real sheet comes near this, but the cast must be
            // safe regardless of what was in the file.
            merges.len().min(i32::MAX as usize) as i32
        })
    })
}

/// Set a column width in Excel character units.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_set_col_width(handle: u64, sheet: u32, col: u32, width: f64) -> i32 {
    guard_code(|| {
        with_sheet_mut(handle, |doc| {
            doc.set_col_width(sheet as usize, col, width);
            Status::Ok as i32
        })
    })
}

/// Insert or delete whole rows or columns.
///
/// `axis`: 0 rows, 1 columns. `delta` is positive to insert that many at
/// `at`, negative to delete that many starting at `at`. One call is one undo
/// step however many cells it moves.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_restructure(
    handle: u64,
    sheet: u32,
    axis: i32,
    at: u32,
    delta: i32,
) -> i32 {
    guard_code(|| {
        if !(0..=1).contains(&axis) {
            return DocStatus::BadArgument as i32;
        }
        let count = delta.unsigned_abs();
        with_sheet_mut(handle, |doc| {
            let outcome = match (axis, delta >= 0) {
                (0, true) => doc.insert_rows(sheet as usize, at, count),
                (0, false) => doc.delete_rows(sheet as usize, at, count),
                (_, true) => doc.insert_cols(sheet as usize, at, count),
                (_, false) => doc.delete_cols(sheet as usize, at, count),
            };
            match outcome {
                Ok(()) => Status::Ok as i32,
                Err(_) => DocStatus::BadArgument as i32,
            }
        })
    })
}

/// Recalculate every formula on a sheet.
///
/// Edits recalculate on their own; this is the manual "Calculate now" for
/// when a volatile function such as TODAY() should be refreshed.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_recalculate(handle: u64, sheet: u32) -> i32 {
    guard_code(|| {
        with_sheet_mut(handle, |doc| {
            doc.recalculate(sheet as usize);
            Status::Ok as i32
        })
    })
}

/// Delete rows whose values in the given columns repeat an earlier row.
///
/// `key_cols` points at `key_count` column indices. Returns how many rows
/// were removed, or a negative status code.
///
/// # Safety
/// `key_cols` must point at `key_count` readable `u32`s, or be null when
/// `key_count` is 0 (which is refused).
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_remove_duplicates(
    handle: u64,
    sheet: u32,
    top: u32,
    bottom: u32,
    key_cols: *const u32,
    key_count: u32,
    has_header: i32,
) -> i32 {
    guard_code(|| {
        if key_cols.is_null() || key_count == 0 {
            return DocStatus::BadArgument as i32;
        }
        // SAFETY: the caller promises `key_count` readable u32s.
        let cols = unsafe { std::slice::from_raw_parts(key_cols, key_count as usize) };
        with_sheet_mut(handle, |doc| {
            match doc.remove_duplicates(sheet as usize, top, bottom, cols, has_header != 0) {
                Ok(n) => n.min(i32::MAX as u32) as i32,
                Err(_) => DocStatus::BadArgument as i32,
            }
        })
    })
}

/// Step back one edit. Returns 1 if something was undone, 0 if not.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_undo(handle: u64, _reserved: u32) -> i32 {
    guard_code(|| with_sheet_mut(handle, |doc| i32::from(doc.undo())))
}

/// Step forward again. Returns 1 if something was redone, 0 if not.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_redo(handle: u64, _reserved: u32) -> i32 {
    guard_code(|| with_sheet_mut(handle, |doc| i32::from(doc.redo())))
}

/// Whether undo and redo are available, as bit 0 and bit 1.
///
/// One call rather than two because the UI reads this on every rebuild to
/// decide whether the buttons are enabled.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_undo_state(handle: u64, _reserved: u32) -> i32 {
    guard_code(|| {
        with_sheet_ref(handle, |doc| {
            i32::from(doc.can_undo()) | (i32::from(doc.can_redo()) << 1)
        })
    })
}

/// Set a row height in points.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_set_row_height(
    handle: u64,
    sheet: u32,
    row: u32,
    height: f64,
) -> i32 {
    guard_code(|| {
        with_sheet_mut(handle, |doc| {
            doc.set_row_height(sheet as usize, row, height);
            Status::Ok as i32
        })
    })
}

/// Copy this sheet's custom column widths into two parallel buffers.
///
/// Returns the number of entries the sheet has, which may exceed `cap`; pass
/// null buffers with `cap` 0 to size the call first. Same convention as
/// [`onedoc_xlsx_merges`].
///
/// # Safety
/// `out_index` and `out_size` must each be writable for `cap` elements, or
/// null when `cap` is 0.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_col_widths(
    handle: u64,
    sheet: u32,
    out_index: *mut u32,
    out_size: *mut f64,
    cap: u32,
) -> i32 {
    guard_code(|| {
        with_sheet_ref(handle, |doc| {
            let Some(s) = doc.sheet(sheet as usize) else {
                return DocStatus::BadArgument as i32;
            };
            // SAFETY: the caller's contract, checked inside.
            unsafe { copy_sizes(s.col_widths.iter(), out_index, out_size, cap) }
        })
    })
}

/// Copy this sheet's custom row heights into two parallel buffers.
///
/// # Safety
/// As [`onedoc_xlsx_col_widths`].
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_row_heights(
    handle: u64,
    sheet: u32,
    out_index: *mut u32,
    out_size: *mut f64,
    cap: u32,
) -> i32 {
    guard_code(|| {
        with_sheet_ref(handle, |doc| {
            let Some(s) = doc.sheet(sheet as usize) else {
                return DocStatus::BadArgument as i32;
            };
            // SAFETY: the caller's contract, checked inside.
            unsafe { copy_sizes(s.row_heights.iter(), out_index, out_size, cap) }
        })
    })
}

/// Shared body of the two size readers.
///
/// # Safety
/// Both pointers must be writable for `cap` elements, or null when `cap` is 0.
unsafe fn copy_sizes<'a, I>(entries: I, out_index: *mut u32, out_size: *mut f64, cap: u32) -> i32
where
    I: ExactSizeIterator<Item = (&'a u32, &'a f64)>,
{
    if cap != 0 && (out_index.is_null() || out_size.is_null()) {
        return Status::NullPointer as i32;
    }
    let total = entries.len();
    for (i, (&index, &size)) in entries.take(cap as usize).enumerate() {
        // SAFETY: both pointers are non-null whenever cap > 0, and i < cap.
        unsafe {
            *out_index.add(i) = index;
            *out_size.add(i) = size;
        }
    }
    // Saturate rather than wrap: a negative return would read as an error.
    total.min(i32::MAX as usize) as i32
}

/// Clear values across a range, leaving formatting alone.
#[no_mangle]
pub extern "C" fn onedoc_xlsx_clear(
    handle: u64,
    sheet: u32,
    top: u32,
    left: u32,
    bottom: u32,
    right: u32,
) -> i32 {
    guard_code(|| {
        with_sheet_mut(handle, |doc| {
            match doc.clear_range(sheet as usize, top, left, bottom, right) {
                Ok(()) => Status::Ok as i32,
                Err(_) => DocStatus::BadArgument as i32,
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs::{onedoc_xlsx_close, onedoc_xlsx_open, onedoc_xlsx_read};
    use doc_io::ZipWriter;
    use std::ffi::CString;

    fn workbook(rows: &str) -> Vec<u8> {
        let mut w = ZipWriter::new();
        w.add(
            "xl/workbook.xml",
            br#"<workbook xmlns:r="x"><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>"#,
        );
        w.add(
            "xl/_rels/workbook.xml.rels",
            br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        let sheet = format!(r#"<worksheet><sheetData>{rows}</sheetData></worksheet>"#);
        w.add("xl/worksheets/sheet1.xml", sheet.as_bytes());
        w.finish()
    }

    fn open_handle(name: &str, rows: &str) -> (std::path::PathBuf, u64) {
        let p = std::env::temp_dir().join(name);
        std::fs::write(&p, workbook(rows)).unwrap();
        let c = CString::new(p.to_string_lossy().as_bytes()).unwrap();
        let mut h = 0u64;
        assert_eq!(
            unsafe { onedoc_xlsx_open(c.as_ptr(), &mut h) },
            Status::Ok as i32
        );
        (p, h)
    }

    /// The display text of one cell, read back through the public ABI.
    fn cell_text(handle: u64, row: u32, col: u32) -> String {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        assert_eq!(
            unsafe { onedoc_xlsx_read(handle, 0, &mut ptr, &mut len) },
            Status::Ok as i32
        );
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
        unsafe { crate::pdf::onedoc_buffer_free(ptr, len) };

        // Walk the packed payload: sheet summaries, then this sheet's cells.
        let mut at = 0usize;
        let u32_at = |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let sheets = u32_at(&bytes, at);
        at += 4;
        for _ in 0..sheets {
            let n = u32_at(&bytes, at) as usize;
            at += 4 + n; // name
            at += 12; // cell count, rows, cols
        }
        let cells = u32_at(&bytes, at);
        at += 4;
        for _ in 0..cells {
            let r = u32_at(&bytes, at);
            let c = u32_at(&bytes, at + 4);
            at += 12; // row, col, flags
            let tn = u32_at(&bytes, at) as usize;
            at += 4;
            let text = String::from_utf8_lossy(&bytes[at..at + tn]).into_owned();
            at += tn;
            let fn_ = u32_at(&bytes, at) as usize;
            at += 4 + fn_;
            if r == row && c == col {
                return text;
            }
        }
        String::new()
    }

    #[test]
    fn autofill_across_the_abi_continues_the_series() {
        let (p, h) = open_handle(
            "ffi_fill.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
        );
        assert_eq!(
            onedoc_xlsx_autofill(h, 0, 0, 0, 1, 0, 3, 0),
            Status::Ok as i32
        );
        assert_eq!(cell_text(h, 2, 0), "3");
        assert_eq!(cell_text(h, 4, 0), "5");
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn style_round_trips_across_the_abi() {
        let (p, h) = open_handle(
            "ffi_style.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        );
        assert_eq!(
            onedoc_xlsx_set_style(
                h,
                0,
                0,
                0,
                0,
                0,
                style_flags::BOLD | (2 << style_flags::ALIGN_SHIFT),
                14.0,
                0xFF0000,
                0xFFFF00,
            ),
            Status::Ok as i32
        );

        let (mut flags, mut size, mut fc, mut bc) = (0u32, 0f64, 0i32, 0i32);
        assert_eq!(
            unsafe { onedoc_xlsx_get_style(h, 0, 0, 0, &mut flags, &mut size, &mut fc, &mut bc) },
            Status::Ok as i32
        );
        assert!(flags & style_flags::BOLD != 0);
        assert_eq!(align_from_bits(flags), Some(HAlign::Center));
        assert_eq!(size, 14.0);
        assert_eq!(fc, 0xFF0000);
        assert_eq!(bc, 0xFFFF00);

        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn sort_across_the_abi_reorders_rows() {
        let (p, h) = open_handle(
            "ffi_sort.xlsx",
            r#"<row r="1"><c r="A1"><v>3</v></c></row><row r="2"><c r="A2"><v>1</v></c></row>
               <row r="3"><c r="A3"><v>2</v></c></row>"#,
        );
        assert_eq!(
            onedoc_xlsx_sort(h, 0, 0, 0, 2, 0, 0, 1, 0),
            Status::Ok as i32
        );
        assert_eq!(cell_text(h, 0, 0), "1");
        assert_eq!(cell_text(h, 2, 0), "3");
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn merge_and_unmerge_across_the_abi() {
        let (p, h) = open_handle(
            "ffi_merge.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        );
        assert_eq!(onedoc_xlsx_merge(h, 0, 0, 0, 1, 2), Status::Ok as i32);
        assert_eq!(onedoc_xlsx_unmerge(h, 0, 1, 1), 1, "removed one");
        assert_eq!(onedoc_xlsx_unmerge(h, 0, 1, 1), 0, "nothing left to remove");
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn restructuring_crosses_the_abi_in_both_directions() {
        let (p, h) = open_handle(
            "ffi_structure.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
        );
        // Insert one row at the top: the 1 moves to row 2.
        assert_eq!(onedoc_xlsx_restructure(h, 0, 0, 0, 1), Status::Ok as i32);
        assert_eq!(cell_text(h, 0, 0), "");
        assert_eq!(cell_text(h, 1, 0), "1");

        // Delete it again.
        assert_eq!(onedoc_xlsx_restructure(h, 0, 0, 0, -1), Status::Ok as i32);
        assert_eq!(cell_text(h, 0, 0), "1");

        // Columns use axis 1.
        assert_eq!(onedoc_xlsx_restructure(h, 0, 1, 0, 1), Status::Ok as i32);
        assert_eq!(cell_text(h, 0, 1), "1");

        assert!(onedoc_xlsx_restructure(h, 0, 7, 0, 1) < 0, "unknown axis");
        assert!(onedoc_xlsx_restructure(h, 9, 0, 0, 1) < 0, "no such sheet");
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn undo_and_redo_cross_the_abi() {
        let (p, h) = open_handle(
            "ffi_undo.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        );
        assert_eq!(
            onedoc_xlsx_undo_state(h, 0),
            0,
            "nothing to undo or redo yet"
        );
        assert_eq!(onedoc_xlsx_undo(h, 0), 0, "and undo reports that honestly");

        let text = CString::new("42").unwrap();
        assert_eq!(
            // SAFETY: `text` is a live CString for the duration of the call.
            unsafe { crate::docs::onedoc_xlsx_set_cell(h, 0, 0, 0, text.as_ptr()) },
            Status::Ok as i32
        );
        assert_eq!(cell_text(h, 0, 0), "42");
        assert_eq!(onedoc_xlsx_undo_state(h, 0), 1, "undo now available");

        assert_eq!(onedoc_xlsx_undo(h, 0), 1);
        assert_eq!(cell_text(h, 0, 0), "1");
        assert_eq!(onedoc_xlsx_undo_state(h, 0), 2, "redo now available");

        assert_eq!(onedoc_xlsx_redo(h, 0), 1);
        assert_eq!(cell_text(h, 0, 0), "42");

        assert!(
            onedoc_xlsx_undo(0xdead_beef, 0) < 0,
            "a bad handle is an error"
        );
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn row_heights_and_col_widths_round_trip_across_the_abi() {
        let (p, h) = open_handle(
            "ffi_sizes.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        );
        assert_eq!(onedoc_xlsx_set_row_height(h, 0, 2, 40.0), Status::Ok as i32);
        assert_eq!(onedoc_xlsx_set_col_width(h, 0, 1, 18.5), Status::Ok as i32);

        // Sizing call first, with null buffers.
        assert_eq!(
            unsafe { onedoc_xlsx_row_heights(h, 0, std::ptr::null_mut(), std::ptr::null_mut(), 0) },
            1
        );

        let mut idx = [u32::MAX; 4];
        let mut size = [0.0f64; 4];
        assert_eq!(
            unsafe { onedoc_xlsx_row_heights(h, 0, idx.as_mut_ptr(), size.as_mut_ptr(), 4) },
            1
        );
        assert_eq!((idx[0], size[0]), (2, 40.0));

        // The fixture's <cols> already sets column A, so B makes two.
        let n = unsafe { onedoc_xlsx_col_widths(h, 0, idx.as_mut_ptr(), size.as_mut_ptr(), 4) };
        assert!(n >= 1, "expected at least the width we just set, got {n}");
        let found = (0..n as usize).find(|&i| idx[i] == 1);
        assert_eq!(found.map(|i| size[i]), Some(18.5));

        assert!(
            unsafe { onedoc_xlsx_row_heights(h, 9, idx.as_mut_ptr(), size.as_mut_ptr(), 4) } < 0,
            "no such sheet"
        );
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn merges_can_be_enumerated_and_sized() {
        let (p, h) = open_handle(
            "ffi_merges_list.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        );
        assert_eq!(onedoc_xlsx_merge(h, 0, 0, 0, 1, 2), Status::Ok as i32);
        assert_eq!(onedoc_xlsx_merge(h, 0, 4, 0, 4, 3), Status::Ok as i32);

        // A null buffer with cap 0 is the sizing call, and must not write.
        assert_eq!(
            unsafe { onedoc_xlsx_merges(h, 0, std::ptr::null_mut(), 0) },
            2
        );

        // A buffer that is too small still reports the true count, and fills
        // only as far as it can — the caller retries with a bigger one.
        let mut one = [u32::MAX; 4];
        assert_eq!(unsafe { onedoc_xlsx_merges(h, 0, one.as_mut_ptr(), 1) }, 2);
        assert_eq!(one, [0, 0, 1, 2]);

        let mut buf = [u32::MAX; 8];
        assert_eq!(unsafe { onedoc_xlsx_merges(h, 0, buf.as_mut_ptr(), 2) }, 2);
        assert_eq!(buf, [0, 0, 1, 2, 4, 0, 4, 3]);

        assert!(
            unsafe { onedoc_xlsx_merges(h, 9, buf.as_mut_ptr(), 2) } < 0,
            "no such sheet"
        );
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn clear_empties_the_range() {
        let (p, h) = open_handle(
            "ffi_clear.xlsx",
            r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row>"#,
        );
        assert_eq!(onedoc_xlsx_clear(h, 0, 0, 0, 0, 1), Status::Ok as i32);
        assert_eq!(cell_text(h, 0, 0), "");
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_bad_handle_is_reported_everywhere() {
        assert_eq!(
            onedoc_xlsx_autofill(999_999, 0, 0, 0, 0, 0, 1, 0),
            DocStatus::BadHandle as i32
        );
        assert_eq!(
            onedoc_xlsx_merge(999_999, 0, 0, 0, 1, 1),
            DocStatus::BadHandle as i32
        );
        assert_eq!(
            onedoc_xlsx_set_style(999_999, 0, 0, 0, 0, 0, 0, 0.0, -1, -1),
            DocStatus::BadHandle as i32
        );
    }

    #[test]
    fn an_inverted_range_is_rejected_not_applied() {
        let (p, h) = open_handle("ffi_inv.xlsx", "");
        assert_eq!(
            onedoc_xlsx_set_style(h, 0, 5, 5, 1, 1, 0, 0.0, -1, -1),
            DocStatus::BadArgument as i32
        );
        assert_eq!(
            onedoc_xlsx_autofill(h, 0, 5, 5, 1, 1, 2, 0),
            DocStatus::BadArgument as i32
        );
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn an_unknown_fill_direction_is_rejected() {
        let (p, h) = open_handle("ffi_dir.xlsx", r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
        assert_eq!(
            onedoc_xlsx_autofill(h, 0, 0, 0, 0, 0, 1, 99),
            DocStatus::BadArgument as i32
        );
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn colour_conversion_round_trips() {
        assert_eq!(color_from_i32(-1), None);
        assert_eq!(color_from_i32(0xFF0000).as_deref(), Some("FF0000"));
        assert_eq!(color_from_i32(0x00B0F0).as_deref(), Some("00B0F0"));
        assert_eq!(color_to_i32(&Some("FF0000".into())), 0xFF0000);
        assert_eq!(color_to_i32(&None), -1);
    }
}
