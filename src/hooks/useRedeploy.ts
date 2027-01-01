import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type {
  RedeployAnswer,
  RedeployPreview,
  RedeployProgress,
  RedeployResultDto,
} from "../components/skills/types";
import { createProgressChannel } from "../lib/platform";
import {
  mergeRedeployRetry,
  redeployAnswers,
  redeployAskRows,
  type OverwriteChoice,
} from "../lib/overwriteAsk";
import { redeployOfferDeclinedPreference } from "../lib/preferences";
import { redeployLineCopy, redeployWork } from "../lib/redeployPresentation";
import { redeployOutcome } from "../lib/reportOutcome";
import { invokeTauri, isTauri } from "../lib/tauri";
import type { SkillLibrary } from "./useSkillLibrary";
import type { StatusReporter, TranslateFn } from "./useStatusReporter";
import type { AskAnswer, RowChoices, SurfaceState } from "./useSurfaceState";

export type RedeployDeps = {
  t: TranslateFn;
  reporter: Pick<
    StatusReporter,
    "runAction" | "reportProgress" | "applyOutcome" | "notifyError" | "setActionMessage" | "whenIdle"
  >;
  /** The launch offer (`offerDialog`), its dismissal and the one overwrite ask. */
  surface: Pick<SurfaceState, "ask" | "offerDialog" | "dismissDialog">;
  /** The skills world: the redeploy answers the catalog it settled. */
  library: Pick<SkillLibrary, "replaceCatalog" | "loadManagedSkills">;
  /** The Tool catalog's labels, for the ask's rows and the report. */
  toolLabelById: Readonly<Record<string, string>>;
  /** Project names by id, for the report. */
  projectLabelById: Readonly<Record<string, string>>;
  /**
   * The project world's re-read (`useProjectState.reloadViews`): the redeploy
   * moves project Deployments and answers no project view.
   */
  reloadProjectViews: () => Promise<void>;
};

/**
 * The work a preview describes, as the offer's "declined" memory spells it:
 * an offer is raised again only for different work (a later correction), and
 * never twice for the same.
 */
export function redeployOfferSignature(preview: RedeployPreview): string {
  return JSON.stringify([
    preview.global.moves,
    preview.global.records,
    preview.projects.moves,
    preview.projects.records,
    preview.harness_entries,
    preview.journal,
    [...preview.harnesses].sort(),
    [...preview.record_harnesses].sort(),
  ]);
}

/** The per-row choices an overwrite ask settled with. */
function choicesOf(answer: AskAnswer | RowChoices, rowCount: number): readonly OverwriteChoice[] | null {
  if (answer === "dismissed") return null;
  if (answer === "confirmed") return Array<OverwriteChoice>(rowCount).fill("overwrite");
  if (answer === "declined") return Array<OverwriteChoice>(rowCount).fill("keep");
  return answer.choices;
}

/**
 * The redeploy (round 20 #108), as the app shows it: the launch check, the
 * offer, the run and the Harnesses pane's "Move N Deployments" line.
 *
 * - **Launch check** (once per app): the backend finished the journal at
 *   startup; `getRedeployLaunchCheck` hands out that report (once — folded
 *   as a background run) and the preview. When the preview has work the
 *   operator has not already declined, the offer is raised once through
 *   `offerDialog` (it waits for the stack to empty).
 * - **Accept** waits for the startup reads to settle (`whenIdle`), then
 *   runs the mutation under `runAction` (header progress, no
 *   Cancel). Its report's folders in a move's way and edited copies are asked
 *   in **one** overwrite ask, answered per row; the answers go back in a
 *   second run (`redeployAnswers`) whose report is merged into the first
 *   (`mergeRedeployRetry`) and folded once (`redeployOutcome`). A dismissed
 *   ask sends nothing. The catalog and the preview are replaced from the
 *   command's own answer; a run that throws re-reads the catalog. The project
 *   world re-reads its views after a run either way: it moved, or may have
 *   moved, project Deployments too.
 * - **Decline** remembers the declined work (`redeployOfferSignature`), and
 *   the line keeps it reachable: `line` is the preview's work in words.
 * - **Refresh** re-reads the preview when the Harnesses pane opens: work that
 *   appeared since launch (a project folder back in place) shows without a
 *   restart. A read, so it waits for a running action and never offers.
 */
export function useRedeploy({
  t,
  reporter,
  surface,
  library,
  toolLabelById,
  projectLabelById,
  reloadProjectViews,
}: RedeployDeps) {
  const { runAction, reportProgress, applyOutcome, notifyError, setActionMessage, whenIdle } = reporter;
  const { ask, offerDialog, dismissDialog } = surface;
  const { replaceCatalog, loadManagedSkills } = library;
  const [preview, setPreview] = useState<RedeployPreview | null>(null);

  /** Read the preview; the journal finish's report, handed out once, is recorded whoever reads it. */
  const readCheck = useCallback(async () => {
    const check = await invokeTauri("getRedeployLaunchCheck");
    if (check.finished) {
      await applyOutcome(redeployOutcome(check.finished, { t, toolLabelById, projectLabelById }, { resumed: true }), {
        background: { label: t("redeploy.resumedLabel") },
      });
    }
    setPreview(check.preview);
    return check;
  }, [applyOutcome, projectLabelById, t, toolLabelById]);
  // The latest reader: the pane's refresh is one per opening, not one per label change.
  const readCheckRef = useRef(readCheck);
  useLayoutEffect(() => {
    readCheckRef.current = readCheck;
  });
  const refresh = useCallback(async () => {
    await runAction({ read: true, label: t("redeploy.checking") }, () => readCheckRef.current());
  }, [runAction, t]);

  const launchCheck = useCallback(async () => {
    const check = await readCheck();
    if (
      redeployWork(check.preview).total > 0 &&
      redeployOfferDeclinedPreference.read() !== redeployOfferSignature(check.preview)
    ) {
      offerDialog({ kind: "redeployOffer", preview: check.preview });
    }
  }, [offerDialog, readCheck]);

  // Once per app (a ref, so StrictMode's second effect run checks nothing).
  const checked = useRef(false);
  useEffect(() => {
    if (!isTauri || checked.current) return;
    checked.current = true;
    launchCheck().catch(notifyError);
  }, [launchCheck, notifyError]);

  const run = useCallback(async () => {
    await runAction({ label: t("redeploy.label"), activity: t("redeploy.activity") }, async () => {
      const channel = await createProgressChannel<RedeployProgress>((progress) =>
        reportProgress({
          done: progress.done,
          total: progress.total,
          message: t("redeploy.step", { name: progress.name }),
        }),
      );
      const redeploy = async (answers: RedeployAnswer[]): Promise<RedeployResultDto> => {
        try {
          return await invokeTauri("redeployDeployments", answers, channel);
        } catch (err) {
          // It may have failed after some moves: re-read, never assume.
          await Promise.all([loadManagedSkills(), reloadProjectViews()]);
          await invokeTauri("getRedeployLaunchCheck").then(
            (check) => setPreview(check.preview),
            () => {},
          );
          throw err;
        }
      };
      let latest: RedeployResultDto = await redeploy([]);
      let report = latest.report;
      const rows = redeployAskRows(report, toolLabelById, projectLabelById);
      if (rows.length > 0) {
        setActionMessage(t("overwrite.waiting"));
        const choices = choicesOf(await ask({ kind: "overwrite", rows }), rows.length);
        if (choices) {
          latest = await redeploy(redeployAnswers(rows, choices));
          report = mergeRedeployRetry(report, latest.report);
        }
      }
      replaceCatalog(latest.skills);
      setPreview(latest.preview);
      await reloadProjectViews();
      await applyOutcome(redeployOutcome(report, { t, toolLabelById, projectLabelById }));
    });
  }, [
    applyOutcome,
    ask,
    loadManagedSkills,
    projectLabelById,
    reloadProjectViews,
    replaceCatalog,
    reportProgress,
    runAction,
    setActionMessage,
    t,
    toolLabelById,
  ]);

  /**
   * The offer's Move now: close it, then run — once the startup reads (the
   * harness scan, the import plan) have settled, so the answer is never
   * refused by a read the operator did not start.
   */
  const acceptOffer = useCallback(async () => {
    dismissDialog("redeployOffer");
    if (!(await whenIdle())) return;
    await run();
  }, [dismissDialog, run, whenIdle]);

  /** The offer's Not now: remember the declined work; the line keeps it. */
  const declineOffer = useCallback(() => {
    if (preview) redeployOfferDeclinedPreference.write(redeployOfferSignature(preview));
    dismissDialog("redeployOffer");
  }, [dismissDialog, preview]);

  const line = useMemo(() => redeployLineCopy(preview, t), [preview, t]);

  return {
    preview,
    /** The Harnesses pane's line: the work left, in words; null when there is none. */
    line,
    refresh,
    run,
    acceptOffer,
    declineOffer,
  };
}

export type Redeploy = ReturnType<typeof useRedeploy>;
