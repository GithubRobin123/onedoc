# Architecture Decision Records

Practice mandated by [`software/MASTER-PLAN.md` §16.2](../../software/MASTER-PLAN.md#162-decision-records-adr).

**Append-only.** A superseded ADR is marked `Superseded by NNNN` and never
deleted — the reasoning is more valuable than a clean list, and keeping it stops
the same argument being re-litigated a year later.

Statuses: `Proposed` → `Accepted` → `Superseded by NNNN`, or **`OPEN`** for a
decision deliberately deferred, with an owner and a deadline.

Use [`TEMPLATE.md`](TEMPLATE.md) for new records.

---

## Index

| ADR | Title | Status |
|---|---|---|
| [0001](../../software/MASTER-PLAN.md#appendix-a--decision-log) | Split the system into a portable core and a thin UI shell | Accepted |
| [**0002**](0002-core-language-rust.md) | **Core language is Rust** | Accepted |
| [0003](../../software/MASTER-PLAN.md#appendix-a--decision-log) | UI shell is Flutter | Accepted |
| [0004](../../software/MASTER-PLAN.md#appendix-a--decision-log) | PDF engine is PDFium | Accepted |
| [**0005**](0005-ship-pdf-scanner-first.md) | **Ship PDF + Scanner first** | Accepted |
| [0006](../../software/MASTER-PLAN.md#appendix-a--decision-log) | Use platform scanner and OCR SDKs | Accepted |
| [0007](../../software/MASTER-PLAN.md#appendix-a--decision-log) | OCR is on-device only | Accepted |
| [0008](../../software/MASTER-PLAN.md#appendix-a--decision-log) | No ads, no account, no upload | Accepted |
| [0009](../../software/MASTER-PLAN.md#appendix-a--decision-log) | One-time purchase, not subscription | Accepted |
| [**0010**](0010-word-engine-build-or-buy.md) | **Word layout engine: build or buy** | **OPEN** |
| [0011](../../software/MASTER-PLAN.md#appendix-b--licence-policy) | Permissive licences only, enforced in CI | Accepted |
| [0012](../../software/MASTER-PLAN.md#appendix-a--decision-log) | Linux and Web allowed architecturally, not shipped in v1 | Accepted |
| [0013](../../software/MASTER-PLAN.md#appendix-a--decision-log) | No macro or VBA execution, ever | Accepted |
| [0014](../../software/MASTER-PLAN.md#appendix-a--decision-log) | No real-time collaborative editing | Accepted |
| [0015](../../software/MASTER-PLAN.md#8-the-unified-document-ir) | Unified Document IR with three pagination models | Accepted |
| [0016](../../software/MASTER-PLAN.md#10-data-ownership--storage) | Single writer per SQLite database | Accepted |
| [0017](../../software/MASTER-PLAN.md#11-repository-structure) | Monorepo | Accepted |
| [0018](../../software/MASTER-PLAN.md#62-backend--phase-5-only) | Backend is TypeScript/NestJS, Phase 5 only | Accepted |
| [0019](../../software/MASTER-PLAN.md#10-data-ownership--storage) | Content-hash (BLAKE3) document identity | Accepted |
| [0020](../../software/MASTER-PLAN.md#131-sync-design) | Sync uses stable IDs and immutable versions | Accepted |
| [0021](../../software/MASTER-PLAN.md#162-decision-records-adr) | ADRs are mandatory and append-only | Accepted |
| [0022](../../software/MASTER-PLAN.md#153-round-trip-safety--the-mechanism-behind-never-corrupt) | Verify every save by re-reading it | Accepted |
| [0023](../../software/MASTER-PLAN.md#17-testing--quality-strategy) | Golden-image render diffing in CI from Phase 1 | Accepted |
| [0024](../../software/MASTER-PLAN.md#22-open-decisions) | Product name and package identifiers | **OPEN** |
| [0025](../../software/MASTER-PLAN.md#22-open-decisions) | Primary market and geography | **OPEN** |
| [0026](../../software/MASTER-PLAN.md#22-open-decisions) | Cloud sync phase | **OPEN** |
| [0027](../../software/MASTER-PLAN.md#144-privacy-commitments-marketed-therefore-binding) | Telemetry is opt-in | Accepted |
| [0028](../../software/MASTER-PLAN.md#22-open-decisions) | Per-format compatibility targets | **OPEN** |
| [0029](../../software/MASTER-PLAN.md#22-open-decisions) | Enterprise and MDM scope | **OPEN** |
| [0030](../../software/MASTER-PLAN.md#22-open-decisions) | Accessibility and regulatory obligations | **OPEN** |
| [0031](../../software/MASTER-PLAN.md#18-roadmap--phases) | Spreadsheet module precedes the word processor | Accepted |
| [0032](../../software/MASTER-PLAN.md#64-minimum-supported-platforms) | Minimum supported OS versions | Accepted |
| [0033](../../software/MASTER-PLAN.md#168-release-strategy) | Release path and staged rollout | Accepted |

### On the linked entries

The three ADRs in **bold** are written out in full here, because they carry the
most consequence: the irreversible core-language choice, the sequencing decision
that shapes the whole roadmap, and the one decision left deliberately open.

The remaining entries currently link to the corresponding section of the master
plan, which holds their context, rationale and rejected alternatives in full.
**Expand each into a standalone ADR as its area of the code is first touched** —
that is when a contributor needs it, and when there is real implementation
experience to record in *Consequences*.

---

## Open decisions

Seven records are unresolved. Two of them change the plan materially:

| ADR | Why it matters | Resolved by |
|---|---|---|
| **0010** — Word engine build vs buy | ~30 engineer-months and the project's largest single risk | Spike **S3** |
| **0025** — Primary market | India-first moves legacy `.doc`/`.xls` to Phase 2, makes Indic shaping a Phase 1 requirement, and changes pricing | Product owner |

Work that depends on an OPEN decision must not assume an outcome.
