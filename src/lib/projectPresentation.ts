/**
 * The Projects surface's pure presentation (ticket 17): what one matrix cell
 * says — its state, the Synced strip's mark for it, the word shown on focus
 * and hover, its accessible name and its repair — the column headers' Tool
 * labels, the matrix chips' rules and the legend. One fold, so the cell, the
 * legend and the chips never disagree; the marks are the Synced strip's
 * vocabulary (`StripMarkState`, drawn by `StripMarkIcon`).
 */
import type { ProjectSkillAssignmentDto } from "../bindings";
import { isLiveTarget, type StripMarkState } from "./skillPresentation";

type Translate = (key: string, options?: Record<string, unknown>) => string;

/** What one skill × Tool cell of a project holds. */
export type MatrixCellState =
  | "unassigned"
  | "synced"
  | "stale"
  | "missing"
  | "pending"
  | "failed"
  | "disabled";

/** The assigned states, in legend order. */
export const MATRIX_STATES = ["synced", "stale", "missing", "pending", "failed", "disabled"] as const;
export type AssignedCellState = (typeof MATRIX_STATES)[number];

/**
 * Each assigned state's mark — the Synced strip's shapes, so the matrix and
 * the strip speak one vocabulary: filled synced, half-filled stale, ×
 * missing / failed, hollow pending (assigned, not synced yet), slashed
 * disabled. The word tells × apart.
 */
export const MATRIX_CELL_MARK: Readonly<Record<AssignedCellState, StripMarkState>> = {
  synced: "synced",
  stale: "stale",
  missing: "missing",
  pending: "not_synced",
  failed: "failed",
  disabled: "disabled",
};

/**
 * A cell's repair: re-sync this one assignment (stale, missing, failed), or
 * `move` — its Deployment waits to move to the folder the harness uses now,
 * which only Move Deployments (Settings → Harnesses) does; a re-sync would
 * write the old place again.
 */
export type MatrixCellRepair = "sync" | "move";

export type MatrixCell = {
  state: MatrixCellState;
  /** The assignment checkbox's value. */
  assigned: boolean;
  /** The mark drawn beside the checkbox; null for an unassigned cell. */
  mark: StripMarkState | null;
  /** The state word shown on focus and hover ("stale"); null when unassigned. */
  word: string | null;
  /** What the state means, in words — the title and part of the name. */
  detail: string | null;
  /** The checkbox's accessible name: skill, Tool, state, detail, "also global". */
  name: string;
  /**
   * D17: the skill also has a live global target on this Tool. The cell
   * stays enabled (a project assignment and a global target coexist) and
   * is marked "also global".
   */
  alsoGlobal: boolean;
  /** The cell's own repair (**Sync this**); kept while it runs, gone once the cell is healthy. */
  repairs: readonly MatrixCellRepair[];
  /** The running action is about this cell. */
  inFlight: boolean;
};

export type MatrixCellInput = {
  skill: {
    name: string;
    disabled_at: number | null;
    targets: readonly {
      tool: string;
      status: ProjectSkillAssignmentDto["status"];
      synced_at: number | null;
      deployed: boolean;
    }[];
  };
  /** The project Tool: its key and the Tool catalog's label. */
  tool: { key: string; label: string };
  assignment: Pick<ProjectSkillAssignmentDto, "status" | "last_error" | "pending_move_from"> | undefined;
  /** The running action is about this cell (the reporter's pending cells). */
  inFlight: boolean;
};

const STATE_OF: Record<ProjectSkillAssignmentDto["status"], AssignedCellState> = {
  synced: "synced",
  stale: "stale",
  missing: "missing",
  pending: "pending",
  error: "failed",
  disabled: "disabled",
};

const REPAIRABLE: ReadonlySet<MatrixCellState> = new Set(["stale", "missing", "failed"]);

/** One matrix cell, folded once. */
export function matrixCell({ skill, tool, assignment, inFlight }: MatrixCellInput, t: Translate): MatrixCell {
  // A skill disabled at skill grain is off everywhere: its assignments
  // read disabled whatever their row says (a failed Disable keeps `error`).
  const state: MatrixCellState = !assignment
    ? "unassigned"
    : skill.disabled_at !== null
      ? "disabled"
      : STATE_OF[assignment.status];
  const alsoGlobal = skill.targets.some((target) => target.tool === tool.key && isLiveTarget(target));
  const assigned = state !== "unassigned";
  // Switched off, nothing of it is on disk to move.
  const waitsAt = state === "disabled" ? null : (assignment?.pending_move_from ?? null);
  const word = inFlight
    ? t("projectsSurface.cell.syncing")
    : waitsAt !== null
      ? t("projectsSurface.cell.pendingMove")
      : assigned
        ? t(`projectsSurface.state.${state}`)
        : null;
  const stateDetail = inFlight
    ? null
    : state === "failed"
      ? assignment?.last_error
        ? t("projectsSurface.detail.failedWith", { error: assignment.last_error })
        : t("projectsSurface.detail.failed")
      : state === "disabled" && skill.disabled_at !== null
        ? t("projectsSurface.detail.skillDisabled")
        : assigned
          ? t(`projectsSurface.detail.${state}`)
          : null;
  // Where it is comes first; what is wrong there, if anything, after it.
  const detail =
    inFlight || waitsAt === null
      ? stateDetail
      : [
          t("projectsSurface.detail.pendingMove", { path: waitsAt }),
          ...(REPAIRABLE.has(state) && stateDetail ? [stateDetail] : []),
        ].join(" \u2014 ");
  const parts = [word ?? t("projectsSurface.cell.notAssigned"), detail].filter(Boolean).join(" \u2014 ");
  const name = [
    t("projectsSurface.cell.name", { skill: skill.name, tool: tool.label, state: parts }),
    ...(alsoGlobal ? [t("projectsSurface.cell.alsoGlobal")] : []),
  ].join(", ");
  return {
    state,
    assigned,
    mark: assigned ? MATRIX_CELL_MARK[state as AssignedCellState] : null,
    word,
    detail,
    name,
    alsoGlobal,
    // Kept while the cell's own action runs (its button pends and holds focus).
    repairs: waitsAt !== null ? ["move"] : REPAIRABLE.has(state) ? ["sync"] : [],
    inFlight,
  };
}

/**
 * A project-scope catalog entry's label. A virtual group entry (the AGENTS
 * group) names the harnesses it absorbs — its constituents, reader-only
 * harnesses included — by count: `.agents/skills (9 harnesses)`. The count is
 * derived from the backend's roster, never written down, so it cannot drift
 * as registry rows are added.
 */
export function projectToolLabel(tool: { label: string; constituents: readonly string[] }, t: Translate): string {
  if (tool.constituents.length === 0) return tool.label;
  return t("projectsSurface.groupLabel", { dir: tool.label, count: tool.constituents.length });
}

/** A project Tool's column header: the catalog's label, and whether detection sees it. */
/**
 * One matrix column: a configured project Tool, and the Deployment folder
 * whose assignment row its cells read (`ProjectToolDto.folder_key` — Trae and
 * Trae CN share one).
 */
export type MatrixColumn = { key: string; folder: string; label: string; detected: boolean };

export function matrixColumns(
  tools: readonly { tool: string; folder_key: string; awaits_rekey: boolean }[],
  labelOf: (tool: string) => string,
  /** Installed project Tool keys; null while the catalog has not loaded (nothing is called "not detected"). */
  installed: readonly string[] | null,
): MatrixColumn[] {
  return tools.map(({ tool, folder_key, awaits_rekey }) => ({
    key: tool,
    folder: folder_key,
    label: labelOf(tool),
    // The project catalog does not list one that awaits its re-key, so it says
    // nothing about it being here.
    detected: installed === null || awaits_rekey || installed.includes(tool),
  }));
}

/** A configured harness the project catalog lists no more, as Configure harnesses shows it. */
export type AwaitingHarness = { key: string; label: string };

/**
 * The project's harnesses stored under a key no catalog row carries (one that
 * joined a group since, or was renamed), each named, so the dialog lists it as
 * a row of its own: seen, and removable, under the very key it is stored as.
 * It is never folded into the row it will become: saving that would drop its
 * Deployments for a choice nobody made.
 */
export function awaitingHarnesses(
  tools: readonly { tool: string; awaits_rekey: boolean }[],
  labelOf: (tool: string) => string,
): AwaitingHarness[] {
  return tools.filter((tool) => tool.awaits_rekey).map(({ tool }) => ({ key: tool, label: labelOf(tool) }));
}

/** The matrix chips: Assigned · Issues (All is the lens's "all"). */
export type MatrixFilter = "all" | "assigned" | "issues";

const ISSUE_STATUSES: ReadonlySet<ProjectSkillAssignmentDto["status"]> = new Set(["stale", "missing", "error"]);

/**
 * Each chip's rule over the project's assignment rows: Assigned — the skill
 * holds any assignment here; Issues — any of them is stale, missing or
 * failed (what **Sync this** repairs). A disabled skill has no issue here.
 */
export function matrixFilters(
  assignments: readonly Pick<ProjectSkillAssignmentDto, "skill_id" | "status">[],
): Readonly<Record<Exclude<MatrixFilter, "all">, (skill: { id: string; disabled_at: number | null }) => boolean>> {
  const assigned = new Set<string>();
  const issues = new Set<string>();
  for (const row of assignments) {
    assigned.add(row.skill_id);
    if (ISSUE_STATUSES.has(row.status)) issues.add(row.skill_id);
  }
  return {
    assigned: (skill) => assigned.has(skill.id),
    issues: (skill) => skill.disabled_at === null && issues.has(skill.id),
  };
}

/** The legend, from the same vocabulary as the cells: mark + word + meaning. */
export function matrixLegend(t: Translate): { state: AssignedCellState; mark: StripMarkState; word: string; detail: string }[] {
  return MATRIX_STATES.map((state) => ({
    state,
    mark: MATRIX_CELL_MARK[state],
    word: t(`projectsSurface.state.${state}`),
    detail: t(`projectsSurface.detail.${state}`),
  }));
}

/**
 * Whether the Assign-to-project picker offers a project, and the reason in
 * words when it does not. Precedence: a missing folder (the backend skips the
 * project whole — this is the reason shown, not the safety rule), then no
 * configured Tools, then every selected skill already on every Tool.
 */
export type AssignTargetState = "available" | "folderMissing" | "noTools" | "assigned";

export function assignTargetState({
  pathExists,
  toolCount,
  missingToolCount,
}: {
  pathExists: boolean;
  toolCount: number;
  /** Tools of the project at least one selected skill is not on yet. */
  missingToolCount: number;
}): AssignTargetState {
  if (!pathExists) return "folderMissing";
  if (toolCount === 0) return "noTools";
  if (missingToolCount === 0) return "assigned";
  return "available";
}

/** Where the matrix puts focus when the row holding it left the shown rows. */
export type MatrixFocusTarget = { kind: "row"; skillId: string } | { kind: "filter" };

/**
 * N2 (ticket 17 audit): a repair or an unassign under a chip (Issues,
 * Assigned) can take the row holding focus out of the shown rows. Focus then
 * goes to the next surviving row (in display order), the previous one if the
 * row was last, and the active chip when no row is left. `null` when the row
 * is still shown — the cell's own rule applies.
 */
export function matrixFocusAfterLeave(
  before: readonly string[],
  after: readonly string[],
  left: string,
): MatrixFocusTarget | null {
  if (after.includes(left)) return null;
  const shown = new Set(after);
  const index = before.indexOf(left);
  const next =
    index < 0
      ? after[0]
      : (before.slice(index + 1).find((id) => shown.has(id)) ??
        before
          .slice(0, index)
          .reverse()
          .find((id) => shown.has(id)) ??
        after[0]);
  return next === undefined ? { kind: "filter" } : { kind: "row", skillId: next };
}
