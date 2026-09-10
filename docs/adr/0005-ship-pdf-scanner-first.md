# ADR 0005: Ship PDF + Scanner first

- **Status:** Accepted
- **Date:** 2026-09-11
- **Plan reference:** [§5](../../software/MASTER-PLAN.md#5-the-central-strategic-decision), [§18](../../software/MASTER-PLAN.md#18-roadmap--phases), [§18.1](../../software/MASTER-PLAN.md#181-v10-mvp--the-definitive-list)

---

## Context

The product ambition is an all-in-one document suite. The instinct is to build
the Office parts first, because "Word and Excel" is how people describe the
problem.

That instinct is wrong, and following it is the most common way projects in this
category die.

The pain that actually motivated this product was *"I can't open files"* — a
**breadth-and-trust** problem, not a **feature-depth** problem (§2.1). Roughly
**90% of mobile document interactions are read-only** (§2.4).

## Decision

**v1.0 = file hub + PDF viewer/annotator + document scanner + OCR + text/CSV/images.**

Then: **v2.0** adds spreadsheet and word-processor *viewing* plus conversion.
**v3.0** adds real *editing*. Within v2.0, **spreadsheets precede the word
processor** (ADR 0031).

Office editing, PPTX, collaboration, AI, advanced PDF object editing, enterprise
administration and cloud sync are all explicitly **out of v1.0** (§18.1).

## Rationale

| | PDF + Scanner (v1.0) | Office suite |
|---|---|---|
| Effort | ~61 EM | ~130 EM more |
| Complete product on its own? | **Yes** — competes with Adobe Scan, PDF Expert, CamScanner | No |
| Matches the original pain? | **Directly** | Partially |
| Validates the foundation first? | **Yes** | — |
| Off-the-shelf engine available? | **Yes** — PDFium, free, best-in-class | No: Word layout must be built or licensed |

Four independent reasons:

1. **It is a finished, sellable product** — not a stripped preview of something
   else. That matters for morale and for revenue.
2. **~10% of the cost** of an Office suite.
3. **PDFium exists and is free** (BSD-3, Chrome-hardened). The Office path has no
   equivalent gift: the Word layout engine is ~30 EM and is the project's largest
   risk (ADR 0010, §20 R1).
4. **It de-risks everything else.** By shipping, we prove the Flutter↔Rust
   boundary, the render pipeline, the performance budgets, the store pipelines
   and the billing flow — before betting years on the hard parts.

The sequencing also puts the **build-vs-buy decision for the Word engine after a
revenue-generating product exists**, so it gets made with real data and real
money rather than optimism.

## Consequences

- **Partial XLSX viewing is deliberately excluded from v1.0.** Half-working
  spreadsheet rendering invites "it doesn't look like Excel" reviews, and that
  damages trust more than honest absence does (§18.1, §20 R3).
- Gate **G3** blocks Phase 3 until v1.0 hits a defined activation and retention
  bar in market (§21.1). If the product does not land, we fix distribution and
  positioning before writing more engine code.
- Kill criterion (§21.2): if Phases 1–2 slip past **18 months**, cut scope to
  PDF-and-scanner-only and ship.
- `core/doc-word`, `doc-sheet` and `doc-slide` stay stubs for a long time. That
  is intended, not neglect.
- The marketing wedge for v1.0 is **privacy and no-ads**, not feature count —
  every free competitor in the scanner and PDF space is ad-funded and
  cloud-dependent (§2.3).
- **Risk accepted (§20 R11):** users may not pay when free ad-funded
  alternatives exist. Mitigation is a genuinely generous free tier plus
  validating willingness-to-pay during the Phase 2 beta — *not* after launch.
