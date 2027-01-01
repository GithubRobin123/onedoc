// Native (dart:ffi) implementation of the core boundary.
//
// Selected automatically by the conditional export in core.dart on every
// platform that has dart:ffi — Windows, macOS, Android, iOS.

import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'core_types.dart';

/// Separator for path and index lists crossing the boundary.
///
/// NUL, because it is the one byte a path cannot contain on any supported
/// platform. Newline would be simpler to debug but is wrong: POSIX paths may
/// legally contain newlines.
final String _nul = String.fromCharCode(0);

/// Layout must match Rust `SniffOut` exactly.
final class SniffOutNative extends Struct {
  @Int32()
  external int format;
  @Int32()
  external int confidence;
  @Int32()
  external int supportedV1;
  @Int32()
  external int kind;
}

typedef _AbiVersionNative = Int32 Function(Pointer<Uint32>, Pointer<Uint32>);
typedef _AbiVersionDart = int Function(Pointer<Uint32>, Pointer<Uint32>);

typedef _SniffNative = Int32 Function(
    Pointer<Uint8>, Size, Pointer<Utf8>, Pointer<SniffOutNative>);
typedef _SniffDart = int Function(
    Pointer<Uint8>, int, Pointer<Utf8>, Pointer<SniffOutNative>);

typedef _SelfTestNative = Int32 Function();
typedef _SelfTestDart = int Function();

typedef _PdfOpenNative = Int32 Function(Pointer<Utf8>, Pointer<Utf8>, Pointer<Uint64>);
typedef _PdfOpenDart = int Function(Pointer<Utf8>, Pointer<Utf8>, Pointer<Uint64>);

typedef _PdfPageCountNative = Int32 Function(Uint64);
typedef _PdfPageCountDart = int Function(int);

typedef _PdfPageSizeNative = Int32 Function(Uint64, Uint32, Pointer<Float>, Pointer<Float>);
typedef _PdfPageSizeDart = int Function(int, int, Pointer<Float>, Pointer<Float>);

typedef _PdfRenderNative = Int32 Function(Uint64, Uint32, Uint32, Pointer<Uint32>,
    Pointer<Uint32>, Pointer<Pointer<Uint8>>, Pointer<Size>);
typedef _PdfRenderDart = int Function(int, int, int, Pointer<Uint32>, Pointer<Uint32>,
    Pointer<Pointer<Uint8>>, Pointer<Size>);

typedef _PdfTextNative = Int32 Function(
    Uint64, Uint32, Pointer<Pointer<Uint8>>, Pointer<Size>);
typedef _PdfTextDart = int Function(int, int, Pointer<Pointer<Uint8>>, Pointer<Size>);

typedef _PdfCloseNative = Int32 Function(Uint64);
typedef _PdfCloseDart = int Function(int);

typedef _BufferFreeNative = Void Function(Pointer<Uint8>, Size);
typedef _BufferFreeDart = void Function(Pointer<Uint8>, int);

typedef _BlobNative = Int32 Function(
    Pointer<Utf8>, Size, Pointer<Pointer<Uint8>>, Pointer<Size>);
typedef _BlobDart = int Function(
    Pointer<Utf8>, int, Pointer<Pointer<Uint8>>, Pointer<Size>);

typedef _MergeNative = Int32 Function(Pointer<Uint8>, Size, Pointer<Utf8>);
typedef _MergeDart = int Function(Pointer<Uint8>, int, Pointer<Utf8>);

typedef _PagesOpNative = Int32 Function(
    Pointer<Utf8>, Pointer<Uint8>, Size, Pointer<Utf8>);
typedef _PagesOpDart = int Function(Pointer<Utf8>, Pointer<Uint8>, int, Pointer<Utf8>);

typedef _RotateNative = Int32 Function(
    Pointer<Utf8>, Pointer<Uint8>, Size, Int32, Pointer<Utf8>);
typedef _RotateDart = int Function(Pointer<Utf8>, Pointer<Uint8>, int, int, Pointer<Utf8>);

typedef _SplitNative = Int32 Function(Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>);
typedef _SplitDart = int Function(Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>);

typedef _EnhanceNative = Int32 Function(
    Pointer<Uint8>, Uint32, Uint32, Int32, Pointer<Pointer<Uint8>>, Pointer<Size>);
typedef _EnhanceDart = int Function(
    Pointer<Uint8>, int, int, int, Pointer<Pointer<Uint8>>, Pointer<Size>);

typedef _SharpnessNative = Double Function(Pointer<Uint8>, Uint32, Uint32);
typedef _SharpnessDart = double Function(Pointer<Uint8>, int, int);

typedef _ScanPdfNative = Int32 Function(
    Pointer<Uint8>, Size, Pointer<Uint32>, Size, Float, Pointer<Utf8>);
typedef _ScanPdfDart = int Function(
    Pointer<Uint8>, int, Pointer<Uint32>, int, double, Pointer<Utf8>);

typedef _TextWriteNative = Int32 Function(
    Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>, Int32, Int32);
typedef _TextWriteDart = int Function(
    Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>, int, int);

typedef _DocOpenNative = Int32 Function(Pointer<Utf8>, Pointer<Uint64>);
typedef _DocOpenDart = int Function(Pointer<Utf8>, Pointer<Uint64>);

typedef _DocBlobNative = Int32 Function(
    Uint64, Pointer<Pointer<Uint8>>, Pointer<Size>);
typedef _DocBlobDart = int Function(int, Pointer<Pointer<Uint8>>, Pointer<Size>);

typedef _XlsxReadNative = Int32 Function(
    Uint64, Uint32, Pointer<Pointer<Uint8>>, Pointer<Size>);
typedef _XlsxReadDart = int Function(
    int, int, Pointer<Pointer<Uint8>>, Pointer<Size>);

typedef _SetBlockNative = Int32 Function(Uint64, Uint32, Pointer<Utf8>);
typedef _SetBlockDart = int Function(int, int, Pointer<Utf8>);

typedef _SetCellNative = Int32 Function(
    Uint64, Uint32, Uint32, Uint32, Pointer<Utf8>);
typedef _SetCellDart = int Function(int, int, int, int, Pointer<Utf8>);

typedef _DocSaveNative = Int32 Function(Uint64, Pointer<Utf8>);
typedef _DocSaveDart = int Function(int, Pointer<Utf8>);

typedef _SetStyleNative = Int32 Function(
    Uint64, Uint32, Uint32, Uint32, Uint32, Uint32, Uint32, Double, Int32, Int32);
typedef _SetStyleDart = int Function(
    int, int, int, int, int, int, int, double, int, int);

typedef _GetStyleNative = Int32 Function(Uint64, Uint32, Uint32, Uint32,
    Pointer<Uint32>, Pointer<Double>, Pointer<Int32>, Pointer<Int32>);
typedef _GetStyleDart = int Function(int, int, int, int, Pointer<Uint32>,
    Pointer<Double>, Pointer<Int32>, Pointer<Int32>);

typedef _AutofillNative = Int32 Function(
    Uint64, Uint32, Uint32, Uint32, Uint32, Uint32, Uint32, Int32);
typedef _AutofillDart = int Function(int, int, int, int, int, int, int, int);

typedef _SortNative = Int32 Function(
    Uint64, Uint32, Uint32, Uint32, Uint32, Uint32, Uint32, Int32, Int32);
typedef _SortDart = int Function(int, int, int, int, int, int, int, int, int);

typedef _RangeOpNative = Int32 Function(
    Uint64, Uint32, Uint32, Uint32, Uint32, Uint32);
typedef _RangeOpDart = int Function(int, int, int, int, int, int);

typedef _UnmergeNative = Int32 Function(Uint64, Uint32, Uint32, Uint32);
typedef _UnmergeDart = int Function(int, int, int, int);

typedef _MergesNative = Int32 Function(Uint64, Uint32, Pointer<Uint32>, Uint32);
typedef _MergesDart = int Function(int, int, Pointer<Uint32>, int);

typedef _SizesNative = Int32 Function(
    Uint64, Uint32, Pointer<Uint32>, Pointer<Double>, Uint32);
typedef _SizesDart = int Function(
    int, int, Pointer<Uint32>, Pointer<Double>, int);

typedef _RowHeightNative = Int32 Function(Uint64, Uint32, Uint32, Double);
typedef _RowHeightDart = int Function(int, int, int, double);

// The reserved second argument keeps the shape uniform with the rest of the
// sheet ABI, where every call carries a sheet index.
typedef _UndoNative = Int32 Function(Uint64, Uint32);
typedef _UndoDart = int Function(int, int);

typedef _RestructureNative = Int32 Function(Uint64, Uint32, Int32, Uint32, Int32);
typedef _RestructureDart = int Function(int, int, int, int, int);

typedef _ColWidthNative = Int32 Function(Uint64, Uint32, Uint32, Double);
typedef _ColWidthDart = int Function(int, int, int, double);

typedef _CreateNative = Int32 Function(Pointer<Utf8>, Pointer<Utf8>);
typedef _CreateDart = int Function(Pointer<Utf8>, Pointer<Utf8>);

typedef _DocCloseNative = Int32 Function(Uint64);
typedef _DocCloseDart = int Function(int);

// --- Word editing -----------------------------------------------------------
//
// These mirror `core/ffi/src/word.rs`. The blob layouts are documented there
// and decoded by `_WordWire` below; the two must change together.

typedef _SetRunsNative = Int32 Function(Uint64, Uint32, Pointer<Uint8>, Size);
typedef _SetRunsDart = int Function(int, int, Pointer<Uint8>, int);

typedef _FormatRangeNative = Int32 Function(Uint64, Uint32, Uint32, Uint32,
    Uint32, Uint32, Uint32, Uint32, Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>);
typedef _FormatRangeDart = int Function(int, int, int, int, int, int, int, int,
    Pointer<Utf8>, Pointer<Utf8>, Pointer<Utf8>);

typedef _ParaFormatNative = Int32 Function(Uint64, Uint32, Uint32, Uint32,
    Uint32, Int32, Int32, Int32, Int32, Int32, Int32, Pointer<Utf8>);
typedef _ParaFormatDart = int Function(int, int, int, int, int, int, int, int,
    int, int, int, Pointer<Utf8>);

typedef _InsertParaNative = Int32 Function(
    Uint64, Uint32, Pointer<Utf8>, Pointer<Utf8>);
typedef _InsertParaDart = int Function(int, int, Pointer<Utf8>, Pointer<Utf8>);

typedef _BlockOpNative = Int32 Function(Uint64, Uint32);
typedef _BlockOpDart = int Function(int, int);

typedef _InsertImageNative = Int32 Function(
    Uint64, Uint32, Pointer<Uint8>, Size, Pointer<Utf8>, Int64, Int64);
typedef _InsertImageDart = int Function(
    int, int, Pointer<Uint8>, int, Pointer<Utf8>, int, int);

typedef _BlockBlobNative = Int32 Function(
    Uint64, Uint32, Pointer<Pointer<Uint8>>, Pointer<Size>);
typedef _BlockBlobDart = int Function(
    int, int, Pointer<Pointer<Uint8>>, Pointer<Size>);

typedef _SetPageNative = Int32 Function(
    Uint64, Int32, Int32, Int32, Int32, Int32, Int32, Int32);
typedef _SetPageDart = int Function(int, int, int, int, int, int, int, int);

typedef _ReplaceAllNative = Int32 Function(
    Uint64, Pointer<Utf8>, Pointer<Utf8>, Int32);
typedef _ReplaceAllDart = int Function(int, Pointer<Utf8>, Pointer<Utf8>, int);

typedef _HandleOpNative = Int32 Function(Uint64);
typedef _HandleOpDart = int Function(int);

/// Little-endian reader for the packed buffers the core returns.
///
/// The framing is deliberately trivial — `u32` counts and lengths, UTF-8
/// bytes — so that both sides can be read at a glance and cannot drift.
class _Blob {
  _Blob(this._b) : _view = ByteData.sublistView(_b);

  final Uint8List _b;
  final ByteData _view;
  int _at = 0;

  int u32() {
    final v = _view.getUint32(_at, Endian.little);
    _at += 4;
    return v;
  }

  int i32() {
    final v = _view.getInt32(_at, Endian.little);
    _at += 4;
    return v;
  }

  int u64() {
    final v = _view.getUint64(_at, Endian.little);
    _at += 8;
    return v;
  }

  String str() {
    final n = u32();
    final s = utf8.decode(_b.sublist(_at, _at + n), allowMalformed: true);
    _at += n;
    return s;
  }
}

/// Handle to the Rust document core.
class OneDocCore {
  // `lib` is not retained: the looked-up function pointers stay valid for the
  // process lifetime, and holding the handle would only invite someone to
  // resolve symbols outside this file (§16.1 rule 5).
  OneDocCore._(DynamicLibrary lib)
      : _abiVersion = lib
            .lookupFunction<_AbiVersionNative, _AbiVersionDart>('onedoc_abi_version'),
        _sniff = lib.lookupFunction<_SniffNative, _SniffDart>('onedoc_sniff'),
        _selfTest =
            lib.lookupFunction<_SelfTestNative, _SelfTestDart>('onedoc_self_test'),
        _pdfOpen = lib.lookupFunction<_PdfOpenNative, _PdfOpenDart>('onedoc_pdf_open'),
        _pdfPageCount = lib.lookupFunction<_PdfPageCountNative, _PdfPageCountDart>(
            'onedoc_pdf_page_count'),
        _pdfPageSize = lib.lookupFunction<_PdfPageSizeNative, _PdfPageSizeDart>(
            'onedoc_pdf_page_size'),
        _pdfRender =
            lib.lookupFunction<_PdfRenderNative, _PdfRenderDart>('onedoc_pdf_render'),
        _pdfText =
            lib.lookupFunction<_PdfTextNative, _PdfTextDart>('onedoc_pdf_page_text'),
        _pdfClose =
            lib.lookupFunction<_PdfCloseNative, _PdfCloseDart>('onedoc_pdf_close'),
        _bufferFree = lib
            .lookupFunction<_BufferFreeNative, _BufferFreeDart>('onedoc_buffer_free'),
        _textRead = lib.lookupFunction<_BlobNative, _BlobDart>('onedoc_text_read'),
        _csvRead = lib.lookupFunction<_BlobNative, _BlobDart>('onedoc_csv_read'),
        _pdfMerge = lib.lookupFunction<_MergeNative, _MergeDart>('onedoc_pdf_merge'),
        _pdfExtract =
            lib.lookupFunction<_PagesOpNative, _PagesOpDart>('onedoc_pdf_extract'),
        _pdfDelete =
            lib.lookupFunction<_PagesOpNative, _PagesOpDart>('onedoc_pdf_delete'),
        _pdfRotate =
            lib.lookupFunction<_RotateNative, _RotateDart>('onedoc_pdf_rotate'),
        _pdfSplit = lib.lookupFunction<_SplitNative, _SplitDart>('onedoc_pdf_split'),
        _scanEnhance =
            lib.lookupFunction<_EnhanceNative, _EnhanceDart>('onedoc_scan_enhance'),
        _scanSharpness = lib
            .lookupFunction<_SharpnessNative, _SharpnessDart>('onedoc_scan_sharpness'),
        _scanToPdf =
            lib.lookupFunction<_ScanPdfNative, _ScanPdfDart>('onedoc_scan_to_pdf'),
        _textWrite =
            lib.lookupFunction<_TextWriteNative, _TextWriteDart>('onedoc_text_write'),
        _docxOpen = lib.lookupFunction<_DocOpenNative, _DocOpenDart>('onedoc_docx_open'),
        _docxBlocks =
            lib.lookupFunction<_DocBlobNative, _DocBlobDart>('onedoc_docx_blocks'),
        _docxSetBlock = lib
            .lookupFunction<_SetBlockNative, _SetBlockDart>('onedoc_docx_set_block'),
        _docxStatus =
            lib.lookupFunction<_DocBlobNative, _DocBlobDart>('onedoc_docx_status'),
        _docxStyles =
            lib.lookupFunction<_DocBlobNative, _DocBlobDart>('onedoc_docx_styles'),
        _docxSetRuns =
            lib.lookupFunction<_SetRunsNative, _SetRunsDart>('onedoc_docx_set_runs'),
        _docxFormatRange = lib.lookupFunction<_FormatRangeNative, _FormatRangeDart>(
            'onedoc_docx_format_range'),
        _docxSetParaFormat = lib.lookupFunction<_ParaFormatNative, _ParaFormatDart>(
            'onedoc_docx_set_para_format'),
        _docxInsertParagraph = lib.lookupFunction<_InsertParaNative, _InsertParaDart>(
            'onedoc_docx_insert_paragraph'),
        _docxDeleteBlock = lib
            .lookupFunction<_BlockOpNative, _BlockOpDart>('onedoc_docx_delete_block'),
        _docxInsertImage = lib.lookupFunction<_InsertImageNative, _InsertImageDart>(
            'onedoc_docx_insert_image'),
        _docxImage =
            lib.lookupFunction<_BlockBlobNative, _BlockBlobDart>('onedoc_docx_image'),
        _docxSetPage =
            lib.lookupFunction<_SetPageNative, _SetPageDart>('onedoc_docx_set_page'),
        _docxReplaceAll = lib.lookupFunction<_ReplaceAllNative, _ReplaceAllDart>(
            'onedoc_docx_replace_all'),
        _docxUndo =
            lib.lookupFunction<_HandleOpNative, _HandleOpDart>('onedoc_docx_undo'),
        _docxRedo =
            lib.lookupFunction<_HandleOpNative, _HandleOpDart>('onedoc_docx_redo'),
        _docxWarning =
            lib.lookupFunction<_DocBlobNative, _DocBlobDart>('onedoc_docx_warning'),
        _docxSave = lib.lookupFunction<_DocSaveNative, _DocSaveDart>('onedoc_docx_save'),
        _docxClose =
            lib.lookupFunction<_DocCloseNative, _DocCloseDart>('onedoc_docx_close'),
        _xlsxOpen = lib.lookupFunction<_DocOpenNative, _DocOpenDart>('onedoc_xlsx_open'),
        _xlsxRead =
            lib.lookupFunction<_XlsxReadNative, _XlsxReadDart>('onedoc_xlsx_read'),
        _xlsxSetCell =
            lib.lookupFunction<_SetCellNative, _SetCellDart>('onedoc_xlsx_set_cell'),
        _xlsxWarning =
            lib.lookupFunction<_DocBlobNative, _DocBlobDart>('onedoc_xlsx_warning'),
        _xlsxSave = lib.lookupFunction<_DocSaveNative, _DocSaveDart>('onedoc_xlsx_save'),
        _xlsxClose =
            lib.lookupFunction<_DocCloseNative, _DocCloseDart>('onedoc_xlsx_close'),
        _xlsxCreate =
            lib.lookupFunction<_CreateNative, _CreateDart>('onedoc_xlsx_create'),
        _docxCreate =
            lib.lookupFunction<_CreateNative, _CreateDart>('onedoc_docx_create'),
        _xlsxSetStyle = lib
            .lookupFunction<_SetStyleNative, _SetStyleDart>('onedoc_xlsx_set_style'),
        _xlsxGetStyle = lib
            .lookupFunction<_GetStyleNative, _GetStyleDart>('onedoc_xlsx_get_style'),
        _xlsxAutofill = lib
            .lookupFunction<_AutofillNative, _AutofillDart>('onedoc_xlsx_autofill'),
        _xlsxSort = lib.lookupFunction<_SortNative, _SortDart>('onedoc_xlsx_sort'),
        _xlsxMerge =
            lib.lookupFunction<_RangeOpNative, _RangeOpDart>('onedoc_xlsx_merge'),
        _xlsxUnmerge =
            lib.lookupFunction<_UnmergeNative, _UnmergeDart>('onedoc_xlsx_unmerge'),
        _xlsxMerges =
            lib.lookupFunction<_MergesNative, _MergesDart>('onedoc_xlsx_merges'),
        _xlsxColWidths =
            lib.lookupFunction<_SizesNative, _SizesDart>('onedoc_xlsx_col_widths'),
        _xlsxRowHeights = lib
            .lookupFunction<_SizesNative, _SizesDart>('onedoc_xlsx_row_heights'),
        _xlsxSetRowHeight = lib.lookupFunction<_RowHeightNative, _RowHeightDart>(
            'onedoc_xlsx_set_row_height'),
        _xlsxUndo = lib.lookupFunction<_UndoNative, _UndoDart>('onedoc_xlsx_undo'),
        _xlsxRedo = lib.lookupFunction<_UndoNative, _UndoDart>('onedoc_xlsx_redo'),
        _xlsxUndoState = lib
            .lookupFunction<_UndoNative, _UndoDart>('onedoc_xlsx_undo_state'),
        _xlsxRestructure =
            lib.lookupFunction<_RestructureNative, _RestructureDart>(
                'onedoc_xlsx_restructure'),
        _xlsxClear =
            lib.lookupFunction<_RangeOpNative, _RangeOpDart>('onedoc_xlsx_clear'),
        _xlsxColWidth = lib
            .lookupFunction<_ColWidthNative, _ColWidthDart>('onedoc_xlsx_set_col_width');

  final _AbiVersionDart _abiVersion;
  final _SniffDart _sniff;
  final _SelfTestDart _selfTest;
  final _PdfOpenDart _pdfOpen;
  final _PdfPageCountDart _pdfPageCount;
  final _PdfPageSizeDart _pdfPageSize;
  final _PdfRenderDart _pdfRender;
  final _PdfTextDart _pdfText;
  final _PdfCloseDart _pdfClose;
  final _BufferFreeDart _bufferFree;
  final _BlobDart _textRead;
  final _BlobDart _csvRead;
  final _MergeDart _pdfMerge;
  final _PagesOpDart _pdfExtract;
  final _PagesOpDart _pdfDelete;
  final _RotateDart _pdfRotate;
  final _SplitDart _pdfSplit;
  final _EnhanceDart _scanEnhance;
  final _SharpnessDart _scanSharpness;
  final _ScanPdfDart _scanToPdf;
  final _TextWriteDart _textWrite;
  final _DocOpenDart _docxOpen;
  final _DocBlobDart _docxBlocks;
  final _SetBlockDart _docxSetBlock;
  final _DocBlobDart _docxStatus;
  final _DocBlobDart _docxStyles;
  final _SetRunsDart _docxSetRuns;
  final _FormatRangeDart _docxFormatRange;
  final _ParaFormatDart _docxSetParaFormat;
  final _InsertParaDart _docxInsertParagraph;
  final _BlockOpDart _docxDeleteBlock;
  final _InsertImageDart _docxInsertImage;
  final _BlockBlobDart _docxImage;
  final _SetPageDart _docxSetPage;
  final _ReplaceAllDart _docxReplaceAll;
  final _HandleOpDart _docxUndo;
  final _HandleOpDart _docxRedo;
  final _DocBlobDart _docxWarning;
  final _DocSaveDart _docxSave;
  final _DocCloseDart _docxClose;
  final _DocOpenDart _xlsxOpen;
  final _XlsxReadDart _xlsxRead;
  final _SetCellDart _xlsxSetCell;
  final _DocBlobDart _xlsxWarning;
  final _DocSaveDart _xlsxSave;
  final _DocCloseDart _xlsxClose;
  final _CreateDart _xlsxCreate;
  final _CreateDart _docxCreate;
  final _SetStyleDart _xlsxSetStyle;
  final _GetStyleDart _xlsxGetStyle;
  final _AutofillDart _xlsxAutofill;
  final _SortDart _xlsxSort;
  final _RangeOpDart _xlsxMerge;
  final _UnmergeDart _xlsxUnmerge;
  final _MergesDart _xlsxMerges;
  final _SizesDart _xlsxColWidths;
  final _SizesDart _xlsxRowHeights;
  final _RowHeightDart _xlsxSetRowHeight;
  final _UndoDart _xlsxUndo;
  final _UndoDart _xlsxRedo;
  final _UndoDart _xlsxUndoState;
  final _RestructureDart _xlsxRestructure;
  final _RangeOpDart _xlsxClear;
  final _ColWidthDart _xlsxColWidth;

  static OneDocCore? _instance;
  static OneDocCore? get instanceOrNull => _instance;

  /// Where the platform expects the compiled core to live.
  static OneDocCore open() {
    if (_instance != null) return _instance!;

    final DynamicLibrary lib;
    try {
      if (Platform.isAndroid) {
        lib = DynamicLibrary.open('libonedoc_core.so');
      } else if (Platform.isIOS || Platform.isMacOS) {
        lib = DynamicLibrary.process();
      } else if (Platform.isWindows) {
        lib = DynamicLibrary.open('onedoc_core.dll');
      } else {
        lib = DynamicLibrary.open('libonedoc_core.so');
      }
    } on Object catch (e) {
      throw CoreUnavailable(
        'could not load the native library. Build it with '
        '`cargo build --release -p ffi` and place it beside the executable. ($e)',
      );
    }

    final OneDocCore core;
    try {
      core = OneDocCore._(lib);
    } on Object catch (e) {
      throw CoreUnavailable('the library loaded but is missing symbols: $e');
    }

    final version = core.abiVersion();
    if (version.$1 != kExpectedAbiMajor) {
      throw CoreUnavailable(
        'ABI major ${version.$1} but this client requires $kExpectedAbiMajor',
      );
    }
    if (core.selfTest() != CoreStatus.ok) {
      throw CoreUnavailable('core self-test failed');
    }

    _instance = core;
    return core;
  }

  /// (major, minor)
  (int, int) abiVersion() {
    final major = calloc<Uint32>();
    final minor = calloc<Uint32>();
    try {
      _abiVersion(major, minor);
      return (major.value, minor.value);
    } finally {
      calloc.free(major);
      calloc.free(minor);
    }
  }

  CoreStatus selfTest() => CoreStatus.fromCode(_selfTest());

  /// Detect the format of [bytes]. Content always wins over [filename] (§12.1).
  SniffResult sniff(List<int> bytes, {String? filename}) {
    final take =
        bytes.length < kSniffWindowBytes ? bytes.length : kSniffWindowBytes;

    final buf = calloc<Uint8>(take == 0 ? 1 : take);
    final out = calloc<SniffOutNative>();
    final namePtr = (filename == null || filename.isEmpty)
        ? nullptr
        : filename.toNativeUtf8(allocator: calloc);

    try {
      if (take > 0) {
        buf.asTypedList(take).setAll(0, Uint8List.fromList(bytes.sublist(0, take)));
      }
      final status = CoreStatus.fromCode(_sniff(buf, take, namePtr.cast(), out));
      if (status != CoreStatus.ok) {
        throw CoreUnavailable('sniff failed with $status');
      }
      return SniffResult(
        format: DocFormat.fromCode(out.ref.format),
        confidence: SniffConfidence.values[out.ref.confidence.clamp(0, 2)],
        supportedInV1: out.ref.supportedV1 == 1,
        kind: DocKind.fromCode(out.ref.kind),
      );
    } finally {
      calloc.free(buf);
      calloc.free(out);
      if (namePtr != nullptr) calloc.free(namePtr);
    }
  }

  // --- text and CSV -------------------------------------------------------

  Uint8List _callBlob(_BlobDart fn, String path, int limit) {
    final p = path.toNativeUtf8(allocator: calloc);
    final ptr = calloc<Pointer<Uint8>>();
    final len = calloc<Size>();
    try {
      final status = fn(p, limit, ptr, len);
      if (status != CoreStatus.ok.code) throw OpError.fromCode(status);
      final bytes = Uint8List.fromList(ptr.value.asTypedList(len.value));
      _bufferFree(ptr.value, len.value);
      return bytes;
    } finally {
      calloc.free(p);
      calloc.free(ptr);
      calloc.free(len);
    }
  }

  /// Read a text file's head, with encoding detection.
  TextDocument readText(String path, {int limit = 0}) {
    final b = _Blob(_callBlob(_textRead, path, limit));
    final text = b.str();
    final encoding = b.str();
    final flags = b.u32();
    final ending = b.u32();
    final total = b.u64();
    return TextDocument(
      text: text,
      encoding: encoding,
      hadBom: flags & 1 != 0,
      truncated: flags & 2 != 0,
      lineEnding: SourceLineEnding.values[ending.clamp(0, 3)],
      totalBytes: total,
    );
  }

  /// Read and parse a CSV/TSV file.
  CsvDocument readCsv(String path, {int limit = 0}) {
    final b = _Blob(_callBlob(_csvRead, path, limit));
    final delim = String.fromCharCode(b.u32());
    final flags = b.u32();
    final columns = b.u32();
    final rowCount = b.u32();
    final rows = <List<String>>[];
    for (var i = 0; i < rowCount; i++) {
      final n = b.u32();
      rows.add(List<String>.generate(n, (_) => b.str()));
    }
    return CsvDocument(
      rows: rows,
      columns: columns,
      delimiter: delim,
      ragged: flags & 1 != 0,
      truncated: flags & 2 != 0,
    );
  }

  // --- page operations ----------------------------------------------------

  Pointer<Uint8> _nulList(List<String> items, Allocator a) {
    final bytes = utf8.encode(items.join(_nul));
    final p = a<Uint8>(bytes.isEmpty ? 1 : bytes.length);
    if (bytes.isNotEmpty) p.asTypedList(bytes.length).setAll(0, bytes);
    return p;
  }

  int _nulListLen(List<String> items) => utf8.encode(items.join(_nul)).length;

  int mergePdfs(List<String> inputs, String out) {
    final list = _nulList(inputs, calloc);
    final o = out.toNativeUtf8(allocator: calloc);
    try {
      final r = _pdfMerge(list, _nulListLen(inputs), o);
      if (r < 0) throw OpError.fromCode(r);
      return r;
    } finally {
      calloc.free(list);
      calloc.free(o);
    }
  }

  int _pagesOp(_PagesOpDart fn, String input, List<int> pages, String out) {
    final strs = pages.map((p) => '$p').toList();
    final i = input.toNativeUtf8(allocator: calloc);
    final list = _nulList(strs, calloc);
    final o = out.toNativeUtf8(allocator: calloc);
    try {
      final r = fn(i, list, _nulListLen(strs), o);
      if (r < 0) throw OpError.fromCode(r);
      return r;
    } finally {
      calloc.free(i);
      calloc.free(list);
      calloc.free(o);
    }
  }

  int extractPages(String input, List<int> pages, String out) =>
      _pagesOp(_pdfExtract, input, pages, out);

  int deletePages(String input, List<int> pages, String out) =>
      _pagesOp(_pdfDelete, input, pages, out);

  /// [pages] empty rotates every page. [quarters] is 90-degree steps clockwise.
  int rotatePages(String input, List<int> pages, int quarters, String out) {
    final strs = pages.map((p) => '$p').toList();
    final i = input.toNativeUtf8(allocator: calloc);
    final list = _nulList(strs, calloc);
    final o = out.toNativeUtf8(allocator: calloc);
    try {
      final r = _pdfRotate(i, list, _nulListLen(strs), quarters, o);
      if (r < 0) throw OpError.fromCode(r);
      return r;
    } finally {
      calloc.free(i);
      calloc.free(list);
      calloc.free(o);
    }
  }

  int splitPdf(String input, String outDir, String stem) {
    final i = input.toNativeUtf8(allocator: calloc);
    final d = outDir.toNativeUtf8(allocator: calloc);
    final s = stem.toNativeUtf8(allocator: calloc);
    try {
      final r = _pdfSplit(i, d, s);
      if (r < 0) throw OpError.fromCode(r);
      return r;
    } finally {
      calloc.free(i);
      calloc.free(d);
      calloc.free(s);
    }
  }

  // --- scanner ------------------------------------------------------------

  Uint8List enhanceImage(Uint8List rgba, int width, int height, EnhanceMode mode) {
    final src = calloc<Uint8>(rgba.length);
    final ptr = calloc<Pointer<Uint8>>();
    final len = calloc<Size>();
    try {
      src.asTypedList(rgba.length).setAll(0, rgba);
      final status = _scanEnhance(src, width, height, mode.code, ptr, len);
      if (status != CoreStatus.ok.code) throw OpError.fromCode(status);
      final out = Uint8List.fromList(ptr.value.asTypedList(len.value));
      _bufferFree(ptr.value, len.value);
      return out;
    } finally {
      calloc.free(src);
      calloc.free(ptr);
      calloc.free(len);
    }
  }

  double imageSharpness(Uint8List rgba, int width, int height) {
    final src = calloc<Uint8>(rgba.length);
    try {
      src.asTypedList(rgba.length).setAll(0, rgba);
      return _scanSharpness(src, width, height);
    } finally {
      calloc.free(src);
    }
  }

  /// Write scanned pages to a PDF. One boundary crossing for the whole batch.
  int scanToPdf(List<ScanPage> pages, double dpi, String out) {
    final total = pages.fold<int>(0, (n, p) => n + p.processed.length);
    final pix = calloc<Uint8>(total == 0 ? 1 : total);
    final dims = calloc<Uint32>(pages.length * 2);
    final o = out.toNativeUtf8(allocator: calloc);
    try {
      var offset = 0;
      final view = pix.asTypedList(total);
      for (var i = 0; i < pages.length; i++) {
        final p = pages[i];
        view.setAll(offset, p.processed);
        offset += p.processed.length;
        dims[i * 2] = p.width;
        dims[i * 2 + 1] = p.height;
      }
      final r = _scanToPdf(pix, total, dims, pages.length, dpi, o);
      if (r < 0) throw OpError.fromCode(r);
      return r;
    } finally {
      calloc.free(pix);
      calloc.free(dims);
      calloc.free(o);
    }
  }

  // --- text saving --------------------------------------------------------

  /// Write text, preserving the encoding and line endings it was read with.
  ///
  /// Throws [DocOpError] when the original encoding cannot represent a
  /// character the user typed — better than silently substituting '?'.
  void writeText(
    String path,
    String text, {
    String encoding = 'UTF-8',
    SourceLineEnding lineEnding = SourceLineEnding.lf,
    bool bom = false,
  }) {
    final p = path.toNativeUtf8(allocator: calloc);
    final t = text.toNativeUtf8(allocator: calloc);
    final e = encoding.toNativeUtf8(allocator: calloc);
    try {
      final r = _textWrite(p, t, e, lineEnding.index, bom ? 1 : 0);
      if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    } finally {
      calloc.free(p);
      calloc.free(t);
      calloc.free(e);
    }
  }

  // --- shared helpers for the document handles ----------------------------

  int _openHandle(_DocOpenDart fn, String path) {
    final p = path.toNativeUtf8(allocator: calloc);
    final out = calloc<Uint64>();
    try {
      final r = fn(p, out);
      if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
      return out.value;
    } finally {
      calloc.free(p);
      calloc.free(out);
    }
  }

  Uint8List _handleBlob(int Function(Pointer<Pointer<Uint8>>, Pointer<Size>) call) {
    final ptr = calloc<Pointer<Uint8>>();
    final len = calloc<Size>();
    try {
      final r = call(ptr, len);
      if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
      if (len.value == 0) return Uint8List(0);
      final bytes = Uint8List.fromList(ptr.value.asTypedList(len.value));
      _bufferFree(ptr.value, len.value);
      return bytes;
    } finally {
      calloc.free(ptr);
      calloc.free(len);
    }
  }

  /// Create a new, empty workbook at [path].
  void createWorkbook(String path, {String sheetName = 'Sheet1'}) =>
      _create(_xlsxCreate, path, sheetName);

  /// Create a new, empty Word document at [path].
  void createDocument(String path, {String firstParagraph = ''}) =>
      _create(_docxCreate, path, firstParagraph);

  void _create(_CreateDart fn, String path, String extra) {
    final p = path.toNativeUtf8(allocator: calloc);
    final e = extra.toNativeUtf8(allocator: calloc);
    try {
      final r = fn(p, e);
      if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    } finally {
      calloc.free(p);
      calloc.free(e);
    }
  }

  void _saveHandle(_DocSaveDart fn, int handle, String out) {
    final o = out.toNativeUtf8(allocator: calloc);
    try {
      final r = fn(handle, o);
      if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    } finally {
      calloc.free(o);
    }
  }
}


/// A Word document open for reading and editing.
///
/// Every mutator re-reads the block list from the core rather than patching
/// the Dart copy. That is one boundary crossing per edit, not per keystroke,
/// and it means the UI can never drift from what the core will actually write:
/// the core owns the document, this class is a view of it.
class WordDoc {
  WordDoc._(this._core, this._handle, this.blocks, this.status, this.styles);

  final OneDocCore _core;
  final int _handle;

  /// The current blocks. Replaced wholesale by [refresh].
  List<WordBlock> blocks;

  /// Page setup, counts and undo state, refreshed alongside [blocks].
  WordStatus status;

  /// The document's own style definitions. Read once: this editor never
  /// rewrites `styles.xml`, so they cannot change while it is open.
  final WordStyles styles;

  bool _closed = false;

  static WordDoc open(OneDocCore core, String path) {
    final handle = core._openHandle(core._docxOpen, path);
    return WordDoc._(
      core,
      handle,
      _readBlocks(core, handle),
      _readStatus(core, handle),
      _readStyles(core, handle),
    );
  }

  static WordStyles _readStyles(OneDocCore core, int handle) {
    final bytes = core._handleBlob((p, l) => core._docxStyles(handle, p, l));
    if (bytes.isEmpty) return const WordStyles();
    final b = _Blob(bytes);

    ({WordRunFormat run, WordParaFormat para}) formats() {
      final runFlags = b.u32();
      final size = b.u32();
      final align = b.u32();
      final indentLeft = b.i32();
      final indentFirst = b.i32();
      final spaceBefore = b.i32();
      final spaceAfter = b.i32();
      final lineSpacing = b.i32();
      return (
        run: WordRunFormat(
          bold: runFlags & 1 != 0,
          italic: runFlags & 2 != 0,
          underline: runFlags & 4 != 0,
          strike: runFlags & 8 != 0,
          sizeHalfPoints: size,
        ),
        para: WordParaFormat(
          align: WordAlign.values[align.clamp(0, 4)],
          indentLeft: indentLeft,
          indentFirstLine: indentFirst,
          spaceBefore: spaceBefore,
          spaceAfter: spaceAfter,
          lineSpacing: lineSpacing,
        ),
      );
    }

    final count = b.u32();
    final styles = List<WordStyleDef>.generate(count, (_) {
      final flags = b.u32();
      final headingLevel = b.u32();
      final f = formats();
      final id = b.str();
      final name = b.str();
      final font = b.str();
      final color = b.str();
      return WordStyleDef(
        id: id,
        name: name,
        headingLevel: headingLevel,
        quick: flags & 1 != 0,
        isDefault: flags & 2 != 0,
        run: f.run.copyWith(font: font, color: color),
        para: f.para,
      );
    });

    final defaults = formats();
    final defaultStyleId = b.str();
    final defaultFont = b.str();
    final defaultColour = b.str();

    return WordStyles(
      styles: styles,
      defaultRun: defaults.run.copyWith(font: defaultFont, color: defaultColour),
      defaultPara: defaults.para,
      defaultStyleId: defaultStyleId,
    );
  }

  /// Re-read everything from the core. Called after every mutation.
  void refresh() {
    _assertOpen();
    blocks = _readBlocks(_core, _handle);
    status = _readStatus(_core, _handle);
  }

  static List<WordBlock> _readBlocks(OneDocCore core, int handle) {
    final bytes = core._handleBlob((p, l) => core._docxBlocks(handle, p, l));
    if (bytes.isEmpty) return [];
    final b = _Blob(bytes);
    final count = b.u32();

    return List<WordBlock>.generate(count, (_) {
      final kind = b.u32();
      final level = b.u32();
      final flags = b.u32();
      final align = b.u32();
      final indentLeft = b.i32();
      final indentRight = b.i32();
      final indentFirst = b.i32();
      final spaceBefore = b.i32();
      final spaceAfter = b.i32();
      final lineSpacing = b.i32();
      final list = b.u32();
      final listLevel = b.u32();
      final tableDepth = b.u32();
      final styleId = b.str();
      final imageWidth = b.i32();
      final imageHeight = b.i32();

      final runCount = b.u32();
      final runs = List<WordRun>.generate(runCount, (_) {
        final runFlags = b.u32();
        final vert = b.u32();
        final size = b.u32();
        final src = b.i32();
        final font = b.str();
        final color = b.str();
        final highlight = b.str();
        final text = b.str();
        return WordRun(
          text: text,
          src: src,
          format: WordRunFormat(
            bold: runFlags & 1 != 0,
            italic: runFlags & 2 != 0,
            underline: runFlags & 4 != 0,
            strike: runFlags & 8 != 0,
            vert: WordVertAlign.values[vert.clamp(0, 2)],
            font: font,
            sizeHalfPoints: size,
            color: color,
            highlight: highlight,
          ),
        );
      });

      return WordBlock(
        kind: WordBlockKind.values[kind.clamp(0, WordBlockKind.values.length - 1)],
        headingLevel: level,
        text: runs.map((r) => r.text).join(),
        runs: runs,
        complex: flags & 1 != 0,
        tableDepth: tableDepth,
        imageWidthEmu: imageWidth,
        imageHeightEmu: imageHeight,
        format: WordParaFormat(
          styleId: styleId,
          align: WordAlign.values[align.clamp(0, 4)],
          indentLeft: indentLeft,
          indentRight: indentRight,
          indentFirstLine: indentFirst,
          spaceBefore: spaceBefore,
          spaceAfter: spaceAfter,
          lineSpacing: lineSpacing,
          list: WordListKind.values[list.clamp(0, 2)],
          listLevel: listLevel,
        ),
      );
    });
  }

  static WordStatus _readStatus(OneDocCore core, int handle) {
    final bytes = core._handleBlob((p, l) => core._docxStatus(handle, p, l));
    if (bytes.isEmpty) return const WordStatus();
    final b = _Blob(bytes);
    final page = WordPageSetup(
      width: b.i32(),
      height: b.i32(),
      marginLeft: b.i32(),
      marginRight: b.i32(),
      marginTop: b.i32(),
      marginBottom: b.i32(),
    );
    final flags = b.u32();
    return WordStatus(
      page: page.copyWith(landscape: flags & 1 != 0),
      words: b.u32(),
      characters: b.u32(),
      charactersNoSpaces: b.u32(),
      paragraphs: b.u32(),
      images: b.u32(),
      dirty: flags & 2 != 0,
      canUndo: flags & 4 != 0,
      canRedo: flags & 8 != 0,
      revision: b.u64(),
    );
  }

  void _assertOpen() {
    if (_closed) {
      throw DocOpError(DocOpStatus.badHandle.code, DocOpStatus.badHandle.message);
    }
  }

  void _check(int status) {
    if (status != CoreStatus.ok.code) throw DocOpError.fromCode(status);
  }

  /// Run a mutation and re-read the document.
  void _mutate(int Function() op) {
    _assertOpen();
    _check(op());
    refresh();
  }

  // --- content ------------------------------------------------------------

  /// Replace a block's text, keeping the formatting of its first run.
  void setBlockText(int index, String text) {
    final t = text.toNativeUtf8(allocator: calloc);
    try {
      _mutate(() => _core._docxSetBlock(_handle, index, t));
    } finally {
      calloc.free(t);
    }
  }

  /// Replace a block's content with formatted runs.
  ///
  /// Keep each run's [WordRun.src] when splitting one, or run properties the
  /// core does not model are dropped from the halves.
  void setBlockRuns(int index, List<WordRun> runs) {
    _assertOpen();
    final blob = _encodeRuns(runs);
    final buf = calloc<Uint8>(blob.isEmpty ? 1 : blob.length);
    try {
      if (blob.isNotEmpty) buf.asTypedList(blob.length).setAll(0, blob);
      _mutate(() => _core._docxSetRuns(_handle, index, buf, blob.length));
    } finally {
      calloc.free(buf);
    }
  }

  static Uint8List _encodeRuns(List<WordRun> runs) {
    final out = BytesBuilder();
    void u32(int v) {
      final b = ByteData(4)..setUint32(0, v & 0xFFFFFFFF, Endian.little);
      out.add(b.buffer.asUint8List());
    }

    void str(String s) {
      final bytes = utf8.encode(s);
      u32(bytes.length);
      out.add(bytes);
    }

    u32(runs.length);
    for (final r in runs) {
      final f = r.format;
      u32((f.bold ? 1 : 0) |
          (f.italic ? 2 : 0) |
          (f.underline ? 4 : 0) |
          (f.strike ? 8 : 0));
      u32(f.vert.index);
      u32(f.sizeHalfPoints);
      u32(r.src);
      str(f.font);
      str(f.color);
      str(f.highlight);
      str(r.text);
    }
    return out.toBytes();
  }

  /// Apply character formatting to the byte range `[start, end)` of a block's
  /// text. An empty range formats the whole paragraph.
  void formatRange(int block, int start, int end, WordFormatPatch patch) {
    _assertOpen();
    final font = (patch.font ?? '').toNativeUtf8(allocator: calloc);
    final color = (patch.color ?? '').toNativeUtf8(allocator: calloc);
    final highlight = (patch.highlight ?? '').toNativeUtf8(allocator: calloc);
    try {
      _mutate(() => _core._docxFormatRange(
            _handle,
            block,
            start,
            end,
            patch.mask,
            patch.flags,
            (patch.vert ?? WordVertAlign.baseline).index,
            patch.sizeHalfPoints ?? 0,
            font,
            color,
            highlight,
          ));
    } finally {
      calloc.free(font);
      calloc.free(color);
      calloc.free(highlight);
    }
  }

  /// Replace a block's paragraph formatting.
  void setParagraphFormat(int block, WordParaFormat fmt) {
    _assertOpen();
    final style = fmt.styleId.toNativeUtf8(allocator: calloc);
    try {
      _mutate(() => _core._docxSetParaFormat(
            _handle,
            block,
            fmt.align.index,
            fmt.list.index,
            fmt.listLevel,
            fmt.indentLeft,
            fmt.indentRight,
            fmt.indentFirstLine,
            fmt.spaceBefore,
            fmt.spaceAfter,
            fmt.lineSpacing,
            style,
          ));
    } finally {
      calloc.free(style);
    }
  }

  /// Insert a paragraph at [at]; `at == blocks.length` appends.
  void insertParagraph(int at, {String text = '', String styleId = ''}) {
    _assertOpen();
    final t = text.toNativeUtf8(allocator: calloc);
    final s = styleId.toNativeUtf8(allocator: calloc);
    try {
      _mutate(() => _core._docxInsertParagraph(_handle, at, t, s));
    } finally {
      calloc.free(t);
      calloc.free(s);
    }
  }

  /// Delete a block. The last remaining block is emptied rather than removed,
  /// because a document with no paragraph at all makes Word offer to repair it.
  void deleteBlock(int block) =>
      _mutate(() => _core._docxDeleteBlock(_handle, block));

  /// Insert a picture as its own paragraph.
  ///
  /// Pass zero for either dimension to have the core choose one.
  void insertImage(
    int at,
    Uint8List bytes,
    String extension, {
    int widthEmu = 0,
    int heightEmu = 0,
  }) {
    _assertOpen();
    if (bytes.isEmpty) {
      throw DocOpError(DocOpStatus.badArgument.code, 'That image is empty');
    }
    final buf = calloc<Uint8>(bytes.length);
    final ext = extension.toNativeUtf8(allocator: calloc);
    try {
      buf.asTypedList(bytes.length).setAll(0, bytes);
      _mutate(() => _core._docxInsertImage(
          _handle, at, buf, bytes.length, ext, widthEmu, heightEmu));
    } finally {
      calloc.free(buf);
      calloc.free(ext);
    }
  }

  /// The bytes of the picture in [block], or null when it has none.
  Uint8List? imageBytes(int block) {
    _assertOpen();
    try {
      return _core._handleBlob((p, l) => _core._docxImage(_handle, block, p, l));
    } on DocOpError {
      return null;
    }
  }

  /// Replace every occurrence, returning how many were changed.
  int replaceAll(String needle, String replacement, {bool matchCase = false}) {
    _assertOpen();
    if (needle.isEmpty) return 0;
    final n = needle.toNativeUtf8(allocator: calloc);
    final r = replacement.toNativeUtf8(allocator: calloc);
    try {
      final count = _core._docxReplaceAll(_handle, n, r, matchCase ? 1 : 0);
      if (count < 0) throw DocOpError.fromCode(count);
      refresh();
      return count;
    } finally {
      calloc.free(n);
      calloc.free(r);
    }
  }

  // --- layout -------------------------------------------------------------

  void setPageSetup(WordPageSetup page) => _mutate(() => _core._docxSetPage(
        _handle,
        page.width,
        page.height,
        page.marginLeft,
        page.marginRight,
        page.marginTop,
        page.marginBottom,
        page.landscape ? 1 : 0,
      ));

  // --- history ------------------------------------------------------------

  /// Undo the last edit. False when there was nothing to undo — not an error,
  /// so a toolbar button can call it without guarding first.
  bool undo() => _history(_core._docxUndo);

  bool redo() => _history(_core._docxRedo);

  bool _history(int Function(int) op) {
    _assertOpen();
    final status = op(_handle);
    if (status == CoreStatus.ok.code) {
      refresh();
      return true;
    }
    if (status == DocOpStatus.badArgument.code) return false;
    throw DocOpError.fromCode(status);
  }

  // --- saving -------------------------------------------------------------

  /// The formatting-loss warning, or null when there is none.
  String? warning() {
    _assertOpen();
    final bytes = _core._handleBlob((p, l) => _core._docxWarning(_handle, p, l));
    if (bytes.isEmpty) return null;
    return utf8.decode(bytes, allowMalformed: true);
  }

  void saveAs(String path) {
    _assertOpen();
    _core._saveHandle(_core._docxSave, _handle, path);
  }

  void close() {
    if (_closed) return;
    _closed = true;
    _core._docxClose(_handle);
  }
}

/// A workbook open for reading and cell editing.
class SheetDoc {
  SheetDoc._(this._core, this._handle, this.data);

  final OneDocCore _core;
  final int _handle;
  SheetData data;
  bool _closed = false;

  static SheetDoc open(OneDocCore core, String path) {
    final handle = core._openHandle(core._xlsxOpen, path);
    return SheetDoc._(core, handle, _read(core, handle, 0));
  }

  static SheetData _read(OneDocCore core, int handle, int sheetIndex) {
    final bytes = core._handleBlob((p, l) => core._xlsxRead(handle, sheetIndex, p, l));
    if (bytes.isEmpty) return const SheetData(sheets: [], cells: []);
    final b = _Blob(bytes);

    final sheetCount = b.u32();
    final sheets = List<SheetInfo>.generate(sheetCount, (_) {
      final name = b.str();
      final cellCount = b.u32();
      final rows = b.u32();
      final cols = b.u32();
      return SheetInfo(name: name, cellCount: cellCount, rows: rows, cols: cols);
    });

    final cellCount = b.u32();
    final cells = List<SheetCell>.generate(cellCount, (_) {
      final row = b.u32();
      final col = b.u32();
      final flags = b.u32();
      final text = b.str();
      final formula = b.str();
      return SheetCell(
        row: row,
        col: col,
        text: text,
        hasFormula: flags & 1 != 0,
        formula: formula,
        unevaluated: flags & 2 != 0,
      );
    });

    return SheetData(sheets: sheets, cells: cells);
  }

  void _assertOpen() {
    if (_closed) {
      throw DocOpError(DocOpStatus.badHandle.code, DocOpStatus.badHandle.message);
    }
  }

  /// Formatting of one cell.
  SheetStyle styleOf(int sheetIndex, int row, int col) {
    _assertOpen();
    final flags = calloc<Uint32>();
    final size = calloc<Double>();
    final fc = calloc<Int32>();
    final bc = calloc<Int32>();
    try {
      final r = _core._xlsxGetStyle(_handle, sheetIndex, row, col, flags, size, fc, bc);
      if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
      return SheetStyle.fromFlags(flags.value, size.value, fc.value, bc.value);
    } finally {
      calloc.free(flags);
      calloc.free(size);
      calloc.free(fc);
      calloc.free(bc);
    }
  }

  /// Apply formatting across a range.
  void setStyle(
    int sheetIndex,
    int top,
    int left,
    int bottom,
    int right,
    SheetStyle style,
  ) {
    _assertOpen();
    final r = _core._xlsxSetStyle(
      _handle,
      sheetIndex,
      top,
      left,
      bottom,
      right,
      style.toFlags(),
      style.fontSize ?? 0.0,
      style.fontColor ?? -1,
      style.fillColor ?? -1,
    );
    if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    data = _read(_core, _handle, sheetIndex);
  }

  /// Continue the pattern in a range — the fill handle.
  void autofill(
    int sheetIndex,
    int top,
    int left,
    int bottom,
    int right,
    int count,
    FillDirection direction,
  ) {
    _assertOpen();
    final r = _core._xlsxAutofill(
        _handle, sheetIndex, top, left, bottom, right, count, direction.index);
    if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    data = _read(_core, _handle, sheetIndex);
  }

  /// Sort rows in a range by one column, moving whole rows.
  void sort(
    int sheetIndex,
    int top,
    int left,
    int bottom,
    int right,
    int keyCol, {
    bool ascending = true,
    bool hasHeader = false,
  }) {
    _assertOpen();
    final r = _core._xlsxSort(_handle, sheetIndex, top, left, bottom, right,
        keyCol, ascending ? 1 : 0, hasHeader ? 1 : 0);
    if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    data = _read(_core, _handle, sheetIndex);
  }

  void mergeCells(int sheetIndex, int top, int left, int bottom, int right) {
    _assertOpen();
    final r = _core._xlsxMerge(_handle, sheetIndex, top, left, bottom, right);
    if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    data = _read(_core, _handle, sheetIndex);
  }

  /// Returns true when a merge was actually removed.
  bool unmerge(int sheetIndex, int row, int col) {
    _assertOpen();
    final r = _core._xlsxUnmerge(_handle, sheetIndex, row, col);
    data = _read(_core, _handle, sheetIndex);
    return r == 1;
  }

  /// Insert or delete whole rows or columns.
  ///
  /// `delta` is positive to insert that many at `at`, negative to delete.
  /// Formulas, merges and sizes all move with the grid; one call is one
  /// undo step.
  void restructure(int sheetIndex, SheetAxis axis, int at, int delta) {
    _assertOpen();
    final r = _core._xlsxRestructure(_handle, sheetIndex, axis.index, at, delta);
    if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    data = _read(_core, _handle, sheetIndex);
  }

  /// Step back one edit. False when there was nothing to undo.
  bool undo(int sheetIndex) {
    _assertOpen();
    final r = _core._xlsxUndo(_handle, 0);
    if (r < 0) throw DocOpError.fromCode(r);
    if (r == 1) data = _read(_core, _handle, sheetIndex);
    return r == 1;
  }

  /// Step forward again. False when there was nothing to redo.
  bool redo(int sheetIndex) {
    _assertOpen();
    final r = _core._xlsxRedo(_handle, 0);
    if (r < 0) throw DocOpError.fromCode(r);
    if (r == 1) data = _read(_core, _handle, sheetIndex);
    return r == 1;
  }

  /// `(canUndo, canRedo)`, for enabling the toolbar buttons.
  (bool, bool) undoState() {
    _assertOpen();
    final r = _core._xlsxUndoState(_handle, 0);
    if (r < 0) return (false, false);
    return (r & 1 != 0, r & 2 != 0);
  }

  /// Set a row height in points.
  void setRowHeight(int sheetIndex, int row, double height) {
    _assertOpen();
    final r = _core._xlsxSetRowHeight(_handle, sheetIndex, row, height);
    if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
  }

  /// Custom column widths, in Excel character units, keyed by column index.
  Map<int, double> colWidths(int sheetIndex) =>
      _sizes(sheetIndex, _core._xlsxColWidths);

  /// Custom row heights, in points, keyed by row index.
  Map<int, double> rowHeights(int sheetIndex) =>
      _sizes(sheetIndex, _core._xlsxRowHeights);

  /// Shared body of the two size readers: size the call, then fill.
  Map<int, double> _sizes(int sheetIndex, _SizesDart read) {
    _assertOpen();
    final n = read(_handle, sheetIndex, nullptr, nullptr, 0);
    if (n < 0) throw DocOpError.fromCode(n);
    if (n == 0) return const {};

    final index = calloc<Uint32>(n);
    final size = calloc<Double>(n);
    try {
      final got = read(_handle, sheetIndex, index, size, n);
      if (got < 0) throw DocOpError.fromCode(got);
      return {
        for (var i = 0; i < (got < n ? got : n); i++) index[i]: size[i],
      };
    } finally {
      calloc.free(index);
      calloc.free(size);
    }
  }

  /// Every merged range on a sheet.
  ///
  /// The core reports the true count even when the buffer was too small, so
  /// one retry at the reported size is always enough.
  List<SheetRange> merges(int sheetIndex) {
    _assertOpen();
    final n = _core._xlsxMerges(_handle, sheetIndex, nullptr, 0);
    if (n < 0) throw DocOpError.fromCode(n);
    if (n == 0) return const [];

    final buf = calloc<Uint32>(n * 4);
    try {
      final got = _core._xlsxMerges(_handle, sheetIndex, buf, n);
      if (got < 0) throw DocOpError.fromCode(got);
      final out = <SheetRange>[];
      for (var i = 0; i < (got < n ? got : n); i++) {
        out.add(SheetRange(buf[i * 4], buf[i * 4 + 1], buf[i * 4 + 2],
            buf[i * 4 + 3]));
      }
      return out;
    } finally {
      calloc.free(buf);
    }
  }

  /// Clear values across a range, leaving formatting intact.
  void clearRange(int sheetIndex, int top, int left, int bottom, int right) {
    _assertOpen();
    final r = _core._xlsxClear(_handle, sheetIndex, top, left, bottom, right);
    if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
    data = _read(_core, _handle, sheetIndex);
  }

  void setColWidth(int sheetIndex, int col, double width) {
    _assertOpen();
    _core._xlsxColWidth(_handle, sheetIndex, col, width);
  }

  /// Switch to another sheet, reloading its cells.
  void selectSheet(int index) {
    _assertOpen();
    data = _read(_core, _handle, index);
  }

  void setCell(int sheetIndex, int row, int col, String text) {
    _assertOpen();
    final t = text.toNativeUtf8(allocator: calloc);
    try {
      final r = _core._xlsxSetCell(_handle, sheetIndex, row, col, t);
      if (r != CoreStatus.ok.code) throw DocOpError.fromCode(r);
      data = _read(_core, _handle, sheetIndex);
    } finally {
      calloc.free(t);
    }
  }

  /// The formula-staleness warning, or null.
  String? warning() {
    _assertOpen();
    final bytes = _core._handleBlob((p, l) => _core._xlsxWarning(_handle, p, l));
    if (bytes.isEmpty) return null;
    return utf8.decode(bytes, allowMalformed: true);
  }

  void saveAs(String path) {
    _assertOpen();
    _core._saveHandle(_core._xlsxSave, _handle, path);
  }

  void close() {
    if (_closed) return;
    _closed = true;
    _core._xlsxClose(_handle);
  }
}

/// An open PDF document.
///
/// Wraps an opaque handle from the core. Rust never hands Dart a pointer, so a
/// stale handle produces a clean error instead of a wild dereference.
class PdfDoc {
  PdfDoc._(this._core, this._handle, this.pageCount);

  final OneDocCore _core;
  final int _handle;
  final int pageCount;
  bool _closed = false;

  static PdfDoc open(OneDocCore core, String path, {String? password}) {
    final pathC = path.toNativeUtf8(allocator: calloc);
    final passC = password == null ? nullptr : password.toNativeUtf8(allocator: calloc);
    final handleOut = calloc<Uint64>();
    try {
      final status = core._pdfOpen(pathC, passC.cast(), handleOut);
      if (status != CoreStatus.ok.code) throw PdfError.fromCode(status);

      final handle = handleOut.value;
      final count = core._pdfPageCount(handle);
      if (count < 0) {
        core._pdfClose(handle);
        throw PdfError.fromCode(count);
      }
      return PdfDoc._(core, handle, count);
    } finally {
      calloc.free(pathC);
      if (passC != nullptr) calloc.free(passC);
      calloc.free(handleOut);
    }
  }

  void _assertOpen() {
    if (_closed) throw PdfError(PdfStatus.badHandle.code, PdfStatus.badHandle.message);
  }

  ({double width, double height}) pageSize(int index) {
    _assertOpen();
    final w = calloc<Float>();
    final h = calloc<Float>();
    try {
      final status = _core._pdfPageSize(_handle, index, w, h);
      if (status != CoreStatus.ok.code) throw PdfError.fromCode(status);
      return (width: w.value, height: h.value);
    } finally {
      calloc.free(w);
      calloc.free(h);
    }
  }

  /// Render a page to RGBA at [targetWidth] pixels wide, preserving aspect.
  PdfPageImage renderPage(int index, int targetWidth) {
    _assertOpen();
    final w = calloc<Uint32>();
    final h = calloc<Uint32>();
    final ptr = calloc<Pointer<Uint8>>();
    final len = calloc<Size>();
    try {
      final status = _core._pdfRender(_handle, index, targetWidth, w, h, ptr, len);
      if (status != CoreStatus.ok.code) throw PdfError.fromCode(status);

      // Copy out of Rust-owned memory, then hand the buffer straight back.
      final bytes = Uint8List.fromList(ptr.value.asTypedList(len.value));
      _core._bufferFree(ptr.value, len.value);
      return PdfPageImage(width: w.value, height: h.value, pixels: bytes);
    } finally {
      calloc.free(w);
      calloc.free(h);
      calloc.free(ptr);
      calloc.free(len);
    }
  }

  /// Extract a page's text layer. Empty is normal — a scanned page has none
  /// until OCR runs (§12.4).
  String pageText(int index) {
    _assertOpen();
    final ptr = calloc<Pointer<Uint8>>();
    final len = calloc<Size>();
    try {
      final status = _core._pdfText(_handle, index, ptr, len);
      if (status != CoreStatus.ok.code) throw PdfError.fromCode(status);
      if (len.value == 0) return '';
      final bytes = Uint8List.fromList(ptr.value.asTypedList(len.value));
      _core._bufferFree(ptr.value, len.value);
      return utf8.decode(bytes, allowMalformed: true);
    } finally {
      calloc.free(ptr);
      calloc.free(len);
    }
  }

  void close() {
    if (_closed) return;
    _closed = true;
    _core._pdfClose(_handle);
  }
}

/// True when this platform can load the native core at all.
bool get platformSupportsCore => true;

/// Read only the sniff window from a file — never the whole document (§15.1).
/// Returns null when the path does not exist.
Future<({List<int> head, int size, String name})?> readFileHead(String path) async {
  final file = File(path);
  if (!file.existsSync()) return null;

  final size = await file.length();
  final handle = await file.open();
  try {
    final head = await handle.read(kSniffWindowBytes);
    return (head: head, size: size, name: file.uri.pathSegments.last);
  } finally {
    await handle.close();
  }
}
