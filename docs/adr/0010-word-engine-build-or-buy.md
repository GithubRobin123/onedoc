# ADR 0010: Word layout engine — build or buy

- **Status:** **OPEN** — deliberately unresolved
- **Date opened:** 2026-09-11
- **Owner:** Tech lead
- **Deadline:** End of Phase 0
- **Resolved by:** Spike **S3**
- **Plan reference:** [§12.7](../../software/MASTER-PLAN.md#127-word-processor-module--30-em-viewer-12--editor-18--phase-4), [§20 R1](../../software/MASTER-PLAN.md#20-risk-register), [Appendix C.1](../../software/MASTER-PLAN.md#c1-the-four-de-risking-spikes)

---

## Context

This is the **largest single cost centre and the largest single risk in the
project**: roughly **30 engineer-months**, versus ~61 for the whole of v1.0.

DOCX is not a page description; it is a *flow* description. Drawing page 1
requires a real layout engine:

- font resolution and metric-compatible substitution (Calibri → Carlito,
  Cambria → Caladea — get this wrong and page counts change);
- shaping via HarfBuzz: ligatures, kerning, Indic reordering, Arabic joining, CJK;
- line breaking per Unicode UAX #14, plus hyphenation dictionaries;
- the docDefaults → style → direct-formatting cascade, including linked and
  conditional table styles;
- tables: nested, horizontally *and vertically* merged cells, auto-fit width
  algorithms, cells spanning pages, repeating header rows;
- floating objects with anchoring and wrap modes (square, tight, through,
  top-and-bottom) and z-order;
- sections with differing page sizes mid-document, columns, first-page/odd/even
  headers;
- **footnotes that change pagination, sometimes recursively**;
- fields: page numbers, cross-references, TOC, dates;
- multi-level numbering with restart rules — Word's numbering model is
  notoriously intricate;
- tracked changes, comments, OMML equations, DrawingML shapes.

Each clause above is weeks of work. Microsoft has had thousands of engineers on
this since 1983. **§20 R1 records "Word layout engine consumes the project" as
the classic failure mode for products in this category**, at High probability
and Critical impact.

Deciding this on instinct is precisely how that risk materialises. Hence: open.

## Decision

**Deferred.** No commitment either way until spike **S3** reports.

### Spike S3

> Render one hard DOCX — tables + floats + Devanagari + footnotes — and diff the
> output against Word's own rendering.
>
> **Pass criterion:** an honest visual diff report. There is no numeric
> threshold, because the deliverable is a judgement: *can this team close this
> gap in the budgeted time?*

If the gap looks brutal, that is not a failure of the spike. **That is the spike
succeeding** — it is the signal to buy rather than build, delivered before the
money is spent instead of eighteen months into it.

## Options

### A. Build

- **Cost:** ~30 EM (12 viewer + 18 editor), staged per §12.7.
- **Requires** hiring a text-layout and typography specialist — the hardest hire
  in the project (§19.2, §20 R6). Budget 4–6 months to find one.
- **For:** no per-seat licence cost; full control; the engine becomes a genuine
  competitive asset; no vendor can change terms on us.
- **Against:** the largest schedule risk in the project; fidelity is judged
  against Word, and "almost right" reads as broken (§20 R3).

### B. Buy

Licence a commercial engine — Syncfusion, DevExpress or Aspose — at roughly
$3–15k per year depending on team size.

- **For:** converts a 30 EM engineering risk into a predictable annual cost;
  ships years earlier; these products already handle DOCX, XLSX, PPTX and PDF.
- **Against:** our core competence is rented; per-seat costs scale with team
  size; we inherit their bugs and their release cadence; a licence change or
  acquisition becomes an existential dependency.
- **Note:** verify current Flutter/Rust-compatible coverage before relying on
  it — much of this ecosystem is .NET-first (§6.3).

### C. Reading view only, permanently

Ship Step 1 of §12.7 (text + basic structure, reflowed, no pagination) and never
build the paginated engine.

- **For:** ~2 EM instead of 30. And for **user #1** — the person reading a DOCX
  on a phone, which is ~90% of mobile document interactions (§2.4) — a good
  reflowed reading view is genuinely *better* than a faithful page view.
- **Against:** no printing fidelity, no desktop-credible page view, no editing.
- **This option is seriously underrated** and should not be dismissed. Fidelity
  matters mostly on desktop and for print.

## Consequences

- **Nothing may assume an outcome.** `core/doc-word` stays a stub through
  Phase 0–3; no dependency, schema or UI may be designed as though the answer
  were known.
- The **hiring search starts in Phase 0, not Phase 4** — the ability to hire the
  typography specialist is a direct *input* to this decision, not a consequence
  of it.
- The kill criterion is pre-agreed (§21.2): if the Word engine exceeds **1.5× its
  EM budget**, stop and switch to buy, or cut to reading-view-only permanently.
- Whichever way this resolves, **§12.7's staged sequencing still applies**: ship
  the reading view as soon as it works, well before pagination.

## Recommendation on record

The master plan's own view (§6.3): *"build v1.0 on Flutter + Rust + PDFium — the
foundation needs nothing off-the-shelf — then licence a commercial engine for
DOCX/XLSX/PPTX rather than writing a Word layout engine. This keeps your
foundation free and your hardest problem purchasable."*

That is a recommendation, not this ADR's decision. **S3 decides.**
