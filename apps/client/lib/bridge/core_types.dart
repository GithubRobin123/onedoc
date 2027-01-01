// Pure-Dart types shared by every platform, including web.
//
// Plan reference: MASTER-PLAN.md §7.
//
// `foundation` is the one Flutter import allowed here: it is pure Dart, it
// compiles for web, and it re-exports `dart:typed_data`. It brings
// `@immutable`, which the value types below rely on to keep the analyzer
// honest about their semantics.
import 'package:flutter/foundation.dart';

// IMPORTANT: this file must NOT import dart:ffi or dart:io. It is compiled for
// web too, where neither exists. Platform-specific loading lives in
// core_native.dart / core_stub.dart behind the conditional export in core.dart.
//
// The integers below are a WIRE CONTRACT with `core/ffi/src/lib.rs`. They are
// pinned on both sides deliberately: reordering a Rust enum must not silently
// change what a deployed client understands. `core/ffi` has tests asserting
// these same numbers — change one side and the other must change too.

/// Result codes from the core. Mirrors Rust `Status`.
enum CoreStatus {
  ok(0),
  nullPointer(-1),
  invalidUtf8(-2),
  internalError(-3),
  abiMismatch(-4);

  const CoreStatus(this.code);
  final int code;

  static CoreStatus fromCode(int code) => CoreStatus.values.firstWhere(
        (s) => s.code == code,
        orElse: () => CoreStatus.internalError,
      );
}

/// Detected document format. Mirrors Rust `FormatCode`.
enum DocFormat {
  unknown(0, 'Unknown'),
  pdf(1, 'PDF'),
  docx(2, 'Word (DOCX)'),
  xlsx(3, 'Excel (XLSX)'),
  pptx(4, 'PowerPoint (PPTX)'),
  odt(5, 'OpenDocument Text'),
  ods(6, 'OpenDocument Sheet'),
  odp(7, 'OpenDocument Slides'),
  doc(8, 'Word 97-2003 (DOC)'),
  xls(9, 'Excel 97-2003 (XLS)'),
  ppt(10, 'PowerPoint 97-2003 (PPT)'),
  ole2Unknown(11, 'Legacy Office container'),
  rtf(12, 'Rich Text (RTF)'),
  epub(13, 'EPUB'),
  jpeg(14, 'JPEG'),
  png(15, 'PNG'),
  gif(16, 'GIF'),
  bmp(17, 'BMP'),
  tiff(18, 'TIFF'),
  webp(19, 'WebP'),
  heic(20, 'HEIC'),
  svg(21, 'SVG'),
  plainText(22, 'Plain text'),
  csv(23, 'CSV'),
  markdown(24, 'Markdown'),
  json(25, 'JSON'),
  xml(26, 'XML'),
  zip(27, 'ZIP archive'),
  rar(28, 'RAR archive'),
  sevenZip(29, '7z archive'),
  gzip(30, 'gzip'),
  tar(31, 'TAR archive');

  const DocFormat(this.code, this.label);
  final int code;
  final String label;

  static DocFormat fromCode(int code) => DocFormat.values.firstWhere(
        (f) => f.code == code,
        orElse: () => DocFormat.unknown,
      );
}

/// How confident the sniffer is. Drives the "best effort" affordance in the UI.
enum SniffConfidence { guess, likely, certain }

/// Mirrors Rust `DocKind`, and decides which viewer the shell routes to.
enum DocKind {
  text(0),
  pdf(1),
  word(2),
  sheet(3),
  slide(4),
  image(5),
  ebook(6),
  archive(7);

  const DocKind(this.code);
  final int code;

  static DocKind fromCode(int code) => DocKind.values.firstWhere(
        (k) => k.code == code,
        orElse: () => DocKind.text,
      );
}

/// A sniff result on the Dart side.
class SniffResult {
  const SniffResult({
    required this.format,
    required this.confidence,
    required this.supportedInV1,
    required this.kind,
  });

  final DocFormat format;
  final SniffConfidence confidence;

  /// False for formats that only arrive in v2.0+ (§3.2). The shell shows an
  /// honest "preview / best effort" banner rather than rendering it badly.
  final bool supportedInV1;
  final DocKind kind;

  @override
  String toString() =>
      '${format.label} (${confidence.name}${supportedInV1 ? '' : ', not in v1'})';
}

/// Thrown when the core cannot be loaded or its ABI does not match.
class CoreUnavailable implements Exception {
  CoreUnavailable(this.reason);
  final String reason;
  @override
  String toString() => 'OneDoc core unavailable: $reason';
}

/// Mirrors `doc_io::sniff::SNIFF_WINDOW`. Only this many bytes of any file are
/// ever read for identification — a 200 MB PDF costs the same as a 2 KB one
/// (§15.1).
const int kSniffWindowBytes = 4096;

/// ABI major version this client is built against. A mismatch is refused
/// rather than risked.
const int kExpectedAbiMajor = 1;

// ---------------------------------------------------------------------------
// PDF
// ---------------------------------------------------------------------------

/// PDF-specific result codes. Mirrors Rust `PdfStatus` in core/ffi/src/pdf.rs.
/// **Contractual integers** — asserted on both sides.
enum PdfStatus {
  badHandle(-10, 'Document is no longer open'),
  passwordRequired(-11, 'This PDF is password protected'),
  damaged(-12, 'This file is damaged or is not a PDF'),
  outOfRange(-13, 'That page does not exist'),
  openFailed(-14, 'Could not open the file');

  const PdfStatus(this.code, this.message);
  final int code;
  final String message;

  static PdfStatus? fromCode(int code) {
    for (final s in PdfStatus.values) {
      if (s.code == code) return s;
    }
    return null;
  }
}

/// Thrown when a PDF operation fails. Carries a message fit to show a user
/// (section 16.3: every user-facing failure has an actionable message).
class PdfError implements Exception {
  PdfError(this.code, this.message);

  factory PdfError.fromCode(int code) {
    final pdf = PdfStatus.fromCode(code);
    if (pdf != null) return PdfError(code, pdf.message);
    final core = CoreStatus.fromCode(code);
    return PdfError(code, 'Internal error (${core.name})');
  }

  final int code;
  final String message;

  @override
  String toString() => message;
}

/// One rendered page: RGBA8888 pixels plus their dimensions.
class PdfPageImage {
  const PdfPageImage({
    required this.width,
    required this.height,
    required this.pixels,
  });

  final int width;
  final int height;

  /// RGBA8888, `width * height * 4` bytes. Ready for
  /// `ui.decodeImageFromPixels` with no byte swizzling — the core renders with
  /// PDFium's FPDF_REVERSE_BYTE_ORDER precisely so this is free.
  final Uint8List pixels;
}

// ---------------------------------------------------------------------------
// Text / CSV
// ---------------------------------------------------------------------------

enum SourceLineEnding { none, lf, crlf, cr }

/// A decoded text file plus what the core learned decoding it.
class TextDocument {
  const TextDocument({
    required this.text,
    required this.encoding,
    required this.hadBom,
    required this.truncated,
    required this.lineEnding,
    required this.totalBytes,
  });

  final String text;

  /// e.g. `UTF-8`, `windows-1252`. Shown in the status bar because getting
  /// this wrong is the classic "why is my apostrophe a black diamond" bug.
  final String encoding;
  final bool hadBom;

  /// True when only the head of the file was read (§15.1).
  final bool truncated;
  final SourceLineEnding lineEnding;
  final int totalBytes;
}

/// A parsed CSV/TSV grid.
class CsvDocument {
  const CsvDocument({
    required this.rows,
    required this.columns,
    required this.delimiter,
    required this.ragged,
    required this.truncated,
  });

  final List<List<String>> rows;
  final int columns;
  final String delimiter;

  /// True when rows had differing field counts — displayed, not rejected.
  final bool ragged;
  final bool truncated;

  String cell(int row, int col) {
    if (row < 0 || row >= rows.length) return '';
    final r = rows[row];
    return col >= 0 && col < r.length ? r[col] : '';
  }

  String get delimiterLabel => switch (delimiter) {
        ',' => 'comma',
        '\t' => 'tab',
        ';' => 'semicolon',
        '|' => 'pipe',
        _ => delimiter,
      };
}

// ---------------------------------------------------------------------------
// Scanner
// ---------------------------------------------------------------------------

/// Enhancement presets. Codes are contractual with Rust `Enhance`.
enum EnhanceMode {
  none(0, 'Original'),
  auto(1, 'Auto'),
  document(2, 'Document'),
  grayscale(3, 'Greyscale'),
  blackWhite(4, 'Black & white');

  const EnhanceMode(this.code, this.label);
  final int code;
  final String label;
}

/// One page held in a scanning session.
class ScanPage {
  ScanPage({
    required this.width,
    required this.height,
    required this.original,
    required this.sharpness,
  }) : processed = original;

  final int width;
  final int height;

  /// Untouched RGBA, so changing the enhancement never compounds losses.
  final Uint8List original;
  Uint8List processed;
  final double sharpness;

  /// Below this the capture is likely too blurry to OCR (Rust BLUR_THRESHOLD).
  bool get isBlurry => sharpness >= 0 && sharpness < 100.0;
}

/// Result codes for page operations. Mirrors Rust `OpStatus`.
enum OpStatus {
  badPath(-30, 'Invalid file path'),
  outputExists(-31, 'A file of that name already exists'),
  failed(-32, 'The operation failed'),
  badArgument(-33, 'Invalid selection');

  const OpStatus(this.code, this.message);
  final int code;
  final String message;

  static OpStatus? fromCode(int code) {
    for (final s in OpStatus.values) {
      if (s.code == code) return s;
    }
    return null;
  }
}

class OpError implements Exception {
  OpError(this.code, this.message);

  factory OpError.fromCode(int code) {
    final op = OpStatus.fromCode(code);
    if (op != null) return OpError(code, op.message);
    return OpError(code, 'Operation failed (code $code)');
  }

  final int code;
  final String message;

  @override
  String toString() => message;
}

// ---------------------------------------------------------------------------
// Word / spreadsheet editing
// ---------------------------------------------------------------------------

/// Result codes for the document surface. Mirrors Rust `DocStatus`.
enum DocOpStatus {
  badHandle(-40, 'This document is no longer open'),
  openFailed(-41, 'Could not open the document'),
  saveRefused(-42, 'Saving was refused to avoid corrupting the file'),
  badArgument(-43, 'Invalid selection'),
  writeFailed(-44, 'Could not write the file');

  const DocOpStatus(this.code, this.message);
  final int code;
  final String message;

  static DocOpStatus? fromCode(int code) {
    for (final s in DocOpStatus.values) {
      if (s.code == code) return s;
    }
    return null;
  }
}

class DocOpError implements Exception {
  DocOpError(this.code, this.message);

  factory DocOpError.fromCode(int code) {
    final d = DocOpStatus.fromCode(code);
    if (d != null) return DocOpError(code, d.message);
    return DocOpError(code, 'Operation failed (code $code)');
  }

  final int code;
  final String message;

  @override
  String toString() => message;
}

/// What kind of block a Word paragraph is. Mirrors Rust `BlockKind`.
enum WordBlockKind { paragraph, heading, listItem, tableCell, image }

/// Paragraph alignment. Index 0 is "inherit from the style", which is not the
/// same as left — a centred heading style would be overridden by writing
/// `left` into every paragraph.
enum WordAlign { unset, left, center, right, justify }

/// Bullets, numbers, or neither. Mirrors Rust `ListKind`.
enum WordListKind { none, bullet, number }

/// Baseline shift of a run. Mirrors Rust `VertAlign`.
enum WordVertAlign { baseline, superscript, subscript }

/// Twentieths of a point per inch — the unit Word measures pages and indents
/// in. Every layout number in the editor passes through this.
const int kTwipsPerInch = 1440;

/// English Metric Units per inch, which is what DrawingML sizes pictures in.
const int kEmuPerInch = 914400;

/// Character formatting of one run. Mirrors Rust `RunFmt`.
///
/// Empty strings and zero mean **inherit**, never "off": a run with
/// [sizeHalfPoints] of 0 takes its size from the paragraph style.
@immutable
class WordRunFormat {
  const WordRunFormat({
    this.bold = false,
    this.italic = false,
    this.underline = false,
    this.strike = false,
    this.vert = WordVertAlign.baseline,
    this.font = '',
    this.sizeHalfPoints = 0,
    this.color = '',
    this.highlight = '',
  });

  final bool bold;
  final bool italic;
  final bool underline;
  final bool strike;
  final WordVertAlign vert;

  /// Typeface name, or empty to inherit.
  final String font;

  /// Size in half-points (24 = 12pt), or 0 to inherit.
  final int sizeHalfPoints;

  /// `RRGGBB`, or empty to inherit.
  final String color;

  /// Word highlight colour name, or empty for none.
  final String highlight;

  double? get pointSize => sizeHalfPoints == 0 ? null : sizeHalfPoints / 2;

  WordRunFormat copyWith({
    bool? bold,
    bool? italic,
    bool? underline,
    bool? strike,
    WordVertAlign? vert,
    String? font,
    int? sizeHalfPoints,
    String? color,
    String? highlight,
  }) =>
      WordRunFormat(
        bold: bold ?? this.bold,
        italic: italic ?? this.italic,
        underline: underline ?? this.underline,
        strike: strike ?? this.strike,
        vert: vert ?? this.vert,
        font: font ?? this.font,
        sizeHalfPoints: sizeHalfPoints ?? this.sizeHalfPoints,
        color: color ?? this.color,
        highlight: highlight ?? this.highlight,
      );

  @override
  bool operator ==(Object other) =>
      other is WordRunFormat &&
      other.bold == bold &&
      other.italic == italic &&
      other.underline == underline &&
      other.strike == strike &&
      other.vert == vert &&
      other.font == font &&
      other.sizeHalfPoints == sizeHalfPoints &&
      other.color == color &&
      other.highlight == highlight;

  @override
  int get hashCode => Object.hash(
      bold, italic, underline, strike, vert, font, sizeHalfPoints, color, highlight);
}

/// One run of uniformly formatted text. Mirrors Rust `Run`.
@immutable
class WordRun {
  const WordRun({
    required this.text,
    this.format = const WordRunFormat(),
    this.src = -1,
  });

  final String text;
  final WordRunFormat format;

  /// Index of the run this came from in the unedited paragraph, or -1 for
  /// text the user typed. **Carry this through when splitting a run**: it is
  /// how run properties the core does not model survive an edit.
  final int src;

  WordRun copyWith({String? text, WordRunFormat? format, int? src}) => WordRun(
        text: text ?? this.text,
        format: format ?? this.format,
        src: src ?? this.src,
      );
}

/// Paragraph-level formatting. Mirrors Rust `ParaFmt`. Lengths are twips.
@immutable
class WordParaFormat {
  const WordParaFormat({
    this.styleId = '',
    this.align = WordAlign.unset,
    this.indentLeft = 0,
    this.indentRight = 0,
    this.indentFirstLine = 0,
    this.spaceBefore = 0,
    this.spaceAfter = 0,
    this.lineSpacing = 0,
    this.list = WordListKind.none,
    this.listLevel = 0,
  });

  final String styleId;
  final WordAlign align;
  final int indentLeft;
  final int indentRight;

  /// Negative is a hanging indent.
  final int indentFirstLine;
  final int spaceBefore;
  final int spaceAfter;

  /// 240 is single spacing; 0 means unset.
  final int lineSpacing;
  final WordListKind list;
  final int listLevel;

  WordParaFormat copyWith({
    String? styleId,
    WordAlign? align,
    int? indentLeft,
    int? indentRight,
    int? indentFirstLine,
    int? spaceBefore,
    int? spaceAfter,
    int? lineSpacing,
    WordListKind? list,
    int? listLevel,
  }) =>
      WordParaFormat(
        styleId: styleId ?? this.styleId,
        align: align ?? this.align,
        indentLeft: indentLeft ?? this.indentLeft,
        indentRight: indentRight ?? this.indentRight,
        indentFirstLine: indentFirstLine ?? this.indentFirstLine,
        spaceBefore: spaceBefore ?? this.spaceBefore,
        spaceAfter: spaceAfter ?? this.spaceAfter,
        lineSpacing: lineSpacing ?? this.lineSpacing,
        list: list ?? this.list,
        listLevel: listLevel ?? this.listLevel,
      );
}

/// One block of a Word document's reading view.
class WordBlock {
  WordBlock({
    required this.kind,
    required this.headingLevel,
    required this.text,
    this.runs = const [],
    this.format = const WordParaFormat(),
    this.complex = false,
    this.tableDepth = 0,
    this.imageWidthEmu = 0,
    this.imageHeightEmu = 0,
  });

  final WordBlockKind kind;

  /// 1-9 for headings, 0 otherwise.
  final int headingLevel;

  /// Flattened text of every run, for search and word counts.
  String text;

  final List<WordRun> runs;
  final WordParaFormat format;

  /// True when a rewrite of this paragraph would lose a hyperlink, field,
  /// comment anchor or tracked change. Surfaced before saving, not after.
  final bool complex;

  /// Nesting depth inside tables.
  final int tableDepth;

  final int imageWidthEmu;
  final int imageHeightEmu;

  bool get hasImage => kind == WordBlockKind.image;

  /// Formatting every run agrees on — what a toolbar should show as active.
  WordRunFormat get commonFormat {
    final visible = runs.where((r) => r.text.isNotEmpty).toList();
    if (visible.isEmpty) {
      return runs.isEmpty ? const WordRunFormat() : runs.first.format;
    }
    var acc = visible.first.format;
    for (final r in visible.skip(1)) {
      final f = r.format;
      acc = WordRunFormat(
        bold: acc.bold && f.bold,
        italic: acc.italic && f.italic,
        underline: acc.underline && f.underline,
        strike: acc.strike && f.strike,
        vert: acc.vert == f.vert ? acc.vert : WordVertAlign.baseline,
        font: acc.font == f.font ? acc.font : '',
        sizeHalfPoints: acc.sizeHalfPoints == f.sizeHalfPoints ? acc.sizeHalfPoints : 0,
        color: acc.color == f.color ? acc.color : '',
        highlight: acc.highlight == f.highlight ? acc.highlight : '',
      );
    }
    return acc;
  }
}

/// Page size and margins, in twips. Mirrors Rust `PageSetup`.
@immutable
class WordPageSetup {
  const WordPageSetup({
    this.width = 11906,
    this.height = 16838,
    this.marginLeft = 1440,
    this.marginRight = 1440,
    this.marginTop = 1440,
    this.marginBottom = 1440,
    this.landscape = false,
  });

  final int width;
  final int height;
  final int marginLeft;
  final int marginRight;
  final int marginTop;
  final int marginBottom;
  final bool landscape;

  /// Floored, because a document whose margins exceed its page is malformed
  /// but still has to be laid out rather than crash the view.
  int get contentWidth =>
      (width - marginLeft - marginRight).clamp(720, 1 << 30);

  int get contentHeight =>
      (height - marginTop - marginBottom).clamp(720, 1 << 30);

  WordPageSetup copyWith({
    int? width,
    int? height,
    int? marginLeft,
    int? marginRight,
    int? marginTop,
    int? marginBottom,
    bool? landscape,
  }) =>
      WordPageSetup(
        width: width ?? this.width,
        height: height ?? this.height,
        marginLeft: marginLeft ?? this.marginLeft,
        marginRight: marginRight ?? this.marginRight,
        marginTop: marginTop ?? this.marginTop,
        marginBottom: marginBottom ?? this.marginBottom,
        landscape: landscape ?? this.landscape,
      );

  WordPageSetup get rotated => WordPageSetup(
        width: height,
        height: width,
        marginLeft: marginLeft,
        marginRight: marginRight,
        marginTop: marginTop,
        marginBottom: marginBottom,
        landscape: !landscape,
      );

  /// The named paper sizes the Layout tab offers.
  static const a4 = WordPageSetup();
  static const letter = WordPageSetup(width: 12240, height: 15840);
  static const legal = WordPageSetup(width: 12240, height: 20160);
  static const a5 = WordPageSetup(width: 8391, height: 11906);
}

/// Word counts and edit state, for the status bar.
@immutable
class WordStatus {
  const WordStatus({
    this.page = const WordPageSetup(),
    this.words = 0,
    this.characters = 0,
    this.charactersNoSpaces = 0,
    this.paragraphs = 0,
    this.images = 0,
    this.dirty = false,
    this.canUndo = false,
    this.canRedo = false,
    this.revision = 0,
  });

  final WordPageSetup page;
  final int words;
  final int characters;
  final int charactersNoSpaces;
  final int paragraphs;
  final int images;
  final bool dirty;
  final bool canUndo;
  final bool canRedo;

  /// Bumped by every edit in the core, so the UI can tell states apart.
  final int revision;
}

/// One of the document's own style definitions, resolved through `basedOn`.
///
/// Read from `word/styles.xml`. This is where a real Word document keeps
/// almost all of its formatting — in a 312-paragraph document measured during
/// development, exactly one run carried direct character formatting and every
/// other visual difference came from here.
@immutable
class WordStyleDef {
  const WordStyleDef({
    required this.id,
    required this.name,
    this.headingLevel = 0,
    this.quick = false,
    this.isDefault = false,
    this.run = const WordRunFormat(),
    this.para = const WordParaFormat(),
  });

  final String id;

  /// The human name, e.g. `heading 1`.
  final String name;

  /// 1-9 when this style acts as a heading, 0 otherwise.
  final int headingLevel;

  /// True for styles Word shows in its gallery.
  final bool quick;

  /// True for the document's default paragraph style.
  final bool isDefault;

  final WordRunFormat run;
  final WordParaFormat para;

  /// A display label: the name, tidied the way Word shows it.
  String get label {
    if (name.isEmpty) return id;
    if (!name.startsWith('heading ')) return name;
    return 'Heading ${name.substring(8)}';
  }
}

/// A document's style definitions plus its defaults.
@immutable
class WordStyles {
  const WordStyles({
    this.styles = const [],
    this.defaultRun = const WordRunFormat(),
    this.defaultPara = const WordParaFormat(),
    this.defaultStyleId = '',
  });

  /// Gallery styles first, then headings by level, then the rest by name.
  final List<WordStyleDef> styles;

  /// What a paragraph with no style at all looks like.
  final WordRunFormat defaultRun;
  final WordParaFormat defaultPara;
  final String defaultStyleId;

  bool get isEmpty => styles.isEmpty;

  WordStyleDef? byId(String id) {
    final key = id.toLowerCase();
    for (final s in styles) {
      if (s.id.toLowerCase() == key) return s;
    }
    return null;
  }
}

/// Which properties a formatting call changes. Mirrors the `mask` bits of
/// `onedoc_docx_format_range`; a property left out is not touched, which is
/// what lets Bold toggle without also clearing the font.
class WordFormatPatch {
  const WordFormatPatch({
    this.bold,
    this.italic,
    this.underline,
    this.strike,
    this.vert,
    this.font,
    this.sizeHalfPoints,
    this.color,
    this.highlight,
  });

  final bool? bold;
  final bool? italic;
  final bool? underline;
  final bool? strike;
  final WordVertAlign? vert;
  final String? font;
  final int? sizeHalfPoints;
  final String? color;
  final String? highlight;

  int get mask =>
      (bold != null ? 1 : 0) |
      (italic != null ? 2 : 0) |
      (underline != null ? 4 : 0) |
      (strike != null ? 8 : 0) |
      (vert != null ? 16 : 0) |
      (font != null ? 32 : 0) |
      (sizeHalfPoints != null ? 64 : 0) |
      (color != null ? 128 : 0) |
      (highlight != null ? 256 : 0);

  int get flags =>
      ((bold ?? false) ? 1 : 0) |
      ((italic ?? false) ? 2 : 0) |
      ((underline ?? false) ? 4 : 0) |
      ((strike ?? false) ? 8 : 0);

  /// Apply this patch to a format, for previewing the result locally.
  WordRunFormat applyTo(WordRunFormat f) => f.copyWith(
        bold: bold,
        italic: italic,
        underline: underline,
        strike: strike,
        vert: vert,
        font: font,
        sizeHalfPoints: sizeHalfPoints,
        color: color,
        highlight: highlight,
      );
}

/// Summary of one worksheet, for building the tab bar.
class SheetInfo {
  const SheetInfo({
    required this.name,
    required this.cellCount,
    required this.rows,
    required this.cols,
  });

  final String name;
  final int cellCount;

  /// Extent of the populated range, so the grid knows how big to be.
  final int rows;
  final int cols;
}

/// One populated cell as the grid needs it.
class SheetCell {
  const SheetCell({
    required this.row,
    required this.col,
    required this.text,
    required this.hasFormula,
    this.formula = '',
    this.unevaluated = false,
  });

  final int row;
  final int col;

  /// The computed, display-ready value.
  final String text;

  /// True when this cell holds a formula rather than a literal.
  final bool hasFormula;

  /// The formula source without its leading `=`, for the formula bar.
  final String formula;

  /// True when the formula uses something the engine cannot evaluate
  /// (cross-sheet reference, array formula), so [text] is the value cached in
  /// the file rather than a freshly computed one.
  final bool unevaluated;
}

/// A workbook's sheets plus the cells of the one currently being viewed.
class SheetData {
  const SheetData({required this.sheets, required this.cells});
  final List<SheetInfo> sheets;
  final List<SheetCell> cells;
}

/// Spreadsheet-style column name: A, B, ... Z, AA, AB, ...
String columnName(int col) {
  var n = col;
  var name = '';
  while (true) {
    name = String.fromCharCode(65 + (n % 26)) + name;
    n = n ~/ 26 - 1;
    if (n < 0) break;
  }
  return name;
}

// ---------------------------------------------------------------------------
// Spreadsheet formatting
// ---------------------------------------------------------------------------

/// Horizontal alignment. Mirrors Rust `HAlign`; the integers are contractual.
enum CellAlign { none, left, center, right }

/// Formatting for a cell. Mirrors Rust `CellStyle`.
class SheetStyle {
  const SheetStyle({
    this.bold = false,
    this.italic = false,
    this.underline = false,
    this.wrap = false,
    this.fontSize,
    this.fontColor,
    this.fillColor,
    this.align = CellAlign.none,
  });

  final bool bold;
  final bool italic;
  final bool underline;
  final bool wrap;

  /// Points, or null for the workbook default.
  final double? fontSize;

  /// `0xRRGGBB`, or null for none.
  final int? fontColor;
  final int? fillColor;
  final CellAlign align;

  SheetStyle copyWith({
    bool? bold,
    bool? italic,
    bool? underline,
    bool? wrap,
    double? fontSize,
    int? fontColor,
    int? fillColor,
    CellAlign? align,
    bool clearFontColor = false,
    bool clearFillColor = false,
  }) =>
      SheetStyle(
        bold: bold ?? this.bold,
        italic: italic ?? this.italic,
        underline: underline ?? this.underline,
        wrap: wrap ?? this.wrap,
        fontSize: fontSize ?? this.fontSize,
        fontColor: clearFontColor ? null : (fontColor ?? this.fontColor),
        fillColor: clearFillColor ? null : (fillColor ?? this.fillColor),
        align: align ?? this.align,
      );

  /// Pack into the bit flags the ABI expects. Must match Rust `style_flags`.
  int toFlags() {
    var f = 0;
    if (bold) f |= 1 << 0;
    if (italic) f |= 1 << 1;
    if (underline) f |= 1 << 2;
    if (wrap) f |= 1 << 3;
    f |= align.index << 4;
    return f;
  }

  static SheetStyle fromFlags(int flags, double size, int fontColor, int fillColor) =>
      SheetStyle(
        bold: flags & (1 << 0) != 0,
        italic: flags & (1 << 1) != 0,
        underline: flags & (1 << 2) != 0,
        wrap: flags & (1 << 3) != 0,
        fontSize: size > 0 ? size : null,
        fontColor: fontColor >= 0 ? fontColor : null,
        fillColor: fillColor >= 0 ? fillColor : null,
        align: CellAlign.values[((flags >> 4) & 0x3).clamp(0, 3)],
      );
}

/// Which way a fill handle was dragged. Integers are contractual.
enum FillDirection { down, up, right, left }

/// An inclusive rectangle of cells, as merged ranges come back from the core.
class SheetRange {
  const SheetRange(this.top, this.left, this.bottom, this.right);

  final int top;
  final int left;
  final int bottom;
  final int right;

  int get rowSpan => bottom - top + 1;
  int get colSpan => right - left + 1;

  bool contains(int r, int c) =>
      r >= top && r <= bottom && c >= left && c <= right;

  @override
  bool operator ==(Object other) =>
      other is SheetRange &&
      other.top == top &&
      other.left == left &&
      other.bottom == bottom &&
      other.right == right;

  @override
  int get hashCode => Object.hash(top, left, bottom, right);

  @override
  String toString() => 'SheetRange($top,$left,$bottom,$right)';
}

/// Which way a structural edit runs. Integers are contractual with
/// `onedoc_xlsx_restructure`.
enum SheetAxis { row, col }
