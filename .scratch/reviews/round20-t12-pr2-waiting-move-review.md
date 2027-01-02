# Round 20 t12, pull request 2 — a write never doubles a Deployment that is waiting to move: review

- **PR:** #36 (`t3/round20-t12-pr2-one-place-per-harness`), **closed unmerged** 2027-01-02 (head `21a775ba`).
  The operator accepted the replacement in ticket 12, § Pending moves. No extra review round. This record
  describes the superseded approach; the old PR's three CI checks passed, including Windows.
- **Implemented by:** Opus 5.6 (high). **Reviewed by:** GPT-6.3 Astra (high) each round and GPT-6.2 Sol (high) in
  the first, fresh readers, reading only (one filesystem probe in round 3).
- **State, 2027-01-01:** one full review and two re-reviews are spent; three blockers are open, all reachable only
  with the shared-folder preference **on**, which production cannot turn on. Under the repo rule the change is with
  the operator.
- **Contract:** production loads the preference off; one deliberate production change (item E:
  `global_sync::moved_elsewhere` treats only not-found as absence, so a deploy to a corrected harness whose old path
  cannot be read waits where it used to re-record the row).

## Round 1 — `5d696836`: Astra fix-then-ship (1, 2), Sol fix-then-ship (101–103)

- **Astra 1 (P1):** the rule was decided from the writing row's key, not from where the write lands. **Astra 2 /
  Sol 101:** Import's new alias rule changed a report with the preference off. **Astra 3–5, Sol 105–106 (P2):** a
  harness key with no row of its own enabled another harness; an unanswered question gave up a failed removal's
  claim on a row Enable never took; the two frontend retry merges dropped a settled or pending row. **Sol 102–104:**
  Import misstated an original's fate. **Sol (tests):** the 25-state matrix compared routes with each other.
- **Disposition:** Import's reporting under the preference moved to ticket 22 and the Import files went back to the
  merged pull request 1. The rest fixed in `35ec6695` … `039bc5c3`.

## Round 2 — `039bc5c3`: Astra fix-then-ship (N1–N3)

Closed: the Import revert, Astra 3 and 4, the merges, Sol 106, the matrix (its model is independent of the code).
Open: three more counterexamples to "a harness has at most one live place" (a detected harness with no row whose
folder is another's; a different row keeping a recorded place live; a dangling folder alias). Also found: three
extra reads and an unconditional answer-first sort running with the preference off, none changing a result.

**The rule was restated by the orchestrator** (the absolute is not always achievable, and withholding where nothing
can move leaves a harness without the skill): *a write never doubles a Deployment that is waiting to move.* A row
waits when the place it recorded (P) is not where placement puts it (T), as physical slots; a write at D is withheld
when (D is T and something live is at P) or (D is P and something live is at T); every withheld write has a planned
redeploy move behind it. A duplicate no move can resolve (an alias with no row) is reported, not prevented.

## Round 3, the last — `21a775ba`: Astra fix-then-ship (M1–M3)

**Sound:** the restated rule as a product rule; N1 and N2 closed; `removal_fence::resolves_through` unchanged by its
refactor (compared line by line); no production-reachable change with the preference off apart from item E; the
two changed table expectations follow the restated rule; every writer still asks before writing.

**Open, preference on only:**

- **M1 (P1).** On a case-insensitive volume a dangling alias still hides the waiting place: the resolver compares
  the missing remainder and the leaf name literally (`live_places.rs` ~110–119; `removal_fence.rs` ~956–978).
  `.pi/agent/skills -> .claude/Skills` with `.claude/skills` missing; a deploy to `.claude/skills/alpha` creates
  Pi's waiting place. Proven with a temp-dir probe on macOS. Fix named: compare unresolved names by the volume's
  own equivalence, or answer unknown (which withholds) where equivalence cannot be excluded.
- **M2 (P1).** Presence is cached by predicted slot, so a path that is not found but resolves (through
  `gone/..`) to the same slot as an existing one gives that slot a cached "absent"
  (`live_places.rs` ~203–220). Fix named: cache presence by recorded path; never share a negative result across
  spellings.
- **M3 (P1).** An unanswered Enable collision at a corrected place does not reserve it: the asked place is live but
  carries no waiting move, so the serving folder is written and the later Overwrite is withheld
  (`live_places.rs` ~198–246; `global_sync.rs` ~823–843). Fix named: add each outstanding ask as a prospective
  waiting row at its asked slot.

**Noted:** `resolved_folder` accepts a regular file as its final folder identity.

## Gate

The implementer's `npm run version:check && npm run check` passed on `21a775ba` (1,541 frontend tests; 1,371 Rust
tests, 1 ignored; `rust:clippy:windows` clean). CI: see the ticket.

## Original carry list (superseded by ticket 12's 2027-01-02 disposition)

Do not widen `any_harness_moves` or predict missing names. The M1 and M2 predictions and M3 reservation disappear
with the check. Keep the M3 outcome: an independent deployment must not invalidate an otherwise valid answer.

- **Switch-on:** N5 (folder or harness decided by identity; `enable(pair("pi"))` with only a disabled `codex` row);
  remove the preference gate on the failed-removal claim fix (`skill_disable.rs` ~661: the loss exists in
  production today); widen `any_harness_moves` once registry moves mean a row can wait with the preference off, and
  check retired keys; filesystem-sensitive tests for missing names on Windows and macOS.
- **UI:** N4 (a notification repair bound to the row and path after a second Enable collision, and for a preserved
  failed-removal row); `REDEPLOY_PENDING` as a named, actionable line with no Retry on every surface; alias and
  by-design duplicates under "Seen twice"; acting on a pair through a harness key; the fixture modelling the skip.
- **Ticket 22:** everything Import says of an original.
