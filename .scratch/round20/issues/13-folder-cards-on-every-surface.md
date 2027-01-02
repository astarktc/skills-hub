# 13: Folder cards on every other surface and deployment choices per folder

Status: ready-for-agent

**Blocked by:** 12 and the workflow/legacy transition decision in BACKLOG #126.

**Spec:** `.scratch/round20/spec.md` § Wave B spec → § Settings and the Harnesses pane ("the same cards on every
surface"), § Deployment rows are per folder (deployment selection); grill Q18, Q19, Q25; user stories 33–37.

**What to build:** everywhere the app asks "which harnesses?", it shows the same folder model as the Harnesses pane:

- the Add dialog's "Deploy after adding" picker;
- the inspector's Targets section;
- the "Deploy your N skills to … now?" ask;
- My Skills' row dots.

**Before implementing these controls**, align the workflow with `CONTEXT.md` § Deployment decisions and
BACKLOG #126 (operator 2027-01-02). Do not replicate the legacy Disable/Enable distinction across new
surfaces. Agree the interaction and transition for old records first; the full UI redesign isn't implied here.

## Acceptance criteria

- [ ] **Add dialog.** The picker lists folder cards (folder + "Serves …", detected harnesses only) instead of harness
      checkboxes, and `useAddSkillFlow` installs to folder keys.
- [ ] **Inspector Targets.** One entry per folder, its detected harnesses grouped under it. Deploy and Retry act per
      folder through the door (`actions.run`).
- [ ] **The deploy offer** names the folder and its detected readers. Both the newly detected notice and the
      Settings offer default to matching existing global deployments (#125), not the entire Library. Show exactly
      which skills are proposed before acceptance. Choosing a default alone deploys nothing.
  - Absorbs BACKLOG #125. Test both `useNewHarnessesDeploy` and the Settings offer against the operator's
    Antigravity example (work Mac, 2026-12-09, QM-485): 46 global, 17 project-only, 51 unassigned. With an empty
    new destination, propose 46, not 114. Exclude already served skills, respect exclusions and never silently
    widen an empty proposal to the whole Library.
- [ ] **My Skills rows.** One dot per folder (`SyncedStrip`). `skillHealth`'s target-level rows are per folder.
      `isLiveTarget` is unchanged in meaning.
- [ ] **Deployment choice per folder (Q19).** The action addresses the folder; name every detected reader and
      explain that one reader cannot be excluded while another needs the folder. Distinguish removing a destination
      from pausing the skill everywhere. Keep incomplete removals visible and retryable.
  - `bulkCounts` distinguishes changes to the remembered selection from files deployed or removed. A paused skill
    can gain or lose a destination without any target write or implicit Resume (BACKLOG #126).
- [ ] **Duplicate consequences (Q18).** Mark a skill on both shared folders on its row and in the inspector where
      it hurts (fx `LoadsNone`, Cortex Code `FlagsConflict`), including while a move is pending. Show the recorded
      place separately from the intended one when they differ. A pending move alone does not disable Deploy or Retry
      (spec § While a move is pending); a real `REDEPLOY_PENDING` skip points to the move, not another Retry.
- [ ] **No surface derives a folder** from a path or rebuilds a card. Everything comes from `useToolCatalog`.
- [ ] **Tests:** hook and pure-fold tests (`skillHealth`, `bulkCounts`, the add flow, the presentation fold), the door's
      folder confirmation and paused selection counts, i18n coverage.
- [ ] **Fixture:** every surface is shown in the new scenario.
- [ ] `npm run version:check && npm run check` is green.

## Comments

- 2026-11-06 (orchestrator): carried over from the ticket 09 review, round 5 (Sol NB1–NB3). Fold these in.
  - **NB1:** derive a folder's failure wording from its folder facts (`status`, `disabled`, `deployed`), never from
    the representative row's `synced_at`. A folder with one synced row and one never-synced error row must not read
    "the first deploy did not complete".
  - **NB2:** give partly disabled project folders explicit presentation and actions: the matrix cell offers "Finish
    disabling" alongside "Sync this". The run report's wording should acknowledge both the successful sync and the
    disable that is still pending, never "Not deployed" while a copy is on disk.
  - **NB3:** show "Removed … · Undo" only when the refreshed folder facts confirm the Disable finished.
- 2026-12-31 (orchestrator): carried over from the read-only studies run beside ticket 21 (`reviews/round20-pre-11-15-read-only-studies.md`). Read, nothing run.
  - **NB1 needs BACKLOG #65 (1):** `SkillTargetDto` carries no typed settled error, so a target row cannot read
    "permission denied". Take it here or say it stays degraded.
  - **`disable_pair` already resolves a pair to a folder** and mints the marker only after removal succeeds
    (`skill_disable.rs` ~:214); the wire field is still `tool`. Harness keys must keep working through `row_folder`
    (`core/tests/skill_disable.rs` ~:1813, ~:1826 disable with `kimi_cli` and expect the `amp` row to change).
  - **Send the folder, not the harness:** `TargetsSection.tsx` ~:87–108 passes `mark.tool`; `mark.folder` exists.
  - **Copy:** `useSkillActions.ts` ~:518 with `bulkCounts.disableConfirmLines` (the door owns the confirmation), not
    `useSharedDirConfirmation`, which knows only `shared_with` siblings and not other readers (Q19).
  - This ticket makes BACKLOG #126 and #64 (4) cheaper. The scope of the new-harness offer is now covered above.
  - **Order:** core parts not beside 14's (`skill_disable.rs`, the catalog, the bindings).
- 2027-01-02 (PR #39 review, `9e8659f7`): exercise the inspector with an unmoved Pi or Codex row **and** its
  new shared-folder mark. Both can carry the same `mark.tool`. `TargetsSection.tsx` uses that key for the first
  matching mark, list identity, actions and Undo. Check that each action and its report address the folder shown,
  including when both locations have Deployments. Required before release.
- 2027-01-02: PR #41 (open at `7910ad83`) removes `DeployHarnessAsk` and `useHarnessSelection`. The new
  Settings offer must remain separate from Save and scoped Apply. The duplicate-key case above also occurs in
  `rich` after turning sharing on; check `SyncedStrip` as well as the inspector.
