//! Memory-mapped IO, format sniffing, and hostile-input resource limits.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.1, §14.1, §15.1.
//!
//! Two absolute rules live in this crate:
//!
//! 1. **Never `read_to_end` a document.** Documents are memory-mapped and read
//!    incrementally, or the 200 MB PDF budget in §15.1 is unreachable.
//! 2. **Every input is hostile.** This crate is the first thing to touch bytes
//!    that arrived over WhatsApp, so the limits in [`limits`] are not optional.

#![forbid(unsafe_code)]

pub mod deflate;
pub mod limits;
pub mod sniff;
pub mod xml;
pub mod zip;

pub use deflate::{inflate, inflate_zlib, InflateError};
pub use limits::{Limits, LimitsError};
pub use sniff::{sniff, sniff_with_hint, Confidence, FileFormat, SniffResult, SNIFF_WINDOW};
pub use xml::{collect_text_of, decode_entities, escape, Event, XmlError, XmlReader};
pub use zip::{ZipArchive, ZipEntry, ZipError, ZipWriter};
