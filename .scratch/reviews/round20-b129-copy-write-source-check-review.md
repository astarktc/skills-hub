# BACKLOG #129 — a copy write checks its source first: review

- **PR:** #33 (`t3/b129-copy-write-checks-source-first`), merged as `4e5b4e53`.
- **Implemented by:** Opus 5.6 (high), in a worktree. **Reviewed by:** GPT-6.3 Astra (high), 2026-12-31, reading
  only; the gate was not re-run.
- **Commit reviewed:** `5818c1d3` against `origin/main` `daec206d`.
- **Verdict:** **SHIP**, no findings.

## What was real

Reproduced in temp dirs before any fix. `resync_continues_on_error`, extended to Deep Agents Code (deploy a copy,
delete the Library folder, `resync_project`), failed on "the deployed artifact is still there". Probes, since
removed, lost a folder on: project re-sync (project, all, one cell); a project Overwrite answer (a foreign folder);
the global batch over our own copy, over an identical folder through `overwriteIfSameContent`, and after an
Overwrite answer; Enable through that batch. Read as reachable, not run: import's "replaced by an existing skill".
Already guarded: the redeploy, Library move, Propagation.

## The fix

The missing-source refusal moved from the link leg into `sync_engine::sync_dir_for_tool`, after `admit_destination`
and before either leg: the existing typed `INVALID_PATH` `missing`. The row settles `error` with its claim kept, as
link mode did; the reported error is typed where it was `OTHER`. The fixture answers the same.

## Verified sound (Astra)

- No production Deployment write bypasses `sync_dir_for_tool`; the three direct wrappers are test-only.
  `copy_dir_recursive` bypasses it on purpose (acquisition and staging, not replacement).
- `admit_destination` is read-only and keeps precedence; a missing source now wins over a collision in both modes,
  and nothing upstream relied on `TARGET_EXISTS` arriving first.
- Settlement is typed and keeps the claim on every route. Enable re-records the taken row as an unowned `error` row
  on this failure and does not restore `disabled`: the existing link-mode contract.
- Both tests can fail and neither repeats the other.

## Left open (BACKLOG #50, before ticket 14)

A copy that fails partway still loses the folder it replaced; an existing but empty Library folder passes the check;
the global batch creates the harness's skills folder before the engine refuses. `missing` is also the reason
reported for a source that is a file or cannot be read (`not_a_directory` exists).

## Gate

`npm run version:check && npm run check` passed on the pre-rebase commit (implementer's run: 1,473 frontend tests;
1,247 Rust tests, 1 ignored; `rust:clippy:windows` clean). CI passed on `5818c1d3` (`web`, `rust`, `rust-windows`);
the merged tree is that commit's.
