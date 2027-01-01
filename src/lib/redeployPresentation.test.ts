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
  ...over,
});

describe("what a redeploy has left to do", () => {
  it("counts each kind over both scopes, harness entries as records", () => {
    const work = redeployWork(
      preview({ global: { moves: 1, records: 2, blocked: 0 }, projects: { moves: 4, records: 8, blocked: 0 }, harness_entries: 16, journal: 32 }),
    );
    expect(work).toEqual({ moves: 5, records: 26, journal: 32, total: 63, blocked: 0 });
    expect(redeployWork(null).total).toBe(0);
  });

  it.each([
    ["records", preview({ harness_entries: 2, record_harnesses: ["clawdbot"] }), 2],
    ["journal", preview({ journal: 1 }), 1],
    ["moves", preview({ projects: { moves: 3, records: 0, blocked: 0 }, harnesses: ["goose"] }), 3],
  ] as const)("only %s: the offer and the line call it that and nothing else", (kind, only, count) => {
    const named = kind === "records" ? only.record_harnesses : only.harnesses;
    const harnesses = named.map((key) => key.toUpperCase()).join("common.listSeparator");
    expect(redeployOfferCopy(only, (key) => key.toUpperCase(), t)).toEqual({
      title: t(`redeploy.offer.title.${kind}`, { count }),
      body: [t(`redeploy.offer.body.${kind}`, { count, harnesses })],
      confirm: `redeploy.action.${kind}`,
    });
    expect(redeployLineCopy(only, t)).toEqual({
      line: t(`redeploy.line.${kind}`, { count }),
      hint: `redeploy.lineHint.${kind}`,
      action: `redeploy.action.${kind}`,
    });
  });

  it("moves lead, and the other kinds are said beside them", () => {
    const mixed = preview({ global: { moves: 1, records: 0, blocked: 0 }, harness_entries: 2, journal: 3 });
    const offer = redeployOfferCopy(mixed, (key) => key, t);
    expect(offer.title).toBe(t("redeploy.offer.title.moves", { count: 1 }));
    expect(offer.body).toHaveLength(3);
    expect(redeployLineCopy(mixed, t)?.line).toBe(
      [
        t("redeploy.line.moves", { count: 1 }),
        t("redeploy.line.records", { count: 2 }),
        t("redeploy.line.journal", { count: 3 }),
      ].join(" \u00b7 "),
    );
  });

  it("names in each paragraph only the harnesses it is about", () => {
    const both = preview({
      global: { moves: 1, records: 0, blocked: 0 },
      harness_entries: 1,
      harnesses: ["kilo_code"],
      record_harnesses: ["clawdbot"],
    });
    expect(redeployOfferCopy(both, (key) => key, t).body).toEqual([
      t("redeploy.offer.body.moves", { count: 1, harnesses: "kilo_code" }),
      t("redeploy.offer.body.records", { count: 1, harnesses: "clawdbot" }),
    ]);
  });

  it("what a Disable holds is said, and never counted or offered as work", () => {
    const held = { moves: 0, records: 0, blocked: 2 };
    expect(redeployWork(preview({ global: held })).total).toBe(0);
    expect(redeployLineCopy(preview({ global: held }), t)).toEqual({
      line: t("redeploy.line.blocked", { count: 2 }),
      hint: "redeploy.lineHint.blocked",
      action: null,
    });
    const beside = preview({ global: { ...held, moves: 1 }, harnesses: ["pi"] });
    expect(redeployLineCopy(beside, t)).toEqual({
      line: [t("redeploy.line.moves", { count: 1 }), t("redeploy.line.blocked", { count: 2 })].join(" \u00b7 "),
      hint: "redeploy.lineHint.moves",
      action: "redeploy.action.moves",
    });
    expect(redeployOfferCopy(beside, (key) => key, t).body[1]).toBe(t("redeploy.offer.body.blocked", { count: 2 }));
  });

  it("nothing left has no line", () => {
    expect(redeployLineCopy(preview(), t)).toBeNull();
    expect(redeployLineCopy(null, t)).toBeNull();
  });

  it("every key it builds resolves", () => {
    const i18n = i18next.createInstance();
    void i18n.init({ lng: "en", resources });
    for (const kind of ["moves", "records", "journal"])
      for (const count of [1, 2])
        for (const key of ["offer.title", "offer.body", "line", "lineHint", "action"].map((part) => `redeploy.${part}.${kind}`))
          expect(i18n.exists(key, { count }), key).toBe(true);
    for (const key of ["offer.body", "line", "lineHint"].map((part) => `redeploy.${part}.blocked`))
      expect(i18n.exists(key, { count: 1 }), key).toBe(true);
  });
});
