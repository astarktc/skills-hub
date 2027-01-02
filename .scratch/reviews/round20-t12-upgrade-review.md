# Ticket 12 — global upgrade and launch offer

[PR #39](https://github.com/astarktc/skills-hub/pull/39) merged as `e734e33a` (2027-01-02), tree identical to
`ba0b78cf`. Unreleased. Implementer: Opus 5.6. Reviews below were by reading, independent of the implementer.

**Scope:** Q12's four remaining global corrections, default-on shared placement, Q26 selection migration, Q17's
explicit launch offer. The new selection row is `global_selected_serving_folders_v3`; v1/v2 remain untouched.
The app offers a changed fingerprint even at equal counts. A 1.3.6 decline stored counts and won't suppress a new
offer. A row left under a corrected harness key still describes its former folder, including for Enable. The
upgrade moves no deployments by itself. Saving settings and optional scoped Apply are separate, per PR #38.

## Disposition

- `9e8659f7`: Astra found a first deploy through a redirected shared path could replace a local source, even
  silently for identical contents. Sol found that Import could offer an old global copy through an alias, count
  one shared original several times, and that the decline test covered only a legacy signature.
- `1412e769` (same code at `ad3226bc` after integrating #38): shared-folder batch writes use Redeploy's local-source
  admission with or without a move pending. The repro now preserves the source and `.git/HEAD`. Import excludes
  recorded places by path and physical entry, rechecks claims, and keeps scanned harness names on one variant per
  copy. Different fingerprints tested. Astra cleared both safety findings. Sol confirmed counts and decline, but
  found a protected skip offered an unsafe ordinary Retry, and the Result lost the other harness labels.
- `ba0b78cf`: `projectDeployment` and `recordedDeployment` skips are notes, not Retry. `OriginalOutcome.also_in`
  carries the other scanned harnesses into Result and history lines, still one outcome per original. Final
  re-review (Astra): both closed, no findings.

## Evidence and limits

- The full version and check gate passed on all three pushed code heads; final: 1,544 frontend tests, 1,358 Rust
  passed, one ignored. CI web, Rust and Windows Rust passed on the final head. No live app or library used.
- Added upgrade, first-write, legacy-row, selection, alias, Import protection/count/labels and launch-memory
  coverage. A forced duplicate scan failed with `(1, 2)` instead of `(1, 1)` and passed after restoring dedup.
  Replaced the own-folder selection expectation, count-based decline cases and simulated registry with the new
  selection, fingerprint and real registry cases; store-backed exclusion replaces the in-memory one.
- Relative local sources can block both shared destinations until re-pointed. Other paths: BACKLOG #133.
  Ticket 13 owns inspector identity for coexisting marks. Ticket 22 still owns the review-bound Import and
  opt-in cleanup (including the ordinary retry and containing folders). The fixture does not model every new
  refusal, nor does its registry yet model the upgrade. No release before the remaining ticket 17 gates.
