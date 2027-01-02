import i18next from "i18next";
import { describe, expect, it, vi } from "vitest";
import type { FolderCard, SeenTwice } from "../components/skills/types";
import { resources } from "../i18n/resources";
import {
  breakingFolders,
  folderGroups,
  folderTitle,
  ownFolderGroups,
  preferredFolderOff,
  seenTwiceLines,
} from "./folderPresentation";

const i18n = i18next.createInstance();
await i18n.init({ lng: "en", resources, interpolation: { escapeValue: false } });
const t = (key: string, opts?: Record<string, unknown>) => String(i18n.t(key, opts));
const labelOf = (key: string) => t(`tools.${key}`, { defaultValue: key });

const card = (key: string, over: Partial<FolderCard> = {}): FolderCard => ({
  key,
  path: `~/.${key}/skills`,
  on: false,
  served: [],
  readers: [],
  reader_only: [],
  undetected: [],
  ...over,
});
const agents = card("agents_skills", { path: "~/.agents/skills", on: true, served: ["codex", "pi"] });
const claude = card("claude_code", { path: "~/.claude/skills", on: true, served: ["claude_code"] });

describe("folderTitle", () => {
  it("is the folder's, whoever it serves", () => {
    expect(folderTitle(agents, labelOf, t)).toBe("Shared folder");
    expect(folderTitle(claude, labelOf, t)).toBe("Claude Code");
    const regrouped = { ...claude, served: ["cortex_code"] };
    expect(folderTitle(regrouped, labelOf, t)).toBe("Claude Code");
  });
});

describe("folderGroups", () => {
  it("leads with the folders something here uses, a reader-only harness included, and counts the ones on below", () => {
    const readerOnly = card("zed_folder", { reader_only: ["zed"] });
    // `~/.agents` exists and is deployed to, though no harness here is served by it.
    const reached = card("agents_skills", { undetected: ["codex"] });
    const seen = card("read_by_others", { on: true, readers: ["cursor"], undetected: ["goose"] });
    const absent = card("absent", { undetected: ["goose"] });
    const groups = folderGroups([absent, claude, seen, readerOnly, reached], (key) => key === "agents_skills");
    expect(groups.detected).toEqual([claude, readerOnly, reached]);
    expect(groups.undetected).toEqual([absent, seen]);
    expect(groups.undetectedOn).toBe(1);
  });
});

describe("seenTwiceLines", () => {
  const line = (behaviour: SeenTwice["behaviour"], own_copy_wins = false): SeenTwice => ({
    harness: "cursor",
    folders: ["agents_skills", "claude_code"],
    behaviour,
    own_copy_wins,
  });
  const text = (entry: SeenTwice) => seenTwiceLines([entry], [agents, claude], labelOf, t)[0];

  it("names the harness, the folders it reads and what it does with the copies", () => {
    const said = vi.fn(t);
    seenTwiceLines([line("shows_all")], [agents, claude], labelOf, said);
    expect(said).toHaveBeenCalledWith("settingsDialog.folders.twice.showsAll", {
      harness: "Cursor",
      folders: "~/.agents/skills and ~/.claude/skills",
    });
  });

  it("says something else for every behaviour, and alarms only when a skill can't be invoked", () => {
    const behaviours = ["loads_none", "flags_conflict", "shows_all", "shadows", "unknown"] as const;
    const lines = behaviours.map((behaviour) => text(line(behaviour)));
    expect(new Set(lines.map((entry) => entry.text)).size).toBe(behaviours.length);
    for (const entry of lines) expect(entry.text).toContain("Cursor reads");
    expect(lines.map((entry) => entry.breaks)).toEqual([true, false, false, false, false]);
  });

  it("adds that the harness's own copy wins, when it is known to", () => {
    const plain = text(line("shadows")).text;
    const own = text(line("shadows", true)).text;
    expect(own.startsWith(plain)).toBe(true);
    expect(own.length).toBeGreaterThan(plain.length);
    expect(own).not.toContain("settingsDialog");
  });
});

describe("breakingFolders", () => {
  it("is every folder a harness that loads neither copy reads, and no other", () => {
    const twice: SeenTwice[] = [
      { harness: "fx", folders: ["agents_skills", "claude_code"], behaviour: "loads_none", own_copy_wins: false },
      { harness: "cortex_code", folders: ["claude_code", "cortex_code"], behaviour: "flags_conflict", own_copy_wins: false },
    ];
    expect([...breakingFolders(twice)]).toEqual(["agents_skills", "claude_code"]);
  });
});

describe("preferredFolderOff", () => {
  it("is the folder the both-folders choice names, while it is off", () => {
    const off = { ...claude, on: false };
    expect(preferredFolderOff([agents, off], "claude")).toBe(off);
    expect(preferredFolderOff([agents, off], "agents")).toBeNull();
  });
});

describe("ownFolderGroups", () => {
  const choices = [
    { harness: "cursor", folder: "cursor", path: "~/.cursor/skills" },
    { harness: "codex", folder: "agents_skills", path: "~/.agents/skills" },
    { harness: "zed", folder: "agents_skills", path: "~/.agents/skills" },
  ];
  it("groups the harnesses by where each would be served, on while any of them is ticked", () => {
    const groups = (unticked: string[]) =>
      ownFolderGroups(choices, new Set(unticked)).map((group) => [group.path, group.harnesses, group.on]);
    expect(groups([])).toEqual([
      ["~/.cursor/skills", ["cursor"], true],
      ["~/.agents/skills", ["codex", "zed"], true],
    ]);
    expect(groups(["cursor", "codex"])).toEqual([
      ["~/.cursor/skills", ["cursor"], false],
      ["~/.agents/skills", ["codex", "zed"], true],
    ]);
    expect(groups(["zed"]).map(([, , on]) => on)).toEqual([true, true]);
    expect(groups(["codex", "zed"]).map(([, , on]) => on)).toEqual([true, false]);
  });
});
