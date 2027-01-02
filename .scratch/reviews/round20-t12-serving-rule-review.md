# Round 20 t12, pull request 1 — the serving rule in placement, production unchanged: review

- **PR:** #35 (`t3/round20-t12-pr1-serving-rule`), merged as `8e094883` (head `eed0e7a1`).
- **Implemented by:** Opus 5.6 (high), in a worktree. **Reviewed by:** GPT-6.3 Astra (high), a fresh reader each
  round, reading only; the gate was not re-run by a reviewer.
- **Contract:** the rule for which folder serves a harness is in placement and every caller asks the question it
  means, while production loads the preference **off** (`settings::placement_settings`, the only production source).
  No wire, binding, frontend or fixture change; no existing test's expected value changed.

## Round 1 — `2f844ea9`: fix-then-ship (finding 1 blocking)

- **1 (P2, reachable in production).** A bulk Enable sampled which harnesses are installed once for all its skills;
  the base sampled per skill, and the first skill's own writes change the answer (an empty `~/.pi` becomes a
  skills-only footprint; a home-directory project assignment creates a global detect dir).
- **2–4 (P2, preference on only; deferred to the next pull request).** Skill-grain Enable taking two disabled rows
  (`pi` and `agents_skills`) writes both copies; Enable of a serving folder that has no row of its own answers
  `TARGET_DISABLED` every time; Import's managed-name Replace deploys to the serving folder and leaves the divergent
  original unreported.
- **5 (P2, preference on only).** An unreadable old path was read as "nothing to wait for".
- **6 (P3).** A test named for the resolution-chain check was a same-entry alias test.
- **Verified sound:** the settings have one production source and the test hook cannot reach a release build; the
  rule matches Q15/Q16; with a fixed detected set every preference-off path equals the base; no new removal
  authority. Both of the implementer's readings hold for ordinary sync: a waiting Deployment holds the whole serving
  folder, and a folder whose waiting rows are all disabled is off.

## Fix round 1 — `32726c5f` … `5616df89`

- **1:** settings and detection separated (`settings::global_layout` samples detection when called). Bulk Enable
  samples per skill again. The same shift was found and restored in install's first sync and in import per group.
  Three tests pass on the base `e594548f` and fail on `2f844ea9`.
- **5:** only "not found" is absence (`artifact_removal::is_present`); an unreadable old path holds the second copy
  back with the `REDEPLOY_PENDING` skip.
- **6:** the test now builds a new link that resolves through the old one and fails without the chain check.

## Round 2 — `2f844ea9..5616df89`: SHIP

Findings 1, 5 and 6 closed; the reviewer traced every multi-skill operation's sampling point against the base. One
P3 documentation finding (a `CONTEXT.md` sentence overstated which operations look again), fixed by the orchestrator
in `eed0e7a1`.

## Gate

The implementer's `npm run version:check && npm run check` passed on `5616df89` (1,536 frontend tests; 1,343 Rust
tests, 1 ignored; `rust:clippy:windows` clean) after one run that failed Windows clippy on an unused import. CI passed
all three jobs on `eed0e7a1`; the merged tree is that commit's.

## Original switch-on findings (disposition updated 2027-01-02)

Ticket 12's pending-move criteria supersede the duplicate-prevention requirement in 1 and 6. Retain Enable scope
and unreadable-path protection (2, 4); for 5 verify Retry's actual result and account for the old row until the
Redeploy, rather than suppressing the write. Import (3, 7) belongs to ticket 22. Cards and their actions (8–10,
12) belong to 12–13; 11 is a measurement question under BACKLOG #131, not a switch-on condition.

From the reviews (preference on only):
1. Skill-grain Enable taking two disabled rows writes both copies; the hold must account for the first-sync plan
   itself and for existing Deployments in both directions.
2. Enable of a serving folder with no row of its own must reach the disabled incoming rows or answer something the
   operator can act on.
3. Import's managed-name Replace needs a rule for an original outside the serving folder.
4. `Arriving`-style probes: done here; the older `global_sync::moved_elsewhere` still reads an unreadable path as
   absent (production reaches it; predates this ticket).

From the implementer:
5. A Retry on a failed `pi` row with nothing on disk deploys to `.agents` and leaves the old error row.
6. Propagation can materialise a never-deployed serving row, or recreate a missing old artifact, while another row
   waits.
7. Whether Import removes an identical original in a folder that no longer serves its harness (now `LeftInPlace`);
   if `~/.agents/skills` is an alias of the harness's folder that line is wrong.
8. The frontend acts on a pair through `mark.tool`, a harness key, where the row shown may be the serving folder's
   (`TargetsSection.tsx`, `skillPresentation.ts`): a mutation-target problem, for the UI pull request.
9. `shared_with` and the cross-read pairs still use own folders (`tool_adapters/catalog.rs`).
10. Doc comments on exported types still say "serves" where they mean the row's folder, and `onboarding_import`'s
    `originals` comment is out of date: changing them changes the bindings.
11. Propagation builds a full layout per skill; the cost is not measured (with BACKLOG #131).
12. Reader-only harnesses (Warp, fx) read both shared folders but are served through the AGENTS group only; whether
    the both-folders choice should move them is a product question, not decided.
