# Handoff, 2027-01-01: ticket 11 is built and blocked in review; the operator decides how it continues

Start with `.scratch/BACKLOG.md` (next free number **#136**). The 1.4.0 plan and its lessons are still in
`2026-11-07-1.3.5-released-1.4.0-next.md`; the signing notes in `2026-11-08-1.3.6-macos-signing.md`.

## Where things stand

- **Merged since 1.3.6, unreleased:** ticket 16, ticket 21 (`99103ffe`), BACKLOG #129's fix (`4e5b4e53`).
- **Ticket 11 is `claimed`, PR #34 open at `a6303098`, not merged.** One full review, two re-reviews and one approved
  extra re-review are spent
  (Astra and Sol each round) and removal-safety blockers are open. The repo rule sends it to the operator. Everything
  is in `reviews/round20-t11-redeploy-projects-review.md`: each round, each open finding with its named fix, and the
  pattern (two rules produced every remaining blocker).
- **The builder's worktree and branch are kept:** `~/.t3/worktrees/skills-hub/t3-82269ae2-f1244c3b0465ec7b`, branch
  `t3/round20-t11-redeploy-project-leg`.
- **Tickets 12–15 have not started.** Order and file ownership: `reviews/round20-pre-11-15-read-only-studies.md`
  § File ownership. BACKLOG #50 comes before ticket 14, and ticket 14 still needs the operator's choice for a
  link → copy switch on Windows.
- **Local `main` carries three unpublished `AGENTS.md` commits** (QM-606), kept on top of `origin/main`, not pushed.
  Ticket 11's proposed `AGENTS.md` replacement text is in the builder's last report and Sol's last review; none of it
  is applied.

## The exact next step

The reduced scope was built and the one extra re-review the operator approved returned BLOCK (T1–T5,
`reviews/round20-t11-redeploy-projects-review.md` § Round 4). PR #34 is open at `a6303098`, CI green, not merged.
The operator decides how it continues (the thread "Overwrite ask audit fixes", 2027-01-01 evening). Do not start
another fix pass or review, and do not start ticket 12, before that answer. Ticket 22 holds the Import scan.

## Learned

- **A rule fixed on one path returns on its sibling.** Three rounds in a row: give a fix round the rule, and require a
  list of every consumer with a reason for each, before any code.
- **A promise about the operator's files is a removal rule.** "This copy stays" in Import needed the same evidence as
  a removal (identity at review time, containment, every retry), and it was added as a side effect of a scan.
- **A test that asserts an OS error is a Windows failure waiting.** A path under a regular file is an error on Unix
  and simply absent on Windows.
