//! Hostile-input resource limits.
//!
//! Plan reference: §14.1.
//!
//! This app's entire purpose is opening untrusted files that arrived over
//! WhatsApp. Rust removes memory-corruption bugs by construction, but it does
//! **not** protect against resource exhaustion: a 42 KB ZIP that inflates to
//! 4.5 PB will happily OOM-kill a safe program.
//!
//! So every container parser routes its accounting through [`LimitTracker`],
//! and the caps are enforced *while* inflating, never after.

/// Caps applied to any container (ZIP/OOXML/ODF/EPUB, PDF streams, archives).
///
/// Defaults are chosen against the §15.1 budget: peak RSS under 400 MB for a
/// single open document on a 3 GB device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Total uncompressed bytes we will produce from one container.
    pub max_total_uncompressed: u64,
    /// Uncompressed bytes for any single entry.
    pub max_entry_uncompressed: u64,
    /// Compression ratio ceiling, checked per entry once it passes
    /// `ratio_grace_bytes`. Legitimate XML compresses ~20x; 1000x is an attack.
    pub max_ratio: u64,
    /// Below this size, ratio is not checked — tiny entries have wild ratios
    /// for boring reasons (a 12-byte file in a 1-byte-payload header).
    pub ratio_grace_bytes: u64,
    /// Entry count ceiling.
    pub max_entries: u32,
    /// Nesting depth for containers inside containers.
    pub max_nesting: u8,
    /// XML element nesting depth (billion-laughs / deep-tree defence).
    pub max_xml_depth: u16,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_total_uncompressed: 2 * 1024 * 1024 * 1024, // 2 GiB
            max_entry_uncompressed: 512 * 1024 * 1024,      // 512 MiB
            max_ratio: 200,
            ratio_grace_bytes: 64 * 1024,
            max_entries: 100_000,
            max_nesting: 4,
            max_xml_depth: 256,
        }
    }
}

impl Limits {
    /// Tighter caps for mobile, where the OOM killer is unforgiving.
    pub fn mobile() -> Self {
        Self {
            max_total_uncompressed: 512 * 1024 * 1024, // 512 MiB
            max_entry_uncompressed: 128 * 1024 * 1024, // 128 MiB
            max_entries: 50_000,
            ..Self::default()
        }
    }

    /// Permissive caps for desktop batch conversion, where the user explicitly
    /// asked to process something large.
    pub fn batch() -> Self {
        Self {
            max_total_uncompressed: 16 * 1024 * 1024 * 1024,
            max_entry_uncompressed: 4 * 1024 * 1024 * 1024,
            max_entries: 1_000_000,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LimitsError {
    #[error("archive would expand to more than {cap} bytes")]
    TotalTooLarge { cap: u64 },

    #[error("entry '{name}' would expand to {size} bytes (cap {cap})")]
    EntryTooLarge { name: String, size: u64, cap: u64 },

    #[error("entry '{name}' has compression ratio {ratio}:1 (cap {cap}:1) — likely a decompression bomb")]
    RatioExceeded { name: String, ratio: u64, cap: u64 },

    #[error("archive has more than {cap} entries")]
    TooManyEntries { cap: u32 },

    #[error("container nesting deeper than {cap}")]
    TooDeep { cap: u8 },

    #[error("xml nested deeper than {cap} elements")]
    XmlTooDeep { cap: u16 },

    #[error("entry '{name}' escapes the extraction root")]
    PathTraversal { name: String },
}

/// Running accounting for one container. Not `Sync`: one tracker per parse.
#[derive(Debug)]
pub struct LimitTracker {
    limits: Limits,
    total_out: u64,
    entries: u32,
    nesting: u8,
}

impl LimitTracker {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            total_out: 0,
            entries: 0,
            nesting: 0,
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    pub fn total_out(&self) -> u64 {
        self.total_out
    }

    /// Call before inflating each entry, with the *declared* sizes from the
    /// archive directory. Declared sizes are attacker-controlled, so
    /// [`Self::add_output`] must also be called with the real byte counts as
    /// inflation proceeds.
    pub fn begin_entry(
        &mut self,
        name: &str,
        declared_uncompressed: u64,
        compressed: u64,
    ) -> Result<(), LimitsError> {
        self.entries = self.entries.saturating_add(1);
        if self.entries > self.limits.max_entries {
            return Err(LimitsError::TooManyEntries {
                cap: self.limits.max_entries,
            });
        }

        if declared_uncompressed > self.limits.max_entry_uncompressed {
            return Err(LimitsError::EntryTooLarge {
                name: name.to_string(),
                size: declared_uncompressed,
                cap: self.limits.max_entry_uncompressed,
            });
        }

        if declared_uncompressed > self.limits.ratio_grace_bytes && compressed > 0 {
            let ratio = declared_uncompressed / compressed;
            if ratio > self.limits.max_ratio {
                return Err(LimitsError::RatioExceeded {
                    name: name.to_string(),
                    ratio,
                    cap: self.limits.max_ratio,
                });
            }
        }

        Ok(())
    }

    /// Call as bytes are actually produced. This is the cap that matters,
    /// because it cannot be lied about.
    pub fn add_output(&mut self, bytes: u64) -> Result<(), LimitsError> {
        self.total_out = self.total_out.saturating_add(bytes);
        if self.total_out > self.limits.max_total_uncompressed {
            return Err(LimitsError::TotalTooLarge {
                cap: self.limits.max_total_uncompressed,
            });
        }
        Ok(())
    }

    pub fn enter_container(&mut self) -> Result<(), LimitsError> {
        self.nesting = self.nesting.saturating_add(1);
        if self.nesting > self.limits.max_nesting {
            return Err(LimitsError::TooDeep {
                cap: self.limits.max_nesting,
            });
        }
        Ok(())
    }

    pub fn leave_container(&mut self) {
        self.nesting = self.nesting.saturating_sub(1);
    }
}

/// Reject archive entry names that escape the extraction root.
///
/// Covers `../`, absolute paths, Windows drive letters and UNC paths. Entries
/// are rejected rather than sanitised: a name this hostile means the archive is
/// not trying to be extracted normally.
pub fn check_entry_path(name: &str) -> Result<(), LimitsError> {
    let bad = name.starts_with('/')
        || name.starts_with('\\')
        || name.contains("..")
        || name.contains(":\\")
        || name.contains(":/")
        || name.starts_with("\\\\")
        // A bare drive-letter prefix such as "C:file.txt".
        || (name.len() >= 2
            && name.as_bytes()[1] == b':'
            && name.as_bytes()[0].is_ascii_alphabetic());

    if bad {
        return Err(LimitsError::PathTraversal {
            name: name.to_string(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_tighter_on_mobile_than_desktop() {
        assert!(Limits::mobile().max_total_uncompressed < Limits::default().max_total_uncompressed);
        assert!(Limits::batch().max_total_uncompressed > Limits::default().max_total_uncompressed);
    }

    #[test]
    fn normal_ooxml_entry_passes() {
        let mut t = LimitTracker::new(Limits::default());
        // 2 MB of XML compressing to 100 KB is ratio 20 — entirely normal.
        assert!(t
            .begin_entry("word/document.xml", 2_000_000, 100_000)
            .is_ok());
        assert!(t.add_output(2_000_000).is_ok());
        assert_eq!(t.total_out(), 2_000_000);
    }

    #[test]
    fn classic_zip_bomb_is_rejected_by_ratio() {
        let mut t = LimitTracker::new(Limits::default());
        // 100 MB from 1 KB is a ratio of ~100 000:1.
        let err = t
            .begin_entry("bomb.bin", 100 * 1024 * 1024, 1024)
            .unwrap_err();
        assert!(
            matches!(err, LimitsError::RatioExceeded { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn tiny_entries_are_exempt_from_ratio_check() {
        let mut t = LimitTracker::new(Limits::default());
        // 1 KB from 1 byte is ratio 1000, but too small to be an attack.
        assert!(t.begin_entry("mimetype", 1024, 1).is_ok());
    }

    #[test]
    fn oversized_single_entry_is_rejected() {
        let mut t = LimitTracker::new(Limits::mobile());
        let err = t
            .begin_entry("huge.bin", 200 * 1024 * 1024, 150 * 1024 * 1024)
            .unwrap_err();
        assert!(
            matches!(err, LimitsError::EntryTooLarge { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn lying_declared_size_is_still_caught_by_real_output() {
        let mut t = LimitTracker::new(Limits::mobile());
        // Declares a small size, so begin_entry passes...
        assert!(t.begin_entry("liar.bin", 1024, 512).is_ok());
        // ...but actually produces far more. The real-byte cap catches it.
        let cap = Limits::mobile().max_total_uncompressed;
        let err = t.add_output(cap + 1).unwrap_err();
        assert!(
            matches!(err, LimitsError::TotalTooLarge { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn many_small_entries_hit_the_count_cap() {
        let limits = Limits {
            max_entries: 3,
            ..Limits::default()
        };
        let mut t = LimitTracker::new(limits);
        assert!(t.begin_entry("a", 10, 10).is_ok());
        assert!(t.begin_entry("b", 10, 10).is_ok());
        assert!(t.begin_entry("c", 10, 10).is_ok());
        let err = t.begin_entry("d", 10, 10).unwrap_err();
        assert!(
            matches!(err, LimitsError::TooManyEntries { cap: 3 }),
            "got {err:?}"
        );
    }

    #[test]
    fn accumulated_output_hits_the_total_cap() {
        let limits = Limits {
            max_total_uncompressed: 100,
            ..Limits::default()
        };
        let mut t = LimitTracker::new(limits);
        assert!(t.add_output(60).is_ok());
        assert!(t.add_output(40).is_ok(), "exactly at the cap is allowed");
        assert!(t.add_output(1).is_err());
    }

    #[test]
    fn nesting_is_bounded_and_unwinds() {
        let limits = Limits {
            max_nesting: 2,
            ..Limits::default()
        };
        let mut t = LimitTracker::new(limits);
        assert!(t.enter_container().is_ok());
        assert!(t.enter_container().is_ok());
        assert!(t.enter_container().is_err(), "zip inside zip inside zip");
        t.leave_container();
        t.leave_container();
        // After unwinding we can descend again.
        assert!(t.enter_container().is_ok());
    }

    #[test]
    fn saturating_counters_never_panic_on_overflow() {
        let mut t = LimitTracker::new(Limits::batch());
        // Two u64::MAX additions must saturate, not wrap or panic.
        let _ = t.add_output(u64::MAX);
        let _ = t.add_output(u64::MAX);
        assert_eq!(t.total_out(), u64::MAX);
    }

    #[test]
    fn path_traversal_is_rejected() {
        for bad in [
            "../../etc/passwd",
            "..\\..\\windows\\system32\\cmd.exe",
            "/etc/shadow",
            "\\absolute\\path",
            "C:\\Windows\\evil.dll",
            "C:/Windows/evil.dll",
            "C:evil.txt",
            "\\\\server\\share\\x",
            "word/../../../escape.xml",
        ] {
            assert!(
                check_entry_path(bad).is_err(),
                "should have rejected {bad:?}"
            );
        }
    }

    #[test]
    fn legitimate_entry_paths_are_accepted() {
        for ok in [
            "word/document.xml",
            "xl/worksheets/sheet1.xml",
            "[Content_Types].xml",
            "mimetype",
            "META-INF/container.xml",
            "images/photo.2024.jpg",
            "a/b/c/d/e/deep.txt",
        ] {
            assert!(check_entry_path(ok).is_ok(), "should have accepted {ok:?}");
        }
    }
}
