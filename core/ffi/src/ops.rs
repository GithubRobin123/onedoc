//! PDF page operations and scanner output on the public C ABI.
//!
//! Plan reference: §7, §12.2 (page tools), §12.3 (scanner).
//!
//! ## Path lists
//!
//! Several operations take or return a list of paths. They are passed as a
//! single **NUL-separated** UTF-8 buffer, because NUL is the one byte a path
//! cannot contain on any supported platform. Newline separation would be
//! simpler to read but is wrong: POSIX paths may contain newlines.

use std::path::{Path, PathBuf};

use doc_pdf::tools::{self, ImagePage};
use doc_scan::{enhance, Enhance, Rgba};

use crate::{guard_code, Status};

/// Operation-specific codes, continuing the numbering in the other modules.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpStatus {
    BadPath = -30,
    OutputExists = -31,
    Failed = -32,
    BadArgument = -33,
}

fn path_of(p: *const std::os::raw::c_char) -> Option<PathBuf> {
    if p.is_null() {
        return None;
    }
    // SAFETY: caller guarantees a NUL-terminated C string.
    unsafe { std::ffi::CStr::from_ptr(p) }
        .to_str()
        .ok()
        .map(PathBuf::from)
}

/// Split a NUL-separated UTF-8 buffer into paths. Empty entries are dropped,
/// so a trailing separator is harmless.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
unsafe fn path_list(ptr: *const u8, len: usize) -> Option<Vec<PathBuf>> {
    if ptr.is_null() || len == 0 {
        return None;
    }
    // SAFETY: caller guarantees the range is readable.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let text = std::str::from_utf8(bytes).ok()?;
    let list: Vec<PathBuf> = text
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    if list.is_empty() {
        None
    } else {
        Some(list)
    }
}

/// Parse a NUL-separated list of decimal page indices (0-based).
///
/// # Safety
/// `ptr` must point to `len` readable bytes, or be null when `len` is 0.
unsafe fn page_list(ptr: *const u8, len: usize) -> Vec<usize> {
    if ptr.is_null() || len == 0 {
        return Vec::new();
    }
    // SAFETY: caller guarantees the range is readable.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes)
        .map(|t| {
            t.split('\0')
                .filter_map(|s| s.parse::<usize>().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn map_result(r: doc_model::DocResult<usize>) -> i32 {
    match r {
        Ok(n) => i32::try_from(n).unwrap_or(i32::MAX),
        Err(doc_model::DocError::UnsafeSave { .. }) => OpStatus::OutputExists as i32,
        Err(doc_model::DocError::Unsupported { .. }) => OpStatus::BadArgument as i32,
        Err(_) => OpStatus::Failed as i32,
    }
}

/// Merge PDFs. `inputs` is a NUL-separated path list. Returns the page count.
///
/// # Safety
/// `inputs` must point to `inputs_len` readable bytes; `out` a C string.
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_merge(
    inputs: *const u8,
    inputs_len: usize,
    out: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let (Some(list), Some(out_path)) = (unsafe { path_list(inputs, inputs_len) }, path_of(out))
        else {
            return OpStatus::BadPath as i32;
        };
        let refs: Vec<&Path> = list.iter().map(PathBuf::as_path).collect();
        map_result(tools::merge(&refs, &out_path))
    })
}

/// Write the given 0-based pages to a new PDF, in the order given.
///
/// # Safety
/// `pages` must point to `pages_len` readable bytes; paths are C strings.
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_extract(
    input: *const std::os::raw::c_char,
    pages: *const u8,
    pages_len: usize,
    out: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let (Some(src), Some(dst)) = (path_of(input), path_of(out)) else {
            return OpStatus::BadPath as i32;
        };
        let list = unsafe { page_list(pages, pages_len) };
        if list.is_empty() {
            return OpStatus::BadArgument as i32;
        }
        map_result(tools::extract_pages(&src, &list, &dst))
    })
}

/// Delete the given 0-based pages, writing the remainder to a new PDF.
///
/// # Safety
/// As [`onedoc_pdf_extract`].
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_delete(
    input: *const std::os::raw::c_char,
    pages: *const u8,
    pages_len: usize,
    out: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let (Some(src), Some(dst)) = (path_of(input), path_of(out)) else {
            return OpStatus::BadPath as i32;
        };
        let list = unsafe { page_list(pages, pages_len) };
        if list.is_empty() {
            return OpStatus::BadArgument as i32;
        }
        map_result(tools::delete_pages(&src, &list, &dst))
    })
}

/// Rotate pages by `quarters` * 90 degrees clockwise. An empty page list
/// rotates every page.
///
/// # Safety
/// As [`onedoc_pdf_extract`].
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_rotate(
    input: *const std::os::raw::c_char,
    pages: *const u8,
    pages_len: usize,
    quarters: i32,
    out: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let (Some(src), Some(dst)) = (path_of(input), path_of(out)) else {
            return OpStatus::BadPath as i32;
        };
        let list = unsafe { page_list(pages, pages_len) };
        map_result(tools::rotate_pages(&src, &list, quarters, &dst))
    })
}

/// Split into one file per page. Returns the page count.
///
/// # Safety
/// All three pointers must be NUL-terminated C strings.
#[no_mangle]
pub unsafe extern "C" fn onedoc_pdf_split(
    input: *const std::os::raw::c_char,
    out_dir: *const std::os::raw::c_char,
    stem: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let (Some(src), Some(dir)) = (path_of(input), path_of(out_dir)) else {
            return OpStatus::BadPath as i32;
        };
        let stem_s = path_of(stem)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "page".to_string());
        match tools::split_all(&src, &dir, &stem_s) {
            Ok(v) => i32::try_from(v.len()).unwrap_or(i32::MAX),
            Err(doc_model::DocError::UnsafeSave { .. }) => OpStatus::OutputExists as i32,
            Err(_) => OpStatus::Failed as i32,
        }
    })
}

// ---------------------------------------------------------------------------
// Scanner
// ---------------------------------------------------------------------------

fn enhance_mode(code: i32) -> Enhance {
    match code {
        1 => Enhance::Auto,
        2 => Enhance::Document,
        3 => Enhance::Grayscale,
        4 => Enhance::BlackWhite,
        _ => Enhance::None,
    }
}

/// Enhance one RGBA image in place-ish: the result is written to a new buffer
/// the caller must release with `onedoc_buffer_free`.
///
/// `mode`: 0 none, 1 auto, 2 document, 3 grayscale, 4 black-and-white.
///
/// # Safety
/// `rgba` must point to `width * height * 4` readable bytes; out-pointers
/// must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_scan_enhance(
    rgba: *const u8,
    width: u32,
    height: u32,
    mode: i32,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if rgba.is_null() || out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return OpStatus::BadArgument as i32;
        };

        // SAFETY: caller guarantees the buffer is this large.
        let src = unsafe { std::slice::from_raw_parts(rgba, expected) };
        let Ok(img) = Rgba::new(width, height, src.to_vec()) else {
            return OpStatus::BadArgument as i32;
        };

        let out = enhance(&img, enhance_mode(mode));
        let mut boxed = out.pixels.into_boxed_slice();
        let ptr = boxed.as_mut_ptr();
        let len = boxed.len();
        std::mem::forget(boxed);
        // SAFETY: checked non-null above.
        unsafe {
            *out_ptr = ptr;
            *out_len = len;
        }
        Status::Ok as i32
    })
}

/// Sharpness score for blur detection. Negative on bad input.
///
/// # Safety
/// `rgba` must point to `width * height * 4` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn onedoc_scan_sharpness(rgba: *const u8, width: u32, height: u32) -> f64 {
    let r = std::panic::catch_unwind(|| {
        if rgba.is_null() {
            return -1.0;
        }
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return -1.0;
        };
        // SAFETY: caller guarantees the buffer is this large.
        let src = unsafe { std::slice::from_raw_parts(rgba, expected) };
        match Rgba::new(width, height, src.to_vec()) {
            Ok(img) => doc_scan::sharpness(&img),
            Err(_) => -1.0,
        }
    });
    r.unwrap_or(-1.0)
}

/// Content bounds for auto-crop. Writes x, y, w, h.
///
/// # Safety
/// `rgba` must point to `width * height * 4` readable bytes; out-pointers
/// must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_scan_content_bounds(
    rgba: *const u8,
    width: u32,
    height: u32,
    out_x: *mut u32,
    out_y: *mut u32,
    out_w: *mut u32,
    out_h: *mut u32,
) -> i32 {
    guard_code(|| {
        if rgba.is_null()
            || out_x.is_null()
            || out_y.is_null()
            || out_w.is_null()
            || out_h.is_null()
        {
            return Status::NullPointer as i32;
        }
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return OpStatus::BadArgument as i32;
        };
        // SAFETY: caller guarantees the buffer is this large.
        let src = unsafe { std::slice::from_raw_parts(rgba, expected) };
        let Ok(img) = Rgba::new(width, height, src.to_vec()) else {
            return OpStatus::BadArgument as i32;
        };
        let (x, y, w, h) = doc_scan::content_bounds(&img, 0);
        // SAFETY: checked non-null above.
        unsafe {
            *out_x = x;
            *out_y = y;
            *out_w = w;
            *out_h = h;
        }
        Status::Ok as i32
    })
}

/// Assemble RGBA pages into a PDF.
///
/// Pages are supplied as one concatenated buffer plus a parallel array of
/// `(width, height)` pairs, so a multi-page scan crosses the boundary once.
///
/// # Safety
/// `pixels` must hold every page's RGBA bytes back to back, matching `dims`
/// (`page_count * 2` `u32`s). `out` must be a NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn onedoc_scan_to_pdf(
    pixels: *const u8,
    pixels_len: usize,
    dims: *const u32,
    page_count: usize,
    dpi: f32,
    out: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        if pixels.is_null() || dims.is_null() || page_count == 0 {
            return Status::NullPointer as i32;
        }
        let Some(out_path) = path_of(out) else {
            return OpStatus::BadPath as i32;
        };

        // SAFETY: caller guarantees dims holds page_count*2 u32s.
        let dims = unsafe { std::slice::from_raw_parts(dims, page_count * 2) };
        // SAFETY: caller guarantees pixels_len readable bytes.
        let all = unsafe { std::slice::from_raw_parts(pixels, pixels_len) };

        let mut pages = Vec::with_capacity(page_count);
        let mut offset = 0usize;
        for i in 0..page_count {
            let (w, h) = (dims[i * 2], dims[i * 2 + 1]);
            let Some(need) = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
            else {
                return OpStatus::BadArgument as i32;
            };
            if offset + need > all.len() {
                // The declared dimensions do not match the buffer. Refuse
                // rather than read past the end.
                return OpStatus::BadArgument as i32;
            }
            pages.push(ImagePage {
                width: w,
                height: h,
                rgba: all[offset..offset + need].to_vec(),
                dpi,
            });
            offset += need;
        }

        map_result(tools::images_to_pdf(&pages, &out_path))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn nul_list(items: &[&str]) -> Vec<u8> {
        items.join("\0").into_bytes()
    }

    #[test]
    fn path_list_splits_on_nul_and_ignores_empties() {
        let buf = nul_list(&["a.pdf", "b.pdf", ""]);
        let list = unsafe { path_list(buf.as_ptr(), buf.len()) }.unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1], PathBuf::from("b.pdf"));
    }

    #[test]
    fn path_list_rejects_empty_input() {
        assert!(unsafe { path_list(std::ptr::null(), 0) }.is_none());
        let empty: Vec<u8> = Vec::new();
        assert!(unsafe { path_list(empty.as_ptr(), 0) }.is_none());
    }

    #[test]
    fn page_list_parses_indices() {
        let buf = nul_list(&["0", "2", "5"]);
        assert_eq!(unsafe { page_list(buf.as_ptr(), buf.len()) }, vec![0, 2, 5]);
    }

    #[test]
    fn page_list_skips_garbage_rather_than_failing() {
        let buf = nul_list(&["0", "nonsense", "3"]);
        assert_eq!(unsafe { page_list(buf.as_ptr(), buf.len()) }, vec![0, 3]);
    }

    #[test]
    fn enhance_round_trips_through_the_boundary() {
        let (w, h) = (8u32, 8u32);
        let src = vec![200u8; (w * h * 4) as usize];
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len = 0usize;
        let status = unsafe { onedoc_scan_enhance(src.as_ptr(), w, h, 3, &mut ptr, &mut len) };
        assert_eq!(status, Status::Ok as i32);
        assert_eq!(len, src.len());
        unsafe { crate::pdf::onedoc_buffer_free(ptr, len) };
    }

    #[test]
    fn enhance_rejects_null_and_bad_dimensions() {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len = 0usize;
        assert_eq!(
            unsafe { onedoc_scan_enhance(std::ptr::null(), 4, 4, 1, &mut ptr, &mut len) },
            Status::NullPointer as i32
        );
        let src = [0u8; 16];
        assert_eq!(
            unsafe { onedoc_scan_enhance(src.as_ptr(), u32::MAX, u32::MAX, 1, &mut ptr, &mut len) },
            OpStatus::BadArgument as i32
        );
    }

    #[test]
    fn sharpness_reports_negative_on_bad_input() {
        assert!(unsafe { onedoc_scan_sharpness(std::ptr::null(), 4, 4) } < 0.0);
    }

    #[test]
    fn scan_to_pdf_refuses_mismatched_dimensions() {
        // Declares a 100x100 page but supplies far fewer bytes. Reading past
        // the end here would be a genuine memory-safety bug, so this is the
        // most important test in the module.
        let pixels = [255u8; 64];
        let dims = [100u32, 100u32];
        let out = std::env::temp_dir().join("ffi_scan_bad.pdf");
        let c = CString::new(out.to_string_lossy().as_bytes()).unwrap();
        let status = unsafe {
            onedoc_scan_to_pdf(
                pixels.as_ptr(),
                pixels.len(),
                dims.as_ptr(),
                1,
                300.0,
                c.as_ptr(),
            )
        };
        assert_eq!(status, OpStatus::BadArgument as i32);
        assert!(!out.exists());
    }

    #[test]
    fn scan_to_pdf_writes_a_real_file() {
        let (w, h) = (40u32, 60u32);
        let pixels = vec![180u8; (w * h * 4) as usize];
        let dims = [w, h];
        let out = std::env::temp_dir().join("ffi_scan_ok.pdf");
        let _ = std::fs::remove_file(&out);
        let c = CString::new(out.to_string_lossy().as_bytes()).unwrap();

        let status = unsafe {
            onedoc_scan_to_pdf(
                pixels.as_ptr(),
                pixels.len(),
                dims.as_ptr(),
                1,
                150.0,
                c.as_ptr(),
            )
        };
        assert_eq!(status, 1, "one page written");
        assert!(out.exists());
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn merge_rejects_a_null_path_list() {
        let c = CString::new("out.pdf").unwrap();
        assert_eq!(
            unsafe { onedoc_pdf_merge(std::ptr::null(), 0, c.as_ptr()) },
            OpStatus::BadPath as i32
        );
    }
}
