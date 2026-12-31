import i18next from "i18next";
import { describe, expect, it } from "vitest";
import { resources } from "../i18n/resources";
import {
  assignTargetState,
  awaitingHarnesses,
  matrixFocusAfterLeave,
  MATRIX_CELL_MARK,
  MATRIX_STATES,
  matrixCell,
  matrixColumns,
  matrixFilters,
  matrixLegend,
  projectToolLabel,
  type MatrixCellInput,
} from "./projectPresentation";

const t = (key: string, opts?: Record<string, unknown>) =>
  opts ? `${key} ${JSON.stringify(opts)}` : key;

const skill = (over: Partial<MatrixCellInput["skill"]> = {}): MatrixCellInput["skill"] => ({
  name: "tdd",
  disabled_at: null,
  targets: [],
  ...over,
});
const tool = { key: "claude_code", label: "Claude Code" };
const cell = (input: Partial<MatrixCellInput>) =>
  matrixCell({ skill: skill(), tool, assignment: undefined, inFlight: false, ...input }, t);

describe("matrixCell", () => {
  it("an unassigned cell has no mark and says so in its name", () => {
    const out = cell({});
    expect(out).toMatchObject({ state: "unassigned", assigned: false, mark: null, word: null, repairs: [], alsoGlobal: false });
    expect(out.name).toBe(t("projectsSurface.cell.name", { skill: "tdd", tool: "Claude Code", state: "projectsSurface.cell.notAssigned" }));
  });

  it.each([
    ["synced", "synced", "synced", []],
    ["stale", "stale", "stale", ["sync"]],
    ["missing", "missing", "missing", ["sync"]],
    ["pending", "pending", "not_synced", []],
    ["error", "failed", "failed", ["sync"]],
    ["disabled", "disabled", "disabled", []],
  ] as const)("status %s reads %s with the strip's %s mark", (status, state, mark, repairs) => {
    const out = cell({ assignment: { status, last_error: null, pending_move_from: null } });
    expect(out.state).toBe(state);
    expect(out.mark).toBe(mark);
    expect(out.repairs).toEqual(repairs);
    expect(out.word).toBe(`projectsSurface.state.${state}`);
    // The name carries the word and its meaning — the state is never colour or shape alone.
    expect(out.name).toContain(`projectsSurface.state.${state}`);
    expect(out.name).toContain(state === "failed" ? "projectsSurface.detail.failed" : `projectsSurface.detail.${state}`);
  });

  it("a failed cell names its error", () => {
    const out = cell({ assignment: { status: "error", last_error: "Permission denied (os error 13)", pending_move_from: null } });
    expect(out.detail).toBe(t("projectsSurface.detail.failedWith", { error: "Permission denied (os error 13)" }));
    expect(out.name).toContain("Permission denied (os error 13)");
  });

  it("D17: a live global target marks the cell 'also global' and keeps it a normal cell", () => {
    const global = skill({ targets: [{ tool: "claude_code", status: "synced", synced_at: 1, deployed: true }] });
    const unassigned = matrixCell({ skill: global, tool, assignment: undefined, inFlight: false }, t);
    expect(unassigned).toMatchObject({ alsoGlobal: true, assigned: false, state: "unassigned" });
    expect(unassigned.name.endsWith(", projectsSurface.cell.alsoGlobal")).toBe(true);
    const assigned = matrixCell({ skill: global, tool, assignment: { status: "synced", last_error: null, pending_move_from: null }, inFlight: false }, t);
    expect(assigned).toMatchObject({ alsoGlobal: true, assigned: true, state: "synced" });
    // A disabled global row, or a never-synced error row, is not a deployment.
    for (const target of [
      { tool: "claude_code", status: "disabled", synced_at: 1, deployed: false },
      { tool: "claude_code", status: "error", synced_at: null, deployed: false },
      { tool: "pi", status: "synced", synced_at: 1, deployed: true },
    ] as const) {
      expect(matrixCell({ skill: skill({ targets: [target] }), tool, assignment: undefined, inFlight: false }, t).alsoGlobal).toBe(false);
    }
  });

  it("a skill disabled at skill grain reads disabled whatever its row says, with no repair", () => {
    const out = matrixCell(
      { skill: skill({ disabled_at: 5 }), tool, assignment: { status: "error", last_error: "x", pending_move_from: null }, inFlight: false },
      t,
    );
    expect(out).toMatchObject({ state: "disabled", mark: "disabled", repairs: [], detail: "projectsSurface.detail.skillDisabled" });
  });

  it("a cell the running action is about says so and keeps its repair (the button pends, holding focus)", () => {
    const out = cell({ assignment: { status: "stale", last_error: null, pending_move_from: null }, inFlight: true });
    expect(out).toMatchObject({ inFlight: true, word: "projectsSurface.cell.syncing", repairs: ["sync"], detail: null });
  });
});

describe("a Deployment that waits to move (round 20 #108)", () => {
  const from = "/work/webapp/.kilocode/skills/tdd";
  const detail = t("projectsSurface.detail.pendingMove", { path: from });

  it("says where it still is, and its one repair is the move, never a re-sync", () => {
    const out = cell({ assignment: { status: "synced", last_error: null, pending_move_from: from } });
    expect(out).toMatchObject({ assigned: true, word: "projectsSurface.cell.pendingMove", detail, repairs: ["move"] });
    expect(out.name).toContain(from);
  });

  it.each([
    ["error", "boom", t("projectsSurface.detail.failedWith", { error: "boom" })],
    ["missing", null, "projectsSurface.detail.missing"],
  ] as const)("keeps what is wrong with it beside that: %s", (status, last_error, wrong) => {
    const out = cell({ assignment: { status, last_error, pending_move_from: from } });
    expect(out.detail).toContain(detail);
    expect(out.detail).toContain(wrong);
    expect(out.repairs).toEqual(["move"]);
  });

  it("switched off for the skill, there is nothing on disk to move", () => {
    const out = cell({
      skill: skill({ disabled_at: 5 }),
      assignment: { status: "disabled", last_error: null, pending_move_from: from },
    });
    expect(out).toMatchObject({ repairs: [], detail: "projectsSurface.detail.skillDisabled" });
  });
});

describe("a harness entry that awaits its new key", () => {
  const tools = [
    { tool: "agents_skills", folder_key: "agents_skills", awaits_rekey: false },
    { tool: "goose", folder_key: "goose", awaits_rekey: true },
    { tool: "clawdbot", folder_key: "clawdbot", awaits_rekey: true },
  ];
  const labelOf = (key: string) => key.toUpperCase();

  it("is a row of its own under the key it is stored as, never the group's", () => {
    expect(awaitingHarnesses(tools, labelOf)).toEqual([
      { key: "goose", label: "GOOSE" },
      { key: "clawdbot", label: "CLAWDBOT" },
    ]);
  });

  it("is not called undetected: the catalog lists it no more and says nothing about it", () => {
    expect(matrixColumns(tools, labelOf, ["agents_skills"]).map((column) => column.detected)).toEqual([true, true, true]);
  });
});

describe("matrixColumns", () => {
  it("labels each configured Tool from the catalog and says when detection does not see it", () => {
    const labels: Record<string, string> = { claude_code: "Claude Code", windsurf: "Windsurf" };
    const tools = [
      { tool: "claude_code", folder_key: "claude_code", awaits_rekey: false },
      { tool: "windsurf", folder_key: "windsurf", awaits_rekey: false },
      { tool: "zed", folder_key: "zed", awaits_rekey: false },
    ];
    expect(matrixColumns(tools, (key) => labels[key] ?? key, ["claude_code"])).toEqual([
      { key: "claude_code", folder: "claude_code", label: "Claude Code", detected: true },
      { key: "windsurf", folder: "windsurf", label: "Windsurf", detected: false },
      { key: "zed", folder: "zed", label: "zed", detected: false },
    ]);
  });

  it("carries the Deployment folder each column reads (two Tools may share one)", () => {
    const tools = [
      { tool: "trae", folder_key: "trae", awaits_rekey: false },
      { tool: "trae_cn", folder_key: "trae", awaits_rekey: false },
    ];
    expect(matrixColumns(tools, (key) => key, null).map((column) => [column.key, column.folder])).toEqual([
      ["trae", "trae"],
      ["trae_cn", "trae"],
    ]);
    // Before the catalog loads nothing is called "not detected".
    expect(matrixColumns(tools, (key) => key, null).every((column) => column.detected)).toBe(true);
  });
});

describe("matrixFilters", () => {
  const rows = [
    { skill_id: "a", status: "synced" },
    { skill_id: "b", status: "stale" },
    { skill_id: "c", status: "error" },
    { skill_id: "d", status: "missing" },
    { skill_id: "e", status: "disabled" },
    { skill_id: "f", status: "pending" },
  ] as const;
  const filters = matrixFilters(rows);
  const live = (id: string) => ({ id, disabled_at: null });
  it("Assigned keeps every skill with a row here", () => {
    expect(["a", "b", "c", "d", "e", "f", "z"].filter((id) => filters.assigned(live(id)))).toEqual(["a", "b", "c", "d", "e", "f"]);
  });
  it("Issues keeps what Sync this repairs — stale, missing, failed — never a disabled skill", () => {
    expect(["a", "b", "c", "d", "e", "f"].filter((id) => filters.issues(live(id)))).toEqual(["b", "c", "d"]);
    expect(filters.issues({ id: "c", disabled_at: 3 })).toBe(false);
  });
});

describe("matrixLegend", () => {
  it("lists every assigned state with the cell's own mark and word", () => {
    expect(matrixLegend(t).map(({ state, mark, word }) => [state, mark, word])).toEqual(
      MATRIX_STATES.map((state) => [state, MATRIX_CELL_MARK[state], `projectsSurface.state.${state}`]),
    );
  });
  it("every state has its word and meaning in the catalog", () => {
    const en = resources.en.translation.projectsSurface;
    for (const state of MATRIX_STATES) {
      expect(en.state[state]).toBeTruthy();
      expect(en.detail[state]).toBeTruthy();
    }
  });
});

describe("assignTargetState (the Assign-to-project picker)", () => {
  it("refuses a project whose folder is missing before any other reason", () => {
    expect(assignTargetState({ pathExists: false, toolCount: 2, missingToolCount: 2 })).toBe("folderMissing");
    expect(assignTargetState({ pathExists: false, toolCount: 0, missingToolCount: 0 })).toBe("folderMissing");
  });
  it("refuses a project with no Tools, then one with every skill on every Tool", () => {
    expect(assignTargetState({ pathExists: true, toolCount: 0, missingToolCount: 0 })).toBe("noTools");
    expect(assignTargetState({ pathExists: true, toolCount: 2, missingToolCount: 0 })).toBe("assigned");
  });
  it("offers a present project with a Tool to add", () => {
    expect(assignTargetState({ pathExists: true, toolCount: 2, missingToolCount: 1 })).toBe("available");
  });
});

describe("matrixFocusAfterLeave (N2: a row filtered away under focus)", () => {
  it("is null while the row is still shown", () => {
    expect(matrixFocusAfterLeave(["a", "b"], ["a", "b"], "a")).toBeNull();
  });
  it("goes to the next surviving row in display order", () => {
    expect(matrixFocusAfterLeave(["a", "b", "c", "d"], ["a", "c", "d"], "b")).toEqual({ kind: "row", skillId: "c" });
    // The next row may have left too: the first survivor after it.
    expect(matrixFocusAfterLeave(["a", "b", "c", "d"], ["a", "d"], "b")).toEqual({ kind: "row", skillId: "d" });
  });
  it("goes to the previous row when the one that left was last", () => {
    expect(matrixFocusAfterLeave(["a", "b", "c"], ["a", "b"], "c")).toEqual({ kind: "row", skillId: "b" });
  });
  it("goes to the active chip when no row is left", () => {
    expect(matrixFocusAfterLeave(["a"], [], "a")).toEqual({ kind: "filter" });
  });
  it("an unknown previous order falls back to the first shown row", () => {
    expect(matrixFocusAfterLeave([], ["x"], "a")).toEqual({ kind: "row", skillId: "x" });
  });
});

describe("projectToolLabel", () => {
  it("a group entry counts the harnesses it absorbs, so the count never drifts from the registry", async () => {
    const i18n = i18next.createInstance();
    await i18n.init({ resources, lng: "en", interpolation: { escapeValue: false } });
    const group = { label: ".agents/skills", constituents: ["Cursor", "Codex", "Zed"] };
    expect(projectToolLabel(group, i18n.t)).toBe(".agents/skills (3 harnesses)");
    expect(projectToolLabel({ ...group, constituents: ["Cursor"] }, i18n.t)).toBe(".agents/skills (1 harness)");
  });

  it("a plain Tool keeps its catalog label", () => {
    expect(projectToolLabel({ label: "Claude Code", constituents: [] }, t)).toBe("Claude Code");
  });
});
