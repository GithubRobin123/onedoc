# ADR NNNN: <short imperative title>

- **Status:** Proposed | Accepted | OPEN | Superseded by NNNN
- **Date:** YYYY-MM-DD
- **Owner:** <who decides, if OPEN>
- **Deadline:** <when, if OPEN>
- **Plan reference:** `software/MASTER-PLAN.md` §N
- **Depends on:** ADR NNNN

---

## Context

What forces this decision now? What constraints are fixed and which are
genuinely in play? Include the numbers — effort, budget, platform limits — that
a reader would otherwise have to go and rediscover.

State what makes this decision *hard*. If it was easy, it does not need an ADR.

## Decision

One paragraph, stated actively. What we are doing.

## Rationale

Why this option beat the others. Lead with the single deciding factor if there
is one, then the supporting reasons. Be specific enough that a reader can
disagree with you on the merits.

## Alternatives considered

| Rejected | Reason |
|---|---|
| Option B | The specific reason, not "worse" |
| Option C | |

Give each rejected option a fair hearing. An ADR that strawmans the
alternatives is worthless a year later, when someone reasonably asks
"why didn't we just…".

## Consequences

Both directions:

- What this now commits us to.
- **What it costs us** — the accepted downsides, stated plainly.
- What becomes harder or impossible.
- Which code, gates or rules now depend on this.
- Any kill criterion or trigger that would make us revisit it.

---

## Rules

1. **Append-only.** Never delete an ADR. Mark it `Superseded by NNNN`.
2. A superseding ADR must state **what new information** changed the answer.
   "We changed our minds" is not new information.
3. `OPEN` requires a named owner, a deadline, and a statement of how it will be
   resolved. Work depending on it must not assume an outcome.
4. Record the decision when it is made, not retroactively — the value is in
   capturing the reasoning while the alternatives are still live.
