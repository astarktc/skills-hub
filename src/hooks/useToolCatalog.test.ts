// Tests at the ToolCatalog seam: one global tool-status load on mount, the
// labels / installedness / shared-dir map derived from it, and the project
// tool entries read on demand. The backend is mocked at the invokeTauri seam.

import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { GlobalFolderCatalog, ToolInfoDto, ToolStatusDto } from "../components/skills/types";

vi.mock("../lib/tauri", () => ({
  isTauri: true,
  invokeTauri: vi.fn(),
}));

import { invokeTauri, type CommandName } from "../lib/tauri";
import { useToolCatalog } from "./useToolCatalog";

const mockInvoke = vi.mocked(
  invokeTauri as unknown as (
    command: CommandName,
    ...args: unknown[]
  ) => Promise<unknown>,
);

// i18next stand-in: `tools.cursor` has a catalog label, the rest fall back
// to the backend's label (the caller's defaultValue).
const t = (key: string, opts?: Record<string, unknown>) =>
  key === "tools.cursor" ? "Cursor (i18n)" : String(opts?.defaultValue ?? key);

function toolInfo(key: string, shared_with: string[] = [key]): ToolInfoDto {
  return { key, label: key.toUpperCase(), installed: true, folder_key: shared_with[0], shared_with, constituents: [], readers: [], placement: null, duplicate_readers: null };
}

const GLOBAL: ToolStatusDto = {
  tools: [
    toolInfo("claude", ["claude", "pi"]),
    toolInfo("pi", ["claude", "pi"]),
    toolInfo("cursor"),
    { ...toolInfo("goose"), installed: false },
  ],
  installed: ["claude", "pi", "cursor"],
  newly_installed: ["cursor"],
};

const PROJECT: ToolStatusDto = {
  tools: [toolInfo("claude"), toolInfo("project_only")],
  installed: ["claude"],
  newly_installed: [],
};

function stubBackend() {
  mockInvoke.mockImplementation((command) => {
    switch (command) {
      case "getToolStatus":
        return Promise.resolve(GLOBAL);
      case "getProjectToolStatus":
        return Promise.resolve(PROJECT);
      default:
        return Promise.reject(new Error(`unexpected ${command}`));
    }
  });
}

beforeEach(() => {
  vi.clearAllMocks();
});
afterEach(cleanup);

describe("useToolCatalog under StrictMode (#90)", () => {
  it("keeps the one startup read's newly detected tools when the effect runs twice", async () => {
    // The backend records detection on the read (Rust `record_installed_tools`):
    // only the first `getToolStatus` reports a tool newly detected.
    let reads = 0;
    mockInvoke.mockImplementation((command) =>
      command === "getToolStatus"
        ? Promise.resolve({ ...GLOBAL, newly_installed: reads++ === 0 ? ["cursor"] : [] })
        : Promise.reject(new Error(`unexpected ${command}`)),
    );
    const { result } = renderHook(() => useToolCatalog({ t }), { reactStrictMode: true });
    await waitFor(() => expect(result.current.toolStatus).not.toBeNull());
    await act(async () => {
      await Promise.resolve();
    });
    expect(result.current.toolStatus?.newly_installed).toEqual(["cursor"]);
    expect(reads).toBe(1);
  });
});

describe("useToolCatalog", () => {
  it("loads the global tool status once and derives labels, installedness and shared dirs", async () => {
    stubBackend();
    const { result, rerender } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.toolStatus).toEqual(GLOBAL));
    rerender();

    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === "getToolStatus")).toHaveLength(1);
    // Each carries the Deployment folder serving it (`folder_key`): Claude
    // and Pi share one here.
    expect(result.current.tools).toEqual([
      { id: "claude", label: "CLAUDE", folder: "claude" },
      { id: "pi", label: "PI", folder: "claude" },
      { id: "cursor", label: "Cursor (i18n)", folder: "cursor" },
      { id: "goose", label: "GOOSE", folder: "goose" },
    ]);
    expect(result.current.folderOf("pi")).toBe("claude");
    expect(result.current.folderOf("cursor")).toBe("cursor");
    // A key the catalog does not list (a row of an unknown Tool) stands for itself.
    expect(result.current.folderOf("gone_tool")).toBe("gone_tool");
    // A folder is detected through any detected harness it serves (Sol 303).
    expect(result.current.isFolderDetected("claude")).toBe(true);
    expect(result.current.isFolderDetected("goose")).toBe(false);
    expect(result.current.isFolderDetected("gone_tool")).toBe(false);
    expect(result.current.toolLabelById).toMatchObject({ cursor: "Cursor (i18n)", goose: "GOOSE" });
    // A row may still name a harness that was retired: a label, never a tool.
    expect(result.current.toolLabelById.clawdbot).toBe(t("tools.clawdbot"));
    expect(result.current.installedToolIds).toEqual(["claude", "pi", "cursor"]);
    expect(result.current.installedTools.map((tool) => tool.id)).toEqual(["claude", "pi", "cursor"]);
    // Only groups of two or more: a standalone tool maps to nothing.
    expect(result.current.sharedToolIdsByToolId).toEqual({
      claude: ["claude", "pi"],
      pi: ["claude", "pi"],
    });
    // The project entries are not read until asked for.
    expect(mockInvoke).not.toHaveBeenCalledWith("getProjectToolStatus");
    expect(result.current.projectToolStatus).toBeNull();
  });

  // Pi's Deployment stays in its own folder until it is moved to the one that serves
  // it: Pi reads it there, so what the mark offers on it is not refused.
  it("reaches the folder of a detected harness that another folder serves", async () => {
    const moved: ToolStatusDto = {
      ...GLOBAL,
      tools: [toolInfo("agents"), { ...toolInfo("pi"), folder_key: "agents" }, { ...toolInfo("goose"), folder_key: "agents" }],
      installed: ["pi"],
    };
    mockInvoke.mockImplementation((command) =>
      command === "getToolStatus" ? Promise.resolve(moved) : Promise.reject(new Error(`unexpected ${command}`)),
    );
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.toolStatus).not.toBeNull());
    expect(["agents", "pi", "goose"].map(result.current.isFolderDetected)).toEqual([true, true, false]);
  });

  // round 20 ticket 05 rows: a cross-read warning can name a reader-only
  // harness (fx), so its label is in the map too — never in `tools`.
  it("labels the reader-only harnesses listed under an entry, without making them tools", async () => {
    const withReader: ToolStatusDto = {
      ...GLOBAL,
      tools: [
        {
          ...toolInfo("agents"),
          readers: [{ key: "zed", label: "ZED", installed: true, duplicate_readers: null }],
        },
        ...GLOBAL.tools,
      ],
    };
    mockInvoke.mockImplementation((command) =>
      command === "getToolStatus" ? Promise.resolve(withReader) : Promise.reject(new Error(`unexpected ${command}`)),
    );
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.toolStatus).not.toBeNull());
    expect(result.current.toolLabelById.zed).toBe("ZED");
    expect(result.current.tools.some((tool) => tool.id === "zed")).toBe(false);
  });

  it("reads the project tool entries on demand, and their labels join the label map", async () => {
    stubBackend();
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.toolStatus).not.toBeNull());

    await act(async () => {
      await result.current.loadProjectToolStatus();
    });
    expect(result.current.projectToolStatus).toEqual(PROJECT);
    expect(result.current.toolLabelById.project_only).toBe("PROJECT_ONLY");
    // A second ask re-reads (a tool installed meanwhile shows up).
    await act(async () => {
      await result.current.loadProjectToolStatus();
    });
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === "getProjectToolStatus")).toHaveLength(2);
  });

  it("a failed project read rejects to its caller and keeps the last entries", async () => {
    stubBackend();
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.toolStatus).not.toBeNull());
    await act(async () => {
      await result.current.loadProjectToolStatus();
    });
    expect(result.current.projectToolStatus).toEqual(PROJECT);
    mockInvoke.mockRejectedValueOnce({ code: "OTHER", message: "boom" });
    await expect(
      act(async () => {
        await result.current.loadProjectToolStatus();
      }),
    ).rejects.toEqual({ code: "OTHER", message: "boom" });
    // Let any state the failure set render before reading it.
    await act(async () => {});
    expect(result.current.projectToolStatus).toEqual(PROJECT);
  });

  it("a failed global load leaves an empty catalog, not an error", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    mockInvoke.mockRejectedValue(new Error("detect failed"));
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(warn).toHaveBeenCalled());
    expect(result.current.toolStatus).toBeNull();
    expect(result.current.tools).toEqual([]);
    expect(result.current.installedToolIds).toEqual([]);
    warn.mockRestore();
  });
});

describe("useToolCatalog folder cards", () => {
  const FOLDERS: GlobalFolderCatalog = { selection: "configured", folders: [], seen_twice: [], own_folder_choices: [] };

  it("re-reads the cards and who serves each harness together, recording no detection", async () => {
    let status = GLOBAL;
    mockInvoke.mockImplementation((command) =>
      Promise.resolve(command === "getGlobalFolders" ? FOLDERS : status),
    );
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.toolStatus).not.toBeNull());
    expect(result.current.folderCatalog).toBeNull();

    status = { ...GLOBAL, tools: [{ ...toolInfo("cursor"), folder_key: "agents" }], newly_installed: [] };
    await act(async () => {
      await result.current.refreshFolders();
    });
    expect(result.current.folderCatalog).toBe(FOLDERS);
    expect(result.current.folderOf("cursor")).toBe("agents");
    // What the startup read announced stays announced; the re-read uses up no new harness.
    expect(result.current.toolStatus?.newly_installed).toEqual(["cursor"]);
    expect(mockInvoke.mock.calls.filter(([command]) => command === "getToolStatus")).toEqual([
      ["getToolStatus", true],
      ["getToolStatus", false],
    ]);
  });

  // Pi regrouped by a save: the cards and the status are read apart, and either can fail.
  it("shows who serves a harness now though the cards could not be read", async () => {
    let pi = "pi";
    mockInvoke.mockImplementation((command) =>
      command === "getGlobalFolders"
        ? Promise.reject({ code: "OTHER", message: "busy" })
        : Promise.resolve({ ...GLOBAL, tools: [{ ...toolInfo("pi"), folder_key: pi }] }),
    );
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.folderOf("pi")).toBe("pi"));
    pi = "agents_skills";
    await act(async () => {
      await result.current.refreshFolders();
    });
    expect(result.current.folderOf("pi")).toBe("agents_skills");
    expect(result.current.folderCatalog).toBeNull();
    expect(result.current.folderError).toEqual({ code: "OTHER", message: "busy" });
  });

  it("drops who served a harness when that could not be read again, until it is", async () => {
    let fails = false;
    mockInvoke.mockImplementation((command) => {
      if (command === "getGlobalFolders") return Promise.resolve(FOLDERS);
      return fails
        ? Promise.reject({ code: "OTHER", message: "busy" })
        : Promise.resolve({ ...GLOBAL, tools: [{ ...toolInfo("pi"), folder_key: fails ? "pi" : "agents_skills" }] });
    });
    const { result } = renderHook(() => useToolCatalog({ t }));
    await waitFor(() => expect(result.current.toolStatus).not.toBeNull());
    fails = true;
    await act(async () => {
      expect(await result.current.refreshFolders()).toBeNull();
    });
    expect(result.current.toolStatus).toBeNull();
    expect(result.current.folderCatalog).toBeNull();
    expect(result.current.folderError).toEqual({ code: "OTHER", message: "busy" });
    fails = false;
    await act(async () => {
      await result.current.refreshFolders();
    });
    expect(result.current.folderOf("pi")).toBe("agents_skills");
    expect(result.current.toolStatus?.newly_installed).toEqual(["cursor"]);
    expect(result.current.folderError).toBeNull();
  });

  it("an older answer never replaces a newer one", async () => {
    const answers: ((folders: GlobalFolderCatalog) => void)[] = [];
    mockInvoke.mockImplementation((command) =>
      command === "getGlobalFolders"
        ? new Promise((resolve) => answers.push(resolve))
        : Promise.resolve(GLOBAL),
    );
    const { result } = renderHook(() => useToolCatalog({ t }));
    await act(async () => {
      const reads = [result.current.refreshFolders(), result.current.refreshFolders()];
      answers[1](FOLDERS);
      answers[0]({ ...FOLDERS, selection: "corrupt" });
      await Promise.all(reads);
    });
    expect(result.current.folderCatalog?.selection).toBe("configured");
  });
});
