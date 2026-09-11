// Native (dart:ffi) implementation of the core boundary.
//
// Selected automatically by the conditional export in core.dart on every
// platform that has dart:ffi — Windows, macOS, Android, iOS.

import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'core_types.dart';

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
            lib.lookupFunction<_SelfTestNative, _SelfTestDart>('onedoc_self_test');

  final _AbiVersionDart _abiVersion;
  final _SniffDart _sniff;
  final _SelfTestDart _selfTest;

  static OneDocCore? _instance;
  static OneDocCore? get instanceOrNull => _instance;

  /// Where the platform expects the compiled core to live.
  ///
  /// - Android: a shared library packaged in the APK.
  /// - iOS/macOS: statically linked, so symbols are already in the process.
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

  /// Detect the format of [bytes].
  ///
  /// [filename] only breaks ties content cannot resolve (`.csv` vs `.txt`);
  /// content always wins (§12.1).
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
