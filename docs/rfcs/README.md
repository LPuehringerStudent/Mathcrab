# Request for Comments (RFCs)

Design decisions that affect multiple crates or the public file format go through a short
RFC before implementation. This keeps parallel work packages from inventing conflicting
APIs.

## Process

1. Claim the RFC work-package issue (see [`../plan.md`](../plan.md)).
2. Copy the structure below into the assigned `NNNN-kebab-title.md` file in this directory.
3. Keep the RFC focused on **one decision**. State concrete types/schema examples and
   testable requirements; list alternatives and open questions honestly.
4. Open a PR; the coordinator/reviewers comment on the PR/issue. Once accepted, update
   `Status: accepted` and `Decided: YYYY-MM-DD` in the RFC and reference it from the
   implementation work package(s).
5. Implementation follows the accepted RFC; deviations require a follow-up RFC or an
   explicit note in the implementation issue.

## Numbering and ownership

RFCs are numbered sequentially (`0001-...`). Only the RFC work package owns its file;
nobody else edits an RFC while it is in review without the owner/coordinator agreeing in
the issue.

| RFC | Status | Issue | Summary |
|---|---|---|---|
| `0001-value-model.md` | accepted | [#7](https://github.com/LPuehringerStudent/Mathcrab/issues/7) / [#20](https://github.com/LPuehringerStudent/Mathcrab/issues/20) | Runtime value and numeric model |
| `0002-worksheet-format.md` | accepted | [#8](https://github.com/LPuehringerStudent/Mathcrab/issues/8) / [#21](https://github.com/LPuehringerStudent/Mathcrab/issues/21) | Native `.mcrab` worksheet format |
| `0003-gui-toolkit.md` | accepted | [#9](https://github.com/LPuehringerStudent/Mathcrab/issues/9) / [#22](https://github.com/LPuehringerStudent/Mathcrab/issues/22) | Desktop GUI toolkit/editor architecture |
| `0004-symbolic-engine.md` | draft | [#48](https://github.com/LPuehringerStudent/Mathcrab/issues/48) | Symbolic engine and CAS integration |

## Template

```markdown
# RFC NNNN: Title

- **Status:** draft | accepted | rejected | superseded
- **Author:** <agent id / person>
- **Created:** YYYY-MM-DD
- **Decided:** YYYY-MM-DD (when accepted)
- **Issue:** #<number>
- **Affects:** <crates / docs>

## Context
What problem exists today and why a decision is needed.

## Goals / non-goals
Bullet lists, testable where possible.

## Proposal
The concrete design: types, APIs, syntax, schema, algorithms, with examples.

## Alternatives considered
Options and why they lose.

## Compatibility, migration and impact
Breaking changes, crate dependency direction, how existing code/tests move.

## Open questions
Explicit unresolved points with recommended defaults.

## Decision
Filled when accepted (what was chosen and by whom).
```
