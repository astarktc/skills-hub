import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { toCommandError } from "../commandError";
import type {
  RedeployPreview,
  RedeployProgress,
  RedeployRequest,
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
  /** The launch offer (`offerDialog`), a changed one (`pushDialog`), their dismissal and the one overwrite ask. */
  surface: Pick<SurfaceState, "ask" | "offerDialog" | "pushDialog" | "dismissDialog">;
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
 * - **A run does what its offer showed, or nothing.** It names the work of the
 *   preview on screen (`fingerprint`: the offer's, or the line's); when that is
 *   not the work there is any more the backend refuses it with nothing touched
 *   (`REDEPLOY_PREVIEW_CHANGED`). The preview is then read again and what there
 *   is now is offered, over whatever is open; it never runs by itself.
 * - **Accept** waits for the startup reads to settle (`whenIdle`), then
 *   runs the mutation under `runAction` (header progress, no
 *   Cancel). Its report's folders in a move's way and edited copies are asked
 *   in **one** overwrite ask, answered per row; the answers go back in a
 *   second run (`redeployAnswers`), which does what they name and no more, and
 *   whose report is merged into the first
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
  const { ask, offerDialog, pushDialog, dismissDialog } = surface;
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

  const runOffer = useCallback(async (shown: RedeployPreview) => {
    await runAction({ label: t("redeploy.label"), activity: t("redeploy.activity") }, async (action) => {
      const channel = await createProgressChannel<RedeployProgress>((progress) =>
        reportProgress({
          done: progress.done,
          total: progress.total,
          message: t("redeploy.step", { name: progress.name }),
        }),
      );
      const redeploy = async (request: RedeployRequest): Promise<RedeployResultDto | null> => {
        try {
          return await invokeTauri("redeployDeployments", request, channel);
        } catch (err) {
          if (toCommandError(err).code === "REDEPLOY_PREVIEW_CHANGED") {
            notifyError(err);
            const { preview: now } = await readCheckRef.current();
            if (redeployWork(now).total > 0) pushDialog({ kind: "redeployOffer", preview: now });
            return null;
          }
          // It may have failed after some moves: re-read, never assume.
          await Promise.all([loadManagedSkills(), reloadProjectViews()]);
          await invokeTauri("getRedeployLaunchCheck").then(
            (check) => setPreview(check.preview),
            () => {},
          );
          throw err;
        }
      };
      let latest = await redeploy({ request: "offered", fingerprint: shown.fingerprint });
      if (!latest) return action.fail(null);
      let report = latest.report;
      const rows = redeployAskRows(report, toolLabelById, projectLabelById);
      if (rows.length > 0) {
        setActionMessage(t("overwrite.waiting"));
        const choices = choicesOf(await ask({ kind: "overwrite", rows }), rows.length);
        if (choices) {
          latest = await redeploy({ request: "answered", answers: redeployAnswers(rows, choices) });
          if (!latest) return action.fail(null);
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
    notifyError,
    projectLabelById,
    pushDialog,
    reloadProjectViews,
    replaceCatalog,
    reportProgress,
    runAction,
    setActionMessage,
    t,
    toolLabelById,
  ]);

  /** The line's button: the work the line states. */
  const run = useCallback(async () => {
    if (preview) await runOffer(preview);
  }, [preview, runOffer]);

  /**
   * The offer's Move now: close it, then run what it `shown` — once the startup
   * reads (the harness scan, the import plan) have settled, so the answer is never
   * refused by a read the operator did not start.
   */
  const acceptOffer = useCallback(
    async (shown: RedeployPreview) => {
      dismissDialog("redeployOffer");
      if (!(await whenIdle())) return;
      await runOffer(shown);
    },
    [dismissDialog, runOffer, whenIdle],
  );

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
