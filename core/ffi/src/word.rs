//! Word editing entry points on the public C ABI.
//!
//! Plan reference: §7, §12.7.
//!
//! Same handle model as [`crate::pdf`]: Dart gets an opaque `u64` into a
//! registry on this side, never a pointer, and handles are never reused so a
//! use-after-close is reported rather than silently hitting another document.
//!
//! ## Why blobs rather than many small calls
//!
//! A word processor reads the whole document to paint one frame and writes a
//! whole paragraph to commit one edit. Both directions therefore cross the
//! boundary as **one length-prefixed blob**, not as a call per paragraph or
//! per run: a 300-page document is one crossing, not fifty thousand.
//!
//! The blob layouts below are a **wire contract** with
//! `apps/client/lib/bridge/core_native.dart`. Every integer is little-endian,
//! every string is a `u32` byte length followed by UTF-8. Changing a layout
//! means changing both sides in the same commit; the tests at the bottom of
//! this file pin the shapes so a one-sided change fails loudly.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use doc_io::Limits;
use doc_word::{
    Align, ListKind, PageSetup, ParaFmt, Run, RunFmt, RunPatch, VertAlign, WordDocument,
};

use crate::docs::{put_str, put_u32, release, str_of, DocStatus, NEXT};
use crate::{guard_code, Status};

static WORD: OnceLock<Mutex<HashMap<u64, WordDocument>>> = OnceLock::new();

fn word() -> &'static Mutex<HashMap<u64, WordDocument>> {
    WORD.get_or_init(|| Mutex::new(HashMap::new()))
}

fn put_i32(buf: &mut Vec<u8>, v: i32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// Run `f` against an open document, mapping a missing handle to `BadHandle`.
fn with_doc<F: FnOnce(&WordDocument) -> i32>(handle: u64, f: F) -> i32 {
    match word().lock() {
        Ok(map) => match map.get(&handle) {
            Some(doc) => f(doc),
            None => DocStatus::BadHandle as i32,
        },
        Err(_) => Status::InternalError as i32,
    }
}

fn with_doc_mut<F: FnOnce(&mut WordDocument) -> i32>(handle: u64, f: F) -> i32 {
    match word().lock() {
        Ok(mut map) => match map.get_mut(&handle) {
            Some(doc) => f(doc),
            None => DocStatus::BadHandle as i32,
        },
        Err(_) => Status::InternalError as i32,
    }
}

/// Map a core error onto a wire status.
fn status_of(e: &doc_model::DocError) -> i32 {
    match e {
        doc_model::DocError::UnsafeSave { .. } => DocStatus::SaveRefused as i32,
        _ => DocStatus::BadArgument as i32,
    }
}

// ---------------------------------------------------------------------------
// Opening and closing
// ---------------------------------------------------------------------------

/// Open a DOCX. Writes the handle to `out_handle`.
///
/// # Safety
/// `path_utf8` a C string; `out_handle` writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_open(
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
        match WordDocument::open(&bytes, Limits::default()) {
            Ok(doc) => {
                let h = NEXT.fetch_add(1, Ordering::Relaxed);
                match word().lock() {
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

#[no_mangle]
pub extern "C" fn onedoc_docx_close(handle: u64) -> i32 {
    guard_code(|| match word().lock() {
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

/// Write a new, empty DOCX to `path`.
///
/// `first_paragraph` may be null for a blank document.
///
/// # Safety
/// Both pointers, when non-null, must be NUL-terminated C strings.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_create(
    path_utf8: *const std::os::raw::c_char,
    first_paragraph_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let Some(path) = str_of(path_utf8) else {
            return Status::NullPointer as i32;
        };
        let first = str_of(first_paragraph_utf8).unwrap_or_default();
        let bytes = doc_word::empty_document(&first);
        match doc_text::write_atomic(Path::new(&path), &bytes) {
            Ok(()) => Status::Ok as i32,
            Err(_) => DocStatus::WriteFailed as i32,
        }
    })
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Every block, packed:
///
/// ```text
/// u32  block count
/// per block:
///   u32 kind            0 paragraph, 1 heading, 2 list item, 3 table cell, 4 picture
///   u32 heading level   1-9, else 0
///   u32 flags           bit 0 complex, bit 1 has picture
///   u32 alignment       0 unset, 1 left, 2 centre, 3 right, 4 justify
///   i32 indent left, indent right, first-line indent      (twips)
///   i32 space before, space after, line spacing           (twips)
///   u32 list kind       0 none, 1 bullet, 2 number
///   u32 list level, u32 table depth
///   str style id
///   i32 picture width, picture height                     (EMU)
///   u32 run count
///   per run:
///     u32 flags         bit 0 bold, 1 italic, 2 underline, 3 strike
///     u32 vertical align  0 baseline, 1 super, 2 sub
///     u32 size in half-points (0 inherits)
///     i32 source run index (-1 for typed text)
///     str font, str colour, str highlight, str text
/// ```
///
/// # Safety
/// Out-pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_blocks(
    handle: u64,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        with_doc(handle, |doc| {
            let blocks = doc.blocks();
            let mut buf = Vec::with_capacity(blocks.len() * 96 + 8);
            put_u32(&mut buf, blocks.len() as u32);

            for b in blocks {
                let (kind, level) = b.kind.code();
                put_u32(&mut buf, kind);
                put_u32(&mut buf, level);
                put_u32(
                    &mut buf,
                    (b.complex as u32) | ((b.image.is_some() as u32) << 1),
                );
                put_u32(&mut buf, b.fmt.align.map(Align::code).unwrap_or(0));
                put_i32(&mut buf, b.fmt.indent_left);
                put_i32(&mut buf, b.fmt.indent_right);
                put_i32(&mut buf, b.fmt.indent_first_line);
                put_i32(&mut buf, b.fmt.space_before);
                put_i32(&mut buf, b.fmt.space_after);
                put_i32(&mut buf, b.fmt.line_spacing);
                put_u32(&mut buf, b.fmt.list.code());
                put_u32(&mut buf, b.fmt.list_level as u32);
                put_u32(&mut buf, b.table_depth as u32);
                put_str(&mut buf, &b.fmt.style_id);

                let (w, h) = b
                    .image
                    .as_ref()
                    .map(|i| (i.width_emu, i.height_emu))
                    .unwrap_or((0, 0));
                put_i32(&mut buf, w.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
                put_i32(&mut buf, h.clamp(i32::MIN as i64, i32::MAX as i64) as i32);

                put_u32(&mut buf, b.runs.len() as u32);
                for r in &b.runs {
                    let flags = (r.fmt.bold as u32)
                        | ((r.fmt.italic as u32) << 1)
                        | ((r.fmt.underline as u32) << 2)
                        | ((r.fmt.strike as u32) << 3);
                    put_u32(&mut buf, flags);
                    put_u32(&mut buf, r.fmt.vert.code());
                    put_u32(&mut buf, r.fmt.size_half_pt);
                    put_i32(&mut buf, r.src);
                    put_str(&mut buf, &r.fmt.font);
                    put_str(&mut buf, &r.fmt.color);
                    put_str(&mut buf, &r.fmt.highlight);
                    put_str(&mut buf, &r.text);
                }
            }
            release(buf, out_ptr, out_len);
            Status::Ok as i32
        })
    })
}

/// Page setup, statistics and edit state, packed:
///
/// ```text
/// i32 page width, height, margin left, right, top, bottom   (twips)
/// u32 flags    bit 0 landscape, 1 dirty, 2 can undo, 3 can redo
/// u32 words, characters, characters without spaces, paragraphs, pictures
/// u64 revision
/// ```
///
/// # Safety
/// Out-pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_status(
    handle: u64,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        with_doc(handle, |doc| {
            let page = doc.page_setup();
            let stats = doc.statistics();
            let mut buf = Vec::with_capacity(64);
            put_i32(&mut buf, page.width);
            put_i32(&mut buf, page.height);
            put_i32(&mut buf, page.margin_left);
            put_i32(&mut buf, page.margin_right);
            put_i32(&mut buf, page.margin_top);
            put_i32(&mut buf, page.margin_bottom);
            put_u32(
                &mut buf,
                (page.landscape as u32)
                    | ((doc.is_dirty() as u32) << 1)
                    | ((doc.can_undo() as u32) << 2)
                    | ((doc.can_redo() as u32) << 3),
            );
            put_u32(&mut buf, stats.words as u32);
            put_u32(&mut buf, stats.characters as u32);
            put_u32(&mut buf, stats.characters_no_spaces as u32);
            put_u32(&mut buf, stats.paragraphs as u32);
            put_u32(&mut buf, stats.images as u32);
            put_u64(&mut buf, doc.revision());
            release(buf, out_ptr, out_len);
            Status::Ok as i32
        })
    })
}

/// The document's own style definitions, packed:
///
/// ```text
/// u32 style count
/// per style:
///   u32 flags           bit 0 quick (gallery) style, 1 the default style
///   u32 heading level   1-9, else 0
///   u32 run flags       bit 0 bold, 1 italic, 2 underline, 3 strike
///   u32 size in half-points (0 inherits)
///   u32 alignment       0 unset, 1 left, 2 centre, 3 right, 4 justify
///   i32 indent left, first-line indent, space before, space after,
///       line spacing                                   (twips)
///   str id, str name, str font, str colour
/// then the document defaults, in the same run/paragraph shape:
///   u32 run flags, u32 size, u32 alignment
///   i32 indent left, first-line indent, space before, space after, line spacing
///   str default style id, str font, str colour
/// ```
///
/// These are read from `word/styles.xml` and never written back — the part is
/// copied through verbatim on save like any other part this crate does not
/// author.
///
/// # Safety
/// Out-pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_styles(
    handle: u64,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        with_doc(handle, |doc| {
            let table = doc.styles();
            let all = table.all();

            let mut buf = Vec::with_capacity(all.len() * 96 + 64);
            put_u32(&mut buf, all.len() as u32);
            for style in &all {
                put_u32(
                    &mut buf,
                    (style.quick as u32) | ((style.default as u32) << 1),
                );
                put_u32(&mut buf, style.heading_level().unwrap_or(0) as u32);
                put_run(&mut buf, &style.run);
                put_para(&mut buf, &style.para);
                put_str(&mut buf, &style.id);
                put_str(&mut buf, &style.name);
                put_str(&mut buf, &style.run.font);
                put_str(&mut buf, &style.run.color);
            }

            put_run(&mut buf, &table.default_run);
            put_para(&mut buf, &table.default_para);
            put_str(&mut buf, &table.default_style);
            put_str(&mut buf, &table.default_run.font);
            put_str(&mut buf, &table.default_run.color);

            release(buf, out_ptr, out_len);
            Status::Ok as i32
        })
    })
}

/// The scalar part of a run format: flags then size.
fn put_run(buf: &mut Vec<u8>, fmt: &RunFmt) {
    put_u32(
        buf,
        (fmt.bold as u32)
            | ((fmt.italic as u32) << 1)
            | ((fmt.underline as u32) << 2)
            | ((fmt.strike as u32) << 3),
    );
    put_u32(buf, fmt.size_half_pt);
}

/// The scalar part of a paragraph format.
fn put_para(buf: &mut Vec<u8>, fmt: &ParaFmt) {
    put_u32(buf, fmt.align.map(Align::code).unwrap_or(0));
    put_i32(buf, fmt.indent_left);
    put_i32(buf, fmt.indent_first_line);
    put_i32(buf, fmt.space_before);
    put_i32(buf, fmt.space_after);
    put_i32(buf, fmt.line_spacing);
}

/// The bytes of the picture in `block`, whether it came from the file or was
/// inserted in this session.
///
/// # Safety
/// Out-pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_image(
    handle: u64,
    block: u32,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        with_doc(handle, |doc| {
            match doc.image_data(block as usize, Limits::default()) {
                Ok(bytes) => {
                    release(bytes, out_ptr, out_len);
                    Status::Ok as i32
                }
                Err(e) => status_of(&e),
            }
        })
    })
}

/// The formatting-loss warning, or an empty string when there is none.
///
/// # Safety
/// Out-pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_warning(
    handle: u64,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard_code(|| {
        if out_ptr.is_null() || out_len.is_null() {
            return Status::NullPointer as i32;
        }
        with_doc(handle, |doc| {
            let w = doc.edit_warning().unwrap_or_default();
            release(w.into_bytes(), out_ptr, out_len);
            Status::Ok as i32
        })
    })
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

/// Replace a block's text, keeping the formatting of its first run.
///
/// # Safety
/// `text_utf8` must be a NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_set_block(
    handle: u64,
    block: u32,
    text_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let Some(text) = str_of(text_utf8) else {
            return Status::NullPointer as i32;
        };
        with_doc_mut(handle, |doc| {
            match doc.set_block_text(block as usize, &text) {
                Ok(()) => Status::Ok as i32,
                Err(e) => status_of(&e),
            }
        })
    })
}

/// Replace a block's content with a packed run list.
///
/// The layout is the per-run part of [`onedoc_docx_blocks`], preceded by a
/// `u32` run count — so the editor can read runs, change them, and hand the
/// same shape back.
///
/// # Safety
/// `blob` must point to `blob_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_set_runs(
    handle: u64,
    block: u32,
    blob: *const u8,
    blob_len: usize,
) -> i32 {
    guard_code(|| {
        if blob.is_null() && blob_len != 0 {
            return Status::NullPointer as i32;
        }
        // SAFETY: caller guarantees `blob_len` readable bytes.
        let bytes = if blob_len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(blob, blob_len) }
        };
        let Some(runs) = decode_runs(bytes) else {
            return DocStatus::BadArgument as i32;
        };
        with_doc_mut(handle, |doc| {
            match doc.set_block_runs(block as usize, runs) {
                Ok(()) => Status::Ok as i32,
                Err(e) => status_of(&e),
            }
        })
    })
}

/// Apply character formatting to the byte range `[start, end)` of a block.
///
/// `mask` says which properties the call actually changes, so a toolbar can
/// toggle bold without also clearing the font:
///
/// ```text
/// bit 0 bold   1 italic   2 underline   3 strike
/// bit 4 vertical align    5 font        6 size    7 colour   8 highlight
/// ```
///
/// `flags` carries the boolean values in bits 0-3. `start == end` formats the
/// whole paragraph, which is what a toolbar does with no selection.
///
/// # Safety
/// The three string pointers, when non-null, must be NUL-terminated.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn onedoc_docx_format_range(
    handle: u64,
    block: u32,
    start: u32,
    end: u32,
    mask: u32,
    flags: u32,
    vert: u32,
    size_half_pt: u32,
    font_utf8: *const std::os::raw::c_char,
    color_utf8: *const std::os::raw::c_char,
    highlight_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let patch = RunPatch {
            bold: (mask & 1 != 0).then_some(flags & 1 != 0),
            italic: (mask & 2 != 0).then_some(flags & 2 != 0),
            underline: (mask & 4 != 0).then_some(flags & 4 != 0),
            strike: (mask & 8 != 0).then_some(flags & 8 != 0),
            vert: (mask & 16 != 0).then(|| VertAlign::from_code(vert)),
            font: (mask & 32 != 0).then(|| str_of(font_utf8).unwrap_or_default()),
            size_half_pt: (mask & 64 != 0).then_some(size_half_pt),
            color: (mask & 128 != 0).then(|| str_of(color_utf8).unwrap_or_default()),
            highlight: (mask & 256 != 0).then(|| str_of(highlight_utf8).unwrap_or_default()),
        };
        with_doc_mut(handle, |doc| {
            match doc.format_range(block as usize, start as usize, end as usize, &patch) {
                Ok(()) => Status::Ok as i32,
                Err(e) => status_of(&e),
            }
        })
    })
}

/// Replace a block's paragraph formatting.
///
/// `style_utf8` may be null or empty to clear the style back to the default.
///
/// # Safety
/// `style_utf8`, when non-null, must be a NUL-terminated C string.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn onedoc_docx_set_para_format(
    handle: u64,
    block: u32,
    align: u32,
    list: u32,
    list_level: u32,
    indent_left: i32,
    indent_right: i32,
    indent_first_line: i32,
    space_before: i32,
    space_after: i32,
    line_spacing: i32,
    style_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let fmt = ParaFmt {
            style_id: str_of(style_utf8).unwrap_or_default(),
            align: Align::from_code(align),
            indent_left,
            indent_right,
            indent_first_line,
            space_before,
            space_after,
            line_spacing,
            list: ListKind::from_code(list),
            list_level: list_level.min(8) as u8,
        };
        with_doc_mut(handle, |doc| {
            match doc.set_paragraph_format(block as usize, fmt) {
                Ok(()) => Status::Ok as i32,
                Err(e) => status_of(&e),
            }
        })
    })
}

/// Insert a paragraph at `at`, where `at == block count` appends.
///
/// # Safety
/// Both string pointers, when non-null, must be NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_insert_paragraph(
    handle: u64,
    at: u32,
    text_utf8: *const std::os::raw::c_char,
    style_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let text = str_of(text_utf8).unwrap_or_default();
        let fmt = ParaFmt {
            style_id: str_of(style_utf8).unwrap_or_default(),
            ..Default::default()
        };
        with_doc_mut(handle, |doc| {
            match doc.insert_paragraph(at as usize, fmt, vec![Run::plain(text.clone())]) {
                Ok(()) => Status::Ok as i32,
                Err(e) => status_of(&e),
            }
        })
    })
}

/// Delete a block. The last remaining block is emptied rather than removed.
#[no_mangle]
pub extern "C" fn onedoc_docx_delete_block(handle: u64, block: u32) -> i32 {
    guard_code(|| {
        with_doc_mut(handle, |doc| match doc.delete_block(block as usize) {
            Ok(()) => Status::Ok as i32,
            Err(e) => status_of(&e),
        })
    })
}

/// Insert a picture as its own paragraph at `at`.
///
/// `width_emu`/`height_emu` may be zero, in which case a sensible display size
/// is chosen. `ext_utf8` is the file extension, with or without its dot.
///
/// # Safety
/// `bytes` must point to `len` readable bytes; `ext_utf8` a C string.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_insert_image(
    handle: u64,
    at: u32,
    bytes: *const u8,
    len: usize,
    ext_utf8: *const std::os::raw::c_char,
    width_emu: i64,
    height_emu: i64,
) -> i32 {
    guard_code(|| {
        if bytes.is_null() || len == 0 {
            return Status::NullPointer as i32;
        }
        let ext = str_of(ext_utf8).unwrap_or_else(|| "png".to_string());
        // SAFETY: caller guarantees `len` readable bytes.
        let data = unsafe { std::slice::from_raw_parts(bytes, len) };
        with_doc_mut(handle, |doc| {
            match doc.insert_image(at as usize, data, &ext, width_emu, height_emu) {
                Ok(()) => Status::Ok as i32,
                Err(e) => status_of(&e),
            }
        })
    })
}

/// Change the page size and margins, in twips.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn onedoc_docx_set_page(
    handle: u64,
    width: i32,
    height: i32,
    margin_left: i32,
    margin_right: i32,
    margin_top: i32,
    margin_bottom: i32,
    landscape: i32,
) -> i32 {
    guard_code(|| {
        with_doc_mut(handle, |doc| {
            doc.set_page_setup(PageSetup {
                width,
                height,
                margin_left,
                margin_right,
                margin_top,
                margin_bottom,
                landscape: landscape != 0,
            });
            Status::Ok as i32
        })
    })
}

/// Replace every occurrence of `needle`. Returns the number replaced, or a
/// negative status.
///
/// # Safety
/// Both string pointers must be NUL-terminated C strings.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_replace_all(
    handle: u64,
    needle_utf8: *const std::os::raw::c_char,
    replacement_utf8: *const std::os::raw::c_char,
    match_case: i32,
) -> i32 {
    guard_code(|| {
        let Some(needle) = str_of(needle_utf8) else {
            return Status::NullPointer as i32;
        };
        let replacement = str_of(replacement_utf8).unwrap_or_default();
        with_doc_mut(handle, |doc| {
            doc.replace_all(&needle, &replacement, match_case != 0)
                .min(i32::MAX as usize) as i32
        })
    })
}

/// Undo the last edit. Returns [`Status::Ok`] when something was undone and
/// [`DocStatus::BadArgument`] when the history is empty.
#[no_mangle]
pub extern "C" fn onedoc_docx_undo(handle: u64) -> i32 {
    guard_code(|| {
        with_doc_mut(handle, |doc| {
            if doc.undo() {
                Status::Ok as i32
            } else {
                DocStatus::BadArgument as i32
            }
        })
    })
}

/// Redo the last undone edit.
#[no_mangle]
pub extern "C" fn onedoc_docx_redo(handle: u64) -> i32 {
    guard_code(|| {
        with_doc_mut(handle, |doc| {
            if doc.redo() {
                Status::Ok as i32
            } else {
                DocStatus::BadArgument as i32
            }
        })
    })
}

/// Save to `out_path`. Returns [`DocStatus::SaveRefused`] when the round-trip
/// gate says the file cannot be reproduced safely (§15.3).
///
/// # Safety
/// `out_path_utf8` must be a NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn onedoc_docx_save(
    handle: u64,
    out_path_utf8: *const std::os::raw::c_char,
) -> i32 {
    guard_code(|| {
        let Some(out) = str_of(out_path_utf8) else {
            return Status::NullPointer as i32;
        };
        with_doc(handle, |doc| match doc.to_bytes(Limits::default()) {
            Ok(bytes) => match doc_text::write_atomic(Path::new(&out), &bytes) {
                Ok(()) => Status::Ok as i32,
                Err(_) => DocStatus::WriteFailed as i32,
            },
            Err(doc_model::DocError::UnsafeSave { .. }) => DocStatus::SaveRefused as i32,
            Err(_) => DocStatus::WriteFailed as i32,
        })
    })
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// Read a packed run list. Returns `None` on any truncation rather than
/// panicking on a slice — the bytes came from another process's memory.
fn decode_runs(bytes: &[u8]) -> Option<Vec<Run>> {
    let mut at = 0usize;

    let u32_at = |at: &mut usize| -> Option<u32> {
        let end = at.checked_add(4)?;
        let v = u32::from_le_bytes(bytes.get(*at..end)?.try_into().ok()?);
        *at = end;
        Some(v)
    };

    let count = u32_at(&mut at)? as usize;
    // A run list longer than the blob could possibly describe is a bad blob,
    // and allocating for it first would be the bug this check prevents.
    if count > bytes.len() {
        return None;
    }

    let mut runs = Vec::with_capacity(count);
    for _ in 0..count {
        let flags = u32_at(&mut at)?;
        let vert = u32_at(&mut at)?;
        let size = u32_at(&mut at)?;
        let src = u32_at(&mut at)? as i32;

        let string_at = |at: &mut usize| -> Option<String> {
            let len = {
                let end = at.checked_add(4)?;
                let v = u32::from_le_bytes(bytes.get(*at..end)?.try_into().ok()?) as usize;
                *at = end;
                v
            };
            let end = at.checked_add(len)?;
            let s = std::str::from_utf8(bytes.get(*at..end)?).ok()?.to_string();
            *at = end;
            Some(s)
        };

        let font = string_at(&mut at)?;
        let color = string_at(&mut at)?;
        let highlight = string_at(&mut at)?;
        let text = string_at(&mut at)?;

        runs.push(Run {
            text,
            fmt: RunFmt {
                bold: flags & 1 != 0,
                italic: flags & 2 != 0,
                underline: flags & 4 != 0,
                strike: flags & 8 != 0,
                vert: VertAlign::from_code(vert),
                font,
                size_half_pt: size,
                color,
                highlight,
            },
            src,
            // Resolved by the core from `src`; never trusted from the wire.
            extra: String::new(),
        });
    }
    Some(runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doc_io::ZipWriter;
    use std::ffi::CString;

    fn cs(s: &str) -> CString {
        CString::new(s).unwrap()
    }

    fn make_docx(body: &str) -> Vec<u8> {
        let document = format!(
            r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
        );
        let mut w = ZipWriter::new();
        w.add(
            "[Content_Types].xml",
            br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
        );
        w.add(
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#,
        );
        w.add("word/document.xml", document.as_bytes());
        w.finish()
    }

    fn sample() -> Vec<u8> {
        make_docx("<w:p><w:r><w:t>Hello</w:t></w:r></w:p><w:p><w:r><w:t>World</w:t></w:r></w:p>")
    }

    fn write_temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn open_temp(name: &str, bytes: &[u8]) -> u64 {
        let path = write_temp(name, bytes);
        let c = cs(path.to_str().unwrap());
        let mut h = 0u64;
        assert_eq!(
            unsafe { onedoc_docx_open(c.as_ptr(), &mut h) },
            Status::Ok as i32
        );
        h
    }

    fn read_blob(f: impl FnOnce(*mut *mut u8, *mut usize) -> i32) -> (i32, Vec<u8>) {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        let status = f(&mut ptr, &mut len);
        if status != Status::Ok as i32 || ptr.is_null() {
            return (status, Vec::new());
        }
        let out = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
        unsafe { crate::pdf::onedoc_buffer_free(ptr, len) };
        (status, out)
    }

    /// Minimal reader mirroring what Dart does, so the wire format is pinned
    /// from both directions.
    struct Reader<'a> {
        bytes: &'a [u8],
        at: usize,
    }

    impl<'a> Reader<'a> {
        fn new(bytes: &'a [u8]) -> Self {
            Self { bytes, at: 0 }
        }
        fn u32(&mut self) -> u32 {
            let v = u32::from_le_bytes(self.bytes[self.at..self.at + 4].try_into().unwrap());
            self.at += 4;
            v
        }
        fn i32(&mut self) -> i32 {
            self.u32() as i32
        }
        fn u64(&mut self) -> u64 {
            let v = u64::from_le_bytes(self.bytes[self.at..self.at + 8].try_into().unwrap());
            self.at += 8;
            v
        }
        fn str(&mut self) -> String {
            let len = self.u32() as usize;
            let s = String::from_utf8(self.bytes[self.at..self.at + len].to_vec()).unwrap();
            self.at += len;
            s
        }
    }

    /// One decoded block, enough to assert on.
    struct BlockView {
        kind: u32,
        level: u32,
        align: u32,
        indent_left: i32,
        list: u32,
        style: String,
        image: (i32, i32),
        runs: Vec<(u32, u32, String, String)>,
    }

    fn read_blocks(handle: u64) -> Vec<BlockView> {
        let (st, blob) = read_blob(|p, l| unsafe { onedoc_docx_blocks(handle, p, l) });
        assert_eq!(st, Status::Ok as i32);
        let mut r = Reader::new(&blob);
        let count = r.u32() as usize;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let kind = r.u32();
            let level = r.u32();
            let _flags = r.u32();
            let align = r.u32();
            let indent_left = r.i32();
            let _indent_right = r.i32();
            let _first = r.i32();
            let _before = r.i32();
            let _after = r.i32();
            let _line = r.i32();
            let list = r.u32();
            let _list_level = r.u32();
            let _depth = r.u32();
            let style = r.str();
            let image = (r.i32(), r.i32());
            let run_count = r.u32() as usize;
            let mut runs = Vec::with_capacity(run_count);
            for _ in 0..run_count {
                let flags = r.u32();
                let _vert = r.u32();
                let size = r.u32();
                let _src = r.i32();
                let font = r.str();
                let _color = r.str();
                let _highlight = r.str();
                let text = r.str();
                runs.push((flags, size, font, text));
            }
            out.push(BlockView {
                kind,
                level,
                align,
                indent_left,
                list,
                style,
                image,
                runs,
            });
        }
        assert_eq!(r.at, blob.len(), "the whole blob must be consumed");
        out
    }

    fn encode_runs(runs: &[(u32, u32, &str, i32, &str)]) -> Vec<u8> {
        // (flags, size, text, src, font)
        let mut buf = Vec::new();
        put_u32(&mut buf, runs.len() as u32);
        for (flags, size, text, src, font) in runs {
            put_u32(&mut buf, *flags);
            put_u32(&mut buf, 0); // vert
            put_u32(&mut buf, *size);
            put_i32(&mut buf, *src);
            put_str(&mut buf, font);
            put_str(&mut buf, ""); // colour
            put_str(&mut buf, ""); // highlight
            put_str(&mut buf, text);
        }
        buf
    }

    #[test]
    fn blocks_carry_formatting_across_the_wire() {
        let h = open_temp(
            "ffi_w_fmt.docx",
            &make_docx(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/><w:jc w:val="center"/><w:ind w:left="720"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="28"/><w:rFonts w:ascii="Georgia"/></w:rPr><w:t>Title</w:t></w:r></w:p>"#,
            ),
        );
        let blocks = read_blocks(h);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind, 1, "heading");
        assert_eq!(blocks[0].level, 2);
        assert_eq!(blocks[0].align, 2, "centre");
        assert_eq!(blocks[0].indent_left, 720);
        assert_eq!(blocks[0].style, "Heading2");
        assert_eq!(blocks[0].runs.len(), 1);
        assert_eq!(blocks[0].runs[0].0 & 1, 1, "bold");
        assert_eq!(blocks[0].runs[0].1, 28);
        assert_eq!(blocks[0].runs[0].2, "Georgia");
        assert_eq!(blocks[0].runs[0].3, "Title");
        onedoc_docx_close(h);
    }

    #[test]
    fn setting_runs_round_trips_through_a_save() {
        let h = open_temp("ffi_w_runs.docx", &sample());
        let blob = encode_runs(&[(1, 32, "Bold bit", -1, "Georgia"), (0, 0, " plain", -1, "")]);
        assert_eq!(
            unsafe { onedoc_docx_set_runs(h, 0, blob.as_ptr(), blob.len()) },
            Status::Ok as i32
        );

        let out = std::env::temp_dir().join("ffi_w_runs_out.docx");
        let cout = cs(out.to_str().unwrap());
        assert_eq!(
            unsafe { onedoc_docx_save(h, cout.as_ptr()) },
            Status::Ok as i32
        );
        onedoc_docx_close(h);

        let mut h2 = 0u64;
        assert_eq!(
            unsafe { onedoc_docx_open(cout.as_ptr(), &mut h2) },
            Status::Ok as i32
        );
        let blocks = read_blocks(h2);
        assert_eq!(blocks[0].runs.len(), 2);
        assert_eq!(blocks[0].runs[0].3, "Bold bit");
        assert_eq!(blocks[0].runs[0].0 & 1, 1, "bold survived the save");
        assert_eq!(blocks[0].runs[0].2, "Georgia");
        assert_eq!(blocks[0].runs[1].0 & 1, 0);
        onedoc_docx_close(h2);
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn a_truncated_run_blob_is_refused_not_a_crash() {
        let h = open_temp("ffi_w_bad.docx", &sample());
        let blob = encode_runs(&[(0, 0, "text", -1, "")]);
        for cut in [1usize, 5, blob.len() - 1] {
            assert_eq!(
                unsafe { onedoc_docx_set_runs(h, 0, blob.as_ptr(), cut) },
                DocStatus::BadArgument as i32,
                "truncating to {cut} bytes must be refused"
            );
        }
        // A count that claims more runs than the blob can hold.
        let mut lying = Vec::new();
        put_u32(&mut lying, u32::MAX);
        assert_eq!(
            unsafe { onedoc_docx_set_runs(h, 0, lying.as_ptr(), lying.len()) },
            DocStatus::BadArgument as i32
        );
        onedoc_docx_close(h);
    }

    #[test]
    fn format_range_applies_only_what_the_mask_selects() {
        let h = open_temp("ffi_w_range.docx", &sample());
        // Bold the first two characters; mask bit 0 only.
        assert_eq!(
            unsafe {
                onedoc_docx_format_range(
                    h,
                    0,
                    0,
                    2,
                    1,
                    1,
                    0,
                    0,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                )
            },
            Status::Ok as i32
        );
        let blocks = read_blocks(h);
        assert_eq!(blocks[0].runs.len(), 2);
        assert_eq!(blocks[0].runs[0].3, "He");
        assert_eq!(blocks[0].runs[0].0 & 1, 1);
        assert_eq!(blocks[0].runs[1].0 & 1, 0);
        assert_eq!(blocks[0].runs[0].2, "", "the font was not in the mask");
        onedoc_docx_close(h);
    }

    #[test]
    fn paragraph_formatting_crosses_the_wire() {
        let h = open_temp("ffi_w_para.docx", &sample());
        let style = cs("Heading1");
        assert_eq!(
            unsafe {
                onedoc_docx_set_para_format(
                    h,
                    0,
                    3,
                    0,
                    0,
                    360,
                    0,
                    -180,
                    120,
                    60,
                    360,
                    style.as_ptr(),
                )
            },
            Status::Ok as i32
        );
        let blocks = read_blocks(h);
        assert_eq!(blocks[0].kind, 1);
        assert_eq!(blocks[0].align, 3, "right");
        assert_eq!(blocks[0].indent_left, 360);
        assert_eq!(blocks[0].style, "Heading1");
        onedoc_docx_close(h);
    }

    #[test]
    fn a_list_reports_its_kind_after_a_save() {
        let h = open_temp("ffi_w_list.docx", &sample());
        assert_eq!(
            unsafe {
                onedoc_docx_set_para_format(h, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, std::ptr::null())
            },
            Status::Ok as i32
        );
        let out = std::env::temp_dir().join("ffi_w_list_out.docx");
        let cout = cs(out.to_str().unwrap());
        assert_eq!(
            unsafe { onedoc_docx_save(h, cout.as_ptr()) },
            Status::Ok as i32
        );
        onedoc_docx_close(h);

        let mut h2 = 0u64;
        unsafe { onedoc_docx_open(cout.as_ptr(), &mut h2) };
        assert_eq!(read_blocks(h2)[0].list, 2, "a numbered list");
        onedoc_docx_close(h2);
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn inserting_and_deleting_paragraphs_changes_the_block_list() {
        let h = open_temp("ffi_w_struct.docx", &sample());
        let text = cs("Inserted");
        assert_eq!(
            unsafe { onedoc_docx_insert_paragraph(h, 1, text.as_ptr(), std::ptr::null()) },
            Status::Ok as i32
        );
        let blocks = read_blocks(h);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1].runs[0].3, "Inserted");

        assert_eq!(onedoc_docx_delete_block(h, 0), Status::Ok as i32);
        let blocks = read_blocks(h);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].runs[0].3, "Inserted");
        onedoc_docx_close(h);
    }

    #[test]
    fn an_out_of_range_block_is_refused() {
        let h = open_temp("ffi_w_range_err.docx", &sample());
        assert_eq!(
            onedoc_docx_delete_block(h, 99),
            DocStatus::BadArgument as i32
        );
        let text = cs("x");
        assert_eq!(
            unsafe { onedoc_docx_set_block(h, 99, text.as_ptr()) },
            DocStatus::BadArgument as i32
        );
        onedoc_docx_close(h);
    }

    #[test]
    fn an_inserted_image_reads_back_byte_for_byte() {
        let h = open_temp("ffi_w_img.docx", &sample());
        let png = b"\x89PNG\r\n\x1a\npretend".to_vec();
        let ext = cs("png");
        assert_eq!(
            unsafe {
                onedoc_docx_insert_image(
                    h,
                    1,
                    png.as_ptr(),
                    png.len(),
                    ext.as_ptr(),
                    914_400,
                    914_400,
                )
            },
            Status::Ok as i32
        );

        let blocks = read_blocks(h);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1].kind, 4, "a picture block");
        assert_eq!(blocks[1].image, (914_400, 914_400));

        let (st, bytes) = read_blob(|p, l| unsafe { onedoc_docx_image(h, 1, p, l) });
        assert_eq!(st, Status::Ok as i32);
        assert_eq!(bytes, png);

        // A block with no picture is an error, not an empty buffer.
        let (st, _) = read_blob(|p, l| unsafe { onedoc_docx_image(h, 0, p, l) });
        assert_eq!(st, DocStatus::BadArgument as i32);
        onedoc_docx_close(h);
    }

    #[test]
    fn inserting_an_empty_image_is_refused() {
        let h = open_temp("ffi_w_img_empty.docx", &sample());
        let ext = cs("png");
        assert_eq!(
            unsafe { onedoc_docx_insert_image(h, 0, std::ptr::null(), 0, ext.as_ptr(), 0, 0) },
            Status::NullPointer as i32
        );
        onedoc_docx_close(h);
    }

    #[test]
    fn status_reports_page_setup_statistics_and_edit_state() {
        let h = open_temp("ffi_w_status.docx", &sample());

        let (st, blob) = read_blob(|p, l| unsafe { onedoc_docx_status(h, p, l) });
        assert_eq!(st, Status::Ok as i32);
        let mut r = Reader::new(&blob);
        assert_eq!(r.i32(), 11906, "page width");
        assert_eq!(r.i32(), 16838);
        assert_eq!(r.i32(), 1440, "left margin");
        r.i32();
        r.i32();
        r.i32();
        let flags = r.u32();
        assert_eq!(flags & 2, 0, "not dirty yet");
        assert_eq!(r.u32(), 2, "two words");
        r.u32();
        r.u32();
        assert_eq!(r.u32(), 2, "two paragraphs");
        assert_eq!(r.u32(), 0, "no pictures");
        let revision = r.u64();
        assert_eq!(revision, 0);
        assert_eq!(r.at, blob.len());

        let text = cs("Changed");
        unsafe { onedoc_docx_set_block(h, 0, text.as_ptr()) };
        let (_, blob) = read_blob(|p, l| unsafe { onedoc_docx_status(h, p, l) });
        let mut r = Reader::new(&blob);
        for _ in 0..6 {
            r.i32();
        }
        let flags = r.u32();
        assert_eq!(flags & 2, 2, "dirty");
        assert_eq!(flags & 4, 4, "and undoable");
        onedoc_docx_close(h);
    }

    #[test]
    fn page_setup_crosses_the_wire() {
        let h = open_temp("ffi_w_page.docx", &sample());
        assert_eq!(
            onedoc_docx_set_page(h, 12240, 15840, 720, 720, 1080, 1080, 0),
            Status::Ok as i32
        );
        let (_, blob) = read_blob(|p, l| unsafe { onedoc_docx_status(h, p, l) });
        let mut r = Reader::new(&blob);
        assert_eq!(r.i32(), 12240);
        assert_eq!(r.i32(), 15840);
        assert_eq!(r.i32(), 720);
        onedoc_docx_close(h);
    }

    #[test]
    fn undo_and_redo_are_reported_honestly() {
        let h = open_temp("ffi_w_undo.docx", &sample());
        assert_eq!(
            onedoc_docx_undo(h),
            DocStatus::BadArgument as i32,
            "nothing to undo yet"
        );

        let text = cs("Changed");
        unsafe { onedoc_docx_set_block(h, 0, text.as_ptr()) };
        assert_eq!(onedoc_docx_undo(h), Status::Ok as i32);
        assert_eq!(read_blocks(h)[0].runs[0].3, "Hello");
        assert_eq!(onedoc_docx_redo(h), Status::Ok as i32);
        assert_eq!(read_blocks(h)[0].runs[0].3, "Changed");
        assert_eq!(onedoc_docx_redo(h), DocStatus::BadArgument as i32);
        onedoc_docx_close(h);
    }

    #[test]
    fn replace_all_returns_the_count() {
        let h = open_temp("ffi_w_replace.docx", &sample());
        let needle = cs("Hello");
        let replacement = cs("Goodbye");
        assert_eq!(
            unsafe { onedoc_docx_replace_all(h, needle.as_ptr(), replacement.as_ptr(), 1) },
            1
        );
        assert_eq!(read_blocks(h)[0].runs[0].3, "Goodbye");
        assert_eq!(
            unsafe { onedoc_docx_replace_all(h, needle.as_ptr(), replacement.as_ptr(), 1) },
            0,
            "no hits left"
        );
        onedoc_docx_close(h);
    }

    #[test]
    fn every_entry_point_rejects_a_stale_handle() {
        let h = open_temp("ffi_w_stale.docx", &sample());
        assert_eq!(onedoc_docx_close(h), Status::Ok as i32);

        assert_eq!(onedoc_docx_close(h), DocStatus::BadHandle as i32);
        assert_eq!(onedoc_docx_undo(h), DocStatus::BadHandle as i32);
        assert_eq!(onedoc_docx_redo(h), DocStatus::BadHandle as i32);
        assert_eq!(onedoc_docx_delete_block(h, 0), DocStatus::BadHandle as i32);
        assert_eq!(
            onedoc_docx_set_page(h, 1, 1, 0, 0, 0, 0, 0),
            DocStatus::BadHandle as i32
        );
        let (st, _) = read_blob(|p, l| unsafe { onedoc_docx_blocks(h, p, l) });
        assert_eq!(st, DocStatus::BadHandle as i32);
        let (st, _) = read_blob(|p, l| unsafe { onedoc_docx_status(h, p, l) });
        assert_eq!(st, DocStatus::BadHandle as i32);
    }

    #[test]
    fn null_pointers_are_rejected() {
        let mut h = 0u64;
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
            unsafe { onedoc_docx_create(std::ptr::null(), std::ptr::null()) },
            Status::NullPointer as i32
        );
    }

    #[test]
    fn opening_a_missing_or_bad_file_reports_open_failed() {
        let missing = cs("Z:/nope/missing_9931.docx");
        let mut h = 0u64;
        assert_eq!(
            unsafe { onedoc_docx_open(missing.as_ptr(), &mut h) },
            DocStatus::OpenFailed as i32
        );

        let junk = write_temp("ffi_w_junk.docx", b"not a zip");
        let cj = cs(junk.to_str().unwrap());
        assert_eq!(
            unsafe { onedoc_docx_open(cj.as_ptr(), &mut h) },
            DocStatus::OpenFailed as i32
        );
    }

    #[test]
    fn a_created_document_opens_and_edits() {
        let p = std::env::temp_dir().join("ffi_w_new.docx");
        let cp = cs(p.to_str().unwrap());
        assert_eq!(
            unsafe { onedoc_docx_create(cp.as_ptr(), std::ptr::null()) },
            Status::Ok as i32
        );
        let mut h = 0u64;
        assert_eq!(
            unsafe { onedoc_docx_open(cp.as_ptr(), &mut h) },
            Status::Ok as i32
        );
        assert_eq!(read_blocks(h).len(), 1);
        onedoc_docx_close(h);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn the_documents_own_styles_cross_the_wire() {
        // A document whose look lives entirely in styles.xml — which is what
        // a real Word document looks like.
        let styles = br#"<?xml version="1.0"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Aptos"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:qFormat/>
<w:pPr><w:outlineLvl w:val="0"/><w:spacing w:before="360"/></w:pPr>
<w:rPr><w:b/><w:color w:val="0F4761"/><w:sz w:val="40"/></w:rPr></w:style>
</w:styles>"#;

        let mut w = ZipWriter::new();
        w.add(
            "[Content_Types].xml",
            br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"></Types>"#,
        );
        w.add(
            "word/document.xml",
            br#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>"#,
        );
        w.add("word/styles.xml", styles);
        let h = open_temp("ffi_w_styles.docx", &w.finish());

        let (st, blob) = read_blob(|p, l| unsafe { onedoc_docx_styles(h, p, l) });
        assert_eq!(st, Status::Ok as i32);

        let mut r = Reader::new(&blob);
        let count = r.u32() as usize;
        assert_eq!(count, 2, "Normal and Heading1");

        // Heading1 sorts first: it is a quick style with an outline level.
        let flags = r.u32();
        assert_eq!(flags & 1, 1, "a gallery style");
        assert_eq!(r.u32(), 1, "heading level 1");
        let run_flags = r.u32();
        assert_eq!(run_flags & 1, 1, "bold");
        assert_eq!(r.u32(), 40, "20pt");
        r.u32(); // alignment
        r.i32(); // indent left
        r.i32(); // first line
        assert_eq!(r.i32(), 360, "space before");
        r.i32();
        r.i32();
        assert_eq!(r.str(), "Heading1");
        assert_eq!(r.str(), "heading 1");
        assert_eq!(r.str(), "Aptos", "the font inherited from docDefaults");
        assert_eq!(r.str(), "0F4761");

        // Skip Normal.
        r.u32();
        r.u32();
        r.u32();
        assert_eq!(r.u32(), 24, "Normal inherits 12pt from docDefaults");
        for _ in 0..6 {
            r.i32();
        }
        assert_eq!(r.str(), "Normal");
        r.str();
        r.str();
        r.str();

        // Then the document defaults.
        r.u32();
        assert_eq!(r.u32(), 24);
        r.u32();
        for _ in 0..5 {
            r.i32();
        }
        assert_eq!(r.str(), "Normal", "the default style id");
        assert_eq!(r.str(), "Aptos");
        r.str();
        assert_eq!(r.at, blob.len(), "the whole blob is consumed");

        onedoc_docx_close(h);
    }

    #[test]
    fn a_document_without_styles_reports_an_empty_table() {
        let h = open_temp("ffi_w_nostyles.docx", &sample());
        let (st, blob) = read_blob(|p, l| unsafe { onedoc_docx_styles(h, p, l) });
        assert_eq!(st, Status::Ok as i32);
        let mut r = Reader::new(&blob);
        assert_eq!(r.u32(), 0, "no styles, and no crash");
        onedoc_docx_close(h);
    }

    #[test]
    fn the_warning_is_empty_before_any_edit() {
        let h = open_temp("ffi_w_warn.docx", &sample());
        let (st, blob) = read_blob(|p, l| unsafe { onedoc_docx_warning(h, p, l) });
        assert_eq!(st, Status::Ok as i32);
        assert!(blob.is_empty());
        onedoc_docx_close(h);
    }
}
