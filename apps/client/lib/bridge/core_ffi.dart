// Dart bindings for the Rust core's C ABI.
//
// Plan reference: MASTER-PLAN.md §7, §16.1 rule 5.
//
// The integers below are a WIRE CONTRACT with `core/ffi/src/lib.rs`. They are
// pinned on both sides deliberately: reordering a Rust enum must not silently
// change what a deployed client understands. `core/ffi` has tests asserting
// these same numbers — if you change one side, the other must change too.

import 'dart:ffi';
import 'dart:io';
import 'package:ffi/ffi.dart';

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

// --- native signatures ------------------------------------------------------

typedef _AbiVersionNative = Int32 Function(Pointer<Uint32>, Pointer<Uint32>);
typedef _AbiVersionDart = int Function(Pointer<Uint32>, Pointer<Uint32>);

typedef _SniffNative = Int32 Function(
    Pointer<Uint8>, Size, Pointer<Utf8>, Pointer<SniffOutNative>);
typedef _SniffDart = int Function(
    Pointer<Uint8>, int, Pointer<Utf8>, Pointer<SniffOutNative>);

typedef _SelfTestNative = Int32 Function();
typedef _SelfTestDart = int Function();

/// Thrown when the core cannot be loaded or its ABI does not match.
class CoreUnavailable implements Exception {
  CoreUnavailable(this.reason);
  final String reason;
  @override
  String toString() => 'OneDoc core unavailable: $reason';
}

/// Handle to the Rust document core.
///
/// Load once at startup via [open]; a failure here is fatal to document
/// features but must not crash the app — the shell shows a diagnostic screen.
class OneDocCore {
  // `lib` is not retained: the looked-up function pointers stay valid for the
  // process lifetime, and holding the handle would only invite someone to
  // resolve symbols outside this file (§16.1 rule 5).
  OneDocCore._(DynamicLibrary lib)
      : _abiVersion =
            lib.lookupFunction<_AbiVersionNative, _AbiVersionDart>('onedoc_abi_version'),
        _sniff = lib.lookupFunction<_SniffNative, _SniffDart>('onedoc_sniff'),
        _selfTest =
            lib.lookupFunction<_SelfTestNative, _SelfTestDart>('onedoc_self_test');

  final _AbiVersionDart _abiVersion;
  final _SniffDart _sniff;
  final _SelfTestDart _selfTest;

  /// ABI major version this client was built against. A mismatch is refused
  /// rather than risked.
  static const int expectedAbiMajor = 1;

  static OneDocCore? _instance;

  /// The loaded core, or null when it could not be loaded.
  static OneDocCore? get instanceOrNull => _instance;

  /// Load the core for the current platform.
  ///
  /// - Android: a shared library in the APK.
  /// - iOS/macOS: statically linked, so symbols live in the process image.
  /// - Windows/Linux: a DLL/so beside the executable.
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
      throw CoreUnavailable('could not load the native library: $e');
    }

    final core = OneDocCore._(lib);

    final version = core.abiVersion();
    if (version.$1 != expectedAbiMajor) {
      throw CoreUnavailable(
        'ABI major ${version.$1} but this client requires $expectedAbiMajor',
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

  /// Detect the format of [bytes].
  ///
  /// [filename] is only used to break ties content cannot resolve (`.csv` vs
  /// `.txt`); content always wins (§12.1). Pass at most
  /// [sniffWindowBytes] — the sniffer never needs more, and reading more of a
  /// 200 MB file just to identify it would violate the §15.1 budget.
  SniffResult sniff(List<int> bytes, {String? filename}) {
    final take = bytes.length < sniffWindowBytes ? bytes.length : sniffWindowBytes;

    final buf = calloc<Uint8>(take == 0 ? 1 : take);
    final out = calloc<SniffOutNative>();
    final namePtr = (filename == null || filename.isEmpty)
        ? nullptr
        : filename.toNativeUtf8(allocator: calloc);

    try {
      for (var i = 0; i < take; i++) {
        buf[i] = bytes[i];
      }

      final status = CoreStatus.fromCode(
        _sniff(buf, take, namePtr.cast(), out),
      );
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

  /// Mirrors `doc_io::sniff::SNIFF_WINDOW`.
  static const int sniffWindowBytes = 4096;
}
