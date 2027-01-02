# 14: Link vs copy at global scope and per folder

Status: ready-for-agent

**Blocked by:** 12 and BACKLOG #50 (safe copy replacement).

**Spec:** `.scratch/round20/spec.md` § Wave B spec → § Link vs copy; grill Q21; user stories 42–46. Absorbs BACKLOG
**#84** (global half; the per-project level is 15's).

**What to build:** Prefer links stays the default. The operator can choose Always copy for global scope and per folder
card (a harness's own folder, or a shared folder for all its readers). Each card shows its effective mode and where
that comes from. A copy-only harness shows linking unavailable with its reason. Save and Apply are separate
(spec § Save and Apply, operator 2027-01-02). Where replacement is unsupported (including Windows today),
retain the working deployment and report the refusal rather than removing it first.

## Acceptance criteria

- [ ] **Placement resolves deploy mode:** folder override › scope setting › built-in link. The registry capability is a
      floor: a copy-only folder resolves to copy, and link is unavailable with its reason.
- [ ] **Copy-only demotion (Q21).** A copy-only harness (`supports_symlink: false`: Deep Agents Code) that would be
      served by a link-mode shared folder is served by its own folder. Setting `.agents` to copy serves it from `.agents`.
      The "Do not" rule holds: a group's capability is never the AND of its members.
- [ ] **Settings:**
  - global-scope mode and per-folder overrides are typed settings;
  - the all-projects mode exists here, applied in 15;
  - save each through a dedicated typed command. Saving alone changes no existing deployments.
- [ ] **UI:** Prefer links / Always copy on each card and at global scope, with origin. Show actual deployed mode
      separately. Offer explicit Apply now or later; preview affected folders and counts. A link preference permits
      junction or copy fallback. Always copy never creates a link on a new deployment.
- [ ] **Sync stays name-blind.** `sync_engine` receives the resolved mode as a capability.
- [ ] **Tests:**
  - placement mode resolution, every level and the floor;
  - demotion and re-promotion of Deep Agents Code;
  - save leaves working files alone; explicit Apply can attempt either conversion through Redeploy. A working
    fallback copy does not cause repeated offers or automatic retries. A refused replacement preserves the original
    and is reported, not counted as converted. Verify the platform-specific outcomes;
  - frontend folds for origin and disabled reasons.
- [ ] **CONTEXT.md:** "Deploy mode" gains its levels and origin. "Harness capability" is updated.
- [ ] `npm run version:check && npm run check` is green.

## Notes

- Review: Astra and Sol in parallel. A link → copy switch replaces artifacts through the overwrite path (Q28).

## Comments

- 2026-12-31 (orchestrator): carried over from the read-only studies run beside ticket 21 (`reviews/round20-pre-11-15-read-only-studies.md`). Read, nothing run.
  - **BACKLOG #129 first.** A copy write removes the deployed copy before it checks that the Library copy exists
    (`sync_engine.rs` ~:356–375). Today only Deep Agents Code deploys by copy; this ticket lets any folder.
  - **Decide first: Windows.** A link → copy switch is a genuine replacement, staged and swapped by atomic exchange;
    Windows has none, so every such move is refused, still pending (`redeploy.rs` ~:1355). That refusal was accepted
    as rare; here it is the normal case.
  - **Copy → link never happens today:** `mode_holds` accepts a copy in a link folder (`redeploy.rs` ~:679) and an
    identical copy is adopted. A recorded copy cannot say whether it was chosen or a fallback, so "a mode change moves
    links ↔ copies" needs a recorded intent.
  - **One owner of mode:** `placement::folder_mode` (~:429). It is re-derived at `global_sync.rs` ~:952,
    `propagation.rs` ~:139 and `redeploy.rs` ~:905 (through `capability_entry`, so they agree today and would miss an
    override), `library_move.rs` ~:2204 (`adapter_by_key`), and hard-coded `SyncMode::Symlink` at
    `project_sync.rs` ~:309 and ~:614 (already wrong for Deep Agents Code's recorded mode).
  - **Copy:** `staged_replace` (`redeploy.rs` ~:1366), not `sync_engine`'s in-place overwrite, which has no journal.
  - BACKLOG #50 (copy replacement is not failure-atomic) bears on every copy this ticket adds.
- 2026-12-31 (orchestrator): BACKLOG #129 is fixed (`4e5b4e53`, PR #33): a missing Library copy now refuses every
  write before the destination is touched. What it left is BACKLOG #50, still **before this ticket**: a copy that
  fails partway loses the folder it replaced, and an empty Library folder passes the check.
