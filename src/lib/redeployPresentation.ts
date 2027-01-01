/**
 * What the redeploy still has to do, in words (round 20 ticket 11, review
 * S104): one reading of the backend's preview for the launch offer and the
 * Harnesses pane's line, so neither calls a changed record a moved Deployment.
 *
 * Three kinds of work, counted by the backend: Deployments that **move** on
 * disk, **records** that change with nothing moved (a harness entry or the
 * saved selection under a new name, a switched-off Deployment pointed at its
 * folder), and old copies an earlier move still **owes**. The headline is the
 * first kind there is, moves first; the other kinds are said beside it. What
 * is **blocked** (a Disable that did not finish) is no work: a run would do
 * nothing about it, so it is never offered or counted, only said.
 */
import type { RedeployPreview } from "../bindings";

type Translate = (key: string, options?: Record<string, unknown>) => string;

export type RedeployWork = {
  moves: number;
  records: number;
  journal: number;
  /** What a run would do. */
  total: number;
  /** Known, and nothing a run can do. */
  blocked: number;
};

/** The preview's work in both scopes, by kind. */
export function redeployWork(preview: RedeployPreview | null): RedeployWork {
  if (!preview) return { moves: 0, records: 0, journal: 0, total: 0, blocked: 0 };
  const { global, projects, harness_entries, journal } = preview;
  const moves = global.moves + projects.moves;
  const records = global.records + projects.records + harness_entries;
  return { moves, records, journal, total: moves + records + journal, blocked: global.blocked + projects.blocked };
}

type Kind = "moves" | "records" | "journal";
const KINDS: readonly Kind[] = ["moves", "records", "journal"];

/** The kinds of work there are, in the order they are said. */
const kindsOf = (work: RedeployWork): Kind[] => KINDS.filter((kind) => work[kind] > 0);

/** The launch offer: its title, a paragraph per kind, and the accepting button. */
export function redeployOfferCopy(
  preview: RedeployPreview,
  labelOf: (tool: string) => string,
  t: Translate,
): { title: string; body: string[]; confirm: string } {
  const work = redeployWork(preview);
  const kinds = kindsOf(work);
  const lead = kinds[0] ?? "moves";
  const names = (keys: readonly string[]) => keys.map(labelOf).join(t("common.listSeparator"));
  const harnesses = { moves: names(preview.harnesses), records: names(preview.record_harnesses), journal: "" };
  return {
    title: t(`redeploy.offer.title.${lead}`, { count: work[lead] }),
    body: [
      ...kinds.map((kind) => t(`redeploy.offer.body.${kind}`, { count: work[kind], harnesses: harnesses[kind] })),
      ...(work.blocked > 0 ? [t("redeploy.offer.body.blocked", { count: work.blocked })] : []),
    ],
    confirm: t(`redeploy.action.${lead}`),
  };
}

/**
 * The Harnesses pane's line, or null when there is nothing to say. `action` is
 * null when all there is waits for a Disable: no run would change it.
 */
export function redeployLineCopy(
  preview: RedeployPreview | null,
  t: Translate,
): { line: string; hint: string; action: string | null } | null {
  const work = redeployWork(preview);
  const kinds = kindsOf(work);
  const [lead] = kinds;
  if (!lead && work.blocked === 0) return null;
  const parts = kinds.map((kind) => t(`redeploy.line.${kind}`, { count: work[kind] }));
  if (work.blocked > 0) parts.push(t("redeploy.line.blocked", { count: work.blocked }));
  return {
    line: parts.join(" \u00b7 "),
    hint: t(`redeploy.lineHint.${lead ?? "blocked"}`),
    action: lead ? t(`redeploy.action.${lead}`) : null,
  };
}
