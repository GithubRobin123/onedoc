//! Raw PDFium FFI declarations.
//!
//! Plan reference: §6.1 (PDFium is the chosen PDF engine), §16.1 rule 5.
//!
//! These are hand-written rather than taken from the `pdfium-render` crate.
//! Two reasons, one accidental and one principled:
//!
//! - **Accidental:** crates.io is firewall-blocked on the development network
//!   (see README, "Known network blocker"), so the crate cannot be fetched.
//! - **Principled:** we want the FFI surface under our own control and
//!   licence-audited. This is ~60 lines against a stable C ABI that has not
//!   changed meaningfully in years, versus a transitive dependency tree.
//!
//! **Calling convention.** `fpdfview.h` defines `FPDF_CALLCONV` as `__stdcall`
//! on Windows and nothing elsewhere. Rust's `extern "system"` is exactly that
//! mapping: `stdcall` on 32-bit Windows, `C` everywhere else. Do **not** change
//! these to `extern "C"` — it would silently break a future 32-bit build.
//!
//! Verified against PDFium build 155.0.8044 (Chromium 8044), whose DLL exports
//! all 467 symbols including every one declared here.

#![allow(non_snake_case, non_camel_case_types)]
// Declared ABI we do not call yet (library teardown, per-char boxes for
// selection geometry). Kept so the binding set is complete and reviewable.
#![allow(dead_code)]

use std::os::raw::{c_char, c_double, c_float, c_int, c_ulong, c_void};

pub type FPDF_DOCUMENT = *mut c_void;
pub type FPDF_PAGE = *mut c_void;
pub type FPDF_BITMAP = *mut c_void;
pub type FPDF_TEXTPAGE = *mut c_void;

// --- bitmap formats (fpdfview.h) ---
/// 4 bytes per pixel: blue, green, red, alpha. Components independent of alpha.
pub const FPDF_BITMAP_BGRA: c_int = 4;

// --- render flags (fpdfview.h) ---
/// Render annotations.
pub const FPDF_ANNOT: c_int = 0x01;
/// Optimise text for LCD subpixel display.
pub const FPDF_LCD_TEXT: c_int = 0x02;
/// Emit RGBA instead of BGRA. Flutter's `decodeImageFromPixels` wants RGBA,
/// so setting this avoids a full-buffer byte swizzle on every page render.
pub const FPDF_REVERSE_BYTE_ORDER: c_int = 0x10;

// --- error codes (fpdfview.h) ---
pub const FPDF_ERR_SUCCESS: c_ulong = 0;
pub const FPDF_ERR_UNKNOWN: c_ulong = 1;
pub const FPDF_ERR_FILE: c_ulong = 2;
pub const FPDF_ERR_FORMAT: c_ulong = 3;
pub const FPDF_ERR_PASSWORD: c_ulong = 4;
pub const FPDF_ERR_SECURITY: c_ulong = 5;
pub const FPDF_ERR_PAGE: c_ulong = 6;

extern "system" {
    pub fn FPDF_InitLibrary();
    pub fn FPDF_DestroyLibrary();
    pub fn FPDF_GetLastError() -> c_ulong;

    /// `file_path` is UTF-8 on every platform PDFium supports.
    pub fn FPDF_LoadDocument(file_path: *const c_char, password: *const c_char) -> FPDF_DOCUMENT;
    pub fn FPDF_CloseDocument(document: FPDF_DOCUMENT);
    pub fn FPDF_GetPageCount(document: FPDF_DOCUMENT) -> c_int;

    pub fn FPDF_LoadPage(document: FPDF_DOCUMENT, page_index: c_int) -> FPDF_PAGE;
    pub fn FPDF_ClosePage(page: FPDF_PAGE);
    pub fn FPDF_GetPageWidthF(page: FPDF_PAGE) -> c_float;
    pub fn FPDF_GetPageHeightF(page: FPDF_PAGE) -> c_float;

    /// `first_scan` may be null, in which case PDFium owns the buffer. We pass
    /// our own so the pixels land straight in a Rust-owned `Vec<u8>`.
    pub fn FPDFBitmap_CreateEx(
        width: c_int,
        height: c_int,
        format: c_int,
        first_scan: *mut c_void,
        stride: c_int,
    ) -> FPDF_BITMAP;
    pub fn FPDFBitmap_FillRect(
        bitmap: FPDF_BITMAP,
        left: c_int,
        top: c_int,
        width: c_int,
        height: c_int,
        color: c_ulong,
    );
    pub fn FPDFBitmap_Destroy(bitmap: FPDF_BITMAP);

    pub fn FPDF_RenderPageBitmap(
        bitmap: FPDF_BITMAP,
        page: FPDF_PAGE,
        start_x: c_int,
        start_y: c_int,
        size_x: c_int,
        size_y: c_int,
        rotate: c_int,
        flags: c_int,
    );

    // --- text extraction: feeds TextIndex for search/selection/a11y (§8) ---
    pub fn FPDFText_LoadPage(page: FPDF_PAGE) -> FPDF_TEXTPAGE;
    pub fn FPDFText_ClosePage(text_page: FPDF_TEXTPAGE);
    pub fn FPDFText_CountChars(text_page: FPDF_TEXTPAGE) -> c_int;
    pub fn FPDFText_GetText(
        text_page: FPDF_TEXTPAGE,
        start_index: c_int,
        count: c_int,
        result: *mut u16,
    ) -> c_int;
    pub fn FPDFText_GetCharBox(
        text_page: FPDF_TEXTPAGE,
        index: c_int,
        left: *mut c_double,
        right: *mut c_double,
        bottom: *mut c_double,
        top: *mut c_double,
    ) -> c_int;

    // --- document manipulation: merge, split, rotate, delete (section 12.2) ---
    pub fn FPDF_CreateNewDocument() -> FPDF_DOCUMENT;
    /// Import pages by 1-based range string, e.g. "1,3,5-7". Null means all.
    pub fn FPDF_ImportPages(
        dest_doc: FPDF_DOCUMENT,
        src_doc: FPDF_DOCUMENT,
        pagerange: *const c_char,
        index: c_int,
    ) -> c_int;
    pub fn FPDFPage_Delete(document: FPDF_DOCUMENT, page_index: c_int);
    pub fn FPDFPage_GetRotation(page: FPDF_PAGE) -> c_int;
    /// 0 = 0deg, 1 = 90deg CW, 2 = 180deg, 3 = 270deg CW.
    pub fn FPDFPage_SetRotation(page: FPDF_PAGE, rotate: c_int);
    pub fn FPDFPage_GenerateContent(page: FPDF_PAGE) -> c_int;
    pub fn FPDF_SaveAsCopy(
        document: FPDF_DOCUMENT,
        file_write: *mut FpdfFileWrite,
        flags: c_ulong,
    ) -> c_int;
}

/// Mirrors `FPDF_FILEWRITE` from `fpdf_save.h`.
///
/// PDFium reads only `version` and `write_block`, then passes the same pointer
/// back to the callback. That lets us append our own field after them and
/// recover the destination buffer inside the callback — the standard C trick
/// for giving a callback context, and the reason field order here is load
/// bearing. **Do not reorder.**
#[repr(C)]
pub struct FpdfFileWrite {
    pub version: c_int,
    pub write_block: Option<
        extern "system" fn(this: *mut FpdfFileWrite, data: *const c_void, size: c_ulong) -> c_int,
    >,
    /// Our context: where the bytes accumulate. Not seen by PDFium.
    ///
    /// Typed as an opaque pointer rather than `*mut Vec<u8>` so the struct is
    /// FFI-safe: a Rust `Vec` has no guaranteed C layout, and declaring one
    /// inside an `extern` block is exactly the sort of thing that works until
    /// the day it does not. `tools.rs` casts it back.
    pub sink: *mut c_void,
}

pub type FPDF_PAGEOBJECT = *mut c_void;

extern "system" {
    // --- building pages from images (scanner output, section 12.3) ---
    /// Width/height are in PDF points (1/72 inch).
    pub fn FPDFPage_New(
        document: FPDF_DOCUMENT,
        page_index: c_int,
        width: c_double,
        height: c_double,
    ) -> FPDF_PAGE;
    pub fn FPDFPageObj_NewImageObj(document: FPDF_DOCUMENT) -> FPDF_PAGEOBJECT;
    pub fn FPDFImageObj_SetBitmap(
        pages: *mut FPDF_PAGE,
        count: c_int,
        image_object: FPDF_PAGEOBJECT,
        bitmap: FPDF_BITMAP,
    ) -> c_int;
    /// Places and scales the object: [a b c d e f] as in PDF's `cm` operator.
    pub fn FPDFPageObj_Transform(
        page_object: FPDF_PAGEOBJECT,
        a: c_double,
        b: c_double,
        c: c_double,
        d: c_double,
        e: c_double,
        f: c_double,
    );
    pub fn FPDFPage_InsertObject(page: FPDF_PAGE, page_obj: FPDF_PAGEOBJECT);
}
