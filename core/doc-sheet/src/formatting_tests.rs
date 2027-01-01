//! Round-trip tests for cell formatting, merges and column widths.
//!
//! Kept in its own file because these all exercise the same property: a
//! feature is only real if it survives save and reopen.

use doc_io::{Limits, ZipWriter};

use crate::styles::{CellStyle, HAlign};
use crate::{SheetDocument, STYLES_PART, WORKBOOK_PART};

fn make_xlsx(sheet_data: &str, extra: &str) -> Vec<u8> {
    let mut w = ZipWriter::new();
    w.add(
        WORKBOOK_PART,
        br#"<workbook xmlns:r="x"><sheets><sheet name="S1" r:id="rId1"/></sheets></workbook>"#,
    );
    w.add(
        "xl/_rels/workbook.xml.rels",
        br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
    );
    let sheet = format!(r#"<worksheet><sheetData>{sheet_data}</sheetData>{extra}</worksheet>"#);
    w.add("xl/worksheets/sheet1.xml", sheet.as_bytes());
    w.finish()
}

fn open(data: &str) -> SheetDocument {
    SheetDocument::open(&make_xlsx(data, ""), Limits::default()).unwrap()
}

fn reopen(doc: &SheetDocument) -> SheetDocument {
    let saved = doc.to_bytes(Limits::default()).unwrap();
    SheetDocument::open(&saved, Limits::default()).unwrap()
}

// --- fonts and fills -------------------------------------------------------

#[test]
fn bold_survives_a_save_and_reopen() {
    let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    doc.set_style(
        0,
        0,
        0,
        &CellStyle {
            bold: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(doc.style_of(0, 0, 0).bold);

    let back = reopen(&doc);
    assert!(
        back.style_of(0, 0, 0).bold,
        "bold must survive the round trip"
    );
    assert_eq!(back.sheets()[0].display(0, 0), "1", "value intact too");
}

#[test]
fn fill_and_font_colour_survive() {
    let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    doc.set_style(
        0,
        0,
        0,
        &CellStyle {
            fill_color: Some("FFFF00".into()),
            font_color: Some("FF0000".into()),
            ..Default::default()
        },
    )
    .unwrap();

    let s = reopen(&doc).style_of(0, 0, 0);
    assert_eq!(s.fill_color.as_deref(), Some("FFFF00"));
    assert_eq!(s.font_color.as_deref(), Some("FF0000"));
}

#[test]
fn an_empty_cell_can_be_coloured() {
    // Colouring a blank cell must still write it, or the fill is lost.
    let mut doc = open("");
    doc.set_style(
        0,
        5,
        5,
        &CellStyle {
            fill_color: Some("00B0F0".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        reopen(&doc).style_of(0, 5, 5).fill_color.as_deref(),
        Some("00B0F0")
    );
}

#[test]
fn formatting_survives_a_value_change() {
    let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    doc.set_style(
        0,
        0,
        0,
        &CellStyle {
            bold: true,
            ..Default::default()
        },
    )
    .unwrap();
    doc.set_cell_input(0, 0, 0, "99").unwrap();
    assert!(
        doc.style_of(0, 0, 0).bold,
        "editing a value must not clear its formatting"
    );
}

#[test]
fn alignment_round_trips() {
    let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    doc.set_style(
        0,
        0,
        0,
        &CellStyle {
            align: Some(HAlign::Center),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(reopen(&doc).style_of(0, 0, 0).align, Some(HAlign::Center));
}

#[test]
fn existing_styles_in_a_file_are_read() {
    let mut w = ZipWriter::new();
    w.add(
        WORKBOOK_PART,
        br#"<workbook xmlns:r="x"><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>"#,
    );
    w.add(
        "xl/_rels/workbook.xml.rels",
        br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
    );
    w.add(
        STYLES_PART,
        br#"<styleSheet><fonts count="2"><font><sz val="11"/></font><font><b/><sz val="11"/></font></fonts>
<fills count="1"><fill><patternFill patternType="none"/></fill></fills>
<borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs>
<cellXfs count="2"><xf fontId="0"/><xf fontId="1" applyFont="1"/></cellXfs></styleSheet>"#,
    );
    w.add(
        "xl/worksheets/sheet1.xml",
        br#"<worksheet><sheetData><row r="1"><c r="A1" s="1"><v>7</v></c></row></sheetData></worksheet>"#,
    );
    let doc = SheetDocument::open(&w.finish(), Limits::default()).unwrap();
    assert!(doc.style_of(0, 0, 0).bold, "must read bold from the file");
}

#[test]
fn styling_many_cells_the_same_way_does_not_grow_the_table() {
    let mut doc = open("");
    let yellow = CellStyle {
        fill_color: Some("FFFF00".into()),
        ..Default::default()
    };
    for r in 0..50 {
        doc.set_style(0, r, 0, &yellow).unwrap();
    }
    let xml = String::from_utf8(
        doc_io::ZipArchive::open(&doc.to_bytes(Limits::default()).unwrap(), Limits::default())
            .unwrap()
            .read(STYLES_PART)
            .unwrap(),
    )
    .unwrap();
    // One new fill and one new xf, not fifty of each.
    assert_eq!(xml.matches("patternType=\"solid\"").count(), 1);
}

// --- merges ----------------------------------------------------------------

#[test]
fn reads_merges_from_a_file() {
    let bytes = make_xlsx(
        r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        r#"<mergeCells count="1"><mergeCell ref="A1:C2"/></mergeCells>"#,
    );
    let doc = SheetDocument::open(&bytes, Limits::default()).unwrap();
    assert_eq!(doc.sheets()[0].merges, vec![(0, 0, 1, 2)]);
    assert_eq!(doc.merge_at(0, 1, 1), Some((0, 0, 1, 2)));
    assert_eq!(doc.merge_at(0, 9, 9), None);
}

#[test]
fn merging_clears_the_hidden_cells_and_round_trips() {
    let mut doc = open(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>keep</t></is></c>
           <c r="B1" t="inlineStr"><is><t>hidden</t></is></c></row>"#,
    );
    doc.merge_cells(0, 0, 0, 0, 1).unwrap();
    assert_eq!(doc.sheets()[0].display(0, 0), "keep");
    assert_eq!(
        doc.sheets()[0].display(0, 1),
        "",
        "a merged-away value must be cleared, not left invisible"
    );
    assert_eq!(reopen(&doc).sheets()[0].merges, vec![(0, 0, 0, 1)]);
}

#[test]
fn unmerging_removes_the_region() {
    let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    doc.merge_cells(0, 0, 0, 2, 2).unwrap();
    assert!(doc.unmerge_at(0, 1, 1));
    assert!(doc.sheets()[0].merges.is_empty());
    assert!(!doc.unmerge_at(0, 1, 1), "a second unmerge finds nothing");
}

#[test]
fn overlapping_merges_replace_rather_than_nest() {
    let mut doc = open("");
    doc.merge_cells(0, 0, 0, 1, 1).unwrap();
    doc.merge_cells(0, 0, 0, 3, 3).unwrap();
    assert_eq!(doc.sheets()[0].merges, vec![(0, 0, 3, 3)]);
}

#[test]
fn an_inverted_merge_is_rejected() {
    let mut doc = open("");
    assert!(doc.merge_cells(0, 5, 5, 1, 1).is_err());
}

// --- column widths ---------------------------------------------------------

#[test]
fn column_widths_round_trip() {
    let mut doc = open(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    doc.set_col_width(0, 2, 31.5);
    assert_eq!(
        reopen(&doc).sheets()[0].col_widths.get(&2).copied(),
        Some(31.5)
    );
}

#[test]
fn a_sheet_wide_col_element_does_not_flood_the_width_map() {
    // `<col min="1" max="16384">` is a sheet default, not 16k individual
    // widths. Expanding it literally would allocate a huge map per sheet.
    let mut w = ZipWriter::new();
    w.add(
        WORKBOOK_PART,
        br#"<workbook xmlns:r="x"><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>"#,
    );
    w.add(
        "xl/_rels/workbook.xml.rels",
        br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
    );
    w.add(
        "xl/worksheets/sheet1.xml",
        br#"<worksheet><cols><col min="1" max="16384" width="9"/></cols><sheetData/></worksheet>"#,
    );
    let doc = SheetDocument::open(&w.finish(), Limits::default()).unwrap();
    assert!(
        doc.sheets()[0].col_widths.len() < 600,
        "got {} entries",
        doc.sheets()[0].col_widths.len()
    );
}
