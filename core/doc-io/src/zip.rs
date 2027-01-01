//! ZIP reading and writing.
//!
//! Plan reference: §12.6, §12.7 (OOXML), §14.1 (hostile containers), §15.3
//! (round-trip safety).
//!
//! DOCX, XLSX, PPTX, ODT, ODS, ODP and EPUB are all ZIP archives. This module
//! plus [`super::deflate`] is what makes any of them openable.
//!
//! ## Reading is hostile-input territory
//!
//! Every cap in [`super::limits`] is applied here, because this is where a
//! malicious archive does its damage: decompression bombs, entry-count floods,
//! path traversal, and declared sizes that lie about the real payload. The
//! declared size is treated as a *hint only* — the real byte count is what
//! gets enforced.
//!
//! ## Writing uses STORED, deliberately
//!
//! We have an inflater but no deflater, so [`ZipWriter`] emits uncompressed
//! (STORED) entries. That is fully valid ZIP: Word and Excel open such files
//! without complaint. The cost is file size; the benefit is that saving a
//! document cannot corrupt it through a compression bug we wrote ourselves.
//! A deflater can come later — it changes nothing above this layer.

use std::collections::HashMap;

use crate::deflate::inflate;
use crate::limits::{check_entry_path, LimitTracker, Limits, LimitsError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipError {
    /// No End Of Central Directory record — not a ZIP at all.
    NotZip,
    /// Structure present but inconsistent.
    Malformed(String),
    /// A compression method we do not implement.
    UnsupportedMethod(u16),
    Inflate(crate::deflate::InflateError),
    Limit(LimitsError),
    /// The requested entry is not in the archive.
    NotFound(String),
}

impl std::fmt::Display for ZipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZipError::NotZip => write!(f, "not a ZIP archive"),
            ZipError::Malformed(s) => write!(f, "malformed ZIP: {s}"),
            ZipError::UnsupportedMethod(m) => {
                write!(f, "unsupported ZIP compression method {m}")
            }
            ZipError::Inflate(e) => write!(f, "decompression failed: {e}"),
            ZipError::Limit(e) => write!(f, "{e}"),
            ZipError::NotFound(n) => write!(f, "entry not found: {n}"),
        }
    }
}

impl std::error::Error for ZipError {}

type Result<T> = std::result::Result<T, ZipError>;

const SIG_LOCAL: u32 = 0x0403_4B50;
const SIG_CENTRAL: u32 = 0x0201_4B50;
const SIG_EOCD: u32 = 0x0605_4B50;
const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

fn u16_at(b: &[u8], at: usize) -> Result<u16> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| ZipError::Malformed(format!("truncated at {at}")))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| ZipError::Malformed(format!("truncated at {at}")))
}

/// One entry from the central directory.
#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub method: u16,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    /// Offset of the local file header.
    pub local_offset: u64,
}

/// A parsed ZIP archive, borrowing the whole file's bytes.
///
/// Entry data is decompressed on demand, so opening a 50 MB XLSX to read one
/// small part does not inflate the rest (§15.1).
pub struct ZipArchive<'a> {
    data: &'a [u8],
    entries: Vec<ZipEntry>,
    index: HashMap<String, usize>,
    limits: Limits,
}

impl<'a> ZipArchive<'a> {
    pub fn open(data: &'a [u8], limits: Limits) -> Result<Self> {
        let eocd = Self::find_eocd(data).ok_or(ZipError::NotZip)?;

        let entry_count = u16_at(data, eocd + 10)? as usize;
        let cd_size = u32_at(data, eocd + 12)? as usize;
        let cd_offset = u32_at(data, eocd + 16)? as usize;

        if entry_count > limits.max_entries as usize {
            return Err(ZipError::Limit(LimitsError::TooManyEntries {
                cap: limits.max_entries,
            }));
        }
        if cd_offset.saturating_add(cd_size) > data.len() {
            return Err(ZipError::Malformed("central directory out of range".into()));
        }

        let mut entries = Vec::with_capacity(entry_count.min(4096));
        let mut index = HashMap::new();
        let mut at = cd_offset;

        for _ in 0..entry_count {
            if u32_at(data, at)? != SIG_CENTRAL {
                return Err(ZipError::Malformed(
                    "bad central directory signature".into(),
                ));
            }
            let method = u16_at(data, at + 10)?;
            let compressed = u32_at(data, at + 20)? as u64;
            let uncompressed = u32_at(data, at + 24)? as u64;
            let name_len = u16_at(data, at + 28)? as usize;
            let extra_len = u16_at(data, at + 30)? as usize;
            let comment_len = u16_at(data, at + 32)? as usize;
            let local_offset = u32_at(data, at + 42)? as u64;

            let name_start = at + 46;
            let name_bytes = data
                .get(name_start..name_start + name_len)
                .ok_or_else(|| ZipError::Malformed("truncated entry name".into()))?;
            // OOXML part names are ASCII; be lenient rather than refusing a
            // file over one odd byte in a name we may not even need.
            let name = String::from_utf8_lossy(name_bytes).into_owned();

            // Reject traversal at parse time, not at extraction time: an entry
            // named "../../evil" should never even be listed as available.
            check_entry_path(&name).map_err(ZipError::Limit)?;

            index.insert(name.clone(), entries.len());
            entries.push(ZipEntry {
                name,
                method,
                compressed_size: compressed,
                uncompressed_size: uncompressed,
                local_offset,
            });

            at = name_start + name_len + extra_len + comment_len;
        }

        Ok(Self {
            data,
            entries,
            index,
            limits,
        })
    }

    /// Scan backwards for the EOCD signature. The record may be followed by a
    /// comment of up to 64 KiB, so the position is not fixed.
    fn find_eocd(data: &[u8]) -> Option<usize> {
        if data.len() < 22 {
            return None;
        }
        let start = data.len().saturating_sub(22 + 0xFFFF);
        let mut at = data.len() - 22;
        loop {
            if u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) == SIG_EOCD
            {
                return Some(at);
            }
            if at == start {
                return None;
            }
            at -= 1;
        }
    }

    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    pub fn contains(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    /// Read and decompress one entry by name.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let idx = *self
            .index
            .get(name)
            .ok_or_else(|| ZipError::NotFound(name.to_string()))?;
        self.read_at(idx)
    }

    /// Read by index, applying the hostile-input caps.
    pub fn read_at(&self, idx: usize) -> Result<Vec<u8>> {
        let entry = self
            .entries
            .get(idx)
            .ok_or_else(|| ZipError::NotFound(format!("index {idx}")))?;

        let mut tracker = LimitTracker::new(self.limits);
        tracker
            .begin_entry(&entry.name, entry.uncompressed_size, entry.compressed_size)
            .map_err(ZipError::Limit)?;

        let lo = entry.local_offset as usize;
        if u32_at(self.data, lo)? != SIG_LOCAL {
            return Err(ZipError::Malformed(format!(
                "bad local header for {}",
                entry.name
            )));
        }
        // The local header repeats the name and extra fields; their lengths
        // may differ from the central directory's, so read them here.
        let name_len = u16_at(self.data, lo + 26)? as usize;
        let extra_len = u16_at(self.data, lo + 28)? as usize;
        let data_start = lo + 30 + name_len + extra_len;

        let compressed = entry.compressed_size as usize;
        let raw = self
            .data
            .get(data_start..data_start.saturating_add(compressed))
            .ok_or_else(|| {
                ZipError::Malformed(format!("entry data out of range for {}", entry.name))
            })?;

        // The cap the attacker cannot lie about.
        let cap = self.limits.max_entry_uncompressed as usize;

        let out = match entry.method {
            METHOD_STORED => raw.to_vec(),
            METHOD_DEFLATE => inflate(raw, cap).map_err(ZipError::Inflate)?,
            other => return Err(ZipError::UnsupportedMethod(other)),
        };

        tracker
            .add_output(out.len() as u64)
            .map_err(ZipError::Limit)?;
        Ok(out)
    }

    /// Read every entry, so a caller can preserve parts it does not
    /// understand (§15.3). Entries that fail to decompress are reported as
    /// `None` rather than aborting the whole document.
    pub fn read_all(&self) -> Vec<(String, Option<Vec<u8>>)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.name.clone(), self.read_at(i).ok()))
            .collect()
    }
}

/// Builds a ZIP archive with STORED (uncompressed) entries.
///
/// Order matters for OOXML: `[Content_Types].xml` should come first, and for
/// ODF/EPUB the `mimetype` entry must be first and stored — which this writer
/// satisfies naturally.
pub struct ZipWriter {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl Default for ZipWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl ZipWriter {
    pub fn new() -> Self {
        Self {
            out: Vec::new(),
            central: Vec::new(),
            count: 0,
        }
    }

    /// CRC-32 as ZIP requires. Computed per call rather than with a cached
    /// table: these archives have tens of entries, not millions.
    fn crc32(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = if crc & 1 != 0 { 0xEDB8_8320 } else { 0 };
                crc = (crc >> 1) ^ mask;
            }
        }
        !crc
    }

    pub fn add(&mut self, name: &str, data: &[u8]) {
        let crc = Self::crc32(data);
        let offset = self.out.len() as u32;
        let name_bytes = name.as_bytes();

        // Local file header
        self.out.extend_from_slice(&SIG_LOCAL.to_le_bytes());
        self.out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        self.out.extend_from_slice(&0u16.to_le_bytes()); // flags
        self.out.extend_from_slice(&METHOD_STORED.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        self.out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        self.out.extend_from_slice(&crc.to_le_bytes());
        self.out
            .extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.out
            .extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.out
            .extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        self.out.extend_from_slice(name_bytes);
        self.out.extend_from_slice(data);

        // Central directory record
        self.central.extend_from_slice(&SIG_CENTRAL.to_le_bytes());
        self.central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        self.central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        self.central.extend_from_slice(&0u16.to_le_bytes()); // flags
        self.central.extend_from_slice(&METHOD_STORED.to_le_bytes());
        self.central.extend_from_slice(&0u16.to_le_bytes());
        self.central.extend_from_slice(&0u16.to_le_bytes());
        self.central.extend_from_slice(&crc.to_le_bytes());
        self.central
            .extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.central
            .extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.central
            .extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        self.central.extend_from_slice(&0u16.to_le_bytes()); // extra
        self.central.extend_from_slice(&0u16.to_le_bytes()); // comment
        self.central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        self.central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        self.central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        self.central.extend_from_slice(&offset.to_le_bytes());
        self.central.extend_from_slice(name_bytes);

        self.count = self.count.saturating_add(1);
    }

    pub fn finish(mut self) -> Vec<u8> {
        let cd_offset = self.out.len() as u32;
        let cd_size = self.central.len() as u32;
        self.out.extend_from_slice(&self.central);

        self.out.extend_from_slice(&SIG_EOCD.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes()); // disk number
        self.out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out.extend_from_slice(&cd_size.to_le_bytes());
        self.out.extend_from_slice(&cd_offset.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        self.out
    }
}

impl std::fmt::Debug for ZipArchive<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deliberately does not print `data`: that is the entire archive, and
        // dumping a 50 MB XLSX into a test failure message is not a kindness.
        f.debug_struct("ZipArchive")
            .field("entries", &self.entries.len())
            .field("bytes", &self.data.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = ZipWriter::new();
        for (n, d) in parts {
            w.add(n, d);
        }
        w.finish()
    }

    #[test]
    fn writes_and_reads_back_a_single_entry() {
        let zip = build(&[("hello.txt", b"hello world")]);
        let a = ZipArchive::open(&zip, Limits::default()).unwrap();
        assert_eq!(a.entries().len(), 1);
        assert_eq!(a.read("hello.txt").unwrap(), b"hello world");
    }

    #[test]
    fn round_trips_many_entries_in_order() {
        let zip = build(&[
            ("[Content_Types].xml", b"<Types/>"),
            ("word/document.xml", b"<w:document/>"),
            ("word/_rels/document.xml.rels", b"<Relationships/>"),
        ]);
        let a = ZipArchive::open(&zip, Limits::default()).unwrap();
        assert_eq!(a.entries().len(), 3);
        assert_eq!(a.entries()[0].name, "[Content_Types].xml");
        assert_eq!(a.read("word/document.xml").unwrap(), b"<w:document/>");
        assert!(a.contains("word/_rels/document.xml.rels"));
    }

    #[test]
    fn empty_entry_round_trips() {
        let zip = build(&[("empty", b"")]);
        let a = ZipArchive::open(&zip, Limits::default()).unwrap();
        assert_eq!(a.read("empty").unwrap(), b"");
    }

    #[test]
    fn our_crc32_matches_the_known_reference_value() {
        // The canonical CRC-32 of "123456789" is 0xCBF43926.
        assert_eq!(ZipWriter::crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(ZipWriter::crc32(b""), 0);
    }

    #[test]
    fn missing_entry_is_reported_not_panicked() {
        let zip = build(&[("a", b"1")]);
        let a = ZipArchive::open(&zip, Limits::default()).unwrap();
        assert!(matches!(a.read("nope"), Err(ZipError::NotFound(_))));
        assert!(!a.contains("nope"));
    }

    #[test]
    fn non_zip_input_is_rejected() {
        assert_eq!(
            ZipArchive::open(b"this is not a zip file at all", Limits::default()).unwrap_err(),
            ZipError::NotZip
        );
        assert_eq!(
            ZipArchive::open(b"", Limits::default()).unwrap_err(),
            ZipError::NotZip
        );
    }

    #[test]
    fn truncated_archive_is_rejected() {
        let mut zip = build(&[("a", b"hello")]);
        zip.truncate(zip.len() / 2);
        assert!(ZipArchive::open(&zip, Limits::default()).is_err());
    }

    #[test]
    fn entry_count_cap_is_enforced() {
        let zip = build(&[("a", b"1"), ("b", b"2"), ("c", b"3")]);
        let limits = Limits {
            max_entries: 2,
            ..Limits::default()
        };
        assert!(matches!(
            ZipArchive::open(&zip, limits).unwrap_err(),
            ZipError::Limit(LimitsError::TooManyEntries { .. })
        ));
    }

    #[test]
    fn read_all_reports_every_entry() {
        let zip = build(&[("a", b"1"), ("b", b"22"), ("c", b"333")]);
        let a = ZipArchive::open(&zip, Limits::default()).unwrap();
        let all = a.read_all();
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].0, "c");
        assert_eq!(all[2].1.as_deref(), Some(&b"333"[..]));
    }

    #[test]
    fn unsupported_method_is_named_in_the_error() {
        // Hand-patch the method field of a stored entry to something exotic.
        let mut zip = build(&[("a", b"hello")]);
        zip[8] = 99; // local header compression method
                     // Also patch the central directory copy so parsing agrees.
        let a = ZipArchive::open(&zip, Limits::default()).unwrap();
        let cd_method_offset = {
            // Find the central signature and offset to its method field.
            let mut pos = None;
            for i in 0..zip.len().saturating_sub(4) {
                if u32::from_le_bytes([zip[i], zip[i + 1], zip[i + 2], zip[i + 3]]) == SIG_CENTRAL {
                    pos = Some(i + 10);
                    break;
                }
            }
            pos.expect("central directory present")
        };
        drop(a);
        zip[cd_method_offset] = 99;
        let a = ZipArchive::open(&zip, Limits::default()).unwrap();
        assert!(matches!(a.read("a"), Err(ZipError::UnsupportedMethod(99))));
    }
}
