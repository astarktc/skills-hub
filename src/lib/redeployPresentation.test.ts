import i18next from "i18next";
import { describe, expect, it } from "vitest";
import type { RedeployPreview } from "../bindings";
import { resources } from "../i18n/resources";
import { redeployLineCopy, redeployOfferCopy, redeployWork } from "./redeployPresentation";

const t = (key: string, opts?: Record<string, unknown>) => (opts ? `${key} ${JSON.stringify(opts)}` : key);
const preview = (over: Partial<RedeployPreview> = {}): RedeployPreview => ({
  global: { moves: 0, records: 0, blocked: 0 },
  projects: { moves: 0, records: 0, blocked: 0 },
  harness_entries: 0,
  journal: 0,
  harnesses: [],
  record_harnesses: [],
  fingerprint: "",
  ...over,
});

describe("what a redeploy has left to do", () => {
  it("counts each kind over both scopes, harness entries as records", () => {
    const work = redeployWork(
      preview({ global: { moves: 1, records: 2, blocked: 0 }, projects: { moves: 4, records: 8, blocked: 0 }, harness_entries: 16, journal: 32 }),
    );
    expect(work).toEqual({ moves: 5, records: 26, journal: 32, total: 63, blocked: 0 });
    expect(redeployWork(null).total).toBe(0);
    expect(redeployLineCopy(null, t)).toBeNull();
  });

  // Every combination of {moves, records, journal, blocked}: what the line names,
  // the hints beside it, the button, and the launch offer. A kind is never told by
  // another's words, and a run is never offered for what only a Disable holds.
  it.each([
    [0, 0, 0, 0, [], null],
    [0, 0, 0, 5, ["blocked"], null],
    [0, 0, 4, 0, ["journal"], "journal"],
    [0, 0, 4, 5, ["journal", "blocked"], "journal"],
    [0, 3, 0, 0, ["records"], "records"],
    [0, 3, 0, 5, ["records", "blocked"], "records"],
    [0, 3, 4, 0, ["records", "journal"], "mixed"],
    [0, 3, 4, 5, ["records", "journal", "blocked"], "mixed"],
    [2, 0, 0, 0, ["moves"], "moves"],
    [2, 0, 0, 5, ["moves", "blocked"], "moves"],
    [2, 0, 4, 0, ["moves", "journal"], "mixed"],
    [2, 0, 4, 5, ["moves", "journal", "blocked"], "mixed"],
    [2, 3, 0, 0, ["moves", "records"], "mixed"],
    [2, 3, 0, 5, ["moves", "records", "blocked"], "mixed"],
    [2, 3, 4, 0, ["moves", "records", "journal"], "mixed"],
    [2, 3, 4, 5, ["moves", "records", "journal", "blocked"], "mixed"],
  ] as const)("moves %i, records %i, journal %i, blocked %i", (moves, records, journal, blocked, said, run) => {
    const of = preview({
      global: { moves, records: 0, blocked },
      harness_entries: records,
      journal,
      harnesses: moves ? ["kilo_code"] : [],
      record_harnesses: records ? ["clawdbot"] : [],
    });
    const count = { moves, records, journal, blocked };
    const harnesses = { moves: "KILO_CODE", records: "CLAWDBOT", journal: "" };

    expect(redeployWork(of).total).toBe(moves + records + journal);
    expect(redeployLineCopy(of, t)).toEqual(
      said.length === 0
        ? null
        : {
            line: said.map((kind) => t(`redeploy.line.${kind}`, { count: count[kind] })).join(" \u00b7 "),
            hints: said.map((kind) => `redeploy.lineHint.${kind}`),
            action: run && `redeploy.action.${run}`,
          },
    );
    expect(redeployOfferCopy(of, (key) => key.toUpperCase(), t)).toEqual(
      run && {
        title: run === "mixed" ? "redeploy.offer.title.mixed" : t(`redeploy.offer.title.${run}`, { count: count[run] }),
        body: said.map((kind) =>
          kind === "blocked"
            ? t("redeploy.offer.body.blocked", { count: blocked })
            : t(`redeploy.offer.body.${kind}`, { count: count[kind], harnesses: harnesses[kind] }),
        ),
        confirm: `redeploy.action.${run}`,
      },
    );
  });

  it("every key it builds resolves", () => {
    const i18n = i18next.createInstance();
    void i18n.init({ lng: "en", resources });
    for (const kind of ["moves", "records", "journal"])
      for (const count of [1, 2])
        for (const key of ["offer.title", "offer.body", "line", "lineHint", "action"].map((part) => `redeploy.${part}.${kind}`))
          expect(i18n.exists(key, { count }), key).toBe(true);
    for (const key of ["offer.body.blocked", "line.blocked", "lineHint.blocked", "offer.title.mixed", "action.mixed"])
      expect(i18n.exists(`redeploy.${key}`, { count: 1 }), key).toBe(true);
  });
});
