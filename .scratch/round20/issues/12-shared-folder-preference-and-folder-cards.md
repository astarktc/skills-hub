# 12: Shared-folder preference and the Harnesses pane's folder cards

Status: claimed

**Blocked by:** 10.

**Spec:** `.scratch/round20/spec.md` § Wave B spec → § Placement (the serving rule), § Settings and the Harnesses pane;
grill Q14–Q17, Q20, Q24, Q26, Q30, Q31; user stories 20–32, 38–41. Absorbs BACKLOG **#109** (global scope) and
**#116**.

**What to build:** with the preference on (the default), choose one intended folder per harness. One Deployment
per intended folder is the end state, not a restriction during migration (spec § While a move is pending). The
Harnesses pane shows one **folder card** per folder written: one switch per card, harness names first, and every
installed harness that sees the folder listed. **Save and Apply are separate** (operator 2027-01-02, spec § Save
and Apply; supersedes mandatory redeploy in earlier comments). Save for future deployments, optionally Apply to
existing ones.

## Acceptance criteria

- [x] **Pending moves (PR #37, `9ec8a733`).**
  - Allow ordinary deploys while an old Deployment waits. Prove both places stay accounted for until the explicit
    Redeploy adopts the new place and safely removes the old one. Do not predict duplicates, reserve future paths or
    make Propagation wait for migration. A write that would orphan a recorded artifact still waits, even when the
    old path is unreadable. Never turn an explicit Disable into a deploy.
  - Enable the requested folder even if only its incoming rows exist; a harness key must not enable an unrelated
    row. An unanswered overwrite preserves the previous claim, including after a failed removal, preference on or
    off. Preserve path-bound answers and report what the retry actually settled. Test these through the existing
    core operations with temporary roots and frontend report folds/hooks, not a model of potential duplicates.
- [x] **The serving rule in placement (Q15/Q16, PRs #35 and #39).**
  - Reads `.agents` by default and not `.claude` → `.agents`.
  - Reads `.claude` and not `.agents` → `.claude`.
  - Reads both → the both-folders choice (default `.agents`).
  - Anything else → its own folder.
  - Preference off → its own folder.
  - Table tests cover every branch, plus a snapshot of the operator's machine (Claude Code, Codex, Pi → two cards).
- [x] **Settings on upgrade (PR #39, `e734e33a`).** `prefer_shared_folders` (default on) and the both-folders
      choice are typed `AppSettings` fields. Existing installs start with the preference on. The launch check (10)
      offers the move (Q17). Declining never turns the preference off.
- [x] **Save** each through its own typed command (PR #40), never `update_setting`. Saving the preference, dropdown or a
      card selection leaves existing deployments and their files untouched. No project access required.
- [ ] **Turning the preference off (Q30).** The confirmation lists every installed harness currently served by an on
      folder, all ticked. Unticking keeps that harness's own-folder card off. Save the resulting selection without
      redistributing skills. On Apply, preview the current shared skills going to each confirmed destination, not an
      inferred historical split. Cover one-to-many, a still-needed shared folder and a failed destination.
- [x] **Folder catalog on the wire** (`getGlobalFolders`, PR #40). Per card:
  - folder key, display path, on/off;
  - served harnesses, other installed readers and reader-only harnesses, **detected only**;
  - undetected members, separately;
  - the duplicate lines it contributes.

  Plus a pane-level "Seen twice" list resolved per installed harness, selected or not (Q20, #116).
- [ ] `useToolCatalog` exposes cards; no surface rebuilds them.
- [ ] **Harnesses pane = C** (prototype branch `proto/waveb-harness-cards`, verdict 2026-11-06), with Q31:
  - a card's title is its folder ("Shared folder — `~/.agents/skills`", "Claude Code — `~/.claude/skills`"), with
    "Serves …" underneath;
  - "Also seen by" lists names only;
  - reader-only harnesses appear in their card with no switch;
  - each card has a closed "Not detected (N)" group;
  - own cards with no detected harness sit in the pane's "Not detected" group;
  - every consequence is in one "Seen twice (N)" section;
  - amber only for `LoadsNone` (fx);
  - the shadowed-own-copy flag and `FlagsConflict` are notes.
- [ ] **Apply to existing deployments now** is optional at Save and available later. Confirm the scoped preview
      (counts, destinations and readers), then run Redeploy bound to that work. Test both directions. Cancel, stale
      preview and partial failure keep the preference saved; report actual results. Never fold unrelated work into
      confirmation. Saving or deselecting a card is not consent to deploy new skills or remove existing ones.
- [ ] **Primitives.** New variants are documented in DESIGN.md (ADR-0006), with their `ui/*.test.tsx` contract kept.
      `npm run styles:check` is green.
- [ ] **Frontend tests:** the folder-card presentation fold; the "Seen twice" fold; settings-world save → optional
      preview → confirm → apply; Q30's all-ticked default; i18n coverage.
- [ ] **Fixture.** The `registry` scenario shows cards, and a new scenario carries the prototype's data set (the
      operator's machine plus Cursor, Gemini CLI, Cortex Code, fx, Deep Agents Code, Antigravity, Zed and Warp).
- [x] **CONTEXT.md** gains **Shared-folder preference**, **both-folders choice**, **Served harness** / **reader**.
- BACKLOG #109 and #116 left the queue when this ticket opened.
- [ ] `npm run version:check && npm run check` is green.

## Notes

- Copy goes through `en` only. The orchestrator runs the copy pass with `impeccable` at merge (a worktree child has no
  `.pi/` skills).
- Verify in the fixture with a browser (`npm run dev:fixture`, never `tauri:dev`).

## Comments

- 2026-11-06 (orchestrator): **release split.** This ticket now also carries the moves of Codex (`.codex/skills`),
  Goose (`.config/goose/skills`), OpenHands (`.openhands/skills`) and Zencoder (`.zencoder/skills`) into
  `~/.agents/skills`, taken from ticket 10's Q12 table. Each old dir goes into `former_skills_dirs`, and the redeploy
  (ticket 10) moves their Deployments. They land together with the serving rule. This ticket's tests cover the
  operator's machine: Codex and Pi are both served from `.agents` with no duplicate **after completed cleanup**.
- 2026-11-07 (orchestrator): carried over from the ticket 10 review, round 1
  (`reviews/round20-t10-redeploy-review.md`).
  - **Sol 101:** surface a `REDEPLOY_PENDING` skip in a normal sync with an actionable line that points to Settings →
    Harnesses, never a bare "skipped" plus Retry.
  - **Sol 103:** the launch offer remembers a declined offer by an opaque work fingerprint computed in core (planned
    row, destination, mode and pending journal identities), not by counts.
  - **Sol 105 / Astra 5:** a move blocked by an unfinished Disable gets truthful pending copy and a recovery action
    ("finish the Disable" or Enable), never "re-recorded".
  - **Sol 106:** bring the fixture's registry snapshot to the production facts as they stand after the release split.
    Derive edited-copy readers from it. Add a regression test that a moved target and its catalog folder agree.
- 2026-11-07 (orchestrator): carried over from the ticket 10 review, round 2.
  - **Sol 111:** `NOT_FOUND` of kind `redeploy_question` reads "question changed, run Move again".
  - **Sol 113:** a replacement undone at startup reads "discarded an unfinished replacement; still pending", not "old
    copy removed".
  - **Astra:** the fixture uses stable row-instance ids, not `${skillId}:${tool}`.
- 2026-11-07 (orchestrator): carried over from the ticket 10 review, round 3, finding 10. A recovery refusal at
  startup (`cannotReplaceSafely` from the journal finish) gets its own copy. It names the staged replacement and the
  set-aside occupant, and says that completing the move failed. It must not tell the operator to move an absent
  destination aside.
- 2026-11-07 (orchestrator): carried over from the ticket 10 review, round 4, finding 13.
  - **Headline:** use an attempted-recovery headline whenever entries remain unfinished, not "Finished an interrupted
    move: 1 move unfinished".
  - **Detail:** describe the uncertainty truthfully (the app couldn't verify another working Deployment, so it kept the
    move for retry), not "Nothing else serves the skill".
- 2026-11-07 (orchestrator): carried over from the ticket 10 review, round 5.
  - **Finding 15:** when the app's own exchange changes how an alias resolves, report the surviving leftovers by their
    physical location rather than `Moved` with nothing left behind.
  - **Finding 16:** staged Library links should be built from the verified physical Library location, so an alias
    that passes through the destination can't become a link to itself. Retained entries that can't progress need an
    actionable recovery.
- 2026-11-07 (orchestrator): carried over from the 1.3.5 final review, Sol finding 101. A launch offer for work that
  exists only in the journal gets its own title and body: "Finish an interrupted move?", saying that the skill has
  already moved and an old copy needs a decision. It never shows an empty harness clause.
- 2026-12-09 (QM thread): the operator re-confirmed the direction. He would keep `~/.agents/skills` and drop the Pi and
  Codex own folders, with each harness grouped under the shared folder it reads and deployed in one click. Live state
  for the launch check's migration on that day:
  - Work Mac: Pi, Claude Code, Codex, `.agents` and Antigravity hold the same 46 global skills each, so Pi and Codex
    see every skill twice.
  - MBP: Pi, Claude Code and Codex hold 35 each, Antigravity the same set minus `genmedia`; `.agents` holds 11 of them.
  - Antigravity reads `.agents` at project scope only. Its global folder stays its own card (`~/.gemini/config/skills`).
- 2026-12-31 (orchestrator): carried over from the read-only studies run beside ticket 21 (`reviews/round20-pre-11-15-read-only-studies.md` § S2). Read from the
  code at `5dedcb65`, nothing run; the failures below are inferred from today's code plus this ticket's text.
  - **First commit, backend only: separate "which folder is this row in" from "which folder should serve this
    harness".** Today `serving_folder` returns `own_folder` for every key (`placement.rs` ~:289), so callers use the
    two interchangeably; twelve production sites pass `PlacementSettings::default()`. Remove `Default` from the
    settings so the compiler finds them (a derived default would be preference **off**), point
    `skill_disable::global_folder` at `row_folder`, and add a test-only "Pi served by `.agents`" setting with tests
    for Enable, Disable, the batch, the selection and the redeploy on an unmoved `pi` row.
  - **If the serving rule is only filled in, three things break:**
    - Enable loses a disabled row that has not moved: `take_disabled` deletes it (`skill_disable.rs` ~:454), the
      batch then answers `.agents` for `pi`, the `row_folder == target` filter drops the planned row, and nothing
      restores it.
    - The saved selection loses Pi: 1.3.5 already wrote `global_selected_folders_v2`, so the startup migration returns
      early (`settings.rs` ~:389). Q26 needs a translation of the stored keys, not the existing migration.
    - The batch writes a second copy: an unmoved `pi` row is not among `.agents`' rows (`global_sync.rs` ~:550, ~:799).
  - **Reachability is "served or owned":** `folder_reachable` (`placement.rs` ~:590) and the separate rule at
    `global_sync.rs` ~:464. With "served" alone, `redeploy::plan` skips every `pi` row and nothing moves.
  - **Readers of a dir want the harness's own dir:** `placement.rs` ~:568 asks `serving_folder`; after this ticket a
    copy left in `~/.pi/agent/skills` would name no reader. Ticket 21's duplicate rule sits on the same function.
  - **Turning the preference off needs one row to become several.** `redeploy::plan` only merges; nothing creates an
    own-folder row, and the spec does not say what happens to the `.agents` copy.
  - **Import near-misses:** an identical original in a harness's own folder is imported, `.agents` is written, and the
    original stays unreported (`onboarding_import.rs` ~:545–583).
  - **`shared_with` is own-folder identity** (`catalog.rs` ~:118): the shared-dir ask and the Add picker use it, so
    between this ticket and 13 a harness-keyed Disable acts on a shared folder with no warning. Do not release 12
    without 13.
  - **"Seen twice":** the Settings warning calls `shadows` and `unknown` "shows twice"
    (`harnessPresentation.ts` ~:92–102); the redeploy's rule is now stricter (`ShowsAll` only, ticket 21). One rule.
  - **Also touched by the split:** `useSkillActions.ts` ~:489 (Retry's `folderOf` filter),
    `skillPresentation.ts` ~:1078–1096 (strip marks), `bulkCounts.ts` ~:251 (arrivals), and the fixture's single
    `globalFolderOf` (`src/fixtures/backend.ts`).
  - **Unknown, small:** the pending count is computed twice (`useRedeploy.ts` ~:37, `RedeployOfferDialog.tsx` ~:26).
  - BACKLOG #128 gets worse here: detection is read once per session (`useToolCatalog.ts` ~:30), core re-detects per
    operation, so a preview and the cards can disagree. #113 gets cheaper (the divergent copy often no longer
    occupies the target).
- 2026-12-31 (orchestrator): two fixture drifts found by #129's review, for Sol 106: project Propagation's fixture
  diagnostic says `path not found: …` where Rust writes `invalid path (missing): …`
  (`src/fixtures/backend.ts` ~:1514; `propagation.rs` ~:217, ~:671), and a newly failed global row is hard-coded
  `"symlink"` (~:490) where Rust records the adapter's first-attempt mode (`global_sync.rs` ~:952).
- 2027-01-01 (orchestrator): ticket 11 is merged (`a9e7afa2`). What it leaves for this ticket
  (`reviews/round20-t11-redeploy-projects-review.md`):
  - **Sol 103 has its mechanism:** `RedeployPreview.fingerprint` (`redeploy::Work::fingerprint`) is opaque, computed
    in core and stable across app runs. Remember a declined offer by it, and extend it to everything this ticket
    makes a run do: "anything a run does must be in the fingerprint, or follow from a move in it".
  - **Every setting write this ticket adds** (the preference, the both-folders choice, a card switch) previews, then
    runs the redeploy's unlocked seam in one guarded section: bind that run to its preview the same way
    (`REDEPLOY_PREVIEW_CHANGED`).
  - **Rules the redeploy now has, which the new moves must pass:** the resolution-chain check before an old entry is
    removed; local sources (`touches_local_source`); a destination another live row records; tokens on occupied and
    edited-copy answers; retired keys waiting for their successor; a project row's place is its `target_path`.
  - **Carried presentation items (round 4, P2):** the matrix can attribute a folder's fault to the wrong row's path
    (the pending path comes from the first live row, the fault from the highest-ranked one); Bulk Assign gives
    Disabled precedence where the matrix shows a pending move in a mixed folder; "Finish now" counts journal steps
    that cannot progress; a move a local source will refuse is offered again on every run with no warning in the
    preview; the pending plan is rebuilt per assignment and sources are reloaded per touch (measure first; with
    BACKLOG #131).
  - **Unchanged from before, to decide here:** an occupied answer whose occupant changed into something adoptable
    (ours, or byte-identical) is adopted without consulting the token.
  - **Fixture:** still does not model, at project scope, adopted, in use, use unknown and unfinished, nor the
    refusals `localSource`, `usedByDeployment`, `useUnknown`, `projectDeployment` and the relative-source message
    (with Sol 106).
- 2027-01-01 (orchestrator): claimed. Verified first: tickets 10, 11, 16 and 21 are done; no other thread, branch or
  open PR holds this ticket. No release. Built as **three pull requests**, each reviewed on its own (ticket 11 showed
  that one large removal change does not converge in review):
  1. **Placement rule, production unchanged.** The serving rule (Q15/Q16) in placement with its table tests;
     "which folder is this row in" separated from "which folder should serve this harness"; `Default` removed from
     `PlacementSettings` and the settings loaded once per operation, per scope; every caller handling a row that has
     not moved yet (Enable, Disable, the batch, the selection, reachability, readers of a folder). Production still
     builds the settings with the preference off, so nothing a user can reach changes. Opus 5.6 (high); Astra reviews.
  2. **The preference switched on.** The two typed settings and their previewing commands bound to the preview's
     fingerprint, the held-back global moves (Codex, Goose, OpenHands, Zencoder into `~/.agents/skills`), the
     selection translation (Q26), turning the preference off (Q30), the launch offer (Q17). Astra and Sol review
     (a redeploy and removal lane, Q28).
  3. **The folder catalog on the wire, the Harnesses pane (C), the fixture, DESIGN.md.** Astra reviews.
  - **Scope reading:** global scope only. Project placement stays on a harness's own folder until ticket 15 ("Finishes
    #109 (project half)").
- 2027-01-01 (orchestrator): **pull request 1 merged as `8e094883`** (PR #35, head `eed0e7a1`): the serving rule in
  placement, production unchanged. Record: `.scratch/reviews/round20-t12-serving-rule-review.md`. Astra: round 1
  fix-then-ship (a bulk Enable sampled installedness once for all skills: reachable in production, fixed, and found
  in install and import too), round 2 SHIP. CI green on the merged head.
  - **The plan is now four pull requests.** Inserted before the switch-on: **pull request 2, still with production
    off**, closes what the reviews found reachable only with the preference on (the record's list, items 1–7 and 11):
    the two Enable cases, Import's Replace and identical-original rules, Retry, Propagation. Then 3 (the preference
    switched on, with the registry moves, the selection translation, Q30 and the offer) and 4 (the wire, the Harnesses
    pane, the fixture).
- 2027-01-01 (orchestrator): pull request 2 (PR #36) reviewed: Astra fix-then-ship (1, 2 blocking), Sol
  fix-then-ship (101–103 blocking). Disposition:
  - **Import's reporting under the preference leaves this ticket for ticket 22** (its comment of today lists the
    cases). Three of the five blockers were Import misstating an original's fate; none removes anything. PR #36 puts
    Import back to what pull request 1 merged.
  - **Fixed in PR #36:** the rule is keyed by where a write lands and which rows record that place (Astra 1; this
    also covers the Codex hazard declared for the switch-on); a harness key with no row of its own enables nothing
    else (Astra 3); an unanswered question never gives up a claim on a row Enable did not take (Astra 4); the two
    frontend retry merges keep a row the answer settled or left pending (Astra 5 / Sol 105, Sol 106).
  - **For the UI pull request (4), the carried Sol 101 from ticket 10, now sharper (Sol 107):** a `REDEPLOY_PENDING`
    skip is a named, actionable line with no Retry on every surface that can receive it (bulk and pair deploy, Retry,
    Enable, Import's run, Add's result and its auto-close). It says the old path is recorded and could not be ruled
    out, not that a copy was verified; with the preference on the holding path can belong to the other folder.
- 2027-01-01 (orchestrator): **pull request 2 (PR #36) has used its review rounds and is with the operator.** Head
  `21a775ba`. Record: `.scratch/reviews/round20-t12-pr2-waiting-move-review.md`. The rule was restated on the way
  ("a write never doubles a Deployment that is waiting to move") and the last re-review found it sound; three
  blockers remain in its implementation (M1 case-insensitive names in a dangling alias, M2 presence cached by
  predicted slot, M3 an unanswered Enable collision at a corrected place), all reachable only with the preference on.
  Production is unchanged apart from the approved item E. Not merged.
- 2027-01-02 (operator): **replace, do not merge or re-review #36** (`21a775ba`). The pending-move criteria above
  supersede earlier duplicate holds, including those in #35. M1/M2 concern predicting aliases and presence only;
  M3 needs no reservation, but the actual answer must still work. No relaxation of physical checks when acting on
  files. Keep #34 and #35's separation of recorded place from intended folder.
  - **Then switch-on:** typed settings, preview-bound changes, four registry moves (including preference off),
    selection translation, Q30 and launch offer. Check retired keys, row identity and folder-vs-harness actions;
    no cross-folder duplicate gate. The cards and fixture still need truthful pending/repair actions and Q31's
    reader-specific consequences. Ticket 13 remains required alongside 12; Import's review and results stay in 22.
    Before 14: BACKLOG #50 and the Windows link → copy decision. Ticket 17 retains the whole-release review.
- 2027-01-02 (PR #37 review, `819e5db8`): for the **fixture and cards** step, `installKiloInItsOldFolder`
  (`src/fixtures/scenarios.ts`) seeds a claimed `.kilocode/skills` row. The fixture's `syncBatch` can re-record
  that same row in `.kilo/skills` without a move. Match core's `REDEPLOY_PENDING` for this case and verify the
  action points to Settings. Predates this PR. For Q19/Q24, a shared write may make a skill visible to a reader
  whose own row is still disabled. Name readers before the action; don't imply per-reader exclusion or silently
  change the old row. The eventual Redeploy reports any Disable lost when rows merge.
- 2027-01-02: **PR #37 merged** (`9ec8a733`, tree identical to `8cddd4d1`). A pending move alone no longer
  blocks a global deploy. The actual files and records survive coexistence, then Redeploy adopts and cleans up.
  Deployment writes to a pending shared destination use the Redeploy's physical local-source check. For the
  cards step: `errors.destinationRefused.localSource` and the relative-source remedy still speak only of Move;
  make the action clear when a deploy or Enable was refused. Review and tests:
  `../../reviews/round20-t12-pending-moves-review.md`.
- 2027-01-02: **PR #39 merged** (`e734e33a`): Q12 global corrections, Q15–17, Q26, Sol 103 and the shared
  source refusal wording are in. `../../reviews/round20-t12-upgrade-review.md` records the two fix rounds and
  tests.
- 2027-01-02: **PR #40 merged** (`aab6f589`): the three Save commands and `getGlobalFolders` are in. No controls
  or Apply yet. See `../../reviews/round20-t12-save-review.md` for evidence. For the cards:
  - Use `seen_twice` instead of the legacy warning: `ToolInfoDto.duplicate_readers` can include readers that
    cannot load the planned links. Use `own_copy_wins` for the precedence note.
  - The dropdown leaves explicit switches alone. Show when the preferred folder is off; only harnesses served
    by an on folder participate in the selected-only scan and Q30. Group Q30 by actual destination: it stays
    on if any answer for it is checked, reader-only harnesses included.
  - After saving, refresh tool status, folder catalog, the sync world's saved selection and its scan revision.
    Offer full selection repair for a corrupt selection, not an implicit replacement with one switch. Update
    the fixture registry and shared placement before exercising the controls.
- 2027-01-02: **PR #41 held for Alex** (`7910ad83`). Folder cards and Save UI implemented on the PR branch,
  not merged. One review and two re-reviews spent. Add's unresolved confirmation can restore old deployment
  defaults after the selection becomes unreadable. Evidence, fixes tried and proposed verification:
  `../../reviews/round20-t12-cards-review.md`. No further round authorised. Scoped Apply has not started.

