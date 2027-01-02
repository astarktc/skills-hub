import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { toCommandError } from "../commandError";
import type { AppSettings, FolderCard, SharedFolder } from "../components/skills/types";
import { invokeTauri } from "../lib/tauri";
import type { StatusReporter, TranslateFn } from "./useStatusReporter";
import type { SurfaceState } from "./useSurfaceState";
import type { SyncOrchestration } from "./useSyncOrchestration";
import type { ToolCatalog } from "./useToolCatalog";

export type FolderSettingsDeps = {
  t: TranslateFn;
  reporter: Pick<StatusReporter, "runAction" | "notify" | "notifyError" | "whenIdle">;
  /** The own-folders ask (Q30), and whether the pane that raises it is showing. */
  surface: Pick<SurfaceState, "ask" | "layer">;
  /** The folder cards, and the re-read every save ends with. */
  catalog: Pick<ToolCatalog, "folderCatalog" | "folderError" | "refreshFolders" | "readFolders" | "settleSelection">;
  /** The folder settings as last saved, and where a save's answer goes. */
  sync: Pick<SyncOrchestration, "placement" | "scanSelectedToolsOnly" | "selectionKnown" | "readSettings" | "adoptSettings">;
};

/** What a running save is changing: shown at once, dropped when it settles. */
type Draft = {
  folder?: { key: string; on: boolean };
  preferShared?: boolean;
  bothFolders?: SharedFolder;
  scanSelectedOnly?: boolean;
};

const NO_PICKS: ReadonlySet<string> = new Set();

/**
 * Settings → Harnesses' folder settings (round 20 ticket 12): which global
 * Deployment folders are on, the shared-folder preference, the both-folders
 * choice and Import's scan scope, each saved by its own command as it changes.
 *
 * **Saving is not applying** (CONTEXT § Deployment decisions). A save is about
 * future Deployments: nothing here deploys, removes, moves or offers to. What is
 * deployed elsewhere than the settings now say is a pending move, the redeploy's.
 *
 * - **One save at a time** (D19): each runs under `runAction`, shows where it is
 *   going (`Draft`), has its answer adopted by the sync world, and ends by reading
 *   the cards and the tool status again, failed or not. What is shown is
 *   always what the backend holds, and a card's `on` is never written back from the
 *   screen: a switch changes its own folder in the selection read under the same
 *   action, so a folder that came on since stays on.
 * - **A selection that cannot be read** (`selection: "corrupt"`) is repaired whole:
 *   the switches pick, and `repair.save` replaces it with exactly the picks. The
 *   other settings save beside it and leave it unread.
 * - **Turning the preference off asks** (Q30) which harnesses get a folder of their
 *   own, over the harnesses detected at that moment, and only while the pane it was
 *   started in shows. Answers about others save nothing
 *   (`FOLDER_CHOICES_CHANGED`): it says so and asks again, keeping what was unticked.
 */
export function useFolderSettings({ t, reporter, surface, catalog, sync }: FolderSettingsDeps) {
  const { runAction, notify, notifyError, whenIdle } = reporter;
  const { ask, layer } = surface;
  const { folderCatalog, folderError, refreshFolders, readFolders, settleSelection } = catalog;
  const { placement, scanSelectedToolsOnly, selectionKnown, readSettings, adoptSettings } = sync;
  const [draft, setDraft] = useState<Draft>({});
  const [picks, setPicks] = useState<ReadonlySet<string>>(NO_PICKS);

  /** Run one save; `write` answers the settings it left. */
  const save = useCallback(
    async (change: Draft, write: () => Promise<AppSettings>): Promise<boolean> => {
      const saved = await runAction(
        { label: t("lifecycle.verbs.harnessSettings"), activity: t("activity.savingHarnesses") },
        async () => {
          setDraft(change);
          try {
            const settings = await write();
            // Together, and before anything else is read: what the selection was until now
            // is never the one in force again.
            settleSelection(settings.global_selected_tools_corrupt);
            adoptSettings(settings);
            await refreshFolders();
            return true;
          } catch (err) {
            await refreshFolders();
            throw err;
          } finally {
            setDraft({});
          }
        },
      );
      return saved === true;
    },
    [adoptSettings, refreshFolders, runAction, settleSelection, t],
  );

  // What the sync world knows, as `load` finds it once its own read is back.
  const known = useRef({ settings: false, selection: false });
  useLayoutEffect(() => {
    known.current = { settings: placement !== null, selection: selectionKnown };
  });
  /**
   * Read the cards as the pane opens, or again after a read failed; the settings too
   * when the app's startup could not, or when the cards say otherwise about whether the
   * selection can be read.
   */
  const load = useCallback(async (): Promise<void> => {
    const current = await refreshFolders();
    const readable = current ? current.selection !== "corrupt" : known.current.selection;
    if (known.current.settings && known.current.selection === readable) return;
    try {
      await readSettings();
    } catch (err) {
      notifyError(err);
    }
  }, [notifyError, readSettings, refreshFolders]);

  const corrupt = folderCatalog?.selection === "corrupt";

  /**
   * The one turning-off in progress, if the pane it was started in still shows: a later
   * one, the pane closing or another pane taking its place each end it. What it then
   * waited for asks nothing and saves nothing.
   */
  const turningOff = useRef(0);
  const shown = layer("settings")?.pane === "harnesses";
  useLayoutEffect(() => {
    turningOff.current += 1;
  }, [shown]);

  const setFolder = useCallback(
    async (key: string, on: boolean): Promise<void> => {
      if (corrupt) {
        setPicks((current) => {
          const next = new Set(current);
          if (on) next.add(key);
          else next.delete(key);
          return next;
        });
        return;
      }
      await save({ folder: { key, on } }, async () => {
        const { selection, folders } = await readFolders();
        if (selection === "corrupt") {
          notify("warning", t("errors.settingCorruptStartup"));
          return invokeTauri("getSettings");
        }
        const others = folders.filter((card) => card.on && card.key !== key).map((card) => card.key);
        return invokeTauri("saveFolderSelection", on ? [...others, key] : others);
      });
    },
    [corrupt, notify, readFolders, save, t],
  );

  const setPreferShared = useCallback(
    async (on: boolean): Promise<void> => {
      if (on) {
        await save({ preferShared: true }, () => invokeTauri("saveSharedFolderPreference", { preference: "on" }));
        return;
      }
      const turn = ++turningOff.current;
      const ended = () => turningOff.current !== turn;
      let unticked: readonly string[] = [];
      for (;;) {
        const current = await refreshFolders();
        // The pane says why they could not be read.
        if (!current || ended()) return;
        const choices = current.own_folder_choices;
        if (choices.length > 0) {
          const answer = await ask({ kind: "ownFolders", choices, unticked });
          if (typeof answer === "string" || !(await whenIdle()) || ended()) return;
          unticked = answer.unticked;
        }
        const answers = choices.map(({ harness }) => ({ harness, on: !unticked.includes(harness) }));
        let changed = false;
        await save({ preferShared: false }, async () => {
          try {
            return await invokeTauri("saveSharedFolderPreference", { preference: "off", answers });
          } catch (err) {
            changed = toCommandError(err).code === "FOLDER_CHOICES_CHANGED";
            throw err;
          }
        });
        if (!changed || ended()) return;
      }
    },
    [ask, refreshFolders, save, whenIdle],
  );

  const setBothFolders = useCallback(
    async (choice: SharedFolder): Promise<void> => {
      await save({ bothFolders: choice }, () => invokeTauri("saveBothFolders", choice));
    },
    [save],
  );

  const setScanSelectedOnly = useCallback(
    async (only: boolean): Promise<void> => {
      await save({ scanSelectedOnly: only }, () =>
        invokeTauri("updateSetting", { key: "scan_selected_tools_only", value: only }),
      );
    },
    [save],
  );

  const cards = useMemo((): readonly FolderCard[] | null => {
    if (!folderCatalog) return null;
    if (corrupt) return folderCatalog.folders.map((card) => ({ ...card, on: picks.has(card.key) }));
    const changing = draft.folder;
    if (!changing) return folderCatalog.folders;
    return folderCatalog.folders.map((card) => (card.key === changing.key ? { ...card, on: changing.on } : card));
  }, [corrupt, draft.folder, folderCatalog, picks]);

  const repair = useMemo(() => {
    if (!corrupt || !cards) return null;
    const wanted = cards.filter((card) => card.on).map((card) => card.key);
    return {
      count: wanted.length,
      save: async (): Promise<void> => {
        const saved = await save({}, () => invokeTauri("saveFolderSelection", wanted));
        if (saved) setPicks(NO_PICKS);
      },
    };
  }, [cards, corrupt, save]);

  return useMemo(
    () => ({
      /** The folder cards, with what a running save changes; null until read, or when reading failed. */
      cards,
      seenTwice: folderCatalog?.seen_twice ?? [],
      error: folderError,
      /** Set while the saved selection cannot be read: how many folders are picked, and the save that replaces it. */
      repair,
      preferShared: draft.preferShared ?? placement?.preferShared ?? null,
      bothFolders: draft.bothFolders ?? placement?.bothFolders ?? null,
      scanSelectedOnly: draft.scanSelectedOnly ?? scanSelectedToolsOnly,
      load,
      setFolder,
      setPreferShared,
      setBothFolders,
      setScanSelectedOnly,
    }),
    [
      cards,
      draft,
      folderCatalog,
      folderError,
      load,
      placement,
      repair,
      scanSelectedToolsOnly,
      setBothFolders,
      setFolder,
      setPreferShared,
      setScanSelectedOnly,
    ],
  );
}

export type FolderSettings = ReturnType<typeof useFolderSettings>;
