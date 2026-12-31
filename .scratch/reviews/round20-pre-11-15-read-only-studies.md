# Round 20, before tickets 11–15: three read-only studies (2026-12-30)

- **What this is:** three studies run beside ticket 21, each by a fresh reader and then challenged by a second fresh
  reader told to break its strongest claim. All readers were Opus 5.6 (high) through Pi, in worktrees pinned to one
  local commit whose source is `origin/main` `5dedcb65` (2026-12-30), before ticket 21 merged. Line numbers are that
  commit's: ticket 21 (`99103ffe`) has since moved lines in `redeploy.rs`, `placement.rs`, `skill_files.rs`,
  `occupants.rs`, `overwriteAsk.ts`, `reportOutcome.ts` and the fixture.
- **Nothing was run.** No build, test, benchmark or app. Every "would fail", count and "reachable" below is an
  argument from reading. "Inferred" marks a consequence of code tickets 11–15 have not written yet.
- **Use:** the "extend" rows are carried as dated comments on tickets 11–15; new work is BACKLOG #129–#132; stale
  BACKLOG text was corrected in place (#94, #117, #122, #123, #64). Verify a row against the code before building on
  it.
- `core/` means `src-tauri/src/core/`.

## S2: architecture (which examples would tickets 11–15 copy?)

A reader who saw only tickets 11–15 and the code picked the implementations to copy. A second compared those picks
with `archive/arch-deepening/spec.md`, `archive/round18/review/architecture.md`, `archive/round19/spec.md` D4/D7 and
its closure, ticket 10's carry-overs and ADRs 0002/0005/0007. A third tried to break the proposed simplification.

**The picks mostly match the record.** Agreed: the global redeploy's plan/execute for 11; `switch_redeployed_rows`
(one transaction) over the V8 SQL re-key; Move Library folder's preview → ask → one mutation for every setting write
in 12, 14, 15 (the spec names `CentralRepoPath` as the precedent); `useRedeploy.run` for the one ask; the pure folds
(`syncedStrip`, `bulkCounts`, `matrixColumns`); `staged_replace` for a link → copy switch.

**Where the record chose otherwise:** one `folder_missing` skip per project (`project_sync.rs:416-420`) against the
spec's per-move `skipped { folder_missing | disabled }` (§ Redeploy, Report). Decide the grain before ticket 11's
wire type exists.

**Examples the record names that the fresh reader missed:** `global_sync::moved_elsewhere` (`global_sync.rs:785`,
the batch refuses to orphan an unmoved artifact; project sync has no counterpart); arch-deepening Q9/Q10 (lock at
entry points, composites call the unlocked seam); `skill_health`'s typed error stored where the outcome settles
(for 13's failure wording and #65 (1)); V12's presence-guarded migration (for 11's journal and assignment columns).

### The three traces

- **Folder policy.** `placement::own_folder` (`placement.rs:300`) answers identity ("which folder is this row in");
  `serving_folder` (`:289`) answers policy ("which folder should serve this harness") and today returns `own_folder`
  for every key, so callers use the two interchangeably. Twelve production sites pass `PlacementSettings::default()`.
  Necessary adapters (they pass or translate): `global_sync.rs:442`, `redeploy.rs:459`, `commands/mod.rs:548`, `:594`,
  `catalog.rs:250`. Second owners once ticket 12 lands (they ask identity and would get policy):
  `settings.rs:785` `is_global_folder`, `skill_disable.rs:198` `global_folder`, `project_sync.rs:195`
  `project_folder` (mixed), `placement.rs:536` (readers of a dir: wants the harness's **own** dir), `placement.rs:594`
  `folder_reachable` (must be served **or** owned), `global_sync.rs:464` (a separate reachability rule). Deploy mode
  has one owner, `folder_mode` (`placement.rs:429`); it is re-derived at `global_sync.rs:952`, `propagation.rs:139`,
  `redeploy.rs:905` (all through `capability_entry`, so they agree today and would miss ticket 14's overrides),
  `library_move.rs:2204` (`adapter_by_key`: can already differ for a shared folder with a copy-only member; none
  ships), and a hard-coded `SyncMode::Symlink` at `project_sync.rs:309`, `:614`. Frontend: `setHarnessSelected`
  groups by `folder_key` (`useSyncOrchestration.ts:835`); the Add picker and the shared-dir ask use `shared_with`
  (`catalog.rs:118-124`, own-folder identity).
- **Answers.** Sync batch, install, import, Enable, Propagation and project collisions bind an answer to skill, row
  key and path; Keep means the row is `disabled`. Only the redeploy binds to row and journal identity; its Keep means
  the old Deployment stays and the move is pending (story 10). Every Keep difference is decided on the record; the
  per-row copy separates them (`overwriteAsk.ts:639-646`). For ticket 11: a project answer needs the row id as well
  as the path (ticket 10 review round 1, finding 2).
- **Report truth.** Core classifies each row where it settles; `reportOutcome.ts` folds once per report shape. The
  folds are single readers except `installOutcome` (`addFlow.ts` words the same rows for the Result step). A later
  layer still drops or re-decides in four places: #64 (3), narrower since ticket 16 (an answered row that came back
  `synced`, `skipped` or `already_assigned` still disappears from the Update/Edit report); `TOOL_NOT_WRITABLE`, which
  core reports `Skipped` and the frontend turns back into a failure at `reportOutcome.ts:597`, `:1281`, `:1587` and
  `addFlow.ts:174` (declined by design in v-next ticket 03 §4; four overrides suggest reopening it); `REDEPLOY_PENDING`
  in a bulk deploy, only counted (ticket 12, Sol 101); skipped Propagation rows raise no entry (harmless today).

### The simplification, and what survived the challenge

**Proposed:** before ticket 11, split identity from policy in placement, with one door each.

**Challenge verdict: holds with conditions; do it as the first backend-only commit of ticket 12, not before 11.**
The premise holds (no key where the two differ today). The split does nothing until the answers differ, so no test
could fail without it before ticket 12. If ticket 12 only fills in `serving_folder`, these follow (inferred):

- **A lost row on Enable.** `skill_disable.rs:454` `take_disabled` deletes the disabled `pi` row;
  `global_sync.rs:450`/`:571` then answers `.agents` for `pi`, the `row_folder == target` filter drops the planned
  row, and at skill grain nothing restores it.
- **The saved selection loses Pi.** 1.3.5 already ships `global_selected_folders_v2`, so the startup migration
  returns early (`settings.rs:389`); a policy check drops a stored `pi`, an identity check keeps it but
  `harnesses_served_by(["pi"])` returns nothing, so the UI omits Pi and the next save loses it.
- **A second copy.** An unmoved `pi` row is not among `.agents`' rows, so the batch writes there too
  (`global_sync.rs:550`, `:799`).
- **Silent preference-off.** If the new settings field derives `Default`, all twelve default callers run with the
  preference off.

Conditions on the design: identity must not claim to say where an artifact is (location is `target_path`; a
pre-1.3.5 `kimi_cli` row sits in Amp's folder); the batch and Enable need an identity route to an unmoved folder
(`place` lists only folders that serve a harness, `placement.rs:195-229`); the saved selection needs both answers;
harness keys must still be accepted through `row_folder` (`core/tests/skill_disable.rs:1813`, `:1826`). The proposed
invariant "a disabled row holds back writes to the folder placement would move it to" is too broad: it blocks Enable
and contradicts Q24. Suggested first commit of 12: remove `Default` from `PlacementSettings` so the compiler finds
every caller; point `global_folder` at `row_folder`; leave `project_folder`'s split to 15; add a test-only "Pi served
by `.agents`" setting with tests for Enable, Disable, batch, selection and redeploy on an unmoved `pi` row. Callers
the proposer missed: `useSkillActions.ts:489` (Retry filter through `folderOf`), `skillPresentation.ts:1078-1096`
(strip marks), `bulkCounts.ts:251` (arrivals), and the fixture's one `globalFolderOf`
(`src/fixtures/backend.ts:593`, `:1217`, `:1306`, `:1330`, `:2047`, `:2420`).

### BACKLOG items against tickets 11–15

| Item | Evidence at `0b51c452` | Tickets 11–15 | Second owner, or missing adapter? |
|---|---|---|---|
| #64 (1) | true (`useProjectState.ts:513`, `:535`) | untouched; cheaper with 15 | missing batch command |
| #64 (2) | true (`useSkillActions.ts:804-805`) | untouched | two adapters over disjoint work |
| #64 (3) | partly fixed by 16 | untouched | lossy fold |
| #64 (4) | true (`useSyncOrchestration.ts:616-618`) | cheaper with 13 | missing pair-exact interface |
| #65 (1) | true (no typed error on `SkillTargetDto`) | extend 13 (NB1) | missing adapter |
| #65 (2), (3) | true (`unlocatable.rs:101-108` for 3) | untouched | missing adapter / stored fact |
| #66 | true (`useSkillActions.ts:698-712`) | untouched | missing batch command |
| #85, #86 | true (`useSurfaceState.ts:66` slot unused) | after 15 (it changes the columns) | missing model / unused seam |
| #93 | true (`BulkRail.tsx:55`) | untouched | missing presentation |
| #94 | half stale: Update now verifies and rewrites a missing link (`propagation.rs:151-163`) | untouched | missing global counterpart of the project reconcile |
| #113 | true | cheaper with 12 (the copy often no longer occupies the target) | ordering defect |
| #125 | true (`useNewHarnessesDeploy.ts:62` deploys `"all"`) | 13 rewrites the ask, not the scope | missing product policy |
| #126 | true (`skill_disable.rs:444-459`) | cheaper with 13; worse with 12 if unmoved rows are lost | missing pair-grain batch |
| #127 | true (`tool_adapters/mod.rs:504`) | 12's detected-only cards make a miss more visible | missing detection fact |
| #128 | supported by reading: status is read once (`useToolCatalog.ts:30-31`), core re-detects per operation | worse with 12 (preview and cards could disagree) | stale reader, not a second owner |

## S3: performance (Refresh, fan-out, probes, cache leases)

Counts are read off the code; nothing was timed. S skills, P projects, T folders, F files per skill, R repos.

- **Refresh never stops early for an unchanged skill.** `source_revision` is written and never compared in core. A
  warm run (fresh cache, nothing changed) still re-acquires, renames, hashes, upserts and deletes a backup per skill;
  only healthy link targets are then skipped. The GitHub fast path never touches the clone cache, so cold and warm
  cost the same there (`git_acquisition.rs:274-279`, `:378-405`). Under the guard: 12 store queries per skill without
  an Edit.
- **What scales with S × P × T, and whether it must:**

| Repeated work | `file:line` | Multiplier | Required? |
|---|---|---|---|
| Library identity derived per written row | `project_sync.rs:171`, `propagation.rs:330`, `global_sync.rs:220`, `propagation.rs:504`; derivation `removal_fence.rs:169-202` | rows × (2S+1) path resolutions; 0 for healthy links in Refresh, every row in Sync All | avoidable within project re-sync only (see below) |
| Link verification | `propagation.rs:150-161` | S × (T_g + P×T_p) | required: ADR-0007, evidence read when acting |
| Project row read | `propagation.rs:611` | S×P×T queries, P answers | avoidable within one guard hold |
| Project root check | `propagation.rs:619` | S×P×T | required: never recreate a vanished root |
| Skill read, Sync All | `project_sync.rs:771` | S×P×T queries, S answers | avoidable within one guard hold |
| Row write, Sync All | `project_sync.rs:179` | S×P×T fully synced commits | unknown: per-row settlement matters after a crash |
| Listing probes | `project_sync.rs:1327`, `:1336` | S×P×T × 2 | target probe required |
| Collision owner scan | `ownership.rs:183-226` | collisions × all rows | the final ownership check is required; the scan could be an index |
| Central hash | `install_finalize.rs:434` | S×F (twice with an Edit) | required: ADR-0005 |
| Backup sweep | `install_finalize.rs:469` | about S² | avoidable (age-based, best-effort) |

- **Cache leases.** A fetch holds its key lock and takes a reader lease; Clean Now and the age-out check
  `with_idle_entry`. The clean retry (`git_cache.rs:382`) and an ordinary refetch (`git_fetcher.rs:213-225`, resets
  the tree in place) do not. No guard / key-lock cycle found.
- **Failure paths.** A dead repo costs two attempts per skill, never remembered; the first failure deletes the cache
  entry even when the cause is the network (`git_cache.rs:369-383`). A failed copy write has already removed the old
  copy (`sync_engine.rs:365-375`), so the next Refresh asks about the app's own debris. Cancel during apply is
  ignored (`refresh.rs:283-324`).

### The best idea, and what survived the challenge

**Proposed:** in "Sync all projects" derive the protected library once per operation instead of once per row
(S=100, P=5, T=4 fully assigned: about 404,000 path resolutions against about 2,200).

**Challenge verdict: the counts hold; the safety holds only for project re-sync; whether it pays is unknown.**

- Every write does force the derivation, healthy links included (the already-correct-link test comes after
  admission, `sync_engine.rs:311`). The per-row total for a healthy link is 3 connections, 2 reads, 1 commit and
  2S+2 path resolutions.
- "Once per operation" is too broad. Anything that writes or deletes a central copy in the same guarded section must
  rebuild: Refresh members, Add candidates, import groups, multi-skill Delete. `Lineage::of` swallows resolution
  errors (`removal_fence.rs:820-840`), so a transient failure would be remembered for the whole run. Leave the
  redeploy's per-move value (`redeploy.rs:1116`) and the removal's (`artifact_removal.rs:1219`, `:1269`, `:1292`)
  alone.
- **No test would notice a wrong sharing scope.** `core/tests/{project_sync,propagation,refresh}.rs` hold no
  destination or removal refusal assertion. Tests come first.
- **The rival is strong.** Each row also opens its own SQLite connection and commits with `synchronous = FULL`
  (`skill_store.rs:2321-2341`). The derivation grows with S; the commit does not. Reading cannot say which dominates.
- **Cheaper alternatives:** (1) return early for a row already `synced`, holding its claim, whose link checks as ours,
  as Propagation does (`propagation.rs:150`): it also removes the commit; keep `source.is_dir()`, and `synced_at`
  must still move (`core/tests/project_sync.rs:3135`, `ProjectsPage.tsx:243`). (2) Deduplicate holder paths before
  resolving them (`removal_fence.rs:195`): about half the derivation at every site, no staleness. Moving the link
  test ahead of admission for all rows is worse: it could record a claim on a path inside the Library.

### The experiment (not run)

- **Workloads**, built from temp roots, a temp database and bare repos over `file://`: **small** S=80, P=5, F=8, R=15,
  4 global folders, 2 per project, 20 skills per project (200 project rows), 60 git and 20 local sources; **large**
  S=200, P=10, F=4, R=10, 5 folders each way, everything assigned (10,000 rows; a stress case, not a library anyone
  has: the only real figure is 114 skills, 51 assigned nowhere, BACKLOG #125). **Sweep:** hold rows at 2,000 and add
  unassigned skills (S = 50, 100, 200).
- **Scenarios:** cold Refresh; warm Refresh with nothing changed; one skill changed; one repo failing; cancel midway;
  Sync All with everything healthy (the decisive one).
- **Collect:** store queries by name, successful bodies of `ProtectedLibrary::roots()`, path resolutions, stats,
  hashes and bytes hashed, git processes by subcommand, row writes; wall time per phase, guard hold per skill and per
  operation, time in the derivation and in store calls. Twelve repetitions per cell, first two discarded, median and
  interquartile range, baseline and variant alternated.
- **Arms:** shared library within project re-sync; early return for healthy rows; holder-path dedupe.
- **What would disprove the idea:** derivations on a healthy Sync All are not exactly the (non-zero) row count, or do
  not fall to one when shared; time per row stays flat (within the interquartile range) as S grows at fixed rows,
  which means store commits dominate; on the realistic shape (S about 80–114) the median guard hold falls by less
  than 15% or less than the interquartile range; any aliased-folder, split-library or refusal test changes result.
  Negative control: an all-link warm Refresh on link-capable harnesses shows zero derivations before and after.
- **Instrumentation that does not exist:** counters in `SkillStore::with_conn`, `ProtectedLibrary::roots`,
  `Lineage::of`, `hash_dir`, and wait against hold time in `mutation_guard::serialized`. Available today:
  `on_progress`, the `AcquireFn` and `GithubApi` stubs, `SKILLS_HUB_PROFILE_IO=1`, `SKILLS_HUB_GIT_BIN`.

### BACKLOG items rechecked

- **#50** still real: finalize has backup and rollback; Propagation's copy path removes first and copies second.
  ADR-0005 bars re-hashing the managed central copy only; ADR-0007 still requires hashing the target before
  replacement. `redeploy.rs:1339-1366` already has a staged exchange to compare with.
- **#94** half stale (above). The listing half stands: `skill_catalog.rs:179-184`. A probe there is S×T_g
  `symlink_metadata` on rows already read. Trap: Edit builds its catalog entry inside the guard
  (`skill_edits.rs:95`, `:133`), so a try-lock there would skip.
- **#117** confirmed and wider. Both fixes it suggests fail as written: `with_idle_entry` would try-lock the key the
  fetch already holds; waiting for readers can deadlock on itself (`git_acquisition.rs:501-502`). A successful
  refetch also rewrites files under a reader.
- **#122** not confirmed: the Add path passes `kind: "git"` (`useAddSkillFlow.ts:612-619`) and records provenance
  `git` (`installer.rs:488`); `repoInfo("owner/repo")` returns null (`skillPresentation.ts:224-243`), which may be
  what was seen. Inspect the stored row first.
- **#123** harmless in the backend (`refresh.rs:414`, `:453-468`: no threads, no guard, empty report); the frontend
  then shows a success-toned headline and reloads the catalog. Reachable from a notification for a deleted skill
  (`NotificationsModal.tsx:292`).

## S4: tests (two keep thresholds on refresh / update / propagation)

All 55 tests of `core/tests/{refresh,skill_update,propagation}.rs` were read (R, U, P below). A paper comparison:
no test was cut or run, and no policy changes.

- **Kinds:** 0 mock-call mirrors (the injected `AcquireFn`, `GithubApi` and `MemoryStore` are the only mocks; the
  nearest misses assert a promised "never acquired" outcome); 3 real duplicates; 3 tests that cannot fail for the
  behaviour they name; 10 valuable but costly; 39 plain keeps.
- **Twelve borderline tests under two rules.** Under the stricter bar (keep only if the regression would interrupt
  other work, or it protects a high-consequence area) nine drop. Three of those lose a production behaviour with no
  surviving assertion: P:667 (a project path that is now a file is reported skipped, not failed), R:735 (Refresh
  acquires more than one skill at a time), R:775 (the acquire counter counts completions in order). None can lose
  operator files. P:379's input cannot come from production. R:19, R:992 and P:899's two halves stay covered
  elsewhere (`commands/tests/mutation_results.rs:324-329`, R:566, P:1254-1262 and
  `core/tests/global_sync.rs:1272`). The sample was chosen for disagreement: nine of twelve is not a rate.
- **The sharper effect is on weak tests.** P:418 ("a missing Library copy leaves the deployed copy in place") and
  R:908 ("concurrent fetches of one repository do not corrupt the cache entry") cannot fail for those contracts
  today. Our rule repairs them; the stricter rule, judging what they catch now, deletes them.
- **The simplification, challenged:** "P:854 repeats P:815" holds with conditions. The stated reason was wrong (P:815
  does not catch everything P:854 does); deleting P:854 is defensible only with P:1476 named as a second keeper and
  one unlikely gap accepted (a row minted only for uninstalled sharers, or an every-sharer-installed rule for
  never-synced rows only). Ticket 12 will force both tests to be restated together.
- **One scoped proof (not run):** in a throwaway worktree set `let source_missing = false;` at `propagation.rs:320`
  and run `cd src-tauri && cargo test --lib core::propagation::tests`. Expected: all green, P:418 included, which
  confirms it cannot fail for the guard. If P:418 goes red, the classification is wrong.

### Found on the way

- **A copy write removes the deployed copy before checking that the source exists** → BACKLOG #129.
- Untested: `propagation.rs:320`, `:649` (both missing-source guards, for copy-only harnesses); `git_cache.rs:295`
  (the key lock in `fetch_through_cache`); `refresh.rs:308` (a failed member followed by others), `:353` (the pool's
  upper bound), `:360` (cancel stops dispatch); `propagation.rs:464-491` (`resolve_target_collisions`: a disabled row,
  an unknown harness, a path holding the row's own artifact again); `PropagationSkip::UnknownTool`
  (`propagation.rs:270`, `:601`); Propagation recreating an owned link the operator deleted (`propagation.rs:150-161`)
  → BACKLOG #132.

## Consolidation

| Class | Finding | `file:line` | Consumer | Counterexample | Expected gain | Owner |
|---|---|---|---|---|---|---|
| genuinely new | A copy write removes the occupant before the source is checked | `sync_engine.rs:356-375` | project re-sync, global batch, collision answers | a copy-mode Deployment, its Library copy missing, "Sync this" on the cell that reads Missing | no loss of a deployed copy | #129 |
| genuinely new | Project rows store no path: a changed project dir repoints old rows before any redeploy | `skill_store.rs:304`, `artifact_removal.rs:781` | listing, resync, Delete, Library move | a Kilo project link in `.kilocode/skills`; upgrade, decline, Delete: the new path is absent, the old link orphaned | no orphans; project moves reuse the global plan | ticket 11 |
| genuinely new | Sync All derives the Library per written row | `project_sync.rs:171` | Sync All | sharing across a central write holds stale identities | rows × (2S+1) → 2S+1 resolutions (not measured) | #131 |
| genuinely new | Untested core behaviours and two tests that cannot fail for their contract | above | Refresh, Propagation, git cache | the scoped proof goes red | real guards on destructive and concurrent steps | #132 |
| extend | The 1.3.5 selection is never re-mapped; unmoved rows unreachable; Enable loses an unmoved disabled row; preference-off needs one row to become several; import leaves an identical original unreported; `shared_with` is own-folder identity | `settings.rs:389`, `placement.rs:590`, `skill_disable.rs:444`, `redeploy.rs:622-676`, `onboarding_import.rs:545-583`, `catalog.rs:118` | batch, Enable, cards, import | stored `claude_code, codex, pi` (inferred) | Q26 and Q30 hold for real upgraders | ticket 12 |
| extend | Retired keys need an alias on read; the journal needs a scope column on existing databases; the `folder_missing` grain | `settings.rs:738`, `skill_store.rs:50`, `project_sync.rs:416-420` | selection, Delete, journal finish | a `clawdbot` project row; a 1.3.5 database | safe upgrade | ticket 11 |
| extend | Copy → link never happens; link → copy always refuses on Windows; mode decided outside placement | `redeploy.rs:679`, `:1355`, `global_sync.rs:952` | mode change | an identical copy in a link folder is accepted | meets 14's criterion; a decision before the build | ticket 14 |
| extend | Typed target error; Undo shows on `disabled` alone (NB3) | `SkillTargetDto`, `TargetsSection.tsx:75` | `skillHealth`, inspector | "permission denied" shows only as a failed state | truthful repair copy | ticket 13, #65 (1) |
| extend | `alsoGlobal` compares a global folder key with a project harness key | `projectPresentation.ts:108` | matrix | Pi served globally by `agents_skills`, project column `pi` (inferred) | a true mark | ticket 15 |
| extend | Both suggested fixes fail; a refetch rewrites under a reader; a network failure deletes a usable entry | `git_cache.rs:232`, `:369-383` | parallel acquisition | a link-following fetch holds its own lease | correctness; one re-clone per repo avoided | #117 |
| extend | Copy replacement is not failure-atomic | `sync_engine.rs:365-375` | Propagation, sync | a copy fails halfway; the next Refresh asks about the app's own files | fewer false asks | #50 |
| extend | No early stop for an unchanged skill | `git_acquisition.rs:390-398` | Refresh | stopping on SHA alone skips Restore, link repair and health clearing | F + directories + 1 requests per skill (not measured) | #62 with #59 |
| existing ticket | Bulk pending skip has no useful line; fixture registry drift | `reportOutcome.ts:1278-1285`, `src/fixtures/registry.ts` | Notifications, fixture | Sol 101, Sol 106 | n/a | ticket 12 |
| existing ticket | Global rows not probed in the listing; an empty Update selection reaches the backend | `skill_catalog.rs:179`, `useSkillActions.ts:294` | My Skills, Notifications | a hand-deleted link reads Deployed | n/a | #94, #123 |
| already fixed | Update vouches for a missing global link | `propagation.rs:150-161` | Refresh | an absent link is rewritten | none | #94 text corrected |
| already fixed | #64 (3), in part: `declined`, `overwritten`, `failed` survive the retry merge | `overwriteAsk.ts` `mergePropagationRetry` | Update/Edit report | n/a | none | #64 text corrected |
| declined by design | Merge the two meanings of Keep | `redeploy.rs:843`, `project_sync.rs:1152` | the ask | story 10: "I want that Deployment to stay where it was, still working" | none | n/a |
| declined by design | A group's capability as the AND of its readers | `placement.rs:414` | mode | spec § Link vs copy: "never the AND of its members" | none | n/a |
| declined by design | Re-hash the central copy on read; reuse an earlier ownership observation; hold the guard for a whole Refresh | `content_identity.rs:38-48`, `ownership.rs:131`, `refresh.rs:317-318` | readers, writers | ADR-0005; ADR-0007; arch-deepening Q12 | none | n/a |
| declined by design | Drop R:19 or R:735 as redundant | R:19, R:735 | wire names, concurrency | `good-tests.md` Protected tests: wire formats; races and ordering | none | n/a |
| declined by design (reopen?) | Report `TOOL_NOT_WRITABLE` as failed in core | `reportOutcome.ts:597` | four frontend overrides | v-next ticket 03 §4 calls it expected-and-ignorable | one rule instead of five | Alex |
| unknown | One connection and one synced commit per store call | `skill_store.rs:2321` | everything | batching commits could lose settled rows in a crash | decide after measuring | #131 |
| unknown | Identical copies rewritten on every Refresh; the hash follows directory order | `propagation.rs:324`, `content_identity.rs:115` | copy folders | a mode-only upstream change has the same hash | needs a mode rule first | n/a |
| unknown | Concurrent project listings block each other's reconcile | `project_sync.rs:1422`, `useProjectState.ts:597` | dialogs loading all views | two views at once, no mutation (inferred) | up to P−1 skipped passes | #131 |
| unknown | Whether P:379 stays protected when only a test shadow creates its input | P:379 | none in production | a production row with no registry dir | about 40 lines | Alex |

## File ownership for tickets 11–15

Order: **11 → 12 → 13 → 14 → 15**, with #129 fixed before 14 (14 lets the operator choose copy mode for any folder).

| Shared file | First | Then | The later ticket may assume |
|---|---|---|---|
| `core/redeploy.rs`, `core/skill_store.rs` | 11 (both scopes; journal scope; assignment place) | 12 (one row to several), 14 (mode), 15 | one plan covers both tables; assignment rows record their place |
| `core/tool_adapters/mod.rs`, `README.md`, `core/tests/tool_adapters.rs` | 11 (project dirs, retirements) | 12 (global dirs) | Goose, OpenHands and Zencoder project dirs are done |
| `core/onboarding_import.rs` | 11 (former-dir scan) | 12 (import near-misses) | former dirs are scanned |
| `core/placement.rs`, `core/settings.rs` | 12 (first commit: identity and policy split, no `Default` on the settings) | 14 (mode levels), 15 (origin) | settings are loaded once per operation, per scope |
| `core/global_sync.rs`, `core/propagation.rs`, `core/skill_disable.rs` | 12 (unmoved rows) | 13 (Disable scope), 14 (mode) | unmoved rows are held back or moved, never duplicated |
| `core/project_sync.rs`, `core/project_ops.rs` | 11 | 14, 15 | unmoved project rows are never orphaned |
| `core/tool_adapters/catalog.rs`, `src/hooks/useToolCatalog.ts` | 12 (cards) | 13, 14, 15 | cards exist and are re-read after a setting change |
| `src/hooks/useRedeploy.ts`, `src/lib/overwriteAsk.ts`, `src/lib/reportOutcome.ts` | 11 | 12, 15 | project rows are asked and folded |
| `src/hooks/useSyncOrchestration.ts`, `src/hooks/useHarnessSelection.ts`, `DeployHarnessAsk.tsx` | 12 | 13 | the selection is folder keys |
| `HarnessesPane.tsx`, `src/lib/harnessPresentation.ts`, `src/hooks/useSettingsState.ts` | 12 | 14, 15 | cards own the layout |
| `src/lib/projectPresentation.ts`, `AssignmentMatrix.tsx` | 13 (NB2) | 15 (columns) | n/a |
| `commands/mod.rs`, `src-tauri/src/lib.rs`, `src/bindings/index.ts`, `src/i18n/resources.ts`, `src/fixtures/*`, `CONTEXT.md` | whoever holds the lane | n/a | regenerate bindings after each rebase |

Rules: (1) 11 and 12 never run in parallel, though both are blocked only by 10: they edit the same registry rows, the
redeploy plan and the import. (2) 13 and 14 do not run their core parts in parallel (`skill_disable.rs`, the catalog,
the bindings); their UI parts can overlap. (3) 12 does not reach a release without 13: between them, harness-keyed
controls act on shared folders (ticket 17 ships both). (4) Decide before 11 starts: the `folder_missing` grain, and
whether a project row stores its path or the registry gains former project dirs. Decide before 14 starts: what a
link → copy switch does on Windows, where every replacement is refused today.
