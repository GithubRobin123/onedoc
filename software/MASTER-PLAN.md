# All-in-One Cross-Platform Document & Productivity Suite
## Master Plan — Architecture, Technology Decisions & Engineering Guidelines

| | |
|---|---|
| **Codename** | `OneDoc` *(placeholder — see D-024)* |
| **Status** | **FINAL — approved for development** |
| **Version** | 1.0 |
| **Date** | 2026-09-10 |
| **Owner** | Robin Maan |
| **Supersedes** | `All_in_One_Productivity_Suite_Planning_Document.docx`, and all prior planning files in this folder |
| **Purpose** | The single source of truth. Technology is decided. Architecture is decided. Guidelines are binding. Development starts from Phase 0. |

> **How to use this document.** Sections 1–6 are *what and why* — read once.
> Sections 7–15 are *how* — reference continuously during development.
> Section 16 is **binding engineering rules** — every pull request is checked
> against it. Sections 17–21 are *plan and control*. Section 22 lists the only
> decisions still open.

---

# Table of Contents

1. [Executive Summary](#1-executive-summary)
2. [Product Vision & Positioning](#2-product-vision--positioning)
3. [Scope: In, Out, and Format Matrix](#3-scope-in-out-and-format-matrix)
4. [Capability Layers](#4-capability-layers)
5. [The Central Strategic Decision](#5-the-central-strategic-decision)
6. [FINAL Technology Stack](#6-final-technology-stack)
7. [System Architecture](#7-system-architecture)
8. [The Unified Document IR](#8-the-unified-document-ir)
9. [Rendering Pipeline](#9-rendering-pipeline)
10. [Data Ownership & Storage](#10-data-ownership--storage)
11. [Repository Structure](#11-repository-structure)
12. [Module Specifications](#12-module-specifications)
13. [Cloud Backend & Sync](#13-cloud-backend--sync)
14. [Security & Privacy](#14-security--privacy)
15. [Performance Budgets & Data Integrity](#15-performance-budgets--data-integrity)
16. [Engineering Guidelines (BINDING)](#16-engineering-guidelines-binding)
17. [Testing & Quality Strategy](#17-testing--quality-strategy)
18. [Roadmap & Phases](#18-roadmap--phases)
19. [Team & Cost](#19-team--cost)
20. [Risk Register](#20-risk-register)
21. [Phase Gates & Kill Criteria](#21-phase-gates--kill-criteria)
22. [Open Decisions](#22-open-decisions)
23. [Appendix A — Decision Log](#appendix-a--decision-log)
24. [Appendix B — Licence Policy](#appendix-b--licence-policy)
25. [Appendix C — Phase 0 Checklist](#appendix-c--phase-0-checklist)

---

# 1. Executive Summary

We are building **one application, on every device a person owns, that opens,
views, scans, converts, annotates and edits the document formats ordinary life
throws at you — entirely on-device, with no account, no ads and no upload.**

Target platforms: **Windows, macOS, Android, iOS/iPadOS.** Linux and Web are
architecturally permitted but not shipped in v1.

This is **not** an attempt to clone Microsoft Office or Adobe Acrobat
feature-for-feature. It is a **modular document platform**: shared services and
a shared document engine, with independent viewers and editors layered on top,
released in stages.

### The three decisions that define this project

**1. The system splits into a portable core and a thin UI shell.**
About 65% of the engineering effort in a document suite is the parsing, layout
and rendering engine. Only ~7% is the UI framework. Therefore the engine
language is the decision that matters, and it must be committed to, not left
open. Every serious competitor — Microsoft Office, WPS, LibreOffice, OnlyOffice,
Acrobat — ships a shared portable core with thin per-platform shells. We follow
the pattern that has been validated five times over.

**2. The stack is Rust (core) + Flutter (shell).**
Rust because this application's entire purpose is to open **untrusted files that
arrived over WhatsApp**, and document parsers are historically the number-one
remote-code-execution surface in consumer software. Memory safety on hostile
input is not a nice-to-have here; it is the deciding factor. Flutter because it
is the only mature single-codebase path to all four platforms *and* it owns its
own rendering, so a document looks pixel-identical everywhere.

**3. We ship PDF + Scanner first, and it is a complete product.**
Not a stripped-down preview of an Office suite — a finished, sellable product in
the Adobe Scan / PDF Expert / CamScanner category. It costs roughly 10% of an
Office suite, it is exactly where the original pain was, and it validates the
whole foundation before we bet years on the hard parts.

### Honest scale

| Ambition | Effort | Calendar (4–6 engineers) |
|---|---|---|
| **v1.0** — hub + PDF + scanner + OCR + text/CSV/images | ~61 EM | **9–14 months** |
| **v2.0** — add spreadsheet and word-processor viewing + conversion | +37 EM | +8 months |
| **v3.0** — add real editing with round-trip safety | +31 EM | +10 months |
| Microsoft Office parity | 100+ engineer-years | **Not attempted** |

*EM = engineer-months. Apply a 1.4× reality multiplier to anything past v1.0.*

---

# 2. Product Vision & Positioning

## 2.1 The problem, correctly stated

The everyday pain is *"I can't open this file"* — but decomposing it matters,
because the cause determines what we build:

| Real cause | Current bad option |
|---|---|
| No app installed handles format X | One single-purpose app per format |
| The app exists but is ad-ridden and login-walled | WPS, generic Play Store PDF readers |
| The app uploads your file to a server to convert it | ilovepdf, smallpdf |
| The app is slow or crashes on large files | Excel mobile on a 200 MB xlsx |
| The format is old or obscure (`.doc`, `.xls`, `.rtf`) | Nothing works |
| Need paper → searchable PDF | CamScanner: ads, subscription, cloud upload |

**The pain is a breadth-and-trust problem, not a feature-depth problem.** Nobody
needs a better Excel. People need something that reliably handles whatever lands
in front of them, without a fight. This reframing is what makes the roadmap in
§18 correct rather than ruinous.

## 2.2 Positioning statement

> **"Opens everything. Asks for nothing. Works offline."**
> No account. No ads. No upload. No file it refuses to open.

## 2.3 The competitive gap

```
                      HIGH TRUST / NO ADS
                              ^
          Apple Preview  o    |    <-- [ US ]  the uncontested gap
          (narrow)            |         broad AND trustworthy
                              |
    <---- NARROW -------------+------------------- BROAD ---->
                              |
          Sketchy PDF    o    |    o  WPS Office
          readers             |    o  CamScanner
                              v
                      LOW TRUST / ADS / CLOUD
```

| Competitor | Strength | Weakness we exploit |
|---|---|---|
| MS Office mobile | Fidelity, brand | Account required, huge, online-leaning, no scan flow, weak on non-MS formats |
| Google Docs/Sheets | Collaboration | Poor offline, mangles files on import, no PDF tooling |
| WPS Office | Genuinely broad | **Ads everywhere**, aggressive upsell, privacy concerns |
| Adobe Acrobat | PDF quality | PDF only, subscription, cloud-first |
| CamScanner | Scanning UX | Ads, watermarks, uploads your documents |
| LibreOffice/Collabora | Real engine, open | Poor mobile UX, feels like a desktop port |

No product credibly occupies *broad **and** trustworthy **and** offline **and**
cross-platform*. That is the entire business case, and it doubles as an
architectural constraint: **zero network calls in the core.**

## 2.4 Target users, in priority order

1. **"Just let me read it."** Receives a document on WhatsApp or email, on a
   phone, needs to see it correctly. **Largest segment by far** — roughly 90% of
   mobile document interactions are read-only.
2. **Paper-to-digital.** Students, small business, clinics, government offices.
   Scan → crop → enhance → OCR → PDF → share.
3. **Light editor.** Fill a form, sign a PDF, fix one cell, redact a number.
4. **Power user.** Desktop, real editing, formulas. **Serve last** — they already
   own Office and will not switch for a v1.

**Binding design rule:** optimise every decision for users 1 and 2.

## 2.5 Monetisation

**One-time purchase per platform family, with a genuinely generous free tier.**
Not a subscription — anti-subscription sentiment is itself a marketing asset in
this category.

| Tier | Price | Contains |
|---|---|---|
| Free | 0 | Unlimited **viewing** of all formats. Basic scanning. **No ads, ever.** |
| Pro | one-time ~₹999–2499 / $15–30 | OCR, all PDF tools, editing, batch conversion, signing, redaction |
| Cloud | subscription (Phase 5+) | Storage capacity and sync only |
| Business | per-seat (later) | Admin, sharing policy, retention, MDM |

**Never** put basic local file opening behind a paywall. That is the promise.

**Architectural consequence:** entitlements live in **one** local,
offline-verifiable capability gate. Never scatter `isPro` checks through the
codebase.

---

# 3. Scope: In, Out, and Format Matrix

## 3.1 Explicit non-goals — permanent or multi-year

Scope creep is the number-one killer of "all-in-one" projects. These are
**contractual**; changing them requires written approval at a phase gate.

- Real-time multi-user collaborative editing (OT/CRDT). Retrofitting it is a rewrite, so the answer must be decided now: **no.**
- Macro / VBA / scripting **execution**. Large security surface, no proportionate benefit.
- Pivot tables, Power Query, editable charts (through v3).
- Full Word layout parity: complex text wrap, footnote-driven repagination, simultaneous RTL + vertical CJK.
- Being a file manager, cloud storage service, note-taking app or photo editor.
- Print-shop features: colour separation, CMYK proofing, imposition.
- **Server-side OCR or conversion.** Contradicts the core promise. (Override of source doc §7.)
- AI features in v1. Add only once the core is trusted.
- Linux and Web in v1 — architecturally allowed, not shipped.

## 3.2 Format matrix

**V** view · **A** annotate · **E** edit · **C** create · **X** export to

| Format | v1.0 | v2.0 | v3.0 | Strategy |
|---|---|---|---|---|
| **PDF** | V A X | V A E X | V A E C X | PDFium + our annotation/forms/signing layer |
| **Images** JPG PNG HEIC WEBP TIFF BMP GIF | V A X | +E | | `image` crate; platform HEIC decoders; multipage TIFF for scans |
| **Text** TXT MD LOG JSON XML YAML | V E C | +highlighting | | Streaming reader with background line index |
| **CSV / TSV** | V | V E C X | | Streaming parser, virtualised grid, type inference |
| **XLSX / XLSM / XLSB** | — | V | V E X | `calamine` read, `umya-spreadsheet` write |
| **XLS** (BIFF8) | — | V | V | `calamine` read-only |
| **DOCX** | — | V | V E X | OOXML parse + layout engine (**build-vs-buy, D-010**) |
| **DOC** (binary) | — | V basic | V | Text + basic formatting extraction only. Demand is badly underestimated in India/government. |
| **PPTX** | — | V | V E | Fixed-canvas renderer; render final animation state only |
| **ODT / ODS / ODP** | — | V | V E | Same pipeline, different schema |
| **RTF** | — | V | V E | Relatively simple, worth including |
| **EPUB** | — | V | V | Reflowable reader; pleasant differentiator |
| **Archives** ZIP RAR 7z TAR | V browse | +extract | | People receive zipped documents constantly |
| **Forms / eSign** AcroForm, XFA-detect | — | fill | fill + sign | Strongly monetisable |

**Rule:** never promise perfect Office compatibility. Compatibility is *measured*
against the corpus (§17), stated as a number, and labelled "best effort" in-app
where it is.

---

# 4. Capability Layers

Release capability in layers, never all at once. Each layer depends only on
those beneath it.

```
  L6  ADVANCED      collaboration · templates · automation · AI · enterprise
  L5  CLOUD         account · sync · conflict handling · sharing · versions
  L4  ORGANIZATION  search · folders · recents · favourites · tags · history
  L3  PRODUCTIVITY  viewer · editor · spreadsheet · PDF tools · scanner
  L2  DOC ENGINE    rendering · pagination · text layout · grid · PDF · IR
  L1  FOUNDATION    filesystem · lifecycle · security · storage · logging · update
```

L1–L3 constitute v1.0 and v2.0. L4 arrives with v1.0 in partial form (recents,
search). L5 is Phase 5. L6 is post-v3.

---

# 5. The Central Strategic Decision

**Build the PDF + Scanner product first. Ship it. Only then consider Office.**

### Why this sequencing is not a compromise

| | PDF + Scanner (v1.0) | Office suite |
|---|---|---|
| Effort | ~61 EM | ~130 EM more |
| Is it a complete product alone? | **Yes** — competes with Adobe Scan, PDF Expert, CamScanner | No |
| Matches the original stated pain? | **Yes, directly** | Partially |
| Validates the foundation before the big bet? | **Yes** | — |
| Off-the-shelf engine available? | **Yes** — PDFium, free, best-in-class | No; Word layout must be built or licensed |

The Word layout engine alone is ~30 EM and is the single most common reason
projects in this category die (§20 R1). Sequencing it *after* a shipped, revenue-
generating product means the decision gets made with real data and real money,
not on optimism.

### Reordering adopted from the source document

The source doc placed **spreadsheet before word processor** (its Phase 3 before
Phase 4). This is correct and is adopted: spreadsheets are ~40% cheaper than word
processing, CSV is already in the MVP so the grid infrastructure is partly built,
and it delivers user-visible value sooner.

---

# 6. FINAL Technology Stack

**These decisions are locked.** Changing any row requires an ADR that supersedes
this section.

## 6.1 Client

| Layer | Decision | Licence | Rationale |
|---|---|---|---|
| **UI shell** | **Flutter 3.x / Dart** | BSD-3 | Only mature single-codebase path to all 4 platforms. **Owns its rendering (Impeller)** so documents are pixel-identical everywhere — React Native and MAUI map to native controls, so text metrics differ per platform, which is exactly the bug class that makes a document viewer feel broken. First-class FFI. |
| **Document core** | **Rust** (cargo workspace) | — | Memory safety on hostile input (§14.1). Compiles natively to all 4 targets plus WASM. Zero runtime, small binaries. Links C/C++ where a mature library already exists. Fearless parallelism for parse and raster. |
| **Bridge** | `flutter_rust_bridge` | MIT | Codegen'd typed FFI with async and stream support |
| **UI state** | Riverpod | MIT | Compile-time-safe DI, testable, no global mutable state |
| **Routing** | go_router | BSD-3 | Deep links, "Open with" entry points, desktop multi-window |
| **PDF engine** | **PDFium** via `pdfium-render` | **BSD-3** | ~15 years of Chrome-hardened work, permissively licensed, builds for all 4 platforms. **Do not write a PDF renderer.** |
| **Spreadsheet read** | `calamine` | MIT | Streaming; reads xlsx/xlsm/xlsb/xls/ods |
| **Spreadsheet write** | `umya-spreadsheet` | MIT | Read-write xlsx with styling |
| **DOCX parse** | `docx-rs` + own layer | MIT | Crates give the XML tree; **the layout engine is ours or licensed** (D-010) |
| **Text shaping** | `rustybuzz` (HarfBuzz port) | MIT | Non-negotiable for correct Indic, Arabic and CJK text |
| **Unicode / i18n** | ICU4X | Unicode | Line breaking (UAX #14), bidi, collation, date formats |
| **Image codecs** | `image` crate + platform HEIC | MIT | Avoid libheif (LGPL-3) — use OS decoders |
| **Computer vision** | **OpenCV** | Apache-2.0 | Edge detection, perspective warp, adaptive threshold (desktop + imported images) |
| **Scanner UI (mobile)** | **ML Kit Document Scanner** (Android) · **VisionKit** `VNDocumentCameraViewController` (iOS) | Platform, free | Free, tuned by Google and Apple, zero binary cost. Matching them would cost ~6 EM. **Use them.** |
| **OCR** | **Apple Vision** · **ML Kit Text v2** · **Windows.Media.Ocr** · fallback **RapidOCR/ONNX** or Tesseract 5 | Platform / Apache-2.0 | Platform engines are free, faster, more accurate and add zero bytes. **On-device only.** |
| **Local database** | **SQLite** — `rusqlite` (Rust side) · **Drift** (Dart side) | Public domain / MIT | Single-writer-per-database discipline (§10) |
| **Full-text search** | SQLite **FTS5** | Public domain | Search filenames, content and OCR text |
| **Native adapters** | **Kotlin** (Android) · **Swift** (iOS/macOS) · **C++/WinRT** (Windows) | — | Camera, pickers, share sheet, print, keystore, billing, platform OCR |

## 6.2 Backend — Phase 5 only

Adopted from the source document. **Not built before Phase 5**; the client must
be fully functional with no backend at all.

| Layer | Decision | Rationale |
|---|---|---|
| **API** | **TypeScript + NestJS** | Structured, DI-based, strong typing, large talent pool. REST first; WebSockets only where genuinely needed. |
| **Database** | **PostgreSQL** | Accounts, document metadata, permissions, versions, app state |
| **Object storage** | **S3-compatible** | Document binaries — never in the relational DB |
| **Cache / jobs** | **Redis** | Caching, rate limits, short-lived state, job coordination |
| **Workers** | Node workers + a queue (BullMQ → managed queue at scale) | Thumbnails, indexing, conversion — **never OCR of user documents** |
| **Auth** | OIDC, short-lived access tokens, refresh rotation | Least privilege |
| **Infra** | Containers + IaC (Terraform) | Reproducible environments |

## 6.3 Runner-up stack, and when to switch

**.NET 9 + Avalonia + commercial document components** (Syncfusion / DevExpress /
Aspose).

The .NET office-format ecosystem is the best in existence — Open XML SDK,
ClosedXML, NPOI, PdfPig — and commercial suites ship **complete production
DOCX/XLSX/PPTX viewers and editors**, which is not a library but *buying two to
three years of engineering*. Avalonia (MIT) is Skia-based, so like Flutter it
owns its rendering, and it targets Windows, macOS, Linux, iOS, Android and WASM.

> **Note: Avalonia, not MAUI.** MAUI wraps native controls, has no Linux and no
> web, and has weaker rendering consistency. If you ever go .NET, go Avalonia.

**Switch to it only if two or more hold:** the team is C#-native and cannot staff
Rust and Dart; you must be in market in 6 months and will pay licence fees rather
than build; Windows desktop is primary and mobile secondary.

**The hybrid worth keeping in reserve:** build v1.0 on Flutter + Rust + PDFium
(nothing off-the-shelf is needed there), then *licence* a commercial engine for
DOCX/XLSX/PPTX rather than writing a Word layout engine. This keeps the
foundation free and the hardest problem purchasable. **In my judgement this is
the highest expected-value plan for a small team.**

## 6.4 Minimum supported platforms

| Platform | Minimum | Architectures |
|---|---|---|
| Windows | 10 version 1809 | x64, arm64 |
| macOS | 12 Monterey | arm64, x64 |
| iOS / iPadOS | 15 | arm64 |
| Android | 8.0 (API 26) | arm64-v8a, armeabi-v7a, x86_64 |

**Reference performance device: a four-year-old Android with 3 GB RAM.** If it is
fast there, it is fast everywhere.

---

# 7. System Architecture

```
 ============================ PRESENTATION ============================
  Flutter widgets · Riverpod · go_router
  Document canvas (CustomPainter + texture upload) · Toolbars · Panels
  Responsive: phone / tablet / desktop · Theming · Accessibility
 ======================================================================
                    | typed FFI (flutter_rust_bridge)
                    | async · streams · zero-copy buffers
 ============================ APPLICATION =============================
  Use cases: OpenDocument · SaveDocument · ScanDocument · ExportPDF ...
  Command dispatch + undo/redo · Capability gate (free/pro)
  Job queue (OCR, convert, index) · Autosave · Crash recovery
 ======================================================================
 ============================== DOMAIN ================================
  Unified Document IR (§8) · document metadata · permissions · versions
  Format adapters: PDF · Sheet · Word · Slide · Text · Image · Archive
  Layout engines: paginated-flow · fixed-canvas · grid · reflow
  Formula engine · Conversion graph · Text shaping & line breaking
 ======================================================================
 ============================ FOUNDATION ==============================
  I/O: memory-mapped readers · streaming decoders · sandboxed parse
  Codecs: ZIP · image · font · compression
  FFI wrappers: PDFium · OpenCV · HarfBuzz · ICU · ONNX
  SQLite · LRU tile & thumbnail cache · structured logging
 ======================================================================
 ========================= PLATFORM ADAPTERS ==========================
  Android: SAF · CameraX · ML Kit · Play Billing · WorkManager
  iOS/macOS: UIDocumentPicker · VisionKit · Vision · StoreKit · QuickLook
  Windows: shell file assoc · WinRT OCR · MSIX · Print · IThumbnailProvider
 ======================================================================
                    |  (Phase 5 only)
 ============================== CLOUD =================================
  NestJS API -> Auth/Metadata -> PostgreSQL + S3
  Worker/Queue -> thumbnails · indexing · conversion
 ======================================================================
```

**Dependency rule (binding): arrows point downward only.** The domain layer must
never know Flutter exists. This is what makes the shell replaceable and lets the
entire core be tested headlessly in CI without a device.

---

# 8. The Unified Document IR

The most important design decision inside the core. Every format normalises into
one intermediate representation, so the renderer, annotation layer, search,
selection, export and accessibility are each written **once** rather than once
per format.

```rust
// Conceptual sketch, not final API.

pub struct Document {
    pub kind: DocKind,            // Pdf | Word | Sheet | Slide | Text | Image
    pub meta: Metadata,
    pub pages: PageSource,        // lazy — never materialise all pages
    pub resources: ResourceArena, // fonts, images, colour profiles — interned
    pub perm: Permissions,        // encryption, redaction, DRM flags
    pub provenance: Provenance,   // original bytes retained for round-trip
}

pub enum PageSource {
    /// PDF, PPTX, images: page count known, geometry fixed.
    Fixed { count: usize, get: Box<dyn Fn(usize) -> DisplayList> },
    /// DOCX, EPUB: pagination is a COMPUTED RESULT of layout, not an input.
    Flowed { layout: Box<dyn FlowLayout> },
    /// Spreadsheets: not pages at all — an addressable grid.
    Grid { sheets: Vec<SheetHandle> },
}

/// The single output currency of every format adapter.
pub struct DisplayList {
    pub items: Vec<DrawItem>,     // glyph runs, paths, images, clips
    pub text: TextIndex,          // search, selection, a11y, OCR alignment
    pub links: Vec<Link>,
    pub bounds: Rect,
}
```

### Why this exact shape

- **Three genuinely different pagination models.** Fixed (PDF/slides), flowed
  (Word/EPUB, where page count is an *output* of layout), and grid
  (spreadsheets, which have no pages). Naive designs assume "documents have
  pages" and need rewriting the day DOCX arrives. Model all three on day one.
- **`DisplayList` is the contract.** The UI consumes only display lists. A new
  format = one adapter emitting display lists, and the entire viewer, search,
  selection and export stack comes free.
- **`provenance` is how "never corrupt" is enforced** (§15.3). Retain the
  original bytes and a manifest of the parts we did not understand, so a save can
  reassemble the file without destroying features we never implemented.
- **`ResourceArena` with interning** is how memory budgets are met — a DOCX with
  the same logo 200 times must hold one decoded image.

---

# 9. Rendering Pipeline

```
  Document bytes
        |
        v
  [ Parse ]    sandboxed · incremental · never load the whole file
        |
        v
  [ Layout ]   flowed: measure -> break -> paginate    (expensive, cached)
               fixed:  read geometry directly          (cheap)
               grid:   compute only the visible window (cheap)
        |
        v
  [ Display list per page ]   cached, keyed by (docId, page, layoutEpoch)
        |
        v
  [ Rasterise to tiles ]      512x512 or 1024x1024 at device pixel ratio
        |                     LRU cache bounded in MEGABYTES, not entries
        v
  [ Flutter texture / CustomPainter ]   composite at 60/120 fps
```

### Binding rules

1. **Never rasterise off-screen content**, except a one-screen prefetch ring in
   the scroll direction.
2. **Two-tier quality.** Paint a fast low-resolution approximation immediately,
   then swap in the sharp tile. Users forgive a 100 ms blur; they do not forgive
   a blank page.
3. **Layout is the expensive step — cache it hard,** keyed by an epoch that
   increments on any edit or viewport-width change.
4. **Rasterise off the UI thread, always.** Rust worker pool; results handed to
   Dart as texture IDs.
5. **Bound every cache in megabytes** and wire it to platform memory-pressure
   callbacks (`onTrimMemory`, `didReceiveMemoryWarning`).

---

# 10. Data Ownership & Storage

The source document specified both Drift (Dart) and SQLite; two writers on one
database is a corruption risk. **Resolution — single writer per database:**

| Store | Owner | Contents |
|---|---|---|
| `library.db` | **Dart / Drift** | Recents, favourites, folders, tags, document metadata, entitlements, settings |
| `search.db` (FTS5) | **Dart / Drift** | Full-text index. Rust *extracts* text and hands it over; Dart owns all writes. |
| `annotations.db` | **Dart / Drift** | Annotations keyed by content hash, so annotating a file on read-only storage works |
| `cache/` (files) | **Rust** | Tile cache, thumbnails, parsed-document cache. Plain files, no SQL. |
| User documents | **Filesystem / OS provider** | Never stored inside a database |

### Rules

- **Large binaries never go in the relational database.** Records point to file objects.
- **Content hashes (BLAKE3) identify documents** — enables dedupe, annotation
  reattachment after a move, and reliable sync. *(Adopted from source §5.4.)*
- Cloud providers are reached through **OS document providers** (Android SAF, iOS
  Files) rather than vendor SDKs — free breadth, zero credential handling, and it
  preserves the no-account promise.
- Every cache is disposable: deleting `cache/` must never lose user data.

---

# 11. Repository Structure

Monorepo, so shared contracts and packages stay synchronised. Merges the source
document's structure with the Rust core.

```
onedoc/
├─ apps/
│  ├─ client/                    # Flutter application (all 4 platforms)
│  │  ├─ lib/features/{viewer,scanner,files,tools,settings,billing}/
│  │  ├─ lib/canvas/             # CustomPainter, gestures, tile cache
│  │  ├─ lib/bridge/             # generated flutter_rust_bridge glue
│  │  └─ {android,ios,macos,windows}/   # thin platform shells
│  └─ admin/                     # Phase 5+ — internal/enterprise console
│
├─ core/                         # RUST WORKSPACE — the 65%
│  ├─ doc-model/                 # Unified IR, commands, undo, selection
│  ├─ doc-io/                    # mmap readers, sniffing, sandbox harness
│  ├─ doc-text-layout/           # rustybuzz + ICU4X: shaping, breaking, bidi
│  ├─ doc-render/                # display lists -> tiles/textures
│  ├─ doc-pdf/                   # PDFium FFI, annotations, forms, signing
│  ├─ doc-sheet/                 # calamine/umya, sparse store, formula engine
│  ├─ doc-word/                  # OOXML parse + paginated flow layout
│  ├─ doc-slide/                 # PPTX parse + fixed-canvas layout
│  ├─ doc-text/                  # txt, md, csv, json, xml streaming
│  ├─ doc-image/                 # image-rs, multipage TIFF, HEIC bridge
│  ├─ doc-scan/                  # OpenCV FFI: detect, warp, enhance
│  ├─ doc-ocr/                   # platform OCR bridge + ONNX fallback
│  ├─ doc-convert/               # conversion graph between all formats
│  └─ ffi/                       # THE ONE public C ABI surface
│
├─ packages/                     # Dart packages (app-layer only, no formats)
│  ├─ ui_kit/  design_tokens/  platform_adapters/  billing/  telemetry/
│
├─ native/                       # per-platform adapter code
│  ├─ android/   # Kotlin: SAF, CameraX, ML Kit, Billing
│  ├─ ios/       # Swift: VisionKit, Vision, StoreKit
│  ├─ macos/     # Swift: QuickLook ext, Services
│  └─ windows/   # C++/WinRT: shell assoc, OCR, thumbnail provider
│
├─ services/                     # PHASE 5 ONLY — do not build before then
│  ├─ api/  worker/  conversion/  indexing/
│
├─ infrastructure/               # Terraform, containers, environments
│
├─ corpus/                       # TEST DOCUMENTS — the crown jewels
│  ├─ reference/                 # files + golden reference renders
│  ├─ fuzz/                      # malformed and hostile inputs
│  └─ perf/                      # the big ugly files
│
├─ docs/
│  ├─ adr/                       # Architecture Decision Records
│  ├─ architecture/  product/  compatibility/
│
├─ test/
│  ├─ fixtures/  compatibility/  integration/
│
├─ tools/                        # render-diff, corpus runner, licence audit
└─ software/                     # THIS document
```

> **On `corpus/`:** over time this directory is worth more than the code. A
> curated set of a few thousand real documents with golden reference renders is
> the difference between a viewer that works and one that mostly works.
> **Start collecting on day one** — it costs nothing but time.

---

# 12. Module Specifications

Effort in **EM** (engineer-months).

## 12.1 File access & OS integration — 3 EM · Phase 1

The unglamorous module that decides whether the product is usable at all. If a
user taps a DOCX in Gmail and we are not in the list, nothing else matters.

| Platform | Mechanism | Gotchas |
|---|---|---|
| Android | `intent-filter` on `ACTION_VIEW` with MIME types **and** `pathPattern`; SAF; `DocumentsProvider` | Android MIME detection is unreliable — register both. Scoped storage gives URIs, not paths. Persist with `takePersistableUriPermission`. |
| iOS | `UTImported/ExportedTypeDeclarations`; `LSSupportsOpeningDocumentsInPlace`; Files integration; Share Extension | Declare UTI conformance correctly or you shadow other apps. Start/stop security-scoped URLs precisely. |
| Windows | MSIX file associations; shell verbs; `IThumbnailProvider`; `IPreviewHandler` | A thumbnail provider makes the app feel first-party in Explorer — high perceived quality, low cost. |
| macOS | `CFBundleDocumentTypes`; **Quick Look extension**; Services menu | Quick Look extension is small work, large impact. |

**Format sniffing by magic bytes, not extension.** An `.xls` that is really a ZIP
is an XLSX. Fallback chain: magic bytes → structure probe → extension → content
heuristics → last-resort text/hex view. **"Unsupported format" is a bug** (§16.1).

## 12.2 PDF module — 14 EM · Phase 2 · **the centrepiece**

Wrap **PDFium**; build our own layers on top.

```
   Our Rust layer
   ├─ Page cache & raster scheduling
   ├─ Text extraction -> search, selection geometry, mobile reflow
   ├─ Annotation model (ours, stored separately, merged on export)
   ├─ Form filling (AcroForm read/write; detect XFA and warn honestly)
   ├─ Digital signatures (PAdES verify + apply)
   ├─ Redaction (TRUE redaction — remove content, not draw a box)
   ├─ Page ops (merge, split, rotate, reorder, delete, N-up)
   ├─ Optimisation (recompress images, subset fonts, dedupe objects)
   └─ Encryption (RC4 legacy read; AES-128/256 read+write)
   ----------------------------------------------------------------
   PDFium (C++)  ->  parse · render page to bitmap · text positions
```

**Features:** continuous / single / two-page / facing modes, crop-to-content,
zoom to 6400%, rotate, **night mode** (invert intelligently — never invert
photographs), sepia, **mobile reflow**, search with diacritic-insensitive
matching, outline, thumbnails, link navigation with a back-stack, highlight /
underline / strikethrough / freehand ink (pressure-sensitive with Apple Pencil
and S-Pen) / notes / shapes / text boxes / stamps / signature, form filling,
signing, redaction, compression with a visible quality-vs-size preview, export of
document / range / selection / flattened annotations / images.

**The hard parts:**
1. **Mobile text reflow (3 EM).** PDF has no reading order, only glyphs at
   coordinates. Infer columns, paragraphs, headings, tables and reading order —
   using tagged-PDF structure where present, geometric clustering otherwise. A
   real differentiator; worth the cost.
2. **True redaction.** Users assume a black rectangle removes text. It does not.
   This is a legal-liability-grade feature.
3. **Annotation storage** keyed by content hash, merged only on export.
4. **Damaged, encrypted and PDF 2.0 files** — build a repair path: *"this file is
   damaged — recovered N of M pages."*

> Arbitrary PDF object-level text editing is substantially harder than
> annotation. Annotation + page operations is v1; object editing is v3.
> *(Agreed with source §8.)*

## 12.3 Scanner module — 8 EM · Phase 2

**Strategic call: use the platform scanner SDKs on mobile.** *(Override of source
§7, which describes building the whole pipeline.)*

| Platform | Use | Why |
|---|---|---|
| Android | **ML Kit Document Scanner** | Free with Play Services; handles capture UI, edge detection, cropping, enhancement. Google tuned it on enormous data. |
| iOS | **VisionKit `VNDocumentCameraViewController`** | Free, system-provided, excellent. |
| Windows / macOS | **Our OpenCV pipeline** | No platform equivalent exists for webcams |
| All | Our pipeline as **fallback** and for imported images | Needed for "scan from an existing photo" everywhere |

This saves ~6 EM **and** produces a better result than building it.

### Our OpenCV pipeline (desktop + imported images)

```
  frame
    -> grayscale · bilateral filter (denoise, preserve edges)
    -> Canny edge detect (thresholds adaptive to image statistics)
    -> findContours -> approxPolyDP -> largest convex quadrilateral
    -> sanity checks: area ratio · aspect · corner angles near 90 deg
    -> getPerspectiveTransform + warpPerspective (deskew, flatten)
    -> enhancement, user-selectable:
         Auto      illumination-normalise, white-balance, mild sharpen
         Document  adaptive threshold -> crisp near-binary
         Photo     colour-preserving contrast
         Grayscale
         B&W       Sauvola / Otsu binarisation
    -> shadow & glare removal (divide by estimated illumination field)
    -> auto-rotate via OCR orientation detection
    -> page
```

**Then:** multi-page sessions (capture, reorder, retake, delete, insert), blur and
glare detection with a "retake?" nudge **before** the user walks away, auto-capture
when the page is stable, ID-card mode (front+back on one page), receipt mode,
whiteboard mode, and PDF assembly with correct DPI so pages print at true
A4/Letter size (routinely got wrong by competitors), JPEG or CCITT-G4/JBIG2 for
bilevel scans, plus multipage TIFF and image-set output.

**Deferred:** book dewarping (curved pages near the spine) — a genuinely hard CV
problem, post-v1.

## 12.4 OCR module — 5 EM · Phase 2

**On-device only.** *(Override of source §7's server-OCR fallback.)* Platform
engines are free, faster, more accurate and add zero bytes; a server path costs
money, adds latency and destroys the privacy wedge for marginal benefit.

| Platform | Engine |
|---|---|
| iOS / macOS | **Apple Vision** (`VNRecognizeTextRequest`) — word-level boxes, many languages |
| Android | **ML Kit Text Recognition v2** — Latin, Devanagari, Chinese, Japanese, Korean |
| Windows | **Windows.Media.Ocr** (WinRT) |
| Fallback / Linux | **RapidOCR** via ONNX Runtime (better on photos) or **Tesseract 5** (better on clean scans, broader languages) |

### Searchable-PDF construction

```
  Per page:
    layer 1 (visible)    the enhanced scan image
    layer 2 (invisible)  OCR text positioned per word bounding box, drawn with
                         PDF text rendering mode 3, with per-word horizontal
                         scaling so selection geometry aligns with the pixels
```

Aligning the invisible layer is the fiddly part and the difference between
"searchable" and "searchable and pleasant". **Non-destructive overlay — never
replace the scanned image.** *(Agreed with source §7.)*

Also: language auto-detection, multi-language pages, confidence scores surfaced
in the UI so users know when to proofread. Table-structure recognition is a
Phase 4 premium feature.

## 12.5 Text / CSV / Markdown / JSON — 4 EM · Phase 1

Cheap to build, disproportionately loved.

Streaming reader with a **background line index** (open a 2 GB log instantly and
jump to the end); encoding detection (UTF-8/16/32 with BOM → `chardetng`
heuristics → legacy codepages including Windows-1252, Shift-JIS, GB18030, ISCII);
line-ending detection and **preservation** (never silently convert CRLF);
Markdown rendered *and* source, side-by-side on desktop, with tables, task lists,
footnotes and code fences; syntax highlighting via `syntect` or tree-sitter;
JSON/XML/YAML collapsible tree, pretty-print, path search, large-file streaming;
**CSV/TSV** with delimiter sniffing, quote/escape handling, ragged-row tolerance,
per-column type inference, a real virtualised grid, sort and filter without full
load, and an honest *"this file has 8.2 M rows"* UI. Plus a two-file diff view.

## 12.6 Spreadsheet module — 20 EM (viewer 7 · editor 13) · Phase 3

### The data structure decides everything

```rust
// A "1 million row" sheet is typically 99% empty. Never allocate a dense grid.
struct Sheet {
    cells:    SparseGrid<CellId>,   // (row, col) -> CellId, chunked for locality
    values:   ChunkedVec<Value>,    // columnar arena
    strings:  Interner,             // shared-strings table, deduplicated
    styles:   Vec<StyleId>,         // interned; most cells share few styles
    formulas: Vec<FormulaId>,
    deps:     DependencyGraph,      // incremental recalculation
    row_meta: RangeMap<RowProps>,   // heights/hidden as RANGES, not per row
    col_meta: RangeMap<ColProps>,
}
```

Range-based row metadata matters: a sheet declaring a custom height for rows
1–1,048,576 must cost one entry, not a million.

**Viewer:** frozen panes, merged cells, all number formats (including fractions,
scientific, accounting, custom format strings, and the 1900/1904 date-system
difference), conditional formatting, data validation dropdowns, autofilter state,
comments, hyperlinks, defined names, multiple sheets, charts rendered read-only,
and exact column widths and font metrics.

**Formula engine.** Scope is **not** all 500+ Excel functions; it is the **~150
that cover 99% of real spreadsheets**: arithmetic and comparison, `IF`/`IFS`,
`SUM`/`SUMIF(S)`, `COUNT`/`AVERAGE` families, `VLOOKUP`/`HLOOKUP`/`XLOOKUP`,
`INDEX`/`MATCH`, text and date/time functions, `ROUND` family, logicals,
`IFERROR`, and basic financial (`PMT`, `NPV`, `IRR`, `FV`, `RATE`).

Requirements: tokenise → AST → dependency graph → topological recalculation with
**dirty marking** (never recompute the whole sheet); circular-reference detection
with a proper error rather than a hang; optional iterative calculation;
array/dynamic-array decision made early because spilling changes the model;
**exact Excel error semantics** (`#DIV/0!`, `#N/A`, `#VALUE!`, `#REF!`, `#NAME?`,
`#NULL!`, `#NUM!`, `#SPILL!`) and Excel's float quirks; correct handling of
volatile functions (`NOW`, `RAND`, `OFFSET`, `INDIRECT`); parallel recalculation
of independent subgraphs.

> **The calculation engine must be independently testable and never coupled to UI
> widgets.** *(Adopted verbatim from source §10.)*

**Hard parts, ranked:** formula compatibility at the edges (95% is easy, the last
5% is most of the work) → number-format string interpretation → performance on
large workbooks → round-trip preservation of pivot caches, slicers, Power Query
and VBA we do not model → charts, if ever made editable (avoid for years).

## 12.7 Word-processor module — 30 EM (viewer 12 · editor 18) · Phase 4

**The hardest module in the project. Be honest about this before committing.**

DOCX is not a page description; it is a **flow description**. Drawing page 1
requires a layout engine covering: font resolution and metric-compatible
substitution (Calibri → Carlito, Cambria → Caladea, or page counts change);
shaping via HarfBuzz (ligatures, kerning, Indic reordering, Arabic joining, CJK);
line breaking per UAX #14 plus hyphenation dictionaries; justification;
the docDefaults → style → direct-formatting cascade including linked and
conditional table styles; **tables** (nested, horizontally and vertically merged
cells, auto-fit width algorithms, cells spanning pages, repeating headers);
**floating objects** (anchoring, wrap modes square/tight/through/top-and-bottom,
z-order); sections with differing page sizes mid-document, columns, and
first-page/odd/even headers; **footnotes that change pagination, sometimes
recursively**; fields (page numbers, cross-references, TOC, dates); multi-level
numbering with restart rules — Word's numbering model is notoriously intricate;
tracked changes and comments; equations (OMML) and DrawingML shapes.

Each clause is weeks of work. Together they are why a credible DOCX renderer is a
multi-year effort. Microsoft has had thousands of engineers on this since 1983.

### Mandatory sequencing

```
  Step 1  Text + basic structure -> READING VIEW, no pagination      2 EM
          Cheap. Delivers ~80% of user value for phone reading. SHIP IT EARLY.
  Step 2  Paginated layout without floats/footnotes/complex tables   5 EM
  Step 3  Tables + images + headers/footers + numbering              5 EM
  Step 4  Floats, wrapping, footnotes, sections, fields              8 EM+
  Step 5  Editing on top of all the above                           18 EM+
```

**Ship Step 1 as soon as it works.** For user #1 (§2.4), a reading view that
reflows a DOCX beautifully onto a phone is *better* than a faithful page view.
Fidelity matters mostly on desktop and for printing.

**Editing operates on the normalized IR, never on live DOCX XML.** Import and
export are adapters. *(Adopted from source §9.)*

**Serious alternative: buy this module.** Licensing a commercial DOCX engine
converts a 30 EM engineering risk into a predictable annual cost. This is
decision **D-010**, resolved by spike **S3** — not by instinct.

**Legacy `.doc`:** a different format entirely (OLE2 compound file, FIB, piece
tables). Scope to **text and basic formatting extraction only.** Full-fidelity
legacy DOC layout is not worth it.

## 12.8 Presentation module — 10 EM · Phase 4

Easier than Word because slides are a **fixed canvas** — no reflow, no
pagination. Much comes free from the display-list renderer.

Shapes (DrawingML has ~190 preset geometries; implement the common 40 and
degrade gracefully), text boxes with autofit, images, tables, charts as images,
**slide masters and layouts with placeholder inheritance** (get this wrong and
everything looks wrong), theme colours and fonts, gradient and picture fills,
approximate effects, speaker notes, slide sorter, and **presenter mode**
(full-screen, second-screen on desktop, laser pointer, timer, notes).

**Transitions and animations: render the final state only.** Implementing
PowerPoint animation is a project of its own. Use a simple fade and do not
pretend otherwise.

## 12.9 Conversion engine — 8 EM · Phase 3–4

Model conversions as a **graph through the IR hub**, never as N² pairs.

```
              +--------------------------+
              |   Unified Document IR    |   <- the hub
              +--------------------------+
                 ^     ^     ^     ^
       import  --+     |     |     +--  export
                 |     |     |     |
   DOCX XLSX PPTX ODF RTF EPUB HTML MD  ->  PDF, DOCX, XLSX, PPTX, CSV,
   PDF  CSV  TXT  images                     images, HTML, MD, TXT, EPUB
```

One importer and one exporter per format yields the full matrix. **PDF export is
the universal fallback and must be flawless from any input.**

| Conversion | Difficulty | Note |
|---|---|---|
| Anything → PDF | Easy once layout exists | Emit the display list as PDF content |
| Images → PDF · PDF → images | Trivial | Get DPI right |
| **PDF → DOCX** | **Very hard** | Requires structure reconstruction from glyph positions. Most-requested, worst-quality conversion in the industry. **Label it "best effort" in-app.** |
| PDF → XLSX tables | Hard | Ruling-line detection + alignment heuristics |
| XLSX ↔ CSV | Easy | Mind formulas, encodings, multiple sheets |
| DOCX ↔ ODT | Medium | Similar concepts, different schemas |
| HTML/MD → DOCX/PDF | Medium | Needs CSS-ish box layout; shares code with the Word engine |

Plus **batch conversion** with a job queue, progress, cancellation and
resumability — a genuine desktop power feature. Charge for it.

## 12.10 Shell, navigation & document hub — 8 EM · Phase 1

Home with recents (real thumbnails), favourites, folders, tags, file-type
filters, rename/move/duplicate/delete, and a **unified search over filename,
metadata, content and OCR text** backed by SQLite FTS5 — indexed incrementally
in the background, only for files the user opened or folders they explicitly
opted into. *"Find that invoice across every scanned PDF"* is a very strong
differentiator.

Responsive: phone (single pane, bottom sheets), tablet (two pane, stylus
toolbar), desktop (multi-window, tabs, menu bar, drag-and-drop, **full keyboard
support** — a strong quality signal). Dark / light / sepia themes; per-document
view preferences remembered. Accessibility: screen-reader labels on every
control, dynamic type, high contrast, reading order derived from the IR's
`TextIndex`.

**Later:** secure/private folder (Phase 3), document version history (arrives
with Phase 5 sync). *(Both from source §11.)*

---

# 13. Cloud Backend & Sync

**Phase 5 only. The client must be fully functional with no backend.**
*(Architecture adopted from source §5.3 and §17.)*

```
  Flutter client
      |
      +--> NestJS API --> Auth / Metadata --> PostgreSQL
      |                                   \-> S3-compatible object storage
      |
      +--> Worker / Queue --> thumbnails · indexing · conversion
                              (NEVER OCR of user documents)
```

## 13.1 Sync design

Sync is **not** "upload every file". Binding rules:

- Every document gets a **stable ID**, independent of path or filename.
- Track **content hash (BLAKE3), version, device ID and modification metadata.**
- Use **immutable versions** where practical — enables history and safe rollback.
- **Detect conflicting edits; never silently overwrite.** Present both versions.
- **Conflict policy differs by type:** binary documents (PDF, images) →
  last-writer-wins with the loser preserved as a named conflict copy. Structured
  documents (sheet, word) → field/range-level merge where the IR permits,
  otherwise the same conflict-copy rule.
- **Pause, resume and survive unreliable mobile networks.** Chunked, resumable
  uploads; never restart a 200 MB transfer from zero.
- Encrypt at rest server-side; protect metadata appropriately.
- Sync is **opt-in**, per-folder, and clearly indicated in the UI.

## 13.2 What the backend must never do

- Never receive a document for OCR or conversion. Those are on-device.
- Never be required for opening a local file.
- Never log document contents, filenames or authentication secrets.

---

# 14. Security & Privacy

## 14.1 Threat model — the part most plans omit

**This application's purpose is to open hostile files.** Design for that
explicitly. This section is the primary justification for the Rust decision.

| Threat | Vector | Mitigation |
|---|---|---|
| Memory-corruption RCE in a parser | Malformed DOCX/PDF/TIFF/font | **Rust core removes the class.** For PDFium/OpenCV (C++), see isolation below. |
| ZIP / decompression bomb | OOXML, ZIP, PDF streams | Hard caps: max uncompressed size, max ratio, max entry count, max nesting depth |
| XXE / billion-laughs | OOXML XML parts | `quick-xml` strict mode; **entity expansion disabled, no external DTD fetch** |
| Malicious embedded JavaScript | PDF | **PDF JavaScript disabled entirely.** No user benefit, large risk. |
| Phone-home / tracking | Remote images, PDF actions, DOCX external refs | **Block all outbound network from document content, unconditionally.** Show a "remote content blocked" chip. |
| Path traversal | ZIP/RAR entries named `../../` | Canonicalise; reject anything escaping the target directory |
| Font parsing exploits | Embedded fonts | Parse in the sandbox; prefer `ttf-parser` |
| Malware in cloud uploads | Phase 5 | File-type validation and scanning server-side *(source §15)* |
| Exfiltration by us | — | Zero telemetry by default; **opt-in only**; never transmit file contents or names |
| Local data at rest | Stolen device | Platform keystore/keychain; optional SQLCipher; honour OS file encryption |

## 14.2 Parser isolation

```
  Desktop (Windows / macOS / Linux)
    Parse untrusted bytes in a SEPARATE LOW-PRIVILEGE PROCESS
    (AppContainer / sandbox_init / seccomp-bpf), IPC over shared memory.
    A parser crash or compromise cannot reach user data.

  Mobile (iOS / Android)
    Separate processes are costly, so instead:
      - Rust for all NEW parsing code (safe by construction)
      - C++ deps (PDFium, OpenCV) built with CFI, stack protector,
        ASLR, _FORTIFY_SOURCE and integer-overflow traps
      - For the riskiest legacy formats (.doc, .xls binary): compile those
        parsers to WASM and run in wasmtime with a hard memory cap and
        no imports. Slower, but truly contained.
```

The WASM approach for legacy binary formats is the right trade: highest-risk,
lowest-frequency code, fully contained for a modest performance cost.

## 14.3 Standing security practice

- `cargo-fuzz` on every parser entry point, nightly in CI. Seed from public
  corpora (Mozilla PDF, OSS-Fuzz document sets).
- ASAN / UBSAN builds of C++ dependencies in CI.
- `cargo-audit` and `cargo-deny` for advisories; `cargo-about` for the licence
  gate (Appendix B).
- TLS everywhere; short-lived access tokens with refresh rotation; least
  privilege. *(source §15)*
- Signed application builds and a secure update mechanism. *(source §15)*
- Secure-deletion policy where the platform supports it.
- A published security contact and disclosure policy **before** v1 launch.
- **External security audit before v1 launch** — mandatory for a product whose
  promise is privacy.

## 14.4 Privacy commitments (marketed, therefore binding)

1. Zero network calls for any core function.
2. No account required, ever, for local documents.
3. No telemetry unless explicitly opted in; never contents or filenames.
4. No ads, no third-party SDKs that phone home.
5. If any feature ever sends data off-device, it is opt-in, per-use, and states
   plainly what leaves.

---

# 15. Performance Budgets & Data Integrity

## 15.1 Budgets — these are CI tests, not aspirations

Reference device: **Android, 4 years old, 3 GB RAM, mid-range SoC.**

| Scenario | Target | Hard fail |
|---|---|---|
| Cold start to interactive | < 800 ms | > 2 s |
| 10 MB PDF, first page painted | < 300 ms | > 1 s |
| 200 MB PDF, first page painted | < 1 s | > 3 s |
| Jump to page 2,000 | < 400 ms | > 1.5 s |
| PDF scroll | 60 fps, no frame > 32 ms | any 100 ms stall |
| 50 MB / 1 M-row CSV, first screen | < 1.5 s | > 4 s |
| 1 M-cell XLSX, first screen | < 2.5 s | > 6 s |
| Recalculate 100 k formulas | < 1 s | > 4 s |
| 5 MB DOCX (300 pp), page 1 painted | < 1.5 s | > 4 s |
| Full background pagination of that DOCX | < 8 s | > 30 s |
| Scan: capture → enhanced preview | < 400 ms | > 1.2 s |
| OCR one A4 page on-device | < 2 s | > 6 s |
| File browser with 10,000 files | 60 fps scroll | any stall |
| **Peak RSS, any single document** | **< 400 MB** | > 600 MB (OOM-kill risk) |
| Installed size (mobile, per ABI) | < 120 MB | > 200 MB |
| Battery, 1 h reading | < 6% of 4000 mAh | > 12% |

**Enforced in CI on a real device farm from Phase 1.** Performance regressions
that arrive gradually are never fixed later; they become the product.

### Techniques that actually deliver these numbers

Memory-map everything — **never `read_to_end` a document**. Streaming ZIP access
for OOXML. Sparse cell storage (§12.6). Virtualise every list, grid and thumbnail
strip. Incremental pagination for flowed documents — lay out the first N pages
synchronously, continue in the background, show a settling page estimate (exactly
what Word does). Formula dependency graph with dirty marking. Arena allocation
per document, freed wholesale on close. Asynchronous thumbnail generation.
**Profile, never guess.** *(source §16)*

## 15.2 Cancellability

**Every operation longer than 100 ms must be cancellable and observable** —
progress, ETA where meaningful, and a working cancel that actually stops the
work. *(Adopted from source §14.)* This is a hard API requirement on the Rust
core: every long-running FFI call takes a cancellation token and emits progress
through a stream.

## 15.3 Round-trip safety — the mechanism behind "never corrupt"

The source document correctly classifies data loss as critical severity but
specifies no mechanism. Here it is.

```
  On open:   parse into the IR, AND retain
               (a) the original bytes (mmap)
               (b) a manifest of every part/element we did NOT understand

  On save:   classify the document:
               FULL     we understood 100% -> rewrite freely
               PARTIAL  we understood what the user edited -> splice changes
                        back, copying unknown parts VERBATIM (allowed, audited)
               UNSAFE   the edit touches structure we do not model
                        -> REFUSE to overwrite. Offer "Export as new file"
                           or "Save a copy as PDF" instead.

  Always:    write to a temp file -> fsync -> atomic rename.
             Retain the previous version until the next successful save.
```

**And verify:** after every save, **re-open the file just written and diff its IR
against the in-memory IR.** Disagreement is a bug — surface it and keep the
original. This single check catches most corruption defects before any user sees
one.

Real workbooks and documents contain pivot caches, slicers, Power Query
definitions, VBA projects and custom XML we will never model. **Losing them
silently is the classic "this app corrupted my file" complaint.** The provenance
manifest exists to prevent exactly that.

---

# 16. Engineering Guidelines (BINDING)

Every pull request is reviewed against this section. Merges heavily from source
§14, which was the strongest part of that document.

## 16.1 Architectural rules

1. **Dependency direction is downward only.** The domain layer never imports
   Flutter. Presentation never imports infrastructure.
2. **UI code never touches storage or format-specific XML.** Ever. All access
   goes through the application layer. *(source §14)*
3. **All format knowledge lives in `core/`.** No Dart package may parse a
   document format.
4. **The IR is the only currency.** Adapters convert format → IR → display list.
   Nothing bypasses it.
5. **One public FFI surface** (`core/ffi`). No crate exposes symbols directly.
6. **Single writer per database** (§10).
7. **"Unsupported format" is a bug.** Every file must produce *something* —
   extracted text, structure, or a hex view.
8. **Editing never operates on live format XML** — only on the normalized IR.
   *(source §9)*
9. **The calculation engine is never coupled to UI widgets.** *(source §10)*
10. **Every expensive operation is cancellable and observable.** *(source §14)*
11. **No feature may require the network** unless it is explicitly a cloud
    feature.
12. **Feature-flag every unfinished module.** Nothing half-built reaches a user
    build unflagged. *(source §14)*

## 16.2 Decision records (ADR)

*(Adopted from source §14 — a practice the earlier plan lacked.)*

- Every significant technology or architecture choice gets an ADR in `docs/adr/`.
- Format: `NNNN-short-title.md` with Context · Decision · Alternatives Considered
  · Consequences · Status.
- ADRs are **append-only**. A superseded ADR is marked *Superseded by NNNN* and
  never deleted — the reasoning is more valuable than a clean list, and it stops
  the same argument being re-litigated a year later.
- Appendix A of this document is the seed decision log; each entry becomes an ADR.

## 16.3 Code standards

| Area | Rule |
|---|---|
| Rust | `rustfmt` + `clippy -D warnings`. **`unsafe` requires a `// SAFETY:` comment and a second reviewer.** No `unwrap()`/`expect()` outside tests and `main`. |
| Dart | `dart format` + `flutter analyze` with strict lints. No `dynamic` without justification. |
| Errors | Typed errors (`thiserror` in Rust). **Never swallow an error.** Every user-facing failure has an actionable message. |
| Logging | Structured logging (`tracing`) from day one. **Never log document contents, filenames, passwords or secrets.** |
| Naming | Domain vocabulary is consistent across Rust, Dart and docs — a "page" means the same thing everywhere. |
| Comments | Explain *why*, not *what*. Every non-obvious algorithm cites the spec section or paper. |
| Dead code | Deleted, not commented out. Git remembers. |
| TODOs | `TODO(owner, issue#)` or they do not merge. |

## 16.4 Git & review

- **Trunk-based** with short-lived branches. `main` is always releasable.
- Conventional Commits (`feat:`, `fix:`, `perf:`, `refactor:`, `docs:`, `test:`, `chore:`).
- Every PR: **at least one approving review**; two for `unsafe`, crypto, the FFI
  boundary, or any save path.
- **No PR merges with a failing CI gate.** No exceptions, no overrides.
- PRs touching a save path must state how §15.3 is upheld.
- Squash-merge; the PR description becomes the changelog entry.

## 16.5 CI/CD gates — all must pass

```
  [ 1 ] fmt + lint (Rust + Dart)
  [ 2 ] unit tests (Rust core + Dart)
  [ 3 ] build matrix: Windows · macOS · iOS · Android   (all 4, every PR)
  [ 4 ] corpus run: no crash, no hang, no OOM on ANY corpus file
  [ 5 ] golden-image render diff: no regression beyond per-file threshold
  [ 6 ] round-trip verification over the corpus: zero unexplained diffs
  [ 7 ] performance budgets on a real device (§15.1)
  [ 8 ] LICENCE GATE: cargo-about — fail on any new GPL/AGPL/LGPL dependency
  [ 9 ] cargo-audit / cargo-deny: no known advisories
  [10 ] nightly: cargo-fuzz on all parser entry points; ASAN/UBSAN builds
```

Automate release from month 1: signed builds for all four stores, generated
release notes, staged rollout. **Never hand-build a release.**

## 16.6 Definition of Done

A feature is done when **all** hold:

- [ ] Unit + integration tests written and passing
- [ ] Corpus and golden-diff cases added where format behaviour changed
- [ ] Performance measured against §15.1 on the reference device
- [ ] Works on all four target platforms
- [ ] Cancellable and observable if it can exceed 100 ms
- [ ] Accessibility: screen-reader labels, keyboard reachable on desktop
- [ ] Error states designed, not just happy path
- [ ] Feature flag added if incomplete
- [ ] Round-trip safety upheld if it writes files
- [ ] Documentation and ADR updated
- [ ] No new licence or security advisory introduced

## 16.7 Severity classes

| Severity | Definition | Response |
|---|---|---|
| **S0 — Critical** | **Data loss or document corruption.** Security vulnerability. | **Stop the line.** All hands. Hotfix and post-mortem. |
| S1 — High | Crash on a common file; a format silently renders wrong | Fix before next release |
| S2 — Medium | Feature broken with a workaround | Next sprint |
| S3 — Low | Cosmetic, rare-format fidelity | Backlog |

**Document corruption and data loss are permanently S0.** *(source §14)*

## 16.8 Release strategy

*(Adopted from source §22.)*

`internal alpha → closed beta → public beta → stable`

- Crash reporting and structured logs from the **first** beta. *(source §14)*
- Staged rollout: 1% → 10% → 50% → 100%, with automatic halt on a crash-rate
  regression.
- Crash-free sessions **> 99.5%** required to promote to stable.

---

# 17. Testing & Quality Strategy

| Layer | Approach | Gate |
|---|---|---|
| Format parsers | Unit tests + `cargo-fuzz` + hostile corpus | No crash, hang or OOM on any corpus file |
| **Rendering fidelity** | **Golden-image diffing** against reference renders (Word / Acrobat / LibreOffice) with a perceptual metric | No regression beyond per-file threshold |
| Layout engine | Property tests: text never overlaps, never escapes margins; pagination deterministic and idempotent | Invariants hold across the corpus |
| Formula engine | OOXML function specs + differential harness against `soffice --headless` | Value-exact within float tolerance |
| **Round-trip** | open → save → re-open → IR diff, over the whole corpus | **Zero unexplained diffs** |
| Performance | Benchmarks on a real device farm, tracked over time | Budgets in §15.1 |
| UI | Flutter widget + integration tests; per-platform screenshot tests | Visual parity across platforms |
| Accessibility | Screen-reader traversal, contrast, touch-target audits | WCAG 2.2 AA where applicable |
| Compatibility | Measured score per format against the corpus, published internally each release | No regression |

> **Golden-image diffing is the highest-leverage test investment in the project.**
> Build the render-diff tool in Phase 1, *before* it is needed, and run it on
> every commit. Without it, fidelity silently rots and nobody notices until users
> do.

**Corpus targets:** 200 real documents by end of Phase 0 (start collecting
immediately — every file that fails to open goes in). 1,000+ by v1.0. Weighted
toward the actual target market: if India-first, load it with government `.doc`,
legacy `.xls`, and Indic-script documents.

---

# 18. Roadmap & Phases

Phase numbering follows the source document. Effort reconciles the source's
calendar ranges with engineer-month estimates, stated with team size.

```
 M0   M1   M2   M3   M4   M5   M6 ...  M12 ...  M18 ...  M24 ...  M30
 |==|                                                                 P0 Spikes
    |==========|                                                      P1 Foundation
               |=====================|                                P2 PDF+Scanner
                                 [ SHIP v1.0 ]  ~month 10
                                     |==============|                 P3 Sheets
                                                [ v2.0 ] ~month 18
                                                  |==============|    P4 Word+Slides
                                                             [ v3.0 ] ~month 28
                                                                 |==| P5 Cloud
                                    P6 Hardening: CONTINUOUS throughout
```

| Phase | Scope | EM | Team | Calendar |
|---|---|---|---|---|
| **P0 Spikes** | S1–S4 de-risking (Appendix C). Requirements, UX flows, compatibility matrix, security model, repo + CI/CD. | 2 | 2–3 | **3–4 weeks** |
| **P1 Foundation** | Rust workspace + Flutter shell + FFI, CI on all 4 targets. Unified IR + display-list renderer. Format sniffing, mmap I/O, sandbox harness. Text/CSV/MD/JSON/image viewers. File hub, recents, "Open with" on all 4. **Render-diff tool.** Performance budgets in CI. Logging, crash reporting, update pipeline. | 22 | 4 | **8–12 weeks** |
| **P2 PDF + Scanner** | Full PDF viewer, annotation, forms, signing, redaction, page tools, compression, mobile reflow. Scanner (platform SDKs + OpenCV). OCR + searchable PDF. FTS5 library search. Billing, entitlements, onboarding, store listings. Beta programme. | 37 | 4–6 | **20–26 weeks** |
| | **→ SHIP v1.0** | **61** | | **~month 9–14** |
| **P3 Spreadsheet** | Grid editor, sparse store, CSV editing, XLSX/XLS/ODS viewer, formula engine, XLSX export. Conversion engine. | 25 | 5–6 | **16–20 weeks** |
| | **→ SHIP v2.0 (sheets)** | | | ~month 18 |
| **P4 Word + Slides** | DOCX reading view → pagination → tables → floats. PPTX viewer + presenter mode. RTF, EPUB, legacy `.doc`/`.xls` extraction. Then Word editing. | 42 | 6–8 | **20–28 weeks** |
| | **→ SHIP v3.0** | | | ~month 28 |
| **P5 Cloud** | Accounts, sync, object storage, versions, sharing, server-side indexing. | 16 | 4–6 | **12–16 weeks** |
| **P6 Hardening** | Compatibility, performance, accessibility, security audit, packaging, store releases. | 12 | — | **Continuous**, plus 8–12 weeks pre-each-release |

**These are planning ranges, not promises.** *(source §18)* A production-quality
Office/Acrobat-class product built to high compatibility is a multi-year effort.
Team size and the build-vs-buy choice on the Word engine (D-010) change these
ranges dramatically.

## 18.1 v1.0 MVP — the definitive list

**In:** cross-platform file hub · PDF viewer + annotation · scanner → multi-page
searchable PDF · image → PDF · PDF merge/split/rotate/reorder/compress · CSV
viewer · text and Markdown editor · reliable open/share/save/export · offline-first
local storage · library full-text search.

**Out of v1.0, explicitly:** DOCX editing · advanced XLSX formulas · PPTX ·
collaboration · AI · advanced PDF object editing · enterprise administration ·
cloud sync. *(Aligned with source §19, plus XLSX viewing deferred to v2.0 —
partial XLSX viewing in an MVP invites "it doesn't look like Excel" reviews,
which damages trust more than absence does.)*

---

# 19. Team & Cost

## 19.1 Minimum viable team — Phase 1–2 (4 people)

| Role | Focus |
|---|---|
| **Tech lead / Rust core** | IR, rendering, PDF integration, performance, security |
| **Rust engineer** | Scanner, OCR, imaging, conversion, I/O |
| **Flutter engineer** | Shell, canvas, gestures, all four platform integrations |
| **Designer / product** (part-time acceptable) | UX, iconography, onboarding, store assets |

Four people can ship v1.0 in roughly 12–14 months. Tight but real.

## 19.2 Full team — Phase 3–4 (8–10 people)

Add: a second Flutter engineer; a **text-layout and typography specialist** — the
hardest hire in the project, someone who genuinely understands shaping, line
breaking and OOXML; a QA engineer owning the corpus and device farm; a
spreadsheet/formula specialist; a part-time DevOps engineer for the 4-target CI
and release pipelines.

**Hiring reality:** the typography specialist is rare and expensive. Budget 4–6
months to find one, and **treat the ability to hire this person as a direct input
to D-010** (build vs buy the Word engine).

## 19.3 Cost

Ranges, not promises. Fully-loaded annual cost per engineer.

| Scenario | Team | Duration | India (₹) | US/EU ($) |
|---|---|---|---|---|
| P0 spikes | 2 | 3–4 weeks | ₹4–8 L | $15–25 k |
| **P1+P2 → v1.0** | 4 | 12–14 mo | **₹0.6–1.2 Cr** | **$700 k–1.1 M** |
| v1.0, faster | 6 | 9–10 mo | ₹0.7–1.4 Cr | $850 k–1.3 M |
| P3 → v2.0 | 6 | 4–5 mo | ₹0.4–0.8 Cr | $450 k–700 k |
| P4 → v3.0 | 8 | 5–7 mo | ₹0.8–1.6 Cr | $900 k–1.5 M |
| P5 cloud | 5 | 3–4 mo | ₹0.3–0.6 Cr | $350 k–550 k |
| **Full v3.0 + cloud** | — | ~30 mo | **₹2.5–5 Cr** | **$2.8–4.3 M** |

**Non-salary, annually:** Apple Developer $99 · Play Console $25 one-time ·
Microsoft Store ~$19 one-time · code signing incl. Windows EV cert $300–600 · CI
and device farm $3–12 k · commercial document components if D-010 resolves to
"buy" $3–15 k · legal licence review one-off $3–10 k · **pre-launch security
audit $15–40 k (mandatory)**.

**The cheapest credible path is the 4-person, 12–14-month v1.0.** If that product
finds a market, later phases fund themselves. If it does not, you have spent a
fraction of the total to find out.

---

# 20. Risk Register

| # | Risk | Prob. | Impact | Mitigation |
|---|---|---|---|---|
| **R1** | **Word layout engine consumes the project.** The classic failure mode. | High | **Critical** | Spike S3 first. Prefer buying (D-010). Ship the reading view early. Hard effort cap with a written kill criterion (§21). |
| **R2** | **Scope creep from "all-in-one".** | **Very high** | **Critical** | §3.1 non-goals are contractual. Written approval at a phase gate to change. Reviewed every gate. |
| R3 | Fidelity is "almost right", which users read as broken | High | High | Golden-image diffing in CI from month 1. Ship narrow, not approximate. Label best-effort features honestly in-app. |
| R4 | Performance degrades gradually until unusable on cheap phones | High | High | Budgets in CI on real devices from P1. A regression is a build break. |
| R5 | Licence contamination discovered late | Medium | **Critical** | `cargo-about` CI gate from day one. Legal review in P0. Appendix B. |
| R6 | Cannot hire the typography/layout specialist | Medium | High | Buy the Word engine. Start the search in P0, not P4. |
| R7 | A corruption/data-loss bug destroys trust | Medium | **Critical** | §15.3 round-trip verification on every save. UNSAFE saves refuse. Atomic writes with retained previous version. Permanent S0. |
| R8 | Security vulnerability in a document parser | Medium | **Critical** | Rust core, sandboxed parsing, continuous fuzzing, external audit, disclosure policy. |
| R9 | Flutter or a key dependency changes direction | Low | High | The core is Rust and framework-independent. A shell swap is 6–9 months, not a rewrite. **This is precisely why the split exists.** |
| R10 | A platform owner bundles a competing free app | Medium | High | Compete on breadth, privacy and no-ads — dimensions incumbents will not choose. Never compete as "another PDF reader". |
| R11 | **Users will not pay because free ad-funded alternatives exist** | **High** | High | Free tier must be genuinely generous; the no-ads/no-account stance is *the* marketing message. **Validate willingness to pay during the P2 beta, not after launch.** |
| R12 | Four-platform release engineering underestimated | High | Medium | Automate release from month 1. Budget a full engineer for CI/CD. |
| R13 | App store rejection (file handling, camera entitlements) | Low | Medium | Read guidelines in P0; submit a TestFlight/internal build during P1 while it is cheap to fix. |
| R14 | Cross-platform OS behaviour differences | High | Medium | Platform adapter layer + automated 4-target build/test matrix on every PR. *(source §21)* |
| R15 | Cloud sync conflicts corrupt documents | Medium | High | Versioned immutable model, explicit conflict detection, never silent overwrite (§13.1). |

---

# 21. Phase Gates & Kill Criteria

## 21.1 Gates — no phase starts until the prior gate passes

| Gate | Requirement |
|---|---|
| **G0 → P1** | All four spikes have written reports. **D-010 (build vs buy) is decided and recorded.** Repo + 4-target CI green. Licence policy active. |
| **G1 → P2** | Internal alpha opens text/CSV/images on all 4 platforms. Render-diff CI live. Performance budgets green on the reference device. |
| **G2 → v1.0** | Crash-free > 99.5%. All §15.1 budgets met. **Zero known data-loss defects.** Whole corpus renders without crash. Security audit closed. |
| **G3 → P3** | v1.0 has hit a defined activation and retention bar in market. |
| **G4 → editing** | **Round-trip corpus shows zero unexplained diffs.** Non-negotiable. |

## 21.2 Kill criteria — decided now, while calm

Write these down before anyone is emotionally invested. It is much harder later.

- **S1 fails** — PDF performance targets unreachable on mid-range Android after
  two weeks of tuning → **the stack is wrong; reopen §6.**
- **S3 shows the DOCX gap is unbridgeable by this team** → **buy the engine, or
  drop Office viewing from the roadmap entirely.** A PDF + scanner product is
  still a good business.
- **P1+P2 slips past 18 months** → cut to PDF-and-scanner-only and ship.
- **v1.0 misses its activation/retention bar within 6 months of launch** → **do
  not start P4.** Fix distribution and positioning first.
- **Round-trip corpus cannot reach zero unexplained diffs** → **do not ship the
  editor.** Ship export-only instead.
- **Word engine exceeds 1.5× its EM budget** → stop, switch to buy, or cut to
  reading-view-only permanently.

---

# 22. Open Decisions

Everything else in this document is **locked**. These remain open, with a stated
owner and deadline.

| ID | Decision | Resolved by | Deadline |
|---|---|---|---|
| **D-010** | **Word layout engine: build or buy.** The largest single cost centre (~30 EM) and largest single risk. Must not be decided on instinct. | **Spike S3** + typography-hire feasibility | **End of P0** |
| **D-024** | Product name, trademark search, domains, package identifiers (`com.<org>.<name>`) | Owner | End of P0 |
| **D-025** | Primary market and geography. **India-first materially changes the plan:** legacy `.doc`/`.xls` become Phase 2 rather than Phase 4, Indic shaping becomes a P1 requirement, low-end Android becomes the binding constraint, and pricing drops sharply. | Owner | **End of P0 — it re-weights §18** |
| **D-026** | Is cloud sync P5, or is it required earlier? Retrofitting is painful; the data model must anticipate it either way. | Owner | End of P1 |
| **D-027** | Telemetry: opt-in (recommended) vs opt-out, and the published privacy policy | Owner + legal | Before first beta |
| **D-028** | Exact compatibility targets per format, expressed as a corpus score | Tech lead | End of P0 |
| **D-029** | Enterprise/MDM in scope? If yes, it moves to P3 and argues for desktop-first. | Owner | End of P2 |
| **D-030** | Accessibility/regulatory obligations (WCAG, Section 508) — a real commitment, far cheaper designed-in than retrofitted | Owner | End of P0 |

> **D-025 is the highest-leverage open question.** Answer it before P1 starts.

---

# Appendix A — Decision Log

Seed for `docs/adr/`. Append-only; never delete an entry.

| ID | Decision | Status |
|---|---|---|
| D-001 | Split the system into a portable core and a thin UI shell | **Accepted** |
| D-002 | Core language: **Rust** | **Accepted** |
| D-003 | UI shell: **Flutter / Dart** | **Accepted** |
| D-004 | PDF engine: **PDFium** (BSD-3) | **Accepted** |
| D-005 | **Ship PDF + Scanner first**; sheets second; word third | **Accepted** |
| D-006 | Use platform scanner + OCR SDKs (ML Kit, VisionKit, Vision, WinRT) | **Accepted** |
| D-007 | **On-device OCR only** — no server OCR *(overrides source §7)* | **Accepted** |
| D-008 | No ads, no account, no upload — permanently | **Accepted** |
| D-009 | One-time purchase, not subscription; cloud storage may be subscription | **Accepted** |
| D-010 | Word layout engine: build or buy | **OPEN — spike S3** |
| D-011 | Permissive licences only; CI gate blocks GPL/AGPL/LGPL | **Accepted** |
| D-012 | Linux and Web architecturally allowed, not shipped in v1 | **Accepted** |
| D-013 | No macro/VBA execution, ever | **Accepted** |
| D-014 | No real-time collaborative editing (no OT/CRDT) | **Accepted** |
| D-015 | Unified Document IR with three pagination models | **Accepted** |
| D-016 | Single writer per SQLite database; Drift owns library/search/annotations | **Accepted** |
| D-017 | Monorepo per §11 | **Accepted** |
| D-018 | Backend (P5): TypeScript/NestJS + PostgreSQL + S3 + Redis *(from source §5.3)* | **Accepted** |
| D-019 | Content-hash (BLAKE3) document identity *(from source §5.4)* | **Accepted** |
| D-020 | Sync: stable IDs, immutable versions, explicit conflict detection *(from source §17)* | **Accepted** |
| D-021 | ADRs mandatory for significant decisions *(from source §14)* | **Accepted** |
| D-022 | Round-trip verification on every save (§15.3) | **Accepted** |
| D-023 | Golden-image render diffing in CI from Phase 1 | **Accepted** |
| D-024 | Product name and package identifiers | **OPEN** |
| D-025 | Primary market / geography | **OPEN** |
| D-026 | Cloud sync phase | **OPEN** |
| D-027 | Telemetry policy | **OPEN** |
| D-028 | Per-format compatibility targets | **OPEN** |
| D-029 | Enterprise/MDM scope | **OPEN** |
| D-030 | Accessibility/regulatory obligations | **OPEN** |
| D-031 | Spreadsheet before word processor in the roadmap *(from source §18 ordering)* | **Accepted** |
| D-032 | Minimum supported OS versions per §6.4 | **Accepted** |
| D-033 | Release path: internal alpha → closed beta → public beta → stable *(from source §22)* | **Accepted** |

---

# Appendix B — Licence Policy

Enforced by `cargo-about` in **CI gate 8**. This is where projects in this
category get killed late and expensively.

| Licence | Permitted? | Notes |
|---|---|---|
| MIT / Apache-2.0 / BSD / ISC / Zlib | ✅ **Yes** | Preferred. Attribution only. |
| MPL-2.0 | ✅ Generally yes | File-level copyleft; static linking into a proprietary larger work is permitted, but modifications to MPL files must be published. |
| **LGPL-2.1 / LGPL-3.0** | ⚠️ **Blocked — requires legal sign-off** | LGPL assumes the user can relink a *dynamic* library. iOS effectively requires static linking, and LGPL-3 adds anti-tivoisation terms. A well-known, genuine App Store problem. |
| **GPL-2 / GPL-3** | ❌ **No** | Incompatible with proprietary distribution. |
| **AGPL-3.0** | ❌ **No** (or buy a commercial licence) | MuPDF and OnlyOffice Document Server sit here. |
| Unicode / OFL (fonts) | ✅ Yes | Prefer Noto (OFL) for bundled fonts |

### Specific traps

- **LibreOffice core** is mostly MPL-2.0 but contains **legacy LGPLv3+** code.
  Collabora ships it in app stores, but they are a major copyright holder and we
  are not. **Do not build on LibreOfficeKit.** If ever reconsidered: lawyer first.
- **MuPDF** is AGPL or commercial — hence PDFium (BSD-3) is the choice.
- **Poppler** is GPL — never.
- **libheif** is LGPL-3 — use platform HEIC decoders instead.
- **unrar** has a non-free licence forbidding reverse-engineering the format —
  read the terms before shipping RAR support.
- Generate `THIRD_PARTY_LICENSES` automatically from day one and ship it in-app.

**Rule:** no dependency is added without checking its licence, and CI fails on
any new copyleft dependency. Cheap insurance against a rewrite.

---

# Appendix C — Phase 0 Checklist

## C.1 The four de-risking spikes

Throwaway prototypes. Total cost 3–4 weeks, two engineers. **This de-risks a
multi-year bet — do not skip it.** *(Aligned with source §23's four difficult
paths.)*

| Spike | Question | Pass criteria |
|---|---|---|
| **S1** Flutter + Rust FFI + PDFium: render page 400 of a 200 MB PDF | Does the toolchain work on all 4 targets, and is it fast? | Builds and runs on Windows/macOS/iOS/Android. First page < 1 s. 60 fps scroll. Peak RSS < 350 MB. |
| **S2** `calamine` streaming a 1 M-row XLSX into a virtualised Flutter grid | Can we handle real spreadsheets on a cheap phone? | 60 fps scroll, peak RSS < 400 MB on a 3 GB Android device |
| **S3** Render one hard DOCX (tables + floats + Devanagari + footnotes) and diff against Word's own output | **How hard is the layout engine, really?** | An honest visual diff report. **This resolves D-010.** |
| **S4** Scan → edge detect → warp → OCR → searchable PDF, end to end on device | Is the platform-OCR-first strategy sound? | < 3 s per page on mid-range hardware; > 95% OCR accuracy on clean printed text |

> **S3 is the most important spike in the plan.** It decides build-versus-buy for
> the single largest cost centre. Do it early and be brutally honest about the
> result.

## C.2 Everything else in Phase 0

- [ ] Answer **D-025** (market/geography) — it re-weights the whole roadmap
- [ ] Answer D-024 (name, trademark, package IDs)
- [ ] Repo skeleton per §11 — empty crates, empty Flutter app, **CI green on all 4 targets**
- [ ] Licence gate + `cargo-audit` active in CI on day one
- [ ] **Begin the corpus: 200 real documents.** Every file that fails to open goes in. Costs nothing but time.
- [ ] Build the golden-image render-diff tool skeleton
- [ ] Device farm procured (minimum: one 3 GB Android, one recent Android, one iPhone, one iPad, Windows x64, Mac arm64)
- [ ] Threat model written (§14.1) and reviewed
- [ ] Compatibility matrix and targets drafted (D-028)
- [ ] UX information architecture and screen map
- [ ] Legal: licence review, privacy policy draft, store policy read-through
- [ ] ADRs 0001–0033 written from Appendix A
- [ ] Crash reporting and structured logging chosen and wired
- [ ] Start the search for the typography/layout specialist (input to D-010)
- [ ] Test the positioning statement (§2.2) on 20 non-engineers. If they do not immediately understand why they would install it, **fix the positioning, not the technology** — far cheaper now.

## C.3 Follow-on documents to produce during P0/P1

*(From source §24 — all of these are now scoped by this master plan rather than
replacing it.)* PRD · per-platform feature matrix · ADRs · file-format
compatibility test plan · UX screen map · database schema · API specification
(P5) · sync/conflict specification (P5) · security threat model · CI/CD and
release runbook · MVP sprint backlog with epics and tickets.

---

## Reconciliation note

This master plan merges `All_in_One_Productivity_Suite_Planning_Document.docx`
with the prior technology analysis in this folder.

**Adopted from the Word document:** modular-platform framing · capability layers
(§4) · Flutter as UI but explicitly not the document engine · backend stack
(§13) · sync design (§13.1) · monorepo shape incl. `services/`, `native/`,
`infrastructure/`, `docs/adr/`, admin app (§11) · ADR practice (§16.2) ·
engineering rules (§16.1) · Drift and content-hash identity (§10) ·
spreadsheet-before-word ordering (§18) · release path and pre-commit decisions
(§16.8, §22) · normalized document model with import/export adapters ·
independently testable calculation engine · non-destructive OCR overlay.

**Overridden, with reasons:** (1) Rust for the core is **locked**, not "can be
considered" — it is 65% of the work; (2) the memory-safety-on-hostile-input
argument, absent from the source, is the deciding factor (§14.1); (3) engines and
licences are **named and gated**, not left as "dedicated engines/libraries"
(§6.1, Appendix B); (4) **server OCR removed** — it costs money and destroys the
privacy wedge (§12.4); (5) **platform scanner SDKs** used instead of building the
pipeline, saving ~6 EM (§12.3); (6) mechanisms added where the source stated only
policy — golden-image diffing (§17), round-trip save verification (§15.3),
numeric performance budgets (§15.1), parser sandboxing and fuzzing (§14.2),
competitive positioning (§2.3), and kill criteria (§21.2).

**End of master plan.** Development begins at Appendix C.
