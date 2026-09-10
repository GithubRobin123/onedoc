# ADR 0002: Core language is Rust

- **Status:** Accepted
- **Date:** 2026-09-11
- **Plan reference:** [§6.1](../../software/MASTER-PLAN.md#61-client), [§14.1](../../software/MASTER-PLAN.md#141-the-threat-model--the-part-most-plans-omit)
- **Depends on:** ADR 0001 (core/shell split)

---

## Context

Per ADR 0001, the system splits into a portable document core and a replaceable
UI shell. The core is **~65% of the total engineering effort** and its language
is effectively **irreversible** — a 10+ year commitment. The UI framework, by
contrast, governs ~7% and is replaceable in 6–9 months.

So this is the decision that must be right.

The candidates were C++ (the incumbent — every existing engine, PDFium,
LibreOffice, Skia, OpenCV, HarfBuzz, is C++), Rust, C#/.NET (the best
office-format library ecosystem in existence), Java/Kotlin (Apache POI is the
most complete open OOXML library anywhere), Go, and JS/TS via WASM.

## Decision

**Rust**, for all new parsing, layout and rendering code — linking mature
C/C++ libraries via FFI where one already exists (PDFium, OpenCV, HarfBuzz, ICU).

## Rationale

### The deciding factor: memory safety on hostile input

This application's entire purpose is **to open untrusted files that arrived over
WhatsApp.** That is the most hostile input environment in consumer software.

Document parsers are historically **the number-one remote-code-execution surface
in consumer software**. Consider the track record: "open this DOCX and get
owned" CVEs, the long tail of PDF JavaScript exploits, malicious TIFF and font
files, ZIP bombs, OOXML XXE and billion-laughs attacks, XLS BIFF record
confusion.

Writing that layer in C++ means signing up for a **permanent CVE treadmill**.
Rust eliminates the entire class of memory-corruption bugs by construction.

For this specific product, that is not a nice-to-have. It is the whole argument.

### Supporting reasons

- Compiles natively to all four targets plus WASM, with **no runtime** and small
  binaries — directly serves the §15.1 budgets (peak RSS under 400 MB, install
  under 120 MB).
- No GC pauses. A GC'd core shows up as jank when scrolling a 500-page document.
- Fearless concurrency, which the render pipeline (§9) depends on: parse and
  rasterise off the UI thread, always.
- Can still **reuse** the battle-tested C++ pieces via FFI, so we get PDFium's
  15 years of Chrome hardening *and* safety on our own new code.

### Why not the alternatives

| Rejected | Reason |
|---|---|
| **C++** | Memory-unsafe on exactly the input we specialise in. Slow to develop; painful 4-platform build. |
| **C#/.NET** | Genuinely the best document-library ecosystem, and the runner-up stack overall (§6.3). But: iOS AOT and binary-size problems, GC pauses during scroll, and the parsers we would rely on are third-party rather than safe-by-construction. |
| **Java/Kotlin (JVM)** | Apache POI is the best OOXML library in the world and **cannot run on iOS.** Disqualifying. |
| **Go** | Poor FFI ergonomics, GC pauses, weak mobile story, thin document ecosystem. |
| **JS/TS (WASM)** | Heap ceilings and performance make a 100 MB+ document and a 60 fps canvas unreachable. |

## Consequences

- **Accepted cost:** a smaller talent pool and a longer initial ramp than C# or
  Dart. Deliberate: paid once, at the start.
- **Accepted cost:** Rust's office-format crates (`calamine`, `docx-rs`,
  `umya-spreadsheet`) are less mature than .NET's or Java's. We write more
  ourselves — which is why ADR 0010 (build vs buy the Word engine) is open.
- `unsafe` is confined to the FFI boundary. It requires a `// SAFETY:` comment
  and a second reviewer (§16.3). `doc-model` forbids it outright.
- `panic = "unwind"` is pinned in the workspace manifest so the FFI layer can
  `catch_unwind` and convert a panic into a typed error rather than killing the
  host app. **Switching to `abort` would silently defeat that** — there is a
  regression test (`onedoc_panic_for_test`) guarding it.
- Rust removes memory-corruption bugs but **not resource exhaustion**. A 42 KB
  ZIP that inflates to 4.5 PB will still OOM a perfectly safe program, hence
  `doc-io::limits` (§14.1).
- The safety argument only holds for code we write. C++ dependencies still need
  CFI, sandboxing and fuzzing (§14.2, §14.3).
