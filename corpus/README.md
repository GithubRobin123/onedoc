# Corpus — test documents

> **Over time this directory is worth more than the code.**
> — MASTER-PLAN.md §11

A curated set of real-world documents with golden reference renders is the
difference between a viewer that *works* and one that *mostly works*. It is
simultaneously the test suite and the requirements document.

**Start collecting on day one. It costs nothing but time.**

---

## Targets

| Milestone | Documents | Notes |
|---|---|---|
| End of Phase 0 | **200** | Every file you personally struggle to open |
| v1.0 | 1,000+ | Weighted toward the real target market |
| v2.0 | 3,000+ | Broad Office coverage |

**Weight it toward the actual market.** If India-first (decision D-025), load it
with government `.doc`, legacy `.xls`, and Indic-script documents — those are
where competitors fail and where our fidelity gets judged.

---

## Layout

```
corpus/
├─ reference/    files + golden renders. Fidelity regression (CI gate 5).
├─ fuzz/         malformed and hostile inputs. Must never crash (gate 4).
└─ perf/         the big ugly files. Budget enforcement (gate 7).
```

### `reference/`

Documents we render correctly, each with a golden PNG produced by an
authoritative renderer (Word, Acrobat, LibreOffice) for perceptual diffing.

### `fuzz/`

Deliberately broken input. Nothing here needs to *render* — it needs to **not
crash, not hang and not OOM**. Sources: truncated files, bit-flipped valid
files, ZIP bombs, XXE and billion-laughs payloads, deeply nested containers,
malformed fonts, and the public corpora (Mozilla PDF, OSS-Fuzz).

### `perf/`

The pathological cases from §15.1: a 200 MB PDF, a 1-million-row XLSX, a 2 GB
log file, a 300-page DOCX, a 5,000-page scanned PDF.

---

## Files are NOT committed

`.gitignore` excludes the blobs. Reasons: they are large, and some are
confidential.

**Committed:** `MANIFEST.toml` per directory, describing each file — its hash,
provenance, licence, what it tests, and where to obtain it.

**Stored:** shared object storage or Git LFS, synced by `tools/corpus-runner`.

> **Never commit a document you do not have the right to redistribute.** When a
> real user file reproduces a bug, either get written permission or construct a
> minimal synthetic file that triggers the same path.

---

## Manifest format

```toml
[[document]]
path      = "reference/docx/tables-merged-cells.docx"
sha256    = "…"
source    = "synthetic"          # synthetic | public-domain | licensed | user-donated
licence   = "CC0-1.0"
tests     = ["docx.tables.vertical-merge", "docx.tables.page-break"]
golden    = "reference/docx/tables-merged-cells.page1.png"
producer  = "Microsoft Word 2021"
notes     = "Vertically merged cells spanning a page break — the case we got wrong in #142."
```

`tests` entries are stable identifiers, so a fidelity regression names the
capability that broke rather than just a filename.

---

## Adding a document

1. Confirm you may redistribute it, or synthesise an equivalent.
2. Drop it in the right subdirectory.
3. Add a `MANIFEST.toml` entry — **`notes` must say what it tests and why.**
4. Generate the golden render and eyeball it against the authoritative renderer.
5. Run `cargo run -p corpus-runner -- --all --assert-no-crash`.

## Rule

**Every bug fixed gets a corpus entry.** A fix without one will regress.
