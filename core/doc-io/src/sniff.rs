//! Format detection **by content, not by extension**.
//!
//! Plan reference: §12.1.
//!
//! This matters more than it sounds. Real files lie constantly:
//!
//! - an `.xls` that is actually a ZIP is an XLSX someone renamed;
//! - a `.pdf` that starts with `PK` is a mislabelled OOXML file;
//! - a `.txt` from a Windows-1252 system is not UTF-8;
//! - a `.docx` and an `.epub` and an `.odt` are all just ZIP archives.
//!
//! So the chain is: **magic bytes → structural probe → extension → content
//! heuristics → last-resort text/hex view.** The final fallback exists because
//! of §16.1 rule 7: *"Unsupported format" is a bug* — every file must yield
//! something.

use doc_model::DocKind;

/// How sure we are. The shell shows a "best effort" affordance below `Certain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    /// Guessed from the extension or a weak heuristic.
    Guess,
    /// A structural probe agreed with a magic-byte match.
    Likely,
    /// Unambiguous magic bytes.
    Certain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFormat {
    Pdf,
    // OOXML (ZIP-based)
    Docx,
    Xlsx,
    Pptx,
    // ODF (ZIP-based)
    Odt,
    Ods,
    Odp,
    // Legacy OLE2 compound-file formats
    Doc,
    Xls,
    Ppt,
    /// OLE2 container whose inner type we could not determine.
    Ole2Unknown,
    // Other documents
    Rtf,
    Epub,
    // Images
    Jpeg,
    Png,
    Gif,
    Bmp,
    Tiff,
    WebP,
    Heic,
    Svg,
    // Text-ish
    PlainText,
    Csv,
    Markdown,
    Json,
    Xml,
    // Archives
    Zip,
    Rar,
    SevenZip,
    Gzip,
    Tar,
    /// Nothing matched. Shown as text or hex — never as an error.
    Unknown,
}

impl FileFormat {
    pub fn kind(self) -> DocKind {
        use FileFormat::*;
        match self {
            Pdf => DocKind::Pdf,
            Docx | Doc | Odt | Rtf => DocKind::Word,
            Xlsx | Xls | Ods | Csv => DocKind::Sheet,
            Pptx | Ppt | Odp => DocKind::Slide,
            Epub => DocKind::Ebook,
            Jpeg | Png | Gif | Bmp | Tiff | WebP | Heic | Svg => DocKind::Image,
            Zip | Rar | SevenZip | Gzip | Tar | Ole2Unknown => DocKind::Archive,
            PlainText | Markdown | Json | Xml | Unknown => DocKind::Text,
        }
    }

    /// Whether v1.0 can render this (§3.2). Drives the "best effort" banner.
    pub fn supported_in_v1(self) -> bool {
        use FileFormat::*;
        matches!(
            self,
            Pdf | Jpeg
                | Png
                | Gif
                | Bmp
                | Tiff
                | WebP
                | Heic
                | PlainText
                | Csv
                | Markdown
                | Json
                | Xml
                | Zip
        )
    }

    pub fn mime(self) -> &'static str {
        use FileFormat::*;
        match self {
            Pdf => "application/pdf",
            Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Pptx => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            Odt => "application/vnd.oasis.opendocument.text",
            Ods => "application/vnd.oasis.opendocument.spreadsheet",
            Odp => "application/vnd.oasis.opendocument.presentation",
            Doc => "application/msword",
            Xls => "application/vnd.ms-excel",
            Ppt => "application/vnd.ms-powerpoint",
            Rtf => "application/rtf",
            Epub => "application/epub+zip",
            Jpeg => "image/jpeg",
            Png => "image/png",
            Gif => "image/gif",
            Bmp => "image/bmp",
            Tiff => "image/tiff",
            WebP => "image/webp",
            Heic => "image/heic",
            Svg => "image/svg+xml",
            Csv => "text/csv",
            Markdown => "text/markdown",
            Json => "application/json",
            Xml => "application/xml",
            Zip => "application/zip",
            Rar => "application/vnd.rar",
            SevenZip => "application/x-7z-compressed",
            Gzip => "application/gzip",
            Tar => "application/x-tar",
            PlainText | Ole2Unknown | Unknown => "application/octet-stream",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SniffResult {
    pub format: FileFormat,
    pub confidence: Confidence,
}

impl SniffResult {
    fn certain(format: FileFormat) -> Self {
        Self {
            format,
            confidence: Confidence::Certain,
        }
    }
    fn likely(format: FileFormat) -> Self {
        Self {
            format,
            confidence: Confidence::Likely,
        }
    }
    fn guess(format: FileFormat) -> Self {
        Self {
            format,
            confidence: Confidence::Guess,
        }
    }
}

/// How many leading bytes the sniffer needs. Callers may map just this much.
pub const SNIFF_WINDOW: usize = 4096;

/// Detect by content alone.
pub fn sniff(bytes: &[u8]) -> SniffResult {
    // --- 1. Unambiguous magic bytes ---------------------------------------
    if let Some(r) = magic(bytes) {
        return r;
    }

    // --- 2. Container probes ----------------------------------------------
    if starts_with(bytes, b"PK\x03\x04")
        || starts_with(bytes, b"PK\x05\x06")
        || starts_with(bytes, b"PK\x07\x08")
    {
        return probe_zip(bytes);
    }

    if starts_with(bytes, &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        return probe_ole2(bytes);
    }

    // --- 3. Text heuristics -----------------------------------------------
    text_heuristics(bytes)
}

/// Detect by content, using the filename only to break ties that content
/// genuinely cannot resolve (`.csv` vs `.txt`, `.md` vs `.txt`).
///
/// The hint never overrides a `Certain` content match — that is the whole point
/// of sniffing.
pub fn sniff_with_hint(bytes: &[u8], filename: &str) -> SniffResult {
    let by_content = sniff(bytes);
    if by_content.confidence == Confidence::Certain {
        return by_content;
    }

    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();

    // Only refine within the text family; never re-label binary content.
    if matches!(
        by_content.format,
        FileFormat::PlainText | FileFormat::Unknown
    ) {
        let refined = match ext.as_str() {
            "csv" | "tsv" => Some(FileFormat::Csv),
            "md" | "markdown" => Some(FileFormat::Markdown),
            "json" => Some(FileFormat::Json),
            "xml" => Some(FileFormat::Xml),
            _ => None,
        };
        if let Some(f) = refined {
            return SniffResult::likely(f);
        }
    }

    by_content
}

// ---------------------------------------------------------------------------
// Magic bytes
// ---------------------------------------------------------------------------

fn magic(b: &[u8]) -> Option<SniffResult> {
    use FileFormat::*;

    // PDF. The spec allows junk before %PDF-, so scan a small window.
    if let Some(pos) = find(b, b"%PDF-", 1024) {
        // Position 0 is the well-formed case; later is a recoverable oddity.
        return Some(if pos == 0 {
            SniffResult::certain(Pdf)
        } else {
            SniffResult::likely(Pdf)
        });
    }

    if starts_with(b, b"{\\rtf") {
        return Some(SniffResult::certain(Rtf));
    }
    if starts_with(b, &[0xFF, 0xD8, 0xFF]) {
        return Some(SniffResult::certain(Jpeg));
    }
    if starts_with(b, b"\x89PNG\r\n\x1a\n") {
        return Some(SniffResult::certain(Png));
    }
    if starts_with(b, b"GIF87a") || starts_with(b, b"GIF89a") {
        return Some(SniffResult::certain(Gif));
    }
    if starts_with(b, b"BM") && b.len() >= 14 {
        return Some(SniffResult::likely(Bmp));
    }
    // TIFF: II* (little-endian) or MM* (big-endian). Multipage TIFF matters
    // for scans (§3.2).
    if starts_with(b, &[0x49, 0x49, 0x2A, 0x00]) || starts_with(b, &[0x4D, 0x4D, 0x00, 0x2A]) {
        return Some(SniffResult::certain(Tiff));
    }
    // RIFF....WEBP
    if starts_with(b, b"RIFF") && b.len() >= 12 && &b[8..12] == b"WEBP" {
        return Some(SniffResult::certain(WebP));
    }
    // ISO-BMFF: ....ftyp<brand>
    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        let brand = &b[8..12];
        if matches!(
            brand,
            b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"hevm" | b"mif1" | b"msf1"
        ) {
            return Some(SniffResult::certain(Heic));
        }
    }
    if starts_with(b, b"Rar!\x1a\x07") {
        return Some(SniffResult::certain(Rar));
    }
    if starts_with(b, &[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        return Some(SniffResult::certain(SevenZip));
    }
    if starts_with(b, &[0x1F, 0x8B]) {
        return Some(SniffResult::certain(Gzip));
    }
    // TAR: "ustar" at offset 257.
    if b.len() > 262 && &b[257..262] == b"ustar" {
        return Some(SniffResult::certain(Tar));
    }

    None
}

// ---------------------------------------------------------------------------
// ZIP probe: OOXML vs ODF vs EPUB vs plain ZIP
// ---------------------------------------------------------------------------

fn probe_zip(b: &[u8]) -> SniffResult {
    use FileFormat::*;

    // ODF and EPUB both mandate a "mimetype" entry that is FIRST in the
    // archive and STORED (uncompressed). That puts its content at a fixed
    // offset: 30 (local header) + 8 ("mimetype") = 38. This is the cheapest
    // and most reliable probe available, so try it first.
    const MIMETYPE_AT: usize = 38;
    if b.len() > MIMETYPE_AT && find(b, b"mimetype", 64).is_some() {
        let tail = &b[MIMETYPE_AT..];
        let take = tail.len().min(80);
        let declared = &tail[..take];
        if declared.starts_with(b"application/epub+zip") {
            return SniffResult::certain(Epub);
        }
        if declared.starts_with(b"application/vnd.oasis.opendocument.text") {
            return SniffResult::certain(Odt);
        }
        if declared.starts_with(b"application/vnd.oasis.opendocument.spreadsheet") {
            return SniffResult::certain(Ods);
        }
        if declared.starts_with(b"application/vnd.oasis.opendocument.presentation") {
            return SniffResult::certain(Odp);
        }
    }

    // OOXML: entry names appear as plain text in the local file headers, so a
    // window scan identifies the flavour without inflating anything. Order
    // matters: check the most specific marker for each type.
    //
    // We scan a generous window because [Content_Types].xml comes first but
    // the discriminating part name may be a little further in.
    let w = b.len().min(SNIFF_WINDOW);
    let head = &b[..w];

    if find(head, b"word/", w).is_some() {
        return SniffResult::likely(Docx);
    }
    if find(head, b"xl/", w).is_some() {
        return SniffResult::likely(Xlsx);
    }
    if find(head, b"ppt/", w).is_some() {
        return SniffResult::likely(Pptx);
    }

    // A ZIP we cannot classify is still perfectly openable as an archive.
    SniffResult::likely(Zip)
}

// ---------------------------------------------------------------------------
// OLE2 probe: legacy .doc / .xls / .ppt
// ---------------------------------------------------------------------------

/// Legacy binary Office formats share the OLE2 compound-file container, so the
/// magic bytes alone cannot distinguish them. The stream names inside can.
///
/// Demand for these is badly underestimated outside India and government
/// archives (§3.2), which is why they get a real probe rather than a shrug.
fn probe_ole2(b: &[u8]) -> SniffResult {
    use FileFormat::*;

    // Directory entry names in OLE2 are UTF-16LE, so search for interleaved
    // ASCII. Scan a wide window: the directory sector is not always early.
    let w = b.len().min(16 * 1024);
    let head = &b[..w];

    if find_utf16le(head, "WordDocument").is_some() {
        return SniffResult::likely(Doc);
    }
    if find_utf16le(head, "Workbook").is_some() || find_utf16le(head, "Book").is_some() {
        return SniffResult::likely(Xls);
    }
    if find_utf16le(head, "PowerPoint Document").is_some() {
        return SniffResult::likely(Ppt);
    }

    SniffResult::guess(Ole2Unknown)
}

// ---------------------------------------------------------------------------
// Text heuristics
// ---------------------------------------------------------------------------

fn text_heuristics(b: &[u8]) -> SniffResult {
    use FileFormat::*;

    if b.is_empty() {
        // An empty file is text, not an error. Opening it shows an empty doc.
        return SniffResult::guess(PlainText);
    }

    // Strip a BOM before looking at content.
    let body = strip_bom(b);

    // Binary content: a NUL in the first window is the classic test.
    let w = body.len().min(SNIFF_WINDOW);
    if body[..w].contains(&0) {
        return SniffResult::guess(Unknown);
    }

    let head = trim_ascii_start(&body[..w]);

    if head.starts_with(b"<?xml") {
        // SVG is XML, and we want it treated as an image.
        if find(head, b"<svg", w).is_some() {
            return SniffResult::likely(Svg);
        }
        return SniffResult::certain(Xml);
    }
    if head.starts_with(b"<svg") {
        return SniffResult::likely(Svg);
    }
    // Bare HTML/XML-ish
    if head.starts_with(b"<") && find(head, b">", w).is_some() {
        return SniffResult::guess(Xml);
    }
    // JSON must start with { or [ to be a document (a bare scalar is text).
    if head.starts_with(b"{") || head.starts_with(b"[") {
        return SniffResult::likely(Json);
    }

    SniffResult::guess(PlainText)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn starts_with(b: &[u8], prefix: &[u8]) -> bool {
    b.len() >= prefix.len() && &b[..prefix.len()] == prefix
}

/// Find `needle` within the first `window` bytes of `hay`.
fn find(hay: &[u8], needle: &[u8], window: usize) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let end = hay.len().min(window);
    if end < needle.len() {
        return None;
    }
    hay[..end].windows(needle.len()).position(|w| w == needle)
}

/// Find an ASCII string encoded as UTF-16LE (each byte followed by 0x00).
fn find_utf16le(hay: &[u8], needle: &str) -> Option<usize> {
    let mut pattern = Vec::with_capacity(needle.len() * 2);
    for c in needle.bytes() {
        pattern.push(c);
        pattern.push(0);
    }
    find(hay, &pattern, hay.len())
}

fn strip_bom(b: &[u8]) -> &[u8] {
    if starts_with(b, &[0xEF, 0xBB, 0xBF]) {
        &b[3..]
    } else if starts_with(b, &[0xFF, 0xFE]) || starts_with(b, &[0xFE, 0xFF]) {
        &b[2..]
    } else {
        b
    }
}

fn trim_ascii_start(b: &[u8]) -> &[u8] {
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    &b[i..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use FileFormat::*;

    // --- magic bytes ------------------------------------------------------

    #[test]
    fn detects_pdf_at_offset_zero() {
        let r = sniff(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
        assert_eq!(r.format, Pdf);
        assert_eq!(r.confidence, Confidence::Certain);
    }

    #[test]
    fn detects_pdf_with_leading_junk_but_lower_confidence() {
        let mut v = vec![b'\n'; 20];
        v.extend_from_slice(b"%PDF-1.4");
        let r = sniff(&v);
        assert_eq!(r.format, Pdf);
        assert_eq!(
            r.confidence,
            Confidence::Likely,
            "junk before header is recoverable, not clean"
        );
    }

    #[test]
    fn detects_images() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]).format, Jpeg);
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n....").format, Png);
        assert_eq!(sniff(b"GIF89a...").format, Gif);
        assert_eq!(sniff(&[0x49, 0x49, 0x2A, 0x00]).format, Tiff);
        assert_eq!(
            sniff(&[0x4D, 0x4D, 0x00, 0x2A]).format,
            Tiff,
            "big-endian TIFF"
        );
    }

    #[test]
    fn distinguishes_webp_from_other_riff() {
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&[0, 0, 0, 0]);
        webp.extend_from_slice(b"WEBP");
        assert_eq!(sniff(&webp).format, WebP);

        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&[0, 0, 0, 0]);
        wav.extend_from_slice(b"WAVE");
        assert_ne!(
            sniff(&wav).format,
            WebP,
            "WAV must not be mistaken for WebP"
        );
    }

    #[test]
    fn detects_heic_by_ftyp_brand() {
        let mut v = vec![0u8, 0, 0, 0x18];
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(b"heic");
        assert_eq!(sniff(&v).format, Heic);
    }

    #[test]
    fn mp4_is_not_heic() {
        let mut v = vec![0u8, 0, 0, 0x18];
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(b"isom");
        assert_ne!(sniff(&v).format, Heic);
    }

    #[test]
    fn detects_rtf_and_archives() {
        assert_eq!(sniff(b"{\\rtf1\\ansi").format, Rtf);
        assert_eq!(sniff(b"Rar!\x1a\x07\x00").format, Rar);
        assert_eq!(
            sniff(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]).format,
            SevenZip
        );
        assert_eq!(sniff(&[0x1F, 0x8B, 0x08]).format, Gzip);
    }

    // --- ZIP family -------------------------------------------------------

    fn zip_with_names(names: &[&str]) -> Vec<u8> {
        let mut v = b"PK\x03\x04".to_vec();
        v.extend_from_slice(&[0u8; 26]); // rest of the local file header
        for n in names {
            v.extend_from_slice(n.as_bytes());
            v.extend_from_slice(&[0u8; 4]);
        }
        v
    }

    #[test]
    fn classifies_ooxml_flavours() {
        assert_eq!(
            sniff(&zip_with_names(&[
                "[Content_Types].xml",
                "word/document.xml"
            ]))
            .format,
            Docx
        );
        assert_eq!(
            sniff(&zip_with_names(&["[Content_Types].xml", "xl/workbook.xml"])).format,
            Xlsx
        );
        assert_eq!(
            sniff(&zip_with_names(&[
                "[Content_Types].xml",
                "ppt/presentation.xml"
            ]))
            .format,
            Pptx
        );
    }

    #[test]
    fn plain_zip_still_opens_as_archive() {
        let r = sniff(&zip_with_names(&["photos/img1.jpg", "notes.txt"]));
        assert_eq!(r.format, Zip);
        assert_eq!(r.format.kind(), DocKind::Archive);
    }

    fn odf_zip(mimetype: &str) -> Vec<u8> {
        // Local header (30 bytes) with the name "mimetype" (8 bytes) puts the
        // stored content at offset 38, exactly as ODF/EPUB require.
        let mut v = b"PK\x03\x04".to_vec();
        v.extend_from_slice(&[0u8; 26]);
        v.extend_from_slice(b"mimetype");
        assert_eq!(v.len(), 38);
        v.extend_from_slice(mimetype.as_bytes());
        v
    }

    #[test]
    fn classifies_odf_and_epub_by_mimetype_entry() {
        assert_eq!(sniff(&odf_zip("application/epub+zip")).format, Epub);
        assert_eq!(
            sniff(&odf_zip("application/vnd.oasis.opendocument.text")).format,
            Odt
        );
        assert_eq!(
            sniff(&odf_zip("application/vnd.oasis.opendocument.spreadsheet")).format,
            Ods
        );
        assert_eq!(
            sniff(&odf_zip("application/vnd.oasis.opendocument.presentation")).format,
            Odp
        );
    }

    // --- OLE2 -------------------------------------------------------------

    fn ole2_with(stream: &str) -> Vec<u8> {
        let mut v = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        v.extend_from_slice(&[0u8; 200]);
        for c in stream.bytes() {
            v.push(c);
            v.push(0);
        }
        v
    }

    #[test]
    fn classifies_legacy_office_by_stream_name() {
        assert_eq!(sniff(&ole2_with("WordDocument")).format, Doc);
        assert_eq!(sniff(&ole2_with("Workbook")).format, Xls);
        assert_eq!(sniff(&ole2_with("PowerPoint Document")).format, Ppt);
    }

    #[test]
    fn unknown_ole2_is_still_openable() {
        let r = sniff(&ole2_with("SomeVendorStream"));
        assert_eq!(r.format, Ole2Unknown);
        assert_eq!(r.confidence, Confidence::Guess);
    }

    // --- text -------------------------------------------------------------

    #[test]
    fn detects_xml_json_svg() {
        assert_eq!(sniff(b"<?xml version=\"1.0\"?><root/>").format, Xml);
        assert_eq!(sniff(b"{\"a\":1}").format, Json);
        assert_eq!(sniff(b"[1,2,3]").format, Json);
        assert_eq!(
            sniff(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>").format,
            Svg
        );
    }

    #[test]
    fn svg_wrapped_in_xml_declaration_is_still_svg() {
        assert_eq!(
            sniff(b"<?xml version=\"1.0\"?>\n<svg width=\"10\"></svg>").format,
            Svg
        );
    }

    #[test]
    fn utf8_bom_does_not_hide_content() {
        let mut v = vec![0xEF, 0xBB, 0xBF];
        v.extend_from_slice(b"{\"k\":true}");
        assert_eq!(sniff(&v).format, Json);
    }

    #[test]
    fn empty_file_opens_as_text_not_error() {
        let r = sniff(b"");
        assert_eq!(r.format, PlainText, "rule: never fail to open");
        assert_eq!(r.format.kind(), DocKind::Text);
    }

    #[test]
    fn binary_garbage_is_unknown_but_still_a_text_kind() {
        let r = sniff(&[0x00, 0x01, 0x02, 0xFF, 0x00]);
        assert_eq!(r.format, Unknown);
        // Falls back to a hex/text view rather than an error dialog.
        assert_eq!(r.format.kind(), DocKind::Text);
    }

    // --- extension interaction -------------------------------------------

    #[test]
    fn content_beats_a_lying_extension() {
        // The headline case from the plan: an .xls that is really a ZIP.
        let zip = zip_with_names(&["[Content_Types].xml", "xl/workbook.xml"]);
        let r = sniff_with_hint(&zip, "quarterly-report.xls");
        assert_eq!(r.format, Xlsx, "content must win over the extension");

        // And a .pdf that is really a DOCX.
        let docx = zip_with_names(&["[Content_Types].xml", "word/document.xml"]);
        assert_eq!(sniff_with_hint(&docx, "contract.pdf").format, Docx);
    }

    #[test]
    fn extension_only_refines_ambiguous_text() {
        let csv = b"name,qty\nwidget,4\n";
        assert_eq!(
            sniff(csv).format,
            PlainText,
            "content alone cannot tell CSV from text"
        );
        assert_eq!(sniff_with_hint(csv, "data.csv").format, Csv);
        assert_eq!(sniff_with_hint(b"# Title\n", "notes.md").format, Markdown);
    }

    #[test]
    fn extension_never_relabels_binary_content() {
        let png = b"\x89PNG\r\n\x1a\n........";
        assert_eq!(sniff_with_hint(png, "sneaky.csv").format, Png);
    }

    #[test]
    fn missing_extension_is_harmless() {
        assert_eq!(
            sniff_with_hint(b"plain text here", "README").format,
            PlainText
        );
    }

    // --- mapping ----------------------------------------------------------

    #[test]
    fn kinds_map_correctly() {
        assert_eq!(Docx.kind(), DocKind::Word);
        assert_eq!(Xlsx.kind(), DocKind::Sheet);
        assert_eq!(Csv.kind(), DocKind::Sheet);
        assert_eq!(Pptx.kind(), DocKind::Slide);
        assert_eq!(Epub.kind(), DocKind::Ebook);
        assert_eq!(Heic.kind(), DocKind::Image);
    }

    #[test]
    fn v1_scope_matches_the_plan() {
        // §3.2: PDF, images, text/CSV and archives ship in v1.0.
        assert!(Pdf.supported_in_v1());
        assert!(Jpeg.supported_in_v1());
        assert!(Csv.supported_in_v1());
        assert!(Zip.supported_in_v1());
        // Office formats are v2.0.
        assert!(!Docx.supported_in_v1());
        assert!(!Xlsx.supported_in_v1());
        assert!(!Pptx.supported_in_v1());
    }

    #[test]
    fn every_format_has_a_mime_type() {
        for f in [
            Pdf,
            Docx,
            Xlsx,
            Pptx,
            Odt,
            Ods,
            Odp,
            Doc,
            Xls,
            Ppt,
            Ole2Unknown,
            Rtf,
            Epub,
            Jpeg,
            Png,
            Gif,
            Bmp,
            Tiff,
            WebP,
            Heic,
            Svg,
            PlainText,
            Csv,
            Markdown,
            Json,
            Xml,
            Zip,
            Rar,
            SevenZip,
            Gzip,
            Tar,
            Unknown,
        ] {
            assert!(!f.mime().is_empty(), "{f:?} has no mime type");
        }
    }

    #[test]
    fn truncated_input_never_panics() {
        // Fuzz-lite: every prefix of every signature must be handled.
        let samples: &[&[u8]] = &[
            b"%PDF-1.7",
            b"PK\x03\x04",
            &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1],
            b"RIFF\x00\x00\x00\x00WEBP",
            b"{\\rtf1",
            b"\x89PNG\r\n\x1a\n",
        ];
        for s in samples {
            for n in 0..=s.len() {
                let _ = sniff(&s[..n]);
                let _ = sniff_with_hint(&s[..n], "x.bin");
            }
        }
    }
}
