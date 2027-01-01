# Round 20 t11 — the redeploy's project leg, the OpenClaw retirements, onboarding's former-dir scan: review

- **PR:** #34 (`t3/round20-t11-redeploy-project-leg`), **open, not merged**.
- **Implemented by:** Opus 5.6 (high), in a worktree, from `origin/main` `cfac7623`.
- **Reviewers:** GPT-6.3 Astra (high) on removal safety, the migration, the journal and answers; GPT-6.2 Sol (high) on
  the criteria, report truth, the wire, the frontend and the fixture (Q28). A fresh reader each round, reading only:
  no reviewer ran the gate or a test, except one Sol probe of a presentation fold.
- **State, 2027-01-01:** one full review and two re-reviews are spent, and blockers are open. Under the repo rule the
  change goes to the operator. Nothing was released; no version changed.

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
