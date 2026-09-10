//! Spreadsheets: sparse cell store, number formats, formula engine.
//!
//! Plan reference: `software/MASTER-PLAN.md` section 12.6.
//!
//! STATUS: scaffolded in Phase 0. Not yet implemented.

/// Crate identity, used by the FFI layer to report which engines are linked.
pub const CRATE_NAME: &str = "doc-sheet";

/// Plan section this crate implements.
pub const PLAN_SECTION: &str = "12.6";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_registered() {
        assert_eq!(super::CRATE_NAME, "doc-sheet");
        assert!(!super::PLAN_SECTION.is_empty());
    }
}
