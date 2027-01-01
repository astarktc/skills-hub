# Round 20 t11 — the redeploy's project leg, the OpenClaw retirements, onboarding's former-dir scan: review

- **PR:** #34 (`t3/round20-t11-redeploy-project-leg`), **merged as `a9e7afa2`** (head `7c5dbb72`).
- **Implemented by:** Opus 5.6 (high), in a worktree, from `origin/main` `cfac7623`.
- **Reviewers:** GPT-6.3 Astra (high) on removal safety, the migration, the journal and answers; GPT-6.2 Sol (high) on
  the criteria, report truth, the wire, the frontend and the fixture (Q28). A fresh reader each round, reading only:
  no reviewer ran the gate or a test, except one Sol probe of a presentation fold.
- **State:** merged 2027-01-01 after four open review rounds and, by the operator's decision, a verification-only
  pass and a confirmation. Nothing was released; no version changed.

## What held up in every round

The stored path on assignment rows, schema V13 and its backfill, the frozen 1.3.6 table (Sol checked it against the
`v1.3.6` tag), one `folder_missing` skip per project, `WithinRoot` writes, the group re-key of `project_tools`, and
ticket 12's global moves staying out.

## Round 1 — `c3877255`: Astra BLOCK, Sol fix-then-ship

- **Astra 1–6 (P1):** an adopted link that resolves through the old link left the skill missing; a move could adopt the
  operator's own local source (OpenClaw's project folder is a plain `skills/`); an Overwrite could replace a live
  Deployment another row records; an Overwrite answer was not bound to the folder shown (BACKLOG #130 (1), now at
  project scope); Import could remove another harness's only copy through an aliased former folder; Import could
  remove an original the review never showed. **7–8 (P2):** a pending legacy harness was invisible in Configure
  harnesses; the scan dropped failed identity reads.
- **Sol 101–108:** Import's removal was undisclosed; a retirement moved a project Deployment its still-installed
  predecessor reads; pending moves were not visible or finishable; the offer and report overstated moves; project
  identity was lost in some lines; fixture gaps.

## Fix round 1 — `eedc14a3`, `db4ac928`, `67d593f1`

Resolution-chain check before removing an old entry; local sources never adopted or replaced; a destination another
live row records refuses the exchange; occupied answers carry a backend token (`core/shown_copies.rs`, both scopes);
Import's removal of former-folder originals taken out (orchestrator's decision); retired keys wait for the successor
(orchestrator's decision, reversing a pre-review instruction); pending state in the matrix, Configure harnesses, the
offer and the report.

## Round 2 — `67d593f1`: Astra BLOCK, Sol fix-then-ship

- **Closed:** Astra 1, 3, 4, 8.
- **Open:** a first write into an empty place inside a local source skipped the check (2); the deploy batch could
  still replace a copy shown as staying, and a copy could be reclassified while the review was open (5, 6); dropping
  one awaiting harness removed rows another used (7).
- **New, from the retired-key rule added in fix round 1:** startup removed a retired harness's old artifact after its
  successor disappeared (N1, P1); assignment status and a Settings save ignored the rule (N2, N3).
- **Sol N101–N109:** the same Import gap, and surfaces describing work the backend will not do.

## Fix round 2 — `5ba405e8` … `eaf35901`, then `cce7c08d`

The local-source check before a first write; `ImportSelection.staying` and `onboarding_import::Kept` (what the review
showed as staying is never removed or replaced; its harness is skipped with `DESTINATION_KEPT`); Configure harnesses
keeps rows another awaiting harness uses; one predicate, `placement::waits_for_successor`, for the journal,
assignment, the re-keys and Configure; the presentation items. `cce7c08d` (orchestrator) gates one Unix-only
assertion that failed CI's `rust-windows` job.

## Round 3, the last — `eaf35901`: Astra fix-then-ship (2, 5, 6, M1), Sol BLOCK (N101, N104, M101, M102)

**Closed:** Astra 7, N1, N2, N3; Sol N102, N107, N108, N109.

**Open, removal safety:**

- **Astra 2 (P1).** A destination that is a **link** hides where it lives: a link inside a recorded local source that
  points at the Library copy is judged ours, skips the local-source check and is adopted; a later Delete unlinks the
  operator's entry. A foreign link pointing outside lets an answered Overwrite stage inside the source
  (`redeploy.rs` ~1907–1916, ~1987–2005, ~2328–2335). Fix named: check the physical location of the destination's
  **parent** as well, before the link exemption and before staging.
- **Astra M1 (P1), introduced by fix round 2.** Every recorded source now passes through `expand_home_path_in`, which
  trims: a local source whose folder name ends in a space is looked up under another name and can be adopted
  (`redeploy.rs` ~2341–2349). Fix named: keep absolute persisted paths byte for byte.
- **Astra 5 (P1).** `Kept` protects an entry, not what removing a **containing** folder takes with it: a former folder
  linked into a nested bundle lets Import remove the bundle recursively, the kept directory included
  (`onboarding_import.rs` ~171–183, ~606, ~821). And the answered-overwrite retry is part of the same import action
  but checks only the asked path's spelling: if the two folders are consolidated while the ask is open, the retry
  replaces the kept copy (`useImportReview.ts` ~182–201; `global_sync.rs` ~892–908).
- **Astra 6 (P1).** The review sends a kept copy's spelling, not the identity seen at review: a former folder renamed
  to the current one while the review is open turns the copy into a removable current original.
- **Sol N101 (P1).** A kept former-folder **link** whose target is a current original: the original is removed by the
  ordinary rule and the link dangles, while the result says the copy stays.

**Open, a surface saying the opposite of what happens (Sol, P2 but blocking under the round's bar):**

- **M101.** With a record update and a journal entry and no moves, Settings says "Only those records change; nothing
  moves" while the same button settles an old copy (`redeployPresentation.ts` ~72–81). Proven by running the fold.
- **M102.** A record-only project settlement says the copy "stays at {path}" without checking one is there
  (`redeploy.rs` ~1358–1374; `resources.ts` ~2116).
- **N104.** A waiting Deployment whose old copy is missing reads "the copy there is gone — still at …", and the legend
  calls the waiting mark "deployed".

**Carried, not blocking (Sol):** Bulk Assign against the matrix for a missing-but-waiting old copy; the record-only
Configure badge's wording; "interrupted work" for journal counts; a recovery step for an unreadable kept destination;
the fixture's scan scope for a retired selection (M103); `HarnessRekey` through the project shim; a catalog check for
the dynamic Import action keys; the `CONTEXT.md` and `AGENTS.md` wording corrections in its report.

## Reduced scope (operator, 2027-01-01) — `38b2a084` … `a6303098`

The operator approved taking the former-folder Import scan out (now ticket 22, absorbing BACKLOG #134) and exactly one
more targeted re-review. Import is byte-identical to `cfac7623` again in `onboarding.rs`, `onboarding_import.rs`,
their tests, `global_sync.rs`, `importReview.ts`, `useImportReview.ts` and the Import components. The local-source
rule became one check, `redeploy::touches_local_source`, asked once per kind of action (claim, write, remove). Every
string the ticket added that claims a copy is present, moved or kept was tied to a core fact or reworded; the offer
and Settings line are defined for all 16 combinations of moves, records, journal work and blocked items. Implementer's
gate on `a6303098`: 1,529 frontend tests; 1,300 Rust tests, 1 ignored. CI passed all three jobs on `a6303098`.

## Round 4, the one approved — `a6303098`: Astra BLOCK (T1–T5)

By reading; the reviewer's one probe command failed to run. **Held:** the Import revert; the round-3 local-source
reproductions (the hand-made link, the trailing space); the 16 combinations; every earlier safeguard (nothing the
head removes, replaces or adopts that `eaf35901` refused).

- **T1 (P1).** `local_sources()` drops a recorded source whose path is relative and does not start with `~`. Re-point
  accepts and stores such a path as typed (`repoint.rs` ~137–146; `RepointModal.tsx` ~149–152), and Update reads it
  against the working directory. With the app started in a skills repository that is also a project, the redeploy
  can adopt the source as a Deployment and a later Delete removes it. Fix named: resolve it as Update does, or refuse
  as `useUnknown`; store new local paths absolute at admission.
- **T2 (P1).** Import's restored exclusion covers global targets only. With the home folder registered as a project,
  the corrected registry puts Kilo's and Xum's project copies in their current global folders, so Import lists a
  project Deployment as unmanaged and a managed-name Replace removes and redeploys it, leaving the project row
  unsettled. Goose joining `.agents/skills` adds another instance. Fix named: leave live project assignment artifacts
  out of Import's candidates and guard the replacement destination, by recorded path and physical identity.
- **T3 (P1).** The offer's button does not bound the run to the work shown: the command plans everything available
  at run time. A records-only offer ("nothing moves") accepted after a volume is mounted or a successor becomes
  detected moves and removes files. Fix named: bind the run to the offered work, or refuse and refresh under the
  guard when the plan differs; both surfaces and the answered retry.
- **T4 (P2, blocking under the screen-truth bar).** `mergeRedeployRetry` keeps the first pass's missing-project skip
  when the retry then moved that project's Deployments: the report says both "moved" and "unchanged"
  (`overwriteAsk.ts` ~552–600).
- **T5 (P1).** `LocalSource::placed()` resolves the source twice; `Lineage::of()` treats any resolution error as an
  absent level. A transient failure on the second resolution makes the containment check false, and the hand-made
  link inside a source is adopted (`redeploy.rs` ~2398–2438, ~2466–2483; `removal_fence.rs` ~815–839). Fix named:
  build the lineage from the resolution already obtained; only established absence uses the missing-ancestor
  fallback.

**Carried, not blocking:** the matrix attributing a folder's fault to the wrong row's path; Bulk Assign's Disabled
precedence against the matrix in mixed folders; "Finish now" counted for journal entries that cannot progress; a
source refusal that is offered again on every run; the cost of rebuilding the pending plan per assignment and
reloading sources per touch; an occupied answer whose changed occupant is adoptable is adopted without consulting the
token (unchanged from `eaf35901`); `CONTEXT.md` (relative sources; a failed removal is dropped from the journal, not
kept).

**Result:** not clear, so not merged. The change is with the operator again.

## The pattern

Each fix round closed what it was given, and the next review found the sibling. Two rules produced every remaining
removal blocker: "a local source is never adopted" (links, then an empty place, then a link leaf and a trimmed path),
and "a copy Import showed in a former folder stays" (removal, then the deploy batch and reclassification, then
containment, the retry and a moved original). The second rule exists only because this ticket made Import scan former
folders (Q10). The redeploy's project leg itself has had no open removal finding since round 2 except through those
two rules.

## Gate

The implementer reports `npm run version:check && npm run check` passing on `eaf35901` (1,533 frontend tests; 1,303
Rust tests, 1 ignored; `rust:clippy:windows` clean). CI on `eaf35901`: `web` and `rust` passed; `rust-windows` failed
one test, `an_unreadable_entry_counts_as_one_that_stays`, on an assertion that assumes Unix's error for a path under
a file. `cce7c08d` gates that assertion; CI on it had not reported when this was written.

## Found on the way, not this ticket's (BACKLOG #133–#135)

An explicit Overwrite on an ordinary project assign can replace a local source folder with a link; Import's "remove
the other copies" acts on the group as it is at import time, not as the review showed it (current folders, true at
the base); nothing refreshes a project's ignore patterns after a move; by reading, a schema version 1–3 database
cannot upgrade (V4 creates `content_hash`, V5 adds it again).

## After round 4: what four rounds show

Blocking findings per round: 6 + 2, then 5 + 1, then 4 + 4, then 5 on the reduced scope. Each round's were real
sequences by reading, none reproduced by running, and each needed a more particular setup than the round before (a
transient failure between two resolutions of one path; a relative source path with the app started in that
repository; a volume mounted while an offer is open). Three of round 4's five are not in the project leg's own
logic: T1 and T5 are the local-source rule again, which only the redeploy enforces (BACKLOG #133 is the same rule for
project sync and the global batch), and T2 is Import meeting a registry correction. T3 is a property of the redeploy
since ticket 10 (the run plans at run time) that the new "records only" wording turned into a false promise; ticket
12 already carries an opaque work fingerprint for the offer (Sol 103) and the spec names a typed refusal for "the
preview changed under the confirmation".

## Fixes T1–T5 (operator, 2027-01-01: fix the five, demonstrate each, one verification-only review, merge when clear)

`1fbcce48`, `6ec2c8a0`. T1: a relative recorded source is read from the folder the app runs in, as Update reads it;
Re-point and Add store a typed relative folder by its full path. T2: Import's scan leaves out what a live project
assignment records (`onboarding::ProjectDeployments`), with one guard on deploying and one on removing; the Claude
Code case was already exposed at the base and is covered too. T3: `RedeployPreview.fingerprint` goes back in
`RedeployRequest::Offered` and is compared under the guard (`REDEPLOY_PREVIEW_CHANGED`: nothing done, the offer
refreshes); the answered retry does only what its answers name. T4: a project's skip is dropped from the merged
report when the retry settled work for it. T5: the source check uses one resolution; only "not found" is absent.
Each core failure was shown red on the old code; T4's by restoring the old line.

## Verification-only review — `6ec2c8a0`: Astra, not clear

T2–T5 fixed and demonstrated. **T1 half-closed:** a legacy relative source resolving to a **different existing**
folder (the app started from another checkout) was taken as the source, so the original could be adopted and later
removed on Unassign. One new test could not pass on Windows (it needs a successful Overwrite; Windows refuses every
replacement), which CI's `rust-windows` job confirmed (1 failure of 1,149). The four items the author declared open
were classified: none is a demonstrated file-loss path in the code these fixes touch.

## The last fix and its confirmation — `7c5dbb72`: Astra, clear to merge

A source recorded by a path that is not absolute (including one starting with `~`) clears no place: a positive match
is `localSource`, anything else `useUnknown` with nothing touched; the refusal names the skill and the remedy
(`DESTINATION_REFUSED.relativeSourceOf`); a journal step that meets it waits and finishes after the re-point
(`JournalOutcome.error`). The Windows test asserts the refusal Windows gives. The confirmation found both items
fixed and demonstrated and no file-loss path in the commit. CI passed all three jobs on `7c5dbb72`.

## Recorded for later (classified by the verification review)

- **Ticket 17 (release review):** an ordinary global deploy can replace an identical project copy at the same place
  through same-content replacement when the home folder is a project (reachable at the base for Claude Code; now
  also Kilo and Xum).
- **Ticket 22:** Import can remove an identical original that **contains** a project's Deployment; an Import
  overwrite answer runs as an ordinary deploy and does not pass Import's new guard.
- **BACKLOG #130:** `redeploy::protected` and `overlapping_deployment` still read a place with the permissive
  `Place::of`, where a failed read looks like absence; no ordinary-use loss could be constructed, since
  `resolves_through` and the entry-identity checks also guard that path.
- **BACKLOG #133:** only the redeploy enforces the local-source rule; a write can land exactly where a recorded
  absolute source used to be.
- **Ticket 12:** the round 4 carried items (the matrix attributing a folder's fault to the wrong row's path; Bulk
  Assign's Disabled precedence in mixed folders; "Finish now" for journal steps that cannot progress; a source
  refusal offered again on every run without warning in the preview; the cost of rebuilding the pending plan per
  assignment and reloading sources per touch; an occupied answer whose changed occupant is adoptable).

## `AGENTS.md` replacement text (not applied)

- **Removal fence:** "`artifact_removal` claims each row's managed skills folders: those of the row's harness and of
  the folder it describes, current and historical (`placement::managed_global_dirs`; for an assignment
  `placement::managed_project_dirs`, now and in 1.3.6). When neither lookup supplies a managed directory, use the
  managed registry set of that scope. The claim only says where a removal is allowed; the recorded path locates the
  artifact."
- **Overwrite ask:** "A mismatch (the resolved destination or the recorded path changed) is a stale answer. A
  redeploy's **Overwrite** also returns the token issued for its question (`core/shown_copies.rs`) and applies only
  while the entry's physical identity and its contents (a folder's Content identity) are what was shown; Keep needs
  no token. An edited-copy answer, Delete or Leave, binds the scope, the journal entry (or the moved row when asked
  ahead), the path and the shown-entry token."
- **Project assignment:** "Bulk Assign returns `redeploy_pending { path }` when a redeploy would move the folder's
  Deployment and no row of it is recorded in place (`redeploy::pending_in_project`, which the matrix reads too);
  `path` is the recorded one, whether or not a copy is there. Re-sync uses the recorded path; a NULL path uses the
  current adapter and name, not the 1.3.6 table."
- **New adapter:** "A corrected project dir needs no registry fact: a row's `target_path` says where it is.
  `core/assignment_paths.rs` is the frozen 1.3.6 table for the V13 backfill and the removal claim. A later correction
  must keep the intermediate managed directory admissible. A retired key goes in `RETIRED_KEYS`. Automatic retirement
  planning, re-keying and journal settlement wait for the successor (`placement::waits_for_successor`); explicit
  removal and configuration still act under the stored key."
- **Redeploy run (new):** "A redeploy does the work its offer showed or nothing: `RedeployPreview.fingerprint` goes
  back in `RedeployRequest::Offered` and is compared under the guard (`REDEPLOY_PREVIEW_CHANGED`). The answered retry
  does only what its answers name. Anything a run does must be in `Work::fingerprint`, or follow from a move in it.
  A recorded local source is never adopted, replaced or written into (`redeploy::touches_local_source`); one
  recorded by a path that is not absolute refuses the move until it is re-pointed. Import leaves out what a project
  assignment records (`onboarding::ProjectDeployments`)."

