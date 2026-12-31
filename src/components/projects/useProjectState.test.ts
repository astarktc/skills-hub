// Tests at the ProjectState seam. Every project mutation returns the fresh
// view of the project it changed (`ProjectViewDto`), so the hook applies one
// result instead of orchestrating follow-up reads — these tests assert the
// state that got applied, not how many calls it took. The backend is mocked
// at the invokeTauri module seam.

const emptyRemoval = (): RemovalReport => ({
  targets: [],
  central_removed: false,
  record_deleted: false, cleared_markers: [], disabled_markers: [],
});

import { StrictMode } from "react";
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  CommandError,
  GitignoreStatusDto,
  IgnoreUpdateOptions,
  ProjectDto,
  ProjectSkillAssignmentDto,
  ProjectToolDto,
  ProjectSyncOutcome,
  ProjectSyncReport,
  ProjectViewDto,
  RemovalReport,
} from "./types";

vi.mock("../../lib/tauri", () => ({
  isTauri: true,
  invokeTauri: vi.fn(),
}));

import {
  invokeTauri,
  type CommandName,
  type Commands,
} from "../../lib/tauri";
import { useProjectState, type ToggleResult } from "./useProjectState";

// The seam is generic over the command table; the stub switches on the
// command name, so it is typed loosely (positional args, unknown result).
const mockInvoke = vi.mocked(
  invokeTauri as unknown as (
    command: CommandName,
    ...args: unknown[]
  ) => Promise<unknown>,
);

function toolRecords(projectId: string, tools: string[]): ProjectToolDto[] {
  return tools.map((tool) => ({
    id: `${projectId}:${tool}`,
    project_id: projectId,
    tool,
    folder_key: tool,
    awaits_rekey: false,
  }));
}

function assignmentRecord(
  projectId: string,
  skillId: string,
  tool: string,
): ProjectSkillAssignmentDto {
  return {
    id: `${projectId}:${skillId}:${tool}`,
    project_id: projectId,
    skill_id: skillId,
    skill_name: skillId,
    tool,
    mode: "symlink",
    status: "synced",
    last_error: null,
    synced_at: 1,
    content_hash: null,
    created_at: 1,
    disabled: false,
    deployed: true,
    pending_move_from: null,
  };
}

function syncItem(
  row: ProjectSkillAssignmentDto,
  status: ProjectSyncOutcome["status"] = { status: "synced" },
): ProjectSyncOutcome {
  return {
    assignment_id: row.id,
    project_id: row.project_id,
    skill_id: row.skill_id,
    skill_name: row.skill_name,
    tool: row.tool,
    folder_key: row.tool,
    status,
  };
}

/**
 * A tiny in-memory backend with the same contract as the real one: each
 * mutation applies its write and answers with the resulting view.
 */
function stubBackend(options: { reconciled?: boolean } = {}) {
  const reconciled = options.reconciled ?? true;
  // Projects whose next read's reconcile pass rewrites a status (once).
  const rewriteOnRead = new Set<string>();
  const order: string[] = [];
  const projectIds: string[] = [];
  const toolsByProject = new Map<string, string[]>();
  const assignmentsByProject = new Map<string, ProjectSkillAssignmentDto[]>();
  let nextId = 1;

  const projectRow = (id: string): ProjectDto => {
    const tools = toolsByProject.get(id) ?? [];
    const assignments = assignmentsByProject.get(id) ?? [];
    return {
      id,
      path: `/work/${id}`,
      name: id,
      created_at: 1,
      updated_at: 1,
      tool_count: tools.length,
      skill_count: new Set(assignments.map((a) => a.skill_id)).size,
      assignment_count: assignments.length,
      sync_status: assignments.length === 0 ? "none" : "synced",
      path_exists: true,
    };
  };
  const view = (id: string): ProjectViewDto => ({
    project: projectRow(id),
    tools: toolRecords(id, toolsByProject.get(id) ?? []),
    assignments: assignmentsByProject.get(id) ?? [],
    reconciled,
    rewrote_statuses: false,
  });

  mockInvoke.mockImplementation((command, ...args) => {
    order.push(command);
    switch (command) {
      case "listProjects":
        return Promise.resolve(projectIds.map(projectRow));
      case "registerProject": {
        const id = `p${nextId++}`;
        projectIds.push(id);
        return Promise.resolve(view(id));
      }
      case "removeProject": {
        const [projectId] = args as Parameters<Commands["removeProject"]>;
        projectIds.splice(projectIds.indexOf(projectId), 1);
        return Promise.resolve({
          projects: projectIds.map(projectRow),
          report: emptyRemoval(),
        });
      }
      case "getProjectView": {
        const [projectId] = args as Parameters<Commands["getProjectView"]>;
        const rewrote = rewriteOnRead.delete(projectId);
        return Promise.resolve({ ...view(projectId), rewrote_statuses: rewrote });
      }
      case "configureProjectTools": {
        const [projectId, tools] = args as Parameters<
          Commands["configureProjectTools"]
        >;
        toolsByProject.set(projectId, tools);
        // Dropping a tool cascades to its assignments — the backend's view
        // already reflects that.
        assignmentsByProject.set(
          projectId,
          (assignmentsByProject.get(projectId) ?? []).filter((a) =>
            tools.includes(a.tool),
          ),
        );
        return Promise.resolve({ view: view(projectId), report: emptyRemoval() });
      }
      case "toggleProjectSkillAssignment": {
        const [projectId, skillId, tool] = args as Parameters<
          Commands["toggleProjectSkillAssignment"]
        >;
        const rows = assignmentsByProject.get(projectId) ?? [];
        const existing = rows.findIndex(
          (a) => a.skill_id === skillId && a.tool === tool,
        );
        if (existing >= 0) {
          rows.splice(existing, 1);
          assignmentsByProject.set(projectId, rows);
          return Promise.resolve({
            kind: "unassigned",
            view: view(projectId),
            report: emptyRemoval(),
          });
        }
        const created = assignmentRecord(projectId, skillId, tool);
        rows.push(created);
        assignmentsByProject.set(projectId, rows);
        return Promise.resolve({
          kind: "assigned",
          view: view(projectId),
          report: { skipped_projects: [], items: [syncItem(created)] },
        });
      }
      case "bulkAssignSkill": {
        const [projectId, skillId] = args as Parameters<
          Commands["bulkAssignSkill"]
        >;
        const rows = assignmentsByProject.get(projectId) ?? [];
        const items: ProjectSyncOutcome[] = [];
        for (const tool of toolsByProject.get(projectId) ?? []) {
          const held = rows.find((a) => a.skill_id === skillId && a.tool === tool);
          if (held) {
            items.push(syncItem(held, { status: "already_assigned" }));
          } else {
            const created = assignmentRecord(projectId, skillId, tool);
            rows.push(created);
            items.push(syncItem(created));
          }
        }
        assignmentsByProject.set(projectId, rows);
        return Promise.resolve({ view: view(projectId), report: { items, skipped_projects: [] } });
      }
      case "bulkUnassignSkill": {
        const [projectId, skillId] = args as Parameters<
          Commands["bulkUnassignSkill"]
        >;
        const rows = assignmentsByProject.get(projectId) ?? [];
        const removed = rows.filter((a) => a.skill_id === skillId);
        assignmentsByProject.set(
          projectId,
          rows.filter((a) => a.skill_id !== skillId),
        );
        return Promise.resolve({
          view: view(projectId),
          report: {
            targets: removed.map((a) => ({
              path: `/work/${projectId}/${a.tool}/${skillId}`,
              rows: [
                {
                  scope: "assignment",
                  id: a.id,
                  project_id: projectId,
                  skill_id: skillId,
                  tool: a.tool,
                  folder_key: a.tool,
                },
              ],
              status: { status: "removed" },
            })),
            central_removed: false,
            record_deleted: false, cleared_markers: [], disabled_markers: [],
          } satisfies RemovalReport,
        });
      }
      case "resyncProject": {
        const [projectId] = args as Parameters<Commands["resyncProject"]>;
        return Promise.resolve({
          view: view(projectId),
          report: {
            items: (assignmentsByProject.get(projectId) ?? []).map((a) =>
              syncItem(a),
            ),
          },
        });
      }
      case "resyncProjectAssignment": {
        const [projectId, skillId, tool] = args as Parameters<Commands["resyncProjectAssignment"]>;
        const rows = (assignmentsByProject.get(projectId) ?? []).filter(
          (a) => a.skill_id === skillId && a.tool === tool,
        );
        return Promise.resolve({
          view: view(projectId),
          report: { items: rows.map((a) => syncItem(a)), skipped_projects: [] },
        });
      }
      case "resyncAllProjects":
        return Promise.resolve({
          report: { skipped_projects: [], items: [] },
          projects: projectIds.map(projectRow),
        });
      case "updateProjectPath": {
        const [projectId] = args as Parameters<Commands["updateProjectPath"]>;
        return Promise.resolve(view(projectId));
      }
      case "getProjectGitignoreStatus":
        return Promise.resolve({
          in_gitignore: true,
          in_exclude: false,
        } satisfies GitignoreStatusDto);
      case "updateProjectGitignore":
        return Promise.resolve(undefined);
      default:
        return Promise.resolve(undefined);
    }
  });
  return { order, rewriteOnRead };
}

/** Positional args of every call to `command`, typed from the bindings. */
const callsTo = <K extends CommandName>(command: K) =>
  mockInvoke.mock.calls
    .filter(([name]) => name === command)
    .map(([, ...args]) => args as Parameters<Commands[K]>);

const commandOrder = () => mockInvoke.mock.calls.map(([name]) => name);

beforeEach(() => {
  vi.clearAllMocks();
  stubBackend();
});

async function renderReady(deps: Parameters<typeof useProjectState>[0] = {}) {
  const rendered = renderHook(() => useProjectState(deps));
  await waitFor(() => {
    expect(rendered.result.current.projectsLoading).toBe(false);
  });
  return rendered;
}

/** Register p1, select it, and give it a tool set. */
async function withSelectedProject(
  result: { current: ReturnType<typeof useProjectState> },
  tools: string[] = ["claude_code"],
) {
  await act(async () => {
    await result.current.registerProject("/work/p1", {
      add_to_gitignore: false,
      add_to_exclude: false,
    });
  });
  await act(async () => {
    await result.current.selectProject("p1");
  });
  await act(async () => {
    await result.current.configureTools(tools);
  });
}

describe("useProjectState add-project → configure-tools → gitignore", () => {
  it("hands the ignore intent captured at registration to configure_project_tools", async () => {
    const { result } = await renderReady();
    const intent: IgnoreUpdateOptions = {
      add_to_gitignore: true,
      add_to_exclude: false,
    };

    let created: ProjectDto | undefined;
    await act(async () => {
      created = await result.current.registerProject("/work/p1", intent);
    });
    expect(created?.id).toBe("p1");
    // Registration alone never touches ignore files: the patterns come
    // from persisted tools, which do not exist yet.
    expect(callsTo("updateProjectGitignore")).toEqual([]);
    expect(callsTo("configureProjectTools")).toEqual([]);

    await act(async () => {
      await result.current.selectProject("p1");
    });
    await act(async () => {
      await result.current.configureTools(["claude_code", "windsurf"]);
    });

    expect(callsTo("configureProjectTools")).toEqual([
      ["p1", ["claude_code", "windsurf"], intent],
    ]);
    // One command owns the whole sequence — no separate gitignore replay.
    expect(callsTo("updateProjectGitignore")).toEqual([]);
    expect(commandOrder().indexOf("registerProject")).toBeLessThan(
      commandOrder().indexOf("configureProjectTools"),
    );
    expect(result.current.tools.map((t) => t.tool)).toEqual([
      "claude_code",
      "windsurf",
    ]);
  });

  it("consumes the intent once: a later tool config carries no gitignore", async () => {
    const { result } = await renderReady();
    await act(async () => {
      await result.current.registerProject("/work/p1", {
        add_to_gitignore: true,
        add_to_exclude: true,
      });
    });
    await act(async () => {
      await result.current.selectProject("p1");
    });
    await act(async () => {
      await result.current.configureTools(["claude_code"]);
    });
    await act(async () => {
      await result.current.configureTools(["claude_code", "pi"]);
    });

    expect(
      callsTo("configureProjectTools").map(([, , gitignore]) => gitignore),
    ).toEqual([{ add_to_gitignore: true, add_to_exclude: true }, null]);
  });

  it("registers without an intent when neither toggle is set", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result);

    expect(callsTo("configureProjectTools")[0]?.[2]).toBeNull();
  });

  it("drops the intent when tools are configured for a different project", async () => {
    const { result } = await renderReady();
    await act(async () => {
      await result.current.registerProject("/work/p1", {
        add_to_gitignore: true,
        add_to_exclude: false,
      });
    });
    await act(async () => {
      await result.current.registerProject("/work/p2", {
        add_to_gitignore: false,
        add_to_exclude: false,
      });
    });
    await act(async () => {
      await result.current.selectProject("p1");
    });
    await act(async () => {
      await result.current.configureTools(["claude_code"]);
    });

    // p2's registration superseded p1's intent; nothing is written for p1.
    expect(callsTo("configureProjectTools")).toEqual([
      ["p1", ["claude_code"], null],
    ]);
  });

  it("converges on the backend's view when the batch command fails", async () => {
    const { result } = await renderReady();
    await act(async () => {
      await result.current.registerProject("/work/p1", {
        add_to_gitignore: true,
        add_to_exclude: false,
      });
    });
    await act(async () => {
      await result.current.selectProject("p1");
    });
    // Tools persisted, ignore write failed: the command errors but the
    // backend now reports the new tool set. The rejection carries a real
    // wire code (typed as `CommandError`, so a fabricated code fails the
    // build) — this is what the backend raises when the project dir went
    // missing between registration and the ignore write.
    const ignoreWriteFailure: CommandError = {
      code: "INVALID_PATH",
      path: "/work/p1",
      reason: "missing",
    };
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "configureProjectTools") {
        return base("configureProjectTools", ...args).then(() =>
          Promise.reject(ignoreWriteFailure),
        );
      }
      return base(command, ...args);
    });

    await act(async () => {
      await expect(
        result.current.configureTools(["claude_code"]),
      ).rejects.toMatchObject({ code: "INVALID_PATH", reason: "missing" });
    });

    expect(result.current.tools.map((t) => t.tool)).toEqual(["claude_code"]);
  });

  it("retains the intent when the command fails so a retry replays it", async () => {
    const { result } = await renderReady();
    const intent: IgnoreUpdateOptions = {
      add_to_gitignore: true,
      add_to_exclude: true,
    };
    await act(async () => {
      await result.current.registerProject("/work/p1", intent);
    });
    await act(async () => {
      await result.current.selectProject("p1");
    });

    const base = mockInvoke.getMockImplementation()!;
    let failNext = true;
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "configureProjectTools" && failNext) {
        failNext = false;
        return Promise.reject({ code: "INTERNAL", message: "disk full" });
      }
      return base(command, ...args);
    });

    await act(async () => {
      await expect(
        result.current.configureTools(["claude_code"]),
      ).rejects.toMatchObject({ code: "INTERNAL" });
    });
    // The modal stays open on failure; Confirm again must carry the intent.
    await act(async () => {
      await result.current.configureTools(["claude_code"]);
    });

    expect(
      callsTo("configureProjectTools").map(([, , gitignore]) => gitignore),
    ).toEqual([intent, intent]);
  });

  it("discards the intent when the tool-config modal is dismissed", async () => {
    const { result } = await renderReady();
    await act(async () => {
      await result.current.registerProject("/work/p1", {
        add_to_gitignore: true,
        add_to_exclude: false,
      });
    });
    await act(async () => {
      await result.current.selectProject("p1");
    });
    act(() => {
      result.current.discardPendingIgnore();
    });
    await act(async () => {
      await result.current.configureTools(["claude_code"]);
    });

    expect(callsTo("configureProjectTools")[0]?.[2]).toBeNull();
  });
});

describe("useProjectState applies the view a mutation returns", () => {
  it("applies tools, assignments and the project row from configureTools alone", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    mockInvoke.mockClear();

    await act(async () => {
      await result.current.configureTools(["pi", "cursor"]);
    });

    expect(commandOrder()).toEqual(["configureProjectTools"]);
    expect(result.current.tools.map((t) => t.tool)).toEqual(["pi", "cursor"]);
    expect(
      result.current.projects.find((p) => p.id === "p1")?.tool_count,
    ).toBe(2);
  });

  it("shows the cascade when a tool is dropped, without re-reading", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi", "cursor"]);
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    await act(async () => {
      await result.current.toggleAssignment("s1", "cursor");
    });
    expect(result.current.assignments).toHaveLength(2);
    mockInvoke.mockClear();

    await act(async () => {
      await result.current.configureTools(["cursor"]);
    });

    expect(commandOrder()).toEqual(["configureProjectTools"]);
    expect(result.current.assignments.map((a) => a.tool)).toEqual(["cursor"]);
    const row = result.current.projects.find((p) => p.id === "p1");
    expect(row?.tool_count).toBe(1);
    expect(row?.assignment_count).toBe(1);
  });

  it("applies the view and hands back the dropped tools' report from configureTools", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi", "cursor"]);
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    // pi's artifact stayed on disk: the backend keeps the tool row and its
    // `error` assignment (ADR-0002), answers with that view, and the report
    // names the path. The hook applies the view and returns the report
    // unread — the fold interprets it.
    const kept: RemovalReport = {
      targets: [
        {
          rows: [{ scope: "assignment", id: "a1", project_id: "p1", skill_id: "s1", tool: "pi", folder_key: "pi" }],
          path: "/work/p1/.pi/skills/s1",
          status: { status: "failed", error: { code: "OTHER", message: "busy" } },
        },
      ],
      central_removed: false,
      record_deleted: false, cleared_markers: [], disabled_markers: [],
    };
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "configureProjectTools") {
        const [projectId] = args as Parameters<Commands["configureProjectTools"]>;
        return base("getProjectView", projectId).then((view) => {
          const settled = view as ProjectViewDto;
          return {
            view: {
              ...settled,
              assignments: settled.assignments.map((a) => ({
                ...a,
                status: "error",
                last_error: "busy",
              })),
            } satisfies ProjectViewDto,
            report: kept,
          };
        });
      }
      return base(command, ...args);
    });
    mockInvoke.mockClear();

    let report: RemovalReport | undefined;
    await act(async () => {
      report = await result.current.configureTools(["cursor"]);
    });

    expect(report).toEqual(kept);
    expect(commandOrder()).toEqual(["configureProjectTools"]);
    expect(result.current.tools.map((t) => t.tool)).toEqual(["pi", "cursor"]);
    expect(result.current.assignments.map((a) => a.status)).toEqual(["error"]);
  });

  it("toggles an assignment on and off from the backend's own decision", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["claude_code"]);
    mockInvoke.mockClear();

    await act(async () => {
      expect(await result.current.toggleAssignment("s1", "claude_code")).toEqual({
        kind: "assigned",
        report: { skipped_projects: [],
          items: [
            syncItem(assignmentRecord("p1", "s1", "claude_code")),
          ],
        },
      } satisfies ToggleResult);
    });
    expect(result.current.assignments.map((a) => a.skill_id)).toEqual(["s1"]);
    expect(
      result.current.projects.find((p) => p.id === "p1")?.assignment_count,
    ).toBe(1);

    await act(async () => {
      expect(await result.current.toggleAssignment("s1", "claude_code")).toEqual({
        kind: "unassigned",
        report: emptyRemoval(),
      } satisfies ToggleResult);
    });
    expect(result.current.assignments).toEqual([]);

    // No refetch tail: each toggle is one command, and the frontend never
    // told the backend which way to go.
    expect(commandOrder()).toEqual([
      "toggleProjectSkillAssignment",
      "toggleProjectSkillAssignment",
    ]);
    expect(
      callsTo("toggleProjectSkillAssignment"),
    ).toEqual([
      ["p1", "s1", "claude_code"],
      ["p1", "s1", "claude_code"],
    ]);
  });

  it("returns a kept-target toggle report and applies its view without a refetch", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    const kept: RemovalReport = {
      targets: [{
        path: "/project/.pi/skills/s1",
        rows: [{ scope: "assignment", id: "a1", project_id: "p1", skill_id: "s1", tool: "pi", folder_key: "pi" }],
        status: { status: "failed", error: { code: "OTHER", message: "busy" } },
      }],
      central_removed: false,
      record_deleted: false, cleared_markers: [], disabled_markers: [],
    };
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "toggleProjectSkillAssignment") {
        return base("getProjectView", "p1").then((view) => {
          const settled = view as ProjectViewDto;
          return {
            view: {
              ...settled,
              assignments: settled.assignments.map((a) => ({ ...a, status: "error", last_error: "busy" })),
            } satisfies ProjectViewDto,
            kind: "unassigned",
            report: kept,
          };
        });
      }
      return base(command, ...args);
    });
    mockInvoke.mockClear();
    await act(async () => {
      expect(await result.current.toggleAssignment("s1", "pi")).toEqual({
        kind: "unassigned",
        report: kept,
      } satisfies ToggleResult);
    });
    expect(commandOrder()).toEqual(["toggleProjectSkillAssignment"]);
    expect(result.current.assignments.map((a) => a.status)).toEqual(["error"]);
    expect(result.current.projects.find((p) => p.id === "p1")?.assignment_count).toBe(1);
  });

  it("applies the bulk-assign view without a follow-up read", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi", "cursor"]);
    mockInvoke.mockClear();

    let report: ProjectSyncReport | undefined;
    await act(async () => {
      report = await result.current.assignToProject("p1", ["s1"]);
    });

    expect(commandOrder()).toEqual(["bulkAssignSkill"]);
    expect(result.current.assignments.map((a) => a.tool)).toEqual([
      "pi",
      "cursor",
    ]);
    // The report is handed back unread — counters are the fold's business.
    expect(report?.items.map((i) => [i.tool, i.status.status])).toEqual([
      ["pi", "synced"],
      ["cursor", "synced"],
    ]);
  });

  it("returns a toggle-on sync failure as report data with the kept error row applied", async () => {
    // A sync failure inside a freshly created row is not a thrown command:
    // the backend keeps the row with status `error` and reports it failed.
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    const failure: CommandError = { code: "OTHER", message: "denied" };
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "toggleProjectSkillAssignment") {
        return base(command, ...args).then((raw) => {
          const answered = raw as Extract<
            Awaited<ReturnType<Commands["toggleProjectSkillAssignment"]>>,
            { kind: "assigned" }
          >;
          return {
            kind: "assigned",
            view: {
              ...answered.view,
              assignments: answered.view.assignments.map((a) => ({
                ...a,
                status: "error",
                last_error: "denied",
              })),
            } satisfies ProjectViewDto,
            report: {
              skipped_projects: [],
              items: answered.report.items.map((i) => ({
                ...i,
                status: { status: "failed", error: failure },
              })),
            },
          };
        });
      }
      return base(command, ...args);
    });
    mockInvoke.mockClear();

    let toggled: ToggleResult | null = null;
    await act(async () => {
      toggled = await result.current.toggleAssignment("s1", "pi");
    });

    expect(toggled).toMatchObject({
      kind: "assigned",
      report: { skipped_projects: [], items: [{ tool: "pi", status: { status: "failed", error: failure } }] },
    });
    expect(commandOrder()).toEqual(["toggleProjectSkillAssignment"]);
    expect(result.current.assignments.map((a) => a.status)).toEqual(["error"]);
  });

  it("bulk-unassigns one skill from every tool, applying the view and returning the removal report", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi", "cursor", "claude_code"]);
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    await act(async () => {
      await result.current.toggleAssignment("s2", "pi");
    });
    // s1 comes off cursor by hand first: only its remaining assignments go.
    await act(async () => {
      await result.current.toggleAssignment("s1", "cursor");
    });
    const base = mockInvoke.getMockImplementation()!;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    mockInvoke.mockImplementation((command, ...args) =>
      command === "bulkUnassignSkill"
        ? gate.then(() => base(command, ...args))
        : base(command, ...args),
    );
    mockInvoke.mockClear();

    let pending!: Promise<RemovalReport | undefined>;
    act(() => {
      pending = result.current.unassignFromProject("p1", ["s1"]);
    });
    let report: RemovalReport | undefined;
    await act(async () => {
      release();
      report = await pending;
    });

    expect(commandOrder()).toEqual(["bulkUnassignSkill"]);
    expect(callsTo("bulkUnassignSkill")).toEqual([["p1", "s1"]]);
    expect(report?.targets.flatMap((t) => t.rows.map((r) => r.tool)).sort()).toEqual([
      "claude_code",
      "pi",
    ]);
    // Only s1 left the project; s2 is untouched.
    expect(result.current.assignments.map((a) => `${a.skill_id}:${a.tool}`)).toEqual([
      "s2:pi",
    ]);
  });

  it("converges on the backend's view when bulk unassign throws", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi", "cursor"]);
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "bulkUnassignSkill"
        ? Promise.reject({ code: "OTHER", message: "database is locked" } satisfies CommandError)
        : base(command, ...args),
    );
    mockInvoke.mockClear();

    await act(async () => {
      await expect(result.current.unassignFromProject("p1", ["s1"])).rejects.toMatchObject({
        code: "OTHER",
      });
    });

    expect(commandOrder()).toEqual(["bulkUnassignSkill", "getProjectView"]);
    expect(result.current.assignments).toHaveLength(2);
  });

  it("sends nothing for cell actions without a selected project", async () => {
    const { result } = await renderReady();
    mockInvoke.mockClear();

    await act(async () => {
      expect(await result.current.toggleAssignment("s1", "pi")).toBeNull();
      expect(await result.current.syncAssignment("s1", "pi")).toBeNull();
    });

    expect(commandOrder()).toEqual([]);
  });

  it("applies the resync view and returns its report", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    mockInvoke.mockClear();

    let summary: Awaited<
      ReturnType<typeof result.current.resyncProject>
    > | null = null;
    await act(async () => {
      summary = await result.current.resyncProject();
    });

    expect(commandOrder()).toEqual(["resyncProject"]);
    expect(summary).toMatchObject({ items: [{ tool: "pi", status: { status: "synced" } }] });
    expect(result.current.assignments).toHaveLength(1);
  });

  it("Sync this re-syncs one cell, applying its view with no follow-up read", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi", "cursor"]);
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    mockInvoke.mockClear();

    let report: ProjectSyncReport | null = null;
    await act(async () => {
      report = await result.current.syncAssignment("s1", "cursor");
    });

    expect(commandOrder()).toEqual(["resyncProjectAssignment"]);
    expect(callsTo("resyncProjectAssignment")).toEqual([["p1", "s1", "cursor"]]);
    expect(report).toMatchObject({ items: [{ tool: "cursor", status: { status: "synced" } }], skipped_projects: [] });
  });

  it("converges on the backend's view when Sync this throws", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "resyncProjectAssignment"
        ? Promise.reject({ code: "NOT_FOUND", kind: "assignment", id: "p1/s1/pi" } satisfies CommandError)
        : base(command, ...args),
    );
    mockInvoke.mockClear();

    await act(async () => {
      await expect(result.current.syncAssignment("s1", "pi")).rejects.toMatchObject({ code: "NOT_FOUND" });
    });

    expect(commandOrder()).toEqual(["resyncProjectAssignment", "getProjectView"]);
  });

  it("converges on the backend's view when a resync throws", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "resyncProject" || command === "resyncAllProjects"
        ? Promise.reject({ code: "OTHER", message: "busy" } satisfies CommandError)
        : base(command, ...args),
    );
    mockInvoke.mockClear();

    await act(async () => {
      await expect(result.current.resyncProject()).rejects.toMatchObject({ code: "OTHER" });
    });
    await act(async () => {
      await expect(result.current.resyncAll()).rejects.toMatchObject({ code: "OTHER" });
    });

    expect(commandOrder()).toEqual([
      "resyncProject",
      "getProjectView",
      "resyncAllProjects",
      "getProjectView",
    ]);
  });

  it("resync-all returns the one report spanning every project and re-reads only the shown matrix", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    const spanning: ProjectSyncReport = { skipped_projects: [],
      items: [
        syncItem(assignmentRecord("p1", "s1", "pi")),
        syncItem(assignmentRecord("p9", "s1", "pi"), {
          status: "failed",
          error: { code: "OTHER", message: "denied" },
        }),
      ],
    };
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "resyncAllProjects"
        ? base(command, ...args).then((raw) => ({
            ...(raw as Awaited<ReturnType<Commands["resyncAllProjects"]>>),
            report: spanning,
          }))
        : base(command, ...args),
    );
    mockInvoke.mockClear();

    let answer: { report: ProjectSyncReport; viewRefreshed: boolean } | undefined;
    await act(async () => {
      answer = await result.current.resyncAll();
    });

    expect(answer).toEqual({ report: spanning, viewRefreshed: true });
    expect(commandOrder()).toEqual(["resyncAllProjects", "getProjectView"]);
    expect(callsTo("getProjectView")).toEqual([["p1"]]);
  });

  it("resync-all keeps its report and marks the view stale when the matrix re-read fails", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result);
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "getProjectView"
        ? Promise.reject({ code: "OTHER", message: "db locked" })
        : base(command, ...args),
    );
    mockInvoke.mockClear();

    let answer: { report: ProjectSyncReport; viewRefreshed: boolean } | undefined;
    await act(async () => {
      answer = await result.current.resyncAll();
    });

    expect(answer?.viewRefreshed).toBe(false);
    expect(answer?.report.items).toBeDefined();
    expect(commandOrder()).toEqual(["resyncAllProjects", "getProjectView"]);
  });

  it("takes the remaining project list straight from removeProject", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result);
    mockInvoke.mockClear();

    let report: RemovalReport | null = null;
    await act(async () => {
      report = await result.current.removeProject("p1");
    });

    expect(commandOrder()).toEqual(["removeProject"]);
    expect(report).toEqual(emptyRemoval());
    expect(result.current.projects).toEqual([]);
    expect(result.current.selectedProjectId).toBeNull();
    expect(result.current.assignments).toEqual([]);
  });

  it("returns the per-target report and keeps the project it lists when an artifact stayed", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    // Artifact removal could not take s1's link off disk: ADR-0002 keeps
    // the row with status `error` and the project stays registered; the
    // command answers with the list that still names it plus the report
    // (report data, not an error). The response carries no matrix, so the
    // hook converges on the backend's settled view — visible now, not
    // after a reselect.
    const kept: RemovalReport = {
      targets: [
        {
          rows: [{ scope: "assignment", id: "a1", project_id: "p1", skill_id: "s1", tool: "pi", folder_key: "pi" }],
          path: "/work/p1/.pi/skills/s1",
          status: {
            status: "failed",
            error: { code: "OTHER", message: "permission denied" },
          },
        },
      ],
      central_removed: false,
      record_deleted: false, cleared_markers: [], disabled_markers: [],
    };
    const listed = result.current.projects.map((p) =>
      p.id === "p1" ? ({ ...p, sync_status: "error" } satisfies ProjectDto) : p,
    );
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "removeProject")
        return Promise.resolve({ projects: listed, report: kept });
      if (command === "getProjectView") {
        return base(command, ...args).then((view) => {
          const settled = view as ProjectViewDto;
          return {
            ...settled,
            project: { ...settled.project, sync_status: "error" },
            assignments: settled.assignments.map((a) => ({
              ...a,
              status: "error",
              last_error: "permission denied",
            })),
          } satisfies ProjectViewDto;
        });
      }
      return base(command, ...args);
    });
    mockInvoke.mockClear();

    let report: RemovalReport | null = null;
    await act(async () => {
      report = await result.current.removeProject("p1");
    });

    expect(report).toEqual(kept);
    expect(commandOrder()).toEqual(["removeProject", "getProjectView"]);
    expect(callsTo("getProjectView")).toEqual([["p1"]]);
    expect(result.current.selectedProjectId).toBe("p1");
    expect(result.current.assignments.map((a) => a.status)).toEqual(["error"]);
    expect(
      result.current.projects.find((p) => p.id === "p1")?.sync_status,
    ).toBe("error");
  });

  it("converges on the backend's view when the removal command itself fails", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    // A thrown error is a store failure, not a per-target outcome; the
    // rows may still have settled, so the hook re-reads before rethrowing.
    const storeFailure: CommandError = {
      code: "OTHER",
      message: "database is locked",
    };
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "removeProject") return Promise.reject(storeFailure);
      return base(command, ...args);
    });
    mockInvoke.mockClear();

    await act(async () => {
      await expect(result.current.removeProject("p1")).rejects.toMatchObject({
        code: "OTHER",
      });
    });

    expect(commandOrder()).toEqual(["removeProject", "getProjectView"]);
    expect(result.current.selectedProjectId).toBe("p1");
    expect(result.current.assignments.map((a) => a.skill_id)).toEqual(["s1"]);
  });

  it("selects a project with one view read", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    mockInvoke.mockClear();

    await act(async () => {
      await result.current.selectProject("p1");
    });

    expect(commandOrder()).toEqual(["getProjectView"]);
    expect(result.current.tools.map((t) => t.tool)).toEqual(["pi"]);
  });
});

describe("useProjectState selection and matrix agree", () => {
  it("applies a late mutation result for a deselected project to its row only", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.registerProject("/work/p2", {
        add_to_gitignore: false,
        add_to_exclude: false,
      });
    });

    // p1's toggle is still in flight when the operator selects p2.
    const base = mockInvoke.getMockImplementation()!;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "toggleProjectSkillAssignment") {
        return gate.then(() => base(command, ...args));
      }
      return base(command, ...args);
    });
    let toggle!: Promise<ToggleResult | null>;
    act(() => {
      toggle = result.current.toggleAssignment("s1", "pi");
    });
    await act(async () => {
      await result.current.selectProject("p2");
    });
    await act(async () => {
      release();
      await toggle;
    });

    // The matrix is p2's; p1's new assignment shows only on p1's row.
    expect(result.current.selectedProjectId).toBe("p2");
    expect(result.current.assignments).toEqual([]);
    expect(
      result.current.projects.find((p) => p.id === "p1")?.assignment_count,
    ).toBe(1);
  });

  it("derives the matrix once per view under StrictMode's doubled updaters", async () => {
    // StrictMode invokes state updaters twice; deriving the matrix inside
    // one would double-fire. Selection and removal must settle on the
    // single view read either way.
    const rendered = renderHook(() => useProjectState(), {
      wrapper: StrictMode,
    });
    await waitFor(() => {
      expect(rendered.result.current.projectsLoading).toBe(false);
    });
    const { result } = rendered;
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    mockInvoke.mockClear();

    await act(async () => {
      await result.current.selectProject("p1");
    });

    expect(commandOrder()).toEqual(["getProjectView"]);
    expect(result.current.tools.map((t) => t.tool)).toEqual(["pi"]);
    expect(result.current.assignments.map((a) => a.skill_id)).toEqual(["s1"]);
    expect(result.current.assignmentsReconciled).toBe(true);

    await act(async () => {
      await result.current.removeProject("p1");
    });

    expect(result.current.selectedProjectId).toBeNull();
    expect(result.current.tools).toEqual([]);
    expect(result.current.assignments).toEqual([]);
  });
});

describe("useProjectState assignment reconciliation flag", () => {
  it("defaults to reconciled and carries a reconciled view through", async () => {
    const { result } = await renderReady();
    expect(result.current.assignmentsReconciled).toBe(true);

    await withSelectedProject(result);

    expect(result.current.assignmentsReconciled).toBe(true);
  });

  it("reports a skipped reconcile so the UI cannot treat it as healthy", async () => {
    stubBackend({ reconciled: false });
    const { result } = await renderReady();

    await withSelectedProject(result);

    expect(result.current.assignmentsReconciled).toBe(false);
  });
});

describe("useProjectState edit-project gitignore", () => {
  it("reads status and writes toggles through the gitignore commands", async () => {
    const { result } = await renderReady();

    let status: GitignoreStatusDto | undefined;
    await act(async () => {
      status = await result.current.getGitignoreStatus("p9");
    });
    expect(status).toEqual({ in_gitignore: true, in_exclude: false });
    expect(callsTo("getProjectGitignoreStatus")).toEqual([["p9"]]);

    await act(async () => {
      await result.current.updateGitignore("p9", {
        add_to_gitignore: false,
        add_to_exclude: true,
      });
    });
    // The DTO travels whole: `update_project_gitignore` takes the same
    // `IgnoreUpdateOptions` shape `configure_project_tools` does, so nothing
    // unpacks it into positional bools on the way to the backend.
    expect(callsTo("updateProjectGitignore")).toEqual([
      ["p9", { add_to_gitignore: false, add_to_exclude: true }],
    ]);
  });
});

describe("useProjectState project-assignment verbs (the door's entry points)", () => {
  it("loads only the project list: skill rows and tool entries come from the binder", async () => {
    await renderReady();
    expect(commandOrder()).toEqual(["listProjects"]);
  });

  it("assigns and unassigns a skill on a project that is not the selected one", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.registerProject("/work/p2", {
        add_to_gitignore: false,
        add_to_exclude: false,
      });
    });
    await act(async () => {
      await result.current.selectProject("p2");
    });
    await act(async () => {
      await result.current.configureTools(["claude_code"]);
    });
    await act(async () => {
      await result.current.selectProject("p1");
    });

    let report: ProjectSyncReport | undefined;
    await act(async () => {
      report = await result.current.assignToProject("p2", ["s1"]);
    });
    expect(callsTo("bulkAssignSkill")).toEqual([["p2", "s1"]]);
    expect(report?.items.map((item) => item.tool)).toEqual(["claude_code"]);
    // p2's row took the view; the matrix shown is still p1's.
    expect(result.current.projects.find((p) => p.id === "p2")?.assignment_count).toBe(1);
    expect(result.current.selectedProjectId).toBe("p1");
    expect(result.current.assignments).toEqual([]);

    let removal: RemovalReport | undefined;
    await act(async () => {
      removal = await result.current.unassignFromProject("p2", ["s1"]);
    });
    expect(callsTo("bulkUnassignSkill")).toEqual([["p2", "s1"]]);
    expect(removal?.targets).toHaveLength(1);
    expect(result.current.projects.find((p) => p.id === "p2")?.assignment_count).toBe(0);
  });

  it("on the selected project the matrix takes the view", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    expect(result.current.assignments.map((a) => `${a.skill_id}:${a.tool}`)).toEqual(["s1:pi"]);
  });

  it("tells the library after a mutation settles, never after a plain read (ticket 31 audit F1)", async () => {
    const onDeploymentsChanged = vi.fn(async () => {});
    const { result } = await renderReady({ onDeploymentsChanged });
    await withSelectedProject(result, ["pi"]); // registration + tool configuration converge
    onDeploymentsChanged.mockClear();
    await act(async () => {
      await result.current.selectProject("p1");
    });
    expect(onDeploymentsChanged).not.toHaveBeenCalled(); // selecting a project is a read
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    expect(onDeploymentsChanged).toHaveBeenCalled();
    onDeploymentsChanged.mockClear();
    await act(async () => {
      await result.current.toggleAssignment("s1", "pi");
    });
    expect(onDeploymentsChanged).toHaveBeenCalled();
  });

  it("tells the library after a read whose reconcile pass rewrote a status (BACKLOG #96)", async () => {
    const backend = stubBackend();
    const onDeploymentsChanged = vi.fn(async () => {});
    const { result } = await renderReady({ onDeploymentsChanged });
    await withSelectedProject(result, ["pi"]);
    onDeploymentsChanged.mockClear();

    // Selecting the project: its reconcile pass found a copy missing.
    backend.rewriteOnRead.add("p1");
    await act(async () => {
      await result.current.selectProject("p1");
    });
    expect(onDeploymentsChanged).toHaveBeenCalledTimes(1);

    // The explicit read of every project's view converges the same way.
    onDeploymentsChanged.mockClear();
    backend.rewriteOnRead.add("p1");
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    expect(onDeploymentsChanged).toHaveBeenCalledTimes(1);

    // A read that rewrote nothing stays a plain read.
    onDeploymentsChanged.mockClear();
    await act(async () => {
      await result.current.selectProject("p1");
      await result.current.loadPlacementViews();
    });
    expect(onDeploymentsChanged).not.toHaveBeenCalled();
  });

  // L5 review (Sol): one project's failed read must not hide another's rewrite.
  it("converges on a rewrite even when another project's view read fails (BACKLOG #96)", async () => {
    const backend = stubBackend();
    const onDeploymentsChanged = vi.fn(async () => {});
    const { result } = await renderReady({ onDeploymentsChanged });
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.registerProject("/work/p2", { add_to_gitignore: false, add_to_exclude: false });
    });
    const projectIds = result.current.projects.map((project) => project.id);
    expect(projectIds.length).toBeGreaterThanOrEqual(2);
    const [rewriting, failing] = projectIds as [string, string];
    const passThrough = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command: CommandName, ...args: unknown[]) =>
      command === "getProjectView" && args[0] === failing
        ? Promise.reject(new Error("project folder vanished"))
        : passThrough(command, ...args),
    );
    backend.rewriteOnRead.add(rewriting);
    onDeploymentsChanged.mockClear();
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    expect(onDeploymentsChanged).toHaveBeenCalledTimes(1);
  });

  it("assigns several skills, then asks about all their collisions once", async () => {
    const settleCollisions = vi.fn(async (report: ProjectSyncReport) => ({ report, resolved: true }));
    const { result } = await renderReady({ settleCollisions });
    await withSelectedProject(result, ["pi"]);
    mockInvoke.mockClear();
    let report: ProjectSyncReport | undefined;
    await act(async () => {
      report = await result.current.assignToProject("p1", ["s1", "s2"]);
    });
    expect(callsTo("bulkAssignSkill")).toEqual([["p1", "s1"], ["p1", "s2"]]);
    // One ask over the merged report; a retry answers no view, so one re-read.
    expect(settleCollisions).toHaveBeenCalledTimes(1);
    expect(settleCollisions.mock.calls[0]![0].items.map((item) => item.skill_id)).toEqual(["s1", "s2"]);
    expect(report?.items).toHaveLength(2);
    expect(callsTo("getProjectView")).toEqual([["p1"]]);
  });

  it("a project skipped whole (folder missing) answers per skill and is reported once", async () => {
    const settleCollisions = vi.fn(async (report: ProjectSyncReport) => ({ report, resolved: false }));
    const { result } = await renderReady({ settleCollisions });
    await withSelectedProject(result, ["pi"]);
    const base = mockInvoke.getMockImplementation()!;
    const skip = { project_id: "p1", reason: { reason: "folder_missing" as const } };
    mockInvoke.mockImplementation((command, ...args) =>
      command === "bulkAssignSkill"
        ? base(command, ...args).then((answer) => ({
            ...(answer as object),
            report: { items: [], skipped_projects: [skip] },
          }))
        : base(command, ...args),
    );
    mockInvoke.mockClear();
    let report: ProjectSyncReport | undefined;
    await act(async () => {
      report = await result.current.assignToProject("p1", ["s1", "s2", "s3"]);
    });
    expect(callsTo("bulkAssignSkill")).toHaveLength(3);
    expect(settleCollisions.mock.calls[0]![0]).toEqual({ items: [], skipped_projects: [skip] });
    expect(report).toEqual({ items: [], skipped_projects: [skip] });
    // Nothing was retried: the applied views stand, no follow-up read.
    expect(callsTo("getProjectView")).toEqual([]);
  });

  it("a thrown verb converges on the backend's view of that project before rethrowing", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    const base = mockInvoke.getMockImplementation()!;
    const failure: CommandError = { code: "OTHER", message: "store failed" };
    mockInvoke.mockImplementation((command, ...args) =>
      command === "bulkAssignSkill" ? Promise.reject(failure) : base(command, ...args),
    );
    mockInvoke.mockClear();
    await expect(
      act(async () => {
        await result.current.assignToProject("p1", ["s1"]);
      }),
    ).rejects.toEqual(failure);
    expect(callsTo("getProjectView")).toEqual([["p1"]]);
  });
});

describe("useProjectState holds where one skill is placed", () => {
  it("reads every project's view once — applying no matrix — as its Tools and that skill's rows", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi", "cursor"]);
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
      await result.current.assignToProject("p1", ["s2"]);
    });
    mockInvoke.mockClear();

    await act(async () => {
      await result.current.loadPlacementViews();
    });

    expect(commandOrder()).toEqual(["getProjectView"]);
    const placement = result.current.placementOf("s1");
    expect(placement.failed).toBe(false);
    expect(placement.rows?.map((row) => row.project.id)).toEqual(["p1"]);
    expect(placement.rows?.[0].tools.map((tool) => tool.tool)).toEqual(["pi", "cursor"]);
    expect(placement.rows?.[0].assignments.map((row) => [row.skill_id, row.tool])).toEqual([
      ["s1", "pi"],
      ["s1", "cursor"],
    ]);
    // The matrix shown is untouched: it still has both skills.
    expect(result.current.assignments).toHaveLength(4);
  });

  it("is not read until asked, and says so", async () => {
    const { result } = await renderReady();
    expect(result.current.placementOf("s1")).toEqual({ rows: null, failed: false });
  });

  it("a successful assign and unassign update the placement from the returned views, with no view read (I5)", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    // A second project that is not the selected one, with its own Tools.
    await act(async () => {
      await result.current.registerProject("/work/p2", { add_to_gitignore: false, add_to_exclude: false });
    });
    await act(async () => {
      await result.current.selectProject("p2");
    });
    await act(async () => {
      await result.current.configureTools(["claude_code", "cursor"]);
    });
    await act(async () => {
      await result.current.selectProject("p1");
    });
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    expect(result.current.placementOf("s1").rows?.flatMap((row) => row.assignments)).toEqual([]);
    mockInvoke.mockClear();

    await act(async () => {
      await result.current.assignToProject("p2", ["s1"]);
    });
    expect(callsTo("getProjectView")).toEqual([]);
    const assigned = result.current.placementOf("s1").rows?.find((row) => row.project.id === "p2");
    expect(assigned?.assignments.map((row) => row.tool)).toEqual(["claude_code", "cursor"]);
    expect(assigned?.project.assignment_count).toBe(2);

    await act(async () => {
      await result.current.unassignFromProject("p2", ["s1"]);
    });
    expect(callsTo("getProjectView")).toEqual([]);
    expect(result.current.placementOf("s1").rows?.find((row) => row.project.id === "p2")?.assignments).toEqual([]);
  });

  it("a view a mutation applied while a read was in flight outranks what the read brings back", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    const base = mockInvoke.getMockImplementation()!;
    let release: () => void = () => {};
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    // The read answers the view as it was before the assignment.
    const before = (await base("getProjectView", "p1")) as ProjectViewDto;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "getProjectView" ? held.then(() => before) : base(command, ...args),
    );
    let reading: Promise<void> = Promise.resolve();
    act(() => {
      reading = result.current.loadPlacementViews();
    });
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    await act(async () => {
      release();
      await reading;
    });
    expect(result.current.placementOf("s1").rows?.[0].assignments.map((row) => row.tool)).toEqual(["pi"]);
  });

  it("a collision retry and a thrown verb still re-read the project's view", async () => {
    const settleCollisions = vi.fn(async (report: ProjectSyncReport) => ({ report, resolved: true }));
    const { result } = await renderReady({ settleCollisions });
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    mockInvoke.mockClear();
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    expect(callsTo("getProjectView")).toEqual([["p1"]]);
    expect(result.current.placementOf("s1").rows?.[0].assignments.map((row) => row.tool)).toEqual(["pi"]);
  });

  it("a failed read says so instead of showing nothing", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "getProjectView" ? Promise.reject({ code: "OTHER", message: "db" }) : base(command, ...args),
    );
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    expect(result.current.placementOf("s1")).toEqual({ rows: null, failed: true });
  });

  it("a failed re-read keeps the last-good placement under a failed flag, an applied view still lands, and a later read recovers", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    expect(result.current.placementOf("s1").rows?.[0].assignments.map((row) => row.tool)).toEqual(["pi"]);

    // Good load \u2192 failed refresh: the confirmed rows stay, flagged.
    const base = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command, ...args) =>
      command === "getProjectView" ? Promise.reject({ code: "OTHER", message: "db" }) : base(command, ...args),
    );
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    const afterFailure = result.current.placementOf("s1");
    expect(afterFailure.failed).toBe(true);
    expect(afterFailure.rows?.[0].assignments.map((row) => row.tool)).toEqual(["pi"]);

    // A mutation's returned view applies while the read stays failed.
    await act(async () => {
      await result.current.unassignFromProject("p1", ["s1"]);
    });
    const afterMutation = result.current.placementOf("s1");
    expect(afterMutation.failed).toBe(true);
    expect(afterMutation.rows?.[0].assignments).toEqual([]);

    // Recovery: the next successful read clears the flag.
    mockInvoke.mockImplementation(base);
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    const recovered = result.current.placementOf("s1");
    expect(recovered.failed).toBe(false);
    expect(recovered.rows?.[0].assignments).toEqual([]);
  });

  it("a view applied while a read is failing is kept when the failure lands", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["pi"]);
    await act(async () => {
      await result.current.loadPlacementViews();
    });
    const base = mockInvoke.getMockImplementation()!;
    let fail: () => void = () => {};
    const held = new Promise<never>((_, reject) => {
      fail = () => reject({ code: "OTHER", message: "db" });
    });
    mockInvoke.mockImplementation((command, ...args) => (command === "getProjectView" ? held : base(command, ...args)));
    let reading: Promise<void> = Promise.resolve();
    act(() => {
      reading = result.current.loadPlacementViews();
    });
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    await act(async () => {
      fail();
      await reading;
    });
    const placement = result.current.placementOf("s1");
    expect(placement.failed).toBe(true);
    expect(placement.rows?.[0].assignments.map((row) => row.tool)).toEqual(["pi"]);
  });
});

// S2 (round-3 review): a mutation of another world — Move Library folder —
// re-points this world's Deployments and settles a failed re-link `error`
// in the database, answering no project view. The world re-reads what it
// shows so the matrix and the placements never keep a stale "Deployed".
describe("useProjectState reloadViews (another world moved Deployments)", () => {
  /** From now on, every read answers its rows settled `error`, as a failed re-link leaves them. */
  function settleEveryRowError() {
    const passThrough = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command: CommandName, ...args: unknown[]) =>
      command === "getProjectView"
        ? (passThrough(command, ...args) as Promise<ProjectViewDto>).then((view) => ({
            ...view,
            assignments: view.assignments.map((row) => ({ ...row, status: "error" as const })),
          }))
        : passThrough(command, ...args),
    );
  }

  it("re-reads the selected project's matrix and the placement views already read", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["claude_code"]);
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
      await result.current.loadPlacementViews();
    });
    expect(result.current.assignments.map((row) => row.status)).toEqual(["synced"]);
    settleEveryRowError();

    await act(async () => {
      await result.current.reloadViews();
    });

    expect(result.current.assignments.map((row) => row.status)).toEqual(["error"]);
    expect(result.current.placementViews.views.p1?.assignments.map((row) => row.status)).toEqual(["error"]);
  });

  // Round-4 re-check #2: the move's action holds the `reloadViews` it was handed when Browse ran; the operator may
  // select another project before it settles. The re-read follows the selection at settlement.
  it("re-reads the project selected when it runs, not when it was handed out", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["claude_code"]);
    await act(async () => {
      await result.current.registerProject("/work/p2", {
        add_to_gitignore: false,
        add_to_exclude: false,
      });
    });
    const handedOut = result.current.reloadViews;
    await act(async () => {
      await result.current.selectProject("p2");
    });
    mockInvoke.mockClear();

    await act(async () => {
      await handedOut();
    });

    expect(callsTo("getProjectView")).toEqual([["p2"]]);
  });

  it("re-reads every project's row, the selected one's or not", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["claude_code"]);
    const passThrough = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation((command: CommandName, ...args: unknown[]) =>
      command === "listProjects"
        ? (passThrough(command) as Promise<ProjectDto[]>).then((projects) =>
            projects.map((project) => ({ ...project, tool_count: 7 })),
          )
        : passThrough(command, ...args),
    );

    await act(async () => {
      await result.current.reloadViews();
    });

    expect(result.current.projects.map((project) => project.tool_count)).toEqual([7]);
  });

  it("reads no placement views a surface never asked for", async () => {
    const { result } = await renderReady();
    await withSelectedProject(result, ["claude_code"]);
    await act(async () => {
      await result.current.assignToProject("p1", ["s1"]);
    });
    mockInvoke.mockClear();

    await act(async () => {
      await result.current.reloadViews();
    });

    expect(callsTo("getProjectView")).toEqual([["p1"]]);
  });
});
