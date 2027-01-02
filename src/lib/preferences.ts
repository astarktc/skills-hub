/**
 * Every persisted view preference in the app, defined once. The literal
 * storage keys are a compatibility contract with existing installs — never
 * rename one.
 */
import {
  booleanPreference,
  stringListPreference,
  stringPreference,
  unionPreference,
} from "./persistedPreference";

// Retired key: "skills-language" (the EN/ZH switcher, removed in 1.2.18 —
// EN only, BACKLOG #61). Existing installs may still hold "zh" there; nothing
// reads it any more. Never reuse the key for a different preference.

export const groupByRepoPreference = booleanPreference("skills-groupByRepo");

export const viewModePreference = unionPreference(
  "skills-viewMode",
  ["list", "auto-grid", "dense-grid"] as const,
  "list",
);

/**
 * My Skills' collapsed source groups, by group key (`owner/repo`, the local
 * group's and Individual sources' keys). New in round 19 (ticket 31, D42).
 */
export const collapsedSourcesPreference = stringListPreference("skills-collapsedSources");

export const projectsGroupByRepoPreference = booleanPreference(
  "skills-projects-groupByRepo",
);

export const themePreference = unionPreference(
  "skills-theme",
  ["system", "light", "dark"] as const,
  "system",
);

export const ignoredUpdateVersionPreference = stringPreference(
  "skills-ignored-update-version",
);

/**
 * The inspector's Targets section: the per-Tool list (default, D22) or the
 * click-to-sync grid behind its toggle. New in round 19 (ticket 12).
 */
export const inspectorTargetsViewPreference = unionPreference(
  "skills-inspector-targetsView",
  ["list", "grid"] as const,
  "list",
);

/**
 * The launch offer to move Deployments (round 20 #108) the operator declined,
 * as the work it showed (`RedeployPreview.fingerprint`, opaque; 1.3.6 and earlier kept
 * counts, which name no work now): the offer is not raised again for the same work; the Harnesses pane's "Move N" line keeps it. New
 * in round 20 (ticket 10).
 */
export const redeployOfferDeclinedPreference = stringPreference("skills-redeploy-offer-declined");
