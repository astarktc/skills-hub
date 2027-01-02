import { useId, useRef, useState, type ReactNode, type RefObject } from "react";
import { ChevronRight, TriangleAlert } from "lucide-react";
import type { TFunction } from "i18next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Field, FieldDescription, FieldLabel, Label, Select } from "@/components/ui/field";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { describeCommandError } from "../../commandError";
import { useFocusHandover } from "../../hooks/useFocusHandover";
import type { FolderSettings } from "../../hooks/useFolderSettings";
import type { Redeploy } from "../../hooks/useRedeploy";
import {
  breakingFolders,
  folderGroups,
  folderTitle,
  preferredFolderOff,
  seenTwiceLines,
} from "../../lib/folderPresentation";
import type { FolderCard, ToolInfoDto, ToolStatusDto } from "../skills/types";
import { PaneHeader, SettingGroup, SettingRow } from "./PaneDialog";

type HarnessesPaneProps = {
  /** The folder settings: the cards, what each control shows, and its save. */
  folders: FolderSettings;
  /** The Tool catalog's global list: each harness's registry facts, for a card's details. */
  toolStatus: ToolStatusDto | null;
  labelOf: (toolId: string) => string;
  /** Whether something on this computer reaches the folder (the Tool catalog). */
  isFolderDetected: (folder: string) => boolean;
  autoDeployEnabled: boolean;
  /** Show the General pane (where Auto-deploy is switched). */
  onOpenGeneral: () => void;
  /** Why every mutation control here is held while an action runs (D19) — a save included — or null. */
  blockedReason: string | null;
  /**
   * The redeploy (round 20 #108): what is left to do, in words
   * (`redeployLineCopy`), and the run. A declined launch offer stays reachable
   * here. It is every pending move there is, never "apply what I just changed".
   */
  redeploy: { line: Redeploy["line"]; onRun: () => void };
  t: TFunction;
};

/**
 * Settings → Harnesses (round 20 ticket 12, prototype C with Q31): one **folder
 * card** per global Deployment folder, one switch per card. A harness sees every
 * folder it reads, so a switch per harness could not do what it says; a card is titled
 * by its folder and names who it serves, who can only read it there, and who else sees
 * it. Undetected harnesses sit in a closed group inside their card; a folder nothing
 * here is served by sits in the closed "Not detected" group at the end.
 *
 * What a harness does with a skill it finds in several of the folders that are on is
 * said once, in "Seen twice" — a card is amber only when one of them can't invoke such
 * a skill. Above the cards, the rule that decides which folder serves a harness: the
 * shared-folder preference (turning it off asks, `OwnFoldersAsk`) and the both-folders
 * choice. The Import scan scope is its own section: it decides what Import reviews.
 *
 * Every control saves for future Deployments and touches nothing deployed
 * (`useFolderSettings`).
 */
export function HarnessesPane({
  folders,
  toolStatus,
  labelOf,
  isFolderDetected,
  autoDeployEnabled,
  onOpenGeneral,
  blockedReason,
  redeploy,
  t,
}: HarnessesPaneProps) {
  const listId = useId();
  const { cards, repair } = folders;
  const groups = folderGroups(cards ?? [], isFolderDetected);
  const twice = seenTwiceLines(folders.seenTwice, cards ?? [], labelOf, t);
  const breaking = breakingFolders(folders.seenTwice);
  const held = {
    disabled: blockedReason !== null,
    focusableWhenDisabled: true,
    title: blockedReason ?? undefined,
  };

  /** Where focus goes when a part above the cards leaves with the button that held it. */
  const headingRef = useRef<HTMLHeadingElement>(null);

  const card = (entry: FolderCard) => (
    <FolderCardItem
      key={entry.key}
      card={entry}
      breaks={breaking.has(entry.key)}
      detected={groups.detected.includes(entry)}
      tools={toolStatus?.tools ?? []}
      labelOf={labelOf}
      onChange={(on) => void folders.setFolder(entry.key, on)}
      held={held}
      t={t}
    />
  );

  return (
    <>
      <PaneHeader
        title={t("settingsDialog.panes.harnesses")}
        description={t("settingsDialog.harnesses.description")}
        note={repair ? undefined : t("settingsDialog.autoSaves")}
      />
      <div className="flex flex-col gap-1.5">
        {cards && !repair ? (
          <p className="m-0 text-sm text-foreground">
            {t("settingsDialog.harnesses.summary", {
              folders: t("settingsDialog.harnesses.foldersOn", { count: cards.filter((entry) => entry.on).length }),
              // Each detected harness is served by exactly one folder.
              harnesses: t("settingsDialog.harnesses.detected", {
                count: cards.reduce((sum, entry) => sum + entry.served.length + entry.reader_only.length, 0),
              }),
            })}
          </p>
        ) : null}
        <p className="m-0 flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
          <span>
            {autoDeployEnabled ? t("settingsDialog.harnesses.autoDeployOn") : t("settingsDialog.harnesses.autoDeployOff")}
          </span>
          <Button variant="ghost" tone="accent" size="sm" onClick={onOpenGeneral}>
            {t("settingsDialog.harnesses.autoDeployLink")}
          </Button>
        </p>
        <p className="m-0 text-xs text-muted-foreground">{t("settingsDialog.harnesses.futureOnly")}</p>
      </div>

      {redeploy.line ? (
        <div className="flex items-start justify-between gap-4 rounded-lg border border-border px-3 py-2.5">
          <div className="flex min-w-0 flex-col gap-0.5">
            <p className="m-0 text-sm font-medium text-foreground">{redeploy.line.line}</p>
            {redeploy.line.hints.map((hint) => (
              <p key={hint} className="m-0 text-xs text-muted-foreground">
                {hint}
              </p>
            ))}
            {redeploy.line.action ? (
              <p className="m-0 text-xs text-muted-foreground">{t("settingsDialog.harnesses.moveScope")}</p>
            ) : null}
          </div>
          {redeploy.line.action ? (
            <Button variant="outline" tone="accent" size="sm" className="shrink-0" onClick={redeploy.onRun} {...held}>
              {redeploy.line.action}
            </Button>
          ) : null}
        </div>
      ) : null}

      <FolderRule folders={folders} blockedReason={blockedReason} t={t} />

      <section className="flex flex-col gap-2" aria-labelledby={`${listId}-heading`}>
        <h4 ref={headingRef} tabIndex={-1} id={`${listId}-heading`} className="m-0 text-xs font-medium text-faint">
          {t("settingsDialog.folders.list")}
        </h4>
        {repair ? (
          <LeavingPart
            focusTo={headingRef}
            data-folder-repair=""
            className="flex items-start justify-between gap-4 rounded-lg border border-stale px-3 py-2.5"
          >
            <div className="flex min-w-0 flex-col gap-0.5">
              <p className="m-0 flex items-start gap-1.5 text-sm font-medium text-foreground">
                <TriangleAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0 text-stale" />
                {t("settingsDialog.folders.repair.title")}
              </p>
              <p className="m-0 text-xs text-muted-foreground">{t("settingsDialog.folders.repair.body")}</p>
            </div>
            <Button variant="solid" tone="accent" size="sm" className="shrink-0" onClick={() => void repair.save()} {...held}>
              {t("settingsDialog.folders.repair.save", { count: repair.count })}
            </Button>
          </LeavingPart>
        ) : null}
        {folders.error ? (
          <LeavingPart focusTo={headingRef} className="flex items-start justify-between gap-4">
            <p role="alert" className="m-0 text-sm text-failed">
              {t("settingsDialog.folders.readFailed", { reason: describeCommandError(folders.error, t) })}
            </p>
            <Button size="sm" className="shrink-0" onClick={() => void folders.load()}>
              {t("settingsDialog.folders.retry")}
            </Button>
          </LeavingPart>
        ) : !cards ? (
          <p role="status" className="m-0 text-sm text-muted-foreground">
            {t("settingsDialog.folders.loading")}
          </p>
        ) : groups.detected.length === 0 ? (
          <p className="m-0 text-sm text-muted-foreground">{t("settingsDialog.harnesses.noMatches")}</p>
        ) : (
          <CardList>{groups.detected.map(card)}</CardList>
        )}
        {groups.undetected.length > 0 ? (
          <Disclosure
            label={t("settingsDialog.folders.notDetected", { count: groups.undetected.length })}
            badge={
              groups.undetectedOn > 0 ? (
                <Badge variant="soft" tone="stale">
                  {t("settingsDialog.folders.notDetectedOn", { count: groups.undetectedOn })}
                </Badge>
              ) : null
            }
          >
            <CardList>{groups.undetected.map(card)}</CardList>
          </Disclosure>
        ) : null}
      </section>

      {twice.length > 0 ? (
        <section data-seen-twice className="flex flex-col gap-2" aria-labelledby={`${listId}-twice`}>
          <h4 id={`${listId}-twice`} className="m-0 text-xs font-medium text-faint">
            {t("settingsDialog.folders.twiceTitle", { count: twice.length })}
          </h4>
          <p className="m-0 text-xs text-muted-foreground">{t("settingsDialog.folders.twiceHint")}</p>
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
            {twice.map((line) => (
              <li
                key={line.harness}
                className={cn("flex items-start gap-1.5 text-xs", line.breaks ? "text-stale" : "text-foreground")}
              >
                {line.breaks ? <TriangleAlert aria-hidden="true" className="mt-px size-3.5 shrink-0" /> : null}
                {line.text}
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      <SettingGroup title={t("settingsDialog.harnesses.scanTitle")}>
        <Field className="flex-row items-start gap-2 py-3">
          <Checkbox
            className="mt-0.5"
            checked={folders.scanSelectedOnly}
            onCheckedChange={(checked) => void folders.setScanSelectedOnly(checked)}
            {...held}
          />
          <div className="flex min-w-0 flex-col gap-1">
            <FieldLabel>{t("settingsDialog.harnesses.scanSelectedOnly")}</FieldLabel>
            <FieldDescription>{t("settingsDialog.harnesses.scanHint")}</FieldDescription>
          </div>
        </Field>
      </SettingGroup>
    </>
  );
}

/** How a control waits while an action runs (D19): focusable, with the reason. */
type Held = { disabled: boolean; focusableWhenDisabled: boolean; title: string | undefined };

/** Which folder serves a harness: the shared-folder preference and, while it is on, the both-folders choice. */
function FolderRule({
  folders,
  blockedReason,
  t,
}: Pick<HarnessesPaneProps, "folders" | "blockedReason" | "t">) {
  const preferId = useId();
  const { preferShared, bothFolders, cards, repair } = folders;
  // Not known while the settings could not be read: a guessed switch would be a lie.
  if (preferShared === null || bothFolders === null) return null;
  const off = cards && !repair ? preferredFolderOff(cards, bothFolders) : null;
  return (
    <SettingGroup title={t("settingsDialog.folders.ruleTitle")}>
      <SettingRow
        control={
          <Switch
            checked={preferShared}
            onCheckedChange={(on) => void folders.setPreferShared(on)}
            aria-labelledby={preferId}
            aria-describedby={`${preferId}-hint`}
            disabled={blockedReason !== null}
            focusableWhenDisabled
            title={blockedReason ?? undefined}
          />
        }
      >
        <Label id={preferId}>{t("settingsDialog.folders.prefer")}</Label>
        <p id={`${preferId}-hint`} className="m-0 text-xs text-muted-foreground">
          {t("settingsDialog.folders.preferHint")}
        </p>
      </SettingRow>
      {preferShared ? (
        <Field className="gap-0">
          <SettingRow
            control={
              // Held, a native select keeps its focus and its menu: the lifecycle refuses the
              // change with its reason, and the saved value stays.
              <Select
                className="w-44"
                value={bothFolders}
                onChange={(event) => void folders.setBothFolders(event.target.value === "claude" ? "claude" : "agents")}
                aria-disabled={blockedReason !== null || undefined}
                title={blockedReason ?? undefined}
              >
                <option value="agents">{t("settingsDialog.folders.bothOptions.agents")}</option>
                <option value="claude">{t("settingsDialog.folders.bothOptions.claude")}</option>
              </Select>
            }
          >
            <FieldLabel>{t("settingsDialog.folders.both")}</FieldLabel>
            <FieldDescription>
              {t("settingsDialog.folders.bothHint")}
              {off ? ` ${t("settingsDialog.folders.bothOff", { path: off.path })}` : null}
            </FieldDescription>
          </SettingRow>
        </Field>
      ) : null}
    </SettingGroup>
  );
}

/** A part whose button takes it away once it has worked; focus held there goes to `focusTo`. */
function LeavingPart({
  focusTo,
  ...props
}: React.ComponentProps<"div"> & { focusTo: RefObject<HTMLElement | null> }) {
  return <div ref={useFocusHandover<HTMLDivElement>(focusTo)} {...props} />;
}

const CardList = ({ children }: { children: ReactNode }) => (
  <ul className="m-0 flex list-none flex-col gap-2 p-0">{children}</ul>
);

/** A `ghost` button that shows or hides what follows it; closed whenever it mounts, never persisted. */
function Disclosure({
  label,
  name,
  badge,
  size,
  children,
}: {
  label: string;
  /** The accessible name, where the label alone does not say of what. */
  name?: string;
  badge?: ReactNode;
  size?: "sm";
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <Button
        variant="ghost"
        size={size}
        className="self-start"
        aria-label={name}
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen((current) => !current)}
      >
        <ChevronRight aria-hidden="true" className={cn(open && "rotate-90")} />
        {label}
        {badge}
      </Button>
      <div id={id} hidden={!open}>
        {open ? children : null}
      </div>
    </div>
  );
}

/** One Deployment folder: its switch, who it serves, who else sees it, and its registry facts on demand. */
function FolderCardItem({
  card,
  breaks,
  detected,
  tools,
  labelOf,
  onChange,
  held,
  t,
}: {
  card: FolderCard;
  /** A harness that finds a skill here and in another folder can't invoke it. */
  breaks: boolean;
  /** Something on this computer reaches the folder. */
  detected: boolean;
  tools: readonly ToolInfoDto[];
  labelOf: (toolId: string) => string;
  onChange: (on: boolean) => void;
  held: Held;
  t: TFunction;
}) {
  const id = useId();
  const names = (keys: readonly string[]) => keys.map(labelOf).join(t("common.listSeparator"));
  const name = folderTitle(card, labelOf, t);
  const title = t("settingsDialog.folders.title", { name, path: card.path });
  const entry = tools.find((tool) => tool.key === card.key);
  const served = tools.filter((tool) => card.served.includes(tool.key));
  return (
    <li
      data-folder-card={card.key}
      className={cn("flex flex-col gap-1 rounded-lg border px-3 py-2.5", breaks ? "border-stale" : "border-border")}
    >
      <div className="flex items-start gap-3">
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <h5 className="m-0 flex flex-wrap items-center gap-x-2 text-sm font-medium text-foreground">
            {breaks ? <TriangleAlert aria-hidden="true" className="size-3.5 shrink-0 text-stale" /> : null}
            {name}
            <span className="font-mono text-xs font-normal break-all text-muted-foreground">{card.path}</span>
          </h5>
          <div id={`${id}-who`} className="flex flex-col gap-0.5 text-xs text-muted-foreground">
            {card.served.length > 0 ? (
              <p className="m-0 text-foreground">{t("settingsDialog.folders.serves", { harnesses: names(card.served) })}</p>
            ) : card.reader_only.length === 0 ? (
              <p className="m-0">{t("settingsDialog.folders.servesNone")}</p>
            ) : null}
            {card.reader_only.length > 0 ? (
              <p className="m-0">{t("settingsDialog.folders.readerOnly", { harnesses: names(card.reader_only) })}</p>
            ) : null}
            {card.readers.length > 0 ? (
              <p className="m-0">{t("settingsDialog.folders.alsoSeen", { harnesses: names(card.readers) })}</p>
            ) : null}
            {card.on && !detected ? (
              <p className="m-0 text-stale">{t("settingsDialog.folders.onUndetected")}</p>
            ) : null}
          </div>
        </div>
        <Switch
          size="sm"
          className="mt-0.5"
          checked={card.on}
          onCheckedChange={onChange}
          aria-label={t("settingsDialog.folders.select", { folder: title })}
          aria-describedby={`${id}-who`}
          {...held}
        />
      </div>
      <div className="-ml-2 flex flex-wrap items-start gap-x-2">
        {entry?.placement ? (
          <Disclosure size="sm" label={t("settingsDialog.folders.details")} name={t("settingsDialog.folders.detailsOf", { folder: title })}>
            <dl className="m-0 grid grid-cols-[10rem_1fr] gap-x-4 gap-y-1.5 pb-1 pl-2 text-xs">
              <dt className="text-muted-foreground">{t("settingsDialog.folders.deploysAs")}</dt>
              <dd className="m-0 text-foreground">
                {entry.placement.supports_symlink ? t("settingsDialog.folders.link") : t("settingsDialog.folders.copy")}
              </dd>
              {served.map((tool) =>
                tool.placement ? (
                  <div key={tool.key} className="contents">
                    <dt className="text-muted-foreground">
                      {t("settingsDialog.folders.detectedBy", { harness: labelOf(tool.key) })}
                    </dt>
                    <dd className="m-0 font-mono break-all text-foreground">
                      {tool.placement.detect_dirs.join(t("common.listSeparator"))}
                    </dd>
                  </div>
                ) : null,
              )}
            </dl>
          </Disclosure>
        ) : null}
        {card.undetected.length > 0 ? (
          <Disclosure
            size="sm"
            label={t("settingsDialog.folders.notDetected", { count: card.undetected.length })}
            name={t("settingsDialog.folders.notDetectedIn", { count: card.undetected.length, folder: title })}
          >
            <p className="m-0 pb-1 pl-2 text-xs text-muted-foreground">{names(card.undetected)}</p>
          </Disclosure>
        ) : null}
      </div>
    </li>
  );
}
