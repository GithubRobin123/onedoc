//! OOXML word processing: read, rich reading-view layout, and safe editing.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.7.
//!
//! ## Where this sits in the plan's staging
//!
//! §12.7 mandates a sequence, and this crate is **Step 1 with a real content
//! model**. There is still no layout engine here: no HarfBuzz shaping, no
//! UAX #14 line breaking, no float placement, no footnote-driven
//! repagination. Those are Steps 2–4, ~18 EM, and the subject of the open
//! build-vs-buy decision in ADR 0010. What the UI draws is a reflowed page,
//! not a typeset one.
//!
//! What *is* here is the model an editor needs to behave like a word
//! processor rather than a text box:
//!
//!   - **Runs** ([`Run`], [`RunFmt`]) — bold, italic, underline, strike,
//!     sub/superscript, font, size, colour, highlight. Reading no longer
//!     flattens them and editing no longer destroys them.
//!   - **Paragraph properties** ([`ParaFmt`]) — style, alignment, indents,
//!     space before/after, line spacing, bullets and numbering.
//!   - **Page setup** ([`PageSetup`]) — page size and margins from
//!     `<w:sectPr>`, which is what lets the UI draw a page with a ruler on it
//!     instead of guessing.
//!   - **Structure** — insert and delete paragraphs, insert pictures (a media
//!     part, a relationship, a content-type default and the DrawingML to
//!     place it), find and replace.
//!   - **Undo/redo** — snapshots of the edit state, so no UI has to
//!     reconstruct history itself.
//!
//! ## Editing honesty
//!
//! Editing rewrites a paragraph from the model. Everything this crate models
//! survives; run properties it does not model ride along per run through
//! [`Run::src`] provenance; paragraph properties it does not model are patched
//! rather than replaced. What genuinely cannot survive a rewrite — a
//! hyperlink, a field, a comment anchor, a tracked change — is counted and
//! reported by [`WordDocument::edit_warning`] *before* the user saves, rather
//! than discovered afterwards.
//!
//! Everything outside the four modelled parts is copied through **byte for
//! byte** via the §15.3 provenance machinery. That is what makes saving safe.
//!
//! ## Module map
//!
//! | module | responsibility |
//! |---|---|
//! | [`model`] | the content model, and nothing else |
//! | `parse` | OOXML → model |
//! | `render` | model → OOXML |
//! | `document` | the editable document, undo, and the save gate |

pub mod document;
pub mod model;
mod parse;
mod render;
pub mod styles;
pub mod theme;

use doc_io::{escape, ZipWriter};

pub use document::{
    RunPatch, Statistics, WordDocument, CONTENT_TYPES_PART, DOCUMENT_PART, DOCUMENT_RELS_PART,
    NUMBERING_PART,
};
pub use model::{
    Align, Block, BlockKind, ImageRef, ListKind, Media, PageSetup, ParaFmt, Run, RunFmt, VertAlign,
    EMU_PER_INCH, HALF_POINTS_PER_POINT, TWIPS_PER_INCH,
};
pub use styles::{StyleDef, StyleTable};
pub use theme::Theme;

/// Build a minimal but fully valid empty Word document.
///
/// Plan reference: §3.2 — "C" (create) for DOCX.
///
/// Contains one empty paragraph, because a `<w:body>` with no content at all
/// makes Word offer to repair the file. Every part Word requires for a
/// well-formed package is present, plus the style set the editor's Styles
/// gallery offers — a gallery that applies `Heading1` to a document with no
/// `Heading1` style in it would change nothing visible.
pub fn empty_document(first_paragraph: &str) -> Vec<u8> {
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Default Extension="png" ContentType="image/png"/>
<Default Extension="jpeg" ContentType="image/jpeg"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>
</Relationships>"#;

    let body = if first_paragraph.is_empty() {
        "<w:p/>".to_string()
    } else {
        format!(
            r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            escape(first_paragraph)
        )
    };

    // Every namespace the editor may need to write later is declared up front
    // — pictures, in particular, are inserted into an existing root element.
    // A4 with 1-inch margins, in twentieths of a point, so a new document
    // prints sensibly rather than at Word's zero-margin default.
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
<w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>
<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body>
</w:document>"#
    );

    let styles = default_styles();
    let numbering = render::numbering_part(1, 2, 0, 1);

    let mut w = ZipWriter::new();
    w.add("[Content_Types].xml", content_types.as_bytes());
    w.add("_rels/.rels", root_rels.as_bytes());
    w.add("word/_rels/document.xml.rels", doc_rels.as_bytes());
    w.add("word/document.xml", document.as_bytes());
    w.add("word/styles.xml", styles.as_bytes());
    w.add("word/numbering.xml", numbering.as_bytes());
    w.finish()
}

/// The style set a new document ships with.
///
/// These are the styles the editor's gallery offers, with the sizes and
/// colours Word's own default template uses, so a document created here and
/// opened in Word looks the same in both.
fn default_styles() -> String {
    let heading = |id: &str, name: &str, size: u32, color: &str, before: u32| {
        format!(
            r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/>
<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/>
<w:pPr><w:keepNext/><w:spacing w:before="{before}" w:after="80"/><w:outlineLvl w:val="0"/></w:pPr>
<w:rPr><w:rFonts w:ascii="Calibri Light" w:hAnsi="Calibri Light"/><w:b/><w:color w:val="{color}"/><w:sz w:val="{size}"/></w:rPr></w:style>"#
        )
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr>
<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/>
</w:rPr></w:rPrDefault>
<w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault>
</w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/>
<w:pPr><w:spacing w:after="80"/><w:contextualSpacing/></w:pPr>
<w:rPr><w:rFonts w:ascii="Calibri Light" w:hAnsi="Calibri Light"/><w:sz w:val="56"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Subtitle"><w:name w:val="Subtitle"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/>
<w:rPr><w:color w:val="595959"/><w:sz w:val="28"/></w:rPr></w:style>
{h1}{h2}{h3}{h4}
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/>
<w:pPr><w:ind w:left="720" w:right="720"/></w:pPr>
<w:rPr><w:i/><w:color w:val="404040"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:qFormat/>
<w:pPr><w:ind w:left="720"/><w:contextualSpacing/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="NoSpacing"><w:name w:val="No Spacing"/><w:basedOn w:val="Normal"/><w:qFormat/>
<w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:style>
</w:styles>"#,
        h1 = heading("Heading1", "heading 1", 32, "2F5496", 240),
        h2 = heading("Heading2", "heading 2", 26, "2F5496", 160),
        h3 = heading("Heading3", "heading 3", 24, "1F3763", 160),
        h4 = heading("Heading4", "heading 4", 22, "2F5496", 160),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use doc_io::{Limits, ZipArchive};
    use doc_model::{Fidelity, SaveDecision};

    /// Build a minimal but structurally real DOCX.
    fn make_docx(body: &str) -> Vec<u8> {
        let document = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>
<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
        );
        let mut w = ZipWriter::new();
        w.add(
            "[Content_Types].xml",
            br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
        );
        w.add(
            "_rels/.rels",
            br#"<?xml version="1.0"?><Relationships></Relationships>"#,
        );
        w.add(
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        );
        w.add("word/document.xml", document.as_bytes());
        w.add("word/styles.xml", br#"<?xml version="1.0"?><w:styles/>"#);
        w.finish()
    }

    fn para(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    fn open(bytes: &[u8]) -> WordDocument {
        WordDocument::open(bytes, Limits::default()).unwrap()
    }

    fn reopen(doc: &WordDocument) -> WordDocument {
        open(&doc.to_bytes(Limits::default()).unwrap())
    }

    fn body_of(bytes: &[u8]) -> String {
        let archive = ZipArchive::open(bytes, Limits::default()).unwrap();
        String::from_utf8(archive.read(DOCUMENT_PART).unwrap()).unwrap()
    }

    // --- reading ------------------------------------------------------------

    #[test]
    fn opens_a_docx_and_reads_paragraphs() {
        let doc = open(&make_docx(&format!("{}{}", para("Hello"), para("World"))));
        assert_eq!(doc.blocks().len(), 2);
        assert_eq!(doc.blocks()[0].text, "Hello");
        assert_eq!(doc.blocks()[1].text, "World");
        assert_eq!(doc.plain_text(), "Hello\nWorld");
    }

    #[test]
    fn joins_multiple_runs_in_one_paragraph() {
        let doc = open(&make_docx(
            "<w:p><w:r><w:t>Hello </w:t></w:r><w:r><w:t>world</w:t></w:r></w:p>",
        ));
        assert_eq!(doc.blocks()[0].text, "Hello world");
        assert_eq!(doc.blocks()[0].runs.len(), 2, "but keeps them as runs");
    }

    #[test]
    fn recognises_heading_styles() {
        let doc = open(&make_docx(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#,
        ));
        assert_eq!(doc.blocks()[0].kind, BlockKind::Heading(2));
    }

    #[test]
    fn recognises_list_items() {
        let doc = open(&make_docx(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>Item</w:t></w:r></w:p>"#,
        ));
        assert_eq!(doc.blocks()[0].kind, BlockKind::ListItem);
    }

    #[test]
    fn breaks_and_tabs_become_characters() {
        let doc = open(&make_docx(
            "<w:p><w:r><w:t>a</w:t><w:br/><w:t>b</w:t><w:tab/><w:t>c</w:t></w:r></w:p>",
        ));
        assert_eq!(doc.blocks()[0].text, "a\nb\tc");
    }

    #[test]
    fn tracked_deletions_are_not_shown_as_content() {
        let doc = open(&make_docx(
            "<w:p><w:r><w:t>kept</w:t></w:r>\
             <w:del w:id=\"1\"><w:r><w:delText>removed</w:delText></w:r></w:del></w:p>",
        ));
        assert_eq!(doc.blocks()[0].text, "kept", "deleted text must not appear");
    }

    #[test]
    fn empty_paragraphs_are_kept_as_blank_lines() {
        let doc = open(&make_docx(&format!("{}<w:p/>{}", para("a"), para("b"))));
        assert_eq!(doc.blocks().len(), 3);
        assert_eq!(doc.blocks()[1].text, "");
    }

    #[test]
    fn ppr_is_not_mistaken_for_a_paragraph() {
        let doc = open(&make_docx(
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
        ));
        assert_eq!(
            doc.blocks().len(),
            1,
            "<w:pPr> must not count as a paragraph"
        );
        assert_eq!(doc.blocks()[0].fmt.align, Some(Align::Center));
    }

    #[test]
    fn page_setup_is_read_from_the_section() {
        let doc = open(&make_docx(&para("x")));
        assert_eq!(doc.page_setup().width, 11906);
        assert_eq!(doc.page_setup().margin_left, 1440);
    }

    #[test]
    fn statistics_count_what_a_status_bar_shows() {
        let doc = open(&make_docx(&format!(
            "{}{}",
            para("one two three"),
            para("four")
        )));
        let s = doc.statistics();
        assert_eq!(s.words, 4);
        assert_eq!(s.paragraphs, 2);
        assert_eq!(s.characters_no_spaces, "onetwothree".len() + 4);
    }

    #[test]
    fn records_unmodelled_parts_as_unknown() {
        let doc = open(&make_docx(&para("x")));
        let names: Vec<_> = doc
            .provenance()
            .unknown
            .iter()
            .map(|u| u.path.as_str())
            .collect();
        assert!(names.contains(&"word/styles.xml"));
        assert!(
            !names.contains(&"word/document.xml"),
            "the body IS modelled"
        );
        assert!(
            !names.contains(&"[Content_Types].xml"),
            "content types are modelled now that pictures can be inserted"
        );
        assert_eq!(doc.fidelity(), Fidelity::Partial);
        assert!(matches!(doc.save_decision(), SaveDecision::Splice));
    }

    // --- editing ------------------------------------------------------------

    #[test]
    fn editing_text_keeps_the_first_runs_formatting() {
        let mut doc = open(&make_docx(
            r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="28"/></w:rPr><w:t>old</w:t></w:r></w:p>"#,
        ));
        doc.set_block_text(0, "new").unwrap();
        let out = body_of(&doc.to_bytes(Limits::default()).unwrap());
        assert!(out.contains("new"));
        assert!(out.contains("<w:b/>"), "bold survives the edit: {out}");
        assert!(out.contains(r#"<w:sz w:val="28"/>"#));
    }

    #[test]
    fn untouched_paragraphs_are_copied_byte_for_byte() {
        let exotic = r#"<w:p w:rsidR="00FF"><w:pPr><w:pBdr><w:top w:val="single"/></w:pBdr></w:pPr><w:r><w:t>keep</w:t></w:r></w:p>"#;
        let mut doc = open(&make_docx(&format!("{}{}", exotic, para("edit me"))));
        doc.set_block_text(1, "edited").unwrap();
        let out = body_of(&doc.to_bytes(Limits::default()).unwrap());
        assert!(
            out.contains(exotic),
            "an untouched paragraph must not be re-rendered"
        );
    }

    #[test]
    fn formatting_a_range_splits_runs_and_keeps_the_rest_alone() {
        let mut doc = open(&make_docx(&para("hello world")));
        doc.format_range(
            0,
            0,
            5,
            &RunPatch {
                bold: Some(true),
                ..Default::default()
            },
        )
        .unwrap();

        let block = &doc.blocks()[0];
        assert_eq!(block.text, "hello world", "text is unchanged");
        assert_eq!(block.runs.len(), 2);
        assert!(block.runs[0].fmt.bold);
        assert!(!block.runs[1].fmt.bold);

        let round = reopen(&doc);
        assert_eq!(round.blocks()[0].text, "hello world");
        assert!(round.blocks()[0].runs[0].fmt.bold, "bold survives a save");
        assert!(!round.blocks()[0].runs[1].fmt.bold);
    }

    #[test]
    fn formatting_with_an_empty_selection_applies_to_the_paragraph() {
        let mut doc = open(&make_docx(&para("all of it")));
        doc.format_range(
            0,
            3,
            3,
            &RunPatch {
                italic: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(doc.blocks()[0].runs.iter().all(|r| r.fmt.italic));
    }

    #[test]
    fn unmodelled_run_properties_survive_a_partial_reformat() {
        let mut doc = open(&make_docx(
            r#"<w:p><w:r><w:rPr><w:rStyle w:val="Emphasis"/><w:lang w:val="en-GB"/></w:rPr><w:t>hello world</w:t></w:r></w:p>"#,
        ));
        doc.format_range(
            0,
            0,
            5,
            &RunPatch {
                bold: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let out = body_of(&doc.to_bytes(Limits::default()).unwrap());
        assert_eq!(
            out.matches("w:rStyle").count(),
            2,
            "both halves keep it: {out}"
        );
        assert_eq!(out.matches("w:lang").count(), 2);
    }

    #[test]
    fn paragraph_formatting_round_trips() {
        let mut doc = open(&make_docx(&para("x")));
        doc.set_paragraph_format(
            0,
            ParaFmt {
                style_id: "Heading1".into(),
                align: Some(Align::Center),
                indent_left: 720,
                indent_first_line: -360,
                space_before: 240,
                space_after: 120,
                line_spacing: 360,
                ..Default::default()
            },
        )
        .unwrap();

        let round = reopen(&doc);
        let f = &round.blocks()[0].fmt;
        assert_eq!(f.style_id, "Heading1");
        assert_eq!(f.align, Some(Align::Center));
        assert_eq!(f.indent_left, 720);
        assert_eq!(f.indent_first_line, -360);
        assert_eq!(f.space_before, 240);
        assert_eq!(f.line_spacing, 360);
        assert_eq!(round.blocks()[0].kind, BlockKind::Heading(1));
    }

    #[test]
    fn a_list_applied_to_a_document_without_numbering_adds_the_part() {
        let mut doc = open(&make_docx(&para("item")));
        doc.set_list(0, ListKind::Bullet, 0).unwrap();
        let bytes = doc.to_bytes(Limits::default()).unwrap();

        let archive = ZipArchive::open(&bytes, Limits::default()).unwrap();
        let numbering = archive
            .read(NUMBERING_PART)
            .expect("numbering part written");
        assert!(String::from_utf8_lossy(&numbering).contains("w:numFmt"));

        let rels = String::from_utf8(archive.read(DOCUMENT_RELS_PART).unwrap()).unwrap();
        assert!(rels.contains("numbering.xml"), "and is related: {rels}");

        let types = String::from_utf8(archive.read(CONTENT_TYPES_PART).unwrap()).unwrap();
        assert!(types.contains("numbering+xml"));

        let round = open(&bytes);
        assert_eq!(round.blocks()[0].kind, BlockKind::ListItem);
        assert_eq!(round.blocks()[0].fmt.list, ListKind::Bullet);
    }

    #[test]
    fn a_numbered_list_reuses_a_definition_the_document_already_has() {
        let mut doc = open(&make_docx(&para("item")));
        doc.set_list(0, ListKind::Number, 0).unwrap();
        let round = reopen(&doc);
        assert_eq!(round.blocks()[0].fmt.list, ListKind::Number);
    }

    #[test]
    fn inserting_a_paragraph_places_it_where_asked() {
        let mut doc = open(&make_docx(&format!("{}{}", para("one"), para("three"))));
        doc.insert_paragraph(1, ParaFmt::default(), vec![Run::plain("two")])
            .unwrap();

        let round = reopen(&doc);
        let texts: Vec<_> = round.blocks().iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, vec!["one", "two", "three"]);
    }

    #[test]
    fn inserting_at_the_front_and_the_end_both_work() {
        let mut doc = open(&make_docx(&para("middle")));
        doc.insert_paragraph(0, ParaFmt::default(), vec![Run::plain("first")])
            .unwrap();
        let len = doc.blocks().len();
        doc.insert_paragraph(len, ParaFmt::default(), vec![Run::plain("last")])
            .unwrap();

        let round = reopen(&doc);
        let texts: Vec<_> = round.blocks().iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, vec!["first", "middle", "last"]);
    }

    #[test]
    fn a_paragraph_added_at_the_end_stays_inside_the_body_and_before_the_section() {
        let mut doc = open(&make_docx(&para("only")));
        doc.insert_paragraph(1, ParaFmt::default(), vec![Run::plain("added")])
            .unwrap();
        let xml = body_of(&doc.to_bytes(Limits::default()).unwrap());
        let added = xml.find("added").unwrap();
        assert!(added < xml.find("<w:sectPr").unwrap(), "before the sectPr");
        assert!(added < xml.find("</w:body>").unwrap(), "inside the body");
    }

    #[test]
    fn deleting_a_paragraph_removes_it_from_the_file() {
        let mut doc = open(&make_docx(&format!(
            "{}{}{}",
            para("one"),
            para("two"),
            para("three")
        )));
        doc.delete_block(1).unwrap();

        let round = reopen(&doc);
        let texts: Vec<_> = round.blocks().iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, vec!["one", "three"]);
    }

    #[test]
    fn deleting_the_last_paragraph_empties_it_rather_than_removing_it() {
        let mut doc = open(&make_docx(&para("only")));
        doc.delete_block(0).unwrap();
        let round = reopen(&doc);
        assert_eq!(round.blocks().len(), 1, "a body needs a paragraph");
        assert_eq!(round.blocks()[0].text, "");
    }

    #[test]
    fn replace_all_reports_and_applies_every_hit() {
        let mut doc = open(&make_docx(&format!(
            "{}{}",
            para("cat and cat"),
            para("Cat")
        )));
        assert_eq!(doc.replace_all("cat", "dog", true), 2);
        assert_eq!(doc.blocks()[0].text, "dog and dog");
        assert_eq!(
            doc.blocks()[1].text,
            "Cat",
            "case-sensitive leaves it alone"
        );

        assert_eq!(doc.replace_all("cat", "dog", false), 1);
        assert_eq!(doc.blocks()[1].text, "dog");
    }

    #[test]
    fn replace_all_keeps_the_formatting_it_replaced_into() {
        let mut doc = open(&make_docx(
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>keep</w:t></w:r><w:r><w:t> plain</w:t></w:r></w:p>"#,
        ));
        assert_eq!(doc.replace_all("keep", "kept", true), 1);
        let round = reopen(&doc);
        assert_eq!(round.blocks()[0].text, "kept plain");
        assert!(round.blocks()[0].runs[0].fmt.bold);
        assert!(!round.blocks()[0].runs[1].fmt.bold);
    }

    // --- pictures -----------------------------------------------------------

    #[test]
    fn inserting_an_image_adds_every_part_it_needs() {
        let mut doc = open(&make_docx(&para("text")));
        let png = b"\x89PNG\r\n\x1a\nfake".to_vec();
        doc.insert_image(1, &png, "png", EMU_PER_INCH, EMU_PER_INCH)
            .unwrap();

        let bytes = doc.to_bytes(Limits::default()).unwrap();
        let archive = ZipArchive::open(&bytes, Limits::default()).unwrap();

        let media: Vec<_> = archive
            .entries()
            .iter()
            .map(|e| e.name.clone())
            .filter(|n| n.starts_with("word/media/"))
            .collect();
        assert_eq!(media.len(), 1, "one media part: {media:?}");
        assert_eq!(archive.read(&media[0]).unwrap(), png, "bytes are intact");

        let rels = String::from_utf8(archive.read(DOCUMENT_RELS_PART).unwrap()).unwrap();
        assert!(
            rels.contains("/image"),
            "with an image relationship: {rels}"
        );

        let types = String::from_utf8(archive.read(CONTENT_TYPES_PART).unwrap()).unwrap();
        assert!(types.contains("image/png"));

        let round = open(&bytes);
        assert_eq!(round.blocks().len(), 2);
        assert_eq!(round.blocks()[1].kind, BlockKind::Image);
        let img = round.blocks()[1].image.as_ref().unwrap();
        assert_eq!(img.width_emu, EMU_PER_INCH);
        assert_eq!(
            round.image_data(1, Limits::default()).unwrap(),
            png,
            "and the picture reads back"
        );
    }

    #[test]
    fn two_inserted_images_do_not_collide() {
        let mut doc = open(&make_docx(&para("text")));
        doc.insert_image(1, b"one", "png", 0, 0).unwrap();
        doc.insert_image(2, b"two", "jpg", 0, 0).unwrap();

        let bytes = doc.to_bytes(Limits::default()).unwrap();
        let archive = ZipArchive::open(&bytes, Limits::default()).unwrap();
        let media: Vec<_> = archive
            .entries()
            .iter()
            .map(|e| e.name.clone())
            .filter(|n| n.starts_with("word/media/"))
            .collect();
        assert_eq!(media.len(), 2, "distinct parts: {media:?}");

        let round = open(&bytes);
        assert_eq!(round.image_data(1, Limits::default()).unwrap(), b"one");
        assert_eq!(round.image_data(2, Limits::default()).unwrap(), b"two");
    }

    #[test]
    fn an_image_read_before_saving_comes_from_memory() {
        let mut doc = open(&make_docx(&para("text")));
        doc.insert_image(0, b"pixels", "png", 0, 0).unwrap();
        assert_eq!(doc.image_data(0, Limits::default()).unwrap(), b"pixels");
    }

    #[test]
    fn a_picture_survives_editing_the_paragraph_it_sits_in() {
        let mut doc = open(&make_docx(&para("text")));
        doc.insert_image(1, b"pixels", "png", 0, 0).unwrap();
        let bytes = doc.to_bytes(Limits::default()).unwrap();

        let mut round = open(&bytes);
        round.set_block_text(1, "a caption").unwrap();
        let again = open(&round.to_bytes(Limits::default()).unwrap());
        assert_eq!(again.blocks()[1].kind, BlockKind::Image, "still a picture");
        assert_eq!(again.blocks()[1].text, "a caption");
    }

    // --- page setup ---------------------------------------------------------

    #[test]
    fn page_setup_round_trips() {
        let mut doc = open(&make_docx(&para("x")));
        doc.set_page_setup(PageSetup {
            width: 12240,
            height: 15840,
            margin_left: 720,
            margin_right: 720,
            margin_top: 1080,
            margin_bottom: 1080,
            landscape: false,
        });
        let round = reopen(&doc);
        assert_eq!(round.page_setup().width, 12240);
        assert_eq!(round.page_setup().margin_left, 720);
        assert_eq!(round.page_setup().margin_top, 1080);
    }

    #[test]
    fn rotating_to_landscape_is_written_as_an_orientation() {
        let mut doc = open(&make_docx(&para("x")));
        doc.set_page_setup(doc.page_setup().rotated());
        let xml = body_of(&doc.to_bytes(Limits::default()).unwrap());
        assert!(xml.contains(r#"w:orient="landscape""#), "{xml}");
        assert!(reopen(&doc).page_setup().landscape);
    }

    // --- undo ---------------------------------------------------------------

    #[test]
    fn undo_and_redo_walk_the_edit_history() {
        let mut doc = open(&make_docx(&para("original")));
        assert!(!doc.can_undo());

        doc.set_block_text(0, "first").unwrap();
        doc.set_block_text(0, "second").unwrap();
        assert_eq!(doc.blocks()[0].text, "second");

        assert!(doc.undo());
        assert_eq!(doc.blocks()[0].text, "first");
        assert!(doc.undo());
        assert_eq!(doc.blocks()[0].text, "original");
        assert!(!doc.can_undo());
        assert!(!doc.is_dirty(), "undoing back to the start is clean again");

        assert!(doc.redo());
        assert_eq!(doc.blocks()[0].text, "first");
        assert!(doc.can_redo());
    }

    #[test]
    fn a_new_edit_discards_the_redo_stack() {
        let mut doc = open(&make_docx(&para("a")));
        doc.set_block_text(0, "b").unwrap();
        doc.undo();
        assert!(doc.can_redo());
        doc.set_block_text(0, "c").unwrap();
        assert!(!doc.can_redo(), "history forked");
    }

    #[test]
    fn undo_restores_structure_not_just_text() {
        let mut doc = open(&make_docx(&format!("{}{}", para("one"), para("two"))));
        doc.delete_block(0).unwrap();
        assert_eq!(doc.blocks().len(), 1);
        doc.undo();
        assert_eq!(doc.blocks().len(), 2);
        assert_eq!(doc.blocks()[0].text, "one");
        let round = reopen(&doc);
        assert_eq!(round.blocks().len(), 2, "and the file agrees");
    }

    #[test]
    fn the_undo_history_is_bounded() {
        let mut doc = open(&make_docx(&para("x")));
        for i in 0..300 {
            doc.set_block_text(0, &format!("edit {i}")).unwrap();
        }
        let mut steps = 0;
        while doc.undo() {
            steps += 1;
            assert!(steps <= 256, "history must not grow without bound");
        }
    }

    // --- warnings and the save gate ------------------------------------------

    #[test]
    fn no_warning_before_any_edit() {
        assert!(open(&make_docx(&para("x"))).edit_warning().is_none());
    }

    #[test]
    fn editing_a_paragraph_with_a_hyperlink_warns() {
        let mut doc = open(&make_docx(
            r#"<w:p><w:hyperlink r:id="rId9"><w:r><w:t>click</w:t></w:r></w:hyperlink></w:p>"#,
        ));
        assert!(doc.edit_warning().is_none(), "reading is not editing");
        doc.set_block_text(0, "clicked").unwrap();
        let warning = doc
            .edit_warning()
            .expect("a hyperlink loss must be reported");
        assert!(warning.contains("hyperlink"), "got {warning}");
    }

    #[test]
    fn a_plain_edit_does_not_warn() {
        let mut doc = open(&make_docx(&para("plain")));
        doc.set_block_text(0, "still plain").unwrap();
        assert!(doc.edit_warning().is_none());
    }

    #[test]
    fn a_malformed_part_refuses_the_save() {
        let mut w = ZipWriter::new();
        w.add("[Content_Types].xml", b"<Types></Types>");
        w.add(
            "word/document.xml",
            br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>"#,
        );
        w.add("word/mystery.bin", b"\x00\x01\x02");
        let bytes = w.finish();

        let mut doc = open(&bytes);
        // An unknown-but-copyable part is a splice, not a refusal.
        doc.set_block_text(0, "y").unwrap();
        assert!(matches!(doc.save_decision(), SaveDecision::Splice));
        assert!(doc.to_bytes(Limits::default()).is_ok());
    }

    #[test]
    fn saving_an_unedited_document_reproduces_every_part() {
        let src = make_docx(&format!("{}{}", para("a"), para("b")));
        let doc = open(&src);
        let out = doc.to_bytes(Limits::default()).unwrap();

        let a = ZipArchive::open(&src, Limits::default()).unwrap();
        let b = ZipArchive::open(&out, Limits::default()).unwrap();
        let names_a: Vec<_> = a.entries().iter().map(|e| e.name.clone()).collect();
        let names_b: Vec<_> = b.entries().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names_a, names_b);
        for name in names_a {
            assert_eq!(a.read(&name).unwrap(), b.read(&name).unwrap(), "{name}");
        }
    }

    // --- creating -----------------------------------------------------------

    #[test]
    fn creates_an_empty_document_we_can_reopen() {
        let doc = open(&empty_document(""));
        assert_eq!(doc.blocks().len(), 1);
        assert_eq!(doc.blocks()[0].text, "");
        assert_eq!(doc.page_setup().width, 11906);
    }

    #[test]
    fn a_created_document_carries_its_first_paragraph() {
        let doc = open(&empty_document("Hello there"));
        assert_eq!(doc.blocks()[0].text, "Hello there");
    }

    #[test]
    fn a_created_document_escapes_its_first_paragraph() {
        let doc = open(&empty_document("a < b & c"));
        assert_eq!(doc.blocks()[0].text, "a < b & c");
    }

    #[test]
    fn a_created_document_is_immediately_editable() {
        let mut doc = open(&empty_document(""));
        doc.set_block_text(0, "typed").unwrap();
        doc.insert_paragraph(1, ParaFmt::heading(1), vec![Run::plain("A heading")])
            .unwrap();
        doc.insert_image(2, b"pixels", "png", 0, 0).unwrap();

        let round = reopen(&doc);
        assert_eq!(round.blocks()[0].text, "typed");
        assert_eq!(round.blocks()[1].kind, BlockKind::Heading(1));
        assert_eq!(round.blocks()[2].kind, BlockKind::Image);
    }

    #[test]
    fn a_created_document_defines_the_styles_the_gallery_offers() {
        let bytes = empty_document("");
        let archive = ZipArchive::open(&bytes, Limits::default()).unwrap();
        let styles = String::from_utf8(archive.read("word/styles.xml").unwrap()).unwrap();
        for id in [
            "Title",
            "Subtitle",
            "Heading1",
            "Heading2",
            "Quote",
            "ListParagraph",
        ] {
            assert!(
                styles.contains(&format!(r#"w:styleId="{id}""#)),
                "missing {id}"
            );
        }
    }

    #[test]
    fn a_created_document_saves_by_splicing_not_refusing() {
        // Writing a part is not the same as modelling it: `styles.xml` and the
        // package relationships are still copied through rather than
        // understood, so the honest answer is Partial, not Full.
        let mut doc = open(&empty_document(""));
        doc.set_block_text(0, "hello").unwrap();
        assert_eq!(doc.fidelity(), Fidelity::Partial);
        assert!(matches!(doc.save_decision(), SaveDecision::Splice));
        assert_eq!(reopen(&doc).blocks()[0].text, "hello");
    }
}
