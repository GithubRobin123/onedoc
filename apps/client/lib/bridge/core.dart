// Platform-dispatching entry point for the Rust core boundary.
//
// Everything outside lib/bridge/ imports THIS file plus core_types.dart, and
// never core_native.dart or core_stub.dart directly. That keeps the whole
// application layer free of dart:ffi and dart:io, which is what lets the same
// UI code compile for web (MASTER-PLAN.md section 16.1 rule 1).
//
// The conditional picks the native implementation wherever dart:ffi exists
// (Windows, macOS, Android, iOS) and the degraded stub on web.

export 'core_stub.dart' if (dart.library.ffi) 'core_native.dart';
