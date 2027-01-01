# Running OneDoc

How to start the app on each target, what works on this machine today, and how
to test Windows, Android and iPhone.

Companion to the `Build & test` section of the [root README](../README.md).
Verified end-to-end on **2026-09-14** against Flutter 3.47.3 / Dart 3.13.3.

---

## 1. TL;DR — the Windows app

```powershell
cd apps\client
flutter pub get
flutter run -d windows
```

That is the whole thing. The Windows CMake build compiles the Rust core for you
(`apps/client/windows/CMakeLists.txt` runs `cargo build --release -p ffi`) and
copies `onedoc_core.dll` and `pdfium.dll` beside the executable. You do **not**
need a separate cargo step.

**Run it from PowerShell, not Git Bash** — see [§6.1](#61-git-bash-breaks-the-windows-link-step).

---

## 2. What actually works on this machine

`flutter doctor` on this box (Windows 11 Pro 25H2, build 26200):

| Target | Status | Notes |
|---|---|---|
| **Windows desktop** | ✅ **Works fully** | Rust core + PDFium load. This is the real app. |
| **Chrome / Edge (web)** | ⚠️ Shell only | Builds (after a one-line firewall workaround), but every document operation throws — [§5](#5-web). |
| **Android** | ❌ Not set up | No Android SDK, NDK, JDK or `adb` — [§4](#4-mobile). |
| **iPhone / iOS** | ❌ Impossible here | iOS builds require macOS + Xcode — [§4.4](#44-iphone--ios). |

Toolchain present: Flutter 3.47.3 at `C:\src\flutter`, Rust via
`C:\Users\RobinMaan\.cargo\bin`, Visual Studio Build Tools 2022 17.14 with the
Desktop C++ workload and Windows SDK 10.0.26100.

Toolchain absent: Android SDK/NDK, JDK 17, `cargo-ndk`, and every `rustup`
target except `x86_64-pc-windows-msvc`.

---

## 3. Windows — the full path

### 3.1 One-time setup

Already done on this machine; listed so a fresh box can be reproduced.

1. **Rust** — `rustup toolchain install stable` (MSVC host).
2. **Flutter** — cloned to `C:\src\flutter`, with `C:\src\flutter\bin` on PATH.
3. **Visual Studio 2022 Build Tools** with *Desktop development with C++*.
   Required by both Flutter Windows and the Rust MSVC target. Needs admin.

### 3.2 Start it

```powershell
cd apps\client
flutter pub get          # once, and after any pubspec.yaml change
flutter run -d windows
```

First build is slow (CMake configure plus a full release build of the 14-crate
Rust workspace). Incremental rebuilds are about a minute; the verified run
above took **57.7s** for the Windows application step.

While it runs:

| Key | Does |
|---|---|
| `r` | Hot reload — Dart UI changes only |
| `R` | Hot restart — resets app state, still Dart-only |
| `q` | Quit |

**Rust changes are not hot-reloadable.** Editing anything under `core/` means
`q`, then `flutter run -d windows` again, so CMake re-runs cargo and re-copies
the DLL.

### 3.3 Confirm the native core really loaded

This is the check worth knowing, because a broken core does *not* crash the
app — by design it degrades to a diagnostics card (root README, and
`lib/bridge/core_native.dart` throwing `CoreUnavailable`).

**In the app:** open the **Core diagnostics** screen from the toolbar icon on
the home page ([`diagnostics_page.dart`](../apps/client/lib/features/diagnostics/diagnostics_page.dart)).
It reports whether the library loaded, the ABI version, and a self-test.

**From outside**, while the app is running:

```powershell
(Get-Process onedoc_client).Modules |
  Where-Object { $_.ModuleName -match 'onedoc_core|pdfium' } |
  Select-Object ModuleName, FileName
```

A healthy run lists both `onedoc_core.dll` and `pdfium.dll` loaded out of
`build\windows\x64\runner\Debug\`. Verified on 2026-09-14.

### 3.4 Release build

```powershell
flutter build windows --release
# -> build\windows\x64\runner\Release\onedoc_client.exe
```

The core is built in release regardless of the Flutter config — a debug build
of a document engine is unusably slow, which the CMake comment calls out
explicitly.

---

## 4. Mobile

Both mobile targets share one blocker beyond the SDKs: **neither Android nor
iOS has the Rust core wired into its build.** Only
`apps/client/windows/CMakeLists.txt` invokes cargo. There is no cargo step in
`android/app/build.gradle.kts`, no `jniLibs/` directory, and no cargo build
phase in the Xcode project.

So on mobile the app will compile, install and launch — and then show the
diagnostics card instead of opening documents, because
`DynamicLibrary.open('libonedoc_core.so')` finds nothing. That degraded state is
deliberate and test-covered, but it is not the real app.

Getting the real core onto a device needs the extra steps in §4.2 and §4.4.

### 4.1 Android — install the toolchain

Nothing Android-related exists on this machine yet. Cheapest route:

1. **Android Studio** (bundles SDK, platform-tools and a JDK):
   ```powershell
   winget install --id Google.AndroidStudio --exact
   ```
   Launch it once and complete the setup wizard so it downloads the SDK.

2. **JDK 17** if you skip Android Studio:
   ```powershell
   winget install --id Microsoft.OpenJDK.17 --exact
   ```

3. **Point Flutter at the SDK and accept licences:**
   ```powershell
   flutter config --android-sdk "$env:LOCALAPPDATA\Android\Sdk"
   flutter doctor --android-licenses
   flutter doctor          # the Android row should now be green
   ```

4. **NDK** — install via Android Studio's SDK Manager (*SDK Tools → NDK
   (Side by side)*). Needed only for the Rust core in §4.2.

> The firewall caveat in §5 applies here too. If SDK downloads fail with a
> handshake error, that is the same `storage.googleapis.com` block.

### 4.2 Android — build the Rust core

Not automated. Do it manually until the Gradle wiring lands:

```powershell
rustup target add aarch64-linux-android
cargo install cargo-ndk --locked

cd C:\Users\RobinMaan\Desktop\zykrr\another-projct\onedoc
cargo ndk -t arm64-v8a -o apps\client\android\app\src\main\jniLibs build --release -p ffi
```

`-o …\jniLibs` puts `libonedoc_core.so` where Gradle packages it and where
`DynamicLibrary.open('libonedoc_core.so')` will find it at runtime. Add
`-t x86_64` as well if you want the core working on an x86 emulator.

Skip this step and the app still runs — just degraded.

### 4.3 Android — run on a device

**Physical phone** (best: exercises real file providers, camera and storage):

1. On the phone: *Settings → About phone → tap Build number ×7* to unlock
   Developer options, then enable **USB debugging**.
2. Plug in over USB and accept the "Allow USB debugging" prompt.
3. ```powershell
   flutter devices          # the phone should be listed
   flutter run -d <device-id>
   ```

**Emulator** (no hardware needed; weaker for camera and scanner work):

```powershell
flutter emulators                          # list
flutter emulators --launch <emulator-id>   # or create one in Android Studio
flutter run -d emulator-5554
```

Pick an **arm64** system image if you built the core for `arm64-v8a`, otherwise
build the `x86_64` core too.

**Wireless** (Android 11+), handy once USB is paired:

```powershell
adb pair <phone-ip>:<pair-port>     # code from Developer options → Wireless debugging
adb connect <phone-ip>:<port>
flutter run -d <device-id>
```

### 4.4 iPhone / iOS

**This cannot be done from Windows.** Apple's toolchain is macOS-only: building,
signing and installing an iOS app all require Xcode. No Flutter flag, emulator
or Windows workaround changes that — there is no iOS simulator for Windows.

The real options:

| Option | What it gets you | Cost |
|---|---|---|
| **A Mac** (an Apple-silicon Mac mini is the usual choice) | The only way to run on a real iPhone or the iOS Simulator, and to debug interactively | Hardware |
| **Cloud Mac** (MacStadium, Scaleway, AWS EC2 mac instances) | The same, rented by the hour or month | Recurring |
| **CI on `macos-latest`** | Proves iOS *compiles*; catches build breakage | Free on GitHub-hosted runners |
| **A colleague with a Mac** | Ad-hoc verification | Coordination |

CI already covers the compile check: `.github/workflows/ci.yml` builds the Rust
core for `aarch64-apple-ios` on `macos-latest` in the Gate 3 matrix. Note it
builds the **core**, not the Flutter app — so it catches Rust breakage, not
Xcode or signing problems.

Once you have a Mac, the flow is:

```bash
cd apps/client
flutter pub get
open ios/Runner.xcworkspace   # set a signing team once, under Signing & Capabilities
flutter run -d <iphone-or-simulator-id>
```

A free Apple ID can sign to your own device with a 7-day profile; the
$99/yr Apple Developer Program is needed for TestFlight and the App Store.

For the Rust core on iOS you need a **staticlib** — the `ffi` crate already
emits one (`crate-type = ["staticlib", "cdylib", "rlib"]`) and
`core_native.dart` uses `DynamicLibrary.process()` there, meaning the core must
be linked into the binary rather than loaded at runtime:

```bash
rustup target add aarch64-apple-ios
cargo build --release -p ffi --target aarch64-apple-ios
# then add the resulting libonedoc_core.a to the Xcode target's
# "Link Binary With Libraries" build phase
```

---

## 5. Web

`flutter run -d chrome` is **shell-only**. Web has no `dart:ffi`, so
`lib/bridge/core.dart` swaps in `core_stub.dart`, where every entry point
throws `CoreUnavailable`. No document opens, renders or converts. It is useful
for pure-UI work and nothing else; the core reaches web as WASM in Phase 4.

On top of that, the web build is **currently blocked on this network**:

```
Failed to download .../flutter-web-sdk.zip
HandshakeException: Handshake error in client (OS Error: WRONG_VERSION_NUMBER)
```

Reproduced on 2026-09-14 — `storage.googleapis.com` is SNI-blocked on the zykrr
LAN. The Windows target is unaffected only because its engine artifacts were
already cached locally.

Workaround, using Flutter's official mirror for artifacts only — **verified
working on 2026-09-14**, which fetched the web SDK in 44.5s and built in 62.9s:

```powershell
$env:FLUTTER_STORAGE_BASE_URL = 'https://storage.flutter-io.cn'
flutter build web        # or: flutter run -d chrome
```

The web SDK is cached afterwards, so the variable is only needed on the first
build (and again after a Flutter upgrade).

Do **not** also set `PUB_HOSTED_URL` — `pub.flutter-io.cn` has its own TLS error
here, and the default pub.dev works fine. The real fix is asking IT to allow
`storage.googleapis.com`, which CI needs regardless.

---

## 6. Troubleshooting

### 6.1 Git Bash breaks the Windows link step

Git Bash ships a coreutils `link.exe` at `/usr/bin/link.exe` that shadows
MSVC's linker, producing:

```
link: extra operand … Try 'link --help'
```

**Fix:** build from PowerShell. If you must use Git Bash, put the MSVC `bin`
directory ahead of `/usr/bin`:

```bash
export PATH="/c/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/VC/Tools/MSVC/14.44.35207/bin/Hostx64/x64:$PATH"
which link   # must NOT be /usr/bin/link
```

### 6.2 The app opens but shows a diagnostics card

The native core did not load. In order of likelihood:

1. `onedoc_core.dll` is missing beside the exe — check
   `build\windows\x64\runner\Debug\`. A clean `flutter run -d windows` recopies it.
2. `pdfium.dll` is missing — `onedoc_core.dll` loads it, so the OS must find it
   beside the executable. Source of truth is
   `third_party/pdfium/win-x64/bin/pdfium.dll`.
3. **ABI mismatch** — the Dart side checks the major ABI version against
   `kExpectedAbiMajor` and refuses a mismatched core. Rebuild both sides.
4. On Android/iOS this is simply the expected state today — see §4.

### 6.3 `flutter` seems to fail with no output

Under some PowerShell wrappers `flutter.bat` returns a non-zero exit code while
printing nothing, even on success. Run it directly in a terminal, or from Git
Bash (fine for `pub get`, `test` and `analyze` — just not for the Windows
*build*, per §6.1).

### 6.4 Stale build

```powershell
flutter clean
cargo clean          # only if the Rust side is suspect; the rebuild is slow
flutter pub get
flutter run -d windows
```

---

## 7. Tests

```powershell
cd apps\client
flutter analyze
flutter test
```

**62 tests pass, 1 skipped** as of 2026-09-14. The skipped one is a real-document
Word test that needs a file you supply:

```powershell
$env:ONEDOC_TEST_DOCX = 'C:\path\to\some.docx'
flutter test
```

These are headless — they run the shell *without* the native core, which is
exactly the degraded path from §6.2, so they pass on any machine including CI.

Rust side, from the repo root:

```powershell
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
```

---

## 8. Manual test checklist

The corpus directories (`corpus/reference`, `corpus/perf`, `corpus/fuzz`) are
**empty** — only `.gitkeep` files — so bring your own documents.

The core sniffs 31 formats (`DocFormat` in
[`core_types.dart`](../apps/client/lib/bridge/core_types.dart)): PDF, DOCX,
XLSX, PPTX, the OpenDocument trio, legacy DOC/XLS/PPT, RTF, EPUB, seven image
formats, SVG, plain text, CSV, Markdown, JSON, XML, and five archive formats.

Worth walking through by hand on Windows:

- **Open** a PDF, a DOCX, an XLSX, a CSV, a plain-text file and a JPEG — via
  both the file picker and drag-and-drop (desktop drag-drop is wired up).
- **PDF viewer** — page navigation, zoom, text extraction.
- **Word / Sheet editors** — typing, the ribbon, the formula bar.
- **PDF tools** — page merge, reorder, delete.
- **Scanner** page — on Windows this is limited; it is the screen that most
  needs a real phone, and so the best argument for finishing §4.2.
- **Rule 7 check:** *"Unsupported format" is a bug.* Feed it something odd —
  a `.rar`, a stray binary, a zero-byte file — and confirm you get *something*
  back rather than a refusal or a crash.
