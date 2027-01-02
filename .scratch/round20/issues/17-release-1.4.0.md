# 17: Release 1.4.0

Status: ready-for-agent

**Blocked by:** 09, 10, 11, 12, 13, 14, 15, 16, 18, 19, 21, 22.

**Spec:** `.scratch/round20/spec.md` § Wave B spec; user story 58. Release procedure: AGENTS.md § Release.

**What to build:** 1.4.0 published from GitHub, with a CHANGELOG that explains the folder model and a smoke list
the operator can follow on his own machine.

## Acceptance criteria

- [ ] **Final release review** of the whole Wave B diff since `v1.3.4`: Astra and Sol in parallel, each given the
      removal-safety principle. Its findings are disposed of and recorded under `.scratch/reviews/`.
- [ ] **Copy pass** over every new string with `impeccable` (orchestrator).
- [ ] **CHANGELOG `[1.4.0]`:**
  - the folder model in plain words;
  - the default-on preference and the launch offer;
  - every corrected folder (Q12) and the OpenClaw retirements;
  - Save versus optional Apply, Prefer links versus Always copy and the actual fallback mode;
  - Import, selected destinations and optional cleanup of originals;
  - project overrides;
  - the overwrite ask;
  - QwenPaw deferred (#118).
- [ ] **Smoke list** in the CHANGELOG, including:
  - first launch on a real machine: accept the offer, then `ls -la ~/.codex/skills ~/.agents/skills ~/.pi/agent/skills
    ~/.claude/skills` before and after (Codex's and Pi's skills in `.agents`, the old links gone, Claude Code
    untouched);
  - after a completed move, verify our old Pi deployment is gone; report unmanaged leftovers, not a promise
    about every copy Pi can see;
  - save the preference off and back on without applying: existing deployments stay put. Check the redistribution
    preview and cancel it; the saved choice survives.
- [ ] `npm run version:set 1.4.0`, `npm run version:check && npm run check`, `git fetch && git rebase origin/main`,
      push `main` (the push is the release).
- [ ] After publishing: the BACKLOG order line, the effort's Status and closure per `docs/agents/issue-tracker.md` §
      Lifecycle, and a handoff.

## Comments

- 2026-11-08 (orchestrator): add a macOS line to the 1.4.0 smoke list. **Updating 1.3.6 → 1.4.0 must not ask for
  anything**: no folder or privacy prompt, and no Keychain prompt for `com.skillshub.app`. 1.3.6 switched the macOS
  release to the Apple team signature, and this is BACKLOG #120's second acceptance check
  (`docs/macos-code-signing.md`). Before release, check the run log: `release.yml`'s "Verify codesign" passed on both
  macOS jobs.
- 2026-12-31 (orchestrator): ticket 21 is done (`99103ffe`). For this ticket:
  - **Copy pass:** ticket 21 added `overwriteAsk.consequence.allMoves`, `overwriteAsk.fileIs.*`,
    `overwriteAsk.noFinalNewline`, `redeploy.report.editedKeptLine`, `redeploy.report.replacedTitle`,
    `redeploy.report.replaced_one` / `_other`, `redeploy.report.left.use_unknown`, and reworded `redeploy.report.left.replaced` and `redeploy.report.refusedMessage`. Nobody has looked at these screens
    in the fixture (`registry` and `redeploy` scenarios).
  - **Smoke list candidate:** with the edited-copy ask open, edit a file in the old copy, then answer Delete: the
    copy stays, the report says the answer wasn't used, and the copy is asked about again.
  - **Before release:** BACKLOG #129 (a copy write can delete a deployed copy when the Library copy is missing) is
    read, not run. Reproduce it; if real it is a removal-safety defect in what 1.4.0 ships (ticket 14 widens it).
- 2026-12-31 (orchestrator): BACKLOG #129 was reproduced in temp dirs and fixed (`4e5b4e53`, PR #33; Astra SHIP, no
  findings). It was wider than first read: the global batch, Enable and an answered Overwrite also lost a folder.
  CHANGELOG `[1.4.0]` should name it as a fix (a re-sync or deploy to a copy-only harness while the Library copy was
  missing deleted the deployed copy). The line above about reproducing it is settled.
- 2027-01-01 (orchestrator): ticket 22 (Import scans former folders, on a backend-held review) added to "Blocked
  by". It was ticket 11's Onboarding criterion, moved out with the operator's approval. Alex can lift it; without it
  Import does not look in a folder ticket 12 retires (`~/.codex/skills`).
- 2027-01-01 (orchestrator): ticket 11 is merged (`a9e7afa2`). For this ticket:
  - **Release review, a named item:** an ordinary global deploy can replace an identical project copy at the same
    place (same-content replacement) when the home folder is registered as a project. Reachable before 1.4.0 for
    Claude Code; the corrected folders add Kilo and Xum. Decide: fix, or state it.
  - **`AGENTS.md`** is out of date in five places after ticket 11; the replacement text is at the end of
    `reviews/round20-t11-redeploy-projects-review.md`. Apply it before the release review reads the repo's rules.
  - **CHANGELOG `[1.4.0]`:** project Deployments move with global ones; a project's Deployments are recorded by
    their path (schema 13: an older build cannot open the database afterwards); a skill added from a folder by a
    relative path must be re-pointed once before Move Deployments will run; Clawdbot and MoltBot entries wait until
    OpenClaw is installed.
  - **Copy pass:** the strings ticket 11 added under `redeploy.*`, `projectsSurface.*`, `errors.destinationRefused.*`
    and `errors.redeployPreviewChanged`. Nobody has seen the relative-source refusal or the project-deployment skip
    on screen (the fixture does not model them).
  - **Smoke list candidates:** decline the launch offer, then find the waiting Deployments in a project's matrix and
    run the move from Settings → Harnesses; open the offer, change something (unmount a project's volume), accept:
    nothing runs and the new offer opens.
- 2027-01-02: PR #39 (`e734e33a`) extends the relative-source caveat to global deploys to `.agents/skills` and
  `.claude/skills` (including direct Claude Code deployment with the preference off). The refusal names the skill
  to re-point. Include it in the release notes. A 1.3.6 decline used counts; the new fingerprint can prompt once
  again. When updating AGENTS.md, account for old rows retained in former folders after the four global corrections
  (`placement::former_folder`; unlike a new deployment, Enable of an old row can still write there).
