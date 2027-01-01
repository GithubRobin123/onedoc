//! PDF page operations: merge, split, extract, rotate, delete, reorder.
//!
//! Plan reference: §12.2 — *"Treat 'PDF annotation and page operations' as an
//! early milestone and advanced object-level PDF editing as a later
//! engineering project."* This is that early milestone.
//!
//! Every operation here builds a **new** document and writes it to a new file.
//! Nothing edits in place. That is deliberate: §15.3's save gate does not yet
//! exist for PDF, and until it does, refusing to overwrite is the only way to
//! keep the "never corrupt" promise honest.

use std::ffi::CString;
use std::os::raw::{c_int, c_ulong, c_void};
use std::path::Path;

use doc_model::{DocError, DocResult};

use crate::sys;
use crate::{library, PdfDocument};

/// Page rotation, in 90-degree steps clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    None,
    Cw90,
    Cw180,
    Cw270,
}

impl Rotation {
    fn to_pdfium(self) -> c_int {
        match self {
            Rotation::None => 0,
            Rotation::Cw90 => 1,
            Rotation::Cw180 => 2,
            Rotation::Cw270 => 3,
        }
    }

    fn from_pdfium(v: c_int) -> Rotation {
        match v.rem_euclid(4) {
            1 => Rotation::Cw90,
            2 => Rotation::Cw180,
            3 => Rotation::Cw270,
            _ => Rotation::None,
        }
    }

    /// Add a quarter turn, wrapping. Used by the "rotate right" button.
    pub fn turned(self, quarters: i32) -> Rotation {
        Rotation::from_pdfium(self.to_pdfium() + quarters)
    }
}

/// The callback PDFium drives while serialising a document.
extern "system" fn write_block(
    this: *mut sys::FpdfFileWrite,
    data: *const c_void,
    size: c_ulong,
) -> c_int {
    if this.is_null() || data.is_null() || size == 0 {
        // Zero-size writes are legal and mean "nothing to do", not failure.
        return 1;
    }
    // SAFETY: PDFium hands back exactly the pointer we gave it, whose `sink`
    // field points at a Vec that outlives the save call.
    unsafe {
        let sink = (*this).sink.cast::<Vec<u8>>();
        if sink.is_null() {
            return 0;
        }
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), size as usize);
        (*sink).extend_from_slice(bytes);
    }
    1
}

/// A document being assembled. Dropped safely even on an early return.
struct NewDoc(sys::FPDF_DOCUMENT);

impl NewDoc {
    /// Caller must hold the library lock.
    fn create() -> DocResult<Self> {
        // SAFETY: lock held by the caller.
        let h = unsafe { sys::FPDF_CreateNewDocument() };
        if h.is_null() {
            return Err(DocError::Internal(
                "PDFium could not create a document".into(),
            ));
        }
        Ok(NewDoc(h))
    }

    /// Serialise to bytes. Caller must hold the library lock.
    fn to_bytes(&self) -> DocResult<Vec<u8>> {
        let mut sink: Vec<u8> = Vec::new();
        let mut writer = sys::FpdfFileWrite {
            version: 1,
            write_block: Some(write_block),
            sink: (&mut sink as *mut Vec<u8>).cast::<c_void>(),
        };
        // SAFETY: writer lives across the call; lock held by the caller.
        let ok = unsafe { sys::FPDF_SaveAsCopy(self.0, &mut writer, 0) };
        if ok == 0 {
            return Err(DocError::Internal(
                "PDFium failed to serialise the document".into(),
            ));
        }
        if sink.is_empty() {
            return Err(DocError::Internal(
                "PDFium produced an empty document".into(),
            ));
        }
        Ok(sink)
    }
}

impl Drop for NewDoc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: handle came from FPDF_CreateNewDocument, closed once.
            unsafe { sys::FPDF_CloseDocument(self.0) };
        }
    }
}

/// Format a 0-based page list as PDFium's 1-based range string.
fn range_string(pages: &[usize]) -> String {
    pages
        .iter()
        .map(|p| (p + 1).to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// Refuse to clobber an existing file.
///
/// Rule from §15.3: we do not overwrite documents we did not create in this
/// operation. Silently replacing a user's file is the failure mode the whole
/// round-trip-safety design exists to prevent.
fn ensure_writable(out: &Path) -> DocResult<()> {
    if out.exists() {
        return Err(DocError::UnsafeSave {
            reason: format!("{} already exists", out.display()),
        });
    }
    Ok(())
}

fn write_out(out: &Path, bytes: &[u8]) -> DocResult<()> {
    // Write to a sibling temp file, then rename: a crash mid-write must not
    // leave a truncated PDF where the user expects a whole one (§15.3).
    let tmp = out.with_extension("onedoc-partial");
    std::fs::write(&tmp, bytes).map_err(|e| DocError::Io(e.to_string()))?;
    std::fs::rename(&tmp, out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        DocError::Io(e.to_string())
    })
}

/// Merge several PDFs into one, in the order given.
pub fn merge(inputs: &[&Path], out: &Path) -> DocResult<usize> {
    if inputs.is_empty() {
        return Err(DocError::Unsupported {
            what: "merge needs at least one input".into(),
        });
    }
    ensure_writable(out)?;

    // Open sources first so a bad input fails before we create anything.
    let docs: Vec<PdfDocument> = inputs
        .iter()
        .map(|p| PdfDocument::open(p, None))
        .collect::<DocResult<Vec<_>>>()?;

    let guard = library()
        .lock()
        .map_err(|_| DocError::Internal("PDFium lock poisoned".into()))?;

    let dest = NewDoc::create()?;
    let mut total = 0usize;
    for doc in &docs {
        // Null range means "all pages". Insert at the current end.
        // SAFETY: both handles valid; lock held.
        let ok = unsafe {
            sys::FPDF_ImportPages(dest.0, doc.raw_handle(), std::ptr::null(), total as c_int)
        };
        if ok == 0 {
            return Err(DocError::Damaged {
                detail: "PDFium refused to import pages from one of the inputs".into(),
            });
        }
        total += doc.page_count();
    }

    let bytes = dest.to_bytes()?;
    drop(guard);
    write_out(out, &bytes)?;
    Ok(total)
}

/// Write the given 0-based pages to a new document, in the order given.
///
/// This is the single primitive behind split, extract and reorder.
pub fn extract_pages(input: &Path, pages: &[usize], out: &Path) -> DocResult<usize> {
    if pages.is_empty() {
        return Err(DocError::Unsupported {
            what: "no pages selected".into(),
        });
    }
    ensure_writable(out)?;

    let src = PdfDocument::open(input, None)?;
    if let Some(&bad) = pages.iter().find(|&&p| p >= src.page_count()) {
        return Err(DocError::Unsupported {
            what: format!("page {} of {}", bad + 1, src.page_count()),
        });
    }

    let range = CString::new(range_string(pages))
        .map_err(|_| DocError::Internal("page range contained a NUL".into()))?;

    let guard = library()
        .lock()
        .map_err(|_| DocError::Internal("PDFium lock poisoned".into()))?;

    let dest = NewDoc::create()?;
    // SAFETY: handles valid, range is a NUL-terminated C string; lock held.
    let ok = unsafe { sys::FPDF_ImportPages(dest.0, src.raw_handle(), range.as_ptr(), 0) };
    if ok == 0 {
        return Err(DocError::Damaged {
            detail: "PDFium refused the page range".into(),
        });
    }

    let bytes = dest.to_bytes()?;
    drop(guard);
    write_out(out, &bytes)?;
    Ok(pages.len())
}

/// Delete pages, writing the remainder to a new document.
pub fn delete_pages(input: &Path, remove: &[usize], out: &Path) -> DocResult<usize> {
    let src = PdfDocument::open(input, None)?;
    let keep: Vec<usize> = (0..src.page_count())
        .filter(|p| !remove.contains(p))
        .collect();
    if keep.is_empty() {
        return Err(DocError::Unsupported {
            what: "deleting every page would leave an empty document".into(),
        });
    }
    drop(src);
    extract_pages(input, &keep, out)
}

/// Rotate selected pages (or all, when `pages` is empty) and write a new file.
pub fn rotate_pages(input: &Path, pages: &[usize], quarters: i32, out: &Path) -> DocResult<usize> {
    ensure_writable(out)?;
    let src = PdfDocument::open(input, None)?;
    let count = src.page_count();

    let targets: Vec<usize> = if pages.is_empty() {
        (0..count).collect()
    } else {
        pages.to_vec()
    };
    if let Some(&bad) = targets.iter().find(|&&p| p >= count) {
        return Err(DocError::Unsupported {
            what: format!("page {} of {count}", bad + 1),
        });
    }

    let guard = library()
        .lock()
        .map_err(|_| DocError::Internal("PDFium lock poisoned".into()))?;

    // Copy everything into a new document, then rotate there. Rotating the
    // source would mutate a file we promised not to touch.
    let dest = NewDoc::create()?;
    // SAFETY: handles valid; null range means all pages; lock held.
    let ok = unsafe { sys::FPDF_ImportPages(dest.0, src.raw_handle(), std::ptr::null(), 0) };
    if ok == 0 {
        return Err(DocError::Damaged {
            detail: "could not copy pages for rotation".into(),
        });
    }

    for &p in &targets {
        // SAFETY: index checked above; lock held.
        let page = unsafe { sys::FPDF_LoadPage(dest.0, p as c_int) };
        if page.is_null() {
            continue; // a page we cannot load is left unrotated, not fatal
        }
        // SAFETY: page non-null; lock held.
        unsafe {
            let current = sys::FPDFPage_GetRotation(page);
            let next = Rotation::from_pdfium(current).turned(quarters);
            sys::FPDFPage_SetRotation(page, next.to_pdfium());
            sys::FPDFPage_GenerateContent(page);
            sys::FPDF_ClosePage(page);
        }
    }

    let bytes = dest.to_bytes()?;
    drop(guard);
    write_out(out, &bytes)?;
    Ok(targets.len())
}

/// Split into one file per page. Returns the paths written.
pub fn split_all(input: &Path, out_dir: &Path, stem: &str) -> DocResult<Vec<std::path::PathBuf>> {
    let count = PdfDocument::open(input, None)?.page_count();
    std::fs::create_dir_all(out_dir).map_err(|e| DocError::Io(e.to_string()))?;

    let width = count.to_string().len();
    let mut written = Vec::with_capacity(count);
    for p in 0..count {
        let name = format!("{stem}_p{:0width$}.pdf", p + 1, width = width);
        let path = out_dir.join(name);
        extract_pages(input, &[p], &path)?;
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn multipage_pdf(pages: usize) -> Vec<u8> {
        // Build a tiny but structurally real multi-page PDF.
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i)).collect();
        let mut p = String::from("%PDF-1.4\n");
        p.push_str("1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n");
        p.push_str(&format!(
            "2 0 obj<</Type/Pages/Kids[{}]/Count {}>>endobj\n",
            kids.join(" "),
            pages
        ));
        for i in 0..pages {
            p.push_str(&format!(
                "{} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>endobj\n",
                3 + i
            ));
        }
        p.push_str("trailer<</Root 1 0 R>>\n");
        p.into_bytes()
    }

    fn temp(name: &str, pages: usize) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&path);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&multipage_pdf(pages)).unwrap();
        path
    }

    fn out(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn merges_two_documents() {
        let a = temp("tools_merge_a.pdf", 2);
        let b = temp("tools_merge_b.pdf", 3);
        let o = out("tools_merged.pdf");

        let total = merge(&[&a, &b], &o).expect("merge");
        assert_eq!(total, 5);

        let merged = PdfDocument::open(&o, None).expect("reopen merged");
        assert_eq!(merged.page_count(), 5, "merged output must reopen cleanly");

        for p in [a, b, o] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn extracts_a_subset_in_the_requested_order() {
        let src = temp("tools_extract.pdf", 5);
        let o = out("tools_extracted.pdf");
        let n = extract_pages(&src, &[3, 0, 1], &o).expect("extract");
        assert_eq!(n, 3);
        assert_eq!(PdfDocument::open(&o, None).unwrap().page_count(), 3);
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn deletes_pages() {
        let src = temp("tools_delete.pdf", 4);
        let o = out("tools_deleted.pdf");
        let kept = delete_pages(&src, &[1, 2], &o).expect("delete");
        assert_eq!(kept, 2);
        assert_eq!(PdfDocument::open(&o, None).unwrap().page_count(), 2);
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn refuses_to_delete_every_page() {
        let src = temp("tools_delete_all.pdf", 2);
        let o = out("tools_deleted_all.pdf");
        let err = delete_pages(&src, &[0, 1], &o).unwrap_err();
        assert!(matches!(err, DocError::Unsupported { .. }), "got {err:?}");
        assert!(!o.exists(), "nothing should have been written");
        let _ = std::fs::remove_file(src);
    }

    #[test]
    fn rotates_and_the_result_reopens() {
        let src = temp("tools_rotate.pdf", 2);
        let o = out("tools_rotated.pdf");
        let n = rotate_pages(&src, &[], 1, &o).expect("rotate all");
        assert_eq!(n, 2);
        assert_eq!(PdfDocument::open(&o, None).unwrap().page_count(), 2);
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn splits_into_one_file_per_page() {
        let src = temp("tools_split.pdf", 3);
        let dir = std::env::temp_dir().join("onedoc_split_test");
        let _ = std::fs::remove_dir_all(&dir);

        let files = split_all(&src, &dir, "doc").expect("split");
        assert_eq!(files.len(), 3);
        for f in &files {
            assert!(f.exists(), "{} missing", f.display());
            assert_eq!(PdfDocument::open(f, None).unwrap().page_count(), 1);
        }
        // Zero-padded so a 10+ page split sorts correctly in a file manager.
        assert!(files[0].to_string_lossy().contains("_p1.pdf"));

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(src);
    }

    #[test]
    fn refuses_to_overwrite_an_existing_file() {
        let src = temp("tools_clobber_src.pdf", 1);
        let o = out("tools_clobber_out.pdf");
        std::fs::write(&o, b"precious existing data").unwrap();

        let err = extract_pages(&src, &[0], &o).unwrap_err();
        assert!(matches!(err, DocError::UnsafeSave { .. }), "got {err:?}");
        assert_eq!(
            std::fs::read(&o).unwrap(),
            b"precious existing data",
            "the existing file must be untouched"
        );
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn out_of_range_page_is_rejected_before_writing() {
        let src = temp("tools_range.pdf", 2);
        let o = out("tools_range_out.pdf");
        assert!(extract_pages(&src, &[0, 9], &o).is_err());
        assert!(!o.exists(), "no partial output on failure");
        let _ = std::fs::remove_file(src);
    }

    #[test]
    fn no_partial_file_is_left_behind() {
        let src = temp("tools_partial.pdf", 1);
        let o = out("tools_partial_out.pdf");
        extract_pages(&src, &[0], &o).unwrap();
        let stray = o.with_extension("onedoc-partial");
        assert!(!stray.exists(), "temp file must be renamed, not left");
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn rotation_wraps_correctly() {
        assert_eq!(Rotation::None.turned(1), Rotation::Cw90);
        assert_eq!(Rotation::Cw270.turned(1), Rotation::None);
        assert_eq!(Rotation::None.turned(-1), Rotation::Cw270);
        assert_eq!(Rotation::Cw90.turned(4), Rotation::Cw90);
    }

    #[test]
    fn range_string_is_one_based() {
        assert_eq!(range_string(&[0, 2, 4]), "1,3,5");
        assert_eq!(range_string(&[0]), "1");
    }
}

/// One page of scanner output.
pub struct ImagePage {
    pub width: u32,
    pub height: u32,
    /// RGBA8888, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
    /// Source resolution. Governs the printed page size: get this wrong and
    /// the PDF prints at the wrong scale, which competitors routinely do
    /// (§12.3).
    pub dpi: f32,
}

/// Assemble scanned images into a PDF, one image per page.
///
/// Page size is derived from pixels and DPI, so a 300-dpi A4 scan produces a
/// page that prints at true A4 — not "whatever size the pixels happened to be".
pub fn images_to_pdf(pages: &[ImagePage], out: &Path) -> DocResult<usize> {
    if pages.is_empty() {
        return Err(DocError::Unsupported {
            what: "no pages to write".into(),
        });
    }
    ensure_writable(out)?;

    for (i, p) in pages.iter().enumerate() {
        let expected = (p.width as usize)
            .checked_mul(p.height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(DocError::LimitExceeded {
                limit: "page dimensions",
            })?;
        if p.rgba.len() != expected || p.width == 0 || p.height == 0 {
            return Err(DocError::Damaged {
                detail: format!("page {} has an inconsistent pixel buffer", i + 1),
            });
        }
        if !(p.dpi.is_finite() && p.dpi > 1.0) {
            return Err(DocError::Unsupported {
                what: format!("page {} has an implausible dpi of {}", i + 1, p.dpi),
            });
        }
    }

    let guard = library()
        .lock()
        .map_err(|_| DocError::Internal("PDFium lock poisoned".into()))?;

    let dest = NewDoc::create()?;

    for (i, p) in pages.iter().enumerate() {
        // Pixels -> points: 72 points per inch.
        let pw = (p.width as f64) * 72.0 / (p.dpi as f64);
        let ph = (p.height as f64) * 72.0 / (p.dpi as f64);

        // SAFETY: dest is valid; lock held.
        let page = unsafe { sys::FPDFPage_New(dest.0, i as c_int, pw, ph) };
        if page.is_null() {
            return Err(DocError::Internal(format!(
                "could not create page {}",
                i + 1
            )));
        }

        // PDFium bitmaps are BGRA; our buffers are RGBA. Swizzle into a
        // PDFium-owned buffer that lives as long as the bitmap.
        let mut bgra = vec![0u8; p.rgba.len()];
        for (dst, src) in bgra.chunks_exact_mut(4).zip(p.rgba.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }

        let stride = (p.width as usize) * 4;
        // SAFETY: buffer is exactly stride*height and outlives the bitmap.
        let bitmap = unsafe {
            sys::FPDFBitmap_CreateEx(
                p.width as c_int,
                p.height as c_int,
                sys::FPDF_BITMAP_BGRA,
                bgra.as_mut_ptr().cast(),
                stride as c_int,
            )
        };
        if bitmap.is_null() {
            // SAFETY: page is non-null.
            unsafe { sys::FPDF_ClosePage(page) };
            return Err(DocError::Internal("could not allocate a bitmap".into()));
        }

        // SAFETY: all handles valid; lock held throughout.
        unsafe {
            let obj = sys::FPDFPageObj_NewImageObj(dest.0);
            if obj.is_null() {
                sys::FPDFBitmap_Destroy(bitmap);
                sys::FPDF_ClosePage(page);
                return Err(DocError::Internal(
                    "could not create an image object".into(),
                ));
            }
            let mut page_handle = page;
            if sys::FPDFImageObj_SetBitmap(&mut page_handle, 1, obj, bitmap) == 0 {
                sys::FPDFBitmap_Destroy(bitmap);
                sys::FPDF_ClosePage(page);
                return Err(DocError::Internal("could not attach the bitmap".into()));
            }
            // An image object is a unit square until transformed; scale it to
            // fill the page. Omitting this is the classic "image appears as a
            // 1pt dot in the corner" bug.
            sys::FPDFPageObj_Transform(obj, pw, 0.0, 0.0, ph, 0.0, 0.0);
            sys::FPDFPage_InsertObject(page, obj);
            sys::FPDFPage_GenerateContent(page);
            sys::FPDFBitmap_Destroy(bitmap);
            sys::FPDF_ClosePage(page);
        }
    }

    let bytes = dest.to_bytes()?;
    drop(guard);
    write_out(out, &bytes)?;
    Ok(pages.len())
}

#[cfg(test)]
mod image_tests {
    use super::*;
    use doc_model::NeverCancel;

    fn red_page(w: u32, h: u32, dpi: f32) -> ImagePage {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for p in rgba.chunks_exact_mut(4) {
            p[0] = 220; // R
            p[1] = 30;
            p[2] = 30;
            p[3] = 255;
        }
        ImagePage {
            width: w,
            height: h,
            rgba,
            dpi,
        }
    }

    fn out(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn writes_a_pdf_with_the_correct_physical_page_size() {
        // 300 dpi A4 is 2480 x 3508 px. Use a smaller multiple to keep the
        // test fast while exercising the same arithmetic.
        let o = out("img2pdf_size.pdf");
        let n = images_to_pdf(&[red_page(600, 900, 300.0)], &o).expect("write");
        assert_eq!(n, 1);

        let doc = PdfDocument::open(&o, None).expect("reopen");
        assert_eq!(doc.page_count(), 1);
        let size = doc.page_size(0).unwrap();
        // 600 px at 300 dpi = 2 inches = 144 pt.
        assert!((size.w - 144.0).abs() < 0.5, "width was {}", size.w);
        assert!((size.h - 216.0).abs() < 0.5, "height was {}", size.h);
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn the_image_actually_fills_the_page() {
        // Guards the FPDFPageObj_Transform step. Without it the image renders
        // as a 1pt dot in the corner and the page comes back essentially
        // blank — which still "succeeds" if you only check the page count.
        let o = out("img2pdf_fills.pdf");
        images_to_pdf(&[red_page(200, 200, 150.0)], &o).expect("write");

        let doc = PdfDocument::open(&o, None).expect("reopen");
        let img = doc.render_page(0, 120, &NeverCancel).expect("render");

        let coloured = img
            .pixels
            .chunks_exact(4)
            .filter(|p| p[0] > 150 && p[1] < 120)
            .count();
        let total = (img.width * img.height) as usize;
        assert!(
            coloured * 2 > total,
            "the image should cover most of the page, covered {coloured}/{total}"
        );
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn multipage_scan_writes_every_page() {
        let o = out("img2pdf_multi.pdf");
        let pages = vec![
            red_page(100, 140, 96.0),
            red_page(100, 140, 96.0),
            red_page(100, 140, 96.0),
        ];
        assert_eq!(images_to_pdf(&pages, &o).unwrap(), 3);
        assert_eq!(PdfDocument::open(&o, None).unwrap().page_count(), 3);
        let _ = std::fs::remove_file(o);
    }

    #[test]
    fn rejects_an_inconsistent_pixel_buffer() {
        let o = out("img2pdf_bad.pdf");
        let bad = ImagePage {
            width: 10,
            height: 10,
            rgba: vec![0; 8],
            dpi: 96.0,
        };
        assert!(images_to_pdf(&[bad], &o).is_err());
        assert!(!o.exists(), "nothing should be written on failure");
    }

    #[test]
    fn rejects_an_implausible_dpi() {
        let o = out("img2pdf_dpi.pdf");
        assert!(images_to_pdf(&[red_page(10, 10, 0.0)], &o).is_err());
        assert!(images_to_pdf(&[red_page(10, 10, f32::NAN)], &o).is_err());
        assert!(!o.exists());
    }

    #[test]
    fn rejects_an_empty_page_list() {
        let o = out("img2pdf_empty.pdf");
        assert!(images_to_pdf(&[], &o).is_err());
    }
}
