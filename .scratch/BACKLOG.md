# BACKLOG — the only cross-effort live queue

Read this first every session, then the newest note in `.scratch/handoffs/`. An item leaves this file in the
commit that closes it (or that opens the effort/ticket which absorbs it — say which). Every item keeps its
source pointer; re-verify it against the code before scheduling. Procedure and status vocabulary:
`docs/agents/issue-tracker.md` § Lifecycle.

Numbers are stable: never renumber; retire by deleting the line (history keeps it). Next free number: **#136**.

Round 19 closed 2026-11-05 (`archive/round19/spec.md` § Closure — 2026-11-05); every line it carried was re-derived from
the code that day (`archive/round19/closure/extract-{A..G}.md`).

**Order (operator 2026-11-05):**

1. **1.3.3, a hygiene patch** — a solid base before roadmap features (`archive/release-1.3.3/spec.md`; released 2026-11-05). Merged and
   removed from this file: #63 #68 #72 #73 #74 (its pointer; persistence is #53's) #75 #90 #95 #96 #97 #98 #99 #100
   #101 #102 (dark theme only — the README embeds one image per screen) #103 #104 #106 #107 #76 #105.
2. **Round 20** (`round20/spec.md`): **Wave A = 1.3.4** absorbed #92, #110 and #91 (opened 2026-11-06, tickets
   `round20/issues/01`–`08`). **Wave B = 1.4.0** (`round20/spec.md` § Wave B, grilled and specced 2026-11-06) absorbed
   #108 → tickets 10 + 11, #87 → 11, #109 → 12 + 15, #116 → 12, #84 → 14 + 15, #70 → 16 (`round20/issues/09`–`17`).
   **Release split (operator 2026-11-06): 1.3.5** = tickets 09, 18, 19 and 10 (minus the `.agents` moves) → ticket 20;
   **released 2026-11-07** (`28252e75`, tag `v1.3.5`). **1.4.0** = 11–16, 21 and 22 → ticket 17; next. 11, 16 and 21
   are merged; 12 is in progress (pending moves: `round20/spec.md` § While a move is pending). Then 13–15 and 22.
   For file ownership see
   `reviews/round20-pre-11-15-read-only-studies.md` § File ownership.
3. **After 1.4.0:** #85/#86, #93.

Harness research behind #92 and #108–#110: `docs/design-inputs/2026-11-05-harness-candidates-and-shared-dir-reads.md` and
`docs/design-inputs/2026-11-05-harness-candidates-acp-addendum.md`.

## Now — evidence of unfinished work is strong

(Round 20 Wave B is the queue.) #134 (Import's review is not bound to what it showed) was absorbed by
`round20/issues/22` on 2027-01-01.

- **#50 is the next removal-safety item, before ticket 14** (see Later). #129 closed 2026-12-31 (`4e5b4e53`).

(Retired: #88 — split 2026-11-05 (operator): physical identity in every destructive seam, onboarding's physical-path
exclusion included → #107; resumable moves, dir corrections, the launch pass, F14–F16 and the smoke line → #108;
the #83 preference and its UI → #109. #89 — the lexical launch relocation pass is no longer called (1.3.2, PR #5,
`fc277aa`); re-enabling it is #108's.
Absorbed: #79 → round 19 ticket 29, #71 → 33, #78 → 30, #80 #81 #82 → 31 — all shipped; #67 #45 #83 and #40's detection
half → ticket 34, superseded 2026-11-04 → #88 (relocation, the preference) and #92 (registry facts, rows, warning).)

(Absorbed earlier: #39 #46 #47 #49 #52 and the §E borrows were absorbed by `archive/round19/spec.md` on 2026-09-27: #52 → tickets 01 + 13, #49 → 11, #39 → 11, #47 → 16, #46 → 05 + 21. Earlier: #43 #44 → `archive/round18/issues/01`, `02`.)

(Earlier dispositions: #43 #44 → `archive/round18/issues/01`, `02`. #37 opened as the round 18 → 19 UI effort (`archive/round18/spec.md`, `archive/round19/spec.md`). every pre-round-16 `Later`/`Parked` line was absorbed by `archive/round16/spec.md` § Dispositions — items #12 #15 #22
#28 #35 #36 → tickets; #18 → ticket 08; #16 #17 #21 #23 #24 #25 #27 #29 dropped by name there; #30 superseded by #37–#41; #26 moved
to Future efforts. #42 (overwrite ask on `TARGET_EXISTS`) was absorbed by `archive/round17/spec.md` D3 / `archive/round17/issues/03`. Items #43–#60
were seeded 2026-09-24 from the upstream/field survey in `docs/design-inputs/` — each carries its § pointer; re-verify against the
code before scheduling.)

## Later — real, not urgent

- **#133 An explicit Overwrite on a project assign can replace the operator's local source folder with a link.**
  OpenClaw's project folder is a plain `skills/`, so a skills repository registered as a project can have a local
  skill's source at the assignment's destination. Assign and re-sync raise `TARGET_EXISTS` and own nothing, but an
  answered Overwrite replaces the source (`project_sync.rs` ~:324, ~:788, ~:1167; `sync_engine.rs` ~:381). Ticket 11
  refuses this in the redeploy (`DESTINATION_REFUSED` `localSource`). PR #37 (`9ec8a733`) extends that protection
  to global batch writes at a shared destination a Deployment is waiting to move into, including Enable. Also: a recorded local source that no longer exists cannot be matched by identity, so a
  write can land at exactly its path. Since ticket 11 merged, Re-point and Add store a typed relative folder by its
  full path, and the redeploy refuses to move anything while a local skill's source is recorded by a path that is not
  absolute. Still unchecked: project sync, global writes outside the pending-move case (including Import's
  overwrite retry there) and Propagation answers. Original reading at `cfac7623`, not run; PR #37 reproduced
  silent replacement of a same-content source in the pending-move case. Source: ticket 11 fix round 1 report;
  `reviews/round20-t11-redeploy-projects-review.md`.
- **#135 Two small upgrade and housekeeping gaps found by ticket 11.** (1) Nothing refreshes a project's managed
  ignore block after a redeploy moves its Deployments: the old folder's pattern stays and the new folder shows as
  untracked until the next ignore write (`gitignore.rs` ~:252). (2) By reading, a database at schema version 1–3
  cannot upgrade: the V4 DDL already creates `content_hash` and `skill_name`, and the incremental route adds them
  again (`skill_store.rs` ~:144–155, ~:716–727). Check whether any shipped build wrote versions 1–3 before fixing.
  Source: ticket 11 build report and Astra's review.
- **#130 The redeploy's ask: what ticket 21's reviews found outside it.** (1) **Closed by ticket 11** (`a9e7afa2`): an
  Overwrite answer now carries a backend token for the folder shown, at both scopes (`core/shown_copies.rs`). (2) Interrupted staged-replacement cleanup relies on the journaled identity alone
  (`redeploy.rs` `settle_replacing`), which a file system can reuse. (3) `real_dir` reads a failed metadata read as
  "not a folder", which skips `protected`'s nesting checks for that run. (4) The fixture answers `redeploy_question`
  for an occupied move's wrong destination; production answers `target` (`src/fixtures/backend.ts` ~:2342). (5)
  `skill_files::read_file` rejects any name containing `..`, so a file named `notes..md` cannot be opened. Decide (1)
  and (2) together: a held directory handle would be stronger than Content identity, which cannot tell identical
  content under a reused index from the folder shown. (6) From ticket 11's reviews: `redeploy::protected` and
  `overlapping_deployment` read a place with the permissive `removal_fence::Place::of`, where a failed read looks
  like absence (the local-source check got a strict variant; these did not); no ordinary-use loss could be
  constructed, because `resolves_through` and the entry-identity checks also guard that path. Source:
  `reviews/round20-t21-overwrite-ask-audit-review.md`; `reviews/round20-t11-redeploy-projects-review.md`.
- **#131 Measure before changing: "Sync all projects" derives the whole Library's identity once per written row.**
  Every write admits its destination against a `ProtectedLibrary` built for that row (`project_sync.rs` ~:171,
  `propagation.rs` ~:330 and ~:504, `global_sync.rs` ~:220), at 2S+1 path resolutions for S skills, healthy links
  included; each row also opens its own connection and commits fully synced (`skill_store.rs` ~:2321). Counted from
  the code, **not measured**. Sharing one value is safe only within project re-sync, never across a central write
  (Refresh members, Add candidates, import groups, a multi-skill Delete), and no test would notice a wrong scope
  (`core/tests/{project_sync,propagation,refresh}.rs` assert no refusal). Cheaper arms: return early for a row whose
  link already checks as ours; resolve each distinct holder path once (`removal_fence.rs` ~:195). Also here: P project
  views requested at once compete for one try-lock (`useProjectState.ts` ~:597), read, not observed. The workloads,
  counts, timings and what would disprove the idea: `reviews/round20-pre-11-15-read-only-studies.md` § S3. Write the
  refusal tests first.
- **#132 Untested core behaviours in refresh / update / propagation, and two tests that cannot fail for what they
  name.** `propagation.rs` test `a_missing_central_source_fails_every_row_as_report_data` stays green with
  Propagation's own missing-source guard removed (repair: a copy-only harness, assert the stale copy survives; with
  #129). `refresh.rs` test `two_skills_from_one_repository_share_the_cache_without_corrupting_it` never fetches
  concurrently, and nothing fails if `fetch_through_cache` stops taking its key lock (`git_cache.rs` ~:295). No test
  sends: a failed member followed by others in one Refresh (`refresh.rs` ~:308), cancel stopping dispatch (~:360), the
  pool's upper bound (~:353), `resolve_target_collisions` on a disabled row / unknown harness / its own artifact
  (`propagation.rs` ~:464–491), `PropagationSkip::UnknownTool`, Propagation recreating an owned link the operator
  deleted. Since #129's fix the engine refuses a missing source for every write, so Propagation's own guards
  (`propagation.rs` ~:320, ~:494, ~:649) overlap it and no test can tell them apart: repair the test to check the
  behaviour, and consider dropping the guards. All from reading, nothing run; the one scoped proof is in
  `reviews/round20-pre-11-15-read-only-studies.md` § S4. Not a deletion list: the same study found that a stricter
  keep threshold would drop three behaviours' only proof.
- **#125 A newly detected harness has no "deploy like the others" path.** Operator, 2026-12-09, work Mac: turning on
  Antigravity and deploying to it deployed the whole library globally (114 skills: the 46 already global on Pi, Claude
  Code, Codex and `.agents`, plus 17 skills assigned only to projects and 51 assigned nowhere). Wanted: a new Tool takes
  the deployment pattern of an existing one (pick a reference Tool, or "match the global set"), and a project-only or
  unassigned skill is never offered as a global deploy by default. State then: `skill_targets` antigravity 63 synced;
  QM-485 has the operator side. Re-verify against the Sync-to-Tools pick and onboarding of a newly detected Tool.
- **#126 Bulk Disable is skill-grain only, and Enable resurrects every disabled pair.** `BulkRail.tsx:73` runs
  `disable` over the selection with `disableCounts(selected, null)` (null = whole skill): it removes every global target
  and every project assignment and sets `skills.disabled_at`, so "take these off Antigravity" from My Skills took them
  off everywhere (operator, 2026-12-09: 49 skills disabled that day on the work Mac). The only pair-grain path is per
  skill. Enable then re-syncs every `disabled` row of the skill (`skill_disable.rs` `take_disabled`, module doc :60),
  so there is no UI route back to "enabled, not on Tool X" short of Enable plus a pair Disable per skill. Wanted: a
  bulk pair-grain off ("Disable on <Tool>…") and an Enable that can leave chosen pairs off.
- **#127 Detect Antigravity when it runs only as T3 Code's managed runtime** (QM-486). The adapter's `detect_dirs` are
  `~/.gemini/antigravity` and `~/.gemini/antigravity-cli` (`tool_adapters/mod.rs:504`); T3 runs `agy` with a private
  home under `~/.t3/userdata/providers/antigravity/<id>/`, so both Macs carry an empty hand-made `~/.gemini/antigravity-cli`
  marker. Add T3's managed runtime as a signal (check Windows and a T3 host with no Antigravity instance first), then
  remove the markers. Also: under T3, Antigravity does not load a project's `.agents/skills` (QM-479), which the
  adapter's read facts say it does (verified outside T3); worth a note in the adapter once the cause is known.
- **#128 A running app may not notice a newly created detect dir.** Work Mac, 2026-12-09: the app, running since
  2026-11-19, reported Antigravity not detected although its marker dir existed since 2026-12-08; a restart fixed it.
  Re-verify first (does the Tools pane or Refresh re-detect?); if not, detection should re-run on focus or Refresh.

- **#93 A filter can hide selected skills, and every bulk verb still acts on them.** `BulkRail.tsx:51` shows only the
  total; each verb runs over the whole selection (`:60–73`), Remove included (its confirmation names the first 6,
  `DeleteModal.tsx:19–20`). **Decided 2026-11-05 (operator):** keep the selection across filter changes, and say
  "N hidden by the filter" in the rail's count and in every count confirmation. Source:
  `archive/round19/issues/13-selection-bulk-rail-verbs.md:169–170`; `archive/round19/closure/extract-C.md` C2.
- **#94 Global Deployments are never checked against disk where the library is listed.** A harness link the user
  deletes by hand stays "Deployed" until the next Update: the catalog reads rows and never probes the target
  (`skill_catalog.rs` ~:179–184), and only the project listing reconciles (`CONTEXT.md:120`), so "Copy missing" exists
  only on project rows. (Re-verified 2026-12-30: Update no longer vouches for it. Propagation checks the link and
  rewrites a missing one, `propagation.rs` ~:150–161; no test covers that, #132.) A probe is one `symlink_metadata` per
  global row already read. Edit builds its catalog entry inside the guard (`skill_edits.rs` ~:95, ~:133), so a
  try-lock there would skip. **Decided (operator 2026-11-05): yes** — a read-only presence probe where the library is listed,
  status written through `try_serialized` like the project reconcile. Source: `archive/round19/review/ticket-34-backend-audit-3.md`
  F14 note; `archive/round19/closure/extract-F.md` F7.
- **#112 The matrix's whole-cell hit area makes un-assign misclicks likelier.** Since 1.3.0 (ticket 17) the whole cell
  (36 px × ≥144 px) toggles, and it is the same area hovered to read the state word; in 1.2.x only the 18 px checkbox
  did. 1.3.3's 5 s Undo (#75) mitigates; shrinking or splitting the hit area is a design call. Source: 1.3.3 L5 report.
- **#113 Import deletes a divergent original before deploying over it.** The deploy cannot go first (the copy occupies
  the target path); a safe order is move-aside → deploy → delete on success / restore on failure
  (`onboarding_import.rs` original removal). 1.3.3 only made the copy say a failed deploy leaves the harness without the
  skill (#98). Source: 1.3.3 L5 report.
- **#114 My Skills' sort mode is not remembered.** `useListLens` keeps sort in `useState` (`src/hooks/useListLens.ts`
  ~:126), so "Problems first" (1.3.3) and the others reset on relaunch; persist it through `preferences.ts` (a new key;
  keep `name` / `updated` / `added` / `issues` values). Source: 1.3.3 L4 review.
- **#115 The bulk Enable confirmation shows a stale project count for a moment** after a Disable, until project
  placements reload (pre-existing; seen in 1.3.3 L4's fixture checks). Source: 1.3.3 L4 report.
- **#124 Untested hook behaviours found by the `src/hooks` test audit.** None is a test the audit removed; each survived
  every planted bug or no test sends its input. Saving a blank GitHub token draft (`useSettingsState.ts` ~:415 guard:
  without it Save sends `""` and removes the stored token); `useExploreState.ts` re-check after the clone (~:145),
  `isActive?.() ?? true`, `summary ?? null`; `useSyncOrchestration` announcing a new tool inside the selection under
  scan-only, and its `settingsSettled` / `scanSelectedToolsOnly` initial values; `useHarnessSelection`'s `folder_key`
  read (fixtures keep it equal to the key); the reporter's `toast.dismiss()` on opening the panel and View report while
  the panel is open; `VERBS` lacks `detach` / `dismissHealth` rows, so their `RELOAD_ON_THROW` is unguarded. Also listed:
  test-only exports (`useSharedDirConfirmation`'s `needsConfirmation` / `sharedLabels`, `newHarnessDeployTargets`,
  `redeployPendingCount`, `redeployOfferSignature`; `setSuccessToastMessage` has no production caller outside the
  reporter) and misleading test titles. Source: `test-audit/src-hooks/ledger.md` § "Found on the way" (PR #31).
- **#123 `run("update", [])` may send `refreshManagedSkills([])`.** `useSkillActions.ts` ~:293 exempts `update` from the
  empty-selection early return (`verb !== "update"`), apparently meant for `"all"`; an empty or stale id list then
  refreshes with `[]`. Read 2026-12-30: the backend does nothing with `[]` (`refresh.rs` ~:414, ~:453–468: no
  threads, no guard, an empty report); the frontend then shows a success-toned headline with zero done and reloads the
  catalog. Reachable from a notification about a deleted skill (`NotificationsModal.tsx` ~:292). Source: `src/hooks`
  test audit reader (PR #31, `test-audit/src-hooks/ledger.md` § useSkillActions "Found on the way").
- **#122 Add by GitHub shorthand records the skill as a local source.** Typing `owner/repo` (seen with
  `astarktc/agent-skills`) in the Add dialog's GitHub URL field installs the skill, and the stored source reads
  **local**, not git, so it is not a repo-backed row (no Update from the remote) until the operator re-points it to the
  full `https://github.com/owner/repo` URL. The shorthand is a documented input (`core/git_acquisition.rs` ~:640–654,
  `looks_like_github_shorthand`), so either the stored `source_type` / `source_ref` should be the normalized GitHub
  URL or the field should refuse the shorthand. Traced by reading 2026-12-30, **not confirmed**: the Add path passes
  `kind: "git"` with the raw text (`useAddSkillFlow.ts` ~:612–619) and records provenance `git` (`installer.rs` ~:488);
  `repoInfo("owner/repo")` returns null (`skillPresentation.ts` ~:224–243), so the repo link and grouping are lost,
  which may be what was seen. Inspect the stored row on a Mac that has one before fixing.
  Source: operator, 2026-11-30 (found while adding a skill on both Macs).
- **#121 The skill file browser's reads are unfenced.** `list_skill_files` / `read_skill_file` take any
  `central_path` from the frontend (`commands/mod.rs:1547`, `:1568`), unlike the occupant reads that ticket 16 fenced
  to reported paths (`admit_occupant`). Admit only a recorded Library copy or an Explore preview clone. Source: round 20
  ticket 16 implementer report (2026-11-18).
- **#119 Library writes hardened against a concurrent same-user process.** Today's scope (CONTEXT.md, Artifact
  removal) treats another process swapping entries inside the Library while the app acts as out of scope. Ticket 19's
  review round 2 (`reviews/round20-t19-names-review.md`, findings 3–6) listed what hardening would take:
  - populate private staging through held directory handles, with no-follow, exclusive creates;
  - carry the published entry's identity into rollback (`install_finalize.rs:623–629`), and refuse to delete a
    different occupant;
  - make `no_replace`'s fallback fail closed, or replace it, on filesystems without an exclusive rename;
  - bind Windows's held directory against a replaceable reparse point;
  - give `move_old_central_aside` the no-replace primitive, with #50.

  Decide first whether the scope should change at all. A same-user process can already rewrite every file the user
  owns. Source: this review; `core/no_replace.rs` module doc.
- **#117 A failed cache refetch can delete an entry another thread is copying from.** `fetch_through_cache`'s retry
  after a failed refetch (`remove_entry`) does not check the reader leases that round 20 ticket 04 added
  (`CachedCheckout`). Clean Now and the age-out do check them. This predates ticket 04. Read 2026-12-30: both
  fixes first suggested here fail. `with_idle_entry` would try-lock the key the fetch already holds, so it always
  reports busy; waiting for readers can deadlock on itself, because following an upstream link takes the next checkout
  before releasing its own lease (`git_acquisition.rs` ~:501–502). Check `readers` under the held lock and refuse, or
  fetch into a new directory. Two more of the same kind: a successful refetch resets the tree in place under a reader
  (`git_fetcher.rs` ~:213–225), and the first failed fetch deletes a usable entry even when the cause is the network
  (`git_cache.rs` ~:369–383). Source: round 20 t04 report; `reviews/round20-pre-11-15-read-only-studies.md` § S3.
- **#111 Registry drift check.** A scheduled workflow (like `update-featured-skills.yml`) diffs `vercel-labs/skills`'
  `src/agents.ts`, the ACP registry (`agentclientprotocol/registry`) and the upstream fork's registry against
  `TOOL_ADAPTERS`, and opens an issue on a new or changed row — replacing manual audits like this session's. Operator
  2026-11-05: worth designing. Source: this session.
- **#118 QwenPaw's folder correction (deferred from Wave B, Q13).** The row targets `~/.copaw/skill_pool`, which is right
  only for legacy installs: the root is `~/.qwenpaw` unless `~/.copaw` exists, a first-existing-root rule the registry
  can't express. Pool skills may also need a `skill.json` manifest and a per-workspace broadcast to reach an agent
  (UNKNOWN). Verify on a real install, then correct through #108's redeploy and add detect `.qwenpaw`. Source:
  `docs/design-inputs/2026-11-05-harness-candidates-and-shared-dir-reads.md` I6; `round20/spec.md` § Wave B Q13.
- **#85 Projects matrix keyboard model (ticket 17 audit N1, carried by ticket 23).** The matrix is a plain Tab walk:
  127 Tab presses from the first to the last cell of the 25-skill fixture matrix (`archive/round19/review/ticket-17-audit.md`
  § N1). Ticket 23 decided the ⌘K palette's keys define no grid model, so this is its own ticket: spatial/roving
  navigation (arrow keys across cells, one Tab stop per row or per matrix), named cell actions, a clear Tab exit —
  designed and tested as a complete interaction model, not `role=grid` on the current table. CHANGELOG 1.3.0 (:200) and
  1.3.1 (:102) list it as a known limitation. Source: ticket 23 Comments 2026-10-02 and 2026-11-02.
- **#86 The matrix publishes no selection to the surface module.** `useSurfaceState` has a selection slot per
  surface (D4), but `AssignmentMatrix`'s checkboxes are mutation controls, not a producer of `selection.matrix` — so
  the ⌘K palette's selection verbs are My Skills-only, and the bulk rail cannot exist on Projects. Decide whether the
  matrix should have a selection (checked rows → bulk assign / unassign / resync through the door) and, if so, build
  it with #85's keymap. Source: ticket 23 Result "Deliberately left", 2026-11-02.
- **#66 One multi-skill delete command (round 19 ticket 13)** — `delete_managed_skill` takes one skill; the bulk rail's Remove loops it inside one `runAction` (failures collected, one `RemovalReport` fold — the rail's report dialog counts "N of M not deleted"). Add `delete_managed_skills(ids)` under one `serialized` section answering one report so a whole-command failure mid-batch still carries the settled rows (same class as #64 (1)). Source: ticket 13 Result "Delete batch shape".
- **#65 Inspector metadata the wire does not carry (round 19 ticket 12, audit I9)** — three D15/D18/D22 clauses shipped honestly degraded because `ManagedSkillDto` / `SkillTargetDto` lack the fields: (1) a **typed settled error per target row** (`last_error` classified as `CommandError` where it settles, exported through specta, folded once by `skillHealth`) so a target row can read "permission denied" / "Overwrite and retry" instead of state words — today the inspector's Retry raises the ask from its fresh report and the row shows product-state copy only; (2) the **recorded git ref/SHA** on the skill (the store has it; the DTO does not) for the Upstream section's revision line (also #62's input); (3) a **detached-origin path** kept on Detach so the provenance line can read "Detached from ~/…" (today Detach clears source metadata and the line reads "No upstream — Refresh skips it"). Never hand-mirror these in TS; each is derive + `cargo test` + shim re-export. Source: `archive/round19/review/ticket-12-audit.md` § I9; ticket 12 Result "BACKLOG follow-ups".
- **#64 Four accepted command-API compromises from round 19 ticket 09** — each ships in 1.3.0 under one outer lifecycle action with one ask/fold/run, but falls short of one-command-per-operator-action: (1) project assign/unassign over several skills is one `bulk_assign_skill` / `bulk_unassign_skill` per skill → a multi-skill command that still carries settled partial reports when a later skill fails whole-command; (2) Deploy all is Enable then first sync, two commands over disjoint partitions (no atomic cross-partition promise) → a combined backend surface; (3) a successfully answered project collision row is dropped from the Update/Edit report (`resolve_project_collisions` returns no sync mode; views are re-read) → a lossless typed settled-target representation before any consumer treats the array as a complete audit (narrower since round 20 ticket 16: `mergePropagationRetry` keeps `declined`, `overwritten` and `failed`; an answered row that came back `synced`, `skipped` or `already_assigned` still disappears); (4) the Enable retry re-runs the whole scope with overrides (it reselects only still-disabled rows) → a pair-exact answered-pair Enable API, keeping the tests that unrelated completed pairs stay untouched. Source: `archive/round19/review/ticket-09-review.md` § Re-review ("Four command-API compromises").
- **#48 Network-boundary lint** — a build-failing script that finds every `reqwest::Client` / `git2::FetchOptions` / `Repository::clone`
  outside one module (we construct clients in several). The proxy feature it guards upstream is not wanted. Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §B4.
- **#62 Passive upstream update check** — a read-only "check upstream" that compares the recorded SHA with the remote (Contents API /
  `ls-remote`) and surfaces `Update available` on the row and in the inspector without acquiring or applying; Refresh (all) stays the
  apply step. Decide the anchor with #59 (branch commit vs subtree SHA) before building. Source: round 18 bake-off, both prototypes
  rendered a state the backend cannot produce (`.scratch/archive/round18/spec.md` § Bake-off).
- **#50 `PreparedDirReplacement` mechanics** behind `finalize_update`'s backup and Propagation's copy re-materialisation — port the
  staging/backup/rollback, drop its read-time compare-and-swap hash (ADR-0005). Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §B6.
  **Before ticket 14** (it lets the operator choose copy mode for any folder; today only Deep Agents Code copies).
  What #129's fix (PR #33) left, read and not run: `sync_engine::copy_with_overwrite` still removes the occupant
  (~:359) before the copy starts (~:367), so a copy that fails partway (a full disk, an unreadable source file, a
  source that vanishes in between) loses the folder it replaced, and the next Refresh asks about the app's own debris;
  an existing but **empty** Library folder passes the source check (~:466) and an empty copy replaces the deployed
  one; the global batch creates the harness's skills folder before the engine refuses (`global_sync.rs` ~:191).
  `redeploy.rs` `staged_replace` already stages beside the occupant and swaps by atomic exchange (refused where the
  OS has none, Windows included): compare before porting. ADR-0005 bars re-hashing the managed central copy only;
  ADR-0007 still requires hashing the target before replacement.

## Parked — needs a product decision before it is work

- **#77 Re-point renames to the upstream name by default.** Change source to a folder with a different skill name keeps
  the managed name and takes the new bytes. The operator wants *"it rename by default or give me a choice … the
  renaming should be default for sure"* (an upstream rename). A rename moves every target folder (global and project)
  and the central dir, and touches Edits and health keys. Decide the default and the override. Source: `archive/round19/issues/18-operator-think-aloud.md` § Findings (P4·Q2).
- **#51 Tags** — clean backend port (2 tables / 9 store methods / 7 commands) but answers "how do I find it", which the repo grouping
  (1.2.2) and wildcard search (1.1.9) already answer at ~80 skills; #52 answers "what is active". Decide at ~150 skills. Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §B5.
- **#59 Subtree-SHA update anchor** (record the skill subdirectory's tree SHA, not the branch commit, so monorepo commits elsewhere
  never trigger a refresh or an Edit-conflict check) — changes what "upstream changed" means for every git row; decide with #26.
  Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §C9.
- **#61 Broaden localisation** to the top ~5 languages via machine translation, once the copy pass (round 19 `clarify`) has settled EN.
  ZH was removed in round 18 (unverifiable upstream inheritance; `git show <sha>:src/i18n/resources.ts` recovers it). Source: operator,
  2026-09-24, `archive/round18/issues/03`.
- **#60 Smaller peer-derived ideas, one line so they stay findable**: provenance backfill for imported skills from `npx skills`
  lockfiles (§C10); `metadata.targets` frontmatter as per-harness routing (§C11); per-tool "hold at previous central copy" pin (§C12);
  web mode from the CLI binary after #54 (§E10). Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md`.

## Future efforts — decided as "yes, someday", each needs its own grill/spec before it is work

- **#26 Skill Edit V2 / Fork** (keep upstream, layer operator edits, replay on Update, flag conflicts). Edit V1 is
  the foundation; Manifest module is the write door. Source: `archive/round7/issues/02:19`, `archive/round10/issues/04:35`.
  Design references (2026-09-24): Skillfile's `pin`/`diff`/`resolve` patch overlay — still the only structured one in the field;
  SkillDock's per-hunk diff / revert / push-back as the owned-skill upstream-PR path; upstream's `device_sync/merge.rs` +
  `text_merge.rs` as a pure three-way planner. `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §C13–C14.
- **#38 Add skills via `npx skill add …`-style commands**, not only GitHub repo URLs. Source: operator, 2026-09-22.
- **#40 Harness-specific detection/deployment audit** (detection half absorbed by ticket 34 2026-11-02, now #92; the deployment half — e.g. `openai.yaml` for Codex — stays here) — what does and doesn't exist per Tool (e.g. `openai.yaml`
  deployment for Codex). Source: operator, 2026-09-22. Detection half is #56; adapter rows are #45. Upstream still has the
  skills-only-footprint bug we fixed in 1.2.17 — keep `is_installed_in` when copying rows (`docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §A4).
- **#41 Repo scan finds both a Codex and a Claude Code variant of one skill** — keep both, collapse, or
  something else; needs analysis, likely absorbs part of #40. Source: operator, 2026-09-22.
- **#53 Scheduled `Refresh (all)`** via the OS scheduler — port upstream's `system_scheduler.rs` builders; needs a headless entry and
  a cross-process lock (Mutation guard is process-wide only). Not upstream's `auto_update.rs`. Operator evidence (round 19 think-aloud, P7): he assumes his morning starts after an automatic schedule has refreshed (since D34 an Update deploys nothing new, so a schedule adds no Deployments). **Unattended runs (operator 2026-11-05):** designed with #74's persistence half — a backend-written run log (each run's raw report plus action metadata, retention-bounded, folded by the frontend on load), the only record a run with no window open can leave, and what the Notifications panel reads after a relaunch. Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §B3, §E6.
- **#54 `skillshub` CLI (or MCP) on the Rust core, sharing the DB** — sessions, the session-end audit and a Mac over SSH act without
  the GUI. Grill first: changes what the app is. Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §C3.
- **#55 Declarative library manifest — sync the roster, not the bytes** (sources, tool selection, project assignments, Edits;
  versioned in `~/Projects/agent-skills`; the doctor view's diff target). The two-Mac gap upstream's device sync does not fill.
  Grill first. Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §C4.
- **#56 Custom tool rows + generic `~/.*/skills` sweep + vendored `vercel-labs/skills` `agents.ts` behind a verified tier** — one
  detection effort (`ToolKey = Builtin \| Custom`, the Tools page showing the matched detect dir); absorbs the detection half of #40.
  Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §C5–C7, §D3.
- **#57 Presets / kits as desired state with drift** ("BDA kit" applied to a new project or Mac). Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §C8.
- **#58 Doctor / usage view** — resident-vs-body token cost per skill/harness with a residency ladder (asm's design), effective skill
  set incl. plugin-provided skills (kitter's `effective_skills.rs`), drskill's fired-in-30-days data. Source: `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §D1–D2.

## Dropped by name (recorded so nobody requeues them)

- A mutation queue — D19's "one mutation at a time" is permanent: a second action is refused with its reason, never queued
  (operator 2026-11-05). `archive/round19/spec.md` § Closure — 2026-11-05.
- Suppressing the switch-thumb and bulk-rail motion for keyboard input (Emil's literal rule) — both are 120 ms,
  contract-named and fire once (operator 2026-11-05). Same closure block.
- Reporting bugs to the upstream `qufei1993/skills-hub` — the repo detached from that fork network; no upstream issues or
  PRs (operator 2026-11-05; e.g. ticket 28's exec-bit loss).
- VoiceOver / reduced-motion checks on a release smoke — never (operator 2026-11-05; AGENTS.md § Release).
- Upstream v0.10 multi-device sync as built — syncs bytes + tags, not targets/projects/Edits; would shadow `agent-skills`; bypasses
  finalize; open data-loss PRs #157/#158. #55 is the answer. `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §F.
- Upstream `tool_distribution.rs` (a copy-refresh helper, not project sync — Propagation covers it), `skill_issues.rs` (substring
  classification of error prose), `auto_update.rs` run loop (`AppHandle` + settings-KV progress), recycle bin as built (deletes the
  row inside the archive — ADR-0002), GitHub proxy, discovery-scan settings as a second list, install-scope choice at Add, CC plugin
  discovery in onboarding, tool-hiding, avatars, tray, Korean, the v0.8 CSS. `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §F.
- Upstream *patterns*: `CODE|…` string errors in any form, settings table as per-row state, read-time re-hashing, `AppHandle` in
  core, a second tool catalog in commands, feature modules importing other features' internals. `docs/design-inputs/2026-09-24-upstream-v0.10-and-field-survey.md` §F.

- Modal/route-state ownership module (round-9 panel #9) — dropped, round-10 decisions Q10 ("backlog note only").
- Virtual-group capability as AND of constituents — rejected, v-next ticket 36 (capability is the group's own registry fact).
- `NameIntent::FolderDerived` variant — rejected, v-next ticket 34:66 (variants express naming policy).
- Backend defaults over the wire — rejected, v-next ticket 34:72 (pre-load placeholders still needed).
- ts-rs type generation — superseded by tauri-specta, v-next map:54.
- Double single-action toast, fence rules, override convergence — fixed (round 9/10), not open.
- Operator smoke of a release — not a queue item: the operator installs each GitHub release build and smokes that.
- Pin "unknown status + copy + matching hash → Synced" as an integration test — declined, v-next 35:41; stored-string tests exist.
- Old nonempty Explore preview cache validation (#16) — startup wipes `.explore-cache` (`lib.rs:179`); round16 spec.
- Permissioned Cursor symlink smoke (#17) and Cursor-through-junction on Windows (#18 facet b) — no Cursor on any
  operator host; vendor docs; `supports_symlink` is the revert lever; round16 spec.
- Notification history persistence (#21) — per-row `last_error` is the durable record; round16 spec. **Reopened as #74** (operator evidence, 2026-10-27).
- Bulk local Re-point (#23) — never hit; its own effort if demand shows; round16 spec.
- WSL ↔ Windows path translation (#24), GitHub API ancestor-symlink (#25) — explicit exclusions, no new evidence; round16 spec.
- Collapse the three unsync commands (#27) — uniform since round 15; distinct toasts remain the reason; round16 spec.
  Moot since 1.3.0: round 19 ticket 01 replaced all three with Disable / Enable.
- Decouple `update_managed_skill` from the batch signature (#28 half) — "a batch of one" is the documented design; round16 spec.
- Document `content_identity::record`'s upsert (#29) — doc + 2-line body already say it; round16 spec.
