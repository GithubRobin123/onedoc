//! Text and CSV entry points on the public C ABI.
//!
//! Plan reference: §7, §12.5.
//!
//! ## Why a binary blob rather than many small calls
//!
//! A CSV grid is thousands of small strings. Crossing the FFI boundary once
//! per cell would dominate the cost of displaying it. Instead the core packs
//! the whole table into one length-prefixed buffer and Dart unpacks it, so a
//! 10,000-cell view costs one call rather than 10,000.
//!
//! The framing is deliberately trivial (`u32` counts and lengths, UTF-8
//! bytes), because a format that needs a parser on both sides is a format
//! that will eventually disagree with itself.

use std::path::Path;

use doc_text::{parse_csv, read_head, DEFAULT_READ_LIMIT};

use crate::{guard_code, Status};

/// Text-specific codes, continuing the numbering in [`crate::pdf::PdfStatus`].
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextStatus {
    ReadFailed = -20,
    NotUtf8Path = -21,
}

/// Push a `u32` little-endian.
fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// Push a length-prefixed UTF-8 string.
fn put_str(buf: &mut Vec<u8>, s: &str) {
    put_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

/// Hand a buffer to the caller, who must release it with
/// `onedoc_buffer_free`.
fn release(buf: Vec<u8>, out_ptr: *mut *mut u8, out_len: *mut usize) {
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

fn path_from(p: *const std::os::raw::c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: caller guarantees a NUL-terminated C string.
    unsafe { std::ffi::CStr::from_ptr(p) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

/// Read a text file's head and return a packed result.
///
/// Layout:
/// ```text
///   u32  text byte length     followed by that many UTF-8 bytes
///   u32  encoding name length followed by that many UTF-8 bytes
///   u32  flags   bit0 = had BOM, bit1 = truncated
///   u32  line ending  0 none, 1 LF, 2 CRLF, 3 CR
///   u64  total file bytes
/// ```
///
/// # Safety
/// `path_utf8` must be a NUL-terminated C string; out-pointers writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_text_read(
    path_utf8: *const std::os::raw::c_char,
    limit: usize,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        let Some(path) = path_from(path_utf8) else {
            return TextStatus::NotUtf8Path as i32;
        };

        let limit = if limit == 0 {
            DEFAULT_READ_LIMIT
        } else {
            limit
        };
        let decoded = match read_head(Path::new(&path), limit) {
            Ok(d) => d,
            Err(_) => return TextStatus::ReadFailed as i32,
        };

        let mut buf = Vec::with_capacity(decoded.text.len() + 64);
        put_str(&mut buf, &decoded.text);
        put_str(&mut buf, decoded.encoding);
        let flags = (decoded.had_bom as u32) | ((decoded.truncated as u32) << 1);
        put_u32(&mut buf, flags);
        put_u32(
            &mut buf,
            match decoded.line_ending {
                doc_text::LineEnding::None => 0,
                doc_text::LineEnding::Lf => 1,
                doc_text::LineEnding::Crlf => 2,
                doc_text::LineEnding::Cr => 3,
            },
        );
        buf.extend_from_slice(&decoded.total_bytes.to_le_bytes());

        release(buf, out_ptr, out_len);
        Status::Ok as i32
    })
}

/// Read a CSV/TSV file and return the parsed grid, packed.
///
/// Layout:
/// ```text
///   u32  delimiter as a Unicode scalar
///   u32  flags   bit0 = ragged, bit1 = truncated source
///   u32  column count
///   u32  row count
///   per row:  u32 field count, then per field: u32 byte length + UTF-8 bytes
/// ```
///
/// # Safety
/// `path_utf8` must be a NUL-terminated C string; out-pointers writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_csv_read(
    path_utf8: *const std::os::raw::c_char,
    limit: usize,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        let Some(path) = path_from(path_utf8) else {
            return TextStatus::NotUtf8Path as i32;
        };

        // CSV needs a bigger default than a text preview: a grid is only
        // useful if enough rows are present to scroll.
        let limit = if limit == 0 { 8 * 1024 * 1024 } else { limit };
        let decoded = match read_head(Path::new(&path), limit) {
            Ok(d) => d,
            Err(_) => return TextStatus::ReadFailed as i32,
        };

        // A truncated read can cut the final row mid-line. Drop it rather
        // than showing a row that is silently missing its tail.
        let mut text = decoded.text;
        if decoded.truncated {
            if let Some(last_newline) = text.rfind('\n') {
                text.truncate(last_newline + 1);
            }
        }

        let table = parse_csv(&text, None);

        let mut buf = Vec::with_capacity(text.len() + table.rows.len() * 8 + 32);
        put_u32(&mut buf, table.delimiter as u32);
        let flags = (table.ragged as u32) | ((decoded.truncated as u32) << 1);
        put_u32(&mut buf, flags);
        put_u32(&mut buf, table.columns as u32);
        put_u32(&mut buf, table.rows.len() as u32);
        for row in &table.rows {
            put_u32(&mut buf, row.len() as u32);
            for field in row {
                put_str(&mut buf, field);
            }
        }

        release(buf, out_ptr, out_len);
        Status::Ok as i32
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    struct Reader<'a> {
        b: &'a [u8],
        at: usize,
    }
    impl<'a> Reader<'a> {
        fn u32(&mut self) -> u32 {
            let v = u32::from_le_bytes(self.b[self.at..self.at + 4].try_into().unwrap());
            self.at += 4;
            v
        }
        fn u64(&mut self) -> u64 {
            let v = u64::from_le_bytes(self.b[self.at..self.at + 8].try_into().unwrap());
            self.at += 8;
            v
        }
        fn s(&mut self) -> String {
            let n = self.u32() as usize;
            let s = String::from_utf8_lossy(&self.b[self.at..self.at + n]).into_owned();
            self.at += n;
            s
        }
    }

    fn call_text(path: &std::path::Path) -> (i32, Vec<u8>) {
        let c = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        let status = unsafe { onedoc_text_read(c.as_ptr(), 0, &mut ptr, &mut len) };
        if status != 0 {
            return (status, Vec::new());
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
        unsafe { crate::pdf::onedoc_buffer_free(ptr, len) };
        (status, bytes)
    }

    fn call_csv(path: &std::path::Path) -> (i32, Vec<u8>) {
        let c = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        let status = unsafe { onedoc_csv_read(c.as_ptr(), 0, &mut ptr, &mut len) };
        if status != 0 {
            return (status, Vec::new());
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
        unsafe { crate::pdf::onedoc_buffer_free(ptr, len) };
        (status, bytes)
    }

    #[test]
    fn text_round_trips_through_the_boundary() {
        let p = std::env::temp_dir().join("ffi_text_rt.txt");
        std::fs::write(&p, "hello\r\nworld\r\n").unwrap();

        let (status, bytes) = call_text(&p);
        assert_eq!(status, Status::Ok as i32);

        let mut r = Reader { b: &bytes, at: 0 };
        assert_eq!(r.s(), "hello\r\nworld\r\n");
        assert_eq!(r.s(), "UTF-8");
        assert_eq!(r.u32(), 0, "no BOM, not truncated");
        assert_eq!(r.u32(), 2, "CRLF");
        assert_eq!(r.u64(), 14);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn csv_round_trips_with_correct_shape() {
        let p = std::env::temp_dir().join("ffi_csv_rt.csv");
        std::fs::write(&p, "a,b,c\n1,2,3\n\"x,y\",5,6\n").unwrap();

        let (status, bytes) = call_csv(&p);
        assert_eq!(status, Status::Ok as i32);

        let mut r = Reader { b: &bytes, at: 0 };
        assert_eq!(char::from_u32(r.u32()).unwrap(), ',');
        assert_eq!(r.u32(), 0, "not ragged");
        assert_eq!(r.u32(), 3, "3 columns");
        let rows = r.u32();
        assert_eq!(rows, 3);

        let mut grid = Vec::new();
        for _ in 0..rows {
            let n = r.u32();
            grid.push((0..n).map(|_| r.s()).collect::<Vec<_>>());
        }
        assert_eq!(grid[0], vec!["a", "b", "c"]);
        assert_eq!(grid[2][0], "x,y", "quoted comma must survive the boundary");
        assert_eq!(
            r.at,
            bytes.len(),
            "the whole buffer must be consumed exactly"
        );
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn missing_file_reports_read_failed() {
        let p = std::env::temp_dir().join("ffi_text_missing_8823.txt");
        let (status, _) = call_text(&p);
        assert_eq!(status, TextStatus::ReadFailed as i32);
    }

    #[test]
    fn null_pointers_are_rejected() {
        let c = CString::new("x.txt").unwrap();
        assert_eq!(
            unsafe { onedoc_text_read(c.as_ptr(), 0, std::ptr::null_mut(), std::ptr::null_mut()) },
            Status::NullPointer as i32
        );
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len = 0usize;
        assert_eq!(
            unsafe { onedoc_text_read(std::ptr::null(), 0, &mut ptr, &mut len) },
            TextStatus::NotUtf8Path as i32
        );
    }

    #[test]
    fn empty_file_is_valid() {
        let p = std::env::temp_dir().join("ffi_text_empty.txt");
        std::fs::write(&p, "").unwrap();
        let (status, bytes) = call_text(&p);
        assert_eq!(status, Status::Ok as i32);
        let mut r = Reader { b: &bytes, at: 0 };
        assert_eq!(r.s(), "");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn tab_separated_is_detected() {
        let p = std::env::temp_dir().join("ffi_csv_tsv.tsv");
        std::fs::write(&p, "a\tb\n1\t2\n").unwrap();
        let (_, bytes) = call_csv(&p);
        let mut r = Reader { b: &bytes, at: 0 };
        assert_eq!(char::from_u32(r.u32()).unwrap(), '\t');
        let _ = std::fs::remove_file(p);
    }
}
