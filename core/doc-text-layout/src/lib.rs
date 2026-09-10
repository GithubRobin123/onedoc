//! Text shaping, line breaking and bidi via rustybuzz + ICU4X.
//!
//! Plan reference: `software/MASTER-PLAN.md` section 12.7.
//!
//! STATUS: scaffolded in Phase 0. Not yet implemented.

/// Crate identity, used by the FFI layer to report which engines are linked.
pub const CRATE_NAME: &str = "doc-text-layout";

/// Plan section this crate implements.
pub const PLAN_SECTION: &str = "12.7";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_registered() {
        assert_eq!(super::CRATE_NAME, "doc-text-layout");
        assert!(!super::PLAN_SECTION.is_empty());
    }
}
