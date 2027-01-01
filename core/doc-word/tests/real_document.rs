//! Round-trip a real, Word-authored document.
//!
//! Set `ONEDOC_TEST_DOCX` to a `.docx` on disk and this exercises the whole
//! path against it: read, format, edit, save, re-read. Without the variable it
//! skips, so the suite stays hermetic — a test that depends on a file nobody
//! else has is worse than no test.

use doc_io::Limits;
use doc_word::{Align, BlockKind, ListKind, RunPatch, WordDocument};

fn sample() -> Option<Vec<u8>> {
    let path = std::env::var("ONEDOC_TEST_DOCX").ok()?;
    std::fs::read(path).ok()
}

#[test]
fn a_real_document_survives_a_round_trip() {
    let Some(bytes) = sample() else {
        eprintln!("skipped: set ONEDOC_TEST_DOCX to a .docx to run this");
        return;
    };

    let mut doc = WordDocument::open(&bytes, Limits::default()).expect("opens");
    let original_blocks = doc.blocks().len();
    let original_text = doc.plain_text();
    assert!(original_blocks > 0, "a real document has paragraphs");

    let stats = doc.statistics();
    assert!(stats.words > 0);

    let headings = doc
        .blocks()
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Heading(_)))
        .count();
    let runs: usize = doc.blocks().iter().map(|b| b.runs.len()).sum();
    let bold: usize = doc
        .blocks()
        .iter()
        .flat_map(|b| b.runs.iter())
        .filter(|r| r.fmt.bold)
        .count();

    eprintln!(
        "blocks {original_blocks}, headings {headings}, runs {runs}, bold runs {bold}, \
         words {}, page {}x{} twips",
        stats.words,
        doc.page_setup().width,
        doc.page_setup().height
    );
    assert!(
        runs >= original_blocks,
        "every paragraph has at least one run"
    );

    // A real Word document keeps almost all of its formatting in styles.xml,
    // which is exactly why this crate reads it: with `bold runs` typically at
    // 1 out of 300, the style table *is* the document's appearance.
    let styles = doc.styles();
    eprintln!(
        "styles {}, default style {:?}, default font {:?} at {}pt",
        styles.len(),
        styles.default_style,
        styles.default_run.font,
        styles.default_run.size_half_pt as f32 / 2.0
    );
    for style in styles.all().iter().take(6) {
        eprintln!(
            "  {:<16} {:<18} bold={} size={} colour={:?}",
            style.id, style.name, style.run.bold, style.run.size_half_pt, style.run.color
        );
    }
    assert!(!styles.is_empty(), "a Word document defines styles");
    assert!(
        styles.get("Heading1").is_some() || headings == 0,
        "a document with headings defines a heading style"
    );

    // Saving without touching anything must reproduce the document exactly.
    let untouched = doc.to_bytes(Limits::default()).expect("saves");
    let reread = WordDocument::open(&untouched, Limits::default()).expect("reopens");
    assert_eq!(reread.plain_text(), original_text, "text is unchanged");
    assert_eq!(reread.blocks().len(), original_blocks);

    // Now exercise every editing path the UI offers.
    let target = doc
        .blocks()
        .iter()
        .position(|b| b.text.len() > 20)
        .expect("some paragraph has text");

    doc.format_range(
        target,
        0,
        10,
        &RunPatch {
            bold: Some(true),
            color: Some("C00000".into()),
            ..Default::default()
        },
    )
    .expect("formats");
    doc.set_alignment(target, Some(Align::Center))
        .expect("aligns");
    doc.set_list(target, ListKind::Bullet, 0).expect("lists");
    doc.insert_paragraph(
        target + 1,
        doc_word::ParaFmt::heading(2),
        vec![doc_word::Run::plain("Inserted heading")],
    )
    .expect("inserts");
    doc.insert_image(target + 2, b"\x89PNG\r\n\x1a\nfake", "png", 0, 0)
        .expect("inserts a picture");

    let edited = doc
        .to_bytes(Limits::default())
        .expect("saves after editing");
    let after = WordDocument::open(&edited, Limits::default()).expect("reopens edited");

    assert_eq!(after.blocks().len(), original_blocks + 2);
    let block = &after.blocks()[target];
    assert_eq!(block.fmt.align, Some(Align::Center));
    assert_eq!(block.fmt.list, ListKind::Bullet);
    assert!(block.runs[0].fmt.bold, "the formatted run came back bold");
    assert_eq!(block.runs[0].fmt.color, "C00000");
    assert_eq!(after.blocks()[target + 1].kind, BlockKind::Heading(2));
    assert_eq!(after.blocks()[target + 2].kind, BlockKind::Image);
    assert_eq!(
        after.image_data(target + 2, Limits::default()).unwrap(),
        b"\x89PNG\r\n\x1a\nfake"
    );

    // Everything after the insertion point shifted by two, and everything
    // before it is untouched — including the paragraph text, byte for byte.
    let before = WordDocument::open(&bytes, Limits::default()).unwrap();
    for i in 0..target {
        assert_eq!(after.blocks()[i].text, before.blocks()[i].text, "block {i}");
    }
    assert_eq!(
        after.blocks().last().unwrap().text,
        before.blocks().last().unwrap().text,
        "the tail of the document is unchanged"
    );
}
