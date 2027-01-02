// Tests at the redeploy seam (round 20 #108): the launch check offers the
// move once (and not again for work the operator declined), accepting runs it
// under the lifecycle with progress, the one overwrite ask carries the
// folders in a move's way and the edited copies and its answers go back in a
// second run, and the "Move N Deployments" line is the preview's count. The
// backend is mocked at the invokeTauri module seam.

import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  RedeployPreview,
  RedeployProgress,
  RedeployReport,
  RedeployResultDto,
} from "../components/skills/types";
import type { OverwriteRow } from "../lib/overwriteAsk";
import { redeployOfferDeclinedPreference } from "../lib/preferences";
import { useStatusReporter } from "./useStatusReporter";
import type { AskAnswer, RowChoices, SurfaceState } from "./useSurfaceState";

vi.mock("sonner", () => ({
  toast: Object.assign(vi.fn(), {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    info: vi.fn(),
    dismiss: vi.fn(),
  }),
}));

vi.mock("../lib/tauri", () => ({
  isTauri: true,
  invokeTauri: vi.fn(),
}));

vi.mock("../lib/platform", () => ({
  createProgressChannel: async (onMessage: (message: unknown) => void) => ({ onmessage: onMessage }),
}));

import { invokeTauri, type CommandName } from "../lib/tauri";
import { useRedeploy } from "./useRedeploy";

const mockInvoke = vi.mocked(
  invokeTauri as unknown as (command: CommandName, ...args: unknown[]) => Promise<unknown>,
);

const t = (key: string, opts?: Record<string, unknown>) => (opts && "count" in opts ? `${key} ${opts.count}` : key);

const PREVIEW: RedeployPreview = {
  global: { moves: 2, records: 0, blocked: 0 },
  projects: { moves: 1, records: 0, blocked: 0 },
  harness_entries: 0,
  journal: 0,
  harnesses: ["codex", "kilo_code"],
  record_harnesses: [],
  fingerprint: "work-shown",
};
const MOVE_THREE = "redeploy.line.moves 3";
const NONE: RedeployPreview = {
  global: { moves: 0, records: 0, blocked: 0 },
  projects: { moves: 0, records: 0, blocked: 0 },
  harness_entries: 0,
  journal: 0,
  harnesses: [],
  record_harnesses: [],
  fingerprint: "",
};

const EMPTY_REPORT: RedeployReport = {
  moves: [],
  journal: [],
  left_behind: [],
  edited_copies: [],
  lost_disables: [],
  refused_answers: [],
  skipped_projects: [],
  rekeyed: [],
};

const move = (skill: string, status: RedeployReport["moves"][number]["status"]) => ({
  project_id: null,
  skill_id: skill,
  skill_name: skill,
  folder_key: "agents_skills",
  path: `/home/op/.agents/skills/${skill}`,
  cause: "correction" as const,
  rows: [{ id: `row-${skill}`, tool: "codex", from: `/home/op/.codex/skills/${skill}`, entry_id: null }],
  status,
  identity: status.status === "failed" ? `token-${skill}` : null,
  overwritten: false,
});

/** A first run that meets a folder in alpha's way and beta's edited copy. */
const ASKING: RedeployResultDto = {
  report: {
    ...EMPTY_REPORT,
    moves: [
      move("alpha", {
        status: "failed",
        error: { code: "TARGET_EXISTS", path: "/home/op/.agents/skills/alpha", modifiedAt: 1, sameContent: false, owner: { kind: "foreign" as const } },
      }),
      move("beta", { status: "left_old", edited: true }),
    ],
    edited_copies: [
      {
        entry_id: "entry-beta",
        project_id: null,
        skill_id: "beta",
        skill_name: "beta",
        tool: "codex",
        path: "/home/op/.codex/skills/beta",
        modified_at: 2,
        readers: ["codex", "cursor"],
        duplicate_readers: ["codex"],
        ahead: false,
        identity: null,
      },
    ],
  },
  skills: [],
  preview: { ...NONE, global: { moves: 1, records: 0, blocked: 0 }, journal: 1 },
};

const ANSWERED: RedeployResultDto = {
  report: {
    ...EMPTY_REPORT,
    moves: [move("alpha", { status: "moved" })],
    journal: [
      {
        entry_id: "entry-beta",
        project_id: null,
        skill_id: "beta",
        skill_name: "beta",
        tool: "codex",
        path: "/home/op/.codex/skills/beta",
        status: "finished",
        error: null,
      },
    ],
  },
  skills: [],
  preview: NONE,
};

type Backend = {
  check: { finished: RedeployReport | null; preview: RedeployPreview };
  runs: RedeployResultDto[];
};

function stubBackend(backend: Backend) {
  let progress: ((tick: RedeployProgress) => void) | null = null;
  mockInvoke.mockImplementation((command, ...args) => {
    if (command === "getRedeployLaunchCheck") return Promise.resolve(backend.check);
    if (command === "redeployDeployments") {
      const [, channel] = args as [unknown, { onmessage: (tick: RedeployProgress) => void }];
      progress = channel.onmessage;
      progress({ done: 0, total: 2, name: "alpha" });
      const next = backend.runs.shift();
      return next ? Promise.resolve(next) : Promise.reject(new Error("no run left"));
    }
    return Promise.resolve(undefined);
  });
}

function render(answer: (rows: OverwriteRow[]) => AskAnswer | RowChoices = () => "dismissed") {
  const offerDialog = vi.fn();
  const dismissDialog = vi.fn();
  const pushDialog = vi.fn();
  const ask = vi.fn(async (request: { kind: "overwrite"; rows: OverwriteRow[] }) => answer(request.rows));
  const replaceCatalog = vi.fn();
  const loadManagedSkills = vi.fn(async () => {});
  const reloadProjectViews = vi.fn(async () => {});
  const rendered = renderHook(() => {
    const reporter = useStatusReporter(t);
    const redeploy = useRedeploy({
      t,
      reporter,
      surface: {
        ask: ask as unknown as SurfaceState["ask"],
        offerDialog,
        pushDialog,
        dismissDialog,
      },
      library: { replaceCatalog, loadManagedSkills },
      toolLabelById: { codex: "Codex", agents_skills: ".agents/skills" },
      projectLabelById: {},
      reloadProjectViews,
    });
    return { reporter, redeploy };
  });
  return { ...rendered, offerDialog, pushDialog, dismissDialog, ask, replaceCatalog, loadManagedSkills, reloadProjectViews };
}

const calls = (command: string) => mockInvoke.mock.calls.filter(([name]) => name === command);

// jsdom here provides no localStorage: the declined offer's memory is
// stubbed in memory (as `persistedPreference.test.ts` does).
function installMemoryStorage() {
  const memory = new Map<string, string>();
  Object.defineProperty(window, "localStorage", {
    configurable: true,
    value: {
      getItem: (key: string) => memory.get(key) ?? null,
      setItem: (key: string, value: string) => void memory.set(key, value),
      removeItem: (key: string) => void memory.delete(key),
      clear: () => memory.clear(),
    },
  });
}

beforeEach(() => {
  mockInvoke.mockReset();
  installMemoryStorage();
});

describe("useRedeploy launch check", () => {
  it("offers the move once when the preview has work, and the line counts it", async () => {
    stubBackend({ check: { finished: null, preview: PREVIEW }, runs: [] });
    const { result, offerDialog } = render();

    await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));
    expect(offerDialog).toHaveBeenCalledTimes(1);
    expect(offerDialog).toHaveBeenCalledWith({ kind: "redeployOffer", preview: PREVIEW });
    expect(calls("redeployDeployments")).toHaveLength(0);
  });

  it("offers nothing when nothing is pending", async () => {
    stubBackend({ check: { finished: null, preview: NONE }, runs: [] });
    const { result, offerDialog } = render();

    await waitFor(() => expect(calls("getRedeployLaunchCheck")).toHaveLength(1));
    await waitFor(() => expect(result.current.redeploy.preview).toEqual(NONE));
    expect(offerDialog).not.toHaveBeenCalled();
    expect(result.current.redeploy.line).toBeNull();
  });

  it("does not offer again work the operator declined, but keeps the line", async () => {
    redeployOfferDeclinedPreference.write("work-shown");
    stubBackend({ check: { finished: null, preview: PREVIEW }, runs: [] });
    const { result, offerDialog } = render();

    await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));
    expect(offerDialog).not.toHaveBeenCalled();
  });

  // As many Deployments of the same harnesses are not the same ones: every count is alike.
  it.each([
    ["by its fingerprint", "work-declined-before"],
    ["by its counts, as 1.3.6 remembered one", JSON.stringify([2, 0, 1, 0, 0, 0, ["codex", "kilo_code"], []])],
  ])("offers other work although an earlier offer was declined: %s", async (_how, declined) => {
    redeployOfferDeclinedPreference.write(declined);
    stubBackend({ check: { finished: null, preview: PREVIEW }, runs: [] });
    const { offerDialog } = render();

    await waitFor(() => expect(offerDialog).toHaveBeenCalledTimes(1));
  });

  it("offers nothing for a Deployment held by a Disable that did not finish, and the line offers no run", async () => {
    const held = { ...NONE, projects: { moves: 0, records: 0, blocked: 1 } };
    stubBackend({ check: { finished: null, preview: held }, runs: [] });
    const { result, offerDialog } = render();

    await waitFor(() => expect(result.current.redeploy.line?.line).toBe("redeploy.line.blocked 1"));
    expect(result.current.redeploy.line?.action).toBeNull();
    expect(offerDialog).not.toHaveBeenCalled();
  });

  it("re-reads what is left when the Harnesses pane opens, after a running action, and offers nothing", async () => {
    const backend = { check: { finished: null, preview: NONE } as Backend["check"], runs: [] };
    stubBackend(backend);
    const { result, offerDialog } = render();
    await waitFor(() => expect(result.current.redeploy.preview).toEqual(NONE));
    // A project folder came back since launch.
    backend.check = { finished: null, preview: PREVIEW };
    let finish: () => void = () => {};
    let running: Promise<unknown> = Promise.resolve();
    act(() => {
      running = result.current.reporter.runAction({ label: "deploy" }, () => new Promise<void>((done) => (finish = done)));
    });
    let refreshed: Promise<void> = Promise.resolve();
    act(() => {
      refreshed = result.current.redeploy.refresh();
    });
    await Promise.resolve();
    expect(calls("getRedeployLaunchCheck")).toHaveLength(1);

    await act(async () => {
      finish();
      await running;
      await refreshed;
    });

    expect(result.current.redeploy.line?.line).toBe(MOVE_THREE);
    expect(offerDialog).not.toHaveBeenCalled();
  });

  it("records the journal the launch check finished as a background run", async () => {
    const finished: RedeployReport = {
      ...EMPTY_REPORT,
      journal: [{ entry_id: "e1", project_id: null, skill_id: "a", skill_name: "a", tool: "codex", path: "/x/a", status: "finished", error: null }],
    };
    stubBackend({ check: { finished, preview: NONE }, runs: [] });
    const { result } = render();

    await waitFor(() =>
      expect(result.current.reporter.notifications.some((n) => n.runLabel === "redeploy.resumedLabel")).toBe(true),
    );
  });

  it("declining remembers the declined work and closes the offer", async () => {
    stubBackend({ check: { finished: null, preview: PREVIEW }, runs: [] });
    const { result, dismissDialog } = render();
    await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));

    // The offer on screen, not what was read since.
    act(() => result.current.redeploy.declineOffer({ ...PREVIEW, fingerprint: "offered" }));

    expect(dismissDialog).toHaveBeenCalledWith("redeployOffer");
    expect(redeployOfferDeclinedPreference.read()).toBe("offered");
    expect(calls("redeployDeployments")).toHaveLength(0);
    expect(result.current.redeploy.line?.line).toBe(MOVE_THREE);
  });
});

describe("useRedeploy run", () => {
  it("accepting runs the move under the lifecycle, asks once, retries with the answers", async () => {
    stubBackend({ check: { finished: null, preview: PREVIEW }, runs: [ASKING, ANSWERED] });
    const { result, ask, dismissDialog, replaceCatalog, reloadProjectViews } = render((rows) => {
      // Overwrite alpha's folder; delete beta's edited copy.
      expect(rows.map((row) => [row.skillId, row.question])).toEqual([
        ["alpha", "occupied"],
        ["beta", "editedCopy"],
      ]);
      return { choices: ["overwrite", "overwrite"] };
    });
    await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));

    await act(async () => {
      await result.current.redeploy.acceptOffer(PREVIEW);
    });

    expect(dismissDialog).toHaveBeenCalledWith("redeployOffer");
    expect(ask).toHaveBeenCalledTimes(1);
    const runs = calls("redeployDeployments");
    expect(runs).toHaveLength(2);
    expect(runs[0][1]).toEqual({ request: "offered", fingerprint: "work-shown" });
    expect(runs[1][1]).toEqual({ request: "answered", answers: [
      {
        question: "occupied",
        project_id: null,
        skill_id: "alpha",
        folder_key: "agents_skills",
        row_ids: ["row-alpha"],
        path: "/home/op/.agents/skills/alpha",
        identity: "token-alpha",
        decision: "overwrite",
      },
      { question: "edited_copy", project_id: null, entry_id: "entry-beta", path: "/home/op/.codex/skills/beta", identity: null, decision: "delete" },
    ] });
    expect(replaceCatalog).toHaveBeenCalledWith(ANSWERED.skills);
    // The project world answers for its own views: once, after the retry.
    expect(reloadProjectViews).toHaveBeenCalledTimes(1);
    expect(result.current.redeploy.line).toBeNull();
    expect(result.current.reporter.pending).toBeNull();
    // One run recorded, from the merged report.
    const run = result.current.reporter.notifications.filter((n) => n.runLabel === "redeploy.label");
    expect(run.length).toBeGreaterThan(0);
  });

  it("a dismissed ask sends nothing; what it asked stays pending", async () => {
    stubBackend({ check: { finished: null, preview: NONE }, runs: [ASKING] });
    const { result, ask } = render(() => "dismissed");
    await waitFor(() => expect(result.current.redeploy.preview).toEqual(NONE));

    await act(async () => {
      await result.current.redeploy.run();
    });

    expect(ask).toHaveBeenCalledTimes(1);
    expect(calls("redeployDeployments")).toHaveLength(1);
    expect(result.current.redeploy.line?.line).toBe("redeploy.line.moves 1 \u00b7 redeploy.line.journal 1");
  });

  it("runs as the one pending mutation with the redeploy's label and no Cancel", async () => {
    let release: (value: RedeployResultDto) => void = () => {};
    mockInvoke.mockImplementation((command, ...args) => {
      if (command === "getRedeployLaunchCheck") return Promise.resolve({ finished: null, preview: PREVIEW });
      if (command === "redeployDeployments") {
        const [, channel] = args as [unknown, { onmessage: (tick: RedeployProgress) => void }];
        channel.onmessage({ done: 1, total: 3, name: "beta" });
        return new Promise((resolve) => (release = resolve));
      }
      return Promise.resolve(undefined);
    });
    const { result } = render();
    await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));

    let done: Promise<void> = Promise.resolve();
    act(() => {
      done = result.current.redeploy.run();
    });
    await waitFor(() => expect(calls("redeployDeployments")).toHaveLength(1));

    expect(result.current.reporter.pending).toMatchObject({
      label: "redeploy.label",
      activity: "redeploy.activity",
      cancellable: false,
    });
    expect(result.current.reporter.pending?.progress).toEqual({ done: 1, total: 3 });
    expect(result.current.reporter.actionMessage).toBe("redeploy.step");

    await act(async () => {
      release({ report: EMPTY_REPORT, skills: [], preview: NONE });
      await done;
    });
    expect(result.current.reporter.pending).toBeNull();
  });

  it.each(["the offer", "the line"] as const)(
    "a run of %s that the work changed under does nothing: what there is now is offered, and not run",
    async (from) => {
      const NOW: RedeployPreview = { ...PREVIEW, journal: 2, fingerprint: "work-now" };
      let changed = false;
      mockInvoke.mockImplementation((command) => {
        if (command === "getRedeployLaunchCheck")
          return Promise.resolve({ finished: null, preview: changed ? NOW : PREVIEW });
        if (command === "redeployDeployments") {
          changed = true;
          return Promise.reject({ code: "REDEPLOY_PREVIEW_CHANGED" });
        }
        return Promise.resolve(undefined);
      });
      const { result, pushDialog, ask, replaceCatalog } = render();
      await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));

      await act(async () => {
        await (from === "the offer" ? result.current.redeploy.acceptOffer(PREVIEW) : result.current.redeploy.run());
      });

      expect(calls("redeployDeployments").map(([, request]) => request)).toEqual([
        { request: "offered", fingerprint: "work-shown" },
      ]);
      expect(pushDialog.mock.calls).toEqual([[{ kind: "redeployOffer", preview: NOW }]]);
      expect(result.current.redeploy.preview).toEqual(NOW);
      expect(result.current.reporter.notifications.map((entry) => entry.title)).toContain("errors.redeployPreviewChanged");
      expect(result.current.reporter.pending).toBeNull();
      expect(ask).not.toHaveBeenCalled();
      expect(replaceCatalog).not.toHaveBeenCalled();
    },
  );

  it("an offer accepted after the preview was read again runs the work it showed", async () => {
    const backend = { check: { finished: null, preview: PREVIEW } as Backend["check"], runs: [] };
    stubBackend(backend);
    const { result } = render();
    await waitFor(() => expect(result.current.redeploy.preview).toEqual(PREVIEW));
    backend.check = { finished: null, preview: { ...PREVIEW, fingerprint: "work-now" } };
    await act(async () => {
      await result.current.redeploy.refresh();
    });
    expect(result.current.redeploy.preview?.fingerprint).toBe("work-now");
    await act(async () => {
      await result.current.redeploy.acceptOffer(PREVIEW);
    });
    expect(calls("redeployDeployments")[0][1]).toEqual({ request: "offered", fingerprint: "work-shown" });
  });

  it("a run that throws re-reads the catalog, the project views and the preview", async () => {
    stubBackend({ check: { finished: null, preview: PREVIEW }, runs: [] });
    const { result, loadManagedSkills, reloadProjectViews } = render();
    await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));

    await act(async () => {
      await result.current.redeploy.run();
    });

    expect(loadManagedSkills).toHaveBeenCalled();
    expect(reloadProjectViews).toHaveBeenCalledTimes(1);
    expect(calls("getRedeployLaunchCheck").length).toBeGreaterThanOrEqual(2);
  });
});

describe("useRedeploy offer while the startup scan runs", () => {
  it("Move now waits for the running read instead of being refused", async () => {
    stubBackend({ check: { finished: null, preview: PREVIEW }, runs: [{ report: EMPTY_REPORT, skills: [], preview: NONE }] });
    const { result } = render();
    await waitFor(() => expect(result.current.redeploy.line?.line).toBe(MOVE_THREE));
    let finishRead: () => void = () => {};
    let read: Promise<unknown> = Promise.resolve();
    act(() => {
      read = result.current.reporter.runAction({ read: true, label: "scan" }, () => new Promise<void>((r) => (finishRead = r)));
    });
    let accepted: Promise<void> = Promise.resolve();
    act(() => {
      accepted = result.current.redeploy.acceptOffer(PREVIEW);
    });
    await Promise.resolve();
    expect(calls("redeployDeployments")).toHaveLength(0);

    await act(async () => {
      finishRead();
      await read;
      await accepted;
    });
    expect(calls("redeployDeployments")).toHaveLength(1);
    expect(result.current.redeploy.line).toBeNull();
  });
});
