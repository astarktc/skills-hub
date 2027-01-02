import { memo } from "react";
import type { TFunction } from "i18next";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import type { LayerOf } from "../../hooks/useSurfaceState";
import type { RedeployPreview } from "../skills/types";
import { redeployOfferCopy } from "../../lib/redeployPresentation";

type RedeployOfferDialogProps = {
  /** The offered layer (`surface.layer("redeployOffer")`), or null while closed. */
  layer: LayerOf<"redeployOffer"> | null;
  labelOf: (toolId: string) => string;
  /** Move now: the redeploy runs under the lifecycle, for the work `shown` here. */
  onAccept: (shown: RedeployPreview) => void;
  /** Not now (Cancel, Escape, an outside press), for the work `shown` here: nothing moves; the Harnesses pane keeps the line. */
  onDecline: (shown: RedeployPreview) => void;
  t: TFunction;
};

/**
 * The launch check's offer (round 20 #108): what is left to do, in the words
 * `redeployOfferCopy` gives each kind of it — Deployments that move, naming
 * their harnesses, records that change with nothing moved, and old copies an
 * earlier move still owes. Offered once through
 * `offerDialog` (it waits for the stack to empty), and again when a run was
 * refused because the work changed (`useRedeploy`); the preview's counts are
 * the backend's.
 */
const RedeployOfferDialog = ({ layer, labelOf, onAccept, onDecline, t }: RedeployOfferDialogProps) => {
  const preview = layer?.preview ?? null;
  const copy = preview ? redeployOfferCopy(preview, labelOf, t) : null;
  return (
    <ConfirmDialog
      open={layer !== null}
      title={copy?.title ?? null}
      confirmLabel={copy?.confirm ?? t("redeploy.action.moves")}
      cancelLabel={t("redeploy.offer.cancel")}
      onConfirm={() => {
        if (preview) onAccept(preview);
      }}
      onCancel={() => {
        if (preview) onDecline(preview);
      }}
      confirmDisabled={!layer}
    >
      {copy ? (
        <div className="flex flex-col gap-2">
          {copy.body.map((paragraph) => (
            <p key={paragraph} className="m-0">
              {paragraph}
            </p>
          ))}
        </div>
      ) : null}
    </ConfirmDialog>
  );
};

export default memo(RedeployOfferDialog);
