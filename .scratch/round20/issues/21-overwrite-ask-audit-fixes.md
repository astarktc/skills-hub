# 21: The overwrite ask: defects found after ticket 16

Status: done — 99103ffe

**Blocked by:** 16.

**Spec:** `.scratch/round20/spec.md` § Wave B spec → § Overwrite ask (#70); ticket 16 and its review record
(`.scratch/reviews/round20-t16-overwrite-ask-review.md`).

**What to build:** fixes for the defects that ticket 16's code still has. Ticket 16 was built four times in a workflow
trial (Quartermaster QM-365); every finding from all four builds' reviews and from one blinded audit of each was then
tested against the build that was ported here. Items 1 to 6 are present and judged real. Items 7 to 10 are present and
were judged not worth blocking on; decide each.

**Reproductions:** `21-overwrite-ask-audit-fixes.repro.patch` beside this file adds one test per item (names start
`qm365_`), each asserting the correct behaviour, so it fails until the item is fixed. Apply it with `git apply`, keep
each test with its fix and rename it to say what it pins. Rust: `cargo test --lib qm365`. Frontend:
`src/lib/qm365.repro.test.ts` and `src/hooks/qm365.repro.test.ts`. The patch also holds passing tests for defects this
build does not have; keep or drop those under the test rules.

## Acceptance criteria

- [x] **1. A Delete answered ahead of a move deletes the folder the operator was shown, or nothing.** Today the retry
      journals whatever is at the old path at retry time (`redeploy.rs:981`) and matches the ahead answer by row id and
      path only (`ahead_answer`, `:2064`). If the old copy was swapped for another folder while the ask was open,
      Delete removes the new folder and the run reads "Moved". The code before ticket 16 checked the folder's identity
      when the answer arrived. Test: `qm365_c07_…`.
- [x] **2. "Shows twice" is claimed only where the registry proves it.** `readers_of` (`redeploy.rs:2107-2124`) counts
      any harness that reads both folders as a duplicate reader and ignores `DuplicateBehaviour`. Xum shadows the old
      copy and Devin's behaviour is `Unknown`, yet the ask and the run say "shows twice" for both
      (`overwriteAsk.leaveShowsTwice`, `redeploy.report.showsTwice`). This is ticket 16's carried-over Sol 102.
      Tests: `qm365_c08a_…`, `qm365_c08b_…`.
- [x] **3. An edited old copy that another Deployment still uses is not offered Delete or Leave.** `edited_ahead`
      (`redeploy.rs:2085`) does not check whether another live row records the folder (Kimi Code and Amp sharing
      `~/.config/agents/skills/<name>`). The backend rightly keeps the folder, and the report says nothing about it
      (`redeploy.rs:1039`). Tests: `qm365_c13a_…`, `qm365_c13b_…`.
- [x] **4. A redeploy ask does not say kept skills "stay off" their harnesses.** The "Keep all" explanation
      (`resources.ts:711`, shown by `OverwriteModal.tsx:162-163` whatever the scope) is deploy wording. A kept move
      leaves the old Deployment in place and the move pending, as the row's own Keep line says. Test: check 15.
- [x] **5. The content view never says "same" for unequal files.** `lineDiff` maps a missing file and an empty file
      to the same thing and drops a final newline (`skillFiles.ts:185`); `useSkillDocument.ts:130` turns a missing
      occupant side into `""`; `SkillFiles.tsx:177-178` then shows "This file is the same as the skill's" while the
      tree badge says "missing here" or "changed". Tests: check 16.
- [x] **6. On Windows the compare view gets `/`-separated paths.** `skill_files.rs:59` returns the platform separator
      and `buildTree` (`skillFiles.ts:108`) splits on `/`, so a nested file shows as one flat entry `scripts\run.sh`.
      Decided by reading; the repository's own test accepts either separator, so add one that does not.
- [x] **7 to 10 are each fixed, or closed with one line saying why not:**
  - **7.** An Enable that overwrites one target and leaves another collision unanswered loses the overwritten line
    from the recorded run (`reportOutcome.ts:1346-1347`, `useStatusReporter.ts:563`). No way to reach that state
    through the product was found, because one ask answers every row it shows. Test: check 4(b).
  - **8.** The record of reported occupants holds 512 paths (`occupants.rs:24`), so an action that meets more folders
    than that refuses Reveal and contents for the first rows of its own ask. Test: `qm365_c09_…`.
  - **9.** When the operator keeps the folder in the way and answers Delete for the edited copy, the ask says nothing
    happens to the copy now, and the run's report afterwards is silent about it. Test: `qm365_c01c_…`.
  - **10.** The spec's fixture line asks for an edited-copy ask row in the `registry` scenario
    (`.scratch/round20/spec.md:985`); the row exists only in the `redeploy` scenario. Test: check 17.
- [x] `npm run version:check && npm run check` is green.

## Comments

- 2026-11-19 (port of ticket 16): opened with the port. Ticket 17 (release 1.4.0) lists this ticket under "Blocked
  by" because item 1 can delete a folder the operator never saw; Alex can lift that.
- 2026-12-30 (orchestrator): claimed. Verified first: ticket 16 is on `origin/main` (`0cde50f6`); no other thread,
  worktree, branch or open PR holds this ticket; the reproduction patch applies cleanly. Local `main` was rebased onto
  `origin/main` (`5dedcb65`, ten featured-skills updates) keeping the three unpublished QM-606 `AGENTS.md` commits;
  the starting commit is this one. Opus 5.6 (high) implements in a worktree; GPT-6.3 Astra (high) reviews. No release.
- 2026-12-31 (orchestrator): done, merged as `99103ffe` (PR #32, head `5fde89bf`).
  - Implemented by Opus 5.6 (high) in a worktree. Red first: with the reproduction patch applied and no production
    change, 14 tests failed (7 Rust, 7 frontend), each on the assertion its item names. Each reproduction is kept
    with its fix under a name that says what it pins; no `qm365` name is left. The patch beside this ticket no longer
    applies and stays as the record. Item 6 cannot go red on macOS through the real path: it failed with the joiner
    temporarily emitting `\`, and CI's `rust-windows` job runs it for real.
  - **1:** each edited-copy question, asked ahead or by its journal entry, gets a random token from the backend
    (`core/shown_copies.rs`), which keeps the folder's physical identity and its Content identity as asked. An answer
    without that question's token is refused. A known token is checked against the folder right before settling:
    changed contents settle as if unanswered (asked afresh, the unused answer reported refused); another folder at the
    path is `replaced` and left alone. So a Delete cannot follow a replaced folder at the same path. What a match does
    not prove: the very same directory (identical skill content under a reused index matches), and changes confined
    to ignored names such as `.git`, internal links or permissions.
  - **2:** `placement::duplicate_readers_of_global_dirs`: "shows twice" needs a default read of both folders and
    `DuplicateBehaviour::ShowsAll`. Xum and Devin are plain readers.
  - **3:** an old copy another live row records is never offered. The report gains `in_use` with `in_use_by` (proven
    recorders only) and `use_unknown` when all that keeps the folder is a recorded Deployment that could not be read.
  - **4:** `overwriteAsk.consequence.allMoves` for a redeploy ask's "Keep all". **5:** a missing side stays `null`,
    a line is common only with its newline, and `compareFile` decides the body in the tree badge's vocabulary.
    **6:** `skill_files::wire_path` puts `/` on the wire only; the content hash's path text is unchanged.
  - **7, left:** no product route reaches it. A dismissed ask sends no retry, every other answer covers every row it
    shows, and an answered Overwrite raises no new `TARGET_EXISTS`. The round 1 reviewer agreed. Its test was dropped.
  - **8, fixed for any ask a person could answer; the residual is closed:** the record holds 16,384 paths, indexed,
    still bounded and read-only (Reveal and contents only). Above that many distinct folders in one ask the earliest
    rows lose Reveal and contents; the module comment says so and a test pins `CAPACITY + 1`. Reason for not going
    further: keeping the ask on screen apart from the history is a second mechanism for an ask nobody could work
    through.
  - **9, fixed:** after Keep (and after an Overwrite the file system cannot carry out, which is every one on Windows)
    the edited copy is asked ahead again and reported undecided.
  - **10, fixed:** the `registry` scenario has a Kilo Code move with an edited old copy.
  - Wire: `EditedCopy.identity` and `RedeployAnswer.edited_copy.identity` (the token), `LeftBehindCopy.in_use_by`,
    `RedeployLeftReason` `in_use` and `use_unknown`. CONTEXT.md's Redeploy entry is updated.
  - Review (`.scratch/reviews/round20-t21-overwrite-ask-audit-review.md`): GPT-6.3 Astra (high), a fresh reader each
    round, reading only. Round 1 fix-then-ship (R1 blocking: a recycled or client-supplied identity could still
    authorize Delete; R2–R4 P2). Round 2 fix-then-ship (N1 blocking, introduced by the R3 fix: a second identity read
    could lose a proven shared owner; N2–N4). Round 3 SHIP, no findings.
  - Gate: `npm run version:check && npm run check` passed on `5fde89bf` (implementer's run: 1,473 frontend tests;
    1,247 Rust tests, 1 ignored; `rust:clippy:windows` clean). CI passed on `5fde89bf` (`web`, `rust`,
    `rust-windows`). `origin/main` was already in the branch, so the merged tree is `5fde89bf`'s and the gate was not
    run again.
  - Not done: nobody looked at the changed screens in the fixture. Ticket 17's copy pass covers the new strings.
  - Follow-ups: BACKLOG #130 (what the reviews found outside this ticket).
