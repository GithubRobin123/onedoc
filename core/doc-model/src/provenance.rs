//! Round-trip safety — the mechanism behind the "never corrupt" guarantee.
//!
//! See `software/MASTER-PLAN.md` §15.3.
//!
//! Real documents contain pivot caches, slicers, Power Query definitions, VBA
//! projects, custom XML and revision data that we will never model. Silently
//! dropping them on save is the classic *"this app corrupted my file"*
//! complaint, and it is permanently an S0 severity (§16.7).
//!
//! The defence is bookkeeping: on open we record **every part we did not fully
//! understand**. On save, that record decides whether writing in place is safe,
//! safe-with-splicing, or must be refused outright.

/// A part of the source file that we parsed incompletely or not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownPart {
    /// Package-relative path (`word/vbaProject.bin`) or a format-specific
    /// locator (`xl/pivotCache/pivotCacheDefinition1.xml`).
    pub path: String,
    /// Byte range in the original file, so it can be copied out verbatim.
    pub span: Option<(u64, u64)>,
    /// Why it is unknown — shown to the user when a save is refused.
    pub reason: UnknownReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownReason {
    /// We recognise the part but have not implemented it.
    NotImplemented,
    /// We do not recognise the part at all (vendor extension, future spec).
    Unrecognised,
    /// Recognised and deliberately not executed or modelled (e.g. VBA, §3.1).
    IntentionallyIgnored,
    /// Present but malformed; we recovered around it.
    Malformed,
}

impl UnknownReason {
    /// Whether a part with this reason can be safely copied through untouched.
    ///
    /// Malformed parts cannot: we do not know their true extent, so copying
    /// them risks writing a file that is broken in a *different* way.
    pub fn is_copyable(self) -> bool {
        !matches!(self, UnknownReason::Malformed)
    }
}

/// How completely we understood the document we opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fidelity {
    /// Every part parsed and modelled. Safe to rewrite from the IR.
    Full,
    /// Some parts unmodelled but all of them copyable verbatim.
    Partial,
    /// Contains parts we cannot safely reproduce.
    Unsafe,
}

/// What the application layer is allowed to do when the user hits Save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveDecision {
    /// Rewrite the file freely from the IR.
    Rewrite,
    /// Splice the user's edits into the original bytes, copying every unknown
    /// part through untouched.
    Splice,
    /// Refuse to overwrite. Offer "Export as new file" or "Save a copy as PDF".
    Refuse { reason: String },
}

/// Which regions of the document the user's pending edits touch.
#[derive(Debug, Clone, Default)]
pub struct EditScope {
    /// Paths the edit modifies (`word/document.xml`).
    pub touched: Vec<String>,
}

impl EditScope {
    pub fn touching(paths: &[&str]) -> Self {
        Self {
            touched: paths.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.touched.is_empty()
    }
}

/// Retained knowledge about the file as it was on disk.
#[derive(Debug, Clone, Default)]
pub struct Provenance {
    /// Size of the original file, for sanity-checking a splice.
    pub original_len: u64,
    /// Parts we did not fully understand.
    pub unknown: Vec<UnknownPart>,
    /// True when the source was produced by a writer we have specific
    /// round-trip test coverage for.
    pub known_producer: bool,
}

impl Provenance {
    /// A document we authored ourselves, so nothing is unknown.
    pub fn native(len: u64) -> Self {
        Self {
            original_len: len,
            unknown: Vec::new(),
            known_producer: true,
        }
    }

    pub fn record(&mut self, part: UnknownPart) {
        self.unknown.push(part);
    }

    pub fn fidelity(&self) -> Fidelity {
        if self.unknown.is_empty() {
            Fidelity::Full
        } else if self.unknown.iter().all(|p| p.reason.is_copyable()) {
            Fidelity::Partial
        } else {
            Fidelity::Unsafe
        }
    }

    /// **The save gate.** Every write path must consult this and honour the
    /// answer; a PR touching a save path must say how it does (§16.4).
    pub fn decide_save(&self, scope: &EditScope) -> SaveDecision {
        // A non-copyable part means we cannot reproduce the file at all.
        if let Some(bad) = self.unknown.iter().find(|p| !p.reason.is_copyable()) {
            return SaveDecision::Refuse {
                reason: format!(
                    "'{}' is malformed and cannot be reproduced safely",
                    bad.path
                ),
            };
        }

        // Editing a part we never understood would destroy it.
        for path in &scope.touched {
            if let Some(hit) = self.unknown.iter().find(|p| &p.path == path) {
                return SaveDecision::Refuse {
                    reason: format!(
                        "the edit modifies '{}', which this version does not fully understand",
                        hit.path
                    ),
                };
            }
        }

        match self.fidelity() {
            Fidelity::Full => SaveDecision::Rewrite,
            Fidelity::Partial => SaveDecision::Splice,
            // Unreachable given the check above, but stated explicitly rather
            // than relying on that reasoning holding after a future edit.
            Fidelity::Unsafe => SaveDecision::Refuse {
                reason: "document contains parts that cannot be reproduced".to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(path: &str, reason: UnknownReason) -> UnknownPart {
        UnknownPart {
            path: path.to_string(),
            span: Some((0, 10)),
            reason,
        }
    }

    #[test]
    fn nothing_unknown_is_full_fidelity_and_rewrites() {
        let p = Provenance::native(1234);
        assert_eq!(p.fidelity(), Fidelity::Full);
        assert_eq!(p.decide_save(&EditScope::default()), SaveDecision::Rewrite);
    }

    #[test]
    fn copyable_unknowns_allow_splicing() {
        let mut p = Provenance::default();
        p.record(part(
            "word/vbaProject.bin",
            UnknownReason::IntentionallyIgnored,
        ));
        p.record(part("customXml/item1.xml", UnknownReason::Unrecognised));
        assert_eq!(p.fidelity(), Fidelity::Partial);
        assert_eq!(
            p.decide_save(&EditScope::touching(&["word/document.xml"])),
            SaveDecision::Splice
        );
    }

    #[test]
    fn malformed_part_refuses_save_entirely() {
        let mut p = Provenance::default();
        p.record(part("xl/worksheets/sheet1.xml", UnknownReason::Malformed));
        assert_eq!(p.fidelity(), Fidelity::Unsafe);
        assert!(matches!(
            p.decide_save(&EditScope::default()),
            SaveDecision::Refuse { .. }
        ));
    }

    #[test]
    fn editing_an_unknown_part_refuses_save() {
        let mut p = Provenance::default();
        p.record(part(
            "xl/pivotCache/def1.xml",
            UnknownReason::NotImplemented,
        ));

        // Editing an unrelated part is fine: splice around it.
        assert_eq!(
            p.decide_save(&EditScope::touching(&["xl/worksheets/sheet1.xml"])),
            SaveDecision::Splice
        );

        // Editing the unknown part itself must be refused.
        let decision = p.decide_save(&EditScope::touching(&["xl/pivotCache/def1.xml"]));
        match decision {
            SaveDecision::Refuse { reason } => {
                assert!(
                    reason.contains("pivotCache"),
                    "reason must name the part: {reason}"
                );
            }
            other => panic!("expected refusal, got {other:?}"),
        }
    }

    #[test]
    fn malformed_is_the_only_non_copyable_reason() {
        assert!(UnknownReason::NotImplemented.is_copyable());
        assert!(UnknownReason::Unrecognised.is_copyable());
        assert!(UnknownReason::IntentionallyIgnored.is_copyable());
        assert!(!UnknownReason::Malformed.is_copyable());
    }
}
