# OneDoc

> Opens everything. Asks for nothing. Works offline.

An all-in-one document application for **Windows, macOS, Android and iOS**:
open, view, scan, convert, annotate and edit the formats ordinary life throws at
you — entirely on-device, with no account, no ads and no upload.

**The plan is the contract:** [`software/MASTER-PLAN.md`](software/MASTER-PLAN.md).
Read §6 (technology), §8 (the IR) and §16 (binding engineering rules) before
writing code. Section references throughout the source point back to it.

**Current phase: Phase 0 — de-risking spikes.** See
[Appendix C](software/MASTER-PLAN.md#appendix-c--phase-0-checklist).

---

## Architecture in one box

```
  Flutter (Dart)   UI shell, one codebase, all 4 platforms      ~7% of the work
        |  dart:ffi
  Rust (cargo)     parsing, layout, rendering: the engine       ~65% of the work
        |  FFI
  C/C++ libs       PDFium (BSD-3), OpenCV, HarfBuzz, ICU
        |
  Platform         camera, file providers, OCR, billing, print
```

The core knows nothing about Flutter. That is what makes the shell replaceable
and lets the whole engine be tested headlessly in CI without a device
(§16.1 rule 1).

---

## Repository layout

| Path | What lives here |
|---|---|
| `core/` | **Rust workspace — the document engine.** 14 crates, one per §12 module. |
| `core/ffi/` | The *single* public C ABI. No other crate exports symbols (§16.1 rule 5). |
| `apps/client/` | Flutter application, all 4 platforms. |
| `apps/client/lib/bridge/` | Dart side of the FFI boundary. Wire codes pinned to Rust. |
| `packages/` | Dart packages — app layer only. **No format parsing here, ever.** |
| `native/` | Per-platform adapter code (Kotlin, Swift, C++/WinRT). |
| `services/` | Backend. **Phase 5 only** — do not build before then. |
| `corpus/` | Test documents + golden renders. See [corpus/README.md](corpus/README.md). |
| `docs/adr/` | Architecture Decision Records (§16.2). |
| `tools/` | render-diff, corpus-runner, licence audit. |
| `software/` | The master plan. |

---

## Setup

### 1. Rust

```bash
# https://rustup.rs
rustup toolchain install stable
rustup component add rustfmt clippy
```

### 2. Flutter

```bash
git clone --depth 1 -b stable https://github.com/flutter/flutter.git C:/src/flutter
# add C:/src/flutter/bin to PATH
flutter doctor
```

### 3. Platform toolchains

| Target | Needs | Notes |
|---|---|---|
| **Windows** | **Visual Studio 2022 Build Tools** with the *Desktop development with C++* workload | Required by **both** Flutter Windows and the Rust MSVC target. **Needs administrator rights.** |
| macOS / iOS | Xcode + command-line tools | |
| Android | Android SDK (API 26+) + JDK 17 + NDK | `cargo install cargo-ndk` for the Rust side |

Install the Windows toolchain from an **elevated** terminal:

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact `
  --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools `
              --add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
              --add Microsoft.VisualStudio.Component.Windows11SDK.22621 --includeRecommended"
```

---

## Build & test

```bash
# --- Rust core ---
cargo test  --workspace              # unit tests           (CI gate 2)
cargo fmt   --all -- --check         # formatting           (CI gate 1)
cargo clippy --workspace --all-targets -- -D warnings   #   (CI gate 1)
cargo deny check                     # licences + advisories (gates 8-9)

# --- Flutter ---
cd apps/client
flutter pub get
flutter analyze
flutter test
flutter run -d windows        # or: chrome, macos, <device-id>
```

### Building the core for the app to load

The Flutter app loads `onedoc_core` through `dart:ffi`. Build it, then place the
artifact where the platform expects:

```bash
cargo build --release -p ffi                 # -> target/release/onedoc_core.dll  (Windows)
cargo build --release -p ffi --target aarch64-apple-ios     # staticlib for iOS
cargo ndk -t arm64-v8a build --release -p ffi               # .so for Android
```

Until the core is present the shell **degrades gracefully** — it shows a
diagnostic card rather than crashing. That behaviour is covered by a test, since
it is what a user with a broken install actually sees.

---

## Known toolchain notes (Windows)

Two things will bite you; both are recorded here so nobody re-debugs them.

1. **Git Bash shadows the MSVC linker.** Git Bash ships a coreutils `link.exe`
   that takes precedence over MSVC's, producing the baffling error
   `link: extra operand … Try 'link --help'`. **Build from PowerShell**, or put
   the MSVC `bin` directory ahead of `/usr/bin` on PATH.

2. **The `x86_64-pc-windows-gnu` toolchain links without MSVC.** Useful for
   working on pure-Rust core logic before Build Tools are installed:

   ```bash
   rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal
   rustup component add --toolchain stable-x86_64-pc-windows-gnu rustfmt clippy
   cargo +stable-x86_64-pc-windows-gnu test --workspace
   ```

   This is a **local convenience only**. Shipping artifacts are MSVC
   (§6.1) — do not let GNU-only code into the tree.

---

## Known network blocker on this machine (zykrr LAN)

`storage.googleapis.com` is **blocked by a firewall on this network**. It fails
in ~50 ms with an SSL connect error over both IPv4 and IPv6, while
`www.google.com`, github.com, aka.ms and pub.dev all work. DNS and TCP:443
succeed, so it is an SNI-level block, not DNS or routing.

Flutter downloads its engine artifacts from that host, so `flutter build`,
`flutter precache` and `flutter build web` all fail with:

```
HandshakeException: Handshake error in client
  (OS Error: WRONG_VERSION_NUMBER(.../tls_record.cc:127))
```

**Workaround** — use Flutter's official mirror for artifacts only:

```powershell
$env:FLUTTER_STORAGE_BASE_URL = 'https://storage.flutter-io.cn'
```

Do **not** also set `PUB_HOSTED_URL` — `pub.flutter-io.cn` has its own TLS
error here, and the default pub.dev works fine.

> **Supply-chain note.** `storage.flutter-io.cn` is Google's official Flutter
> mirror, documented on flutter.dev, and artifact URLs are pinned by engine
> hash. It is still a third-party fetch path. **The real fix is to ask IT to
> allow `storage.googleapis.com`**, which CI will need regardless — the
> GitHub-hosted runners in `.github/workflows/ci.yml` fetch from it directly.

---

## Non-negotiables

From §16.1. Every pull request is checked against these.

1. Dependencies point **downward only**. The domain layer never imports Flutter.
2. UI code **never** touches storage or format-specific XML.
3. All format knowledge lives in `core/`. No Dart package parses a document.
4. The IR is the only currency: format → IR → display list. Nothing bypasses it.
5. One public FFI surface (`core/ffi`).
6. Single writer per SQLite database.
7. **"Unsupported format" is a bug.** Every file yields *something*.
8. Editing operates on the IR, never on live format XML.
9. The calculation engine is never coupled to UI widgets.
10. Every operation over 100 ms is **cancellable and observable**.
11. No feature may require the network unless it is explicitly a cloud feature.
12. Feature-flag every unfinished module.

**Severity:** document corruption and data loss are permanently **S0 — stop the
line** (§16.7).

---

## Licence policy

Permissive only. [`deny.toml`](deny.toml) is CI gate 8 and **fails the build on
any new GPL / AGPL / LGPL dependency**. LGPL is specifically blocked because of
the iOS static-linking problem. Before adding any dependency:

```bash
cargo deny check licenses
```

See [Appendix B](software/MASTER-PLAN.md#appendix-b--licence-policy) for the
reasoning and the specific traps (LibreOffice, MuPDF, libheif, unrar).
