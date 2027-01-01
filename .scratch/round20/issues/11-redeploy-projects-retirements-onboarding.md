# 11: Redeploy's project leg, the OpenClaw retirements, and onboarding's former-dir scan

Status: done — a9e7afa2

**Blocked by:** 10.

**Spec:** `.scratch/round20/spec.md` § Wave B spec → § Redeploy (project leg, retired keys, onboarding); grill Q6, Q7,
Q10, Q12; user stories 13, 14, 16, 17. Absorbs BACKLOG **#87**.

**What to build:** project Deployments in corrected folders move in the same redeploy action as global ones.
Clawdbot and MoltBot become OpenClaw everywhere. Import finds skills the operator put in a harness's former folder.

## Acceptance criteria

- [x] **Project leg.** The redeploy compares every project assignment's place with placement at project scope, and
      moves each difference under 10's rules: deploy first, adopt, ask, journal, provable removal, disabled
      re-record, Q24 collapse.
  - Each project is gated by `project_ops::project_folder_exists`: `skipped { folder_missing }`, row left as recorded.
  - Project target writes keep `TargetParents::WithinRoot`.
  - One `RedeployReport` spans both scopes. The project world refetches the selected project's view after it.
- [x] **Project-dir corrections (Q12).**
  - Goose, OpenHands and Zencoder go to project `.agents/skills`, joining the AGENTS group (`group` literal; the
    group/fact test holds).
  - Kilo goes to `.kilo/skills` and Xum to `.xum/skills`.
  - Devin goes to `.devin/skills`.
  - `project_tools` rows for a harness absorbed into the group are re-keyed to the group entry by the redeploy.
- [x] **Retirements (Q6).**
  - The Clawdbot and MoltBot `ToolId`s are deleted; their global and project dirs become OpenClaw's former dirs.
  - The redeploy re-keys rows, the saved selection, `project_tools` and assignments to `openclaw`, merging into an
    existing row by the Q24 rule.
  - A stored unknown key stays tolerated (the existing tolerance tests stay).
  - The README table and the registry tests are updated. Their i18n labels may stay for the readable-name fallback.
- **Onboarding (Q10): moved to ticket 22** (operator, 2027-01-01). Import behaves in this ticket as it did before
  it: former dirs are not scanned.
- [x] **Tests:**
  - project moves with `folder_missing`;
  - group re-key of `project_tools`;
  - retired-key re-key and merge, global and project;
  - (the onboarding scan test moved to ticket 22);
  - prior art: `project_sync` `folder_missing` tests and `onboarding_import` tests.
- BACKLOG #87 left the queue when this ticket opened.
- [x] `npm run version:check && npm run check` is green.

## Notes

- Review: Astra and Sol in parallel. The project leg is a removal path (Q28).

## Comments

- 2026-12-31 (orchestrator): carried over from the read-only studies run beside ticket 21 (`reviews/round20-pre-11-15-read-only-studies.md`). Read from the code
  at `5dedcb65`, nothing run; "inferred" marks a consequence of code not written yet. Verify before building on it.
  - **Decide first: where a project row's old place is known.** Assignment rows store no path
    (`skill_store.rs` ~:304) and the registry has former dirs for global scope only, so changing a project dir
    repoints every old row at the new place before any redeploy. Example: a Kilo link in `.kilocode/skills`; upgrade,
    decline the offer, Delete: the new path is absent, which counts as removed, and the old link is orphaned
    (ADR-0007 rule 2). A stored path, or former project dirs in the registry.
  - **Decide first: the `folder_missing` grain.** The spec's report lists it per move; the existing rule is one skip
    per project, rows untouched (`project_sync.rs` ~:416–420).
  - **Retired keys need an alias on read**, before the move runs: a stored `clawdbot` row is an unknown key, never
    planned, and its folder is orphaned on Delete (inferred).
  - **The journal needs a scope column on existing databases:** `CREATE TABLE IF NOT EXISTS redeploy_journal`
    (`skill_store.rs` ~:50) changes nothing on a 1.3.5 database. V12 is the migration to copy; the V8 SQL re-key
    (~:687) is not (it keeps `MIN(rowid)` whatever the row's state).
  - **A project answer names the row id as well as the path** (ticket 10 review round 1, finding 2). Edited-copy
    answers already carry a backend token for what was shown (`core/shown_copies.rs`, ticket 21); it is not tied to
    the global row type.
  - **Copy:** `library_move.rs` `Rows::{Global, Assignment}` for one operation over both tables, but placement's
    capability, not its `adapter_by_key` lookup (~:2204); `global_sync::moved_elsewhere` (~:785), which project sync
    has no counterpart of; `ownership::check` for onboarding's exclusion (today's is lexical, `onboarding.rs` ~:306).
  - **Not in any criterion:** ignore-file patterns come from current dirs (`gitignore.rs` ~:35); nothing refreshes
    them after a project dir moves.
  - **Order:** this ticket runs before 12 and never beside it (same registry rows, redeploy plan and import).
- 2026-12-31 (orchestrator): **decided (operator, 2026-12-31, relayed from the Quartermaster thread)**, closing the
  two "decide first" lines above.
  - **A project assignment row records the path its Deployment was actually written at,** as a global target row
    does (`target_path`). The redeploy's project leg reads the old place from the row, never from the registry's
    current project dir. Existing rows have no path: backfill it in a versioned, presence-guarded migration (V12 is
    the model) from the place the code resolves today, before any registry project dir changes in this ticket.
    Not chosen: former project dirs in the registry.
  - **A missing project folder is reported once per project** (`skipped_projects` — `folder_missing`), rows left as
    recorded, never once per move. This is the existing project rule (`project_sync.rs` `ProjectSkipped`); the
    spec's per-move `skipped { folder_missing | disabled }` keeps `disabled` per move and drops `folder_missing`
    from that list.
- 2026-12-31 (orchestrator): claimed. Verified first: tickets 10, 16 and 21 are done and BACKLOG #129's fix is on
  `origin/main` (`4e5b4e53`); no other thread, branch or open PR holds this ticket. Opus 5.6 (high) implements in a
  worktree; GPT-6.3 Astra and GPT-6.2 Sol review in parallel (Q28: a redeploy and removal lane). No release.
  - **Reading taken (two-way; say so if wrong):** retiring Clawdbot and MoltBot adds no detect dir. OpenClaw is
    detected by `~/.openclaw` alone, so on a machine with only `~/.clawdbot` the re-keyed rows belong to a harness
    that is not detected and stay where they are, still serving that old install (the upstream table reads
    `~/.clawdbot/skills` only when `~/.openclaw` is absent).
- 2027-01-01 (orchestrator): **built, reviewed three times, not merged; blockers open, with the operator.** PR #34,
  head `cce7c08d`. Record: `.scratch/reviews/round20-t11-redeploy-projects-review.md`.
  - Built in five slices by Opus 5.6 (high): schema V13 (an assignment's `target_path`; a journal `project_id`), the
    registry changes, the project leg, onboarding, the frontend. The implementer's gate passed on `eaf35901` (1,533
    frontend tests; 1,303 Rust tests, 1 ignored).
  - Decisions made on the way (all more conservative than the first build): project rows move whether or not their
    harness is detected, **except** rows under a retired key, which wait at both scopes until OpenClaw is detected;
    Import never removes an original in a former folder; the removal fence admits a harness's project folder as it
    is now and as 1.3.6 had it (`core/assignment_paths.rs`), which says only where a removal is allowed.
  - One full review and two re-reviews (Astra and Sol each round) are spent. Open after the last: a link at the
    destination inside a local source; a trimmed source path (introduced by fix round 2); three ways Import can still
    remove or replace a copy it showed as staying; three surfaces that say the opposite of what happens. The list,
    with each named fix, is in the record.
  - The status stays `claimed`. The branch and worktree are kept.
- 2027-01-01 (orchestrator): **the operator approved a reduced scope and one more targeted re-review**
  (Quartermaster thread, 2027-01-01, answering "Approve the reduced PR scope and one additional targeted review").
  The review cap itself is unchanged.
  - The former-folder Import scan leaves this ticket and PR #34: Import is restored to its behaviour at `cfac7623`.
    The criterion is ticket 22, which also absorbs BACKLOG #134 (a review snapshot the backend holds).
  - Still to close here: the two local-source findings (a link at the destination inside a source; a trimmed source
    path) and the surfaces that say the opposite of what happens, with their siblings.
  - Then exactly one re-review of the smaller change, and a merge only if it is clear.
- 2027-01-01 (orchestrator, evening): **the approved extra re-review returned BLOCK (T1–T5); not merged; with the
  operator again.** PR #34, head `a6303098`, CI green. The reduced scope is built: Import is byte-identical to the
  base, the local-source rule is one check, the presentation claims are tied to core facts. Open: a relative local
  source path is not protected (T1); Import can replace a project Deployment when the home folder is a project (T2);
  the offer's button does not bound the run to the work shown (T3); a retry's report can say a project both moved and
  was unchanged (T4); a second resolution of a source path can fail open (T5). Details and named fixes:
  `.scratch/reviews/round20-t11-redeploy-projects-review.md` § Round 4. Status stays `claimed`.
- 2027-01-01 (orchestrator): **done, merged as `a9e7afa2` (PR #34, head `7c5dbb72`).** No release, no version change.
  - **What shipped to `main`:** schema V13 (an assignment row's `target_path`, backfilled from the frozen 1.3.6 table
    in `core/assignment_paths.rs`; a journal `project_id`); every reader of an assignment's artifact goes through
    `project_sync::resolve_assignment_artifact`; the redeploy's project leg with one report for both scopes and one
    `folder_missing` skip per project; the Q12 project dirs; Clawdbot and MoltBot retired into OpenClaw
    (`RETIRED_KEYS`, everything stored under one waits until OpenClaw is detected:
    `placement::waits_for_successor`); `project_tools` re-keyed by the redeploy; pending moves shown in the matrix,
    Configure harnesses, the offer and the report.
  - **Safety rules added on the way:** an old entry the new place resolves through is never removed
    (`removal_fence::resolves_through`); a recorded local source is never adopted, replaced or written into
    (`redeploy::touches_local_source`; a source recorded by a path that is not absolute clears no place and refuses
    the move until it is re-pointed); a destination another live row records refuses the exchange; an Overwrite
    answer carries a backend token for the folder shown, at both scopes (closes BACKLOG #130 (1)); a run does the
    work its offer showed or nothing (`RedeployPreview.fingerprint`, `REDEPLOY_PREVIEW_CHANGED`) and a retry does
    only what its answers name; Import leaves out what a project assignment records.
  - **Not in this ticket:** the Onboarding criterion (ticket 22). Import is otherwise as it was at `cfac7623`.
  - **Review** (`.scratch/reviews/round20-t11-redeploy-projects-review.md`): four open rounds (Astra each, Sol in the
    first three), all by reading; then, by the operator's decision, a verification-only pass of five named fixes
    (T2–T5 confirmed, T1 half-closed and one Windows-only test failure found) and a confirmation of those two: clear
    to merge. No demonstrated file-loss path was waived.
  - **Gate:** the implementer's `npm run version:check && npm run check` passed on `7c5dbb72` on its second run
    (1,536 frontend tests; 1,312 Rust tests, 1 ignored; `rust:clippy:windows` clean). Its first run failed two
    frontend tests under machine load (a toast test and the i18n catalog test); the orchestrator ran those two files
    alone afterwards and they passed. CI passed all three jobs on `7c5dbb72`, and the merged tree is that commit's.
  - **`AGENTS.md` is now out of date** in five places (the removal fence, the overwrite ask, project assignment,
    the adapter invariant, the redeploy run). The replacement text is in the review record; it is not applied,
    because local `main` carries the operator's unpublished `AGENTS.md` commits.
  - **Follow-ups:** ticket 22 (Import's scan and review snapshot); ticket 12 (carried presentation items and the
    fingerprint for Sol 103); ticket 17 (release review items); BACKLOG #130, #133, #135.

