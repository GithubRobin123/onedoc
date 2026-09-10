//! Streaming text, CSV, Markdown and JSON with encoding detection.
//!
//! Plan reference: `software/MASTER-PLAN.md` section 12.5.
//!
//! STATUS: scaffolded in Phase 0. Not yet implemented.

/// Crate identity, used by the FFI layer to report which engines are linked.
pub const CRATE_NAME: &str = "doc-text";

/// Plan section this crate implements.
pub const PLAN_SECTION: &str = "12.5";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_registered() {
        assert_eq!(super::CRATE_NAME, "doc-text");
        assert!(!super::PLAN_SECTION.is_empty());
    }
}
