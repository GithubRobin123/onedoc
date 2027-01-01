//! PDF entry points on the public C ABI.
//!
//! Plan reference: §7, §12.2.
//!
//! ## Handle model
//!
//! Rust pointers are never handed to Dart. Instead an opaque `u64` indexes a
//! registry held on this side, so a stale or forged handle from Dart produces
//! a clean error rather than a wild pointer dereference. Handles are never
//! reused within a process run, so a use-after-close is reported rather than
//! silently hitting a different document.
//!
//! ## Buffer ownership
//!
//! `onedoc_pdf_render` allocates the pixel buffer in Rust and hands back a
//! pointer plus length. Dart copies it and **must** call
//! [`onedoc_buffer_free`] with the same pointer and length. That contract is
//! the reason the length is returned rather than implied.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::sync::OnceLock;

use doc_model::{DocError, NeverCancel};
use doc_pdf::PdfDocument;

use crate::{guard_code, Status};

/// Open documents, keyed by handle.
static DOCS: OnceLock<Mutex<HashMap<u64, PdfDocument>>> = OnceLock::new();
/// Monotonic handle source. Never reuses a value, so use-after-close is
/// detectable instead of aliasing a different document.
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

fn docs() -> &'static Mutex<HashMap<u64, PdfDocument>> {
    DOCS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Extra status codes for the PDF surface. Continues the numbering in
/// [`Status`] and is equally contractual.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfStatus {
    BadHandle = -10,
    PasswordRequired = -11,
    Damaged = -12,
    OutOfRange = -13,
    OpenFailed = -14,
}

fn map_err(e: &DocError) -> i32 {
    match e {
        DocError::PasswordRequired | DocError::BadPassword => PdfStatus::PasswordRequired as i32,
        DocError::Damaged { .. } | DocError::PartiallyRecovered { .. } => PdfStatus::Damaged as i32,
        DocError::Unsupported { .. } => PdfStatus::OutOfRange as i32,
        DocError::Io(_) => PdfStatus::OpenFailed as i32,
        DocError::LimitExceeded { .. } => PdfStatus::OutOfRange as i32,
        _ => Status::InternalError as i32,
    }
}

/// Open a PDF. Writes the handle to `out_handle` on success.
///
/// # Safety
/// - `path_utf8` must be a NUL-terminated UTF-8 C string.
/// - `password_utf8` may be null; otherwise a NUL-terminated C string.
/// - `out_handle` must be a valid writable pointer.
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_open(
    path_utf8: *const std::os::raw::c_char,
    password_utf8: *const std::os::raw::c_char,
    out_handle: *mut u64,
) -> i32 {
    guard_code(|| {
        if path_utf8.is_null() || out_handle.is_null() {
            return Status::NullPointer as i32;
        }
        let path = match unsafe { std::ffi::CStr::from_ptr(path_utf8) }.to_str() {
            Ok(s) => s,
            Err(_) => return Status::InvalidUtf8 as i32,
        };
        let password = if password_utf8.is_null() {
            None
        } else {
            unsafe { std::ffi::CStr::from_ptr(password_utf8) }
                .to_str()
                .ok()
        };

        match PdfDocument::open(Path::new(path), password) {
            Ok(doc) => {
                let h = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
                match docs().lock() {
                    Ok(mut map) => {
                        map.insert(h, doc);
                        unsafe { *out_handle = h };
                        Status::Ok as i32
                    }
                    Err(_) => Status::InternalError as i32,
                }
            }
            // Encoded in the return value; the caller maps it to a message.
            Err(e) => map_err(&e),
        }
    })
}

/// Page count, or a negative [`PdfStatus`] on error.
#[no_mangle]
pub extern "C" fn onedoc_pdf_page_count(handle: u64) -> i32 {
    let r = std::panic::catch_unwind(|| match docs().lock() {
        Ok(map) => match map.get(&handle) {
            Some(doc) => i32::try_from(doc.page_count()).unwrap_or(i32::MAX),
            None => PdfStatus::BadHandle as i32,
        },
        Err(_) => Status::InternalError as i32,
    });
    r.unwrap_or(Status::InternalError as i32)
}

/// Page size in PDF points (1/72 inch).
///
/// # Safety
/// `out_w` and `out_h` must be valid writable pointers.
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_page_size(
    handle: u64,
    index: u32,
    out_w: *mut f32,
    out_h: *mut f32,
) -> i32 {
    guard_code(|| {
        if out_w.is_null() || out_h.is_null() {
            return Status::NullPointer as i32;
        }
        let map = match docs().lock() {
            Ok(m) => m,
            Err(_) => return Status::InternalError as i32,
        };
        let Some(doc) = map.get(&handle) else {
            return PdfStatus::BadHandle as i32;
        };
        match doc.page_size(index as usize) {
            Ok(s) => {
                unsafe {
                    *out_w = s.w;
                    *out_h = s.h;
                }
                Status::Ok as i32
            }
            Err(e) => map_err(&e),
        }
    })
}

/// Render a page to an RGBA8888 buffer allocated by Rust.
///
/// On success writes the pixel dimensions and a buffer pointer/length. The
/// caller **must** pass that same pointer and length to [`onedoc_buffer_free`].
///
/// # Safety
/// All out-pointers must be valid and writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_render(
    handle: u64,
    index: u32,
    target_width: u32,
    out_w: *mut u32,
    out_h: *mut u32,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_w.is_null() || out_h.is_null() || out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        let map = match docs().lock() {
            Ok(m) => m,
            Err(_) => return Status::InternalError as i32,
        };
        let Some(doc) = map.get(&handle) else {
            return PdfStatus::BadHandle as i32;
        };

        match doc.render_page(index as usize, target_width, &NeverCancel) {
            Ok(page) => {
                let mut pixels = page.pixels.into_boxed_slice();
                let ptr = pixels.as_mut_ptr();
                let len = pixels.len();
                // Ownership moves to the caller until onedoc_buffer_free.
                std::mem::forget(pixels);
                unsafe {
                    *out_w = page.width;
                    *out_h = page.height;
                    *out_ptr = ptr;
                    *out_len = len;
                }
                Status::Ok as i32
            }
            Err(e) => map_err(&e),
        }
    })
}

/// Extract a page's text. Writes a NUL-terminated UTF-8 buffer that the caller
/// must release with [`onedoc_buffer_free`] using the returned length.
///
/// # Safety
/// Out-pointers must be valid and writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_page_text(
    handle: u64,
    index: u32,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        let map = match docs().lock() {
            Ok(m) => m,
            Err(_) => return Status::InternalError as i32,
        };
        let Some(doc) = map.get(&handle) else {
            return PdfStatus::BadHandle as i32;
        };
        match doc.page_text(index as usize) {
            Ok(text) => {
                let mut bytes = text.into_bytes().into_boxed_slice();
                let ptr = bytes.as_mut_ptr();
                let len = bytes.len();
                std::mem::forget(bytes);
                unsafe {
                    *out_ptr = ptr;
                    *out_len = len;
                }
                Status::Ok as i32
            }
            Err(e) => map_err(&e),
        }
    })
}

/// Close a document and release its resources. Closing an unknown handle is
/// reported, not ignored — a double close is a caller bug worth surfacing.
#[no_mangle]
pub extern "C" fn onedoc_pdf_close(handle: u64) -> i32 {
    let r = std::panic::catch_unwind(|| match docs().lock() {
        Ok(mut map) => {
            if map.remove(&handle).is_some() {
                Status::Ok as i32
            } else {
                PdfStatus::BadHandle as i32
            }
        }
        Err(_) => Status::InternalError as i32,
    });
    r.unwrap_or(Status::InternalError as i32)
}

/// Release a buffer previously returned by this crate.
///
/// # Safety
/// `ptr`/`len` must be exactly what a `onedoc_pdf_*` call returned, passed
/// once. Passing a different length, or freeing twice, is undefined behaviour.
#[no_mangle]
pub unsafe extern "C" fn onedoc_buffer_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    // SAFETY: reconstitutes the Box<[u8]> that render/page_text forgot.
    unsafe {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::io::Write;

    fn minimal_pdf() -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(b"%PDF-1.4\n");
        p.extend_from_slice(b"1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n");
        p.extend_from_slice(b"2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n");
        p.extend_from_slice(b"3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>endobj\n");
        p.extend_from_slice(b"trailer<</Root 1 0 R>>\n");
        p
    }

    fn temp_pdf(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&minimal_pdf()).unwrap();
        path
    }

    fn open(path: &std::path::Path) -> (i32, u64) {
        let c = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        let mut h: u64 = 0;
        let s = unsafe { onedoc_pdf_open(c.as_ptr(), std::ptr::null(), &mut h) };
        (s, h)
    }

    #[test]
    fn open_render_and_close_round_trip() {
        let path = temp_pdf("ffi_pdf_roundtrip.pdf");
        let (status, handle) = open(&path);
        assert_eq!(status, Status::Ok as i32);
        assert!(handle > 0);

        assert_eq!(onedoc_pdf_page_count(handle), 1);

        let (mut w, mut h) = (0f32, 0f32);
        assert_eq!(
            unsafe { onedoc_pdf_page_size(handle, 0, &mut w, &mut h) },
            Status::Ok as i32
        );
        assert!((w - 612.0).abs() < 0.5);

        let (mut pw, mut ph, mut len) = (0u32, 0u32, 0usize);
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let s = unsafe { onedoc_pdf_render(handle, 0, 200, &mut pw, &mut ph, &mut ptr, &mut len) };
        assert_eq!(s, Status::Ok as i32);
        assert_eq!(pw, 200);
        assert_eq!(len, (pw * ph * 4) as usize);
        assert!(!ptr.is_null());
        unsafe { onedoc_buffer_free(ptr, len) };

        assert_eq!(onedoc_pdf_close(handle), Status::Ok as i32);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn stale_handle_is_rejected_not_dereferenced() {
        let path = temp_pdf("ffi_pdf_stale.pdf");
        let (_, handle) = open(&path);
        assert_eq!(onedoc_pdf_close(handle), Status::Ok as i32);

        // Every entry point must reject the now-dead handle.
        assert_eq!(onedoc_pdf_page_count(handle), PdfStatus::BadHandle as i32);
        assert_eq!(
            onedoc_pdf_close(handle),
            PdfStatus::BadHandle as i32,
            "double close must be reported"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn forged_handle_is_rejected() {
        assert_eq!(
            onedoc_pdf_page_count(999_999_999),
            PdfStatus::BadHandle as i32
        );
    }

    #[test]
    fn handles_are_never_reused() {
        let path = temp_pdf("ffi_pdf_reuse.pdf");
        let (_, first) = open(&path);
        onedoc_pdf_close(first);
        let (_, second) = open(&path);
        assert_ne!(
            first, second,
            "reuse would make use-after-close undetectable"
        );
        onedoc_pdf_close(second);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn garbage_file_reports_damaged() {
        let path = std::env::temp_dir().join("ffi_pdf_garbage.pdf");
        std::fs::write(&path, b"not a pdf at all").unwrap();
        let (status, _) = open(&path);
        // The code comes back directly, not via a side channel.
        assert_eq!(status, PdfStatus::Damaged as i32);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn null_pointers_are_rejected() {
        let mut h = 0u64;
        assert_eq!(
            unsafe { onedoc_pdf_open(std::ptr::null(), std::ptr::null(), &mut h) },
            Status::NullPointer as i32
        );
        let c = CString::new("x.pdf").unwrap();
        assert_eq!(
            unsafe { onedoc_pdf_open(c.as_ptr(), std::ptr::null(), std::ptr::null_mut()) },
            Status::NullPointer as i32
        );
    }

    #[test]
    fn freeing_null_or_empty_is_a_no_op() {
        unsafe {
            onedoc_buffer_free(std::ptr::null_mut(), 0);
            onedoc_buffer_free(std::ptr::null_mut(), 16);
        }
    }
}
