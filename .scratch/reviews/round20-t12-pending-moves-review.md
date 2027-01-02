# Ticket 12 — ordinary deployments during a pending move

[PR #37](https://github.com/astarktc/skills-hub/pull/37) merged 2027-01-02 as `9ec8a733`; the tree matches
`8cddd4d1`. Replaces #36, not another review of its approach. See `../round20/spec.md` § While a move is pending.
The shared-folder preference is still off in production. No new removal authority.

## Review

Opus 5.6 implemented from #35. Independent readers on `819e5db8`:

- Astra (spec and safety): newly admitted writes could replace a local source at the intended place, even
  silently on identical content. A change in detection between ask and retry could return `TARGET_DISABLED`
  under a different key and leave the collision in the UI.
- Sol (standards and tests): restore the case with a live shared target and only disabled incoming rows; check
  exactly which Enable outcomes are reported. Pre-existing Kilo fixture drift goes to ticket 12's cards step.

`8cddd4d1` reuses the Redeploy's physical source check on global writes where another row is waiting to move in,
including Enable's temporarily taken rows. Refusal leaves records alone. A disabled retry now names the asked
folder. Both test findings fixed. Astra's first re-review confirmed all four fixes, no further findings. All
reviews by reading. Ordinary writes outside this protection remain BACKLOG #133.

## Proof

- Builder saw eight Rust failures and one fixture failure on the original behaviour; used temporary mutations to
  prove guards that already held. The fix round reproduced both safety and reporting failures and checked that a
  real folder replacing a recorded link inside a larger source is protected. The tests check `.git/HEAD` on disk,
  including through an aliased parent on Unix. No live library used.
- Added ten Rust tests and one fixture test across the two rounds; six old tests removed or replaced. The
  coexistence case deploys to `.agents` beside Pi, updates, adopts, removes the old copy and runs again with no work.
- Owner ran `npm run version:check && npm run check` on both heads. Final: 1,537 frontend and 1,347 Rust passed,
  one Rust test ignored; Windows clippy passed. CI `web`, `rust`, `rust-windows` all passed on the final head.
