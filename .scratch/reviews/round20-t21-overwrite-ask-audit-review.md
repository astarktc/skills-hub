# Round 20 t21 — the overwrite ask's audit fixes: review

- **PR:** #32 (`t3/round20-t21-overwrite-ask-audit-fixes`)
- **Implemented by:** Opus 5.6 (high), in a worktree, from `0b51c452`; rebased onto `origin/main` `31a8df61` before
  review.
- **Reviewers:** GPT-6.3 Astra (high), a fresh one each round, reading only. No reviewer ran the gate or a test; every
  finding is by inspection.
- **Scope stated to each:** another process changing entries while the app acts is out of scope (CONTEXT.md; BACKLOG
  #119). An ask held open for human time is in scope.
- **Rounds:** one full review and two re-reviews, the most a change gets.

## Round 1 — `cc5905e1` against `31a8df61`: fix-then-ship (R1 blocking)

- **R1, P1, blocking: a recycled directory identity could still authorize Delete.** The first fix made an ahead answer
  name back the folder's physical identity (device and inode, or volume and file index). Two holes: a folder deleted
  and recreated at the same path can receive the same identity on a file system that reuses it, and the identity came
  from the client, so nothing proved the backend had shown it. The rename-aside test could not catch either.
- **R2, P2:** a folder that replaced the old copy was still reported with the skill's readers and "shows twice".
- **R3, P2:** an unrelated Deployment whose path could not be read was named as a user of the old copy.
- **R4, P2:** the new comparison probe marked identical files named like `notes..md` "only here".
- **Tests:** the dropped two-project overwritten-path reproduction was not fully covered; the occupant-cap test no
  longer exercised the boundary, and the module comment promised a bound the product does not enforce.
- **Verified sound:** shared owners for proven recorders; the duplicate classification (`ShowsAll` only); open-file
  equality; `/` on the wire only, with the content hash's path text unchanged; dispositions 7, 9 and 10.

## Fix round 1 — `4649bd2e`, `c247d921`, `bff8c061`

- **R1:** `core/shown_copies.rs` issues a random token per edited-copy question and keeps, per token, the question,
  the path, the folder's physical identity and its Content identity at ask time. The wire field carries only the
  token. An answer with a missing, unknown or wrong-question token is refused (`NOT_FOUND` `redeploy_question`). A
  known token is checked against the folder right before settling: the same identity with changed contents settles
  as if unanswered (asked afresh, the unused answer reported refused); another folder at the path is `Replaced` and
  left alone. Both routes (asked ahead, and by journal entry) are bound at answer admission; journal settlement and
  crash recovery are unchanged.
- **R2:** `Replaced` and `Stale` name no readers; the report has its own title and count for them.
- **R3:** only proven recorders are named; uncertainty alone is the new reason `use_unknown`; a set-aside folder is
  reported where it is.
- **R4:** the walk's membership test decides for files both sides list; the containment probe runs only for files
  the walk did not find.
- **Tests:** the overwritten-path fold test has two projects; `CAPACITY + 1` is pinned; the comment states the limit.

## Round 2 — `cc5905e1..bff8c061`: fix-then-ship (N1 blocking)

- R1, R2, R4 and both test notes closed. The reviewer would not block R1 again on the disclosed residual.
- **N1, P1, blocking, introduced by the R3 fix:** `protected` read each recorded artifact's identity twice. A
  transient failure on the first read found no recorder; the second read was only tested for failure, never compared
  with the old copy. A shared link Amp still recorded could be judged unprotected and removed.
- **N2, P2:** the fixture refused a wrong-path answer and applied it anyway.
- **N3, P3:** a refused ahead answer was reported under the new journal id, not the question it answered.
- **N4, P2:** the refusal message told the operator to move again when no question might remain.
- **Docs:** two `CONTEXT.md` sentences were too absolute.

## Fix round 2 — `5fde89bf`

- **N1:** `observe` reads each recorded artifact's identity once; the pure `recorders` sorts the readings into proven
  and unreadable. `protected` decides in order: a proven match retains, nesting protects, any failed reading keeps
  the folder as `use_unknown`. The end-of-run pass takes no name back on a failed read. The author compared
  `protected` with the pre-ticket code case by case: nothing the base kept is now removable.
- **N2–N4** fixed as asked; the `CONTEXT.md` sentences narrowed.

## Round 3 — `bff8c061..5fde89bf`: SHIP

- N1–N4 and the documentation closed; no new findings. The reviewer compared `protected` with `31a8df61` itself and
  found no input the base protected that the head lets go.

## What the evidence proves, and what it does not

A match proves the same skill content in an entry with the same physical identity as when the operator was asked. It
is not proof of the very same directory: a replacement with identical skill content under a reused index matches, and
`.git` and the other ignored names, links inside the folder and permissions are not compared. A held directory handle
would be stronger and was not built. The module doc and CONTEXT.md say so.

## Out of scope, found by the reviews (BACKLOG #130)

- An Overwrite answer for the folder in a move's way is bound to its rows and path, not to what the ask showed.
- Interrupted staged-replacement cleanup relies on the journaled identity alone (`redeploy.rs`, `settle_replacing`).
- `real_dir` reads a failed metadata read as "not a folder", which can skip the nesting checks (same at the base).
- The fixture answers `redeploy_question` for an occupied move's wrong destination; production answers `target`.
- `read_file` rejects any name containing `..`, so a file named `notes..md` cannot be opened.
- The Settings cross-read warning calls `shadows` and `unknown` "shows twice" (`harnessPresentation.ts:92-102`); the
  redeploy's rule is now stricter. Carried to ticket 12 (its "Seen twice" section).
