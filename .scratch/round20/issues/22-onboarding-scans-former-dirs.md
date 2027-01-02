# 22: Import scans a harness's former folders, on a review the backend holds

Status: ready-for-agent

**Blocked by:** 11, 12.

**Spec:** `.scratch/round20/spec.md` § Wave B: grill Q10; user story 17; § "Redeploy (#108, absorbing #87)" →
Onboarding. Moved out of ticket 11 (operator, 2027-01-01). Absorbs BACKLOG **#134** and **#113** (1.3.3 L5, divergent original removed before deployment).

**What to build:** Import finds skills the operator put in a harness's former folder (for example `~/.codex/skills`
once ticket 12 moves Codex). **Import adds the chosen skill to the Library. Deployment and cleanup are separate
choices** (Stream A, operator 2027-01-02). The review limits what may be removed or replaced; a fresh observation
can withdraw permission but never extend it.

**Why it is its own ticket:** ticket 11 built the scan and three review rounds each found a new way for Import to
remove or replace a copy its review said would stay
(`.scratch/reviews/round20-t11-redeploy-projects-review.md`). The scan was taken out of ticket 11 and Import restored
to its earlier behaviour. The defect underneath is older than the scan: Import re-derives its plan and checks only
that the chosen path is still in its group, so "remove the other copies" and the identical-original rule act on
whatever the group holds at that moment (BACKLOG #134).

## Acceptance criteria

- [ ] **Import without takeover.** Import alone leaves originals in place. Auto-deploy uses only selected
      destinations. No extra writes to deselected folders just because they contain identical copies. At a selected
      destination use the normal same-content / overwrite policy under the review protections below. Neither a
      managed name nor a scan result authorises replacing every copy. A later explicit Deploy is a fresh action.
- [ ] **Test the separation:** import with an identical original outside the selected destinations, then scan its
      folder in scope again: the unmanaged copy survives, is reported by path and remains discoverable. A divergent
      original at a selected destination needs its own answer. Test Keep, declined cleanup and failed deployment
      without losing the original. Report Library, deployment and cleanup outcomes separately.
- [ ] **A review snapshot the backend holds.** The plan command issues a token for what it showed: each group's
      entries with their paths **and physical identities**, and each entry's fate as shown (taken over, removed,
      stays). The import command takes the token and the operator's choices. Under the guard it re-reads the disk and
      acts only on entries that are still the ones shown; anything new, moved, changed in kind or reclassified is not
      touched, and the result says the review changed and what was left. An unknown or expired token is refused with
      nothing touched. This replaces the re-derived plan for every destructive decision, in current folders as well
      as former ones.
- [ ] **The scan (Q10).** Each harness's former dirs are scanned as that harness's; a harness in scope that uses a
      folder now wins its attribution; what is ours is left out by physical identity, with the recorded path as the
      fallback when an identity cannot be read. The plan and the import agree on scope.
- [ ] **A copy shown as staying stays**, whatever the fresh disk state says. Cover every sequence the ticket 11
      reviews found, each as a test with file-system assertions on the copy:
  - the deploy batch's destination is the copy (another harness's current folder is this harness's former one),
    by the same spelling and through an alias;
  - the copy is reclassified while the review is open (a harness becomes detected; the former folder is renamed to
    the current one);
  - a folder that **contains** the copy is removed or replaced (a former folder linked into a nested bundle);
  - the answered-overwrite retry of the same import, after the two folders were merged while the ask was open;
  - the copy is a link whose target is a current original that the ordinary rule would remove.
- [ ] **Cleanup is opt-in, for current and former folders.** Default to leaving other originals unmanaged. Show
      the reviewed paths and consequences before any separate cleanup choice. No pre-deletion to make room for
      deployment (#113, `onboarding_import::remove_divergent_copies`). Prove the existing copy survives failed
      replacement, including an answered retry. Refuse if unsafe. Report what remains and where, even
      after partial success. Leaving duplicates is a supported outcome.
- [ ] **Import's reader roster for a shared dir comes from placement**, resolved physically (two folder spellings for
      one physical folder are one folder).
- [ ] **Tests:** an onboarding scan of `~/.codex/skills` finding a foreign skill and ignoring our link (ticket 11's
      carried test); the sequences above; the token's refusals; the pure review fold
      (`src/lib/importReview.ts`) asserting keys and values.
- [ ] **Fixture:** a former-folder Import in a scenario; the Import review and result screens checked in the fixture.
- [ ] **CONTEXT.md:** Onboarding import and Former skills dir say what the snapshot guarantees.
- [ ] `npm run version:check && npm run check` is green.

## Notes

- Review: Astra and Sol in parallel. Import removes originals: a removal lane (Q28).
- Prior art to read before designing: `core/shown_copies.rs` (a backend token for what an ask showed, with the
  entry's identity and contents); ticket 11's removed implementation, for what not to repeat: PR #34 up to
  `cce7c08d` (`onboarding.rs`, `onboarding_import.rs` `Kept`, `ImportSelection.staying`, `DESTINATION_KEPT`).
- Run after ticket 12. This ticket owns the Import near-misses under the shared-folder preference.

## Comments

- 2027-01-01 (orchestrator): opened. The operator approved taking the former-folder scan out of ticket 11
  (Quartermaster thread, 2027-01-01: "Approve the reduced PR scope and one additional targeted review"). Ticket 17
  lists this ticket under "Blocked by": user story 17 is part of 1.4.0, and after ticket 12 `~/.codex/skills` is a
  former folder Import would not look in. Alex can lift that.
- 2027-01-01 (orchestrator): ticket 11 merged (`a9e7afa2`) with one change to Import, which this ticket keeps:
  the scan leaves out what a live project assignment records (`onboarding::ProjectDeployments`), and Import neither
  deploys over nor removes such an entry (`DestinationRefusal.projectDeployment`). Two gaps its verification review
  assigned here: Import can remove an identical original that **contains** a project's Deployment; an Import
  overwrite answer runs as an ordinary deploy and does not pass that guard.
- 2027-01-01 (orchestrator): **Import under the shared-folder preference moves here** from ticket 12's second pull
  request (PR #36), whose two reviews found three more ways for Import's result to misstate what happened to an
  original. Nothing is removed by any of them; they are about what the review promises and the result says. With the
  preference on, Import deploys to the folder that serves a harness, so an original in the harness's own folder is
  often not at a deploy's destination. This ticket's snapshot must decide and show, per original:
  - identical and at an admitted destination → taken over there; divergent and at one → asked before replacement;
    outside every destination → stays **at this path**, even when a deployment is planned elsewhere; a second
    spelling of one physical entry → the same destination, not a second copy. Fates are settled against **all**
    admitted destinations and their actual outcomes, by physical identity, one observation per distinct path, an
    unreadable one kept apart from absent (Sol 102: another target in the batch can replace an original that was
    reported left).
  - A managed-name Replace that replaces some originals and leaves others names each: the group is not a plain
    "Replaced", the replaced original is named, and nothing says "deployed elsewhere" unless a target succeeded
    (Sol 103, 104). A left original's path appears in the Result, not only in the run note.
  - The review before Import cannot use one "all linked" badge for a mixed group, and says which harnesses get a
    deployment and which may be left without the skill when "remove the other copies" is chosen.
  - A folder that is one physical folder under two spellings is deduplicated in the report by identity in both
    states of the preference (Astra 2 / Sol 101: today's spelling-only rule lists such an original twice).
  - Until this ticket lands, with the preference on a managed-name Replace can read "Replaced" while the operator's
    fork in the harness's own folder stays, unreported. Ticket 17 is blocked by this ticket.
  - Also from those reviews, older: auto-deploy-off cleanup reads any metadata error as `Removed`
    (`onboarding_import.rs` ~911–917).
