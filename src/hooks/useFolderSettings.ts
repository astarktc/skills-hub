import { useCallback, useMemo, useState } from "react";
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
  /** The own-folders ask (Q30). */
  surface: Pick<SurfaceState, "ask">;
  /** The folder cards, and the re-read every save ends with. */
  catalog: Pick<ToolCatalog, "folderCatalog" | "folderError" | "refreshFolders">;
  /** The folder settings as last saved, and where a save's answer goes. */
  sync: Pick<SyncOrchestration, "placement" | "scanSelectedToolsOnly" | "adoptSettings">;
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
 *   going (`Draft`), and ends by reading the cards and the tool status again,
 *   failed or not; the answer is then adopted by the sync world. What is shown is
 *   always what the backend holds, and a card's `on` is never written back from the
 *   screen: a switch changes its own folder in the selection read under the same
 *   action, so a folder that came on since stays on.
 * - **A selection that cannot be read** (`selection: "corrupt"`) is repaired whole:
 *   the switches pick, and `repair.save` replaces it with exactly the picks. The
 *   other settings save beside it and leave it unread.
 * - **Turning the preference off asks** (Q30) which harnesses get a folder of their
 *   own, over the harnesses detected at that moment. Answers about others save nothing
 *   (`FOLDER_CHOICES_CHANGED`): it says so and asks again, keeping what was unticked.
 */
export function useFolderSettings({ t, reporter, surface, catalog, sync }: FolderSettingsDeps) {
  const { runAction, notify, notifyError, whenIdle } = reporter;
  const { ask } = surface;
  const { folderCatalog, folderError, refreshFolders } = catalog;
  const { placement, scanSelectedToolsOnly, adoptSettings } = sync;
  const [draft, setDraft] = useState<Draft>({});
  const [picks, setPicks] = useState<ReadonlySet<string>>(NO_PICKS);

  /** Run one save; `write` answers the settings it left, or null when it found nothing to save. */
  const save = useCallback(
    async (change: Draft, write: () => Promise<AppSettings | null>): Promise<boolean> => {
      const saved = await runAction(
        { label: t("lifecycle.verbs.harnessSettings"), activity: t("activity.savingHarnesses") },
        async (action) => {
          setDraft(change);
          try {
            const settings = await write();
            await refreshFolders();
            if (!settings) return action.fail(null);
            adoptSettings(settings);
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
    [adoptSettings, refreshFolders, runAction, t],
  );

  /**
   * Read the cards as the pane opens, or again after a read failed; the settings too
   * when the app's startup could not.
   */
  const settingsKnown = placement !== null;
  const load = useCallback(async (): Promise<void> => {
    await refreshFolders();
    if (settingsKnown) return;
    try {
      adoptSettings(await invokeTauri("getSettings"));
    } catch (err) {
      notifyError(err);
    }
  }, [adoptSettings, notifyError, refreshFolders, settingsKnown]);

  const corrupt = folderCatalog?.selection === "corrupt";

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
        const { selection, folders } = await invokeTauri("getGlobalFolders");
        if (selection === "corrupt") {
          notify("warning", t("errors.settingCorruptStartup"));
          return null;
        }
        const others = folders.filter((card) => card.on && card.key !== key).map((card) => card.key);
        return invokeTauri("saveFolderSelection", on ? [...others, key] : others);
      });
    },
    [corrupt, notify, save, t],
  );

  const setPreferShared = useCallback(
    async (on: boolean): Promise<void> => {
      if (on) {
        await save({ preferShared: true }, () => invokeTauri("saveSharedFolderPreference", { preference: "on" }));
        return;
      }
      let unticked: readonly string[] = [];
      for (;;) {
        const current = await refreshFolders();
        // The pane says why they could not be read.
        if (!current) return;
        const choices = current.own_folder_choices;
        if (choices.length > 0) {
          const answer = await ask({ kind: "ownFolders", choices, unticked });
          if (typeof answer === "string" || !(await whenIdle())) return;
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
        if (!changed) return;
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
