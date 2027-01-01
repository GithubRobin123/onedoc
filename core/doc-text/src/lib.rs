//! Streaming text, CSV, Markdown and JSON with encoding detection.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.5.
//!
//! Cheap to build, disproportionately loved. The hard parts here are not
//! parsing — they are the things that make a text viewer feel *correct*:
//!
//! - **Encoding detection.** A `.txt` from a Windows machine is very often
//!   Windows-1252, not UTF-8. Guessing wrong turns every apostrophe into `â€™`.
//! - **Line-ending preservation.** Never silently convert CRLF to LF (§12.5).
//! - **Never load the whole file.** A 2 GB log must open instantly (§15.1).

pub mod csv;

use doc_model::{DocError, DocResult};

pub use csv::{parse_csv, sniff_delimiter, CsvTable};

/// How much of a file we decode for the viewer's first screen.
///
/// The rest is read on demand. 1 MiB is far more than a screen holds and keeps
/// the §15.1 budget reachable on a 2 GB log file.
pub const DEFAULT_READ_LIMIT: usize = 1024 * 1024;

/// Text decoded from bytes, plus what we learned doing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub text: String,
    /// Whatwg name of the detected encoding, e.g. `UTF-8`, `windows-1252`.
    pub encoding: &'static str,
    /// True when a BOM decided the encoding, rather than a heuristic.
    pub had_bom: bool,
    /// The dominant line ending. Preserved on save; never silently converted.
    pub line_ending: LineEnding,
    /// True when we stopped at the read limit rather than end of file.
    pub truncated: bool,
    /// Total bytes in the source file.
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
    Cr,
    /// No line break found at all.
    None,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
            LineEnding::Cr => "CR",
            LineEnding::None => "none",
        }
    }

    /// Detect the dominant ending. CRLF is counted first so that a CRLF file
    /// is not misreported as LF — every CRLF contains an LF.
    pub fn detect(s: &str) -> LineEnding {
        let crlf = s.matches("\r\n").count();
        let total_lf = s.matches('\n').count();
        let total_cr = s.matches('\r').count();
        let lone_lf = total_lf.saturating_sub(crlf);
        let lone_cr = total_cr.saturating_sub(crlf);

        if crlf == 0 && lone_lf == 0 && lone_cr == 0 {
            return LineEnding::None;
        }
        if crlf >= lone_lf && crlf >= lone_cr {
            LineEnding::Crlf
        } else if lone_lf >= lone_cr {
            LineEnding::Lf
        } else {
            LineEnding::Cr
        }
    }
}

/// Decode bytes to text, detecting the encoding.
///
/// Order matters: a BOM is authoritative and is checked before any heuristic,
/// because `chardetng` can and does disagree with an explicit BOM.
pub fn decode(bytes: &[u8], total_bytes: u64, truncated: bool) -> DecodedText {
    // 1. BOM wins outright.
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let (text, _, _) = enc.decode(&bytes[bom_len..]);
        let text = text.into_owned();
        let line_ending = LineEnding::detect(&text);
        return DecodedText {
            text,
            encoding: enc.name(),
            had_bom: true,
            line_ending,
            truncated,
            total_bytes,
        };
    }

    // 2. Valid UTF-8 is overwhelmingly the common case and is unambiguous.
    if let Ok(s) = std::str::from_utf8(bytes) {
        let line_ending = LineEnding::detect(s);
        return DecodedText {
            text: s.to_string(),
            encoding: "UTF-8",
            had_bom: false,
            line_ending,
            truncated,
            total_bytes,
        };
    }

    // 3. Fall back to statistical detection for legacy codepages.
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, !truncated);
    let enc = detector.guess(None, true);
    let (text, _, _) = enc.decode(bytes);
    let text = text.into_owned();
    let line_ending = LineEnding::detect(&text);
    DecodedText {
        text,
        encoding: enc.name(),
        had_bom: false,
        line_ending,
        truncated,
        total_bytes,
    }
}

/// Read and decode the head of a text file.
///
/// Never reads more than `limit` bytes, so a multi-gigabyte log opens as fast
/// as a small one.
pub fn read_head(path: &std::path::Path, limit: usize) -> DocResult<DecodedText> {
    use std::io::Read;

    let mut file = std::fs::File::open(path).map_err(|e| DocError::Io(e.to_string()))?;
    let total = file
        .metadata()
        .map(|m| m.len())
        .map_err(|e| DocError::Io(e.to_string()))?;

    let want = limit;
    let mut buf = vec![0u8; want];
    let mut filled = 0usize;
    loop {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => {
                filled += n;
                if filled >= want {
                    break;
                }
            }
            Err(e) => return Err(DocError::Io(e.to_string())),
        }
    }
    buf.truncate(filled);

    let truncated = (filled as u64) < total;

    // Do not split a multi-byte sequence at the limit: trim back to a
    // boundary, otherwise the last character decodes as a replacement char on
    // every single read.
    //
    // `error_len() == None` means specifically "input ended mid-sequence",
    // which is the case we caused and must repair. `Some(n)` means a genuinely
    // invalid byte earlier in the buffer — that is a real encoding signal, and
    // trimming it would hide the fact that this is not UTF-8 at all, so leave
    // it for the detector below.
    if truncated {
        if let Err(e) = std::str::from_utf8(&buf) {
            if e.error_len().is_none() {
                buf.truncate(e.valid_up_to());
            }
        }
    }

    Ok(decode(&buf, total, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_ascii_is_utf8() {
        let d = decode(b"hello world", 11, false);
        assert_eq!(d.encoding, "UTF-8");
        assert_eq!(d.text, "hello world");
        assert!(!d.had_bom);
    }

    #[test]
    fn utf8_bom_is_stripped_and_reported() {
        let mut v = vec![0xEF, 0xBB, 0xBF];
        v.extend_from_slice("héllo".as_bytes());
        let d = decode(&v, v.len() as u64, false);
        assert!(d.had_bom);
        assert_eq!(d.text, "héllo", "the BOM must not appear in the text");
    }

    #[test]
    fn utf16le_bom_decodes() {
        // "hi" in UTF-16LE with BOM.
        let v = vec![0xFF, 0xFE, b'h', 0x00, b'i', 0x00];
        let d = decode(&v, v.len() as u64, false);
        assert!(d.had_bom);
        assert_eq!(d.text, "hi");
        assert!(d.encoding.starts_with("UTF-16"));
    }

    #[test]
    fn windows_1252_is_detected_not_mangled() {
        // 0x92 is a right single quote in Windows-1252 and invalid UTF-8.
        // Getting this wrong is the classic "it shows as a black diamond" bug.
        let mut v = b"Robin".to_vec();
        v.push(0x92);
        v.extend_from_slice(b"s file, caf");
        v.push(0xE9); // e-acute
        let d = decode(&v, v.len() as u64, false);
        assert_ne!(
            d.encoding, "UTF-8",
            "must not claim invalid bytes are UTF-8"
        );
        assert!(d.text.contains("Robin"), "got {:?}", d.text);
        assert!(
            !d.text.contains('\u{FFFD}'),
            "should not contain replacement chars"
        );
    }

    #[test]
    fn crlf_is_detected_not_reported_as_lf() {
        // Every CRLF contains an LF, so a naive count says "LF". That would
        // silently rewrite line endings on save.
        assert_eq!(LineEnding::detect("a\r\nb\r\nc"), LineEnding::Crlf);
    }

    #[test]
    fn line_endings_detected() {
        assert_eq!(LineEnding::detect("a\nb\nc"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\rb\rc"), LineEnding::Cr);
        assert_eq!(LineEnding::detect("no breaks here"), LineEnding::None);
        assert_eq!(LineEnding::detect(""), LineEnding::None);
    }

    #[test]
    fn mixed_endings_pick_the_dominant_one() {
        assert_eq!(LineEnding::detect("a\r\nb\r\nc\nd"), LineEnding::Crlf);
        assert_eq!(LineEnding::detect("a\nb\nc\r\nd"), LineEnding::Lf);
    }

    #[test]
    fn empty_input_is_valid() {
        let d = decode(b"", 0, false);
        assert_eq!(d.text, "");
        assert_eq!(d.line_ending, LineEnding::None);
    }

    #[test]
    fn reads_only_the_limit_and_flags_truncation() {
        let path = std::env::temp_dir().join("onedoc_text_limit.txt");
        let big = "x".repeat(10_000);
        std::fs::write(&path, &big).unwrap();

        let d = read_head(&path, 1000).unwrap();
        assert_eq!(d.text.len(), 1000);
        assert!(d.truncated);
        assert_eq!(d.total_bytes, 10_000);

        let full = read_head(&path, 100_000).unwrap();
        assert!(!full.truncated);
        assert_eq!(full.text.len(), 10_000);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn truncation_does_not_split_a_multibyte_character() {
        let path = std::env::temp_dir().join("onedoc_text_split.txt");
        // Each 'é' is two bytes; cutting at an odd limit lands mid-character.
        std::fs::write(&path, "é".repeat(100)).unwrap();
        let d = read_head(&path, 51).unwrap();
        assert!(
            !d.text.contains('\u{FFFD}'),
            "must trim to a character boundary, got {:?}",
            &d.text[d.text.len().saturating_sub(10)..]
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_file_is_an_error_not_a_panic() {
        let p = std::env::temp_dir().join("onedoc_definitely_missing_9271.txt");
        assert!(read_head(&p, 1024).is_err());
    }
}

/// Write text back to disk, preserving the encoding and line endings the file
/// had when it was opened.
///
/// Plan reference: §12.5 ("never silently convert CRLF"), §15.3 (atomic save).
///
/// Two properties matter here and both are easy to get wrong:
///
/// 1. **Line endings.** A CRLF file edited on a machine that writes LF would
///    come back with every line changed, which makes a one-word edit look like
///    a total rewrite in any diff. The original ending is re-applied.
/// 2. **Encoding.** A Windows-1252 file re-saved as UTF-8 changes bytes the
///    user never touched. We re-encode to the original charset where we can,
///    and say so when we cannot.
///
/// The write is atomic: temp file, then rename. A crash mid-write must not
/// leave a truncated document where a whole one used to be.
pub fn write_text(
    path: &std::path::Path,
    text: &str,
    encoding_name: &str,
    line_ending: LineEnding,
    write_bom: bool,
) -> DocResult<()> {
    // Normalise to LF first so the conversion is from one known state.
    let normalised = text.replace("\r\n", "\n").replace('\r', "\n");
    let bodied = match line_ending {
        LineEnding::Crlf => normalised.replace('\n', "\r\n"),
        LineEnding::Cr => normalised.replace('\n', "\r"),
        LineEnding::Lf | LineEnding::None => normalised,
    };

    let mut bytes: Vec<u8> = Vec::with_capacity(bodied.len() + 3);

    let encoding = encoding_rs::Encoding::for_label(encoding_name.as_bytes());
    match encoding {
        Some(enc) if enc != encoding_rs::UTF_8 => {
            let (encoded, _, had_unmappable) = enc.encode(&bodied);
            if had_unmappable {
                // The user typed a character the original encoding cannot
                // represent. Silently substituting '?' would corrupt their
                // text, so refuse and let the caller offer "save as UTF-8".
                return Err(DocError::UnsafeSave {
                    reason: format!(
                        "some characters cannot be written in {}. Save as UTF-8 instead.",
                        enc.name()
                    ),
                });
            }
            bytes.extend_from_slice(&encoded);
        }
        _ => {
            if write_bom {
                bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            bytes.extend_from_slice(bodied.as_bytes());
        }
    }

    write_atomic(path, &bytes)
}

/// Write to a temp file then rename, so a crash cannot truncate the original.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> DocResult<()> {
    let tmp = path.with_extension(format!(
        "{}.onedoc-tmp",
        path.extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    std::fs::write(&tmp, bytes).map_err(|e| DocError::Io(e.to_string()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        DocError::Io(e.to_string())
    })
}

#[cfg(test)]
mod save_tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn round_trips_utf8_with_lf() {
        let p = tmp("save_lf.txt");
        write_text(&p, "a\nb\nc", "UTF-8", LineEnding::Lf, false).unwrap();
        let back = read_head(&p, 1024).unwrap();
        assert_eq!(back.text, "a\nb\nc");
        assert_eq!(back.line_ending, LineEnding::Lf);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn preserves_crlf_line_endings() {
        // The headline requirement: a CRLF file must not come back as LF.
        let p = tmp("save_crlf.txt");
        write_text(&p, "a\nb\nc", "UTF-8", LineEnding::Crlf, false).unwrap();
        let raw = std::fs::read(&p).unwrap();
        assert_eq!(raw, b"a\r\nb\r\nc", "CRLF must be written");
        let back = read_head(&p, 1024).unwrap();
        assert_eq!(back.line_ending, LineEnding::Crlf);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn mixed_input_endings_are_normalised_to_the_target() {
        let p = tmp("save_mixed.txt");
        write_text(&p, "a\r\nb\nc\rd", "UTF-8", LineEnding::Crlf, false).unwrap();
        let raw = std::fs::read(&p).unwrap();
        assert_eq!(raw, b"a\r\nb\r\nc\r\nd");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn writes_and_preserves_a_bom() {
        let p = tmp("save_bom.txt");
        write_text(&p, "hi", "UTF-8", LineEnding::Lf, true).unwrap();
        let raw = std::fs::read(&p).unwrap();
        assert_eq!(&raw[..3], &[0xEF, 0xBB, 0xBF]);
        let back = read_head(&p, 1024).unwrap();
        assert!(back.had_bom);
        assert_eq!(back.text, "hi", "the BOM must not leak into the text");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn re_encodes_to_the_original_legacy_charset() {
        let p = tmp("save_1252.txt");
        // All of these are representable in Windows-1252.
        write_text(&p, "café — naïve", "windows-1252", LineEnding::Lf, false).unwrap();
        let raw = std::fs::read(&p).unwrap();
        assert!(
            std::str::from_utf8(&raw).is_err(),
            "should be 1252 bytes, not UTF-8"
        );
        let back = read_head(&p, 1024).unwrap();
        assert_eq!(back.text, "café — naïve", "must round trip through 1252");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn refuses_to_mangle_characters_the_encoding_cannot_hold() {
        // Devanagari cannot be written as Windows-1252. Substituting '?' would
        // silently destroy the user's text, so this must refuse.
        let p = tmp("save_unmappable.txt");
        let err = write_text(&p, "नमस्ते", "windows-1252", LineEnding::Lf, false).unwrap_err();
        assert!(matches!(err, DocError::UnsafeSave { .. }), "got {err:?}");
        assert!(!p.exists(), "nothing should have been written");
    }

    #[test]
    fn unknown_encoding_falls_back_to_utf8() {
        let p = tmp("save_unknown_enc.txt");
        write_text(&p, "ok", "not-a-real-charset", LineEnding::Lf, false).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"ok");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn overwriting_an_existing_file_leaves_no_temp_behind() {
        let p = tmp("save_overwrite.txt");
        std::fs::write(&p, "old content").unwrap();
        write_text(&p, "new content", "UTF-8", LineEnding::Lf, false).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "new content");

        let stray = p.with_extension("txt.onedoc-tmp");
        assert!(!stray.exists(), "the temp file must be renamed, not left");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn empty_text_writes_an_empty_file() {
        let p = tmp("save_empty.txt");
        write_text(&p, "", "UTF-8", LineEnding::None, false).unwrap();
        assert_eq!(std::fs::read(&p).unwrap().len(), 0);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn writing_to_an_unwritable_path_is_an_error_not_a_panic() {
        let p = std::path::Path::new("Z:/definitely/not/a/real/path/x.txt");
        assert!(write_text(p, "x", "UTF-8", LineEnding::Lf, false).is_err());
    }
}
