// Pure-Dart types shared by every platform, including web.
//
// Plan reference: MASTER-PLAN.md §7.
//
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
