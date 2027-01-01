//! Word, spreadsheet and text-save entry points on the public C ABI.
//!
//! Plan reference: §7, §12.5, §12.6, §12.7.
//!
//! Same handle model as [`crate::pdf`]: Dart gets an opaque `u64` into a
//! registry on this side, never a pointer, and handles are never reused so a
//! use-after-close is reported rather than silently hitting another document.
//!
//! Editable documents live in the registry because an edit session is
//! stateful — open, change several things, inspect the warning, then save. A
//! stateless API would mean re-parsing the file on every keystroke.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use doc_io::Limits;
use doc_sheet::SheetDocument;
use doc_text::{write_text, LineEnding};

use crate::{guard_code, Status};

/// Codes for the document surface, continuing the numbering elsewhere.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocStatus {
    BadHandle = -40,
    OpenFailed = -41,
    SaveRefused = -42,
    BadArgument = -43,
    WriteFailed = -44,
}

static SHEET: OnceLock<Mutex<HashMap<u64, SheetDocument>>> = OnceLock::new();
pub(crate) static NEXT: AtomicU64 = AtomicU64::new(1);

fn sheet() -> &'static Mutex<HashMap<u64, SheetDocument>> {
    SHEET.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn str_of(p: *const std::os::raw::c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: caller guarantees a NUL-terminated C string.
    unsafe { std::ffi::CStr::from_ptr(p) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

pub(crate) fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

pub(crate) fn put_str(buf: &mut Vec<u8>, s: &str) {
    put_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

pub(crate) fn release(buf: Vec<u8>, out_ptr: *mut *mut u8, out_len: *mut usize) {
    let mut boxed = buf.into_boxed_slice();
    let ptr = boxed.as_mut_ptr();
    let len = boxed.len();
    std::mem::forget(boxed);
    // SAFETY: caller guaranteed both pointers are writable.
    unsafe {
        *out_ptr = ptr;
        *out_len = len;
    }
}

// ---------------------------------------------------------------------------
// Text saving
// ---------------------------------------------------------------------------

/// Write text to disk, preserving encoding and line endings.
///
/// `line_ending`: 0 none/LF, 1 LF, 2 CRLF, 3 CR. `bom` non-zero writes a BOM.
///
/// # Safety
/// All three pointers must be NUL-terminated C strings.
#[no_mangle]
pub unsafe extern "C" fn onedoc_text_write(
    path_utf8: *const std::os::raw::c_char,
    text_utf8: *const std::os::raw::c_char,
    encoding_utf8: *const std::os::raw::c_char,
    line_ending: i32,
    bom: i32,
) -> i32 {
    guard_code(|| {
        let (Some(path), Some(text)) = (str_of(path_utf8), str_of(text_utf8)) else {
            return Status::NullPointer as i32;
        };
        let encoding = str_of(encoding_utf8).unwrap_or_else(|| "UTF-8".to_string());
        let ending = match line_ending {
            2 => LineEnding::Crlf,
            3 => LineEnding::Cr,
            1 => LineEnding::Lf,
            _ => LineEnding::None,
        };
        match write_text(Path::new(&path), &text, &encoding, ending, bom != 0) {
            Ok(()) => Status::Ok as i32,
            Err(doc_model::DocError::UnsafeSave { .. }) => DocStatus::SaveRefused as i32,
            Err(_) => DocStatus::WriteFailed as i32,
        }
    })
}

// ---------------------------------------------------------------------------
// Spreadsheet
// ---------------------------------------------------------------------------

/// Open an XLSX.
///
/// # Safety
/// `path_utf8` a C string; `out_handle` writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_open(
    path_utf8: *const std::os::raw::c_char,
    out_handle: *mut u64,
) -> i32 {
    guard_code(|| {
        let Some(path) = str_of(path_utf8) else {
            return Status::NullPointer as i32;
        };
        if out_handle.is_null() {
            return Status::NullPointer as i32;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return DocStatus::OpenFailed as i32;
        };
        match SheetDocument::open(&bytes, Limits::default()) {
            Ok(doc) => {
                let h = NEXT.fetch_add(1, Ordering::Relaxed);
                match sheet().lock() {
                    Ok(mut map) => {
                        map.insert(h, doc);
                        // SAFETY: checked non-null above.
                        unsafe { *out_handle = h };
                        Status::Ok as i32
                    }
                    Err(_) => Status::InternalError as i32,
                }
            }
            Err(_) => DocStatus::OpenFailed as i32,
        }
    })
}

/// One sheet's populated cells, packed:
/// ```text
///   u32 sheet count           (so the UI can build tabs from one call)
///   per sheet: length-prefixed name, u32 cell count,
///              u32 used-range rows, u32 used-range cols
///   then, for the requested sheet only:
///   u32 cell count, per cell: u32 row, u32 col, u32 flags,
///                             length-prefixed display text
/// ```
/// `flags` bit0 = has a formula.
///
/// # Safety
/// Out-pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_read(
    handle: u64,
    sheet_index: u32,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        let Ok(map) = sheet().lock() else {
            return Status::InternalError as i32;
        };
        let Some(doc) = map.get(&handle) else {
            return DocStatus::BadHandle as i32;
        };

        let mut buf = Vec::with_capacity(4096);
        put_u32(&mut buf, doc.sheets().len() as u32);
        for s in doc.sheets() {
            put_str(&mut buf, &s.name);
            put_u32(&mut buf, s.cells.len() as u32);
            let (rows, cols) = s
                .used_range()
                .map(|r| (r.end.row + 1, r.end.col + 1))
                .unwrap_or((0, 0));
            put_u32(&mut buf, rows);
            put_u32(&mut buf, cols);
        }

        match doc.sheet(sheet_index as usize) {
            Some(s) => {
                put_u32(&mut buf, s.cells.len() as u32);
                for (&(row, col), cell) in &s.cells {
                    put_u32(&mut buf, row);
                    put_u32(&mut buf, col);
                    // bit0 = has a formula, bit1 = that formula is unevaluated
                    let flags = u32::from(cell.formula.is_some()) | (u32::from(cell.stale) << 1);
                    put_u32(&mut buf, flags);
                    put_str(&mut buf, &s.display(row, col));
                    // The formula source, so the formula bar can show what the
                    // cell actually contains rather than only its result.
                    put_str(&mut buf, cell.formula.as_deref().unwrap_or(""));
                }
            }
            None => put_u32(&mut buf, 0),
        }

        release(buf, out_ptr, out_len);
        Status::Ok as i32
    })
}

/// Set a cell from user-typed text. The core decides whether that is a
/// number, boolean or string, the way a spreadsheet does.
///
/// # Safety
/// `text_utf8` must be a NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_set_cell(
    handle: u64,
    sheet_index: u32,
    row: u32,
    col: u32,
    text_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let Some(text) = str_of(text_utf8) else {
            return Status::NullPointer as i32;
        };
        let Ok(mut map) = sheet().lock() else {
            return Status::InternalError as i32;
        };
        let Some(doc) = map.get_mut(&handle) else {
            return DocStatus::BadHandle as i32;
        };
        // Route through the formula-aware path so a leading `=` creates a
        // real formula and the sheet recalculates.
        match doc.set_cell_input(sheet_index as usize, row, col, &text) {
            Ok(()) => Status::Ok as i32,
            Err(_) => DocStatus::BadArgument as i32,
        }
    })
}

/// The formula-staleness warning, or an empty string.
///
/// # Safety
/// Out-pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_warning(
    handle: u64,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        let Ok(map) = sheet().lock() else {
            return Status::InternalError as i32;
        };
        let Some(doc) = map.get(&handle) else {
            return DocStatus::BadHandle as i32;
        };
        let w = doc.edit_warning().unwrap_or_default();
        release(w.into_bytes(), out_ptr, out_len);
        Status::Ok as i32
    })
}

/// Save to `out_path`.
///
/// # Safety
/// `out_path_utf8` must be a NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_save(
    handle: u64,
    out_path_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let Some(out) = str_of(out_path_utf8) else {
            return Status::NullPointer as i32;
        };
        let Ok(map) = sheet().lock() else {
            return Status::InternalError as i32;
        };
        let Some(doc) = map.get(&handle) else {
            return DocStatus::BadHandle as i32;
        };
        match doc.to_bytes(Limits::default()) {
            Ok(bytes) => match doc_text::write_atomic(Path::new(&out), &bytes) {
                Ok(()) => Status::Ok as i32,
                Err(_) => DocStatus::WriteFailed as i32,
            },
            Err(doc_model::DocError::UnsafeSave { .. }) => DocStatus::SaveRefused as i32,
            Err(_) => DocStatus::WriteFailed as i32,
        }
    })
}

#[no_mangle]
pub extern "C" fn onedoc_xlsx_close(handle: u64) -> i32 {
    guard_code(|| match sheet().lock() {
        Ok(mut map) => {
            if map.remove(&handle).is_some() {
                Status::Ok as i32
            } else {
                DocStatus::BadHandle as i32
            }
        }
        Err(_) => Status::InternalError as i32,
    })
}

// ---------------------------------------------------------------------------
// Creating new documents
// ---------------------------------------------------------------------------

/// Write a new, empty XLSX to `path`.
///
/// `sheet_name` may be null, in which case the sheet is called `Sheet1`.
///
/// The DOCX equivalent lives in [`crate::word::onedoc_docx_create`], next to
/// the rest of the Word surface.
///
/// # Safety
/// Both pointers, when non-null, must be NUL-terminated C strings.
#[no_mangle]
pub unsafe extern "C" fn onedoc_xlsx_create(
    path_utf8: *const std::os::raw::c_char,
    sheet_name_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let Some(path) = str_of(path_utf8) else {
            return Status::NullPointer as i32;
        };
        let name = str_of(sheet_name_utf8).unwrap_or_else(|| "Sheet1".to_string());
        let bytes = doc_sheet::empty_workbook(&name);
        match doc_text::write_atomic(Path::new(&path), &bytes) {
            Ok(()) => Status::Ok as i32,
            Err(_) => DocStatus::WriteFailed as i32,
        }
    })
}

/// Run `f` against an open workbook, or report a bad handle.
///
/// Used by [`crate::sheet_ops`] so the registry and its lock stay private to
/// this module.
pub(crate) fn with_sheet_mut<F>(handle: u64, f: F) -> i32
where
    F: FnOnce(&mut SheetDocument) -> i32,
{
    match sheet().lock() {
        Ok(mut map) => match map.get_mut(&handle) {
            Some(doc) => f(doc),
            None => DocStatus::BadHandle as i32,
        },
        Err(_) => Status::InternalError as i32,
    }
}

/// Read-only counterpart to [`with_sheet_mut`].
pub(crate) fn with_sheet_ref<F>(handle: u64, f: F) -> i32
where
    F: FnOnce(&SheetDocument) -> i32,
{
    match sheet().lock() {
        Ok(map) => match map.get(&handle) {
            Some(doc) => f(doc),
            None => DocStatus::BadHandle as i32,
        },
        Err(_) => Status::InternalError as i32,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::word::{onedoc_docx_blocks, onedoc_docx_close, onedoc_docx_open};
    use doc_io::ZipWriter;
    use std::ffi::CString;

    fn cs(s: &str) -> CString {
        CString::new(s).unwrap()
    }

    fn make_docx() -> Vec<u8> {
        let doc = r#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>
            <w:p><w:r><w:t>Body text</w:t></w:r></w:p>
            </w:body></w:document>"#;
        let mut w = ZipWriter::new();
        w.add("word/document.xml", doc.as_bytes());
        w.add("word/styles.xml", b"<styles/>");
        w.finish()
    }

    fn make_xlsx() -> Vec<u8> {
        let mut w = ZipWriter::new();
        w.add(
            "xl/workbook.xml",
            br#"<workbook xmlns:r="x"><sheets><sheet name="S1" r:id="rId1"/></sheets></workbook>"#,
        );
        w.add(
            "xl/_rels/workbook.xml.rels",
            br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        w.add(
            "xl/worksheets/sheet1.xml",
            br#"<worksheet><sheetData><row r="1"><c r="A1"><v>7</v></c></row></sheetData></worksheet>"#,
        );
        w.finish()
    }

    fn write_temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn read_blob(f: impl FnOnce(*mut *mut u8, *mut usize) -> i32) -> (i32, Vec<u8>) {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        let status = f(&mut ptr, &mut len);
        if status != 0 || ptr.is_null() {
            return (status, Vec::new());
        }
        let out = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
        unsafe { crate::pdf::onedoc_buffer_free(ptr, len) };
        (status, out)
    }

    #[test]
    fn xlsx_open_read_edit_save_round_trip() {
        let src = write_temp("ffi_xlsx_in.xlsx", &make_xlsx());
        let out = std::env::temp_dir().join("ffi_xlsx_out.xlsx");
        let _ = std::fs::remove_file(&out);

        let cpath = cs(&src.to_string_lossy());
        let mut h: u64 = 0;
        assert_eq!(
            unsafe { onedoc_xlsx_open(cpath.as_ptr(), &mut h) },
            Status::Ok as i32
        );

        let (st, blob) = read_blob(|p, l| unsafe { onedoc_xlsx_read(h, 0, p, l) });
        assert_eq!(st, Status::Ok as i32);
        assert_eq!(
            u32::from_le_bytes(blob[0..4].try_into().unwrap()),
            1,
            "one sheet"
        );

        let val = cs("123.5");
        assert_eq!(
            unsafe { onedoc_xlsx_set_cell(h, 0, 0, 0, val.as_ptr()) },
            Status::Ok as i32
        );

        let cout = cs(&out.to_string_lossy());
        assert_eq!(
            unsafe { onedoc_xlsx_save(h, cout.as_ptr()) },
            Status::Ok as i32
        );

        let mut h2: u64 = 0;
        assert_eq!(
            unsafe { onedoc_xlsx_open(cout.as_ptr(), &mut h2) },
            Status::Ok as i32
        );
        let (_, blob2) = read_blob(|p, l| unsafe { onedoc_xlsx_read(h2, 0, p, l) });
        assert!(
            String::from_utf8_lossy(&blob2).contains("123.5"),
            "the edited value must survive"
        );

        onedoc_xlsx_close(h);
        onedoc_xlsx_close(h2);
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn stale_and_forged_handles_are_rejected() {
        let src = write_temp("ffi_docx_stale.docx", &make_docx());
        let cpath = cs(&src.to_string_lossy());
        let mut h: u64 = 0;
        unsafe { onedoc_docx_open(cpath.as_ptr(), &mut h) };
        assert_eq!(onedoc_docx_close(h), Status::Ok as i32);

        assert_eq!(onedoc_docx_close(h), DocStatus::BadHandle as i32);
        assert_eq!(onedoc_xlsx_close(424_242), DocStatus::BadHandle as i32);
        let (st, _) = read_blob(|p, l| unsafe { onedoc_docx_blocks(h, p, l) });
        assert_eq!(st, DocStatus::BadHandle as i32);
        let _ = std::fs::remove_file(src);
    }

    #[test]
    fn handles_are_not_reused_across_types() {
        let d = write_temp("ffi_mix_d.docx", &make_docx());
        let x = write_temp("ffi_mix_x.xlsx", &make_xlsx());
        let cd = cs(&d.to_string_lossy());
        let cx = cs(&x.to_string_lossy());
        let mut hd: u64 = 0;
        let mut hx: u64 = 0;
        unsafe { onedoc_docx_open(cd.as_ptr(), &mut hd) };
        unsafe { onedoc_xlsx_open(cx.as_ptr(), &mut hx) };
        assert_ne!(hd, hx, "the two registries share one counter");

        // A Word handle must not resolve in the sheet registry.
        assert_eq!(onedoc_xlsx_close(hd), DocStatus::BadHandle as i32);
        onedoc_docx_close(hd);
        onedoc_xlsx_close(hx);
        let _ = std::fs::remove_file(d);
        let _ = std::fs::remove_file(x);
    }

    #[test]
    fn opening_a_missing_or_bad_file_reports_open_failed() {
        let missing = cs("Z:/nope/missing_9931.docx");
        let mut h: u64 = 0;
        assert_eq!(
            unsafe { onedoc_docx_open(missing.as_ptr(), &mut h) },
            DocStatus::OpenFailed as i32
        );

        let junk = write_temp("ffi_junk.docx", b"not a zip");
        let cj = cs(&junk.to_string_lossy());
        assert_eq!(
            unsafe { onedoc_docx_open(cj.as_ptr(), &mut h) },
            DocStatus::OpenFailed as i32
        );
        let _ = std::fs::remove_file(junk);
    }

    #[test]
    fn null_pointers_are_rejected() {
        let mut h: u64 = 0;
        assert_eq!(
            unsafe { onedoc_docx_open(std::ptr::null(), &mut h) },
            Status::NullPointer as i32
        );
        let p = cs("x.docx");
        assert_eq!(
            unsafe { onedoc_docx_open(p.as_ptr(), std::ptr::null_mut()) },
            Status::NullPointer as i32
        );
        assert_eq!(
            unsafe {
                onedoc_text_write(std::ptr::null(), std::ptr::null(), std::ptr::null(), 1, 0)
            },
            Status::NullPointer as i32
        );
    }

    #[test]
    fn text_write_round_trips_with_crlf_preserved() {
        let p = std::env::temp_dir().join("ffi_text_write.txt");
        let _ = std::fs::remove_file(&p);
        let cp = cs(&p.to_string_lossy());
        let ct = cs("line1\nline2");
        let ce = cs("UTF-8");
        assert_eq!(
            unsafe { onedoc_text_write(cp.as_ptr(), ct.as_ptr(), ce.as_ptr(), 2, 0) },
            Status::Ok as i32
        );
        assert_eq!(std::fs::read(&p).unwrap(), b"line1\r\nline2");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn text_write_refuses_unmappable_characters() {
        let p = std::env::temp_dir().join("ffi_text_unmappable.txt");
        let _ = std::fs::remove_file(&p);
        let cp = cs(&p.to_string_lossy());
        let ct = cs("नमस्ते");
        let ce = cs("windows-1252");
        assert_eq!(
            unsafe { onedoc_text_write(cp.as_ptr(), ct.as_ptr(), ce.as_ptr(), 1, 0) },
            DocStatus::SaveRefused as i32,
            "silently substituting '?' would corrupt the user's text"
        );
        assert!(!p.exists());
    }

    #[test]
    fn creates_a_new_workbook_that_opens() {
        let p = std::env::temp_dir().join("ffi_new.xlsx");
        let _ = std::fs::remove_file(&p);
        let cp = cs(&p.to_string_lossy());
        let cn = cs("Budget");
        assert_eq!(
            unsafe { onedoc_xlsx_create(cp.as_ptr(), cn.as_ptr()) },
            Status::Ok as i32
        );
        assert!(p.exists());

        let mut h: u64 = 0;
        assert_eq!(
            unsafe { onedoc_xlsx_open(cp.as_ptr(), &mut h) },
            Status::Ok as i32,
            "the file we just wrote must be openable"
        );
        onedoc_xlsx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn create_rejects_a_null_path() {
        assert_eq!(
            unsafe { onedoc_xlsx_create(std::ptr::null(), std::ptr::null()) },
            Status::NullPointer as i32
        );
    }

    #[test]
    fn create_reports_an_unwritable_path() {
        let cp = cs("Z:/definitely/not/real/x.xlsx");
        assert_eq!(
            unsafe { onedoc_xlsx_create(cp.as_ptr(), std::ptr::null()) },
            DocStatus::WriteFailed as i32
        );
    }
}
