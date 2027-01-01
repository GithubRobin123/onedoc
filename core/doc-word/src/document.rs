//! The editable document: open, edit, undo, save.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.7, §15.3.
//!
//! ## The splice, and why the file survives
//!
//! A DOCX is a ZIP of a dozen or more parts. This crate models exactly four of
//! them — the body, its relationships, the content types, and the numbering —
//! and then only the constructs listed in [`crate::model`]. Everything else,
//! from `styles.xml` to `vbaProject.bin`, is copied through **byte for byte**.
//!
//! Inside the body the same discipline applies one level down: a paragraph the
//! user never touched is emitted from its original byte span, not re-rendered.
//! Re-rendering every paragraph would be simpler and would slowly rot every
//! document that passes through the editor.
//!
//! ## Undo
//!
//! Undo snapshots [`EditState`], which holds the block list and the sets of
//! touched paragraphs — never the document bytes. Image bytes are behind an
//! `Arc`, so a 200-step history of a document with a 4 MB photo in it costs
//! 4 MB, not 800 MB.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use doc_io::{Limits, ZipArchive, ZipWriter};
use doc_model::{
    DocError, DocResult, EditScope, Fidelity, Provenance, SaveDecision, UnknownPart, UnknownReason,
};

use crate::model::{
    Align, Block, ImageRef, ListKind, Media, PageSetup, ParaFmt, Run, RunFmt, EMU_PER_INCH,
};
use crate::parse::{self, NumberingIndex};
use crate::render;
use crate::styles::{self, StyleTable};
use crate::theme;

/// The part holding the document body.
pub const DOCUMENT_PART: &str = "word/document.xml";
/// Relationships of the body part — rewritten when an image is inserted.
pub const DOCUMENT_RELS_PART: &str = "word/_rels/document.xml.rels";
/// Package content types — rewritten when a new media extension appears.
pub const CONTENT_TYPES_PART: &str = "[Content_Types].xml";
/// List definitions — written when a list is applied and none exists.
pub const NUMBERING_PART: &str = "word/numbering.xml";
/// Style definitions. Read so the view can draw the document's own look;
/// never written, and so never removed from the unknown-parts list.
pub const STYLES_PART: &str = "word/styles.xml";

/// How many undo steps are retained.
const UNDO_DEPTH: usize = 200;

/// The numbering ids we add start here, far above what a real document uses,
/// so the two never collide even in a file we failed to index.
const OUR_NUM_BASE: u32 = 9000;

/// Everything an undo step has to restore.
#[derive(Debug, Clone, Default)]
struct EditState {
    blocks: Vec<Block>,
    /// Source paragraphs whose content or formatting changed.
    edited: BTreeSet<usize>,
    /// Source paragraphs the user deleted.
    deleted: BTreeSet<usize>,
    /// Images added by this session.
    media: Vec<Media>,
    page: PageSetup,
    page_edited: bool,
    /// `numId`s for the bullet and numbered lists this document uses.
    bullet_num: Option<u32>,
    number_num: Option<u32>,
    /// True once we had to write or extend `word/numbering.xml` ourselves.
    numbering_written: bool,
    /// Bumped by every mutation so a caller can cheaply detect a change.
    revision: u64,
}

/// A DOCX opened for reading and editing.
pub struct WordDocument {
    /// The original file, retained for verbatim passthrough on save (§15.3).
    original: Vec<u8>,
    /// Decoded `word/document.xml`.
    document_xml: String,
    /// Byte ranges of each `<w:p>…</w:p>` in `document_xml`, in order.
    paragraph_spans: Vec<(usize, usize)>,
    /// Blocks exactly as parsed, for resolving run provenance after an edit.
    original_blocks: Vec<Block>,

    content_types_xml: String,
    rels_xml: String,
    numbering_xml: Option<String>,
    numbering: NumberingIndex,
    /// The document's own style definitions, resolved. Read, never written.
    styles: StyleTable,
    /// Highest `rIdN` in use, so a new relationship cannot collide.
    max_rel_id: u32,

    provenance: Provenance,
    /// True when the corresponding part parsed well enough to rewrite.
    can_edit_rels: bool,
    can_edit_content_types: bool,

    state: EditState,
    undo: Vec<EditState>,
    redo: Vec<EditState>,
}

impl WordDocument {
    /// Open a DOCX from bytes.
    pub fn open(bytes: &[u8], limits: Limits) -> DocResult<Self> {
        let archive = ZipArchive::open(bytes, limits).map_err(|e| DocError::Damaged {
            detail: e.to_string(),
        })?;

        let raw = archive.read(DOCUMENT_PART).map_err(|e| DocError::Damaged {
            detail: format!("this DOCX has no readable {DOCUMENT_PART}: {e}"),
        })?;
        let document_xml = String::from_utf8_lossy(&raw).into_owned();

        let read_part = |name: &str| -> Option<String> {
            archive
                .read(name)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        };

        let rels_xml = read_part(DOCUMENT_RELS_PART).unwrap_or_default();
        let content_types_xml = read_part(CONTENT_TYPES_PART).unwrap_or_default();
        let numbering_xml = read_part(NUMBERING_PART);

        // A part only counts as modelled when it actually looks like what it
        // claims to be. A truncated rels part must stay "unknown" so the save
        // gate refuses rather than us writing a plausible-looking wreck.
        let can_edit_rels = rels_xml.contains("</Relationships>");
        let can_edit_content_types = content_types_xml.contains("</Types>");

        let rels = parse::relationships(&rels_xml);
        let max_rel_id = parse::max_rel_id(&rels_xml);

        // Styles are read so the view can draw the document's own look. These
        // parts stay "unknown" for save purposes: understanding one well
        // enough to render is not the same as being able to rewrite it.
        //
        // The theme is read first, because styles point at it for their fonts
        // and colours — and in a default-template Word document that is where
        // *all* of them point.
        let theme = rels
            .values()
            .find(|part| part.starts_with("word/theme/"))
            .and_then(|part| read_part(part))
            .map(|xml| theme::parse(&xml))
            .unwrap_or_default();
        let styles = read_part(STYLES_PART)
            .map(|xml| styles::parse(&xml, &theme))
            .unwrap_or_default();
        let numbering = numbering_xml
            .as_deref()
            .map(parse::numbering)
            .unwrap_or_default();

        let mut modelled: Vec<&str> = vec![DOCUMENT_PART];
        if can_edit_rels {
            modelled.push(DOCUMENT_RELS_PART);
        }
        if can_edit_content_types {
            modelled.push(CONTENT_TYPES_PART);
        }
        if numbering_xml.is_some() {
            modelled.push(NUMBERING_PART);
        }

        // Record every part we do not model, so a save can copy them through.
        let mut provenance = Provenance {
            original_len: bytes.len() as u64,
            unknown: Vec::new(),
            known_producer: false,
        };
        for entry in archive.entries() {
            if modelled.contains(&entry.name.as_str()) {
                continue;
            }
            provenance.record(UnknownPart {
                path: entry.name.clone(),
                span: None,
                reason: if entry.name.ends_with("vbaProject.bin") {
                    UnknownReason::IntentionallyIgnored
                } else {
                    UnknownReason::NotImplemented
                },
            });
        }

        let (mut blocks, paragraph_spans) = parse::body(&document_xml, &rels);
        // `<w:numPr>` only carries a numId; which kind of list that is lives
        // in the numbering part, so the refinement happens here where both
        // are in hand.
        for (block, &(start, end)) in blocks.iter_mut().zip(paragraph_spans.iter()) {
            parse::refine_list_kind(&document_xml[start..end], &numbering, &mut block.fmt);
            block.resync();
        }

        let page = parse::page_setup(&document_xml);

        Ok(Self {
            original: bytes.to_vec(),
            original_blocks: blocks.clone(),
            document_xml,
            paragraph_spans,
            content_types_xml,
            rels_xml,
            numbering_xml,
            numbering,
            styles,
            max_rel_id,
            provenance,
            can_edit_rels,
            can_edit_content_types,
            state: EditState {
                blocks,
                page,
                ..Default::default()
            },
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    // --- reading ------------------------------------------------------------

    pub fn blocks(&self) -> &[Block] {
        &self.state.blocks
    }

    pub fn page_setup(&self) -> PageSetup {
        self.state.page
    }

    /// The document's own style definitions, resolved through `basedOn`.
    ///
    /// Empty for a document with no readable `styles.xml`, in which case the
    /// caller falls back to its own defaults — and should say so rather than
    /// pretending the document looks like that.
    pub fn styles(&self) -> &StyleTable {
        &self.styles
    }

    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    pub fn fidelity(&self) -> Fidelity {
        self.provenance.fidelity()
    }

    /// Bumped by every mutation, so a UI can tell whether to re-read.
    pub fn revision(&self) -> u64 {
        self.state.revision
    }

    /// Plain text of the whole document, for search and indexing.
    pub fn plain_text(&self) -> String {
        self.state
            .blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Words, characters (with and without spaces), and paragraphs — the
    /// counts a word processor puts in its status bar.
    pub fn statistics(&self) -> Statistics {
        let mut stats = Statistics {
            paragraphs: self
                .state
                .blocks
                .iter()
                .filter(|b| !b.text.trim().is_empty())
                .count(),
            ..Default::default()
        };
        for b in &self.state.blocks {
            stats.characters += b.text.chars().count();
            stats.characters_no_spaces += b.text.chars().filter(|c| !c.is_whitespace()).count();
            stats.words += b.text.split_whitespace().count();
            if b.image.is_some() {
                stats.images += 1;
            }
        }
        stats
    }

    /// True once anything has been changed.
    pub fn is_dirty(&self) -> bool {
        !self.state.edited.is_empty()
            || !self.state.deleted.is_empty()
            || !self.state.media.is_empty()
            || self.state.page_edited
            || self.state.blocks.iter().any(|b| b.source.is_none())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The bytes of a picture, whether it came from the file or was inserted
    /// in this session.
    pub fn image_data(&self, block: usize, limits: Limits) -> DocResult<Vec<u8>> {
        let b = self.state.blocks.get(block).ok_or(DocError::Unsupported {
            what: format!("block {block} of {}", self.state.blocks.len()),
        })?;
        let image = b.image.as_ref().ok_or(DocError::Unsupported {
            what: "this block has no picture".into(),
        })?;

        if let Some(m) = self.state.media.iter().find(|m| m.part == image.part) {
            return Ok(m.bytes.as_ref().clone());
        }

        let archive = ZipArchive::open(&self.original, limits).map_err(|e| DocError::Damaged {
            detail: e.to_string(),
        })?;
        archive.read(&image.part).map_err(|e| DocError::Damaged {
            detail: format!("cannot read '{}': {e}", image.part),
        })
    }

    /// The limitation a user must be told about before saving, if any.
    pub fn edit_warning(&self) -> Option<String> {
        let mut notes: Vec<String> = Vec::new();

        let complex = self
            .state
            .edited
            .iter()
            .filter(|&&i| {
                self.original_blocks
                    .get(i)
                    .map(|b| b.complex)
                    .unwrap_or(false)
            })
            .count();
        if complex > 0 {
            notes.push(format!(
                "{complex} edited paragraph{} contained a hyperlink, field, comment or tracked \
                 change. The text is kept, but that structure is not.",
                if complex == 1 { "" } else { "s" }
            ));
        }

        let deleted = self.state.deleted.len();
        if deleted > 0 {
            notes.push(format!(
                "{deleted} paragraph{} will be removed.",
                if deleted == 1 { " " } else { "s " }.trim_end()
            ));
        }

        if self.state.numbering_written {
            notes.push("List formatting adds a numbering definition to the file.".to_string());
        }

        if notes.is_empty() {
            None
        } else {
            Some(notes.join("\n\n"))
        }
    }

    // --- undo ---------------------------------------------------------------

    /// Snapshot the current state, then run `f` against it.
    fn mutate<T>(&mut self, f: impl FnOnce(&mut EditState) -> T) -> T {
        self.undo.push(self.state.clone());
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.state.revision += 1;
        f(&mut self.state)
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.state, prev);
        self.redo.push(current);
        self.state.revision += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.state, next);
        self.undo.push(current);
        self.state.revision += 1;
        true
    }

    // --- editing ------------------------------------------------------------

    fn check_index(&self, block: usize) -> DocResult<()> {
        if block >= self.state.blocks.len() {
            return Err(DocError::Unsupported {
                what: format!("block {block} of {}", self.state.blocks.len()),
            });
        }
        Ok(())
    }

    /// Replace a block's text, keeping the formatting of its first run.
    ///
    /// This is the simple path used by plain-text editing; richer callers use
    /// [`WordDocument::set_block_runs`].
    pub fn set_block_text(&mut self, block: usize, text: &str) -> DocResult<()> {
        self.check_index(block)?;
        let template = self.state.blocks[block]
            .runs
            .first()
            .cloned()
            .unwrap_or_default();
        let run = Run {
            text: text.to_string(),
            ..template
        };
        self.set_block_runs(block, vec![run])
    }

    /// Replace a block's content with `runs`.
    ///
    /// Run properties this crate does not model are recovered from the source
    /// run each incoming run declares through [`Run::src`], so formatting the
    /// middle of a paragraph does not strip the language or character style
    /// off the rest of it.
    pub fn set_block_runs(&mut self, block: usize, mut runs: Vec<Run>) -> DocResult<()> {
        self.check_index(block)?;
        let source = self.state.blocks[block].source;
        let original = source.and_then(|i| self.original_blocks.get(i));

        for r in &mut runs {
            r.extra = match (original, r.src) {
                (Some(o), s) if s >= 0 => o
                    .runs
                    .get(s as usize)
                    .map(|src| src.extra.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
        }
        if runs.is_empty() {
            runs.push(Run::plain(""));
        }

        self.mutate(|state| {
            let b = &mut state.blocks[block];
            b.runs = runs;
            b.resync();
            if let Some(i) = source {
                state.edited.insert(i);
            }
        });
        Ok(())
    }

    /// Apply character formatting to a byte range of a block's text.
    ///
    /// `start`/`end` index the flattened text. Runs are split at the
    /// boundaries, and each resulting run keeps its provenance so unmodelled
    /// properties survive.
    pub fn format_range(
        &mut self,
        block: usize,
        start: usize,
        end: usize,
        patch: &RunPatch,
    ) -> DocResult<()> {
        self.check_index(block)?;
        let mut runs = self.state.blocks[block].runs.clone();
        let total: usize = runs.iter().map(|r| r.text.len()).sum();
        let (start, end) = (start.min(total), end.min(total));

        // An empty selection formats the whole paragraph, which is what a
        // word processor does when you click Bold with nothing selected in an
        // otherwise-untouched paragraph.
        let (start, end) = if start >= end {
            (0, total)
        } else {
            (start, end)
        };

        split_at(&mut runs, start);
        split_at(&mut runs, end);

        let mut offset = 0usize;
        for r in &mut runs {
            let run_end = offset + r.text.len();
            if offset >= start && run_end <= end && !r.text.is_empty() {
                patch.apply(&mut r.fmt);
            }
            offset = run_end;
        }
        merge_adjacent(&mut runs);
        self.set_block_runs(block, runs)
    }

    /// Replace paragraph-level formatting.
    pub fn set_paragraph_format(&mut self, block: usize, fmt: ParaFmt) -> DocResult<()> {
        self.check_index(block)?;
        let source = self.state.blocks[block].source;
        let list = fmt.list;
        self.ensure_list_ids(list);
        self.mutate(|state| {
            let b = &mut state.blocks[block];
            b.fmt = fmt;
            b.resync();
            if let Some(i) = source {
                state.edited.insert(i);
            }
        });
        Ok(())
    }

    /// Set the alignment of a block, leaving its other properties alone.
    pub fn set_alignment(&mut self, block: usize, align: Option<Align>) -> DocResult<()> {
        self.check_index(block)?;
        let mut fmt = self.state.blocks[block].fmt.clone();
        fmt.align = align;
        self.set_paragraph_format(block, fmt)
    }

    /// Apply a named paragraph style — the Styles gallery.
    pub fn set_style(&mut self, block: usize, style_id: &str) -> DocResult<()> {
        self.check_index(block)?;
        let mut fmt = self.state.blocks[block].fmt.clone();
        fmt.style_id = style_id.to_string();
        self.set_paragraph_format(block, fmt)
    }

    /// Turn a block into (or out of) a bullet or numbered list item.
    pub fn set_list(&mut self, block: usize, list: ListKind, level: u8) -> DocResult<()> {
        self.check_index(block)?;
        let mut fmt = self.state.blocks[block].fmt.clone();
        fmt.list = list;
        fmt.list_level = level.min(8);
        if list == ListKind::None && fmt.style_id.eq_ignore_ascii_case("ListParagraph") {
            fmt.style_id.clear();
        } else if list != ListKind::None && fmt.style_id.is_empty() {
            fmt.style_id = "ListParagraph".to_string();
        }
        self.set_paragraph_format(block, fmt)
    }

    /// Shift the left indent by `delta` twips, floored at zero.
    pub fn indent(&mut self, block: usize, delta: i32) -> DocResult<()> {
        self.check_index(block)?;
        let mut fmt = self.state.blocks[block].fmt.clone();
        fmt.indent_left = (fmt.indent_left + delta).max(0);
        self.set_paragraph_format(block, fmt)
    }

    /// Insert a new paragraph at `at` (0 places it before the first block).
    pub fn insert_paragraph(&mut self, at: usize, fmt: ParaFmt, runs: Vec<Run>) -> DocResult<()> {
        if at > self.state.blocks.len() {
            return Err(DocError::Unsupported {
                what: format!("position {at} of {}", self.state.blocks.len()),
            });
        }
        let runs = if runs.is_empty() {
            vec![Run::plain("")]
        } else {
            runs
        };
        self.ensure_list_ids(fmt.list);
        self.mutate(|state| {
            state.blocks.insert(at, Block::new(fmt, runs));
        });
        Ok(())
    }

    /// Delete a block.
    ///
    /// The last remaining block is emptied rather than removed: a `<w:body>`
    /// with no paragraph makes Word offer to repair the file.
    pub fn delete_block(&mut self, block: usize) -> DocResult<()> {
        self.check_index(block)?;
        if self.state.blocks.len() == 1 {
            return self.set_block_text(block, "");
        }
        let source = self.state.blocks[block].source;
        self.mutate(|state| {
            state.blocks.remove(block);
            if let Some(i) = source {
                state.deleted.insert(i);
                state.edited.remove(&i);
            }
        });
        Ok(())
    }

    /// Replace every occurrence of `needle`, returning how many were changed.
    ///
    /// Formatting at each match's start is carried onto the replacement, which
    /// is what Word does.
    pub fn replace_all(&mut self, needle: &str, replacement: &str, match_case: bool) -> usize {
        if needle.is_empty() {
            return 0;
        }
        // Collect the work first so the borrow of `state` ends before the
        // mutations, each of which needs `&mut self`.
        let hits: Vec<(usize, Vec<usize>)> = self
            .state
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let at = find_all(&b.text, needle, match_case);
                (!at.is_empty()).then_some((i, at))
            })
            .collect();

        let mut count = 0usize;
        for (block, positions) in hits {
            let mut runs = self.state.blocks[block].runs.clone();
            // Right to left, so earlier offsets stay valid.
            for &at in positions.iter().rev() {
                replace_range(&mut runs, at, at + needle.len(), replacement);
                count += 1;
            }
            merge_adjacent(&mut runs);
            let _ = self.set_block_runs(block, runs);
        }
        count
    }

    /// Insert a picture as its own paragraph.
    ///
    /// `width_emu`/`height_emu` are the display size. Pass zero for either and
    /// it is derived from the other; pass zero for both and the picture is
    /// placed at a four-inch width, which is what Word does for an image whose
    /// intrinsic size it cannot read.
    pub fn insert_image(
        &mut self,
        at: usize,
        bytes: &[u8],
        ext: &str,
        width_emu: i64,
        height_emu: i64,
    ) -> DocResult<()> {
        if at > self.state.blocks.len() {
            return Err(DocError::Unsupported {
                what: format!("position {at} of {}", self.state.blocks.len()),
            });
        }
        if bytes.is_empty() {
            return Err(DocError::Unsupported {
                what: "an empty image".into(),
            });
        }
        if !self.can_edit_rels {
            return Err(DocError::UnsafeSave {
                reason: format!(
                    "'{DOCUMENT_RELS_PART}' could not be read, so a picture cannot be attached \
                     without risking the file"
                ),
            });
        }
        if !self.can_edit_content_types {
            return Err(DocError::UnsafeSave {
                reason: format!(
                    "'{CONTENT_TYPES_PART}' could not be read, so a picture cannot be attached \
                     without risking the file"
                ),
            });
        }

        let ext = normalise_ext(ext);
        let (cx, cy) = match (width_emu, height_emu) {
            (w, h) if w > 0 && h > 0 => (w, h),
            (w, 0) if w > 0 => (w, w * 3 / 4),
            (0, h) if h > 0 => (h * 4 / 3, h),
            _ => (EMU_PER_INCH * 4, EMU_PER_INCH * 3),
        };

        self.max_rel_id += 1;
        let rel_id = format!("rId{}", self.max_rel_id);
        // Named after the relationship, which is unique by construction, so
        // two inserts can never land on the same media part.
        let part = format!("word/media/onedoc_{}.{ext}", self.max_rel_id);

        let media = Media {
            part: part.clone(),
            rel_id: rel_id.clone(),
            ext: ext.clone(),
            bytes: Arc::new(bytes.to_vec()),
        };

        let image = ImageRef {
            rel_id,
            part,
            width_emu: cx,
            height_emu: cy,
        };

        self.mutate(|state| {
            let mut block = Block::new(
                ParaFmt {
                    align: Some(Align::Center),
                    ..Default::default()
                },
                vec![Run::plain("")],
            );
            block.image = Some(image);
            block.resync();
            state.blocks.insert(at, block);
            state.media.push(media);
        });
        Ok(())
    }

    /// Change the page size and margins.
    pub fn set_page_setup(&mut self, page: PageSetup) {
        self.mutate(|state| {
            state.page = PageSetup {
                width: page.width.max(1440),
                height: page.height.max(1440),
                margin_left: page.margin_left.max(0),
                margin_right: page.margin_right.max(0),
                margin_top: page.margin_top.max(0),
                margin_bottom: page.margin_bottom.max(0),
                landscape: page.landscape,
            };
            state.page_edited = true;
        });
    }

    /// Decide which `numId`s a list should reference, adding a numbering part
    /// only when the document does not already define a usable list.
    fn ensure_list_ids(&mut self, list: ListKind) {
        if list == ListKind::None {
            return;
        }
        let have = match list {
            ListKind::Bullet => self.state.bullet_num.or(self.numbering.bullet),
            ListKind::Number => self.state.number_num.or(self.numbering.number),
            ListKind::None => None,
        };
        if let Some(id) = have {
            match list {
                ListKind::Bullet => self.state.bullet_num = Some(id),
                ListKind::Number => self.state.number_num = Some(id),
                ListKind::None => {}
            }
            return;
        }

        // Nothing usable in the file: define our own, above anything it uses.
        let base = OUR_NUM_BASE.max(self.numbering.max_num_id + 1);
        self.state.bullet_num = Some(self.state.bullet_num.unwrap_or(base));
        self.state.number_num = Some(self.state.number_num.unwrap_or(base + 1));
        self.state.numbering_written = true;
    }

    /// The `numId` a block's list should reference.
    fn num_id_for(&self, list: ListKind) -> Option<u32> {
        match list {
            ListKind::None => None,
            ListKind::Bullet => self.state.bullet_num.or(self.numbering.bullet),
            ListKind::Number => self.state.number_num.or(self.numbering.number),
        }
    }

    // --- saving -------------------------------------------------------------

    /// Which parts a save would write.
    fn touched_parts(&self) -> Vec<&'static str> {
        let mut parts = vec![DOCUMENT_PART];
        if !self.state.media.is_empty() {
            parts.push(DOCUMENT_RELS_PART);
            parts.push(CONTENT_TYPES_PART);
        }
        if self.state.numbering_written {
            parts.push(NUMBERING_PART);
            if !parts.contains(&DOCUMENT_RELS_PART) {
                parts.push(DOCUMENT_RELS_PART);
            }
            if !parts.contains(&CONTENT_TYPES_PART) {
                parts.push(CONTENT_TYPES_PART);
            }
        }
        parts
    }

    /// What the application layer is allowed to do on save (§15.3).
    pub fn save_decision(&self) -> SaveDecision {
        let scope = if self.is_dirty() {
            EditScope::touching(&self.touched_parts())
        } else {
            EditScope::default()
        };
        self.provenance.decide_save(&scope)
    }

    /// Serialise to a new DOCX.
    pub fn to_bytes(&self, limits: Limits) -> DocResult<Vec<u8>> {
        match self.save_decision() {
            SaveDecision::Refuse { reason } => return Err(DocError::UnsafeSave { reason }),
            SaveDecision::Rewrite | SaveDecision::Splice => {}
        }

        let archive = ZipArchive::open(&self.original, limits).map_err(|e| DocError::Damaged {
            detail: e.to_string(),
        })?;

        let new_body = self.rewrite_document_xml();
        let numbering = self.new_numbering();
        let new_rels = self.new_relationships(numbering.is_some());
        let new_types = self.new_content_types(numbering.is_some());

        let mut writer = ZipWriter::new();
        let mut seen_numbering = false;

        for (i, entry) in archive.entries().iter().enumerate() {
            match entry.name.as_str() {
                DOCUMENT_PART => writer.add(&entry.name, new_body.as_bytes()),
                DOCUMENT_RELS_PART if new_rels.is_some() => {
                    writer.add(&entry.name, new_rels.as_deref().unwrap_or("").as_bytes());
                }
                CONTENT_TYPES_PART if new_types.is_some() => {
                    writer.add(&entry.name, new_types.as_deref().unwrap_or("").as_bytes());
                }
                NUMBERING_PART if numbering.is_some() => {
                    seen_numbering = true;
                    writer.add(&entry.name, numbering.as_deref().unwrap_or("").as_bytes());
                }
                _ => {
                    // Verbatim passthrough of everything we do not model.
                    let data = archive.read_at(i).map_err(|e| DocError::UnsafeSave {
                        reason: format!("cannot reproduce part '{}': {e}", entry.name),
                    })?;
                    writer.add(&entry.name, &data);
                }
            }
        }

        if let Some(xml) = &numbering {
            if !seen_numbering {
                writer.add(NUMBERING_PART, xml.as_bytes());
            }
        }
        for m in &self.state.media {
            writer.add(&m.part, m.bytes.as_ref());
        }

        Ok(writer.finish())
    }

    fn new_relationships(&self, numbering: bool) -> Option<String> {
        if self.state.media.is_empty() && !numbering {
            return None;
        }
        if !self.can_edit_rels {
            return None;
        }
        let mut xml = render::with_relationships(&self.rels_xml, &self.state.media);
        if numbering && self.numbering_xml.is_none() {
            // The numbering part is new, so it needs a relationship too.
            xml = render::with_numbering_relationship(&xml, &format!("rId{}", self.max_rel_id + 1));
        }
        Some(xml)
    }

    fn new_content_types(&self, numbering: bool) -> Option<String> {
        if self.state.media.is_empty() && !numbering {
            return None;
        }
        if !self.can_edit_content_types {
            return None;
        }
        Some(render::with_content_types(
            &self.content_types_xml,
            &self.state.media,
            numbering && self.numbering_xml.is_none(),
        ))
    }

    fn new_numbering(&self) -> Option<String> {
        if !self.state.numbering_written {
            return None;
        }
        let bullet = self.state.bullet_num?;
        let number = self.state.number_num?;
        let (b_abs, n_abs) = (
            self.numbering.max_abstract_id + 1 + OUR_NUM_BASE,
            self.numbering.max_abstract_id + 2 + OUR_NUM_BASE,
        );
        Some(match &self.numbering_xml {
            Some(existing) => render::extend_numbering(existing, bullet, number, b_abs, n_abs),
            None => render::numbering_part(bullet, number, b_abs, n_abs),
        })
    }

    /// Splice edited, inserted and deleted paragraphs into the body XML,
    /// leaving everything else alone.
    fn rewrite_document_xml(&self) -> String {
        let mut out = String::with_capacity(self.document_xml.len() + 1024);
        let mut cursor = 0usize;

        // Where each inserted block goes: the index of the source paragraph it
        // follows, or -1 for "before the first one".
        let mut inserts: BTreeMap<i64, Vec<&Block>> = BTreeMap::new();
        let mut last_source: i64 = -1;
        for b in &self.state.blocks {
            match b.source {
                Some(i) => last_source = i as i64,
                None => inserts.entry(last_source).or_default().push(b),
            }
        }

        let edited_block = |source: usize| -> Option<&Block> {
            self.state.blocks.iter().find(|b| b.source == Some(source))
        };

        for (i, &(start, end)) in self.paragraph_spans.iter().enumerate() {
            out.push_str(&self.document_xml[cursor..start]);
            cursor = end;

            if let Some(new_blocks) = inserts.get(&(i as i64 - 1)) {
                for b in new_blocks {
                    out.push_str(&self.render_new(b));
                }
            }

            if self.state.deleted.contains(&i) {
                continue;
            }
            match (self.state.edited.contains(&i), edited_block(i)) {
                (true, Some(block)) => out.push_str(&render::paragraph(
                    block,
                    Some(&self.document_xml[start..end]),
                    self.num_id_for(block.fmt.list),
                )),
                // Untouched: emit the original bytes, which is the whole point.
                _ => out.push_str(&self.document_xml[start..end]),
            }
        }

        let tail_inserts: String = inserts
            .get(&(self.paragraph_spans.len() as i64 - 1))
            .map(|blocks| blocks.iter().map(|b| self.render_new(b)).collect())
            .unwrap_or_default();

        let tail = &self.document_xml[cursor..];
        if tail_inserts.is_empty() {
            out.push_str(tail);
        } else {
            // New paragraphs belong inside the body and before the section
            // properties, or Word treats the sectPr as ending the document
            // above them.
            let at = tail
                .find("<w:sectPr")
                .or_else(|| tail.find("</w:body>"))
                .unwrap_or(tail.len());
            out.push_str(&tail[..at]);
            out.push_str(&tail_inserts);
            out.push_str(&tail[at..]);
        }

        if self.state.page_edited {
            out = render::with_page_setup(&out, &self.state.page);
        }
        out
    }

    /// Render a paragraph the user added, which has no source XML.
    fn render_new(&self, block: &Block) -> String {
        match &block.image {
            Some(img) => {
                let mut xml = render::image_paragraph(
                    &img.rel_id,
                    // DrawingML ids must be unique and non-zero.
                    self.state.media.len() as u32 + 1,
                    img.width_emu,
                    img.height_emu,
                    "Picture",
                );
                // A caption typed next to the picture rides in the same
                // paragraph, after the drawing.
                if !block.text.is_empty() {
                    if let Some(at) = xml.rfind("</w:p>") {
                        let runs: String = block.runs.iter().map(render::run).collect();
                        xml = format!("{}{}{}", &xml[..at], runs, &xml[at..]);
                    }
                }
                xml
            }
            None => render::paragraph(block, None, self.num_id_for(block.fmt.list)),
        }
    }
}

/// Counts for a status bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Statistics {
    pub words: usize,
    pub characters: usize,
    pub characters_no_spaces: usize,
    pub paragraphs: usize,
    pub images: usize,
}

/// A character-formatting change. `None` leaves a property alone, which is
/// what lets a toolbar toggle bold without also clearing the font.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunPatch {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub vert: Option<crate::model::VertAlign>,
    pub font: Option<String>,
    pub size_half_pt: Option<u32>,
    pub color: Option<String>,
    pub highlight: Option<String>,
}

impl RunPatch {
    fn apply(&self, fmt: &mut RunFmt) {
        if let Some(v) = self.bold {
            fmt.bold = v;
        }
        if let Some(v) = self.italic {
            fmt.italic = v;
        }
        if let Some(v) = self.underline {
            fmt.underline = v;
        }
        if let Some(v) = self.strike {
            fmt.strike = v;
        }
        if let Some(v) = self.vert {
            fmt.vert = v;
        }
        if let Some(v) = &self.font {
            fmt.font = v.clone();
        }
        if let Some(v) = self.size_half_pt {
            fmt.size_half_pt = v;
        }
        if let Some(v) = &self.color {
            fmt.color = v.clone();
        }
        if let Some(v) = &self.highlight {
            fmt.highlight = v.clone();
        }
    }
}

// ---------------------------------------------------------------------------
// Run-list surgery
// ---------------------------------------------------------------------------

/// Split the run containing byte offset `at` so a run boundary lands there.
fn split_at(runs: &mut Vec<Run>, at: usize) {
    let mut offset = 0usize;
    for i in 0..runs.len() {
        let len = runs[i].text.len();
        if at > offset && at < offset + len {
            // Never split inside a character.
            if !runs[i].text.is_char_boundary(at - offset) {
                return;
            }
            let tail = runs[i].text.split_off(at - offset);
            let mut copy = runs[i].clone();
            copy.text = tail;
            runs.insert(i + 1, copy);
            return;
        }
        offset += len;
    }
}

/// Replace the flattened byte range `[start, end)` with `text`, keeping the
/// formatting found at `start`.
fn replace_range(runs: &mut Vec<Run>, start: usize, end: usize, text: &str) {
    split_at(runs, start);
    split_at(runs, end);

    let mut offset = 0usize;
    let mut first_hit: Option<usize> = None;
    let mut remove: Vec<usize> = Vec::new();

    for (i, r) in runs.iter().enumerate() {
        let run_end = offset + r.text.len();
        if offset >= start && run_end <= end && !r.text.is_empty() {
            if first_hit.is_none() {
                first_hit = Some(i);
            } else {
                remove.push(i);
            }
        }
        offset = run_end;
    }

    match first_hit {
        Some(i) => {
            runs[i].text = text.to_string();
            for &j in remove.iter().rev() {
                runs.remove(j);
            }
        }
        // The range fell between runs (an empty paragraph, say).
        None if !text.is_empty() => runs.push(Run::plain(text)),
        None => {}
    }
}

/// Join neighbouring runs that now share formatting, so a document does not
/// accumulate thousands of one-character runs.
fn merge_adjacent(runs: &mut Vec<Run>) {
    let mut i = 0usize;
    while i + 1 < runs.len() {
        let same = runs[i].fmt == runs[i + 1].fmt
            && runs[i].src == runs[i + 1].src
            && runs[i].extra == runs[i + 1].extra;
        if same {
            let tail = runs.remove(i + 1).text;
            runs[i].text.push_str(&tail);
        } else {
            i += 1;
        }
    }
    runs.retain(|r| !r.text.is_empty());
    if runs.is_empty() {
        runs.push(Run::plain(""));
    }
}

/// Byte offsets of every occurrence of `needle` in `hay`.
fn find_all(hay: &str, needle: &str, match_case: bool) -> Vec<usize> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    if match_case {
        let mut from = 0usize;
        while let Some(rel) = hay[from..].find(needle) {
            let at = from + rel;
            out.push(at);
            from = at + needle.len();
        }
        return out;
    }

    // Case-insensitive search has to work in the original byte space, so the
    // offsets it returns still index `hay`. ASCII-lowercasing preserves byte
    // lengths; anything else falls back to a char-by-char comparison.
    let lower_hay = hay.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_hay.len() == hay.len() && lower_needle.len() == needle.len() {
        let mut from = 0usize;
        while let Some(rel) = lower_hay[from..].find(&lower_needle) {
            let at = from + rel;
            if hay.is_char_boundary(at) && hay.is_char_boundary(at + needle.len()) {
                out.push(at);
            }
            from = at + lower_needle.len();
        }
    }
    out
}

fn normalise_ext(ext: &str) -> String {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    match e.as_str() {
        "jpg" => "jpeg".to_string(),
        "" => "png".to_string(),
        _ => e.chars().filter(|c| c.is_ascii_alphanumeric()).collect(),
    }
}

impl std::fmt::Debug for WordDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never prints `original` or `document_xml`: those are the whole
        // document, and dumping a 40 KB body into a failure message helps
        // nobody.
        f.debug_struct("WordDocument")
            .field("blocks", &self.state.blocks.len())
            .field("fidelity", &self.fidelity())
            .field("dirty", &self.is_dirty())
            .field("revision", &self.state.revision)
            .field("unmodelled_parts", &self.provenance.unknown.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs_of(text: &str) -> Vec<Run> {
        vec![Run::plain(text)]
    }

    #[test]
    fn splitting_lands_a_boundary_exactly_at_the_offset() {
        let mut r = runs_of("hello world");
        split_at(&mut r, 5);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].text, "hello");
        assert_eq!(r[1].text, " world");
    }

    #[test]
    fn splitting_never_cuts_a_character_in_half() {
        let mut r = runs_of("héllo");
        split_at(&mut r, 2); // mid-'é'
        assert_eq!(r.len(), 1, "an invalid split must be refused");
    }

    #[test]
    fn replace_range_keeps_the_formatting_at_the_start() {
        let bold = RunFmt {
            bold: true,
            ..Default::default()
        };
        let mut r = vec![Run::styled("aaa", bold), Run::plain("bbb")];
        replace_range(&mut r, 1, 4, "X");
        let text: String = r.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(text, "aXbb");
        assert!(r[1].fmt.bold, "the replacement takes the start formatting");
    }

    #[test]
    fn merging_collapses_identical_neighbours() {
        let mut r = vec![Run::plain("a"), Run::plain("b"), Run::plain("c")];
        merge_adjacent(&mut r);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].text, "abc");
    }

    #[test]
    fn merging_leaves_one_empty_run_behind_for_a_blank_paragraph() {
        let mut r = vec![Run::plain("")];
        merge_adjacent(&mut r);
        assert_eq!(r.len(), 1);
        assert!(r[0].text.is_empty());
    }

    #[test]
    fn case_insensitive_search_returns_offsets_into_the_original() {
        let hits = find_all("Foo foo FOO", "foo", false);
        assert_eq!(hits, vec![0, 4, 8]);
        assert_eq!(find_all("Foo foo", "foo", true), vec![4]);
    }

    #[test]
    fn extensions_are_normalised() {
        assert_eq!(normalise_ext(".JPG"), "jpeg");
        assert_eq!(normalise_ext("png"), "png");
        assert_eq!(normalise_ext("../evil"), "evil");
    }
}
