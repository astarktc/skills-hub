/**
 * The Projects surface's pure presentation (ticket 17): what one matrix cell
 * says — its state, the Synced strip's mark for it, the word shown on focus
 * and hover, its accessible name and its repair — the column headers' Tool
 * labels, the matrix chips' rules and the legend. One fold, so the cell, the
 * legend and the chips never disagree; the marks are the Synced strip's
 * vocabulary (`StripMarkState`, drawn by `StripMarkIcon`).
 */
import type { HarnessRekey, ProjectSkillAssignmentDto } from "../components/projects/types";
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
  /**
   * The mark drawn beside the checkbox; null for an unassigned cell, and for a
   * Deployment with nothing wrong but its place (`pendingMove` is its mark).
   */
  mark: StripMarkState | null;
  /** Its Deployment waits to move: a mark of its own, beside a fault's. */
  pendingMove: boolean;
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
  /** The project's folder is missing: nothing in it can move until it is back. */
  folderMissing?: boolean;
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
export function matrixCell({ skill, tool, assignment, inFlight, folderMissing = false }: MatrixCellInput, t: Translate): MatrixCell {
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
  // What is wrong where it waits: the move repairs it, never a re-deploy there.
  const faultDetail = !REPAIRABLE.has(state)
    ? null
    : state === "failed" && assignment?.last_error
      ? t("projectsSurface.fault.failedWith", { error: assignment.last_error })
      : t(`projectsSurface.fault.${state}`);
  const word = inFlight
    ? t("projectsSurface.cell.syncing")
    : waitsAt !== null
      ? [...(faultDetail ? [t(`projectsSurface.state.${state}`)] : []), t("projectsSurface.cell.pendingMove")].join(", ")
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
  // What is wrong with it first, if anything, then where it is and what moves it.
  const detail =
    inFlight || waitsAt === null
      ? stateDetail
      : [
          ...(faultDetail ? [faultDetail] : []),
          t(folderMissing ? "projectsSurface.detail.pendingMoveFolderMissing" : "projectsSurface.detail.pendingMove", {
            path: waitsAt,
          }),
        ].join(" \u2014 ");
  const parts = [word ?? t("projectsSurface.cell.notAssigned"), detail].filter(Boolean).join(" \u2014 ");
  const name = [
    t("projectsSurface.cell.name", { skill: skill.name, tool: tool.label, state: parts }),
    ...(alsoGlobal ? [t("projectsSurface.cell.alsoGlobal")] : []),
  ].join(", ");
  return {
    state,
    assigned,
    mark: assigned && (waitsAt === null || faultDetail !== null) ? MATRIX_CELL_MARK[state as AssignedCellState] : null,
    pendingMove: waitsAt !== null,
    word,
    detail,
    name,
    alsoGlobal,
    // Kept while the cell's own action runs (its button pends and holds focus).
    repairs: waitsAt !== null ? (folderMissing ? [] : ["move"]) : REPAIRABLE.has(state) ? ["sync"] : [],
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
  tools: readonly { tool: string; folder_key: string; rekey: HarnessRekey | null }[],
  labelOf: (tool: string) => string,
  /** Installed project Tool keys; null while the catalog has not loaded (nothing is called "not detected"). */
  installed: readonly string[] | null,
): MatrixColumn[] {
  return tools.map(({ tool, folder_key, rekey }) => ({
    key: tool,
    folder: folder_key,
    label: labelOf(tool),
    // The project catalog does not list one that awaits its re-key, so it says
    // nothing about it being here.
    detected: installed === null || rekey !== null || installed.includes(tool),
  }));
}

/** A configured harness the project catalog lists no more, as Configure harnesses shows it. */
export type AwaitingHarness = {
  key: string;
  label: string;
  /** What its new name waits for, in words. */
  note: string;
  /** Moving (or finishing) something is the operator's to do. */
  actionable: boolean;
};

/**
 * The project's harnesses stored under a key no catalog row carries (one that
 * joined a group since, or was renamed), each named, so the dialog lists it as
 * a row of its own: seen, and removable, under the very key it is stored as.
 * It is never folded into the row it will become: saving that would drop its
 * Deployments for a choice nobody made. Each says what it waits for as it is:
 * only some of them wait for a move the operator can run.
 */
export function awaitingHarnesses(
  tools: readonly { tool: string; rekey: HarnessRekey | null }[],
  labelOf: (tool: string) => string,
  folderMissing: boolean,
  t: Translate,
): AwaitingHarness[] {
  return tools.flatMap(({ tool, rekey }) => {
    if (!rekey) return [];
    // No run works in a project whose folder is missing.
    const waits = folderMissing && (rekey.waits === "move" || rekey.waits === "record") ? "folderMissing" : rekey.waits;
    return [
      {
        key: tool,
        label: labelOf(tool),
        note: t(`projectsSurface.rekey.${waits}`, { to: labelOf(rekey.to) }),
        actionable: waits === "move" || waits === "disable",
      },
    ];
  });
}

/** The matrix chips: Assigned · Issues (All is the lens's "all"). */
export type MatrixFilter = "all" | "assigned" | "issues";

const ISSUE_STATUSES: ReadonlySet<ProjectSkillAssignmentDto["status"]> = new Set(["stale", "missing", "error"]);

/**
 * Each chip's rule over the project's assignment rows: Assigned — the skill
 * holds any assignment here; Issues — any of them is stale, missing or
 * failed (what **Sync this** repairs), or waits to move (what Move Deployments
 * does). A disabled skill has no issue here.
 */
export function matrixFilters(
  assignments: readonly Pick<ProjectSkillAssignmentDto, "skill_id" | "status" | "pending_move_from">[],
): Readonly<Record<Exclude<MatrixFilter, "all">, (skill: { id: string; disabled_at: number | null }) => boolean>> {
  const assigned = new Set<string>();
  const issues = new Set<string>();
  for (const row of assignments) {
    assigned.add(row.skill_id);
    const waits = row.pending_move_from !== null && row.status !== "disabled";
    if (ISSUE_STATUSES.has(row.status) || waits) issues.add(row.skill_id);
  }
  return {
    assigned: (skill) => assigned.has(skill.id),
    issues: (skill) => skill.disabled_at === null && issues.has(skill.id),
  };
}

export type MatrixLegendEntry = {
  state: AssignedCellState | "pendingMove";
  /** The strip's mark; null for `pendingMove`, whose mark is the matrix's own. */
  mark: StripMarkState | null;
  word: string;
  detail: string;
};

/** The legend, from the same vocabulary as the cells: mark + word + meaning. */
export function matrixLegend(t: Translate): MatrixLegendEntry[] {
  return [
    ...MATRIX_STATES.map((state) => ({
      state,
      mark: MATRIX_CELL_MARK[state],
      word: t(`projectsSurface.state.${state}`),
      detail: t(`projectsSurface.detail.${state}`),
    })),
    {
      state: "pendingMove",
      mark: null,
      word: t("projectsSurface.cell.pendingMove"),
      detail: t("projectsSurface.legend.pendingMoveDetail"),
    },
  ];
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
