# Ticket 12 — global folder settings Save and the card catalog

[PR #40](https://github.com/astarktc/skills-hub/pull/40) merged 2027-01-02 as `aab6f589`. The merge tree
matches `413d9250`. This is the backend and generated wire, not the Harnesses UI, Apply or a release.

`getGlobalFolders` supplies the folder cards, expected duplicate behaviour and current choices for turning the
preference off. The three settings saves update the settings table only. Explicit folder switches stay unchanged
by the both-folders dropdown. When turning sharing off, several harnesses can still need one folder: any checked
answer keeps that destination on. No historical membership is reconstructed.

## Review and verification

Opus 5.6 implemented. Astra and Sol reviewed `efae81b4` by reading. Between them they found five issues:

- An old selection could override unticking Goose when it changed from `.claude` to `.agents`. Answers now
  decide a destination even when no detected harness was previously served from it.
- Readers could see a preference and selection from two different saves. One SQL query reads the related rows
  before detection or credential access. A deterministic interleaving test checks the results.
- The catalog lacked the own-copy shadow fact and predicted duplicate skills for a reader that cannot load the
  planned links. `own_copy_wins` and a capability check handle both; actual directory reads are unchanged.
- The journal test could pass even if Save attempted recovery. It now proves the seeded work can be finished.

Astra confirmed all five fixes in `413d9250`, no new findings. Both heads passed the full local gate. Final:
1,546 frontend and 1,376 Rust tests passed, one Rust test ignored; both clippy targets passed (existing unused
`junction` warning on macOS). CI web, Rust and Windows Rust passed. Added 18 Rust tests and two fixture tests,
none removed. Both fixture cases failed when the saves were deliberately broken, then passed after restoration.
No live data or browser testing.

**Next:** use `seen_twice`, not the old pair warning. Refresh the catalog, saved selection, scan scope and tool
status after a change. The fixture still models the preference off; complete it before checking the controls.
The Save tests cover the settings-only guarantee, not what a separate scoped Apply will do.
