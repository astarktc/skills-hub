// Settings → Harnesses' saves, composed as App composes them: the folder settings over
// the real reporter, surface, Tool catalog and sync world. The backend behind the
// invokeTauri seam is the fixture's (its folder settings are checked against Rust's
// answers in `fixtures/backend.test.ts`), so what a save leaves behind is read back,
// never restated by a stub.

import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("sonner", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn(), warning: vi.fn(), dismiss: vi.fn() },
}));
vi.mock("../lib/tauri", () => ({ isTauri: true, invokeTauri: vi.fn() }));

import { toast } from "sonner";
import { createFixtureBackend } from "../fixtures/backend";
import type { FixtureState } from "../fixtures/model";
import { buildScenario } from "../fixtures/scenarios";
import { invokeTauri, type CommandName } from "../lib/tauri";
import { useFolderSettings } from "./useFolderSettings";
import { useStatusReporter } from "./useStatusReporter";
import { useSurfaceState } from "./useSurfaceState";
import { useSyncOrchestration } from "./useSyncOrchestration";
import { useToolCatalog } from "./useToolCatalog";

const mockInvoke = vi.mocked(
  invokeTauri as unknown as (command: CommandName, ...args: unknown[]) => Promise<unknown>,
);
const t = (key: string, opts?: Record<string, unknown>) =>
  opts && "defaultValue" in opts ? String(opts.defaultValue) : key;

/** Commands that only read. Anything else an operator's gesture sends is a write. */
const READS: readonly CommandName[] = ["getSettings", "getToolStatus", "getGlobalFolders"];
const writes = () => mockInvoke.mock.calls.filter(([command]) => !READS.includes(command));

type Intercept = (command: CommandName, pass: () => Promise<unknown>) => Promise<unknown>;

/** The worlds over the operator's machine (`harnesses`), with the Harnesses pane open. */
async function openPane(change: (state: FixtureState) => void = () => {}) {
  const state = buildScenario("harnesses");
  change(state);
  const backend = createFixtureBackend(state, { latencyScale: 0 });
  const seam: { intercept: Intercept } = { intercept: (_command, pass) => pass() };
  mockInvoke.mockImplementation((command, ...args) =>
    seam.intercept(command, () => backend.invoke(command, ...(args as never)) as Promise<unknown>),
  );
  const view = renderHook(() => {
    const surface = useSurfaceState();
    const reporter = useStatusReporter(t, surface);
    const catalog = useToolCatalog({ t });
    const sync = useSyncOrchestration({ t, reporter, surface, catalog });
    const folders = useFolderSettings({ t, reporter, surface, catalog, sync });
    return { surface, reporter, catalog, sync, folders };
  });
  await waitFor(() => expect(view.result.current.catalog.toolStatus).not.toBeNull());
  await act(() => view.result.current.folders.load());
  const now = () => view.result.current;
  return {
    state,
    seam,
    now,
    on: () => now().folders.cards?.filter((card) => card.on).map((card) => card.key),
    ask: () => now().surface.pendingAsk("ownFolders"),
  };
}

const SHARED = ["agents_skills", "claude_code"];

beforeEach(() => vi.clearAllMocks());
afterEach(cleanup);

describe("useFolderSettings: a folder's switch", () => {
  it("saves the folders that are on and deploys nothing", async () => {
    const pane = await openPane();
    expect(pane.on()).toEqual(SHARED);
    const library = structuredClone({ skills: pane.state.skills, projects: pane.state.projects });
    const revision = pane.now().sync.scanScopeRevision;

    await act(() => pane.now().folders.setFolder("antigravity", true));

    expect(writes()).toEqual([["saveFolderSelection", [...SHARED, "antigravity"]]]);
    expect({ skills: pane.state.skills, projects: pane.state.projects }).toEqual(library);
    expect(pane.now().surface.stack).toEqual([]);
    // Every reader of the selection follows: the cards, the deploy targets, Import's scan.
    expect(pane.on()).toEqual([...SHARED, "antigravity"]);
    expect(pane.now().sync.effectiveSyncTargetIds).toContain("antigravity");
    expect(pane.now().sync.syncTargets.antigravity).toBe(true);
    expect(pane.now().sync.scanScopeRevision).toBe(revision + 1);
  });

  it("changes that folder alone: one that came on since the pane opened stays on", async () => {
    const pane = await openPane((state) => {
      state.settings.global_selected_tools = null;
      state.installedTools = ["claude_code", "pi"];
    });
    expect(pane.on()).toEqual(SHARED);
    pane.state.installedTools.push("antigravity");

    await act(() => pane.now().folders.setFolder("claude_code", false));

    expect(pane.on()).toEqual(["agents_skills", "antigravity"]);
  });

  it("is refused while a save runs, which shows where it is going", async () => {
    const pane = await openPane();
    let release = () => {};
    pane.seam.intercept = async (command, pass) => {
      if (command === "saveFolderSelection") await new Promise<void>((resolve) => (release = resolve));
      return pass();
    };
    let first: Promise<void> = Promise.resolve();
    await act(async () => {
      first = pane.now().folders.setFolder("antigravity", true);
    });
    expect(pane.on()).toContain("antigravity");
    await act(() => pane.now().folders.setFolder("claude_code", false));
    expect(vi.mocked(toast.info)).toHaveBeenCalledTimes(1);
    await act(async () => {
      release();
      await first;
    });
    expect(writes()).toHaveLength(1);
    expect(pane.on()).toEqual([...SHARED, "antigravity"]);
  });

  it("a save that fails says why once and shows what is saved", async () => {
    const pane = await openPane();
    pane.seam.intercept = (command, pass) =>
      command === "saveFolderSelection" ? Promise.reject({ code: "OTHER", message: "disk full" }) : pass();
    const revision = pane.now().sync.scanScopeRevision;
    await act(() => pane.now().folders.setFolder("claude_code", false));
    expect(pane.on()).toEqual(SHARED);
    expect(vi.mocked(toast.error)).toHaveBeenCalledTimes(1);
    expect(pane.now().sync.scanScopeRevision).toBe(revision);
  });

  it("a save whose re-read fails is kept: no card is shown until they can be read again", async () => {
    const pane = await openPane();
    let broken = false;
    pane.seam.intercept = (command, pass) => {
      if (broken && command === "getGlobalFolders") return Promise.reject({ code: "OTHER", message: "busy" });
      if (command === "saveFolderSelection") broken = true;
      return pass();
    };
    await act(() => pane.now().folders.setFolder("claude_code", false));
    expect(pane.now().folders.cards).toBeNull();
    expect(pane.now().folders.error).toEqual({ code: "OTHER", message: "busy" });
    expect(pane.now().sync.effectiveSyncTargetIds).not.toContain("claude_code");

    broken = false;
    await act(() => pane.now().folders.load());
    expect(pane.on()).toEqual(["agents_skills"]);
    expect(pane.now().folders.error).toBeNull();
  });
});

describe("useFolderSettings: a selection that cannot be read", () => {
  const corrupt = (state: FixtureState) => {
    state.settings.global_selected_tools = null;
    state.settings.global_selected_tools_corrupt = true;
  };

  it("is repaired by one save of every folder picked, never by one switch", async () => {
    const pane = await openPane(corrupt);
    expect(pane.on()).toEqual([]);
    expect(pane.now().folders.repair).toMatchObject({ count: 0 });

    await act(() => pane.now().folders.setFolder("claude_code", true));
    await act(() => pane.now().folders.setFolder("antigravity", true));
    await act(() => pane.now().folders.setFolder("antigravity", false));
    await act(() => pane.now().folders.setFolder("agents_skills", true));
    expect(writes()).toEqual([]);
    expect(pane.on()).toEqual(SHARED);

    await act(() => pane.now().folders.repair!.save());
    expect(writes()).toEqual([["saveFolderSelection", SHARED]]);
    expect(pane.now().folders.repair).toBeNull();
    expect(pane.on()).toEqual(SHARED);
  });

  it("stays unread through the other saves", async () => {
    const pane = await openPane(corrupt);
    await act(() => pane.now().folders.setScanSelectedOnly(false));
    await act(() => pane.now().folders.setBothFolders("claude"));
    await act(() => pane.now().folders.setPreferShared(false));
    expect(pane.now().folders).toMatchObject({ scanSelectedOnly: false, bothFolders: "claude", preferShared: false });
    expect(pane.now().folders.repair).not.toBeNull();
    expect(pane.state.settings.global_selected_tools_corrupt).toBe(true);
  });
});

describe("useFolderSettings: the shared-folder preference", () => {
  it("turning it off asks about every harness a folder that is on serves, all ticked, and saves the answers", async () => {
    const pane = await openPane();
    let off: Promise<void> = Promise.resolve();
    await act(async () => {
      off = pane.now().folders.setPreferShared(false);
    });
    expect(pane.ask()?.choices.map((choice) => choice.harness)).toEqual([
      "cursor", "codex", "pi", "gemini_cli", "warp", "zed", "fx", "claude_code", "cortex_code",
    ]);
    expect(pane.ask()?.unticked).toEqual([]);
    expect(writes()).toEqual([]);

    await act(async () => {
      pane.ask()!.answer({ unticked: ["cursor", "gemini_cli", "cortex_code"] });
      await off;
    });
    expect(pane.on()).toEqual(["agents_skills", "claude_code", "pi"]);
    expect(pane.now().folders.preferShared).toBe(false);
    // Who serves Pi changed with it, for every surface that asks the catalog.
    expect(pane.now().catalog.folderOf("pi")).toBe("pi");

    await act(() => pane.now().folders.setPreferShared(true));
    expect(pane.ask()).toBeNull();
    expect(pane.on()).toEqual(SHARED);
    expect(pane.now().catalog.folderOf("pi")).toBe("agents_skills");
  });

  it("an ask left without an answer saves nothing", async () => {
    for (const answer of ["declined", "dismissed"] as const) {
      const pane = await openPane();
      await act(async () => {
        void pane.now().folders.setPreferShared(false);
      });
      await act(async () => pane.ask()!.answer(answer));
      expect(writes()).toEqual([]);
      expect(pane.now().folders.preferShared).toBe(true);
      cleanup();
    }
  });

  it("answers about harnesses that changed meanwhile save nothing: it asks again, what was unticked still so", async () => {
    const pane = await openPane();
    let off: Promise<void> = Promise.resolve();
    await act(async () => {
      off = pane.now().folders.setPreferShared(false);
    });
    pane.state.installedTools.push("opencode");
    await act(async () => pane.ask()!.answer({ unticked: ["cursor"] }));
    await waitFor(() => expect(pane.ask()?.choices.map((choice) => choice.harness)).toContain("opencode"));
    expect(pane.ask()!.unticked).toEqual(["cursor"]);
    expect(vi.mocked(toast.error)).toHaveBeenCalledTimes(1);
    expect(pane.now().folders.preferShared).toBe(true);

    await act(async () => {
      pane.ask()!.answer({ unticked: ["cursor"] });
      await off;
    });
    expect(pane.now().folders.preferShared).toBe(false);
    expect(pane.on()).not.toContain("cursor");
    expect(pane.on()).toContain("opencode");
  });

  it("the both-folders choice turns no folder on or off", async () => {
    const pane = await openPane();
    await act(() => pane.now().folders.setFolder("claude_code", false));
    await act(() => pane.now().folders.setBothFolders("claude"));
    expect(pane.now().folders.bothFolders).toBe("claude");
    expect(pane.on()).toEqual(["agents_skills"]);
    expect(pane.now().catalog.folderOf("cursor")).toBe("claude_code");
  });
});
