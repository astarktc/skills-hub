import { useCallback, useEffect, useRef, useState } from "react";
import type {
  AppSettings,
  LibraryMoveProgress,
  LibraryMoveResultDto,
  SettingUpdate,
  SettingsBounds,
} from "../components/skills/types";
import { createProgressChannel, pickFolder, setZoom } from "../lib/platform";
import { gitCacheCleanOutcome, libraryMoveOutcome } from "../lib/reportOutcome";
import { invokeTauri, isTauri } from "../lib/tauri";
import type { ProjectState } from "../components/projects/useProjectState";
import type { SkillLibrary } from "./useSkillLibrary";
import type { StatusReporter, TranslateFn } from "./useStatusReporter";
import type { SurfaceState } from "./useSurfaceState";
import { themePreference as storedThemePreference } from "../lib/preferences";

const ZOOM_PRESETS = [0.75, 1, 1.1, 1.25, 1.5, 1.75, 2];

/**
 * What the settings panel shows for the one render before `get_settings`
 * resolves. Deliberately a restatement of the backend defaults
 * (`core/settings.rs`) and not a second source of truth: the snapshot is
 * adopted wholesale on mount, so any drift here is visible for a single frame
 * and never reaches a write. Shipping the backend's defaults over the wire
 * instead would add a field the frontend must still have a placeholder for.
 */
const PRE_LOAD_PLACEHOLDERS: {
  zoomLevel: number;
  gitCacheCleanupDays: number;
  gitCacheTtlSecs: number;
} = {
  zoomLevel: 1.0,
  gitCacheCleanupDays: 30,
  gitCacheTtlSecs: 60,
};

export type SettingsStateDeps = {
  t: TranslateFn;
  reporter: Pick<
    StatusReporter,
    | "notifyError"
    | "notify"
    | "runAction"
    | "reportProgress"
    | "applyOutcome"
  >;
  /** The surface module: Move Library folder's confirmation. */
  surface: Pick<SurfaceState, "ask">;
  /**
   * The skills world: the move answers the catalog it settled (`{ report,
   * skills }`); a move that throws is reconciled by re-reading it.
   */
  library: Pick<SkillLibrary, "replaceCatalog" | "loadManagedSkills">;
  /**
   * The project world: the move re-points every project link and answers no
   * project view, so once it settles — resolved or thrown — the world
   * re-reads what it shows.
   */
  projects: Pick<ProjectState, "reloadViews">;
};

/** The header progress line of each Move Library folder phase. */
const MOVE_PHASE_KEY: Record<LibraryMoveProgress["phase"], string> = {
  copying: "libraryMove.phase.copying",
  relinking: "libraryMove.phase.relinking",
  cleaning: "libraryMove.phase.cleaning",
};

/** Clamp into an inclusive `{min,max}` bound; passes through when unknown. */
function clampTo(
  value: number,
  bound: { min: number; max: number } | undefined,
): number {
  if (!bound) return value;
  return Math.max(bound.min, Math.min(value, bound.max));
}

/**
 * Settings world: theme, zoom (including the Cmd/Ctrl +/- hotkeys), central
 * repo storage path, git cache knobs, and the GitHub token. Loads the whole
 * backend settings snapshot once on mount (`get_settings`) and writes each
 * change through `update_setting`, adopting the effective values (and
 * bounds) the backend returns rather than the requested ones.
 */
export function useSettingsState({
  t,
  reporter,
  surface,
  library,
  projects,
}: SettingsStateDeps) {
  const { notifyError, notify, runAction, reportProgress, applyOutcome } = reporter;
  const { ask } = surface;
  const { replaceCatalog, loadManagedSkills } = library;
  const { reloadViews } = projects;
  const [themePreference, setThemePreference] = useState<
    "system" | "light" | "dark"
  >(() => storedThemePreference.read());
  // Seeded from the media query (not a "light" placeholder) so the first
  // effect run writes the same theme the pre-paint script in index.html set.
  const [systemTheme, setSystemTheme] = useState<"light" | "dark">(() =>
    typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-color-scheme: dark)").matches
      ? "dark"
      : "light",
  );
  // The one resolved theme. This hook is its single writer on <html>
  // (data-theme + color-scheme) and returns it for the rare JS consumer that
  // needs the value as data (ADR-0006 §4); styling reads tokens instead.
  const resolvedTheme: "light" | "dark" =
    themePreference === "system" ? systemTheme : themePreference;
  const [zoomLevel, setZoomLevel] = useState(PRE_LOAD_PLACEHOLDERS.zoomLevel);
  const [storagePath, setStoragePath] = useState<string>(t("notAvailable"));
  const [gitCacheCleanupDays, setGitCacheCleanupDays] = useState<number>(
    PRE_LOAD_PLACEHOLDERS.gitCacheCleanupDays,
  );
  const [gitCacheTtlSecs, setGitCacheTtlSecs] = useState<number>(
    PRE_LOAD_PLACEHOLDERS.gitCacheTtlSecs,
  );
  // Presence only: the secret lives in the OS keychain and never crosses
  // the wire back to the frontend. `null` = the keychain could not be read
  // (unknown, not absent).
  const [githubTokenSet, setGithubTokenSet] = useState<boolean | null>(false);
  // The write-only Save input. Held here (not in the page) so the
  // single-flight rule below owns it and is testable without rendering.
  const [githubTokenDraft, setGithubTokenDraft] = useState("");
  // One token mutation at a time: keychain calls can wait on an OS prompt,
  // and overlapping Save/Remove would race their presence echoes. The ref
  // gates synchronously; the state drives the disabled UI.
  const githubTokenInFlight = useRef(false);
  const [githubTokenPending, setGithubTokenPending] = useState(false);
  // Clamp bounds come from the backend snapshot; null until loaded.
  const [bounds, setBounds] = useState<SettingsBounds | null>(null);

  /** Adopt a whole snapshot. Only the mount load may do this — see `writeSetting`. */
  const adoptSettings = useCallback((next: AppSettings) => {
    setStoragePath(next.central_repo_path);
    setGitCacheCleanupDays(next.git_cache_cleanup_days);
    setGitCacheTtlSecs(next.git_cache_ttl_secs);
    setGithubTokenSet(next.github_token_set);
    setZoomLevel(next.ui_zoom_level);
    setBounds(next.bounds);
  }, []);

  /**
   * Write one setting and adopt the backend's echo of *that field only* (plus
   * the bounds, which are constants).
   *
   * Writes are independent and can overlap — a token Save can wait on a
   * keychain prompt while a cache knob is edited, and the zoom hotkey fires
   * unprompted. Adopting the whole snapshot here would replay this response's
   * now-stale values for the other fields over newer local edits. The echo is
   * still adopted rather than the requested value, because the backend clamps.
   */
  const writeSetting = useCallback(
    async (update: SettingUpdate) => {
      const next = await invokeTauri("updateSetting", update);
      setBounds(next.bounds);
      switch (update.key) {
        case "git_cache_cleanup_days":
          setGitCacheCleanupDays(next.git_cache_cleanup_days);
          break;
        case "git_cache_ttl_secs":
          setGitCacheTtlSecs(next.git_cache_ttl_secs);
          break;
        case "github_token":
          setGithubTokenSet(next.github_token_set);
          break;
        case "ui_zoom_level":
          setZoomLevel(next.ui_zoom_level);
          break;
        default:
          // auto_sync_enabled / scan_selected_tools_only are owned by other worlds.
          break;
      }
      return next;
    },
    [],
  );

  useEffect(() => {
    if (typeof window === "undefined") return;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const update = () => {
      setSystemTheme(media.matches ? "dark" : "light");
    };
    update();
    if (media.addEventListener) {
      media.addEventListener("change", update);
    } else {
      media.addListener(update);
    }
    return () => {
      if (media.removeEventListener) {
        media.removeEventListener("change", update);
      } else {
        media.removeListener(update);
      }
    };
  }, []);

  useEffect(() => {
    if (typeof document === "undefined") return;
    document.documentElement.dataset.theme = resolvedTheme;
    document.documentElement.style.colorScheme = resolvedTheme;
    storedThemePreference.write(themePreference);
  }, [resolvedTheme, themePreference]);

  useEffect(() => {
    if (!isTauri) return;
    invokeTauri("getSettings")
      .then(adoptSettings)
      .catch((err) => {
        notifyError(err);
      });
  }, [adoptSettings, notifyError]);

  /**
   * A Library move a crash interrupted is finished by a resume (at startup,
   * or first thing by the next move) that nobody watched: take its report —
   * the backend hands it out once — and record it as one run, toasting only
   * when it left something to act on.
   */
  const takeResumedMove = useCallback(async () => {
    const report = await invokeTauri("takeResumedLibraryMove");
    if (!report) return;
    await applyOutcome(libraryMoveOutcome(report, { t }, { resumed: true }), {
      background: { label: t("libraryMove.resumedLabel") },
    });
  }, [applyOutcome, t]);

  // Once per app (a ref, so StrictMode's second effect run takes nothing).
  const resumedTaken = useRef(false);
  useEffect(() => {
    if (!isTauri || resumedTaken.current) return;
    resumedTaken.current = true;
    takeResumedMove().catch(notifyError);
  }, [notifyError, takeResumedMove]);

  useEffect(() => {
    if (!isTauri) return;
    const handler = (e: KeyboardEvent) => {
      const zoomIn =
        (e.ctrlKey || e.metaKey) && (e.key === "=" || e.key === "+");
      const zoomOut = (e.ctrlKey || e.metaKey) && e.key === "-";
      if (!zoomIn && !zoomOut) return;
      e.preventDefault();
      setZoomLevel((prev) => {
        const idx = ZOOM_PRESETS.indexOf(prev);
        const curIdx =
          idx >= 0 ? idx : ZOOM_PRESETS.findIndex((p) => p >= prev);
        const nextIdx = zoomIn
          ? Math.min((curIdx >= 0 ? curIdx : 0) + 1, ZOOM_PRESETS.length - 1)
          : Math.max((curIdx >= 0 ? curIdx : ZOOM_PRESETS.length - 1) - 1, 0);
        const next = ZOOM_PRESETS[nextIdx];
        setZoom(next).catch(() => {});
        writeSetting({ key: "ui_zoom_level", value: next }).catch(() => {});
        return next;
      });
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [writeSetting]);

  /**
   * Browse… → Move Library folder (round 20 #03). The folder pick stays
   * outside the lifecycle (a pick changes nothing); the backend's preview is
   * a read under it (it waits its turn, refuses a destination it would
   * refuse, and states the confirmation's facts — counts and the cloud-sync
   * warning; the frontend reads no paths). The confirmation asks; only a
   * confirmed answer runs the move, a mutation under `runAction` (refused
   * while another runs, header progress, no Cancel — the move is not
   * cancellable). The skills world replaces its catalog and this world its
   * displayed folder from the command's own response; the report is folded
   * once, by `libraryMoveOutcome`. A move that throws may have failed after
   * its switch, so both are re-read instead (`getSettings`,
   * `loadManagedSkills`); resolved or thrown, the project world re-reads its
   * views (a failed project re-link is `error` in the database), and a
   * resume the move ran first is taken and recorded as its own run.
   */
  const handlePickStoragePath = useCallback(async () => {
    let selected: string | undefined;
    try {
      [selected] = await pickFolder({ title: t("selectStoragePath") });
    } catch (err) {
      notifyError(err);
      return;
    }
    if (!selected) return;
    const destination = selected;
    const preview = await runAction(
      { read: true, label: t("libraryMove.label") },
      () => invokeTauri("previewLibraryMove", destination),
    );
    if (!preview) return;
    if ((await ask({ kind: "moveLibrary", preview })) !== "confirmed") return;
    await runAction(
      { label: t("libraryMove.label"), activity: t("libraryMove.activity") },
      async () => {
        const channel = await createProgressChannel<LibraryMoveProgress>((progress) =>
          reportProgress({
            done: progress.done,
            total: progress.total,
            message: t(MOVE_PHASE_KEY[progress.phase], { name: progress.name }),
          }),
        );
        let response: LibraryMoveResultDto;
        try {
          response = await invokeTauri("moveLibrary", preview.destination, channel);
        } catch (err) {
          // It may have failed after its switch: what is on screen is
          // re-read, never assumed (the thrown error is the report).
          await Promise.all([
            invokeTauri("getSettings").then(
              (next) => setStoragePath(next.central_repo_path),
              () => {},
            ),
            loadManagedSkills(),
          ]);
          throw err;
        } finally {
          await reloadViews();
          // A move that first finished an interrupted one: that one's report.
          await takeResumedMove().catch(() => {});
        }
        replaceCatalog(response.skills);
        setStoragePath(response.report.to);
        await applyOutcome(libraryMoveOutcome(response.report, { t }));
      },
    );
  }, [
    applyOutcome,
    ask,
    loadManagedSkills,
    notifyError,
    reloadViews,
    replaceCatalog,
    reportProgress,
    runAction,
    t,
    takeResumedMove,
  ]);

  const handleGitCacheCleanupDaysChange = useCallback(
    async (nextDays: number) => {
      const normalized = clampTo(nextDays, bounds?.git_cache_cleanup_days);
      setGitCacheCleanupDays(normalized);
      if (!isTauri) return;
      try {
        await writeSetting({
          key: "git_cache_cleanup_days",
          value: normalized,
        });
      } catch (err) {
        notifyError(err);
      }
    },
    [bounds, notifyError, writeSetting],
  );

  const handleGitCacheTtlSecsChange = useCallback(
    async (nextSecs: number) => {
      const normalized = clampTo(nextSecs, bounds?.git_cache_ttl_secs);
      setGitCacheTtlSecs(normalized);
      if (!isTauri) return;
      try {
        await writeSetting({ key: "git_cache_ttl_secs", value: normalized });
      } catch (err) {
        notifyError(err);
      }
    },
    [bounds, notifyError, writeSetting],
  );

  /**
   * Save (non-blank) or remove (blank) the token — single-flight: while one
   * mutation is pending, further Save/Remove calls are ignored (the page also
   * disables the input and buttons). Presence is adopted from the backend
   * echo, never assumed. A save clears the draft only when the echo confirms
   * the token and the draft is still the value that was sent. An echo that
   * cannot confirm the change (the keychain accepted the write but its read
   * came back unknown) is a warning, not a success, and keeps the draft.
   */
  const submitGithubToken = useCallback(
    async (value: string) => {
      if (!isTauri || githubTokenInFlight.current) return;
      githubTokenInFlight.current = true;
      setGithubTokenPending(true);
      try {
        const next = await writeSetting({ key: "github_token", value });
        const expected = value.trim() !== "";
        if (next.github_token_set !== expected) {
          notify(
            "warning",
            t("githubTokenUnconfirmedTitle"),
            t("githubTokenUnconfirmedMessage"),
          );
          return;
        }
        if (expected) {
          setGithubTokenDraft((current) => (current === value ? "" : current));
        }
      } catch (err) {
        notifyError(err);
      } finally {
        githubTokenInFlight.current = false;
        setGithubTokenPending(false);
      }
    },
    [notify, notifyError, t, writeSetting],
  );

  const handleGithubTokenSave = useCallback(async () => {
    if (githubTokenDraft.trim() === "") return;
    await submitGithubToken(githubTokenDraft);
  }, [githubTokenDraft, submitGithubToken]);

  const handleGithubTokenRemove = useCallback(
    () => submitGithubToken(""),
    [submitGithubToken],
  );

  /**
   * Clean Now (round 20 #04): a mutation under `runAction` — refused with the
   * running action's reason while another runs, never queued; not
   * cancellable. The backend skips (and counts) a cache entry an acquisition
   * is using; `gitCacheCleanOutcome` folds the counts into the one toast.
   */
  const handleClearGitCacheNow = useCallback(async () => {
    if (!isTauri) {
      notify("error", t("errors.notTauri"));
      return;
    }
    await runAction(
      { label: t("gitCacheClean.label"), activity: t("gitCacheClean.activity") },
      async () => {
        const cleanup = await invokeTauri("clearGitCacheNow");
        await applyOutcome(gitCacheCleanOutcome(cleanup, { t }));
      },
    );
  }, [applyOutcome, notify, runAction, t]);

  /** Reveal the backend log: partial forensics (backend-logged events) for earlier runs. */
  const handleOpenLogFolder = useCallback(async () => {
    if (!isTauri) {
      notify("error", t("errors.notTauri"));
      return;
    }
    try {
      await invokeTauri("openLogFolder");
    } catch (err) {
      notifyError(err);
    }
  }, [notify, notifyError, t]);

  const handleThemeChange = useCallback(
    (nextTheme: "system" | "light" | "dark") => {
      setThemePreference(nextTheme);
    },
    [],
  );

  const handleZoomLevelChange = useCallback(
    async (nextLevel: number) => {
      const normalized = clampTo(nextLevel, bounds?.ui_zoom_level);
      setZoomLevel(normalized);
      if (!isTauri) return;
      try {
        await setZoom(normalized);
        await writeSetting({ key: "ui_zoom_level", value: normalized });
      } catch {
        /* ignore -- zoom is best-effort */
      }
    },
    [bounds, writeSetting],
  );

  return {
    themePreference,
    resolvedTheme,
    zoomLevel,
    storagePath,
    gitCacheCleanupDays,
    gitCacheTtlSecs,
    githubTokenSet,
    githubTokenDraft,
    githubTokenPending,
    bounds,
    handlePickStoragePath,
    handleGitCacheCleanupDaysChange,
    handleGitCacheTtlSecsChange,
    handleGithubTokenDraftChange: setGithubTokenDraft,
    handleGithubTokenSave,
    handleGithubTokenRemove,
    handleClearGitCacheNow,
    handleOpenLogFolder,
    handleThemeChange,
    handleZoomLevelChange,
  };
}

export type SettingsState = ReturnType<typeof useSettingsState>;
