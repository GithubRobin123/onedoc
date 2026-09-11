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

import 'core_types.dart';

/// Web stand-in for the native core. Every entry point reports unavailability
/// rather than pretending to work.
class OneDocCore {
  OneDocCore._();

  static OneDocCore? get instanceOrNull => null;

  static OneDocCore open() {
    throw CoreUnavailable(
      'dart:ffi is not available on web. The Rust core reaches web as WASM in '
      'Phase 4 (plan section 3.1). Run on Windows, macOS, Android or iOS to '
      'exercise the real core.',
    );
  }

  (int, int) abiVersion() => (0, 0);

  CoreStatus selfTest() => CoreStatus.internalError;

  SniffResult sniff(List<int> bytes, {String? filename}) {
    throw CoreUnavailable('no native core on this platform');
  }
}

/// False on web: there is no native core to load.
bool get platformSupportsCore => false;

/// No filesystem on web. The Phase 1 file hub will use a file-picker plugin
/// here instead; identifying a local path by string is a desktop affordance.
Future<({List<int> head, int size, String name})?> readFileHead(String path) async {
  return null;
}
