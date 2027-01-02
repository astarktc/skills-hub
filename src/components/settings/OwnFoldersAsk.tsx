import { memo, useState } from "react";
import type { TFunction } from "i18next";
import { Badge } from "@/components/ui/badge";
import { Checkbox } from "@/components/ui/checkbox";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { Field, FieldDescription, FieldLabel, FieldLegend, FieldSet } from "@/components/ui/field";
import type { PendingAsk } from "../../hooks/useSurfaceState";
import { ownFolderGroups } from "../../lib/folderPresentation";

type OwnFoldersAskProps = {
  /** The one pending own-folders ask (`surface.pendingAsk("ownFolders")`). */
  pending: PendingAsk<"ownFolders"> | null;
  labelOf: (toolId: string) => string;
  t: TFunction;
};

/**
 * Turning the shared-folder preference off (round 20 Q30): every detected harness a
 * folder that is on serves, all ticked, by the folder that would serve it. Several can
 * have the same one, which is on while any of them is ticked; then nobody who reads it
 * is kept out, and the group says so. Confirm answers what was unticked; Cancel, Escape
 * or an outside press answer `declined` and the preference stays on. An ask layer above
 * the Settings dialog: focus returns to the preference's switch.
 */
const OwnFoldersAsk = ({ pending, labelOf, t }: OwnFoldersAskProps) => {
  const [shown, setShown] = useState<number | null>(null);
  const [unticked, setUnticked] = useState<ReadonlySet<string>>(() => new Set());
  // Each ask starts from its own ticks; the dialog itself stays mounted (focus return).
  if (pending && pending.askId !== shown) {
    setShown(pending.askId);
    setUnticked(new Set(pending.unticked));
  }
  const tick = (harness: string, on: boolean) =>
    setUnticked((current) => {
      const next = new Set(current);
      if (on) next.delete(harness);
      else next.add(harness);
      return next;
    });
  const groups = pending ? ownFolderGroups(pending.choices, unticked) : [];
  return (
    <ConfirmDialog
      open={pending !== null}
      size="lg"
      title={t("settingsDialog.folders.ownAsk.title")}
      confirmLabel={t("settingsDialog.folders.ownAsk.confirm")}
      cancelLabel={t("settingsDialog.folders.ownAsk.cancel")}
      onConfirm={() => pending?.answer({ unticked: [...unticked] })}
      onCancel={() => pending?.answer("declined")}
      confirmDisabled={!pending}
    >
      <p className="m-0">
        {t("settingsDialog.folders.ownAsk.body")} {t("settingsDialog.folders.ownAsk.future")}
      </p>
      <ul className="m-0 flex list-none flex-col divide-y divide-border rounded-lg border border-border p-0">
        {groups.map((group) => (
          <li key={group.folder} data-own-folder={group.folder} className="px-3 py-2.5">
            <FieldSet aria-describedby={group.harnesses.length > 1 ? `own-folder-${group.folder}` : undefined}>
              <FieldLegend>
                <span className="flex items-center gap-2">
                  <span className="font-mono text-xs">{group.path}</span>
                  <Badge variant={group.on ? "soft" : "outline"} tone="neutral">
                    {group.on ? t("settingsDialog.folders.ownAsk.on") : t("settingsDialog.folders.ownAsk.off")}
                  </Badge>
                </span>
              </FieldLegend>
              <div className="flex flex-wrap gap-x-5 gap-y-2">
                {group.harnesses.map((harness) => (
                  <Field key={harness} className="flex-row items-center gap-2">
                    <Checkbox checked={!unticked.has(harness)} onCheckedChange={(on) => tick(harness, on)} />
                    <FieldLabel>{labelOf(harness)}</FieldLabel>
                  </Field>
                ))}
              </div>
              {group.harnesses.length > 1 ? (
                <FieldDescription id={`own-folder-${group.folder}`}>
                  {t("settingsDialog.folders.ownAsk.sharedOn")}
                </FieldDescription>
              ) : null}
            </FieldSet>
          </li>
        ))}
      </ul>
    </ConfirmDialog>
  );
};

export default memo(OwnFoldersAsk);
