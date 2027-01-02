// The fixture scenarios, selected with `?scenario=` (default `rich`).
//
// - `rich`       the round-18 prototype roster (`.scratch/round18/prototypes/
//                BRIEF.md`): 60 skills, 7 detected harnesses, 3 projects, mixed
//                deployment states — so the prototypes and the app show one library.
// - `empty`      configured app, nothing managed, nothing to import.
// - `first-run`  never configured: no selection, every harness newly detected,
//                a sizeable onboarding plan waiting to be imported — two of
//                its names already managed, one manifest invalid.
// - `failures`   failure-heavy: per-target errors, TARGET_EXISTS, skipped
//                rows, Unlocatable skills, failing acquisitions, a missing
//                project folder, and Disabled targets at both grains.
// - `registry`   the rich library with the shared-folder preference on: detected and
//                undetected folders, a reader-only harness that loads no duplicate,
//                and one Deployment still in an old folder.
// - `redeploy`   the first launch after the folder corrections: moves to offer.
// - `harnesses`  the operator's machine as the folder-card prototype had it: the
//                preference on, two shared folders on, eleven harnesses detected.
//
// Only states the real backend emits appear. In particular `stale` is
// target drift of a copy-mode *project assignment* (reconcile), never
// "update available" — the backend has no such state.

import type { CommandError, FeaturedSkillDto, OnlineSkillDto } from "../bindings";
import {
  DAY,
  HOME,
  HOUR,
  defaultSettings,
  fingerprint,
  globalRoot,
  ownFolderOf,
  servingFolderOf,
  makeProject,
  makeSkill,
  type FixtureLocalFolder,
  type FixtureRepo,
  type FixtureRedeployMove,
  type FixtureRepoCandidate,
  type FixtureState,
  type ForeignDir,
  type ScenarioName,
  type SkillSpec,
  projectFolderOf,
  toolByKey,
} from "./model";
import { READER_REGISTRY } from "./registry";

/** The operator's detected Tools in every scenario (the brief's seven). */
export const DETECTED_TOOLS = [
  "cursor",
  "claude_code",
  "codex",
  "amp",
  "kimi_cli",
  "pi",
  "gemini_cli",
];

const ALL = DETECTED_TOOLS;
const without = (...tools: string[]) => ALL.filter((t) => !tools.includes(t));

// ---------------------------------------------------------------------------
// The shared upstream world: repositories, local folders, Explore data
// ---------------------------------------------------------------------------

type RosterEntry = [name: string, description: string];

const MATTPOCOCK: RosterEntry[] = [
  ["ts-error-fixer", "Diagnose and fix TypeScript errors by category"],
  ["vitest-migration", "Migrate a Jest suite to Vitest without behaviour changes"],
  ["react-perf-audit", "Find wasted renders and heavy effects in React trees"],
  ["zod-schema-first", "Design API boundaries schema-first with Zod"],
  ["prisma-review", "Review Prisma schemas and queries for N+1 and missing indexes"],
  ["ts-generics-coach", "Explain and simplify generic type signatures"],
  ["api-contract-review", "Review a public API surface for breaking changes"],
  ["type-safe-env", "Validate environment variables at startup with types"],
  ["effect-ts-basics", "Introduce Effect gradually into an existing codebase"],
  ["node-esm-migration", "Move a Node package from CommonJS to ESM"],
  ["tsconfig-doctor", "Audit tsconfig options against the project's runtime"],
  ["monorepo-boundaries", "Enforce package boundaries in a workspace monorepo"],
  ["react-hook-form-patterns", "Build forms with react-hook-form and typed resolvers"],
  ["tanstack-query-review", "Review TanStack Query keys, caching and invalidation"],
  ["strict-null-migration", "Turn on strictNullChecks one module at a time"],
  ["dependency-audit", "Find unused, duplicated and risky dependencies"],
  ["pnpm-workspace-setup", "Set up a pnpm workspace with shared tooling"],
  ["branded-types", "Model IDs and units with branded types"],
  ["error-handling-result", "Replace thrown errors with typed Result values"],
  ["jsdoc-to-ts", "Convert JSDoc-typed JavaScript to TypeScript"],
  ["test-data-builders", "Write test data builders instead of fixtures"],
  ["playwright-e2e-review", "Review Playwright tests for flakiness"],
  ["improve-codebase-architecture", "Find deepening opportunities in a codebase"],
  ["write-a-prd", "Turn a conversation into a product requirements doc"],
  ["prd-to-issues", "Split a PRD into independently shippable issues"],
  ["discriminated-unions", "Model state machines with discriminated unions"],
  ["satisfies-operator", "Use satisfies to keep literal types and still check shape"],
  ["ts-library-publishing", "Publish a dual-format TypeScript library"],
];

const ANTHROPICS: RosterEntry[] = [
  ["docx", "Create and edit Word documents with tracked changes"],
  ["pdf", "Extract, fill and merge PDF documents"],
  ["pptx", "Build and edit PowerPoint decks"],
  ["xlsx", "Read, write and analyse spreadsheets with formulas"],
  ["frontend-design", "Build distinctive, production-grade frontend interfaces"],
  ["mcp-builder", "Build high-quality MCP servers"],
  ["webapp-testing", "Test local web apps with Playwright"],
  ["canvas-design", "Create visual art and posters as PNG and PDF"],
  ["artifacts-builder", "Build multi-component HTML artifacts"],
];

const SUPERPOWERS: RosterEntry[] = [
  ["brainstorming", "Refine rough ideas into designs through questions"],
  ["tdd", "Red-green-refactor, one failing test at a time"],
  ["systematic-debugging", "Four-phase debugging: root cause before fixes"],
  ["verification-before-completion", "Prove a change works before claiming it is done"],
  ["writing-plans", "Write implementation plans an engineer can follow cold"],
  ["executing-plans", "Execute a written plan in batches with review checkpoints"],
  ["subagent-driven-development", "Dispatch a fresh subagent per task with review between"],
  ["condition-based-waiting", "Replace arbitrary sleeps with condition polling"],
  ["root-cause-tracing", "Trace a bug backwards through the call stack"],
  ["defense-in-depth", "Validate at every layer data passes through"],
  ["using-git-worktrees", "Isolate feature work in git worktrees"],
  ["finishing-a-development-branch", "Decide how to integrate a finished branch"],
];

const VERCEL: RosterEntry[] = [
  ["react-best-practices", "React and Next.js performance rules from Vercel"],
  ["composition-patterns", "React composition patterns that scale"],
  ["web-design-guidelines", "Review UI code against web interface guidelines"],
  ["next-app-router", "Structure Next.js App Router projects"],
  ["edge-runtime", "Write code that runs on the edge runtime"],
  ["turbo-monorepo", "Configure Turborepo pipelines and caching"],
];

function repo(
  slug: string,
  base: string,
  entries: RosterEntry[],
  extra: RosterEntry[] = [],
): FixtureRepo {
  const candidates: FixtureRepoCandidate[] = [...entries, ...extra].map(
    ([name, description], i) => ({
      name,
      description,
      subpath: `${base}/${name}`,
      installs: Math.round(1_400_000 / (i + 2) + fingerprint(name).charCodeAt(3) * 311),
    }),
  );
  return { slug, candidates };
}

/** acme/collide-kit: four candidates, two collisions, one transient failure (tickets 04, 16). */
function collideKit(): FixtureRepo {
  const kit = repo("acme/collide-kit", "skills", [
    ["lint-staged-rules", "Run the right linters on staged files"],
    ["commit-helper", "Draft conventional commit messages"],
    ["changelog-writer", "Keep CHANGELOG.md in step with merged work"],
    ["release-notes", "Write release notes from the merged pull requests"],
  ]);
  kit.candidates[3].failOnce = { code: "RATE_LIMITED", resetMinutes: 12 };
  return kit;
}

function sharedRepos(): FixtureRepo[] {
  return [
    repo("mattpocock/skills", "skills/engineering", MATTPOCOCK, [
      ["grill-me", "Interview the operator relentlessly about a plan"],
      ["git-guardrails", "Block dangerous git commands before they run"],
      ["setup-matt-pocock-skills", "Configure a repo for the rest of these skills"],
    ]),
    repo("anthropics/skills", "skills", ANTHROPICS, [
      ["skill-creator", "Create and iterate on new skills"],
      ["brand-guidelines", "Apply brand colours and typography to artifacts"],
    ]),
    repo("obra/superpowers", "skills", SUPERPOWERS, [
      ["writing-skills", "Write skills that agents actually follow"],
    ]),
    repo("vercel-labs/agent-skills", "skills", VERCEL, [
      ["vercel-deploy", "Deploy a project to Vercel from the terminal"],
    ]),
    repo("vercel-labs/skills", "skills", [
      ["find-skills", "Discover and install agent skills for a task"],
    ]),
    repo("alexstark/handoff", ".", [
      ["handoff", "Compact a conversation into a handoff document"],
    ]),
    repo("ego-browser/skill", ".", [
      ["ego-browser", "Drive the operator's browser for web tasks"],
    ]),
    repo("t3-code/orchestration", "skills", [
      ["t3-orchestration", "Delegate work to T3 Code child threads"],
    ]),
    repo("some-org/ui-ux-pro-max", ".", [
      ["ui-ux-pro-max", "UI/UX design intelligence for any stack"],
    ]),
    // The Add flow's demo repositories.
    repo("total-typescript/skills", "skills", [
      ["ts-reset", "Apply ts-reset and explain what it changes"],
      ["type-transformations", "Practise mapped and conditional type transformations"],
      ["generics-deep-dive", "Work through generic inference step by step"],
      ["ts-migration-planner", "Plan an incremental JavaScript to TypeScript migration"],
    ]),
    repo("acme/changelog-skill", ".", [
      ["changelog-writer", "Draft a changelog entry from merged pull requests"],
    ]),
  ];
}

function sharedLocalFolders(): FixtureLocalFolder[] {
  return [
    {
      path: `${HOME}/Projects/pi-lens/skill`,
      candidates: [
        {
          name: "pi-lens",
          description: "Run pi-lens diagnostics before handing work back",
          subpath: ".",
          valid: true,
          reason: null,
        },
      ],
    },
    {
      path: `${HOME}/Projects/team-skills`,
      candidates: [
        { name: "deploy-checklist", description: "Walk the release checklist before a deploy", subpath: "deploy-checklist", valid: true, reason: null },
        { name: "incident-runbook", description: "Run the incident process from page to postmortem", subpath: "incident-runbook", valid: true, reason: null },
        { name: "oncall-handoff", description: "Hand the pager over with open threads listed", subpath: "oncall-handoff", valid: true, reason: null },
        { name: "draft-notes", description: null, subpath: "draft-notes", valid: false, reason: "missing_name" },
        { name: "scratch", description: null, subpath: "scratch", valid: false, reason: "missing_skill_md" },
      ],
    },
  ];
}

function featuredFrom(repos: FixtureRepo[]): FeaturedSkillDto[] {
  const out: FeaturedSkillDto[] = [];
  for (const r of repos) {
    for (const c of r.candidates.slice(0, 6)) {
      out.push({
        slug: c.name,
        name: c.name,
        summary: `${c.description}.`,
        downloads: c.installs,
        stars: 0,
        source_url: `https://github.com/${r.slug}/tree/main/${c.subpath}`,
      });
    }
  }
  return out.sort((a, b) => b.downloads - a.downloads);
}

function onlineFrom(repos: FixtureRepo[]): OnlineSkillDto[] {
  return repos.flatMap((r) =>
    r.candidates.map((c) => ({
      name: c.name,
      installs: c.installs,
      source: r.slug,
      source_url: `https://github.com/${r.slug}`,
    })),
  );
}

function foreign(harness: string, name: string, content: string, linkTo?: string): ForeignDir {
  return {
    // In the folder it reads now: Codex's is `~/.agents/skills`.
    tool: toolByKey(harness)?.correctedDir ? ownFolderOf(harness) : harness,
    name,
    fingerprint: fingerprint(content),
    linkTarget: linkTo ? `${globalRoot(linkTo)}/${name}` : null,
  };
}

function baseState(scenario: ScenarioName, now: number): FixtureState {
  const repos = sharedRepos();
  return {
    scenario,
    settings: defaultSettings(ALL),
    installedTools: [...DETECTED_TOOLS],
    seenTools: [...DETECTED_TOOLS],
    detectedReaders: READER_REGISTRY.filter((reader) => reader.detected).map((reader) => reader.key),
    skills: [],
    projects: [],
    foreign: [],
    repos,
    localFolders: sharedLocalFolders(),
    featured: featuredFrom(repos),
    online: onlineFrom(repos),
    hiddenExplore: [],
    unwritableTools: [],
    unwritableProjectTools: [],
    lockedPaths: [],
    unreconciledViews: [],
    revealed: [],
    reportedOccupants: {},
    projectOccupants: [],
    copyIdentities: {},
    dialogPicks: [`${HOME}/Projects/team-skills`, `${HOME}/Projects/new-service`],
    gitCacheEntries: 6,
    gitCacheEntriesInUse: 0,
    nextId: Math.floor(now / 1000) % 100_000,
    cancelRequested: false,
    redeploy: { moves: [], awaiting: [] },
  };
}

// ---------------------------------------------------------------------------
// rich — the prototype roster
// ---------------------------------------------------------------------------

function rosterSpecs(): SkillSpec[] {
  const git = (repo: string) => ({ kind: "git" as const, repo });
  const specs: SkillSpec[] = [];
  for (const [name, description] of MATTPOCOCK) {
    const spec: SkillSpec = { name, description, source: git("mattpocock/skills"), synced: ALL };
    if (name === "vitest-migration") spec.synced = without("amp", "kimi_cli");
    if (name === "zod-schema-first") spec.synced = without("cursor");
    if (name === "prisma-review") spec.synced = [];
    if (name === "effect-ts-basics") spec.synced = without("gemini_cli");
    if (name === "tsconfig-doctor") spec.synced = without("pi");
    if (name === "ts-generics-coach") spec.override = { mode: "user-only" };
    if (name === "api-contract-review") spec.override = { mode: "model-only" };
    if (name === "write-a-prd") spec.invocation = "user-only";
    specs.push(spec);
  }
  for (const [name, description] of ANTHROPICS) {
    specs.push({ name, description, source: git("anthropics/skills"), synced: ALL });
  }
  for (const [name, description] of SUPERPOWERS) {
    const spec: SkillSpec = { name, description, source: git("obra/superpowers"), synced: ALL };
    if (name === "using-git-worktrees") {
      spec.synced = ["cursor", "claude_code", "codex", "pi"];
      spec.errored = ["amp", "kimi_cli"];
      spec.copyTools = ["amp", "kimi_cli"];
    }
    specs.push(spec);
  }
  for (const [name, description] of VERCEL) {
    specs.push({ name, description, source: git("vercel-labs/agent-skills"), synced: ALL });
  }
  specs.push(
    { name: "handoff", description: "Compact a conversation into a handoff document", source: git("alexstark/handoff"), synced: ALL, invocation: "user-only", ageDays: 4 },
    { name: "ego-browser", description: "Drive the operator's browser for web tasks", source: git("ego-browser/skill"), synced: ALL, ageDays: 9 },
    { name: "pi-lens", description: "Run pi-lens diagnostics before handing work back", source: { kind: "local", path: `${HOME}/Projects/pi-lens/skill` }, synced: ALL, ageDays: 2 },
    { name: "t3-orchestration", description: "Delegate work to T3 Code child threads", source: git("t3-code/orchestration"), synced: ALL, ageDays: 1 },
    { name: "ui-ux-pro-max", description: "UI/UX design intelligence for any stack", source: git("some-org/ui-ux-pro-max"), synced: ALL, override: { mode: "user-only" }, ageDays: 12 },
  );
  return specs;
}

function rich(now: number): FixtureState {
  const state = baseState("rich", now);
  state.skills = rosterSpecs().map((spec, i) => makeSkill(spec, now, i));
  // using-git-worktrees' Kimi/Amp rows are copies (an earlier symlink → copy
  // fallback) whose last propagation failed (the shared dir was read-only
  // then); it is writable now, so a Refresh re-materialises them. Only
  // copies are rewritten by Propagation — an errored *link* row is left alone
  // (`needs_new_bytes`). Refresh lands new revisions for a few skills.
  for (const name of ["using-git-worktrees", "vitest-migration", "tdd", "t3-orchestration", "react-perf-audit"]) {
    const skill = state.skills.find((s) => s.dto.name === name);
    if (skill) skill.acquisition.upstreamChanged = true;
  }
  state.projects = [
    makeProject(
      {
        id: "prj-skills-hub",
        path: `${HOME}/Projects/skills-hub`,
        tools: ["claude_code", "agents_skills", "pi"],
        ageDays: 40,
        gitignore: { in_gitignore: true },
        assignments: [
          { skill: "react-perf-audit", tool: "claude_code" },
          { skill: "react-perf-audit", tool: "agents_skills" },
          { skill: "frontend-design", tool: "claude_code" },
          { skill: "t3-orchestration", tool: "claude_code", status: "stale" },
          { skill: "handoff", tool: "claude_code" },
          { skill: "handoff", tool: "pi" },
          { skill: "ts-error-fixer", tool: "agents_skills" },
        ],
      },
      state.skills,
      now,
    ),
    makeProject(
      {
        id: "prj-quartermaster",
        path: `${HOME}/Projects/quartermaster`,
        tools: ["claude_code", "agents_skills"],
        ageDays: 25,
        assignments: [
          { skill: "react-perf-audit", tool: "claude_code" },
          { skill: "vitest-migration", tool: "agents_skills", status: "stale" },
          { skill: "systematic-debugging", tool: "claude_code" },
          { skill: "writing-plans", tool: "claude_code" },
          // Ticket 31's row anatomy: a failed project deployment joins the
          // row's "N failed" mark, the project named in its tooltip.
          { skill: "writing-plans", tool: "agents_skills", status: "error", lastError: "Permission denied (os error 13): /Users/alex/Projects/quartermaster/.agents/skills/writing-plans" },
          { skill: "executing-plans", tool: "claude_code" },
          // A project-only skill (never deployed globally): its scope cell
          // shows the folder + 1 and no globe.
          { skill: "prisma-review", tool: "claude_code" },
        ],
      },
      state.skills,
      now,
    ),
    makeProject(
      {
        id: "prj-agent-skills",
        path: `${HOME}/Projects/agent-skills`,
        tools: ["claude_code", "pi"],
        ageDays: 12,
        gitignore: { in_exclude: true },
        assignments: [
          { skill: "tdd", tool: "pi", status: "stale" },
          { skill: "brainstorming", tool: "claude_code" },
          { skill: "brainstorming", tool: "pi" },
          { skill: "mcp-builder", tool: "claude_code" },
          // react-perf-audit: global + all three projects (the scope cell's
          // globe and folder 3, the tooltip naming them).
          { skill: "react-perf-audit", tool: "claude_code" },
        ],
      },
      state.skills,
      now,
    ),
  ];
  state.foreign = [
    // Why zod-schema-first is 6/7: Cursor already holds a different copy,
    // so the next sync there settles TARGET_EXISTS and raises the ask.
    foreign("cursor", "zod-schema-first", "cursor's own zod notes"),
    // Collides with total-typescript/skills' ts-reset (Add → sync → ask).
    foreign("claude_code", "ts-reset", "a hand-written ts-reset"),
    foreign("claude_code", "commit-message", "commit-message v1"),
    foreign("codex", "commit-message", "commit-message v1", "claude_code"),
    foreign("pi", "release-notes", "release notes"),
    foreign("claude_code", "sql-review", "sql review A"),
    foreign("gemini_cli", "sql-review", "sql review B"),
  ].map((dir, i) => ({
    ...dir,
    description: `${dir.name.replace(/-/g, " ")} (${dir.tool.replace(/_/g, " ")} copy)`,
    modifiedAt: now - (i + 1) * 2 * DAY,
  }));
  return state;
}

// ---------------------------------------------------------------------------
// registry — the Harnesses pane's shapes (round 20 ticket 02)
// ---------------------------------------------------------------------------

/**
 * The rich library with the shared-folder preference on, on a machine that also has
 * Zed and fx (they read `~/.agents/skills` and have no folder to deploy to), OpenCode,
 * WorkBuddy (no project skills dir, its own folder) and Codewhale. Both shared folders
 * are on, so fx can't invoke a skill by name and Cursor, Amp, OpenCode and Codewhale
 * find each one twice. Hermes Agent's folder is on, though it is not detected: the closed
 * "Not detected" group says so. Kilo Code's one Deployment is still in its old folder and
 * was edited there: the launch offers the move to `~/.agents/skills`, whose ask is the
 * edited-copy question.
 */
function registry(now: number): FixtureState {
  const state: FixtureState = { ...rich(now), scenario: "registry" };
  state.installedTools = [...DETECTED_TOOLS, "agents_skills", "opencode", "workbuddy", "codewhale"];
  state.seenTools = [...state.installedTools];
  state.settings = defaultSettings([...ALL, "opencode", "workbuddy", "codewhale", "goose", "kilo_code", "hermes-agent"], {
    prefer_shared_folders: true,
  });
  deployToServingFolders(state);
  // Kilo Code alone had it.
  const handoff = state.skills.find((skill) => skill.dto.name === "handoff");
  if (handoff) handoff.dto.targets = handoff.dto.targets.filter((target) => target.tool !== "agents_skills");
  installKiloInItsOldFolder(state, (name) => name === "handoff");
  return state;
}

/** Every global Deployment in the folder that serves its harness, one per folder: no move is left. */
function deployToServingFolders(state: FixtureState) {
  for (const { dto } of state.skills) {
    const byFolder = new Map<string, (typeof dto.targets)[number]>();
    for (const target of dto.targets) {
      const folder = servingFolderOf(state.settings, target.tool);
      if (!byFolder.has(folder))
        byFolder.set(folder, { ...target, tool: folder, target_path: `${globalRoot(folder)}/${dto.name}` });
    }
    dto.targets = [...byFolder.values()];
  }
}

// ---------------------------------------------------------------------------
// harnesses — the folder-card prototype's data set (round 20 Q14)
// ---------------------------------------------------------------------------

/**
 * The operator's machine: Claude Code, Codex and Pi selected, which is two shared
 * folders. Cursor and Gemini CLI are served by the same `~/.agents/skills`, Cortex Code
 * by `~/.claude/skills`; Deep Agents Code loads no link and Antigravity reads neither,
 * so each has a folder of its own, off. Zed, Warp and fx read only.
 */
function harnesses(now: number): FixtureState {
  const state: FixtureState = { ...rich(now), scenario: "harnesses" };
  state.installedTools = ["claude_code", "codex", "pi", "cursor", "gemini_cli", "cortex_code", "deep_agents_code", "antigravity"];
  state.seenTools = [...state.installedTools];
  state.detectedReaders = ["warp", "zed", "fx"];
  state.settings = defaultSettings(["claude_code", "codex", "pi"], { prefer_shared_folders: true });
  deployToServingFolders(state);
  return state;
}

// ---------------------------------------------------------------------------
// redeploy — the first 1.4.0 launch (round 20 #108)
// ---------------------------------------------------------------------------

/**
 * The rich library on the first launch after the registry corrections, with
 * Kilo Code installed and selected: every Kilo Deployment still sits in
 * `~/.kilocode/skills`, Kilo's legacy folder — its folder is `~/.kilo/skills`
 * now. The launch offers to move them. One move meets a different folder at
 * the new place (the overwrite ask), and one old copy was edited in place (the
 * edited-copy question, a row of the same ask).
 */
function redeploy(now: number): FixtureState {
  const state: FixtureState = { ...rich(now), scenario: "redeploy" };
  state.settings = defaultSettings([...ALL, "kilo_code"]);
  installKiloInItsOldFolder(state);
  leaveProjectsInOldFolders(state, now);
  return state;
}

/**
 * Projects 1.3.6 deployed into before their folders were corrected (round 20
 * ticket 11): skills-hub's Kilo and Goose assignments (one edited in place, one
 * with a different folder where it goes), Goose's entry about to join the
 * `.agents/skills` group; quartermaster's entry for Clawdbot, which is OpenClaw
 * now (installed here, so it is re-keyed); and archived-app, whose folder is
 * missing, skipped whole until it is back.
 */
function leaveProjectsInOldFolders(state: FixtureState, now: number) {
  // Goose is not installed: a project's rows move all the same (Rust `redeploy::plan`).
  const unmoved = (
    projectId: string,
    tool: string,
    oldDir: string,
    skillName: string,
    extra: Pick<FixtureRedeployMove, "occupied" | "edited"> & { off?: true } = {},
  ) => {
    const project = state.projects.find((p) => p.id === projectId);
    const skill = state.skills.find((s) => s.dto.name === skillName);
    if (!project || !skill) throw new Error(`fixture: ${projectId} / ${skillName}`);
    const id = `${projectId}-asg-old-${project.assignments.length + 1}`;
    const from = `${project.path}/${oldDir}/${skillName}`;
    const folderKey = projectFolderOf(tool);
    project.assignments.push({
      id,
      project_id: projectId,
      skill_id: skill.dto.id,
      skill_name: skillName,
      tool,
      mode: extra.edited ? "copy" : "symlink",
      status: extra.off ? "disabled" : "synced",
      last_error: null,
      synced_at: extra.off ? null : project.updated_at,
      content_hash: extra.edited ? skill.contentHash : null,
      created_at: project.created_at,
    });
    project.places = { ...project.places, [id]: from };
    state.redeploy.moves.push({
      rowId: id,
      projectId,
      skillId: skill.dto.id,
      tool,
      from,
      folderKey,
      to: `${project.path}/${toolByKey(folderKey)?.projectDir}/${skillName}`,
      ...(extra.occupied ? { occupied: true } : {}),
      ...(extra.edited ? { edited: true } : {}),
    });
  };
  const hub = state.projects.find((p) => p.id === "prj-skills-hub");
  if (hub) hub.tools = [...hub.tools, "kilo_code", "goose"];
  state.installedTools = [...state.installedTools, "openclaw"];
  state.seenTools = [...state.installedTools];
  const quartermaster = state.projects.find((p) => p.id === "prj-quartermaster");
  if (quartermaster) quartermaster.tools = [...quartermaster.tools, "clawdbot"];
  state.projects.push(
    makeProject(
      {
        id: "prj-archived-app",
        path: `${HOME}/Projects/archived-app`,
        pathExists: false,
        tools: ["kilo_code"],
        ageDays: 200,
        assignments: [],
      },
      state.skills,
      now,
    ),
  );
  unmoved("prj-skills-hub", "kilo_code", ".kilocode/skills", "frontend-design", { edited: true });
  unmoved("prj-skills-hub", "kilo_code", ".kilocode/skills", "handoff");
  unmoved("prj-skills-hub", "goose", ".goose/skills", "t3-orchestration", { occupied: true });
  // Switched off: only its record is pointed at the new folder.
  unmoved("prj-skills-hub", "kilo_code", ".kilocode/skills", "tdd", { off: true });
  unmoved("prj-archived-app", "kilo_code", ".kilocode/skills", "tdd");
}

/**
 * Kilo Code installed, with every deployed skill `only` admits still in its
 * legacy folder: the moves the launch offers.
 */
function installKiloInItsOldFolder(state: FixtureState, only: (name: string) => boolean = () => true) {
  state.installedTools = [...state.installedTools, "kilo_code"];
  state.seenTools = [...state.installedTools];
  const moves: FixtureRedeployMove[] = [];
  const folderKey = servingFolderOf(state.settings, "kilo_code");
  for (const skill of state.skills) {
    const claude = skill.dto.targets.find((target) => target.tool === "claude_code" && target.status === "synced");
    const name = skill.dto.name;
    if (!claude || !only(name)) continue;
    const edited = name === "handoff";
    const from = `${HOME}/.kilocode/skills/${name}`;
    skill.dto.targets.push({
      tool: "kilo_code",
      mode: edited ? "copy" : "symlink",
      status: "synced",
      target_path: from,
      synced_at: claude.synced_at,
      deployed_hash: edited ? skill.contentHash : null,
    });
    moves.push({
      rowId: `tgt-${moves.length + 1}`,
      skillId: skill.dto.id,
      tool: "kilo_code",
      from,
      folderKey,
      to: `${globalRoot(folderKey)}/${name}`,
      ...(name === "zod-schema-first" ? { occupied: true } : {}),
      ...(edited ? { edited: true } : {}),
    });
  }
  state.redeploy = { moves, awaiting: [] };
}

// ---------------------------------------------------------------------------
// empty / first-run
// ---------------------------------------------------------------------------

function empty(now: number): FixtureState {
  return baseState("empty", now);
}

function firstRun(now: number): FixtureState {
  const state = baseState("first-run", now);
  state.settings = defaultSettings(null);
  state.seenTools = [];
  state.gitCacheEntries = 0;
  const plan: Array<[string, string[], boolean, string[]]> = [
    // name, tools holding it, divergent copies?, descriptions (one per divergent copy)
    ["frontend-design", ["claude_code", "cursor"], false, ["Distinctive production-grade frontends"]],
    ["pdf", ["claude_code"], false, ["Read, fill and merge PDF files"]],
    ["tdd", ["claude_code", "codex", "pi"], false, ["Test-driven development, red-green-refactor"]],
    ["systematic-debugging", ["claude_code", "pi"], false, ["Find the root cause before fixing anything"]],
    ["handoff", ["claude_code", "pi"], true, [
      "Compact the conversation into a handoff document",
      "Write a short handoff note for the next session",
    ]],
    ["ego-browser", ["claude_code", "codex", "amp"], false, ["Drive the operator's own browser"]],
    ["commit-message", ["codex", "gemini_cli"], true, [
      "Conventional Commits with a scope and a body",
      "Short imperative commit subjects, no body",
    ]],
    ["mcp-builder", ["cursor"], false, ["Build Model Context Protocol servers"]],
    ["writing-plans", ["claude_code"], false, ["Turn a spec into an implementation plan"]],
    ["web-design-guidelines", ["cursor", "codex"], false, ["Review UI code against web interface guidelines"]],
    ["release-notes", ["pi"], false, ["Draft release notes from merged pull requests"]],
    ["sql-review", ["gemini_cli", "claude_code"], true, [
      "Review SQL for injection and N+1 queries",
      "Review SQL migrations for locking and rollback",
    ]],
  ];
  plan.forEach(([name, tools, divergent, descriptions], groupIndex) => {
    tools.forEach((tool, i) => {
      const linkBack = !divergent && i > 0 && name.length % 2 === 0 ? tools[0] : undefined;
      state.foreign.push({
        ...foreign(tool, name, divergent ? `${name} variant ${i}` : `${name} body`, linkBack),
        description: descriptions[divergent ? i : 0] ?? null,
        // Spread over the last weeks; a Conflict's copies were edited apart.
        modifiedAt: now - (((groupIndex * 5 + i * 9) % 30) + 2) * 7 * HOUR,
      });
    });
  });
  // Two names Skills Hub already manages (the review's Replace / Leave
  // groups): `tdd`'s copies are someone's fork, so Replace answers askable
  // TARGET_EXISTS rows; `frontend-design`'s copies are byte-identical to the
  // managed skill, so Replace links them silently.
  state.skills = [
    makeSkill(
      { name: "tdd", description: "Test-driven development, red-green-refactor", source: { kind: "git", repo: "mattpocock/skills" } },
      now,
      0,
    ),
    makeSkill(
      { name: "frontend-design", description: "Distinctive production-grade frontends", source: { kind: "imported", fromTool: "claude_code" } },
      now,
      1,
    ),
  ];
  const frontendDesign = state.skills[1];
  for (const dir of state.foreign) {
    if (dir.name === "frontend-design") dir.fingerprint = frontendDesign.contentHash;
  }
  // A manifest the scan's gate refuses: listed disabled, never importable.
  state.foreign.push({ ...foreign("cursor", "broken-skill", "no frontmatter at all"), invalid: "invalid_frontmatter" });
  return state;
}

// ---------------------------------------------------------------------------
// failures — every report fold has something to say
// ---------------------------------------------------------------------------

const RATE_LIMITED: CommandError = { code: "RATE_LIMITED", resetMinutes: 12 };

function failures(now: number): FixtureState {
  const state = baseState("failures", now);
  // Windsurf is selected but no longer detected: every global sync reports
  // it skipped (TOOL_NOT_INSTALLED) — the operator's stale-selection signal.
  state.settings = defaultSettings([...ALL, "windsurf"]);
  // Kimi and Amp share ~/.config/agents/skills, which refuses writes.
  state.unwritableTools = ["amp", "kimi_cli"];
  state.unwritableProjectTools = ["prj-monorepo:agents_skills"];
  // Clean Now: two cached repos are in an acquisition's hands and skipped.
  state.gitCacheEntriesInUse = 2;
  // quartermaster's first view is read while a mutation holds the guard:
  // the matrix says its statuses may be out of date (Refresh view clears it).
  state.unreconciledViews = ["prj-quartermaster"];
  state.lockedPaths = [`${globalRoot("claude_code")}/release-train`];
  state.repos.push(
    { slug: "corp/private-skills", candidates: [], listingError: { code: "GIT_CLONE_FAILED", kind: "auth", detail: "remote: Repository not found.\nfatal: Authentication failed for 'https://github.com/corp/private-skills/'" } },
    { slug: "rate/limited", candidates: [], listingError: RATE_LIMITED },
    // Add of a multi-skill repo with two collisions raises one ask (D12,
    // ticket 04): lint-staged-rules and changelog-writer already have
    // hand-made folders in Claude Code's skills dir (seeded below).
    // release-notes' first acquisition is rate-limited and a retry lands it
    // (ticket 16: a partial failure is retryable in the Add dialog).
    collideKit(),
  );
  const git = (repo: string) => ({ kind: "git" as const, repo });
  const specs: SkillSpec[] = [
    // tdd's Amp/Kimi rows are copies in the unwritable shared dir: every
    // Propagation retries and fails them. using-git-worktrees' errored rows
    // are links: Propagation skips them (`link_follows_source`), a re-sync is
    // the operator's repair.
    { name: "tdd", description: "Red-green-refactor, one failing test at a time", source: git("obra/superpowers"), synced: without("amp", "kimi_cli"), errored: ["amp", "kimi_cli"], copyTools: ["amp", "kimi_cli"] },
    { name: "using-git-worktrees", description: "Isolate feature work in git worktrees", source: git("obra/superpowers"), synced: ["claude_code", "codex", "pi"], errored: ["amp", "kimi_cli", "cursor"] },
    { name: "frontend-design", description: "Build distinctive, production-grade frontend interfaces", source: git("anthropics/skills"), synced: without("amp", "kimi_cli"), acquisition: { upstreamChanged: true } },
    { name: "docx", description: "Create and edit Word documents with tracked changes", source: git("anthropics/skills"), synced: ALL, unlocatable: "central_missing" },
    { name: "local-notes", description: "Keep running notes in the project's docs folder", source: { kind: "local", path: `${HOME}/Projects/notes-skill` }, synced: ["claude_code", "pi"], unlocatable: "source_missing" },
    // Skill health (D9) is seeded on the skills whose last operation failed
    // exactly as their state says it would: scratchpad's Restore cannot find
    // its source, pr-review's Update was rate-limited, deprecated-helper's
    // Re-point to the private repo was refused, release-train's Delete kept
    // the locked Claude Code copy.
    { name: "scratchpad", description: "A scratch skill that lived in a deleted folder", source: { kind: "local", path: `${HOME}/Downloads/scratchpad` }, synced: ["claude_code"], unlocatable: "source_missing", centralGone: true, health: { kind: "restore_failed", error: { code: "SOURCE_PATH_MISSING", path: `${HOME}/Downloads/scratchpad` }, hoursAgo: 30 } },
    { name: "pr-review", description: "Review a pull request against the team checklist", source: git("mattpocock/skills"), synced: without("amp", "kimi_cli"), acquisition: { fail: RATE_LIMITED }, health: { kind: "fetch_failed", error: RATE_LIMITED, hoursAgo: 2 } },
    { name: "deprecated-helper", description: "Helper removed upstream last month", source: git("mattpocock/skills"), synced: ["claude_code", "codex"], acquisition: { fail: { code: "GITHUB_SKILL_NOT_FOUND", url: "https://github.com/mattpocock/skills/tree/main/skills/deprecated-helper" } }, health: { kind: "repoint_failed", error: { code: "GIT_CLONE_FAILED", kind: "auth", detail: "remote: Repository not found.\nfatal: Authentication failed for 'https://github.com/corp/private-skills/'" }, hoursAgo: 5 } },
    { name: "corp-conventions", description: "Company coding conventions", source: git("corp/private-skills"), synced: ["claude_code", "cursor"], acquisition: { fail: { code: "GIT_CLONE_FAILED", kind: "auth", detail: "fatal: Authentication failed for 'https://github.com/corp/private-skills/'" } } },
    { name: "mirror-scripts", description: "Scripts mirrored from an internal host", source: git("corp/mirror-scripts"), synced: ["claude_code"], acquisition: { fail: { code: "GIT_CLONE_FAILED", kind: "tls", detail: "SSL certificate problem: self-signed certificate in certificate chain" } } },
    { name: "alias-skill", description: "Upstream points this skill at a path outside the repo", source: git("some-org/aliases"), synced: ["claude_code"], acquisition: { fail: { code: "SYMLINK_ESCAPES_REPO", subpath: "skills/alias-skill", target: "/etc/passwd" } } },
    // An Edit (user-only) on a base of user-and-model; upstream now declares
    // model-only, so the next Update reports the Edit conflict and records
    // model-only as the base — card and report read the same upstream.
    { name: "design-tokens", description: "Keep design tokens in sync across platforms", source: git("some-org/design-tokens"), synced: without("amp", "kimi_cli"), override: { mode: "user-only" }, acquisition: { upstreamChanged: true, upstreamInvocation: "model-only" } },
    { name: "flaky-upstream", description: "Upstream force-pushes during every update", source: git("some-org/flaky"), synced: ["claude_code", "codex"], acquisition: { skip: "stale_acquisition" } },
    { name: "release-train", description: "Cut and ship a release train", source: git("acme/release-train"), synced: ["claude_code", "codex", "pi"], mode: "copy", health: { kind: "delete_incomplete", error: { code: "REMOVAL_PERMISSION_DENIED", path: `${globalRoot("claude_code")}/release-train`, detail: `Permission denied (os error 13): ${globalRoot("claude_code")}/release-train` }, hoursAgo: 1 } },
    { name: "legacy-lint", description: "Imported from Cursor during onboarding", source: { kind: "imported", fromTool: "cursor" }, synced: ["cursor", "claude_code"] },
    { name: "mystery-skill", description: "Imported; the harness it came from was not recorded", source: { kind: "imported", fromTool: null }, synced: ["claude_code"] },
    { name: "windsurf-rules", description: "Deployed to Windsurf before it was uninstalled", source: git("some-org/windsurf-rules"), synced: ["windsurf", "claude_code"] },
    { name: "zod-schema-first", description: "Design API boundaries schema-first with Zod", source: git("mattpocock/skills"), synced: ["claude_code"] },
    { name: "prisma-review", description: "Review Prisma schemas and queries for N+1 and missing indexes", source: git("mattpocock/skills"), synced: [] },
    // Disabled at both grains (round 19 D8). noisy-linter is off on Codex and
    // Cursor only: Refresh reports both `skipped: disabled` and never brings
    // them back. retired-playbook is off everywhere — its global
    // rows and its quartermaster assignment are all `disabled`.
    { name: "noisy-linter", description: "Lint on every keystroke; switched off where it gets in the way", source: git("some-org/noisy-linter"), synced: ["claude_code", "pi"], disabled: ["codex", "cursor"] },
    { name: "retired-playbook", description: "An incident playbook kept for reference, off everywhere", source: git("some-org/playbooks"), synced: ["claude_code", "codex"], skillDisabled: true },
    // Skill health, the other kinds (appended, so earlier ids are stable):
    // an Update kept the Edit over a disagreeing upstream; an import whose
    // original sat in the unwritable shared dir; a first sync into that dir
    // failed and recorded `error` rows that own nothing (D9).
    { name: "api-style", description: "House style for REST and RPC endpoints", source: git("some-org/api-style"), synced: ["claude_code", "codex"], invocation: "model-only", override: { mode: "user-only", conflict: true }, health: { kind: "edit_conflict", error: { code: "EDIT_CONFLICT", baseMode: "user-and-model", upstreamMode: "model-only", overrideMode: "user-only" }, hoursAgo: 20 } },
    { name: "shell-aliases", description: "Imported from Amp; the original could not be removed", source: { kind: "imported", fromTool: "amp" }, synced: ["claude_code"], health: { kind: "import_failed", error: { code: "REMOVAL_PERMISSION_DENIED", path: `${globalRoot("amp")}/shell-aliases`, detail: `Permission denied (os error 13): ${globalRoot("amp")}/shell-aliases` }, hoursAgo: 48 } },
    { name: "json-canvas", description: "Read and write JSON Canvas files", source: git("some-org/json-canvas"), synced: ["claude_code", "pi"], failedFirstSync: ["amp", "kimi_cli"] },
    // A partial Disable of Amp's folder (round 20 t09 review round 4): the
    // pre-1.4.0 Kimi Code row settled `disabled`, the folder row's removal
    // failed and it still owns its copy. The folder shows the failure and
    // offers finishing the Disable.
    { name: "half-off", description: "Switched off on Amp's folder; one removal did not finish", source: git("some-org/half-off"), synced: ["claude_code"], errored: ["amp"], disabled: ["kimi_cli"] },
  ];
  state.skills = specs.map((spec, i) => makeSkill(spec, now, i));
  state.projects = [
    makeProject(
      {
        id: "prj-monorepo",
        path: `${HOME}/Projects/monorepo`,
        tools: ["claude_code", "agents_skills", "windsurf"],
        ageDays: 60,
        assignments: [
          { skill: "tdd", tool: "claude_code" },
          { skill: "tdd", tool: "agents_skills", status: "error", lastError: "Permission denied (os error 13): /Users/alex/Projects/monorepo/.agents/skills/tdd" },
          { skill: "frontend-design", tool: "claude_code", status: "stale" },
          { skill: "frontend-design", tool: "windsurf", status: "missing", mode: "copy" },
          { skill: "release-train", tool: "claude_code", status: "pending" },
          // Deployed before .agents/skills went read-only: removing the
          // project (or unassigning it) fails and keeps the row (ADR-0002).
          { skill: "release-train", tool: "agents_skills" },
          { skill: "docx", tool: "claude_code", status: "missing" },
          { skill: "design-tokens", tool: "claude_code", status: "stale" },
        ],
      },
      state.skills,
      now,
    ),
    makeProject(
      {
        id: "prj-archived-app",
        path: `${HOME}/Projects/archived-app`,
        pathExists: false,
        tools: ["claude_code"],
        ageDays: 200,
        assignments: [
          { skill: "tdd", tool: "claude_code", status: "missing" },
          { skill: "pr-review", tool: "claude_code", status: "missing" },
        ],
      },
      state.skills,
      now,
    ),
    makeProject(
      {
        id: "prj-quartermaster",
        path: `${HOME}/Projects/quartermaster`,
        tools: ["claude_code", "pi"],
        ageDays: 25,
        assignments: [
          { skill: "tdd", tool: "claude_code" },
          { skill: "using-git-worktrees", tool: "pi" },
          { skill: "retired-playbook", tool: "claude_code", status: "disabled" },
        ],
      },
      state.skills,
      now,
    ),
    makeProject(
      { id: "prj-empty-shell", path: `${HOME}/Projects/empty-shell`, tools: [], ageDays: 3, assignments: [] },
      state.skills,
      now,
    ),
  ];
  state.foreign = [
    // Occupied targets: syncing these skills there raises the overwrite ask.
    foreign("cursor", "zod-schema-first", "cursor zod"),
    foreign("cursor", "prisma-review", "cursor prisma"),
    foreign("codex", "prisma-review", "codex prisma"),
    foreign("gemini_cli", "frontend-design", "gemini frontend"),
    foreign("claude_code", "ts-reset", "a hand-written ts-reset"),
    // Onboarding: a name taken by a Managed skill (a managed-name group),
    // a conflicting group, an original in the unwritable shared dir, and an
    // invalid manifest (listed apart by the scan's gate).
    foreign("pi", "tdd", "pi's tdd fork"),
    foreign("claude_code", "sql-review", "sql review A"),
    foreign("gemini_cli", "sql-review", "sql review B"),
    foreign("amp", "commit-message", "commit-message v1"),
    foreign("codex", "commit-message", "commit-message v1"),
    { ...foreign("cursor", "broken-skill", "no frontmatter at all"), invalid: "invalid_frontmatter" },
    // acme/collide-kit: two of its three candidates collide on install.
    foreign("claude_code", "lint-staged-rules", "a hand-made lint-staged-rules"),
    foreign("claude_code", "changelog-writer", "an older changelog-writer"),
  ];
  return state;
}

const BUILDERS: Record<ScenarioName, (now: number) => FixtureState> = {
  rich,
  empty,
  "first-run": firstRun,
  failures,
  registry,
  redeploy,
  harnesses,
};

export function buildScenario(name: ScenarioName, now = Date.now()): FixtureState {
  return BUILDERS[name](now);
}

