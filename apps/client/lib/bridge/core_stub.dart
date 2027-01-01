// Web fallback for the core boundary.
//
// Selected by the conditional export in core.dart on platforms without
// dart:ffi — i.e. web.
//
// Plan reference: §3.1 — "Linux and Web: architecture allows, v1 does not
// ship." The core reaches web as WASM in Phase 4. Until then the shell must
// DEGRADE, not fail to compile and not crash. That degraded path is a
// first-class supported state, because it is also what a user with a broken
// native install sees.
//
// Every member here mirrors core_native.dart's public surface. If the two
// drift, the web target stops compiling — which is the point.

import 'dart:typed_data';

import 'core_types.dart';

CoreUnavailable _noCore() => CoreUnavailable(
      'dart:ffi is not available on web. The Rust core reaches web as WASM in '
      'Phase 4 (plan section 3.1). Run on Windows, macOS, Android or iOS to '
      'exercise the real core.',
    );

/// Web stand-in for the native core. Every entry point reports unavailability
/// rather than pretending to work.
class OneDocCore {
  OneDocCore._();

  static OneDocCore? get instanceOrNull => null;

  static OneDocCore open() => throw _noCore();

  (int, int) abiVersion() => (0, 0);

  CoreStatus selfTest() => CoreStatus.internalError;

  SniffResult sniff(List<int> bytes, {String? filename}) => throw _noCore();

  TextDocument readText(String path, {int limit = 0}) => throw _noCore();

  CsvDocument readCsv(String path, {int limit = 0}) => throw _noCore();

  int mergePdfs(List<String> inputs, String out) => throw _noCore();

  int extractPages(String input, List<int> pages, String out) => throw _noCore();

  int deletePages(String input, List<int> pages, String out) => throw _noCore();

  int rotatePages(String input, List<int> pages, int quarters, String out) =>
      throw _noCore();

  int splitPdf(String input, String outDir, String stem) => throw _noCore();

  Uint8List enhanceImage(Uint8List rgba, int width, int height, EnhanceMode mode) =>
      throw _noCore();

  double imageSharpness(Uint8List rgba, int width, int height) => -1.0;

  int scanToPdf(List<ScanPage> pages, double dpi, String out) => throw _noCore();

  void createWorkbook(String path, {String sheetName = 'Sheet1'}) =>
      throw _noCore();

  void createDocument(String path, {String firstParagraph = ''}) =>
      throw _noCore();

  void writeText(
    String path,
    String text, {
    String encoding = 'UTF-8',
    SourceLineEnding lineEnding = SourceLineEnding.lf,
    bool bom = false,
  }) =>
      throw _noCore();
}

/// Web stand-in. PDFium is native code; web support arrives as WASM in Phase 4.
class PdfDoc {
  PdfDoc._();

  int get pageCount => 0;

  static PdfDoc open(OneDocCore core, String path, {String? password}) {
    throw PdfError(
      PdfStatus.openFailed.code,
      'PDF viewing needs the native core, which is not available on web yet.',
    );
  }

  ({double width, double height}) pageSize(int index) =>
      throw PdfError(PdfStatus.badHandle.code, 'no native core on web');

  PdfPageImage renderPage(int index, int targetWidth) =>
      throw PdfError(PdfStatus.badHandle.code, 'no native core on web');

  String pageText(int index) =>
      throw PdfError(PdfStatus.badHandle.code, 'no native core on web');

  void close() {}
}

/// False on web: there is no native core to load.
bool get platformSupportsCore => false;

/// No filesystem on web. The Phase 1 file hub will use a file-picker plugin
/// here instead; identifying a local path by string is a desktop affordance.
Future<({List<int> head, int size, String name})?> readFileHead(String path) async {
  return null;
}

// ---------------------------------------------------------------------------
// Word / spreadsheet / text save — web stubs
// ---------------------------------------------------------------------------

/// Web stand-in for a Word document.
///
/// Every member of the native [WordDoc] appears here. If the two drift, the
/// web target stops compiling — which is the point.
class WordDoc {
  WordDoc._();

  List<WordBlock> get blocks => const [];

  WordStatus get status => const WordStatus();

  WordStyles get styles => const WordStyles();

  static WordDoc open(OneDocCore core, String path) => throw _noCore();

  void refresh() {}

  void setBlockText(int index, String text) => throw _noCore();

  void setBlockRuns(int index, List<WordRun> runs) => throw _noCore();

  void formatRange(int block, int start, int end, WordFormatPatch patch) =>
      throw _noCore();

  void setParagraphFormat(int block, WordParaFormat fmt) => throw _noCore();

  void insertParagraph(int at, {String text = '', String styleId = ''}) =>
      throw _noCore();

  void deleteBlock(int block) => throw _noCore();

  void insertImage(
    int at,
    Uint8List bytes,
    String extension, {
    int widthEmu = 0,
    int heightEmu = 0,
  }) =>
      throw _noCore();

  Uint8List? imageBytes(int block) => null;

  int replaceAll(String needle, String replacement, {bool matchCase = false}) =>
      throw _noCore();

  void setPageSetup(WordPageSetup page) => throw _noCore();

  bool undo() => false;

  bool redo() => false;

  String? warning() => null;

  void saveAs(String path) => throw _noCore();

  void close() {}
}

/// Web stand-in for a workbook.
class SheetDoc {
  SheetDoc._();

  SheetData get data => const SheetData(sheets: [], cells: []);

  static SheetDoc open(OneDocCore core, String path) => throw _noCore();

  SheetStyle styleOf(int sheetIndex, int row, int col) => const SheetStyle();

  void setStyle(int s, int t, int l, int b, int r, SheetStyle style) =>
      throw _noCore();

  void autofill(int s, int t, int l, int b, int r, int count, FillDirection d) =>
      throw _noCore();

  void sort(int s, int t, int l, int b, int r, int keyCol,
          {bool ascending = true, bool hasHeader = false}) =>
      throw _noCore();

  void mergeCells(int s, int t, int l, int b, int r) => throw _noCore();

  bool unmerge(int s, int row, int col) => false;

  List<SheetRange> merges(int s) => const [];

  void restructure(int s, SheetAxis axis, int at, int delta) {}

  bool undo(int s) => false;

  bool redo(int s) => false;

  (bool, bool) undoState() => (false, false);

  void setRowHeight(int s, int row, double height) {}

  Map<int, double> colWidths(int s) => const {};

  Map<int, double> rowHeights(int s) => const {};

  void clearRange(int s, int t, int l, int b, int r) => throw _noCore();

  void setColWidth(int s, int col, double width) {}

  void selectSheet(int index) {}

  void setCell(int sheetIndex, int row, int col, String text) => throw _noCore();

  String? warning() => null;

  void saveAs(String path) => throw _noCore();

  void close() {}
}
