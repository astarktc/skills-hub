/**
 * The global folder cards in words (round 20 ticket 12, prototype C with Q31): the pure
 * half of Settings → Harnesses. Which folder serves a harness, who reads it and what a
 * harness does with a skill it finds twice are the backend's answers
 * (`GlobalFolderCatalog`, read through `useToolCatalog`); this module groups and words
 * them, and derives none.
 */

import type { FolderCard, OwnFolderChoice, SeenTwice, SharedFolder } from "../components/skills/types";

type Translate = (key: string, opts?: Record<string, unknown>) => string;
type LabelOf = (key: string) => string;

/** The card of each folder the both-folders choice can name. */
const SHARED_FOLDER_KEY: Record<SharedFolder, string> = { agents: "agents_skills", claude: "claude_code" };

/**
 * What a card is called: its folder's name, never the harnesses it serves now, so a
 * title stays put when they regroup. `~/.agents/skills` is nobody's own.
 */
export function folderTitle(card: Pick<FolderCard, "key">, labelOf: LabelOf, t: Translate): string {
  return card.key === SHARED_FOLDER_KEY.agents ? t("settingsDialog.folders.sharedFolder") : labelOf(card.key);
}

export type FolderGroups = {
  detected: FolderCard[];
  /** Folders nothing on this computer is served by: one closed group at the end. */
  undetected: FolderCard[];
  /** How many of those are on. */
  undetectedOn: number;
};

/**
 * The cards something on this computer is served by, then the rest. `isFolderDetected`
 * is the Tool catalog's: `~/.agents/skills` is deployed to while `~/.agents` exists,
 * though no harness here may read it.
 */
export function folderGroups(cards: readonly FolderCard[], isFolderDetected: (key: string) => boolean): FolderGroups {
  const used = (card: FolderCard) =>
    card.served.length + card.reader_only.length > 0 || isFolderDetected(card.key);
  const undetected = cards.filter((card) => !used(card));
  return { detected: cards.filter(used), undetected, undetectedOn: undetected.filter((card) => card.on).length };
}

/** "A", "A and B", "A, B and C". */
function listOf(names: readonly string[], t: Translate): string {
  if (names.length <= 1) return names.join("");
  return names.slice(0, -1).join(t("common.listSeparator")) + t("common.listAnd") + names[names.length - 1];
}

const TWICE_KEY: Record<SeenTwice["behaviour"], string> = {
  loads_none: "settingsDialog.folders.twice.loadsNone",
  flags_conflict: "settingsDialog.folders.twice.flagsConflict",
  shows_all: "settingsDialog.folders.twice.showsAll",
  shadows: "settingsDialog.folders.twice.shadows",
  unknown: "settingsDialog.folders.twice.unknown",
};

/** One "Seen twice" line; `breaks`: the harness can't invoke such a skill at all. */
export type SeenTwiceLine = { harness: string; text: string; breaks: boolean };

/** The "Seen twice" section: one line per harness, in the backend's order. */
export function seenTwiceLines(
  twice: readonly SeenTwice[],
  cards: readonly FolderCard[],
  labelOf: LabelOf,
  t: Translate,
): SeenTwiceLine[] {
  const pathOf = new Map(cards.map((card) => [card.key, card.path]));
  return twice.map(({ harness, folders, behaviour, own_copy_wins }) => {
    const text = t(TWICE_KEY[behaviour], {
      harness: labelOf(harness),
      folders: listOf(folders.map((key) => pathOf.get(key) ?? key), t),
    });
    return {
      harness,
      text: own_copy_wins ? `${text} ${t("settingsDialog.folders.twice.ownWins")}` : text,
      breaks: behaviour === "loads_none",
    };
  });
}

/** The folders whose card is amber: a harness that finds a skill in several of them can't invoke it. */
export function breakingFolders(twice: readonly SeenTwice[]): ReadonlySet<string> {
  return new Set(twice.filter((line) => line.behaviour === "loads_none").flatMap((line) => line.folders));
}

/** The folder a harness that reads both is to be served from, when it is off: the choice turns no folder on. */
export function preferredFolderOff(cards: readonly FolderCard[], choice: SharedFolder): FolderCard | null {
  return cards.find((card) => card.key === SHARED_FOLDER_KEY[choice] && !card.on) ?? null;
}

/** One folder the own-folders ask would leave on or off, and every harness it is asked about for. */
export type OwnFolderGroup = { folder: string; path: string; harnesses: string[]; on: boolean };

/**
 * The own-folders ask by destination (Q30). Several harnesses can have the same own
 * folder (`~/.agents/skills` is Codex's, and the only one a reader-only harness has): it
 * is on while any of them is ticked, and then every one of them sees what is there.
 */
export function ownFolderGroups(
  choices: readonly OwnFolderChoice[],
  unticked: ReadonlySet<string>,
): OwnFolderGroup[] {
  const groups = new Map<string, OwnFolderGroup>();
  for (const { harness, folder, path } of choices) {
    const group = groups.get(folder) ?? { folder, path, harnesses: [], on: false };
    group.harnesses.push(harness);
    group.on ||= !unticked.has(harness);
    groups.set(folder, group);
  }
  return [...groups.values()];
}
