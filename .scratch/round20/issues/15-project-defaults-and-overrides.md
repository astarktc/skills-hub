# 15: Project defaults and per-project overrides

Status: ready-for-agent

**Blocked by:** 11, 13, 14.

**Spec:** `.scratch/round20/spec.md` § Wave B spec → § Project defaults and overrides; grill Q22; user stories 47–52.
Study: `docs/design-inputs/2026-11-06-t3code-project-defaults-and-overrides.md`. Finishes BACKLOG **#109** (project
half) and **#84** (project level).

**What to build:** every project inherits the global shared-folder preference, both-folders choice and deploy mode.
Any project can override any of them, and every row shows its effective value and where it comes from. The project
matrix's columns are the folders serving that project's harnesses, and the project tools modal uses folder cards.
Edit, reset and bulk reset save without touching existing deployments. Applying changes to existing deployments
is optional (spec § Save and Apply, operator 2027-01-02).

## Acceptance criteria

- [ ] **Sparse overrides, backend-owned.**
  - A project stores only the keys it overrides: preference, both-folders choice, deploy mode, per-folder mode.
  - Absent means inherit. A present key is an override even when it equals the default.
  - "Use project defaults" deletes keys.
  - Storage is a project-settings table or columns. Consider `migrate_legacy_db_if_needed` if the schema changes.
- [ ] **Resolution:** placement at project scope reads folder › project › all projects › built-in, and answers each
      value's origin.
- [ ] **One settings surface with a scope selector** ("All projects / {project}").
  - Each row shows its effective value and an origin icon that opens the chain.
  - An override is marked and has Reset.
  - A default row lists the projects that override it, with links, "Reset it" and "Reset all" (T3 Code pattern; not
    its multi-machine "all environments").
- [ ] **Apply to existing deployments now** is available after saving or later. Confirm a scoped preview and run
      through `runAction` with a report. Include only affected projects and folders, respecting overrides. Absent
      projects are `folder_missing` on Apply, not a reason to reject Save. No implicit redistribution on reset.
- [ ] **Project matrix.** The columns are that project's folders (the AGENTS group generalised). Cells, legend and chips
      come from `projectPresentation`.
- [ ] **Project tools modal:** folder cards, detected harnesses only.
- [ ] **Tests:**
  - sparse storage (absent = inherit, an equal value stays an override);
  - resolution and origin;
  - save, reset and bulk reset without file changes; Apply of one override moving that project only; Apply of a default
    leaving unaffected overrides alone; cancellation or partial failure retaining the saved values;
  - frontend folds and hook flows.
- BACKLOG #109 and #84 left the queue when tickets 12, 14 and 15 opened.
- [ ] `npm run version:check && npm run check` is green.

## Comments

- 2026-12-31 (orchestrator): carried over from the read-only studies run beside ticket 21 (`reviews/round20-pre-11-15-read-only-studies.md`). Read, nothing run.
  - **`alsoGlobal` compares a global folder key with a project harness key** (`projectPresentation.ts` ~:108): once
    Pi is served globally by `agents_skills` and its project column is `pi`, the mark vanishes (inferred).
  - **`project_sync::project_folder` (~:195) asks two questions:** which folder a row is in (lookups) and which
    folder serves a harness (new assignments). Split it here; ticket 12 leaves it alone.
  - **No example exists** for a value with its origin, sparse overrides, or an "overridden by" list. The nearest
    shapes: Move Library folder's preview → ask → one mutation (`useSettingsState.ts` ~:282), and
    `{ view, report }` / `{ report, projects }` responses (`commands/projects.rs` ~:165, ~:345).
  - **`migrate_legacy_db_if_needed` relocates an old database** (inferred from its signature); the schema step to
    copy is V12 (`skill_store.rs` ~:729) with an `ON DELETE CASCADE` child table (~:117).
  - **Keep:** `configure_project_tools_unlocked` removes a folder's rows only when no kept harness is served by it
    (`project_ops.rs` ~:291).
  - BACKLOG #85 and #86 wait for this ticket (it changes the matrix's columns); #64 (1) gets cheaper with it.
