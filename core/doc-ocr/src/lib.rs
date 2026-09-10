//! Platform OCR bridge and searchable-PDF text layer construction.
//!
//! Plan reference: `software/MASTER-PLAN.md` section 12.4.
//!
//! STATUS: scaffolded in Phase 0. Not yet implemented.

/// Crate identity, used by the FFI layer to report which engines are linked.
pub const CRATE_NAME: &str = "doc-ocr";

/// Plan section this crate implements.
pub const PLAN_SECTION: &str = "12.4";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_registered() {
        assert_eq!(super::CRATE_NAME, "doc-ocr");
        assert!(!super::PLAN_SECTION.is_empty());
    }
}
