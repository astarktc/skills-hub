// Settings → Harnesses' saves, composed as App composes them: the folder settings over
// the real reporter, surface, Tool catalog, sync world, skill door and Add flow. The backend behind the
// invokeTauri seam is the fixture's (its folder settings are checked against Rust's
// answers in `fixtures/backend.test.ts`), so what a save leaves behind is read back,
// never restated by a stub.

import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("sonner", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn(), warning: vi.fn(), dismiss: vi.fn() },
}));
vi.mock("../lib/tauri", () => ({ isTauri: true, invokeTauri: vi.fn() }));
vi.mock("../lib/platform", () => ({
  createProgressChannel: async (onmessage: unknown) => ({ onmessage }),
}));

import { toast } from "sonner";
import { useProjectState } from "../components/projects/useProjectState";
import type { AppSettings } from "../components/skills/types";
import { createFixtureBackend } from "../fixtures/backend";
import type { FixtureState } from "../fixtures/model";
import { buildScenario } from "../fixtures/scenarios";
import { invokeTauri, type CommandName } from "../lib/tauri";
import { useAddSkillFlow } from "./useAddSkillFlow";
import { useFolderSettings } from "./useFolderSettings";
import { useSkillActions } from "./useSkillActions";
import { useSkillLibrary } from "./useSkillLibrary";
import { useStatusReporter } from "./useStatusReporter";
import { useSurfaceState, type SurfaceState } from "./useSurfaceState";
import { useSyncOrchestration } from "./useSyncOrchestration";
import { useToolCatalog } from "./useToolCatalog";

const mockInvoke = vi.mocked(
  invokeTauri as unknown as (command: CommandName, ...args: unknown[]) => Promise<unknown>,
);
const t = (key: string, opts?: Record<string, unknown>) =>
  opts && "defaultValue" in opts ? String(opts.defaultValue) : key;

/** Commands that only read. Anything else an operator's gesture sends is a write. */
const READS: readonly CommandName[] = [
  "getSettings",
  "getToolStatus",
  "getGlobalFolders",
  "getManagedSkills",
  "getOnboardingPlan",
  "listProjects",
  "getProjectView",
];
const writes = () => mockInvoke.mock.calls.filter(([command]) => !READS.includes(command));

type Intercept = (command: CommandName, pass: () => Promise<unknown>) => Promise<unknown>;

/** A promise the test settles when it chooses. */
function deferred<T = void>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => (resolve = done));
  return { promise, resolve };
}

/** The worlds over the operator's machine (`harnesses`), as the app starts. */
async function startApp(change: (state: FixtureState) => void = () => {}, intercept?: Intercept) {
  const state = buildScenario("harnesses");
  change(state);
  const backend = createFixtureBackend(state, { latencyScale: 0 });
  const seam: { intercept: Intercept } = { intercept: intercept ?? ((_command, pass) => pass()) };
  mockInvoke.mockImplementation((command, ...args) =>
    seam.intercept(command, () => backend.invoke(command, ...(args as never)) as Promise<unknown>),
  );
  const view = renderHook(() => {
    const surface = useSurfaceState();
    const reporter = useStatusReporter(t, surface);
    const catalog = useToolCatalog({ t });
    const sync = useSyncOrchestration({ t, reporter, surface, catalog });
    const library = useSkillLibrary({ t, reporter, surface });
    const projects = useProjectState();
    const actions = useSkillActions({ t, reporter, sync, catalog, surface, library, projects, order: [] });
    const add = useAddSkillFlow({ t, reporter, sync, catalog, library, surface });
    const folders = useFolderSettings({ t, reporter, surface, catalog, sync });
    return { surface, reporter, catalog, sync, library, actions, add, folders };
  });
  const now = () => view.result.current;
  await waitFor(() => expect(now().catalog.toolStatus).not.toBeNull());
  await waitFor(() => expect(now().library.managedSkills.length).toBeGreaterThan(0));
  await waitFor(() => expect(now().reporter.pending).toBeNull());
  return {
    /** Open the pane, as App does: it reads the folders as it shows. */
    open: async () => {
      act(() => now().surface.openDialog({ kind: "settings", pane: "harnesses" }));
      await act(() => now().folders.load());
    },
    state,
    seam,
    now,
    on: () => now().folders.cards?.filter((card) => card.on).map((card) => card.key),
    ask: () => now().surface.pendingAsk("ownFolders"),
  };
}

async function openPane(change?: (state: FixtureState) => void) {
  const app = await startApp(change);
  await app.open();
  return app;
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
    expect(pane.now().surface.stack).toHaveLength(1);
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

describe("deploying while the saved selection cannot be read", () => {
  const corrupt = (state: FixtureState) => {
    state.settings.global_selected_tools = null;
    state.settings.global_selected_tools_corrupt = true;
    state.skills = state.skills.filter((skill) => skill.dto.name === "prisma-review");
  };
  type App = Awaited<ReturnType<typeof startApp>>;
  const placesOf = (app: App, name: string) =>
    app.state.skills.find((skill) => skill.dto.name === name)?.dto.targets.map((target) => target.tool);
  /** Deploy all, then Add a skill with Auto-deploy on: the two that take the default harnesses. */
  const deployByDefault = async (app: App) => {
    await act(() => app.now().actions.run("syncToTargets", "all", { confirmed: true }));
    await act(() => app.now().actions.run("deployGroup", app.now().library.managedSkills));
    act(() => app.now().add.add.editDraft({ url: "https://github.com/acme/changelog-skill" }));
    await act(() => app.now().add.add.list());
    act(() => app.now().add.add.toggleAll(true));
    await act(() => app.now().add.add.install());
  };

  it("has no default harness, at startup, after another setting is saved and after the settings are read late", async () => {
    const late = (command: CommandName, pass: () => Promise<unknown>) =>
      command === "getSettings" ? Promise.reject({ code: "OTHER", message: "busy" }) : pass();
    const ways: [string, () => Promise<App>][] = [
      ["startup", () => startApp(corrupt)],
      [
        "a scan save",
        async () => {
          const app = await startApp(corrupt);
          await app.open();
          await act(() => app.now().folders.setScanSelectedOnly(false));
          return app;
        },
      ],
      ["settings never read", () => startApp(corrupt, late)],
      [
        "settings read by the pane",
        async () => {
          const app = await startApp(corrupt, late);
          app.seam.intercept = (_command, pass) => pass();
          await app.open();
          return app;
        },
      ],
      [
        "unreadable since startup",
        async () => {
          const app = await startApp((state) => {
            state.skills = state.skills.filter((skill) => skill.dto.name === "prisma-review");
          });
          // Picks over the selection that is gone with it: they held its harnesses too.
          act(() => app.now().sync.enableTargetsFor(["antigravity"]));
          app.state.settings.global_selected_tools_corrupt = true;
          await app.open();
          return app;
        },
      ],
    ];
    for (const [way, start] of ways) {
      const app = await start();
      await deployByDefault(app);
      expect([way, placesOf(app, "prisma-review"), placesOf(app, "changelog-writer")]).toEqual([way, [], []]);
      expect(vi.mocked(toast.warning).mock.calls.map(([title]) => title)).toContain("foldersUnreadable");
      cleanup();
      vi.clearAllMocks();
    }
  });

  // The folders say so first; the settings are read after them, and may hang or fail.
  it.each([
    ["never chosen", null],
    ["chosen", ["claude_code", "codex", "pi"]],
  ])("has none from the moment the folders say so, the selection having been %s", async (_was, selected) => {
    for (const secondary of ["hangs", "fails"]) {
      const app = await startApp((state) => {
        state.settings.global_selected_tools = selected;
        state.skills = state.skills.filter((skill) => skill.dto.name === "prisma-review");
      });
      expect(app.now().sync.effectiveSyncTargetIds).toContain("pi");
      act(() => app.now().sync.enableTargetsFor(["antigravity"]));
      corrupt(app.state);
      const settings = deferred();
      app.seam.intercept = async (command, pass) => {
        if (command !== "getSettings") return pass();
        if (secondary === "fails") throw { code: "OTHER", message: "busy" };
        await settings.promise;
        return pass();
      };
      act(() => app.now().surface.openDialog({ kind: "settings", pane: "harnesses" }));
      let load: Promise<void> = Promise.resolve();
      await act(async () => {
        load = app.now().folders.load();
      });
      await waitFor(() => expect(app.now().folders.repair).not.toBeNull());
      await deployByDefault(app);
      expect([secondary, placesOf(app, "prisma-review"), placesOf(app, "changelog-writer")]).toEqual([secondary, [], []]);

      // What the operator picks from here on is theirs, whenever the settings answer.
      act(() => app.now().sync.enableTargetsFor(["antigravity"]));
      await act(async () => {
        settings.resolve();
        await load;
      });
      const picked = Object.entries(app.now().sync.syncTargets).flatMap(([key, on]) => (on ? [key] : []));
      expect(picked).toEqual(["antigravity"]);

      app.seam.intercept = (_command, pass) => pass();
      await act(() => app.now().folders.setFolder("claude_code", true));
      await act(() => app.now().folders.repair!.save());
      await deployByDefault(app);
      expect(placesOf(app, "prisma-review")).toEqual(["claude_code"]);
      cleanup();
    }
  });

  it("has none though the harnesses could not be read with the folders, or are still being read", async () => {
    for (const status of ["hangs", "fails"]) {
      const app = await startApp();
      corrupt(app.state);
      app.seam.intercept = (command, pass) => {
        if (command !== "getToolStatus") return pass();
        return status === "fails" ? Promise.reject({ code: "OTHER", message: "busy" }) : new Promise(() => {});
      };
      await act(async () => {
        void app.now().folders.load();
      });
      await waitFor(() => expect([status, app.now().sync.effectiveSyncTargetIds]).toEqual([status, []]));
      expect(Object.values(app.now().sync.syncTargets)).not.toContain(true);
      cleanup();
    }
  });

  it("has none once a switch finds out, though the settings cannot be read", async () => {
    const app = await startApp();
    await app.open();
    corrupt(app.state);
    let fail: (reason: unknown) => void = () => {};
    app.seam.intercept = (command, pass) =>
      command === "getSettings" ? new Promise((_resolve, reject) => (fail = reject)) : pass();
    let turned: Promise<void> = Promise.resolve();
    await act(async () => {
      turned = app.now().folders.setFolder("antigravity", true);
    });
    // While they are still on their way, too.
    await waitFor(() => expect(app.now().sync.effectiveSyncTargetIds).toEqual([]));
    await act(async () => {
      fail({ code: "OTHER", message: "busy" });
      await turned;
    });
    expect(app.now().folders.repair).not.toBeNull();
    await deployByDefault(app);
    expect([placesOf(app, "prisma-review"), placesOf(app, "changelog-writer")]).toEqual([[], []]);
  });

  it("an older answer neither brings the defaults back nor takes repaired ones away", async () => {
    const startupSettings = deferred();
    const app = await startApp(undefined, async (command, pass) => {
      const answer = await pass();
      if (command === "getSettings") await startupSettings.promise;
      return answer;
    });
    corrupt(app.state);
    app.seam.intercept = (command, pass) =>
      command === "getSettings" ? Promise.reject({ code: "OTHER", message: "busy" }) : pass();
    await app.open();
    await act(async () => startupSettings.resolve());
    expect(app.now().sync.effectiveSyncTargetIds).toEqual([]);

    // A read of the unreadable selection, overtaken by the repair, whose own re-read fails.
    const folders = deferred();
    app.seam.intercept = async (command, pass) => {
      const answer = await pass();
      if (command === "getGlobalFolders") await folders.promise;
      return answer;
    };
    let late: Promise<unknown> = Promise.resolve();
    await act(async () => {
      late = app.now().catalog.refreshFolders();
    });
    app.seam.intercept = (command, pass) =>
      command === "getGlobalFolders" ? Promise.reject({ code: "OTHER", message: "busy" }) : pass();
    await act(() => app.now().folders.setFolder("claude_code", true));
    await act(() => app.now().folders.repair!.save());
    await act(async () => {
      folders.resolve();
      await late;
    });
    expect(app.now().sync.effectiveSyncTargetIds).toContain("claude_code");
  });

  it("still deploys where the operator says, and by default again once it is repaired", async () => {
    const app = await startApp(corrupt);
    const [skill] = app.now().library.managedSkills;
    await act(() => app.now().actions.run("syncToTargets", [skill], { tools: ["antigravity"], confirmed: true }));
    expect(placesOf(app, "prisma-review")).toEqual(["antigravity"]);

    await app.open();
    await act(() => app.now().folders.setFolder("claude_code", true));
    await act(() => app.now().folders.repair!.save());
    await deployByDefault(app);
    expect(placesOf(app, "prisma-review")).toEqual(["antigravity", "claude_code"]);
    expect(placesOf(app, "changelog-writer")).toEqual(["claude_code"]);
  });
});

describe("reading the settings late", () => {
  it("never puts back what a save, or a later read, has replaced since", async () => {
    const reads: ReturnType<typeof deferred<void>>[] = [];
    let startup = true;
    const app = await startApp(undefined, async (command, pass) => {
      if (command !== "getSettings") return pass();
      if (startup) throw { code: "OTHER", message: "busy" };
      // The answer as it stood when the read was made.
      const answer = (await pass()) as AppSettings;
      const read = deferred();
      reads.push(read);
      await read.promise;
      return answer;
    });
    startup = false;
    expect(app.now().folders.preferShared).toBeNull();
    // Two openings, each reading the settings the startup could not.
    act(() => app.now().surface.openDialog({ kind: "settings", pane: "harnesses" }));
    let loads: Promise<void>[] = [];
    await act(async () => {
      loads = [app.now().folders.load(), app.now().folders.load()];
    });
    await waitFor(() => expect(reads).toHaveLength(2));
    await act(() => app.now().folders.setFolder("antigravity", true));
    await act(() => app.now().folders.setScanSelectedOnly(false));

    await act(async () => {
      for (const read of reads) read.resolve();
      await Promise.all(loads);
    });
    expect(app.now().sync.effectiveSyncTargetIds).toContain("antigravity");
    expect(app.now().folders.scanSelectedOnly).toBe(false);
  });

  it("of two reads, the later one stays, whichever answers first", async () => {
    const reads: ReturnType<typeof deferred<void>>[] = [];
    const app = await startApp();
    app.seam.intercept = async (command, pass) => {
      if (command !== "getSettings") return pass();
      const answer = await pass();
      const read = deferred();
      reads.push(read);
      await read.promise;
      return answer;
    };
    let both: Promise<unknown> = Promise.resolve();
    await act(async () => {
      const first = app.now().sync.readSettings();
      await vi.waitFor(() => expect(reads).toHaveLength(1));
      app.state.settings.global_selected_tools = ["antigravity"];
      both = Promise.all([first, app.now().sync.readSettings()]);
      await vi.waitFor(() => expect(reads).toHaveLength(2));
      reads[1].resolve();
      reads[0].resolve();
      await both;
    });
    expect(app.now().sync.effectiveSyncTargetIds).toEqual(["antigravity"]);
  });
});

describe("useFolderSettings: the shared-folder preference", () => {
  // The folders are read before the ask and again after a refused answer: either read can
  // outlast the pane that asked.
  it.each([
    ["the pane closes", (surface: SurfaceState) => surface.closeDialog("settings")],
    ["another pane is shown", (surface: SurfaceState) => surface.updateDialog({ kind: "settings", pane: "general" })],
    [
      "the pane is left and opened again",
      (surface: SurfaceState) => {
        surface.updateDialog({ kind: "settings", pane: "general" });
        return () => surface.updateDialog({ kind: "settings", pane: "harnesses" });
      },
    ],
  ])("asks and saves nothing once %s", async (_way, leave) => {
    for (const late of ["before the ask", "after a refused answer"]) {
      const pane = await openPane();
      const gate = deferred();
      const wait = () => {
        pane.seam.intercept = async (command, pass) => {
          if (command === "getGlobalFolders") await gate.promise;
          return pass();
        };
      };
      let off: Promise<void> = Promise.resolve();
      if (late === "before the ask") wait();
      await act(async () => {
        off = pane.now().folders.setPreferShared(false);
      });
      if (late === "after a refused answer") {
        pane.state.installedTools.push("opencode");
        wait();
        await act(async () => pane.ask()!.answer({ unticked: [] }));
      }
      let back: unknown;
      act(() => {
        back = leave(pane.now().surface);
      });
      if (typeof back === "function") act(() => (back as () => void)());
      await act(async () => {
        gate.resolve();
        await off;
      });
      expect([late, pane.ask()]).toEqual([late, null]);
      expect(pane.state.settings.prefer_shared_folders).toBe(true);
      cleanup();
    }
  });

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
