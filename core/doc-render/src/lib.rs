//! Display lists to tiles: raster scheduling and the bounded tile cache.
//!
//! Plan reference: `software/MASTER-PLAN.md` section 9.
//!
//! STATUS: scaffolded in Phase 0. Not yet implemented.

/// Crate identity, used by the FFI layer to report which engines are linked.
pub const CRATE_NAME: &str = "doc-render";

/// Plan section this crate implements.
pub const PLAN_SECTION: &str = "9";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_registered() {
        assert_eq!(super::CRATE_NAME, "doc-render");
        assert!(!super::PLAN_SECTION.is_empty());
    }
}
