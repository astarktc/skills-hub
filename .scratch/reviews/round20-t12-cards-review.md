# Ticket 12 — Harnesses folder cards and Save UI

[PR #41](https://github.com/astarktc/skills-hub/pull/41), `round20/t12-cards` at `7910ad83`. Open, unmerged.
**Hold for Alex:** one full review and two re-reviews spent. No further fixes or review without approval.

## Open after final re-review

Astra P1, read from code, **not reproduced**: Add's `useSyncOrchestration.handleSyncTargetChange` captures
`defaultTargets` before it awaits the shared-directory confirmation. Start with an inherited Pi target, open Add
and choose Codex. A late Harnesses read now reports a corrupt selection and clears the inherited picks. Confirm
Codex: `prev ?? defaultTargets` can restore the old Pi pick too. The selection is already marked unreadable, so the
later settings response need not clear it again. The operator could deploy to an unintended folder.

Recommended if authorised: a deferred-confirmation regression test through Add with distinct destinations; apply
the confirmed change to current defaults only, preserving post-invalidation explicit picks. Check the other writer
of chosen targets for the same pattern. One verification-only pass on the fix and its immediate regressions.

## Review record

Opus 5.6 implemented. Astra and Sol independently reviewed `3e438927..6a6833ab`. The new global controls save
without deploying. The scan setting writes only the flag. Reported findings: corrupt selections fell back to all
detected harnesses, stale recovery reads, partial refresh failure, new detection consumed before announcement,
late confirmation after navigation, fixture selection and pending Move drift. Owner found focus landing on the
dialog instead of the heading after selection repair and requested clearer copy.

- `5c10a745`: separated corrupt from unconfigured, cleared inherited picks on settings changes, guarded late
  reads and confirmations, preserved successful refresh halves, limited recording to startup. Corrected fixture
  regrouping, Move preview, focus and copy. Astra found two gaps: the catalog could report corruption before the
  settings response, and a refresh could prematurely satisfy the startup check. Sol found a lost simulated
  occupant after regrouping and an overbroad auto-deploy claim.
- `7910ad83`: invalidated defaults at first catalog evidence, awaited recording detection for the notice,
  retained fixture occupant facts and narrowed the copy. Final Astra re-review cleared the last three; the Add
  confirmation case above remains. Reviewers used reading and targeted fixture probes, not the full gate.

## Verification and residue

Owner ran `npm run version:check && npm run check` on all three pushed heads. Final: 1,543 frontend tests and
1,375 Rust passed, one ignored. Existing `junction` warning. Added save, recovery, focus, fixture, presentation,
notice and command tests. Removed coverage of the retired per-harness prompt, pair warnings and combined settings
write. Net versus #40: three fewer frontend tests and one fewer Rust test. The last seven frontend tests failed
on the preceding head. Check CI on the current head before any merge.

In `npm run dev:fixture` only, the owner exercised folder switches, dropdown, Q30, corrupt repair, scan-only
change and the pending Kilo entry. Rechecked on `5c10a745`: repair focused the Folders heading; cancelling Q30
kept sharing on and focus returned to the switch; `rich` showed 59 pending moves with no deployment changes.
Browser tests were not repeated on `7910ad83`. No live library access. Fixture Kimi/Amp grouping and the lost-
Disable report on simulated Move still differ from core. The scoped Apply workflow is not in this PR.
