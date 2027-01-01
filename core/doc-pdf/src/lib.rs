//! PDF via PDFium, plus our annotation, forms, signing and redaction layers.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.2.
//!
//! PDFium does parsing and rasterisation; everything above it is ours. This
//! module currently implements the viewer foundation: open, page geometry,
//! render to RGBA, and text extraction. Annotations, forms, signing and
//! redaction follow in Phase 2.
//!
//! ## Thread safety
//!
//! **PDFium is not thread-safe.** Every call, including `FPDF_InitLibrary`,
//! must be serialised. That is enforced here by a single global [`Mutex`] that
//! guards all library access — not by documentation and hope. The lock is held
//! for the duration of each operation, which is acceptable because rendering
//! already happens off the UI thread (§9 rule 4) and the UI never blocks on it.

mod sys;
pub mod tools;

use std::ffi::CString;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use doc_model::{Cancel, DocError, DocResult, Size};

/// Serialises every PDFium call. See the thread-safety note above.
static PDFIUM: OnceLock<Mutex<Library>> = OnceLock::new();

struct Library;

// SAFETY: `Library` is a zero-sized token proving FPDF_InitLibrary has run.
// It carries no PDFium state itself; all actual PDFium access is gated behind
// the Mutex that wraps it, which is what provides the required serialisation.
unsafe impl Send for Library {}

pub(crate) fn library() -> &'static Mutex<Library> {
    PDFIUM.get_or_init(|| {
        // SAFETY: called exactly once, guaranteed by OnceLock.
        unsafe { sys::FPDF_InitLibrary() };
        Mutex::new(Library)
    })
}

/// Map PDFium's last error onto our typed errors (§16.3: never swallow).
fn last_error(context: &str) -> DocError {
    // SAFETY: no preconditions; returns a plain code.
    let code = unsafe { sys::FPDF_GetLastError() };
    match code {
        sys::FPDF_ERR_PASSWORD => DocError::PasswordRequired,
        sys::FPDF_ERR_FILE => DocError::Io(format!("{context}: file not found or unreadable")),
        sys::FPDF_ERR_FORMAT => DocError::Damaged {
            detail: format!("{context}: not a PDF, or the file is corrupt"),
        },
        sys::FPDF_ERR_SECURITY => DocError::Unsupported {
            what: format!("{context}: unsupported security scheme"),
        },
        sys::FPDF_ERR_PAGE => DocError::Damaged {
            detail: format!("{context}: page not found or its content is broken"),
        },
        sys::FPDF_ERR_SUCCESS | sys::FPDF_ERR_UNKNOWN => DocError::Damaged {
            detail: format!("{context}: unknown PDFium error"),
        },
        other => DocError::Damaged {
            detail: format!("{context}: PDFium error {other}"),
        },
    }
}

/// One rendered page, ready to hand to the UI.
#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub width: u32,
    pub height: u32,
    /// RGBA8888, `width * height * 4` bytes. Already in Flutter's byte order
    /// because we render with `FPDF_REVERSE_BYTE_ORDER`.
    pub pixels: Vec<u8>,
}

/// An open PDF document.
///
/// Holds a raw PDFium handle. All access goes through the global lock, so this
/// type is safe to move between threads.
pub struct PdfDocument {
    handle: sys::FPDF_DOCUMENT,
    page_count: usize,
}

// SAFETY: the handle is only ever dereferenced while the global PDFIUM mutex
// is held, which serialises all PDFium access as the library requires.
unsafe impl Send for PdfDocument {}

impl std::fmt::Debug for PdfDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deliberately does not print the raw handle: it is a heap address that
        // leaks nothing useful and changes every run, which makes test output
        // and logs noisy for no benefit.
        f.debug_struct("PdfDocument")
            .field("pages", &self.page_count)
            .field("open", &!self.handle.is_null())
            .finish()
    }
}

impl PdfDocument {
    /// Open a PDF from disk.
    ///
    /// PDFium memory-maps the file internally and parses lazily, so this is
    /// cheap even for very large documents — which is what makes the §15.1
    /// budget (200 MB PDF, first page under 1 s) reachable.
    pub fn open(path: &Path, password: Option<&str>) -> DocResult<Self> {
        let path_c = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| DocError::Io("path contains an interior NUL byte".into()))?;
        let pass_c = match password {
            Some(p) => Some(CString::new(p).map_err(|_| DocError::BadPassword)?),
            None => None,
        };

        let guard = library()
            .lock()
            .map_err(|_| DocError::Internal("PDFium lock poisoned by an earlier panic".into()))?;

        // SAFETY: both pointers are valid NUL-terminated C strings that outlive
        // the call; the lock is held, serialising PDFium access.
        let handle = unsafe {
            sys::FPDF_LoadDocument(
                path_c.as_ptr(),
                pass_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            )
        };

        if handle.is_null() {
            return Err(last_error("opening the PDF"));
        }

        // SAFETY: handle is non-null and the lock is held.
        let count = unsafe { sys::FPDF_GetPageCount(handle) };
        drop(guard);

        if count < 0 {
            // Close the handle we just opened rather than leaking it.
            let _ = PdfDocument {
                handle,
                page_count: 0,
            };
            return Err(DocError::Damaged {
                detail: "PDFium reported a negative page count".into(),
            });
        }

        Ok(Self {
            handle,
            page_count: count as usize,
        })
    }

    pub fn page_count(&self) -> usize {
        self.page_count
    }

    /// Raw PDFium handle, for sibling modules that hold the library lock.
    ///
    /// Crate-visible only: a raw handle escaping the crate would let a caller
    /// use PDFium without the lock, which is exactly what the lock exists to
    /// prevent (see the thread-safety note on this module).
    pub(crate) fn raw_handle(&self) -> sys::FPDF_DOCUMENT {
        self.handle
    }

    fn check_index(&self, index: usize) -> DocResult<i32> {
        if index >= self.page_count {
            return Err(DocError::Unsupported {
                what: format!("page {} of {}", index + 1, self.page_count),
            });
        }
        i32::try_from(index).map_err(|_| DocError::Unsupported {
            what: "page index exceeds PDFium's 32-bit limit".into(),
        })
    }

    /// Page size in PDF points (1/72 inch).
    pub fn page_size(&self, index: usize) -> DocResult<Size> {
        let idx = self.check_index(index)?;
        let _guard = library()
            .lock()
            .map_err(|_| DocError::Internal("PDFium lock poisoned".into()))?;

        // SAFETY: index is bounds-checked; lock held.
        let page = unsafe { sys::FPDF_LoadPage(self.handle, idx) };
        if page.is_null() {
            return Err(last_error("loading the page"));
        }
        // SAFETY: page is non-null; lock held.
        let (w, h) = unsafe {
            let w = sys::FPDF_GetPageWidthF(page);
            let h = sys::FPDF_GetPageHeightF(page);
            sys::FPDF_ClosePage(page);
            (w, h)
        };
        Ok(Size { w, h })
    }

    /// Render one page to RGBA at `target_width` pixels wide, preserving aspect.
    ///
    /// `cancel` is checked before the expensive rasterisation begins. PDFium
    /// offers no mid-render cancellation, so this is cooperative at page
    /// granularity — adequate because a single page render is well under the
    /// §15.2 100 ms threshold at typical sizes.
    pub fn render_page(
        &self,
        index: usize,
        target_width: u32,
        cancel: &dyn Cancel,
    ) -> DocResult<RenderedPage> {
        cancel.check()?;
        let idx = self.check_index(index)?;

        if target_width == 0 || target_width > 20_000 {
            return Err(DocError::Unsupported {
                what: format!("render width {target_width} out of range"),
            });
        }

        let guard = library()
            .lock()
            .map_err(|_| DocError::Internal("PDFium lock poisoned".into()))?;

        // SAFETY: index bounds-checked; lock held.
        let page = unsafe { sys::FPDF_LoadPage(self.handle, idx) };
        if page.is_null() {
            return Err(last_error("loading the page"));
        }

        // Guarantees FPDF_ClosePage runs even if we return early below.
        struct PageGuard(sys::FPDF_PAGE);
        impl Drop for PageGuard {
            fn drop(&mut self) {
                // SAFETY: constructed only from a non-null page; the caller
                // holds the library lock for this guard's whole lifetime.
                unsafe { sys::FPDF_ClosePage(self.0) };
            }
        }
        let page = PageGuard(page);

        // SAFETY: page is valid; lock held.
        let (pw, ph) = unsafe {
            (
                sys::FPDF_GetPageWidthF(page.0),
                sys::FPDF_GetPageHeightF(page.0),
            )
        };
        if !(pw.is_finite() && ph.is_finite()) || pw <= 0.0 || ph <= 0.0 {
            return Err(DocError::Damaged {
                detail: format!("page {} has a degenerate size {pw}x{ph}", index + 1),
            });
        }

        let width = target_width;
        let height = ((target_width as f32) * ph / pw).round().max(1.0) as u32;

        // Guard against a hostile page geometry producing a gigantic buffer.
        let bytes = (width as u64)
            .checked_mul(height as u64)
            .and_then(|n| n.checked_mul(4))
            .ok_or(DocError::LimitExceeded {
                limit: "render buffer size",
            })?;
        if bytes > 512 * 1024 * 1024 {
            return Err(DocError::LimitExceeded {
                limit: "render buffer size",
            });
        }

        cancel.check()?;

        let stride = (width as usize) * 4;
        let mut pixels = vec![0u8; bytes as usize];

        // SAFETY: buffer is exactly stride*height bytes and outlives the
        // bitmap, which we destroy before returning. Lock held throughout.
        let bitmap = unsafe {
            sys::FPDFBitmap_CreateEx(
                width as i32,
                height as i32,
                sys::FPDF_BITMAP_BGRA,
                pixels.as_mut_ptr().cast(),
                stride as i32,
            )
        };
        if bitmap.is_null() {
            return Err(DocError::Internal(
                "PDFium could not allocate a bitmap".into(),
            ));
        }

        // SAFETY: bitmap is non-null and sized as above; lock held.
        unsafe {
            // White background: a PDF page is paper, and an unpainted region
            // must not show through as transparent black.
            sys::FPDFBitmap_FillRect(bitmap, 0, 0, width as i32, height as i32, 0xFFFF_FFFF);
            sys::FPDF_RenderPageBitmap(
                bitmap,
                page.0,
                0,
                0,
                width as i32,
                height as i32,
                0, // no rotation; view rotation is applied in the UI layer
                sys::FPDF_ANNOT | sys::FPDF_LCD_TEXT | sys::FPDF_REVERSE_BYTE_ORDER,
            );
            sys::FPDFBitmap_Destroy(bitmap);
        }

        drop(page);
        drop(guard);

        Ok(RenderedPage {
            width,
            height,
            pixels,
        })
    }

    /// Extract a page's text, for search, selection and accessibility (§8).
    pub fn page_text(&self, index: usize) -> DocResult<String> {
        let idx = self.check_index(index)?;
        let _guard = library()
            .lock()
            .map_err(|_| DocError::Internal("PDFium lock poisoned".into()))?;

        // SAFETY: index bounds-checked; lock held.
        let page = unsafe { sys::FPDF_LoadPage(self.handle, idx) };
        if page.is_null() {
            return Err(last_error("loading the page"));
        }
        // SAFETY: page is non-null; lock held.
        let text_page = unsafe { sys::FPDFText_LoadPage(page) };
        if text_page.is_null() {
            // SAFETY: page is non-null.
            unsafe { sys::FPDF_ClosePage(page) };
            return Ok(String::new()); // a page with no text layer is not an error
        }

        // SAFETY: text_page is non-null; lock held.
        let count = unsafe { sys::FPDFText_CountChars(text_page) };
        let text = if count > 0 {
            // +1 for the terminating NUL that FPDFText_GetText writes.
            let mut buf = vec![0u16; count as usize + 1];
            // SAFETY: buf has room for count+1 UTF-16 units as required.
            let written = unsafe { sys::FPDFText_GetText(text_page, 0, count, buf.as_mut_ptr()) };
            let n = (written.max(1) as usize - 1).min(buf.len());
            String::from_utf16_lossy(&buf[..n])
        } else {
            String::new()
        };

        // SAFETY: both handles are non-null and owned by us.
        unsafe {
            sys::FPDFText_ClosePage(text_page);
            sys::FPDF_ClosePage(page);
        }
        Ok(text)
    }
}

impl Drop for PdfDocument {
    fn drop(&mut self) {
        if self.handle.is_null() {
            return;
        }
        // Best effort: if the lock is poisoned we still must not leak the
        // document, and FPDF_CloseDocument on a valid handle is safe.
        let _guard = library().lock();
        // SAFETY: handle was returned by FPDF_LoadDocument and is closed once.
        unsafe { sys::FPDF_CloseDocument(self.handle) };
        self.handle = std::ptr::null_mut();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doc_model::NeverCancel;
    use std::io::Write;

    /// The smallest structurally valid PDF: one blank A4-ish page.
    /// Built inline so the test needs no corpus fixture.
    fn minimal_pdf() -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(b"%PDF-1.4\n");
        p.extend_from_slice(b"1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n");
        p.extend_from_slice(b"2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n");
        p.extend_from_slice(b"3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>endobj\n");
        p.extend_from_slice(b"trailer<</Root 1 0 R>>\n");
        p
    }

    fn write_temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(name);
        let mut f = std::fs::File::create(&path).expect("create temp pdf");
        f.write_all(bytes).expect("write temp pdf");
        path
    }

    #[test]
    fn opens_a_minimal_pdf_and_reports_one_page() {
        let path = write_temp("onedoc_minimal.pdf", &minimal_pdf());
        let doc = PdfDocument::open(&path, None).expect("should open");
        assert_eq!(doc.page_count(), 1);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reports_us_letter_page_size_in_points() {
        let path = write_temp("onedoc_size.pdf", &minimal_pdf());
        let doc = PdfDocument::open(&path, None).expect("should open");
        let size = doc.page_size(0).expect("size");
        assert!((size.w - 612.0).abs() < 0.5, "width was {}", size.w);
        assert!((size.h - 792.0).abs() < 0.5, "height was {}", size.h);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn renders_a_page_to_rgba_with_correct_aspect() {
        let path = write_temp("onedoc_render.pdf", &minimal_pdf());
        let doc = PdfDocument::open(&path, None).expect("should open");
        let page = doc.render_page(0, 300, &NeverCancel).expect("render");

        assert_eq!(page.width, 300);
        // 612x792 at 300 wide -> 388 tall.
        assert_eq!(page.height, 388, "aspect ratio must be preserved");
        assert_eq!(page.pixels.len(), 300 * 388 * 4, "RGBA8888");

        // A blank page must be opaque white, not transparent black — otherwise
        // unpainted regions show through as black in the UI.
        assert_eq!(&page.pixels[0..4], &[255, 255, 255, 255]);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn out_of_range_page_is_an_error_not_a_crash() {
        let path = write_temp("onedoc_range.pdf", &minimal_pdf());
        let doc = PdfDocument::open(&path, None).expect("should open");
        assert!(doc.page_size(5).is_err());
        assert!(doc.render_page(5, 100, &NeverCancel).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn absurd_render_width_is_rejected() {
        let path = write_temp("onedoc_width.pdf", &minimal_pdf());
        let doc = PdfDocument::open(&path, None).expect("should open");
        assert!(doc.render_page(0, 0, &NeverCancel).is_err());
        assert!(doc.render_page(0, 100_000, &NeverCancel).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_file_reports_io_error_not_panic() {
        let path = std::env::temp_dir().join("onedoc_does_not_exist_12345.pdf");
        let err = PdfDocument::open(&path, None).unwrap_err();
        assert!(
            matches!(err, DocError::Io(_) | DocError::Damaged { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn garbage_input_is_rejected_cleanly() {
        let path = write_temp("onedoc_garbage.pdf", b"this is definitely not a pdf");
        let err = PdfDocument::open(&path, None).unwrap_err();
        assert!(matches!(err, DocError::Damaged { .. }), "got {err:?}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cancelled_render_returns_cancelled() {
        struct AlwaysCancel;
        impl Cancel for AlwaysCancel {
            fn is_cancelled(&self) -> bool {
                true
            }
        }
        let path = write_temp("onedoc_cancel.pdf", &minimal_pdf());
        let doc = PdfDocument::open(&path, None).expect("should open");
        let err = doc.render_page(0, 300, &AlwaysCancel).unwrap_err();
        assert!(matches!(err, DocError::Cancelled), "got {err:?}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn text_extraction_on_a_blank_page_is_empty_not_an_error() {
        let path = write_temp("onedoc_text.pdf", &minimal_pdf());
        let doc = PdfDocument::open(&path, None).expect("should open");
        let text = doc.page_text(0).expect("text extraction should not fail");
        assert!(text.trim().is_empty());
        let _ = std::fs::remove_file(path);
    }
}
