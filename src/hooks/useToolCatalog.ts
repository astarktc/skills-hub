import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toCommandError } from "../commandError";
import type { CommandError, GlobalFolderCatalog, ToolOption, ToolStatusDto } from "../components/skills/types";
import { invokeTauri, isTauri } from "../lib/tauri";
import type { TranslateFn } from "./useStatusReporter";

/**
 * Harness keys the registry retired (Clawdbot and MoltBot are OpenClaw now). No
 * catalog lists them; the redeploy's preview and report name the rows still
 * stored under them, so only their labels stay.
 */
const RETIRED_HARNESSES = ["clawdbot", "moltbot"] as const;

/**
 * The Tool catalog (CONTEXT term): which AI tools Skills Hub knows, which
 * are installed, what each is called, and which share a skills dir. Read by
 * sync orchestration, the skill library, the Add flow and the project world.
 * It holds no target set and no sync policy — those are the sync world's.
 *
 * Two lists, as the backend defines them: the **global** tool status
 * (`getToolStatus`, whose startup read records detection and is the one that
 * answers `newly_installed`; re-read with the folder cards, recording nothing) and the
 * **project** tool status (`getProjectToolStatus`, the project-scoped tool
 * entries), loaded on demand and re-read whenever the project world asks,
 * so a tool installed meanwhile shows up in its configuration dialog.
 *
 * And the global **folder cards** (`getGlobalFolders`): one per Deployment
 * folder, with who sees it, as the backend resolves them. Settings → Harnesses
 * reads them as it opens and after every save (`refreshFolders`), always with
 * the global tool status: a save can change which folder serves a harness
 * (`ToolInfoDto.folder_key`), and both have to say the same.
 */
export function useToolCatalog({ t }: { t: TranslateFn }) {
  const [toolStatus, setToolStatus] = useState<ToolStatusDto | null>(null);
  const [projectToolStatus, setProjectToolStatus] =
    useState<ToolStatusDto | null>(null);
  const [folderCatalog, setFolderCatalog] = useState<GlobalFolderCatalog | null>(null);
  /** Why the last read of the cards failed; they are then not shown, never shown stale. */
  const [folderError, setFolderError] = useState<CommandError | null>(null);
  /** The latest re-read whose answer is shown; 0 while that is the startup read's. */
  const shownRefresh = useRef(0);
  /** What the startup read announced: no later read names them again. */
  const newlyInstalled = useRef<string[]>([]);
  /** Whether that read has answered: until it has, `newly_installed` being empty says nothing. */
  const [detectionRead, setDetectionRead] = useState(false);
  /**
   * Whether the saved folder selection can be read, by the latest answer about it: of a
   * read of the folders, or of a save. It holds while later reads fail.
   */
  const [selectionUnreadable, setSelectionUnreadable] = useState(false);

  // The startup read happens once per catalog: the call records detection,
  // so a second read (StrictMode runs a mount effect twice in development)
  // would answer `newly_installed: []` and hide the New harnesses dialog
  // (#90). Both effect runs await the one read.
  const startupRead = useRef<Promise<ToolStatusDto> | null>(null);
  useEffect(() => {
    if (!isTauri) return;
    startupRead.current ??= invokeTauri("getToolStatus", true);
    const read = startupRead.current;
    void (async () => {
      try {
        const first = await read;
        newlyInstalled.current = first.newly_installed;
        setDetectionRead(true);
        // A re-read that settled first is the newer one.
        if (shownRefresh.current === 0) setToolStatus(first);
        else setToolStatus((current) => current && { ...current, newly_installed: first.newly_installed });
      } catch (err) {
        // Non-fatal; the app still works without detection.
        console.warn(err);
      }
    })();
  }, []);

  const toolInfos = useMemo(() => toolStatus?.tools ?? [], [toolStatus]);

  /**
   * Every known tool, labelled (i18n label when present, else the backend's),
   * with the Deployment folder serving it (`ToolInfoDto.folder_key`).
   */
  const tools: ToolOption[] = useMemo(
    () =>
      toolInfos.map((info) => ({
        id: info.key,
        label: t(`tools.${info.key}`, { defaultValue: info.label }),
        folder: info.folder_key,
      })),
    [t, toolInfos],
  );

  /**
   * Harness key → the global Deployment folder serving it: its Deployment
   * rows are keyed by that folder (`ToolInfoDto.folder_key`, the backend's
   * answer — never derived from a path). A key the catalog does not list (a
   * folder key itself, or a row of an unknown Tool) stands for itself.
   */
  const folderOf = useCallback(
    (key: string) => toolInfos.find((info) => info.key === key)?.folder_key ?? key,
    [toolInfos],
  );

  /**
   * Tool key → display label, over the global and the project entries and the
   * reader-only harnesses listed under them (a cross-read warning can name one),
   * and the retired harnesses a stored row may still name until it is moved.
   */
  const toolLabelById = useMemo(() => {
    const out: Record<string, string> = {};
    for (const key of RETIRED_HARNESSES) out[key] = t(`tools.${key}`);
    for (const info of projectToolStatus?.tools ?? [])
      out[info.key] = t(`tools.${info.key}`, { defaultValue: info.label });
    for (const reader of toolInfos.flatMap((info) => info.readers))
      out[reader.key] = t(`tools.${reader.key}`, { defaultValue: reader.label });
    for (const tool of tools) out[tool.id] = tool.label;
    return out;
  }, [projectToolStatus, t, toolInfos, tools]);

  const installedToolIds = useMemo(
    () => toolStatus?.installed ?? [],
    [toolStatus],
  );
  const installedTools = useMemo(
    () => tools.filter((tool) => installedToolIds.includes(tool.id)),
    [tools, installedToolIds],
  );

  /**
   * Whether the global Deployment folder `folder` is reachable: some detected
   * harness of the catalog is served by it (`ToolInfoDto.folder_key` — never
   * a path), or it is the one that harness had of its own, named by its key,
   * where its Deployments are until they are moved (Rust
   * `Placement::folder_reachable`). A folder row is written through any of them,
   * so a mark standing for the folder reads detected when one is.
   */
  const isFolderDetected = useCallback(
    (folder: string) => installedTools.some((tool) => tool.folder === folder || tool.id === folder),
    [installedTools],
  );

  /**
   * toolId → every toolId sharing its skills dir (groups of two or more).
   * The backend owns the grouping (`ToolInfoDto.shared_with`); never
   * re-derive it from `skills_dir`.
   */
  const sharedToolIdsByToolId = useMemo(() => {
    const out: Record<string, string[]> = {};
    for (const info of toolInfos) {
      if (info.shared_with.length > 1) out[info.key] = info.shared_with;
    }
    return out;
  }, [toolInfos]);

  const lastAnswer = useRef(0);
  const shownAnswer = useRef(0);
  /**
   * Read the folders. Whether the selection can be read is shown as soon as they answer,
   * whatever else the caller waits for: no harness may be deployed to by default from
   * then on. An answer a later one, or a save, overtook shows nothing.
   */
  const readFolders = useCallback(async (): Promise<GlobalFolderCatalog> => {
    const read = ++lastAnswer.current;
    const folders = await invokeTauri("getGlobalFolders");
    if (read > shownAnswer.current) {
      shownAnswer.current = read;
      setSelectionUnreadable(folders.selection === "corrupt");
    }
    return folders;
  }, []);
  /** A save answered whether the selection can be read now: any read still on its way is older. */
  const settleSelection = useCallback((unreadable: boolean) => {
    shownAnswer.current = ++lastAnswer.current;
    setSelectionUnreadable(unreadable);
  }, []);

  /**
   * Re-read the folder cards and the global tool status, together. Answers the
   * cards, or null when either could not be read (`folderError` says why); never
   * rejects, and an answer a later read overtook shows nothing. Each half stands by
   * itself: a status that was read is shown though the cards were not, and one that
   * was not is **dropped** — what it said about which folder serves a harness may no
   * longer hold — until the pane, which says so, reads it again.
   */
  const lastRefresh = useRef(0);
  const refreshFolders = useCallback(async (): Promise<GlobalFolderCatalog | null> => {
    const refresh = ++lastRefresh.current;
    const [folders, status] = await Promise.allSettled([
      readFolders(),
      invokeTauri("getToolStatus", false),
    ]);
    const failed = [folders, status].find((read) => read.status === "rejected");
    const cards = !failed && folders.status === "fulfilled" ? folders.value : null;
    if (refresh > shownRefresh.current) {
      shownRefresh.current = refresh;
      setToolStatus(
        status.status === "fulfilled" ? { ...status.value, newly_installed: newlyInstalled.current } : null,
      );
      setFolderCatalog(cards);
      setFolderError(failed ? toCommandError(failed.reason) : null);
    }
    return cards;
  }, [readFolders]);

  /** Re-read the project tool entries; rejects when the read fails. */
  const loadProjectToolStatus = useCallback(async () => {
    const status = await invokeTauri("getProjectToolStatus");
    setProjectToolStatus(status);
    return status;
  }, []);

  return useMemo(
    () => ({
      toolStatus,
      tools,
      toolLabelById,
      installedToolIds,
      installedTools,
      sharedToolIdsByToolId,
      folderOf,
      isFolderDetected,
      folderCatalog,
      folderError,
      refreshFolders,
      readFolders,
      settleSelection,
      selectionUnreadable,
      detectionRead,
      projectToolStatus,
      loadProjectToolStatus,
    }),
    [
      detectionRead,
      readFolders,
      selectionUnreadable,
      settleSelection,
      folderCatalog,
      folderError,
      refreshFolders,
      folderOf,
      isFolderDetected,
      toolStatus,
      tools,
      toolLabelById,
      installedToolIds,
      installedTools,
      sharedToolIdsByToolId,
      projectToolStatus,
      loadProjectToolStatus,
    ],
  );
}

export type ToolCatalog = ReturnType<typeof useToolCatalog>;
