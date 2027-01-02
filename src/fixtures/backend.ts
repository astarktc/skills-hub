// FixtureBackend — every backend command as a typed handler over the
// in-memory `FixtureState`. Mutations mutate the state and answer the real
// report/view shapes; the Channel-streaming commands tick simulated progress
// on a timer. `FIXTURE_HANDLERS satisfies FixtureHandlers` makes the table
// exhaustive over the generated `commands`: a new backend command without a
// fixture handler fails `npm run build`.
//
// Dev-only. `src/lib/tauri.ts` reaches this module through a dynamic import
// behind `import.meta.env.VITE_MOCK_BACKEND === "1"`, which production builds
// fold to false — none of it ships.

import type { Channel } from "@tauri-apps/api/core";
import type {
  AppSettings,
  BatchSyncPolicyDto,
  BatchSyncSkillDto,
  BatchTargetOutcome,
  BatchTargetStatus,
  CandidateMatch,
  CloudSync,
  CommandError,
  FileComparison,
  OccupantOwner,
  DisableScope,
  EnableReport,
  GitSkillCandidate,
  GlobalFolderCatalog,
  ImportGroupOutcome,
  ImportGroupStatus,
  ImportPolicyDto,
  ImportProgressDto,
  AssignmentDecision,
  BatchSyncOverrideDto,
  InstallBatchReport,
  InstallCandidateOutcome,
  InstallProgressDto,
  InstallRequest,
  InstallResult,
  InvocationEditConflict,
  InvocationMode,
  LibraryDestinationRefusal,
  LibraryMoveProgress,
  LibraryMoveResultDto,
  ManagedSkillDto,
  OnboardingGroup,
  OnboardingPlan,
  OnboardingSelectionDto,
  OriginalOutcome,
  ProjectDto,
  ProjectSyncOutcome,
  ProjectSyncOutcomeStatus,
  ProjectSyncReport,
  ProjectSyncStatus,
  ProjectViewDto,
  PropagationOutcome,
  LeftBehindCopy,
  RedeployAnswer,
  RedeployPreview,
  RedeployProgress,
  RedeployReport,
  RedeployRequest,
  RedeployResultDto,
  PropagationScope,
  PropagationSkip,
  RefreshProgressDto,
  RefreshReport,
  RelinkOutcome,
  RelinkStatus,
  RemovalReport,
  RemovalTargetOutcome,
  RepointTarget,
  RowRef,
  SettingUpdate,
  SharedFolder,
  SharedFolderPreferenceSave,
  SkillMoveOutcome,
  SkillMutationResultDto,
  SkillOutcomeKind,
  SkillRefreshOutcome,
  SkillRefreshStatus,
  SyncMode,
  SyncProgressDto,
  TargetDecision,
  ToolInfoDto,
  ToolStatusDto,
} from "../bindings";
import type { CommandName, Commands } from "../lib/tauri";
import {
  HOME,
  basename,
  expandHome,
  fingerprint,
  globalRoot,
  folderHarnesses,
  globalFolderOf,
  globalSharers,
  isFolderRow,
  isRetiredKey,
  ownFolderOf,
  servingFolderOf,
  projectEntryKey,
  projectFolderOf,
  totalStatus,
  hashFiles,
  isProjectToolInstalled,
  foldFolderRows,
  projectCatalog,
  projectToolDir,
  skillFiles,
  toolByKey,
  toolLabelOf,
  type FixtureFile,
  type FixtureProject,
  type FixtureRedeployMove,
  type FixtureSkill,
  type StoredAssignment,
  type StoredTarget,
  type FixtureState,
} from "./model";
import { DUPLICATE_READS, OWN_COPY_WINS, READER_REGISTRY, TOOL_REGISTRY, VIRTUAL_GROUP_KEY } from "./registry";

/**
 * A plausible detect dir for the fixture's placement facts: the global dir's
 * configuration root (`.claude/skills` → `.claude`, `.config/goose/skills` →
 * `.config/goose`). The real list is the registry's `detect_dirs`.
 */
function fixtureDetectDir(globalDir: string): string {
  const parts = globalDir.split("/");
  return parts[0] === ".config" ? parts.slice(0, 2).join("/") : parts[0];
}

type Handler<K extends CommandName> = (
  ...args: Parameters<Commands[K]>
) => Promise<Awaited<ReturnType<Commands[K]>>>;

/** One handler per generated command, typed by the command's own signature. */
export type FixtureHandlers = { [K in CommandName]: Handler<K> };

export type FixtureBackendOptions = {
  /** Multiplier on every simulated latency; tests pass 0. */
  latencyScale?: number;
  /** Clock for timestamps (defaults to `Date.now`). */
  now?: () => number;
  /** How to wait `ms` of simulated latency (defaults to `setTimeout`). */
  sleep?: (ms: number) => Promise<void>;
};

/** A progress sink: the real `Channel`, or anything with an `onmessage`. */
type ProgressSink<T> = Pick<Channel<T>, "onmessage">;

const permissionDeniedText = (path: string) => `Permission denied (os error 13): ${path}`;
/** A removal the OS refuses for lack of permission — typed like Rust's
 * `sync_engine::remove_path_any` (`REMOVAL_PERMISSION_DENIED`, BACKLOG #76). */
/** Rust `skill_files::OCCUPANT_FILES_MAX`: a folder in the way lists this many files at most. */
const OCCUPANT_FILES_MAX = 500;

const PERMISSION_DENIED = (path: string): CommandError => ({
  code: "REMOVAL_PERMISSION_DENIED",
  path,
  detail: permissionDeniedText(path),
});

export function createFixtureBackend(
  state: FixtureState,
  options: FixtureBackendOptions = {},
) {
  const scale = options.latencyScale ?? 1;
  const now = options.now ?? (() => Date.now());
  const sleep =
    options.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)));
  /** Explore previews: cache path → bytes (not part of the library). */
  const previews = new Map<string, FixtureFile[]>();

  const pause = (ms: number) => (ms * scale > 0 ? sleep(ms * scale) : Promise.resolve());
  /** One progress step, sized so a long batch still finishes in ~4s. */
  const step = (total: number) => pause(Math.max(25, Math.min(260, 4000 / Math.max(total, 1))));
  const emit = <T>(sink: ProgressSink<T>, tick: T) => {
    sink.onmessage(tick);
  };
  const fail = (error: CommandError): never => {
    throw error;
  };
  const clone = <T>(value: T): T => structuredClone(value);
  const newId = (prefix: string) => {
    state.nextId += 1;
    return `${prefix}-${state.nextId.toString(36)}`;
  };

  // -------------------------------------------------------------------------
  // Lookups
  // -------------------------------------------------------------------------

  const findSkill = (id: string): FixtureSkill =>
    state.skills.find((s) => s.dto.id === id) ??
    fail({ code: "NOT_FOUND", kind: "skill", id });

  const findProject = (id: string): FixtureProject =>
    state.projects.find((p) => p.id === id) ??
    fail({ code: "NOT_FOUND", kind: "project", id });

  /**
   * The listing (Rust `skill_catalog`): each skill's projects are derived from
   * the project world's assignment rows at read time — one pass, ordered by
   * project name then id, each project's rows by Tool key — never stored on
   * the skill, so no project mutation can leave them stale.
   */
  const skillsDto = (): ManagedSkillDto[] => {
    const bySkill = new Map<string, ManagedSkillDto["projects"]>();
    const projects = [...state.projects].sort(
      (a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || a.id.localeCompare(b.id),
    );
    for (const project of projects) {
      const rows = [...project.assignments].sort((a, b) => a.tool.localeCompare(b.tool));
      for (const row of rows) {
        const list = bySkill.get(row.skill_id) ?? [];
        let entry = list.find((p) => p.project_id === project.id);
        if (!entry) {
          entry = { project_id: project.id, project_name: project.name, deployments: [] };
          list.push(entry);
        }
        entry.deployments.push({ tool: row.tool, status: row.status, synced_at: row.synced_at, disabled: false, deployed: false });
        bySkill.set(row.skill_id, list);
      }
    }
    // Rust `skill_catalog`: one Deployment per folder, keyed by the folder.
    for (const list of bySkill.values())
      for (const entry of list) entry.deployments = foldFolderRows(entry.deployments, projectFolderOf);
    return state.skills.map((s) => {
      const dto = clone(s.dto);
      // The wire row's own fields only: what a row deployed is internal
      // evidence, never on the wire.
      const wire = dto.targets.map(({ tool, mode, status, target_path, synced_at }) => ({
        tool,
        mode,
        status,
        target_path,
        synced_at,
      }));
      return {
        ...dto,
        targets: foldFolderRows(wire, globalFolderOf),
        projects: bySkill.get(s.dto.id) ?? [],
      };
    });
  };

  const isInstalled = (tool: string) => state.installedTools.includes(toolByKey(tool)?.key ?? tool);

  const nameTaken = (name: string) =>
    state.skills.some((s) => s.dto.name.toLowerCase() === name.toLowerCase());
  // The backend's one name rule (`placement::is_folder_name`), as far as a
  // fixture name can break it: a skill's name is one folder name.
  const isFolderName = (name: string) => name !== "" && name !== "." && name !== ".." && !/[/\\\0]/.test(name);

  const insideToolDir = (path: string) =>
    TOOL_REGISTRY.find((tool) => path.startsWith(`${globalRoot(tool.key)}/`));

  // -------------------------------------------------------------------------
  // Creating skills (finalize)
  // -------------------------------------------------------------------------

  const finalize = (input: {
    name: string;
    description: string;
    sourceType: "git" | "local" | "imported";
    sourceRef: string | null;
    importedFrom?: string | null;
    invocation?: InvocationMode;
    hashOverride?: string;
  }): FixtureSkill => {
    if (!isFolderName(input.name)) fail({ code: "SKILL_NAME_INVALID", name: input.name });
    if (nameTaken(input.name)) fail({ code: "SKILL_EXISTS", name: input.name });
    const files = skillFiles(input.name, input.description, input.invocation ?? "user-and-model");
    const at = now();
    const skill: FixtureSkill = {
      dto: {
        id: newId("skill"),
        name: input.name,
        description: input.description,
        source_type: input.sourceType,
        source_ref: input.sourceRef,
        imported_from_tool: input.importedFrom ?? null,
        central_path: `${state.settings.central_repo_path}/${input.name}`,
        created_at: at,
        updated_at: at,
        last_sync_at: null,
        status: "ok",
        invocation_mode: input.invocation ?? "user-and-model",
        invocation_override: null,
        targets: [],
        disabled_at: null,
        refreshable: input.sourceType !== "imported",
        unlocatable: null,
        detachable: input.sourceType === "local",
        health: null,
        projects: [],
      },
      files,
      contentHash: input.hashOverride ?? hashFiles(files),
      acquisition: {},
    };
    state.skills.push(skill);
    return skill;
  };

  const installResult = (skill: FixtureSkill): InstallResult => ({
    skill_id: skill.dto.id,
    name: skill.dto.name,
    central_path: skill.dto.central_path,
    content_hash: skill.contentHash,
  });

  /**
   * A folder in a target's way, with what the one overwrite ask shows
   * (Rust `sync_engine::Occupant`, D12): every seeded occupant was last
   * modified three days before the fixture's clock.
   */
  const targetExists = (path: string, sameContent = false, skill?: FixtureSkill): CommandError => {
    reportOccupant(path, sameContent, skill);
    return {
      code: "TARGET_EXISTS",
      path,
      modifiedAt: now() - 3 * 24 * 60 * 60 * 1000,
      sameContent,
      owner: ownerAt(path, skill),
    };
  };

  /**
   * Who put the folder at `path` there (Rust `ownership::recorded_owner`): a
   * live global row of another skill recording that path, or not ours.
   */
  const ownerAt = (path: string, asking?: FixtureSkill): OccupantOwner => {
    for (const skill of state.skills) {
      if (skill === asking) continue;
      const row = skill.dto.targets.find(
        (t) => t.target_path === path && t.status === "synced" && t.synced_at !== null,
      );
      if (row) return { kind: "deployment", skillName: skill.dto.name, tool: row.tool, projectId: null };
    }
    return { kind: "foreign" };
  };

  /**
   * Rust `core::occupants`: a folder an ask reported, with what is in it (the
   * fixture's stand-in for the disk) — the skill's files with an edit and a
   * file of its own, unless it is byte-identical. Only these are read.
   */
  const reportOccupant = (path: string, sameContent: boolean, skill?: FixtureSkill) => {
    if (state.reportedOccupants[path]) return;
    const base = skill?.files ?? skillFiles(basename(path), "A folder Skills Hub did not write", "user-and-model");
    state.reportedOccupants[path] = sameContent
      ? clone(base)
      : [
          ...base.map((file) =>
            file.path.toLowerCase() === "skill.md"
              ? { ...file, content: file.content.replace("## When to use", "Edited by hand, outside Skills Hub.\n\n## When to use") }
              : file,
          ),
          { path: "NOTES.md", content: "Local notes, written by hand.\n" },
        ];
  };

  // -------------------------------------------------------------------------
  // Global sync
  // -------------------------------------------------------------------------

  /**
   * The rows describing the global folder `folder` — its own, plus any a
   * pre-1.4.0 scenario wrote once per shared-dir sibling (Rust
   * `placement::row_folder`).
   */
  const folderRows = (skill: FixtureSkill, folder: string) =>
    skill.dto.targets.filter((t) => globalFolderOf(t.tool) === folder);

  /**
   * One row the batch acts on, by its key, and the skill's place in the
   * folder now (Rust `global_sync::destination`: the folder root plus the
   * current name — never a stale recorded path).
   */
  type BatchRow = { key: string; path: string };
  /** Enable's first-sync plan (Rust `FirstSyncRow`): rows taken, by skill and key. */
  type FirstSyncRow = { skillId: string; key: string };
  /**
   * Rust `FirstSyncGrain`: a pair turns its folder back on (an unreached
   * legacy row is dropped; a reachable folder with no reached row gets its
   * new row); a skill re-syncs each taken row (an unreached one is reported).
   */
  type FirstSyncPlan = { rows: readonly FirstSyncRow[]; grain: "pair" | "skill" };
  /**
   * Rust `global_sync::batch_rows`. Ordinary batch: every stored row of the
   * folder reachable by its own rule (a folder row; a legacy row only when its
   * own harness is installed), else the one new row keyed by the folder.
   * Enable's plan: exactly its rows of the folder; a legacy one whose harness
   * is not installed comes back in `unreached`.
   */
  const batchRows = (
    skill: FixtureSkill,
    folder: string,
    plan: FirstSyncPlan | null,
  ): { acted: BatchRow[]; unreached: BatchRow[] } => {
    const path = `${globalRoot(folder)}/${skill.dto.name}`;
    const reached = (key: string) => isFolderRow(key) || isInstalled(key);
    if (plan) {
      const rows = plan.rows
        .filter((r) => r.skillId === skill.dto.id && globalFolderOf(r.key) === folder)
        .map((r) => ({ key: r.key, path }));
      const acted = rows.filter((r) => reached(r.key));
      if (plan.grain === "skill") return { acted, unreached: rows.filter((r) => !reached(r.key)) };
      return { acted: acted.length > 0 ? acted : [{ key: folder, path }], unreached: [] };
    }
    const acted = folderRows(skill, folder)
      .filter((t) => reached(t.tool))
      .map((t) => ({ key: t.tool, path }));
    return { acted: acted.length > 0 ? acted : [{ key: folder, path }], unreached: [] };
  };

  /** Record (or refresh) one row, under its own key at its own path (Rust `sync_skill_into_root`). */
  const recordTargets = (skill: FixtureSkill, row: BatchRow): SyncMode => {
    let stored = skill.dto.targets.find((t) => t.tool === row.key);
    if (!stored) {
      stored = { tool: row.key, mode: "symlink", status: "synced", target_path: row.path, synced_at: null, deployed_hash: null };
      skill.dto.targets.push(stored);
    }
    return deployGlobal(skill, stored, row.path);
  };

  /**
   * Rust `placement::capability_entry`: a folder some copy-only harness
   * shares is deployed by copy (Deep Agents Code), every other by link.
   */
  const globalCopyOnly = (folder: string) =>
    globalSharers(folder).some((key) => toolByKey(key)?.supportsSymlink === false);

  /**
   * One global row's successful write at `path` (Rust `TargetTransition::
   * SyncCompleted` / `Recorded`): the mode its folder's capability gives, and
   * — a copy — the identity it deployed, the evidence a later removal or
   * replacement checks the folder against (ADR-0007).
   */
  const deployGlobal = (skill: FixtureSkill, row: StoredTarget, path: string): SyncMode => {
    const at = now();
    const mode: SyncMode = globalCopyOnly(globalFolderOf(row.tool)) ? "copy" : "symlink";
    artifacts.set(path, true);
    delete state.copyIdentities[path];
    row.status = "synced";
    row.mode = mode;
    row.synced_at = at;
    row.target_path = path;
    row.deployed_hash = mode === "copy" ? skill.contentHash : null;
    skill.dto.last_sync_at = at;
    return mode;
  };

  const foreignAt = (path: string) => state.foreign.findIndex((f) => `${globalRoot(f.tool)}/${f.name}` === path);

  /**
   * Rust `ownership::check` for one global row, at its recorded path, now:
   * `ours` only when the folder there is what the row wrote — its link, or a
   * copy still holding the identity it recorded. An operator's folder
   * (`foreign`), a copy edited since (`copyIdentities`), a copy whose row
   * recorded no identity (pre-1.4.0), or any row without a claim is not.
   * `implied` is the presence a path this backend never wrote assumes.
   */
  const globalOccupant = (row: StoredTarget, implied = ownsArtifact(row)): "absent" | "ours" | "foreign" => {
    const path = row.target_path;
    if (foreignAt(path) >= 0) return "foreign";
    if (!presentAt(path, implied)) return "absent";
    if (!ownsArtifact(row)) return "foreign";
    if (row.mode !== "copy") return "ours";
    const recorded = row.deployed_hash ?? null;
    return recorded !== null && (state.copyIdentities[path] ?? recorded) === recorded ? "ours" : "foreign";
  };

  /**
   * A folder a removal left where it was (`left_in_place`) is the operator's
   * from now on: a later sync meets it as a folder in the way, and the
   * onboarding scan lists it (Rust: the folder is simply still there).
   */
  const leaveInPlace = (path: string, folder: string, identity: string | null) => {
    if (foreignAt(path) >= 0) return;
    const root = globalRoot(folder);
    if (!path.startsWith(`${root}/`)) return;
    state.foreign.push({ tool: folder, name: path.slice(root.length + 1), fingerprint: identity ?? "unrecorded", linkTarget: null });
    delete state.copyIdentities[path];
  };

  /**
   * A failed sync settles its row (Rust `global_sync::record_failed`, D9):
   * `error` — a new one owns nothing (`synced_at` null), an existing one keeps
   * its key, path and ownership. An unanswered TARGET_EXISTS never reaches
   * here (it is asked first).
   */
  const recordFailedTargets = (skill: FixtureSkill, row: BatchRow) => {
    // An existing row keeps its own path; a new one records the destination.
    const stored = skill.dto.targets.find((t) => t.tool === row.key);
    if (stored) stored.status = "error";
    else skill.dto.targets.push({ tool: row.key, mode: "symlink", status: "error", target_path: row.path, synced_at: null });
  };

  /**
   * "Keep existing" (Rust `global_sync::record_kept`): the row is recorded
   * `disabled` under its own key — an existing row only flips, a new one is a
   * marker owning nothing at the destination — and reported as declined.
   */
  const recordKept = (skill: FixtureSkill, row: BatchRow): BatchTargetStatus => {
    const stored = skill.dto.targets.find((t) => t.tool === row.key);
    if (stored) {
      // The folder in its way is not its own: the row gives its path up
      // (ADR-0007).
      stored.status = "disabled";
      stored.synced_at = null;
      stored.deployed_hash = null;
    } else
      skill.dto.targets.push({
        tool: row.key,
        mode: "symlink",
        status: "disabled",
        target_path: row.path,
        synced_at: null,
        deployed_hash: null,
      });
    // The report row says what the operator did (Rust `record_kept`).
    return { status: "declined" };
  };

  /** One row's attempt under the overwrite rule, at the skill's place in the folder. */
  const syncPair = (
    skill: FixtureSkill,
    folder: string,
    row: BatchRow,
    overwrite: boolean,
    overwriteIfSameContent: boolean,
    answered = false,
  ): BatchTargetStatus => {
    const root = row.path.slice(0, row.path.lastIndexOf("/"));
    if (state.unwritableTools.includes(folder) || state.unwritableTools.includes(row.key)) {
      recordFailedTargets(skill, row);
      return { status: "skipped", error: { code: "TOOL_NOT_WRITABLE", tool: row.key, path: root } };
    }
    if (skill.files.length === 0) {
      recordFailedTargets(skill, row);
      return { status: "failed", error: missingSource(skill) };
    }
    const occupantIndex = foreignAt(row.path);
    // Rust `global_sync::row_evidence`: the row's own copy at the skill's
    // place is replaced only while it holds what the row deployed.
    const own = skill.dto.targets.find((t) => t.tool === row.key && t.target_path === row.path);
    const ownCopyChanged = occupantIndex < 0 && own !== undefined && own.mode === "copy" && globalOccupant(own) === "foreign";
    let replaced = false;
    if (occupantIndex >= 0 || ownCopyChanged) {
      const identity = occupantIndex >= 0 ? state.foreign[occupantIndex].fingerprint : state.copyIdentities[row.path];
      const same = identity === skill.contentHash;
      if (!(overwrite || (same && overwriteIfSameContent))) {
        return { status: "failed", error: targetExists(row.path, same, skill) };
      }
      if (occupantIndex >= 0) state.foreign.splice(occupantIndex, 1);
      replaced = true;
    }
    const mode = recordTargets(skill, row);
    const outcome = { mode_used: mode, target_path: row.path, replaced };
    // Rust `sync_row`: an answered Overwrite that replaced a folder is its own outcome kind.
    return answered && replaced ? { status: "overwritten", outcome } : { status: "synced", outcome };
  };

  /**
   * A batch policy as the core holds it (Rust `BatchPolicy`): an answer from
   * the wire names the path its ask showed; the Add flow's pre-install
   * decisions name none (`path: None`).
   */
  type FixtureBatchPolicy = Omit<BatchSyncPolicyDto, "overrides"> & {
    overrides?: (Omit<BatchSyncOverrideDto, "path"> & { path: string | null })[];
  };

  const syncBatch = async (
    skills: BatchSyncSkillDto[],
    tools: string[],
    policy: FixtureBatchPolicy,
    onProgress: ProgressSink<SyncProgressDto> | null,
    plan: FirstSyncPlan | null = null,
  ): Promise<BatchTargetOutcome[]> => {
    const outcomes: BatchTargetOutcome[] = [];
    const notInstalled = (s: BatchSyncSkillDto, tool: string, folder: string): BatchTargetOutcome => ({
      skill_id: s.skill_id,
      skill_name: s.name,
      tool_key: tool,
      folder_key: folder,
      status: { status: "skipped", error: { code: "TOOL_NOT_INSTALLED", tool } },
    });
    // One folder, one target (Rust `plan_batch_tool_targets`): every key is
    // placed in the folder serving it; every row of the folder is then acted
    // on by itself and its outcome names that row.
    const seenFolders = new Set<string>();
    const attempted: string[] = [];
    for (const requested of tools) {
      if (!toolByKey(requested)) {
        for (const s of skills) {
          outcomes.push({ skill_id: s.skill_id, skill_name: s.name, tool_key: requested, folder_key: requested, status: { status: "failed", error: { code: "UNKNOWN_TOOL", tool: requested } } });
        }
        continue;
      }
      // Enable names the folders of the rows it took; anything else asks the serving rule.
      const key = plan ? globalFolderOf(requested) : servingFolder(requested);
      if (seenFolders.has(key)) continue;
      seenFolders.add(key);
      if (!folderReachable(key)) {
        for (const s of skills) {
          // A skill Enable reports each planned row under its own key; a
          // pair names its folder.
          const keys =
            plan?.grain === "skill"
              ? plan.rows.filter((r) => r.skillId === s.skill_id && globalFolderOf(r.key) === key).map((r) => r.key)
              : [key];
          for (const tool of keys) outcomes.push(notInstalled(s, tool, key));
        }
        continue;
      }
      attempted.push(key);
    }
    const total = skills.length * attempted.length;
    let index = 0;
    for (const s of skills) {
      for (const key of attempted) {
        index += 1;
        if (onProgress) {
          emit(onProgress, { index, total, skill_name: s.name, tool: key });
          await step(total);
        }
        const skill = state.skills.find((x) => x.dto.id === s.skill_id);
        if (!skill) {
          outcomes.push({ skill_id: s.skill_id, skill_name: s.name, tool_key: key, folder_key: key, status: { status: "failed", error: { code: "NOT_FOUND", kind: "skill", id: s.skill_id } } });
          continue;
        }
        // Every row of the folder by itself (Rust `sync_skills_to_planned_tools`).
        const { acted: rows, unreached } = batchRows(skill, key, plan);
        for (const row of unreached) outcomes.push(notInstalled(s, row.key, key));
        const folderOff = isDisabledFor(skill, key);
        for (const row of rows) {
          const outcome = (status: BatchTargetStatus): BatchTargetOutcome => ({
            skill_id: s.skill_id,
            skill_name: s.name,
            tool_key: row.key,
            folder_key: key,
            status,
          });
          if (folderOff) {
            outcomes.push(outcome({ status: "skipped", error: { code: "TARGET_DISABLED", tool: row.key } }));
            continue;
          }
          // Rust `global_sync::answer_for`: the answer naming this row's own
          // key; another key of the folder only when the folder has one row.
          const forSkill = (policy.overrides ?? []).filter((o) => o.skill_id === s.skill_id);
          const answered =
            forSkill.find((o) => o.tool === row.key) ??
            (rows.length === 1 ? forSkill.find((o) => globalFolderOf(o.tool) === key) : undefined);
          // Rust `sync_row`: an answer applies to the path its ask showed; a
          // destination that moved since (the skill renamed) makes it stale —
          // nothing touched, nothing recorded.
          if (answered?.path != null && answered.path !== row.path) {
            outcomes.push(outcome({ status: "failed", error: { code: "NOT_FOUND", kind: "target", id: answered.path } }));
            continue;
          }
          const answer = answered?.decision;
          if (answer === "keep") {
            outcomes.push(outcome(recordKept(skill, row)));
            continue;
          }
          const overwrite = (policy.overwrite ?? false) || answer === "overwrite";
          outcomes.push(
            outcome(
              syncPair(skill, key, row, overwrite, policy.overwrite_if_same_content ?? false, answer === "overwrite"),
            ),
          );
        }
      }
    }
    return outcomes;
  };

  /**
   * The batch's Disabled rule (Rust `sync_skills_to_planned_tools`): a skill
   * disabled at skill grain, or any `disabled` row of the folder, skips every
   * row of it — one shared artifact. The rule only ever withholds a write.
   */
  const isDisabledFor = (skill: FixtureSkill, folder: string) =>
    skill.dto.disabled_at !== null || folderRows(skill, folder).some((t) => t.status === "disabled");

  /** The folder serving a harness now (Rust `placement::global_serving_folder`): where a new Deployment of it goes. */
  const servingFolder = (key: string) => servingFolderOf(state.settings, key);
  const servedBy = (folder: string) => folderHarnesses(state.settings, folder);
  /**
   * Rust `Placement::folder_reachable`: a detected harness is served by the folder, or it
   * is, or was until a correction, that harness's own — where its rows are until moved.
   */
  const folderReachable = (folder: string) =>
    TOOL_REGISTRY.some(
      ({ key }) => isInstalled(key) && [servingFolder(key), ownFolderOf(key), globalFolderOf(key)].includes(folder),
    );
  const isReaderDetected = (key: string) => state.detectedReaders.includes(key);

  /** Effective global target set: the recorded selection, else every detected Tool. */
  const effectiveTargets = () =>
    state.settings.global_selected_tools_corrupt ? [] : (state.settings.global_selected_tools ?? state.installedTools);

  // -------------------------------------------------------------------------
  // Artifact removal
  // -------------------------------------------------------------------------

  // Artifact removal (Rust `artifact_removal::execute_unlocked`). One presence
  // rule — an absent artifact is removed trivially — and one settlement rule:
  // a present artifact that cannot be removed (a locked path, or a parent
  // dir that refuses writes: unlinking needs write access to the dir) keeps
  // its rows with Sync status `error` (ADR-0002).
  //
  // Presence is modelled by path, independent of any row's lifecycle status
  // (Rust asks `symlink_metadata`, never the row): every successful write
  // sets it, only a successful removal clears it, and a failed removal leaves
  // it set — so a retry on the same locked path fails again. A path this
  // backend never wrote or removed falls back to what the scenario's rows
  // imply: a global artifact is there unless every row describing it is
  // `disabled`; an assignment's when it was deployed (`synced`/`stale`) in an
  // existing folder.
  //
  // Ownership (Rust `core::ownership`, ADR-0007), independent of the row's
  // status: a row claims its path once the app materialised it
  // (`synced_at !== null`) until a successful Disable or a Keep answer gives
  // it up — and even a claim never reaches a folder the app did not put there
  // (`foreign`, `projectOccupants`): that is left in place, or asked about. A
  // row with no claim (a `disabled` marker, or one a failed Enable turned
  // `error`) is a marker: removal never plans its path, and re-sync /
  // Propagation never overwrite it. Once the whole scope succeeded, Delete clears the row alone
  // and Disable records it `disabled`; until then it keeps status and
  // `last_error`.

  /** Artifact presence by path (see above). */
  const artifacts = new Map<string, boolean>();
  const presentAt = (path: string, implied: boolean) => artifacts.get(path) ?? implied;

  /**
   * `delete` is every removal's settlement; `disable` keeps the removed rows
   * with status `disabled` (Rust `Settlement::Disable`) and skips rows that
   * are already disabled. A failure keeps the row `error` either way.
   */
  type Settle = "delete" | "disable";

  /** A row owning no artifact, set aside by planning, cleared with its scope. */
  type Marker = { row: RowRef; clear: () => void; disable: () => void };
  /**
   * One removal scope's settled targets, its set-aside markers, and the
   * markers a Disable recorded `disabled` (Rust `disabled_markers`).
   */
  type Removal = { targets: RemovalTargetOutcome[]; markers: Marker[]; disabled?: RowRef[] };

  const ownsArtifact = (row: { synced_at: number | null }) => row.synced_at !== null;

  /** Rust `RowRef::global` / `RowRef::assignment`: the raw row plus the folder it describes. */
  const globalRowRef = (skillId: string, tool: string): RowRef => ({
    scope: "global_target",
    id: `tgt-${skillId}-${tool}`,
    skill_id: skillId,
    tool,
    folder_key: globalFolderOf(tool),
  });
  const assignmentRowRef = (a: StoredAssignment, projectId: string): RowRef => ({
    scope: "assignment",
    id: a.id,
    project_id: projectId,
    skill_id: a.skill_id,
    tool: a.tool,
    folder_key: projectFolderOf(a.tool),
  });

  /** Rust `Settlement::Disable` on markers: the row flips, no path is touched. */
  const disableMarkers = (settle: Settle, removal: Removal): Removal => {
    if (settle !== "disable") return removal;
    const disabled = failedIn(removal.targets) ? [] : removal.markers;
    for (const marker of disabled) marker.disable();
    return { targets: removal.targets, markers: [], disabled: disabled.map((marker) => marker.row) };
  };

  const removeGlobalRows = (
    skill: FixtureSkill,
    tools: string[],
    settle: Settle = "delete",
  ): Removal => {
    const byPath = new Map<string, string[]>();
    const markers: Marker[] = [];
    const inScope = skill.dto.targets.filter(
      (t) => tools.includes(t.tool) && !(settle === "disable" && t.status === "disabled"),
    );
    const scoped = new Set<object>(inScope);
    for (const row of inScope) {
      if (!ownsArtifact(row)) {
        markers.push({
          row: globalRowRef(skill.dto.id, row.tool),
          clear: () => {
            skill.dto.targets = skill.dto.targets.filter((t) => t !== row);
          },
          disable: () => {
            row.status = "disabled";
          },
        });
        continue;
      }
      byPath.set(row.target_path, [...(byPath.get(row.target_path) ?? []), row.tool]);
    }
    const targets: RemovalTargetOutcome[] = [];
    for (const [path, rowTools] of byPath) {
      const rows = rowTools.map((tool) => globalRowRef(skill.dto.id, tool));
      const described = skill.dto.targets.filter((t) => rowTools.includes(t.tool));
      // Rust `ownership::check`, right before the removal: only a folder one
      // of the rows proves its own (its link, or a copy still holding what it
      // deployed) is removed. Anything else — an operator's folder, a copy
      // edited since, a copy a pre-1.4.0 row recorded no identity for — is
      // left in place, and the rows settle.
      const implied = described.some((t) => t.status !== "disabled");
      const verdicts = described.map((t) => globalOccupant(t, implied));
      if (verdicts.includes("foreign") && !verdicts.includes("ours")) {
        const identity = state.copyIdentities[path] ?? described.find((t) => t.mode === "copy")?.deployed_hash ?? null;
        if (settle === "disable") {
          for (const row of described) {
            row.status = "disabled";
            row.synced_at = null;
            row.deployed_hash = null;
          }
        } else {
          skill.dto.targets = skill.dto.targets.filter((t) => !rowTools.includes(t.tool));
        }
        leaveInPlace(path, globalFolderOf(rowTools[0]), identity);
        targets.push({ path, rows, status: { status: "left_in_place" } });
        continue;
      }
      const present = presentAt(path, implied);
      // Rust's in-use rule: the app's artifact another live row outside the
      // removal still records stays; the rows in scope settle as removed.
      const by = present ? liveRecordersOf(path, scoped) : [];
      if (by.length > 0) {
        if (settle === "disable") {
          for (const row of described) {
            row.status = "disabled";
            row.synced_at = null;
            row.deployed_hash = null;
          }
        } else {
          skill.dto.targets = skill.dto.targets.filter((t) => !rowTools.includes(t.tool));
        }
        targets.push({ path, rows, status: { status: "kept_in_use", by } });
        continue;
      }
      const stuck = state.lockedPaths.includes(path) || rowTools.some((tool) => state.unwritableTools.includes(tool));
      if (present && stuck) {
        artifacts.set(path, true);
        for (const row of described) row.status = "error";
        targets.push({ path, rows, status: { status: "failed", error: PERMISSION_DENIED(path) } });
      } else {
        artifacts.set(path, false);
        delete state.copyIdentities[path];
        if (settle === "disable") {
          // A successful Disable gives the path up (ADR-0007).
          for (const row of described) {
            row.status = "disabled";
            row.synced_at = null;
            row.deployed_hash = null;
          }
        } else {
          skill.dto.targets = skill.dto.targets.filter((t) => !rowTools.includes(t.tool));
        }
        targets.push({ path, rows, status: { status: "removed" } });
      }
    }
    return disableMarkers(settle, { targets, markers });
  };

  // Rust `project_sync::resolve_assignment_artifact`: where the row recorded it.
  const assignmentPath = (project: FixtureProject, a: StoredAssignment) =>
    project.places?.[a.id] ?? `${projectToolDir(project, a.tool)}/${a.skill_name}`;

  /**
   * Rust `artifact_removal`'s in-use rule: the Tool keys of every live row
   * outside the removal (any skill, either scope; not `disabled`, holding its
   * claim) that records `path`, each once. The fixture has no physical
   * identity, so a path matches by its spelling; its data never puts a
   * global and a project row on one path.
   */
  const liveRecordersOf = (path: string, scoped: ReadonlySet<object>): string[] => {
    const by: string[] = [];
    const note = (tool: string) => {
      if (!by.includes(tool)) by.push(tool);
    };
    for (const skill of state.skills)
      for (const t of skill.dto.targets)
        if (!scoped.has(t) && t.status !== "disabled" && ownsArtifact(t) && t.target_path === path) note(t.tool);
    for (const project of state.projects)
      for (const a of project.assignments)
        if (!scoped.has(a) && a.status !== "disabled" && ownsArtifact(a) && assignmentPath(project, a) === path)
          note(a.tool);
    return by;
  };

  const removeAssignments = (
    project: FixtureProject,
    keep: (a: StoredAssignment) => boolean,
    settle: Settle = "delete",
  ): Removal => {
    const targets: RemovalTargetOutcome[] = [];
    const markers: Marker[] = [];
    const remaining: StoredAssignment[] = [];
    const scoped = new Set<object>(
      project.assignments.filter((a) => !keep(a) && !(settle === "disable" && a.status === "disabled")),
    );
    for (const a of project.assignments) {
      if (keep(a) || (settle === "disable" && a.status === "disabled")) {
        remaining.push(a);
        continue;
      }
      const rows = [assignmentRowRef(a, project.id)];
      if (!ownsArtifact(a)) {
        remaining.push(a);
        markers.push({
          row: rows[0],
          clear: () => {
            project.assignments = project.assignments.filter((x) => x !== a);
          },
          disable: () => {
            a.status = "disabled";
            a.last_error = null;
            a.content_hash = null;
          },
        });
        continue;
      }
      const path = assignmentPath(project, a);
      // Rust `ownership::check`: a folder in `projectOccupants` is never the
      // app's, so it is left in place and the row settles (ADR-0007).
      if (state.projectOccupants.includes(path)) {
        if (settle === "disable") {
          a.status = "disabled";
          a.last_error = null;
          a.synced_at = null;
          a.content_hash = null;
          remaining.push(a);
        }
        targets.push({ path, rows, status: { status: "left_in_place" } });
        continue;
      }
      const present = project.path_exists && presentAt(path, a.status === "synced" || a.status === "stale");
      // Rust's in-use rule (see `liveRecordersOf`).
      const by = present ? liveRecordersOf(path, scoped) : [];
      if (by.length > 0) {
        if (settle === "disable") {
          a.status = "disabled";
          a.last_error = null;
          a.synced_at = null;
          a.content_hash = null;
          remaining.push(a);
        }
        targets.push({ path, rows, status: { status: "kept_in_use", by } });
        continue;
      }
      const stuck =
        state.lockedPaths.includes(path) || state.unwritableProjectTools.includes(`${project.id}:${a.tool}`);
      if (present && stuck) {
        artifacts.set(path, true);
        a.status = "error";
        a.last_error = permissionDeniedText(path);
        remaining.push(a);
        targets.push({ path, rows, status: { status: "failed", error: PERMISSION_DENIED(path) } });
      } else {
        artifacts.set(path, false);
        if (settle === "disable") {
          // A successful Disable gives the path up (ADR-0007).
          a.status = "disabled";
          a.last_error = null;
          a.synced_at = null;
          a.content_hash = null;
          remaining.push(a);
        }
        targets.push({ path, rows, status: { status: "removed" } });
      }
    }
    project.assignments = remaining;
    return disableMarkers(settle, { targets, markers });
  };

  const failedIn = (targets: RemovalTargetOutcome[]) =>
    targets.some((t) => t.status.status === "failed");

  /**
   * The scope's report. Markers are cleared only when nothing in the whole
   * scope failed (a kept skill or project keeps its recorded intent).
   */
  const removal = (
    parts: Removal | Removal[],
    extra: Partial<Pick<RemovalReport, "central_removed" | "record_deleted">> = {},
  ): RemovalReport => {
    const all = Array.isArray(parts) ? parts : [parts];
    const targets = all.flatMap((part) => part.targets);
    const markers = all.flatMap((part) => part.markers);
    const cleared = failedIn(targets) ? [] : markers;
    for (const marker of cleared) marker.clear();
    return {
      targets,
      central_removed: false,
      record_deleted: false,
      cleared_markers: cleared.map((marker) => marker.row),
      disabled_markers: all.flatMap((part) => part.disabled ?? []),
      ...extra,
    };
  };

  // -------------------------------------------------------------------------
  // Projects
  // -------------------------------------------------------------------------

  /**
   * A project's Deployments as its listing shows them (Rust
   * `list_assignments_with_staleness`): one per (skill, folder), with the
   * folder's facts — the one fold the matrix, the count and the total read.
   */
  const projectFolders = (project: FixtureProject) =>
    foldFolderRows(clone(project.assignments), projectFolderOf, (a) => a.skill_id);

  const aggregate = (project: FixtureProject): ProjectSyncStatus => {
    // Rust `skill_store::project_aggregates`: each folder adds its total
    // status (`FolderFacts::total_status`) to `sync_status::aggregate`, in
    // which a disabled folder takes no part.
    const live = projectFolders(project)
      .map((folder) => totalStatus(folder))
      .filter((status) => status !== "disabled");
    if (live.length === 0) return "none";
    const rank = { synced: 1, pending: 2, stale: 3, error: 4 } as const;
    let worst: keyof typeof rank = "synced";
    for (const status of live) {
      const folded = status === "missing" ? "error" : (status as keyof typeof rank);
      if (rank[folded] > rank[worst]) worst = folded;
    }
    return worst;
  };

  const projectDto = (project: FixtureProject): ProjectDto => ({
    id: project.id,
    path: project.path,
    name: project.name,
    created_at: project.created_at,
    updated_at: project.updated_at,
    tool_count: project.tools.length,
    skill_count: new Set(project.assignments.map((a) => a.skill_id)).size,
    assignment_count: projectFolders(project).length,
    sync_status: aggregate(project),
    path_exists: project.path_exists,
  });

  const projectsDto = () => state.projects.map(projectDto);

  /**
   * A project's view. A project listed in `unreconciledViews` answers its
   * next view with `reconciled: false` once (Rust: the reconcile pass found
   * the mutation guard busy and returned the stored rows).
   */
  const viewOf = (project: FixtureProject): ProjectViewDto => {
    const unreconciled = state.unreconciledViews.includes(project.id);
    if (unreconciled) state.unreconciledViews = state.unreconciledViews.filter((id) => id !== project.id);
    return {
      project: projectDto(project),
      tools: project.tools.map((tool) => ({
        id: `${project.id}-tool-${tool}`,
        project_id: project.id,
        tool,
        folder_key: projectFolderOf(tool),
        rekey: rekeyOf(project, tool),
      })),
      // Rust `list_assignments_with_staleness`: one row per (skill, folder),
      // with where it still is when a redeploy would move it (`pending_places`).
      assignments: projectFolders(project).map((folder) => ({ ...folder, pending_move_from: pendingPlace(project, folder) })),
      reconciled: !unreconciled,
      // The fixture keeps statuses as its scenario wrote them: its views
      // reconcile nothing, so none rewrites a status.
      rewrote_statuses: false,
    };
  };

  /**
   * One assignment through Rust `project_sync::sync_assignment_target`.
   * `overwrite` is the operator's Overwrite answer (D12) and nothing else: a
   * folder in `projectOccupants` is never what the app put there, so a
   * re-sync or Propagation meets it as `TARGET_EXISTS` too (Rust
   * `ownership::check`, ADR-0007), the global batch's code. The app's own
   * artifact is modelled as no occupant, and is replaced as before.
   */
  const syncAssignment = (
    project: FixtureProject,
    a: StoredAssignment,
    overwrite: boolean,
  ): ProjectSyncOutcomeStatus => {
    const skill = state.skills.find((s) => s.dto.id === a.skill_id);
    const dir = projectToolDir(project, a.tool);
    const path = assignmentPath(project, a);
    let error: CommandError | null = null;
    if (!project.path_exists) error = { code: "INVALID_PATH", path: project.path, reason: "missing" };
    else if (!skill || skill.files.length === 0)
      error = { code: "INVALID_PATH", path: skill?.dto.central_path ?? a.skill_name, reason: "missing" };
    else if (state.unwritableProjectTools.includes(`${project.id}:${a.tool}`))
      error = { code: "TOOL_NOT_WRITABLE", tool: a.tool, path: dir };
    if (error) {
      a.status = "error";
      // `last_error` carries the backend's diagnostic chain (never user copy).
      a.last_error =
        error.code === "INVALID_PATH"
          ? `invalid path (${error.reason}): ${error.path}`
          : permissionDeniedText(`${dir}/${a.skill_name}`);
      return { status: "failed", error };
    }
    if (state.projectOccupants.includes(path)) {
      if (!overwrite) {
        // Typed like the global batch's collision (Rust `CommandError::from_anyhow`
        // recovers `sync_engine::TargetExistsError`); `last_error` keeps the chain.
        a.status = "error";
        a.last_error = `target already exists: "${path}"`;
        return { status: "failed", error: targetExists(path, false, skill ?? undefined) };
      }
      state.projectOccupants = state.projectOccupants.filter((p) => p !== path);
    }
    a.status = "synced";
    a.mode = "symlink";
    a.last_error = null;
    a.synced_at = now();
    artifacts.set(path, true);
    // Rust `project_sync::sync_assignment_target`: only a copy records a
    // content hash; a link follows the central copy and records none.
    a.content_hash = null;
    project.updated_at = now();
    return { status: "synced" };
  };

  const outcomeOf = (
    project: FixtureProject,
    a: StoredAssignment,
    status: ProjectSyncOutcomeStatus,
  ): ProjectSyncOutcome => ({
    assignment_id: a.id,
    project_id: project.id,
    skill_id: a.skill_id,
    skill_name: a.skill_name,
    tool: a.tool,
    folder_key: projectFolderOf(a.tool),
    status,
  });

  /** A disabled row, or any row of a skill disabled at skill grain, is skipped. */
  const skippedDisabled: ProjectSyncOutcomeStatus = { status: "skipped", reason: { reason: "disabled" } };

  /**
   * Every assignment row of `skillId` describing the project folder `tool`
   * names (Rust `project_sync::folder_assignments`): the folder's own row, and
   * any a pre-1.4.0 scenario wrote for a sibling sharing it. A mutation of
   * the folder acts on each by itself.
   */
  const folderAssignments = (project: FixtureProject, skillId: string, tool: string) => {
    const folder = projectFolderOf(tool);
    return project.assignments.filter((a) => a.skill_id === skillId && projectFolderOf(a.tool) === folder);
  };

  const assign = (project: FixtureProject, skill: FixtureSkill, tool: string): ProjectSyncOutcome => {
    // Rust `project_sync::assign_skill_to_tools`: a skill disabled at skill
    // grain gets the assignment recorded `disabled`, not synced. One row per
    // folder, keyed by it.
    const disabled = skill.dto.disabled_at !== null;
    const a: StoredAssignment = {
      id: newId(`${project.id}-asg`),
      project_id: project.id,
      skill_id: skill.dto.id,
      skill_name: skill.dto.name,
      tool: projectFolderOf(tool),
      mode: "symlink",
      status: disabled ? "disabled" : "pending",
      last_error: null,
      synced_at: null,
      content_hash: null,
      created_at: now(),
    };
    project.assignments.push(a);
    return outcomeOf(project, a, disabled ? skippedDisabled : syncAssignment(project, a, false));
  };

  /**
   * Rust `resync_project_unlocked` / bulk assign: a disabled row, or any row
   * of a skill disabled at skill grain (a failed skill Disable keeps its rows
   * `error`), is skipped before anything is written.
   */
  const isDisabledAssignment = (a: StoredAssignment) =>
    a.status === "disabled" ||
    (state.skills.find((s) => s.dto.id === a.skill_id)?.dto.disabled_at ?? null) !== null;

  /**
   * Project re-sync: a disabled assignment is skipped (see above); only the
   * app's own artifact is replaced, a folder in the way is asked about.
   */
  const resyncOne = (project: FixtureProject, a: StoredAssignment): ProjectSyncOutcomeStatus =>
    isDisabledAssignment(a) ? skippedDisabled : syncAssignment(project, a, false);

  /**
   * Rust `ProjectSyncReport::folder_missing`: every project sync (assign,
   * toggle-on, Enable, the collision retry, re-sync) leaves a project whose
   * folder is missing alone — one `folder_missing` entry, no item, its rows
   * untouched, nothing recreated (`project_ops::project_folder_exists`).
   */
  const folderMissing = (project: FixtureProject): ProjectSyncReport => ({
    items: [],
    skipped_projects: [{ project_id: project.id, reason: { reason: "folder_missing" } }],
  });

  /** Rust `ProjectSyncReport::absorb`: items appended, project skips once each. */
  const absorb = (into: ProjectSyncReport, other: ProjectSyncReport) => {
    into.items.push(...other.items);
    for (const skip of other.skipped_projects)
      if (!into.skipped_projects.some((s) => s.project_id === skip.project_id)) into.skipped_projects.push(skip);
  };

  /**
   * Rust `resync_assignments_unlocked`: a project whose folder is missing is
   * skipped whole; otherwise each given row re-syncs.
   */
  const resyncAssignments = (
    project: FixtureProject,
    rows: readonly StoredAssignment[],
  ): ProjectSyncReport =>
    project.path_exists
      ? { items: rows.map((a) => outcomeOf(project, a, resyncOne(project, a))), skipped_projects: [] }
      : folderMissing(project);

  // -------------------------------------------------------------------------
  // Disable / Enable (Rust `skill_disable`)
  // -------------------------------------------------------------------------

  /**
   * One pair: the Tool's shared-dir group when any member is installed, else
   * the row alone (removal's stored-path fallback); removed rows are kept
   * `disabled`, and a pair with no row gets a marker row — only when the
   * shared artifact settled: a failed removal mints no `disabled` sibling.
   */
  const disablePair = (skill: FixtureSkill, requested: string): Removal => {
    const folder = globalFolderOf(requested);
    const hasRow = folderRows(skill, folder).length > 0;
    if (!toolByKey(folder) && !hasRow) fail({ code: "UNKNOWN_TOOL", tool: requested });
    const out = removeGlobalRows(skill, [...new Set(folderRows(skill, folder).map((t) => t.tool))], "disable");
    if (!failedIn(out.targets) && folderRows(skill, folder).length === 0) {
      skill.dto.targets.push({
        tool: folder,
        mode: "symlink",
        status: "disabled",
        target_path: `${globalRoot(folder)}/${skill.dto.name}`,
        synced_at: null,
      });
      const marker = globalRowRef(skill.dto.id, folder);
      return { ...out, disabled: [...(out.disabled ?? []), marker] };
    }
    return out;
  };

  /** One skill everywhere: global rows, then every assignment; then the marker. */
  const disableSkill = (skill: FixtureSkill): Removal[] => {
    const out = [removeGlobalRows(skill, skill.dto.targets.map((t) => t.tool), "disable")];
    for (const project of state.projects) {
      out.push(removeAssignments(project, (a) => a.skill_id !== skill.dto.id, "disable"));
    }
    skill.dto.disabled_at ??= now();
    return out;
  };

  /**
   * Enable's first sync (Rust `skill_disable::first_sync_global`): the taken
   * rows (`plan`), each under its own key — or, a pair with no disabled row,
   * the folder as an ordinary first sync. A folder in the way is the one
   * ask's (D12) — until answered a taken row stays `disabled`, re-recorded as a
   * marker owning nothing there, and one that was not taken (a failed removal's)
   * stays as it was — and the ask's retry is the same scope with
   * the per-row decisions; any other failure is the batch's own `error` row.
   */
  const firstSync = async (
    skill: FixtureSkill,
    folders: string[],
    overrides: BatchSyncOverrideDto[],
    plan: FirstSyncPlan | null,
    taken: readonly StoredTarget[] = [],
  ) => {
    const outcomes = await syncBatch(
      [{ skill_id: skill.dto.id, name: skill.dto.name, source_path: skill.dto.central_path }],
      folders,
      {
        overwrite: false,
        overwrite_if_same_content: true,
        overrides: overrides.filter((o) => o.skill_id === skill.dto.id),
      },
      null,
      plan,
    );
    // With no row taken nothing was off, and a question does not turn it off.
    if (taken.length === 0) return outcomes;
    for (const o of outcomes) {
      if (o.status.status !== "failed") continue;
      if (skill.dto.targets.some((t) => t.tool === o.tool_key)) continue;
      if (o.status.error.code === "TARGET_EXISTS") {
        recordKept(skill, { key: o.tool_key, path: o.status.error.path });
        continue;
      }
      // A taken row the batch recorded nothing for (a stale answer) is
      // restored exactly as it was taken: still `disabled`.
      const row = taken.find((t) => t.tool === o.tool_key);
      if (row) skill.dto.targets.push(row);
    }
    return outcomes;
  };

  /**
   * Rust `skill_disable::take_disabled`: every `disabled` row `wanted`
   * selects is taken out of the store (its Disable removed the artifact; the
   * batch records it afresh, as Enable always did), and the in-memory plan
   * carries each one's key to the batch — no other row is touched.
   */
  const takeDisabled = (
    skill: FixtureSkill,
    wanted: (folder: string) => boolean,
  ): { plan: FirstSyncRow[]; taken: StoredTarget[] } => {
    const taken = skill.dto.targets.filter((t) => t.status === "disabled" && wanted(globalFolderOf(t.tool)));
    skill.dto.targets = skill.dto.targets.filter((t) => !taken.includes(t));
    return { plan: taken.map((t) => ({ skillId: skill.dto.id, key: t.tool })), taken };
  };

  /** Only a skill-grain Enable lifts a skill-grain Disable. */
  const enablePair = async (
    skill: FixtureSkill,
    tool: string,
    overrides: BatchSyncOverrideDto[],
  ): Promise<EnableReport> => {
    const folder = globalFolderOf(tool);
    if (skill.dto.disabled_at !== null) {
      return {
        global: [{ skill_id: skill.dto.id, skill_name: skill.dto.name, tool_key: folder, folder_key: folder, status: { status: "skipped", error: { code: "TARGET_DISABLED", tool: folder } } }],
        projects: { skipped_projects: [], items: [] },
      };
    }
    const { plan, taken } = takeDisabled(skill, (f) => f === folder);
    return {
      global: await firstSync(skill, [folder], overrides, plan.length > 0 ? { rows: plan, grain: "pair" } : null, taken),
      projects: { skipped_projects: [], items: [] },
    };
  };

  /**
   * Clear the marker; re-sync every disabled row as a first sync — the
   * global ones taken and planned by key (`takeDisabled`), each assignment by
   * itself (Rust `AssignmentTransition::EnableAdmitted` clears its historical
   * ownership, so a folder in the way fails it as a row that owns nothing,
   * which the overwrite ask can settle).
   */
  const enableSkill = async (skill: FixtureSkill, overrides: BatchSyncOverrideDto[]): Promise<EnableReport> => {
    skill.dto.disabled_at = null;
    const { plan, taken } = takeDisabled(skill, () => true);
    const folders = [...new Set(plan.map((r) => globalFolderOf(r.key)))];
    const projects: ProjectSyncReport = { items: [], skipped_projects: [] };
    for (const project of state.projects) {
      const rows = project.assignments.filter((x) => x.skill_id === skill.dto.id && x.status === "disabled");
      if (rows.length === 0) continue;
      // Rust `first_sync_assignments_unlocked`: a missing folder's rows are
      // neither admitted nor synced; the project is one skip.
      if (!project.path_exists) {
        absorb(projects, folderMissing(project));
        continue;
      }
      for (const a of rows) {
        a.synced_at = null;
        projects.items.push(outcomeOf(project, a, syncAssignment(project, a, false)));
      }
    }
    return {
      global: plan.length ? await firstSync(skill, folders, overrides, { rows: plan, grain: "skill" }, taken) : [],
      projects,
    };
  };

  // -------------------------------------------------------------------------
  // Propagation / Refresh
  // -------------------------------------------------------------------------

  /**
   * Rust `propagation::needs_new_bytes`: a target needs its bytes written again
   * when its Sync mode can drift (a copy) or its Tool cannot consume a link.
   * Every registry Tool supports symlinks, so the mode alone decides — never the
   * row's stored status: an errored *link* is skipped (`link_follows_source`),
   * an errored *copy* is retried.
   */
  const needsNewBytes = (mode: SyncMode) => mode === "copy";

  // -------------------------------------------------------------------------
  // Skill health (Rust `skill_health`): one stored last outcome per skill,
  // written where the outcome settles, cleared by its family's next success.
  // -------------------------------------------------------------------------

  const UPDATE_FAMILY: readonly SkillOutcomeKind[] = ["fetch_failed", "repoint_failed", "restore_failed"];
  const EDIT_FAMILY: readonly SkillOutcomeKind[] = ["edit_conflict"];
  const recordHealth = (skill: FixtureSkill, kind: SkillOutcomeKind, error: CommandError) => {
    skill.dto.health = { kind, error, at: now() };
  };
  const clearHealth = (skill: FixtureSkill, family: readonly SkillOutcomeKind[]) => {
    if (skill.dto.health && family.includes(skill.dto.health.kind)) skill.dto.health = null;
  };
  /**
   * A failed Update / Restore / Re-point (Rust `refresh::settle_failure_health`):
   * a cancellation records nothing; Restore is an Update of a skill whose
   * central copy is gone.
   */
  const recordUpdateFailure = (skill: FixtureSkill, repoint: boolean, error: CommandError) => {
    if (error.code === "CANCELLED") return;
    const kind: SkillOutcomeKind = repoint
      ? "repoint_failed"
      : skill.files.length === 0
        ? "restore_failed"
        : "fetch_failed";
    recordHealth(skill, kind, error);
  };
  /**
   * A settled Update (Rust `skill_update::settle_health`): a replay conflict
   * records `edit_conflict`; otherwise the Update family clears, and the Edit
   * family too once the Edit no longer conflicts.
   */
  const settleUpdateHealth = (skill: FixtureSkill, conflict: InvocationEditConflict | null) => {
    if (conflict) {
      recordHealth(skill, "edit_conflict", {
        code: "EDIT_CONFLICT",
        baseMode: conflict.base_mode,
        upstreamMode: conflict.upstream_mode,
        overrideMode: conflict.override_mode,
      });
      return;
    }
    clearHealth(skill, UPDATE_FAMILY);
    if (!skill.dto.invocation_override?.conflict) clearHealth(skill, EDIT_FAMILY);
  };

  /** A missing central copy, as every write of it reports it per target. */
  const missingSource = (skill: FixtureSkill): CommandError => ({
    code: "INVALID_PATH",
    path: skill.dto.central_path,
    reason: "missing",
  });

  /**
   * Propagation (Rust `propagation::propagate_unlocked`): global rows one
   * Deployment folder at a time (one artifact, every row of it settled), then
   * every project assignment of the skill.
   */
  const propagate = (skill: FixtureSkill): PropagationOutcome[] => {
    const out: PropagationOutcome[] = [];
    // Rust `PropagationOutcome::new`: the folder the row describes rides along.
    const push = (scope: PropagationScope, status: PropagationOutcome["status"]) =>
      out.push({
        scope,
        folder_key: scope.scope === "global" ? globalFolderOf(scope.tool) : projectFolderOf(scope.tool),
        status,
      });
    const skippedGlobal = (tool: string, reason: PropagationSkip) => {
      push({ scope: "global", tool }, { status: "skipped", reason });
    };
    const centralMissing = skill.files.length === 0;
    if (skill.dto.disabled_at !== null) {
      // Off everywhere until enabled: every row reported, none touched.
      for (const row of skill.dto.targets) skippedGlobal(row.tool, { reason: "disabled" });
      for (const project of state.projects)
        for (const a of project.assignments.filter((x) => x.skill_id === skill.dto.id))
          push({ scope: "project", project_id: project.id, tool: a.tool }, { status: "skipped", reason: { reason: "disabled" } });
      return out;
    }
    // One row at a time (Rust `propagate_global_rows`): each at its own
    // recorded path, with its own ownership, settling only itself. A disabled
    // row of the folder keeps every row of it unwritten.
    for (const row of [...skill.dto.targets]) {
      const folder = globalFolderOf(row.tool);
      if (folderRows(skill, folder).some((member) => member.status === "disabled")) {
        skippedGlobal(row.tool, { reason: "disabled" });
        continue;
      }
      if (!toolByKey(folder)) {
        skippedGlobal(row.tool, { reason: "unknown_tool", tool: row.tool });
        continue;
      }
      // Rust `placement::row_reachable`: a folder row through any harness its
      // folder serves, a legacy row through its own harness alone.
      if (!(isFolderRow(row.tool) ? folderReachable(folder) : isInstalled(row.tool))) {
        skippedGlobal(row.tool, { reason: "tool_not_installed", tool: row.tool });
        continue;
      }
      // Only the link the row wrote, verified now, follows the source (Rust
      // `propagation::link_follows_source`): a folder that took its place, or
      // a link gone, takes the occupant decision below; a row that never
      // materialised (a failed first sync's `error` row) gets a first sync.
      const owned = ownsArtifact(row);
      const occupant = globalOccupant(row);
      if (!needsNewBytes(row.mode) && occupant === "ours") {
        skippedGlobal(row.tool, { reason: "link_follows_source" });
        continue;
      }
      // Only what the row's evidence proves its own is replaced (Rust
      // `ownership::check`, ADR-0007): anything else is TARGET_EXISTS for the
      // ask, at the row's recorded path.
      const occupied = occupant === "foreign";
      // An unwritable dir refuses the replacement's removal of the existing
      // copy: the typed removal-permission failure (not the batch's
      // TOOL_NOT_WRITABLE).
      const error: CommandError | null = centralMissing
        ? missingSource(skill)
        : state.unwritableTools.includes(row.tool)
          ? PERMISSION_DENIED(row.target_path)
          : occupied
            ? targetExists(row.target_path, occupiedIdentity(row) === skill.contentHash, skill)
            : null;
      const scope = { scope: "global" as const, tool: row.tool };
      if (error) {
        row.status = "error";
        push(scope, { status: "failed", error, first_deploy: !owned });
      } else {
        push(scope, { status: "synced", mode_used: deployGlobal(skill, row, row.target_path) });
      }
    }
    for (const project of state.projects) {
      for (const a of project.assignments.filter((x) => x.skill_id === skill.dto.id)) {
        const scope = { scope: "project" as const, project_id: project.id, tool: a.tool };
        const skip = (reason: PropagationSkip) => push(scope, { status: "skipped", reason });
        if (a.status === "disabled") {
          skip({ reason: "disabled" });
        } else if (!toolByKey(a.tool)) {
          skip({ reason: "unknown_tool", tool: a.tool });
        } else if (!project.path_exists) {
          skip({ reason: "project_unavailable", project_id: project.id });
        } else if (
          ownsArtifact(a) &&
          !needsNewBytes(a.mode) &&
          // Only the link the row wrote, verified now: a folder in its place
          // takes the occupant decision (TARGET_EXISTS), an absent one is
          // written again.
          !state.projectOccupants.includes(assignmentPath(project, a)) &&
          presentAt(assignmentPath(project, a), true)
        ) {
          skip({ reason: "link_follows_source" });
        } else if (centralMissing) {
          a.status = "error";
          a.last_error = `path not found: ${skill.dto.central_path}`;
          push(scope, { status: "failed", error: missingSource(skill), first_deploy: !ownsArtifact(a) });
        } else {
          const owned = ownsArtifact(a);
          const result = syncAssignment(project, a, false);
          push(
            scope,
            result.status === "failed"
              ? { status: "failed", error: result.error, first_deploy: !owned }
              : { status: "synced", mode_used: a.mode },
          );
        }
      }
    }
    return out;
  };

  /** The identity of the folder in a global row's way, for the ask's `sameContent`. */
  const occupiedIdentity = (row: StoredTarget): string | null => {
    const index = foreignAt(row.target_path);
    return index >= 0 ? state.foreign[index].fingerprint : (state.copyIdentities[row.target_path] ?? null);
  };

  /**
   * Rust `propagation::resolve_target_collisions`: Propagation's global ask
   * answered at exactly the row and the path it named. A row gone, or no
   * longer recording that path, is `NOT_FOUND` (nothing touched); a disabled
   * folder or skill is a skip; a path holding the row's own artifact again
   * is brought into line whatever the answer; Keep disables the row where it
   * is (its claim given up); Overwrite replaces the folder at that path only
   * and records what it deployed there.
   */
  const resolveTargetCollision = (decision: TargetDecision): BatchTargetOutcome => {
    const skill = state.skills.find((s) => s.dto.id === decision.skill_id);
    const outcome = (status: BatchTargetStatus): BatchTargetOutcome => ({
      skill_id: decision.skill_id,
      skill_name: skill?.dto.name ?? "",
      tool_key: decision.tool,
      folder_key: globalFolderOf(decision.tool),
      status,
    });
    const row = skill?.dto.targets.find((t) => t.tool === decision.tool && t.target_path === decision.path);
    if (!skill || !row)
      return outcome({ status: "failed", error: { code: "NOT_FOUND", kind: "target", id: decision.path } });
    if (isDisabledFor(skill, globalFolderOf(row.tool)))
      return outcome({ status: "skipped", error: { code: "TARGET_DISABLED", tool: row.tool } });
    if (!toolByKey(globalFolderOf(row.tool)))
      return outcome({ status: "failed", error: { code: "UNKNOWN_TOOL", tool: row.tool } });
    const ours = globalOccupant(row) === "ours";
    if (!ours && decision.decision === "keep") {
      row.status = "disabled";
      row.synced_at = null;
      row.deployed_hash = null;
      return outcome({ status: "declined" });
    }
    const error: CommandError | null =
      skill.files.length === 0
        ? missingSource(skill)
        : state.unwritableTools.includes(row.tool)
          ? PERMISSION_DENIED(row.target_path)
          : null;
    if (error) {
      row.status = "error";
      return outcome({ status: "failed", error });
    }
    const index = foreignAt(row.target_path);
    if (index >= 0) state.foreign.splice(index, 1);
    const mode = deployGlobal(skill, row, row.target_path);
    const synced = { mode_used: mode, target_path: row.target_path, replaced: true };
    // The operator's Overwrite replaced a folder that was not ours (round 20 #70).
    return outcome(ours ? { status: "synced", outcome: synced } : { status: "overwritten", outcome: synced });
  };

  /** Rebuild the central copy from the (fake) source; a new revision when upstream moved. */
  const landBytes = (skill: FixtureSkill, revision: number) => {
    skill.files = skillFiles(skill.dto.name, skill.dto.description ?? skill.dto.name, skill.dto.invocation_mode, revision);
    skill.contentHash = hashFiles(skill.files);
    skill.dto.updated_at = now();
    skill.dto.unlocatable = null;
    skill.dto.detachable = skill.dto.source_type === "local";
  };

  /**
   * The acquisition half of an Update (Rust `skill_update::acquire_update`):
   * typed refusals and fetch failures. A failure here is reported and never
   * reaches the apply phase (no `applying` tick, no Propagation).
   */
  const acquireRefresh = (skill: FixtureSkill): CommandError | null => {
    if (!skill.dto.refreshable) return { code: "NOT_REFRESHABLE", name: skill.dto.name };
    if (skill.dto.unlocatable === "source_missing")
      return { code: "SOURCE_PATH_MISSING", path: skill.dto.source_ref ?? skill.dto.name };
    return skill.acquisition.fail ?? null;
  };

  /** The apply half (Rust `refresh::apply_one_unlocked`): admission, finalize, settlement. */
  const applyRefresh = (skill: FixtureSkill): SkillRefreshStatus => {
    const { acquisition } = skill;
    if (acquisition.skip) return { status: "skipped_acquisition", reason: acquisition.skip };
    const editConflict = replayInvocationEdit(skill);
    const restoring = skill.dto.unlocatable === "central_missing";
    if (restoring || acquisition.upstreamChanged) {
      landBytes(skill, acquisition.upstreamChanged ? 2 : 1);
      acquisition.upstreamChanged = false;
    }
    // Propagation only: an Update never creates a deployment (D34).
    const targets = propagate(skill);
    settleUpdateHealth(skill, editConflict);
    return {
      status: "refreshed",
      content_hash: skill.contentHash,
      source_revision: skill.dto.source_type === "git" ? fingerprint(`${skill.dto.name}:${skill.dto.updated_at}`) : null,
      targets,
      edit_conflict: editConflict,
    };
  };

  /**
   * Edit replay on Update (Rust `skill_edits::replay_unlocked`). The source's
   * declared mode is `acquisition.upstreamInvocation` (default: unchanged).
   * A conflict is reported when upstream moved to neither the recorded base
   * nor the Edit; the persisted flag survives unchanged Updates until upstream
   * converges on the Edit; the recorded base always becomes the upstream — so
   * the card's `base_mode` and the report's `upstream_mode` agree.
   */
  const replayInvocationEdit = (skill: FixtureSkill): InvocationEditConflict | null => {
    const edit = skill.dto.invocation_override;
    if (!edit) {
      if (skill.acquisition.upstreamInvocation) skill.dto.invocation_mode = skill.acquisition.upstreamInvocation;
      return null;
    }
    const base = edit.base_mode;
    const upstream = skill.acquisition.upstreamInvocation ?? base;
    const disagrees = upstream !== base && upstream !== edit.mode;
    edit.conflict = upstream !== edit.mode && (edit.conflict || disagrees);
    edit.base_mode = upstream;
    return disagrees ? { base_mode: base, upstream_mode: upstream, override_mode: edit.mode } : null;
  };

  const refreshRow = (skill: FixtureSkill, status: SkillRefreshStatus): SkillRefreshOutcome => ({
    skill_id: skill.dto.id,
    skill_name: skill.dto.name,
    status,
  });

  /**
   * Refresh / Update (Rust `refresh::refresh_managed_skills_with`). The cancel
   * token is reset at operation entry; acquisition stops dispatching once a
   * cancel is observed, and a cancelled batch applies nothing: every selected
   * skill is reported `cancelled` (its own kind, never a failure), followed by
   * the pre-settled skips.
   */
  const refreshBatch = async (
    ids: string[] | null,
    onProgress: ProgressSink<RefreshProgressDto>,
  ): Promise<RefreshReport> => {
    state.cancelRequested = false;
    await pause(120);
    const selected: FixtureSkill[] = [];
    const skipped: SkillRefreshOutcome[] = [];
    // A skill whose Delete was incomplete is never updated, in either
    // selection (Rust `refresh::select_skills`, D35).
    const deleteIncomplete = (skill: FixtureSkill) => skill.dto.health?.kind === "delete_incomplete";
    const skipDeleteIncomplete = (skill: FixtureSkill) =>
      skipped.push(refreshRow(skill, { status: "skipped", reason: { kind: "delete_incomplete" } }));
    if (ids === null) {
      // `All` = every refreshable skill; an Unlocatable one is reported skipped.
      for (const skill of state.skills.filter((s) => s.dto.refreshable)) {
        if (deleteIncomplete(skill)) skipDeleteIncomplete(skill);
        else if (skill.dto.unlocatable)
          skipped.push(refreshRow(skill, { status: "skipped", reason: { kind: "unlocatable", state: skill.dto.unlocatable } }));
        else selected.push(skill);
      }
    } else {
      // An id with no row is dropped, not a batch failure.
      for (const id of ids) {
        const skill = state.skills.find((s) => s.dto.id === id);
        if (skill && deleteIncomplete(skill)) skipDeleteIncomplete(skill);
        else if (skill) selected.push(skill);
      }
    }
    const total = selected.length;
    const acquired: Array<CommandError | null> = [];
    for (const skill of selected) {
      if (state.cancelRequested) break;
      await step(total * 2);
      acquired.push(acquireRefresh(skill));
      // Ticked on completion: `index` counts finished acquisitions.
      emit(onProgress, { index: acquired.length, total, skill_name: skill.dto.name, phase: "acquiring" });
    }
    if (state.cancelRequested || acquired.length < total) {
      return {
        skills: [...selected.map((skill) => refreshRow(skill, { status: "cancelled" })), ...skipped],
      };
    }
    const outcomes: SkillRefreshOutcome[] = [];
    for (const [i, skill] of selected.entries()) {
      const error = acquired[i];
      if (error) {
        recordUpdateFailure(skill, false, error);
        outcomes.push(refreshRow(skill, { status: "failed", error }));
        continue;
      }
      emit(onProgress, { index: i + 1, total, skill_name: skill.dto.name, phase: "applying" });
      await step(total * 2);
      outcomes.push(refreshRow(skill, applyRefresh(skill)));
    }
    return { skills: [...outcomes, ...skipped] };
  };

  // -------------------------------------------------------------------------
  // Git / local sources
  // -------------------------------------------------------------------------

  const parseGithub = (input: string) => {
    const match = input
      .trim()
      .replace(/^git\+/, "")
      .match(/^(?:https?:\/\/)?(?:www\.)?github\.com\/([^/\s]+)\/([^/\s#?]+?)(?:\.git)?(?:\/(?:tree|blob)\/([^/]+)\/(.+?))?\/?$/i);
    if (!match) return null;
    return { slug: `${match[1]}/${match[2]}`, branch: match[3] ?? null, subpath: match[4] ?? null };
  };

  const findRepo = (url: string) => {
    const parsed = parseGithub(url) ?? fail({ code: "INVALID_GITHUB_URL", url });
    const repo = state.repos.find((r) => r.slug.toLowerCase() === parsed.slug.toLowerCase());
    if (!repo) {
      return fail({
        code: "GIT_CLONE_FAILED",
        kind: "notFound",
        detail: `remote: Repository not found.\nfatal: repository 'https://github.com/${parsed.slug}/' not found`,
      });
    }
    if (repo.listingError) fail(repo.listingError);
    return { repo, parsed };
  };

  /** Listing's candidate admission (`list_git_skills_with`), shared with the Re-point preview. */
  const listingCandidates = (
    found: readonly { name: string; description: string | null; subpath: string }[],
    branch: string | null,
  ): GitSkillCandidate[] =>
    found.map((c) => ({
      name: c.name,
      description: c.description,
      subpath: c.subpath,
      resolution: { branch: branch ?? "main", subpath: c.subpath },
    }));

  const findLocal = (input: string) => {
    const path = expandHome(input);
    const folder = state.localFolders.find((f) => f.path === path);
    if (folder) return { path, candidates: folder.candidates };
    for (const f of state.localFolders) {
      const candidate = f.candidates.find((c) => `${f.path}/${c.subpath}` === path);
      if (candidate) return { path, candidates: [{ ...candidate, subpath: "." }] };
    }
    return fail({ code: "INVALID_PATH", path, reason: "missing" });
  };

  // -------------------------------------------------------------------------
  // Onboarding
  // -------------------------------------------------------------------------

  // The selection as Settings answers it (a stored retired key is the harness it
  // became), as Rust `settings::onboarding_scan_selection` reads it.
  const scanScope = () =>
    (state.settings.scan_selected_tools_only ? settingsDto().global_selected_tools : null) ?? state.installedTools;

  const buildPlan = (): OnboardingPlan => {
    const scope = scanScope();
    const groups = new Map<string, OnboardingGroup>();
    const invalid: OnboardingPlan["invalid"] = [];
    let found = 0;
    // Rust `build_onboarding_plan_in_home` scans each harness's skills dir, and
    // lists one folder once: harnesses sharing it (Amp and Kimi's
    // `.config/agents/skills`) after the first are its `also_in`.
    for (const tool of TOOL_REGISTRY.filter((t) => scope.includes(t.key))) {
      const root = globalRoot(ownFolderOf(tool.key));
      for (const dir of state.foreign.filter((f) => globalRoot(f.tool) === root)) {
        const path = `${root}/${dir.name}`;
        // One folder per path, whoever reads it (`state.foreign` may name it twice).
        const met = groups.get(dir.name)?.variants.find((v) => v.path === path);
        if (met) {
          if (met.tool !== tool.key && !met.also_in.includes(tool.key)) met.also_in.push(tool.key);
          continue;
        }
        if (invalid.some((entry) => entry.path === path)) continue;
        // Rust `scan_tool_dir`'s manifest gate (#46): listed apart, never a group.
        if (dir.invalid) {
          invalid.push({ tool: tool.key, name: dir.name, path, reason: dir.invalid });
          continue;
        }
        found += 1;
        const managed = state.skills.find((s) => s.dto.name === dir.name);
        const group = groups.get(dir.name) ?? {
          name: dir.name,
          variants: [],
          has_conflict: false,
          name_is_managed: managed !== undefined,
          managed_skill_id: managed?.dto.id ?? null,
        };
        group.variants.push({
          tool: tool.key,
          also_in: [],
          name: dir.name,
          path,
          fingerprint: dir.fingerprint,
          is_link: dir.linkTarget !== null,
          link_target: dir.linkTarget,
          description: dir.description ?? null,
          modified_at: dir.modifiedAt ?? null,
          // Rust `compare_with_managed`: the copy's fingerprint against the
          // Managed skill's stored identity.
          same_as_managed: managed ? managed.contentHash === dir.fingerprint : null,
        });
        group.has_conflict = new Set(group.variants.map((v) => v.fingerprint)).size > 1;
        groups.set(dir.name, group);
      }
    }
    return {
      total_tools_scanned: scope.length,
      group_count: groups.size,
      copy_count: found,
      groups: [...groups.values()].sort((a, b) => a.name.localeCompare(b.name)),
      invalid,
    };
  };

  /**
   * Admission (Rust `onboarding_import::admit`): resolve the selection against
   * the plan built at operation start. Reads only; a refusal never reaches the
   * apply phase (no `applying` tick).
   */
  const admit = (
    selection: OnboardingSelectionDto,
    plan: OnboardingPlan,
  ):
    | { ok: true; group: OnboardingGroup; replace: string | null }
    | { ok: false; status: ImportGroupStatus } => {
    const refuse = (error: CommandError) => ({ ok: false as const, status: { status: "failed" as const, error } });
    const group = plan.groups.find((g) => g.name === selection.group_name);
    if (!group) return refuse({ code: "NOT_FOUND", kind: "onboarding_group", id: selection.group_name });
    if (!group.variants.some((v) => v.path === selection.chosen_path)) {
      return refuse({ code: "NOT_FOUND", kind: "onboarding_variant", id: selection.chosen_path });
    }
    // A managed name is decided here, never by finalize's collision; a
    // different operator-supplied name is an ordinary import.
    const keepsName = selection.name == null || selection.name === group.name;
    if (group.managed_skill_id !== null && keepsName) {
      if (selection.replace) return { ok: true, group, replace: group.managed_skill_id };
      return {
        ok: false,
        status: { status: "skipped", reason: { reason: "name_managed", skill_id: group.managed_skill_id } },
      };
    }
    return { ok: true, group, replace: null };
  };

  /**
   * Replace (Rust `onboarding_import::replace_with_managed_unlocked`): sync
   * the Managed skill to every Tool of the group, same-content policy, no
   * override — a divergent copy answers an askable TARGET_EXISTS row.
   */
  const replaceGroup = async (group: OnboardingGroup, skillId: string): Promise<ImportGroupStatus> => {
    const skill = state.skills.find((s) => s.dto.id === skillId);
    if (!skill) return { status: "failed", error: { code: "NOT_FOUND", kind: "skill", id: skillId } };
    const tools = [...new Set(group.variants.flatMap((v) => [v.tool, ...v.also_in]))];
    const targets = await syncBatch(
      [{ skill_id: skill.dto.id, name: skill.dto.name, source_path: skill.dto.central_path }],
      tools,
      { overwrite: false, overwrite_if_same_content: true },
      null,
    );
    return {
      status: "replaced",
      skill_id: skill.dto.id,
      skill_name: skill.dto.name,
      central_path: skill.dto.central_path,
      targets,
    };
  };

  /**
   * Apply one admitted group (Rust `onboarding_import::apply_one_unlocked`):
   * finalize the chosen variant, then either sync through the global batch
   * (auto-sync on) or settle the originals (auto-sync off).
   *
   * Auto-sync on leaves every original in place: an identical original is
   * taken over by the batch's same-content replacement, so an original whose
   * target fails or is skipped survives. The Tool set is the policy's, else
   * the effective global selection (a saved selection, empty included, is
   * honoured), plus every Tool holding an identical variant — one batch, so
   * the shared-skills-dir dedupe applies.
   */
  const importGroup = async (
    selection: OnboardingSelectionDto,
    group: OnboardingGroup,
    policy: ImportPolicyDto,
  ): Promise<ImportGroupStatus> => {
    const failed = (error: CommandError): ImportGroupStatus => ({ status: "failed", error });
    const chosen = group.variants.find((v) => v.path === selection.chosen_path);
    if (!chosen) return failed({ code: "NOT_FOUND", kind: "onboarding_variant", id: selection.chosen_path });
    const name = selection.name ?? group.name;
    if (!isFolderName(name)) return failed({ code: "SKILL_NAME_INVALID", name });
    if (nameTaken(name)) return failed({ code: "SKILL_EXISTS", name });
    const skill = finalize({
      name,
      description: `${name.replace(/-/g, " ")}, found in ${toolLabelOf(chosen.tool)}`,
      sourceType: "imported",
      sourceRef: null,
      importedFrom: chosen.tool,
      hashOverride: chosen.fingerprint ?? undefined,
    });
    const identical = (v: (typeof group.variants)[number]) => v.fingerprint === skill.contentHash;
    const present = (v: (typeof group.variants)[number]) =>
      state.foreign.some((f) => `${globalRoot(f.tool)}/${f.name}` === v.path);
    const originals: OriginalOutcome[] = [];
    // Rust `remove_divergent_original`: the operator's "remove the other
    // copies" runs first, so a target Tool then gets the link at that path.
    const settled = new Set<string>();
    if (selection.remove_divergent) {
      for (const v of group.variants) {
        if (v.path === chosen.path || identical(v)) continue;
        if (!present(v)) continue;
        const status: OriginalOutcome["status"] = state.unwritableTools.includes(v.tool)
          ? { status: "failed", error: PERMISSION_DENIED(v.path) }
          : { status: "removed" };
        if (status.status === "removed")
          state.foreign = state.foreign.filter((f) => `${globalRoot(f.tool)}/${f.name}` !== v.path);
        settled.add(v.path);
        originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status });
      }
    }
    const variants = group.variants.filter((v) => !settled.has(v.path));
    let targets: BatchTargetOutcome[] = [];
    let forced: string[] = [];
    if (policy.auto_sync ?? false) {
      const identicalTools: string[] = [];
      for (const v of variants) {
        if (identical(v)) {
          const tools = [v.tool, ...v.also_in];
          for (const tool of tools) if (!identicalTools.includes(tool)) identicalTools.push(tool);
          // The batch writes to the folder serving a harness: one in another folder stays.
          if (!tools.some((tool) => servingFolder(tool) === ownFolderOf(tool)))
            originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status: { status: "left_in_place" } });
        } else {
          originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status: { status: "kept_divergent" } });
        }
      }
      const requested = policy.tools ?? effectiveTargets();
      const covered = requested.map(servingFolder);
      forced = identicalTools.filter((tool) => !covered.includes(servingFolder(tool)));
      targets = await syncBatch(
        [{ skill_id: skill.dto.id, name: skill.dto.name, source_path: skill.dto.central_path }],
        [...requested, ...forced],
        { overwrite: false, overwrite_if_same_content: true },
        null,
      );
      // Rust: a divergent sibling sitting where a target lands is that
      // target's `TARGET_EXISTS` row — the askable one (D12). Reported once,
      // there: it is not also a kept original.
      const collided = new Set(
        targets.flatMap((o) =>
          o.status.status === "failed" && o.status.error.code === "TARGET_EXISTS" ? [o.status.error.path] : [],
        ),
      );
      const kept = originals.filter((o) => !collided.has(o.path));
      originals.splice(0, originals.length, ...kept);
    } else if (!policy.remove_originals) {
      // Rust `leave_original`: nothing touched; every original still present
      // is reported once.
      for (const v of variants) {
        if (!state.foreign.some((f) => `${globalRoot(f.tool)}/${f.name}` === v.path)) continue;
        originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status: { status: identical(v) ? "left_in_place" : "kept_divergent" } });
      }
    } else {
      // Rust `settle_original`, per variant in plan order.
      for (const v of variants) {
        const gone = !state.foreign.some((f) => `${globalRoot(f.tool)}/${f.name}` === v.path);
        if (gone) {
          originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status: { status: "removed" } });
        } else if (!identical(v)) {
          originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status: { status: "kept_divergent" } });
        } else if (state.unwritableTools.includes(v.tool)) {
          originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status: { status: "failed", error: PERMISSION_DENIED(v.path) } });
        } else {
          state.foreign = state.foreign.filter((f) => `${globalRoot(f.tool)}/${f.name}` !== v.path);
          originals.push({ path: v.path, tool: v.tool, also_in: v.also_in, status: { status: "removed" } });
        }
      }
    }
    // Finalised, then an original could not be settled: `import_failed`.
    const failedOriginal = originals.find((o) => o.status.status === "failed");
    if (failedOriginal && failedOriginal.status.status === "failed") {
      recordHealth(skill, "import_failed", failedOriginal.status.error);
    }
    return {
      status: "imported",
      skill_id: skill.dto.id,
      skill_name: name,
      central_path: skill.dto.central_path,
      targets,
      forced_tools: forced,
      originals,
    };
  };

  // -------------------------------------------------------------------------
  // Settings / tools
  // -------------------------------------------------------------------------

  const clamp = (value: number, range: { min: number; max: number }) =>
    Math.min(range.max, Math.max(range.min, value));

  /**
   * The folders the saved selection has on (Rust `FolderSettings::selected_folders`):
   * the ones serving the harnesses it names, a retired key being what it became.
   * `null` while none was ever saved, or the saved one cannot be read.
   */
  const selectedFolders = (): string[] | null => {
    const stored = state.settings.global_selected_tools_corrupt ? null : state.settings.global_selected_tools;
    return stored && [...new Set(stored.filter((key) => toolByKey(key)).map((key) => servingFolder(toolByKey(key)!.key)))];
  };

  /** The selection on the wire: every harness a selected folder serves (Rust `harnesses_served_by`). */
  const settingsDto = (): AppSettings => ({
    ...clone(state.settings),
    global_selected_tools: selectedFolders()?.flatMap(servedBy) ?? null,
  });

  /**
   * Record `folders` as the ones that are on. A harness stored under a retired key stays
   * so while its folder is on (Rust `keep_retired_keys`): re-keying is the redeploy's.
   */
  const recordFolders = (folders: string[]) => {
    const stored = state.settings.global_selected_tools ?? [];
    state.settings.global_selected_tools = [...new Set(folders)].flatMap(servedBy).flatMap((key) => {
      const retired = stored.filter((old) => isRetiredKey(old) && toolByKey(old)?.key === key);
      return retired.length > 0 && !stored.includes(key) ? retired : [key, ...retired];
    });
    state.settings.global_selected_tools_corrupt = false;
  };

  const applySetting = (update: SettingUpdate): AppSettings => {
    const s = state.settings;
    switch (update.key) {
      case "git_cache_cleanup_days":
        s.git_cache_cleanup_days = clamp(Math.round(update.value), s.bounds.git_cache_cleanup_days);
        break;
      case "git_cache_ttl_secs":
        s.git_cache_ttl_secs = clamp(Math.round(update.value), s.bounds.git_cache_ttl_secs);
        break;
      case "github_token":
        s.github_token_set = update.value.trim() !== "";
        break;
      case "auto_sync_enabled":
        s.auto_sync_enabled = update.value;
        break;
      case "scan_selected_tools_only":
        s.scan_selected_tools_only = update.value;
        break;
      case "ui_zoom_level":
        s.ui_zoom_level = Number.isFinite(update.value) ? clamp(update.value, s.bounds.ui_zoom_level) : 1;
        break;
    }
    return settingsDto();
  };

  /** Rust `settings::global_folder_catalog`. */
  const folderCatalog = (): GlobalFolderCatalog => {
    const { global_selected_tools_corrupt: corrupt } = state.settings;
    const selected = selectedFolders();
    const isOn = (folder: string) =>
      !corrupt && (selected ? selected.includes(folder) : servedBy(folder).some(isInstalled));
    const real = (keys: string[]) => keys.filter((key) => key !== VIRTUAL_GROUP_KEY);
    const pathOf = (folder: string) => `~/${toolByKey(folder)!.globalDir}`;
    // Rust `placement::loads_deployments`: a copy-only harness loads no link, which is
    // what is deployed to every folder that is not copy-only itself.
    const loads = (key: string, folder: string) =>
      toolByKey(key)?.supportsSymlink !== false || globalCopyOnly(folder);
    // Every detected harness: the folder serving it, its own, and all it reads. Who reads
    // a folder follows from its own one and the read facts, never from what serves it.
    const harnesses = [
      ...real(TOOL_REGISTRY.map((tool) => tool.key))
        .filter(isInstalled)
        .map((key) => ({ key, serving: servingFolder(key), own: ownFolderOf(key), reads: DUPLICATE_READS[key] })),
      ...READER_REGISTRY.filter((reader) => isReaderDetected(reader.key)).map((reader) => ({
        key: reader.key,
        serving: VIRTUAL_GROUP_KEY,
        own: VIRTUAL_GROUP_KEY,
        reads: reader.duplicates,
      })),
    ].map(({ reads, ...harness }) => ({
      ...harness,
      sees: new Set([harness.own, ...(reads?.keys ?? [])].filter((folder) => loads(harness.key, folder))),
      behaviour: reads?.behaviour ?? "unknown",
    }));
    const folders = [...new Set(TOOL_REGISTRY.map((tool) => servingFolder(tool.key)))].map((key) => {
      const members = real(servedBy(key));
      const readerOnly = key === VIRTUAL_GROUP_KEY ? READER_REGISTRY.map((reader) => reader.key) : [];
      return {
        key,
        path: pathOf(key),
        on: isOn(key),
        served: members.filter(isInstalled),
        readers: harnesses.filter((harness) => harness.serving !== key && harness.sees.has(key)).map((harness) => harness.key),
        reader_only: readerOnly.filter(isReaderDetected),
        undetected: [
          ...members.filter((member) => !isInstalled(member)),
          ...readerOnly.filter((reader) => !isReaderDetected(reader)),
        ],
      };
    });
    const deployed = folders.filter((card) => card.on && folderReachable(card.key)).map((card) => card.key);
    const shared = [VIRTUAL_GROUP_KEY, "claude_code"];
    return {
      selection: corrupt ? "corrupt" : selected === null ? "unconfigured" : "configured",
      folders,
      seen_twice: harnesses
        .map(({ key, own, sees, behaviour }) => {
          const read = deployed.filter((folder) => sees.has(folder));
          return {
            harness: key,
            folders: read,
            behaviour,
            own_copy_wins:
              OWN_COPY_WINS.has(key) && read.includes(own) && read.some((folder) => folder !== own && shared.includes(folder)),
          };
        })
        .filter((line) => line.folders.length > 1),
      own_folder_choices: state.settings.prefer_shared_folders
        ? folders
            .filter((card) => card.on)
            .flatMap((card) => [...card.served, ...card.reader_only])
            .map((harness) => {
              const folder = toolByKey(harness) ? ownFolderOf(harness) : VIRTUAL_GROUP_KEY;
              return { harness, folder, path: pathOf(folder) };
            })
        : [],
    };
  };

  /** Rust `settings::save_folder_selection`. */
  const saveFolderSelection = (folders: string[]): AppSettings => {
    const unknown = folders.find((id) => servedBy(id).length === 0);
    if (unknown !== undefined) fail({ code: "NOT_FOUND", kind: "folder", id: unknown });
    recordFolders(folders);
    return settingsDto();
  };

  /**
   * Rust `settings::save_shared_folder_preference`. Settings alone: no row and no project
   * is touched. What has to move follows from it (`placeMoves`), and waits.
   */
  const saveSharedFolderPreference = (save: SharedFolderPreferenceSave): AppSettings => {
    const { settings } = state;
    if (save.preference === "on") {
      const before = selectedFolders();
      settings.prefer_shared_folders = true;
      // A folder that still serves a harness stays as it is, whoever else has it of their
      // own; one that serves nobody now stands for what serves the harness it was.
      if (before)
        recordFolders(before.flatMap((folder) => (servedBy(folder).length > 0 ? [folder] : [servingFolder(folder)])));
      return settingsDto();
    }
    const { folders, own_folder_choices: asked, selection } = folderCatalog();
    const ticked = new Map(save.answers.map((answer) => [answer.harness, answer.on]));
    if (ticked.size !== save.answers.length || ticked.size !== asked.length || asked.some((choice) => !ticked.has(choice.harness)))
      fail({ code: "FOLDER_CHOICES_CHANGED" });
    // A folder that is on and serves nobody detected was not asked about: it stays, unless
    // the answers are about it as somebody's own.
    const kept = folders.filter(
      (card) =>
        card.on &&
        card.served.length + card.reader_only.length === 0 &&
        !asked.some((choice) => choice.folder === card.key),
    );
    const on = settings.prefer_shared_folders
      ? [...kept.map((card) => card.key), ...asked.filter((choice) => ticked.get(choice.harness)).map((choice) => choice.folder)]
      : null;
    settings.prefer_shared_folders = false;
    // An unreadable selection stays unreadable, and one never made with nobody to ask about unmade.
    if (on && (selection === "configured" || (selection === "unconfigured" && asked.length > 0))) recordFolders(on);
    return settingsDto();
  };

  /** Rust `settings::save_both_folders`: no folder is turned on or off by it. */
  const saveBothFolders = (choice: SharedFolder): AppSettings => {
    const on = selectedFolders();
    state.settings.both_folders = choice;
    if (on) recordFolders(on);
    return settingsDto();
  };

  // -------------------------------------------------------------------------
  // Move Library folder (Rust `core::library_move`)
  // -------------------------------------------------------------------------

  /** Folders the fixture's computer already has content in: a move there is refused. */
  const NON_EMPTY_FOLDERS = [`${HOME}/Documents`, `${HOME}/Desktop`, `${HOME}/Downloads`];
  const inside = (path: string, dir: string) => path === dir || path.startsWith(`${dir}/`);

  /** Rust `library_move::admit`, over what the fixture can know. */
  const admitLibraryDestination = (raw: string): string => {
    const dest = expandHome(raw).replace(/\/+$/, "");
    const refuse = (reason: LibraryDestinationRefusal, conflict: string | null = null): never =>
      fail({ code: "LIBRARY_DESTINATION_REFUSED", path: dest, reason, conflict });
    if (!dest.startsWith("/") || dest.split("/").some((part) => part === "." || part === ".."))
      refuse("notAbsolute");
    const central = state.settings.central_repo_path;
    for (const root of [central, ...state.skills.map((skill) => skill.dto.central_path)]) {
      if (inside(dest, root) || inside(root, dest)) refuse("overlapsLibrary", root);
    }
    for (const tool of TOOL_REGISTRY) {
      const dir = globalRoot(tool.key);
      if (inside(dest, dir)) refuse("insideHarnessDir", dir);
    }
    for (const project of state.projects) {
      if (inside(dest, project.path)) refuse("insideProjectDir", project.path);
    }
    if (NON_EMPTY_FOLDERS.includes(dest)) refuse("notEmpty");
    return dest;
  };

  const cloudSyncOf = (dest: string): CloudSync | null => {
    const icloud = `${HOME}/Library/Mobile Documents`;
    if (inside(dest, icloud)) return { provider: "icloud_drive", root: icloud };
    const storage = `${HOME}/Library/CloudStorage/`;
    if (dest.startsWith(storage)) {
      const [first] = dest.slice(storage.length).split("/");
      return { provider: "cloud_storage", root: `${storage}${first}` };
    }
    const [first] = dest.slice(HOME.length + 1).split("/");
    if (dest.startsWith(`${HOME}/`) && first.startsWith("OneDrive"))
      return { provider: "one_drive", root: `${HOME}/${first}` };
    return null;
  };

  const locatable = (skill: FixtureSkill) => skill.dto.unlocatable !== "central_missing";

  /**
   * Rust `library_move::move_library`: copy every locatable skill, switch
   * records and the setting, re-point every live link (a copy is unchanged,
   * a disabled row skipped, a missing project folder reported), and remove
   * the old copies — the old folder itself stays.
   */
  const moveLibrary = async (
    destination: string,
    onProgress: ProgressSink<LibraryMoveProgress>,
  ): Promise<LibraryMoveResultDto> => {
    const dest = admitLibraryDestination(destination);
    const from = state.settings.central_repo_path;
    const moving = state.skills.filter(locatable);
    const total = moving.length;
    for (const [phase, wait] of [["copying", 1], ["relinking", 0.5], ["cleaning", 0.3]] as const) {
      for (const [done, skill] of moving.entries()) {
        emit(onProgress, { phase, done, total, name: skill.dto.name });
        await pause(Math.max(20, Math.min(220, 3000 / Math.max(total, 1))) * wait);
      }
    }
    const skills: SkillMoveOutcome[] = [];
    const deployments: RelinkOutcome[] = [];
    for (const skill of state.skills) {
      if (!locatable(skill)) {
        skills.push({ skill_id: skill.dto.id, name: skill.dto.name, status: { status: "skipped", reason: "missing" } });
        continue;
      }
      const old = skill.dto.central_path;
      const next = `${dest}/${basename(old)}`;
      skill.dto.central_path = next;
      skills.push({ skill_id: skill.dto.id, name: skill.dto.name, status: { status: "moved", from: old, to: next } });
      const disabled = skill.dto.disabled_at !== null;
      for (const target of skill.dto.targets) {
        if (target.synced_at === null) continue;
        const status: RelinkStatus =
          disabled || target.status === "disabled"
            ? { status: "skipped", reason: "disabled" }
            : target.mode === "copy"
              ? { status: "unchanged", reason: "copy" }
              : { status: "relinked", mode: target.mode };
        deployments.push({
          skill_id: skill.dto.id,
          name: skill.dto.name,
          path: target.target_path,
          rows: [{ ...globalRowRef(skill.dto.id, target.tool), id: `${skill.dto.id}:${target.tool}` }],
          status,
        });
      }
      for (const project of state.projects) {
        for (const a of project.assignments) {
          if (a.skill_id !== skill.dto.id || a.synced_at === null) continue;
          const status: RelinkStatus =
            disabled || a.status === "disabled"
              ? { status: "skipped", reason: "disabled" }
              : !project.path_exists
                ? { status: "skipped", reason: "folder_missing" }
                : a.mode === "copy"
                  ? { status: "unchanged", reason: "copy" }
                  : { status: "relinked", mode: a.mode };
          deployments.push({
            skill_id: skill.dto.id,
            name: skill.dto.name,
            path: assignmentPath(project, a),
            rows: [assignmentRowRef(a, project.id)],
            status,
          });
        }
      }
    }
    state.settings.central_repo_path = dest;
    return {
      report: {
        from,
        to: dest,
        skills,
        deployments,
        left_behind: [{ path: from, reason: "old_library", skill_id: null, error: null }],
      },
      skills: skillsDto(),
    };
  };

  /** Rust `redeploy`'s journal entry ids, as the fixture hands them out. */
  let nextJournalEntry = 0;
  const refusedAnswer = (path: string, id: string, projectId: string | null = null) => ({
    project_id: projectId,
    path,
    error: { code: "NOT_FOUND" as const, kind: "redeploy_question", id },
  });

  /** What `move` is about, as stored: its row's status, and the skill's own. */
  const rowOf = (move: FixtureRedeployMove) =>
    move.projectId !== undefined
      ? projectOf(move)?.assignments.find((a) => a.id === move.rowId)
      : state.skills.find((s) => s.dto.id === move.skillId)?.dto.targets.find((t) => t.tool === move.tool);
  const skillOff = (move: FixtureRedeployMove) =>
    (state.skills.find((s) => s.dto.id === move.skillId)?.dto.disabled_at ?? null) !== null;
  const liveRow = (move: FixtureRedeployMove) => {
    const row = rowOf(move);
    return row === undefined || (row.status !== "disabled" && row.synced_at !== null);
  };
  /** Rust `Planned::moves_on_disk`. */
  const movesOnDisk = (move: FixtureRedeployMove) => !move.recordOnly && liveRow(move);
  /** Rust `Planned::blocked`: the skill is off everywhere and its Disable did not finish. */
  const isBlocked = (move: FixtureRedeployMove) => skillOff(move) && (rowOf(move)?.synced_at ?? null) !== null;
  /** Rust `placement::waits_for_successor`: nothing stored under a retired key is touched until then. */
  function waitsForSuccessor(key: string): boolean {
    return isRetiredKey(key) && !isInstalled(key);
  }
  /**
   * Rust `redeploy::plan`: a global row waits for its harness, a project's does
   * not; either under a retired key waits until its successor is detected. A
   * row removed since has nothing left to plan.
   */
  const isPlanned = (move: FixtureRedeployMove) =>
    rowOf(move) !== undefined && (move.projectId === undefined || !waitsForSuccessor(move.tool));

  /**
   * What the scenario states about a global row, by skill and key, for as long as the row
   * is where it was: its move, and the new place the statement is about. Kept apart from
   * the moves as grouped, where another row can answer for it or it has nowhere to go.
   */
  type Stated = { move: FixtureRedeployMove; to: string; there: Pick<FixtureRedeployMove, "occupied" | "newEntry" | "newContent"> };
  const statedRows = new Map<string, Stated>();
  const derivedMoves = new WeakSet<FixtureRedeployMove>();
  const rowKey = (skillId: string, tool: string) => `${skillId}\n${tool}`;
  /**
   * The global moves the rows and the placement in force come to (Rust `redeploy::plan`):
   * one per skill and folder, of every reachable row recorded somewhere else than in the
   * folder serving its harness. A scenario's own move keeps what it says of the old copy
   * (its id, an edit) wherever it goes now; what it says of the new place holds there.
   * Rows that only collapse where they are, as an older version left Amp's and Kimi's,
   * are not counted. Projects place by themselves, so their moves stay as stated.
   */
  const placeMoves = () => {
    for (const move of state.redeploy.moves) {
      if (move.projectId !== undefined || derivedMoves.has(move)) continue;
      const key = rowKey(move.skillId, move.tool);
      const to = statedRows.get(key)?.to ?? move.to;
      // As it stands now, where the move goes there: the folder can have been changed since.
      if (move.to === to)
        statedRows.set(key, { move, to, there: { occupied: move.occupied, newEntry: move.newEntry, newContent: move.newContent } });
    }
    const placed: FixtureRedeployMove[] = [];
    for (const { dto } of state.skills) {
      const groups = new Map<string, FixtureRedeployMove[]>();
      for (const row of dto.targets) {
        const reachable = isFolderRow(row.tool) ? folderReachable(globalFolderOf(row.tool)) : isInstalled(row.tool);
        if (!toolByKey(row.tool) || !reachable) continue;
        const folderKey = servingFolder(toolByKey(row.tool)!.key);
        const to = `${globalRoot(folderKey)}/${dto.name}`;
        const key = rowKey(dto.id, row.tool);
        if (statedRows.get(key)?.move.from !== row.target_path) statedRows.delete(key);
        const facts = statedRows.get(key);
        const stated = facts?.move;
        if (row.target_path === to && !stated?.recordOnly) continue;
        // A copy changed since it was deployed is asked about, never removed silently.
        const edited = row.mode === "copy" && globalOccupant(row) === "foreign";
        const move: FixtureRedeployMove = stated ?? {
          rowId: `tgt-${dto.id}-${row.tool}`,
          skillId: dto.id,
          tool: row.tool,
          from: row.target_path,
          folderKey,
          to,
          ...(edited ? { edited } : {}),
        };
        if (!stated) derivedMoves.add(move);
        const here = facts?.to === to ? facts.there : { occupied: foreignAt(to) >= 0 };
        Object.assign(move, { occupied: undefined, newEntry: undefined, newContent: undefined, ...here });
        Object.assign(move, { folderKey, to, joined: undefined });
        groups.set(folderKey, [...(groups.get(folderKey) ?? []), move]);
      }
      for (const moves of groups.values()) {
        // The row the run answers for: a deployed one first, and of those an edited one.
        const rank = (move: FixtureRedeployMove) => (liveRow(move) ? 2 : 0) + (move.edited ? 1 : 0);
        const [first, ...joined] = [...moves].sort((a, b) => rank(b) - rank(a));
        if (joined.length > 0) first.joined = joined.map(({ rowId, tool, from }) => ({ rowId, tool, from }));
        placed.push(first);
      }
    }
    state.redeploy.moves = [...placed, ...state.redeploy.moves.filter((move) => move.projectId !== undefined)];
  };
  /** Every row a move carries, the one it answers for first. */
  const rowsIn = (move: FixtureRedeployMove) => [
    { rowId: move.rowId, tool: move.tool, from: move.from },
    ...(move.joined ?? []),
  ];
  /** Rust `redeploy::pending_in_project`'s harness entries: what a stale key becomes, and waits for. */
  function rekeyOf(project: FixtureProject, tool: string): ProjectViewDto["tools"][number]["rekey"] {
    const to = projectEntryKey(tool);
    if (to === tool) return null;
    const own = state.redeploy.moves.filter((m) => m.projectId === project.id && m.tool === tool && isPlanned(m));
    return {
      to,
      waits: waitsForSuccessor(tool)
        ? "successor"
        : own.some(isBlocked)
          ? "disable"
          : own.some(movesOnDisk)
            ? "move"
            : "record",
    };
  }
  /** Rust `redeploy::pending_in_project`'s places, for one listed folder. */
  function pendingPlace(project: FixtureProject, folder: { skill_id: string; tool: string }): string | null {
    const waiting = state.redeploy.moves.filter(
      (m) => m.projectId === project.id && m.skillId === folder.skill_id && m.folderKey === folder.tool && isPlanned(m) && !isBlocked(m) && movesOnDisk(m),
    );
    // With a row of the folder in place, the skill is where the folder reads.
    const inPlace = project.assignments.some(
      (a) =>
        a.skill_id === folder.skill_id &&
        projectFolderOf(a.tool) === projectFolderOf(folder.tool) &&
        a.status !== "disabled" &&
        a.synced_at !== null &&
        !waiting.some((m) => m.rowId === a.id),
    );
    return inPlace ? null : (waiting[0]?.from ?? null);
  }
  const projectOf = (move: FixtureRedeployMove) => state.projects.find((p) => p.id === move.projectId);
  /** A move in a project whose folder is missing: nothing a run could do now. */
  const folderGone = (move: FixtureRedeployMove) => projectOf(move)?.path_exists === false;
  /** Rust `redeploy::stale_project_tools`: entries under a key the catalog lists no more, no row left under it. */
  const staleProjectTools = (project: FixtureProject) =>
    project.path_exists
      ? project.tools
          .filter((tool) => projectEntryKey(tool) !== tool && !project.assignments.some((a) => a.tool === tool))
          .filter((tool) => !waitsForSuccessor(tool))
          .map((from) => ({ project_id: project.id, from, to: projectEntryKey(from) }))
      : [];

  /** Rust `settings::retired_selection_keys`: selected under a retired key whose successor is here. */
  const retiredSelection = () =>
    (state.settings.global_selected_tools ?? []).filter((tool) => isRetiredKey(tool) && isInstalled(tool));

  /** Rust `redeploy::preview`: the moves still to make and the journal still owed, per scope. */
  const redeployPreview = (): RedeployPreview => {
    placeMoves();
    const moves = state.redeploy.moves.filter((move) => isPlanned(move) && !folderGone(move));
    const entries = [...state.projects.flatMap(staleProjectTools).map((entry) => entry.from), ...retiredSelection()];
    const count = (scoped: FixtureRedeployMove[]) => {
      const workable = scoped.filter((move) => !isBlocked(move));
      const onDisk = workable.filter(movesOnDisk).length;
      return { moves: onDisk, records: workable.length - onDisk, blocked: scoped.length - workable.length };
    };
    // Rust `Work::fingerprint`: what there is to do, never how much of it.
    const work = [
      ...state.redeploy.awaiting
        .filter((move) => !folderGone(move) && !waitsForSuccessor(move.tool))
        .map((move) => ["journal", move.entryId, move.from]),
      ...moves
        .filter((move) => !isBlocked(move))
        .map((move) => ["move", move.projectId ?? null, rowsIn(move), move.to, movesOnDisk(move)]),
      ...state.projects.flatMap(staleProjectTools).map((entry) => ["entry", entry.project_id, entry.from, entry.to]),
      ...retiredSelection().map((from) => ["selected", from]),
    ].map((item) => JSON.stringify(item));
    const named = (onDisk: boolean) =>
      moves
        .filter((move) => !isBlocked(move) && movesOnDisk(move) === onDisk)
        .flatMap((move) => rowsIn(move).map((row) => row.tool));
    return {
      global: count(moves.filter((move) => move.projectId === undefined)),
      projects: count(moves.filter((move) => move.projectId !== undefined)),
      harness_entries: entries.length,
      journal: state.redeploy.awaiting.filter((move) => !folderGone(move) && !waitsForSuccessor(move.tool)).length,
      harnesses: [...new Set(named(true))],
      record_harnesses: [...new Set([...named(false), ...entries])],
      fingerprint: work.sort().join("\n"),
    };
  };

  /**
   * One row per folder: a global move's row takes the new place, and the rows that go
   * there with it, or were there already, are the same Deployment.
   */
  const collapseInto = (move: FixtureRedeployMove, kept: StoredTarget) => {
    const skill = state.skills.find((s) => s.dto.id === move.skillId);
    if (!skill) return;
    const gone = [move.folderKey, ...(move.joined ?? []).map((row) => row.tool)];
    skill.dto.targets = skill.dto.targets.filter((row) => row === kept || !gone.includes(row.tool));
    kept.target_path = move.to;
  };

  /** Rust `core::shown_copies`: what each edited-copy question showed, by the token issued for it. */
  const shownCopies = new Map<string, { question: string; path: string; entry?: string; content?: string }>();
  const issueToken = (question: string, move: FixtureRedeployMove) => {
    const token = crypto.randomUUID();
    shownCopies.set(token, { question, path: move.from, entry: move.oldEntry, content: move.oldContent });
    return token;
  };
  /** What `question` at `path` showed, when `token` was issued for exactly it. */
  const shownCopy = (token: string | null, question: string, path: string) => {
    const shown = shownCopies.get(token ?? "");
    return shown?.question === question && shown.path === path ? shown : undefined;
  };
  type EditedAnswer = Extract<RedeployAnswer, { question: "edited_copy" }>;
  /** Rust `Planned::is_named_by`: an occupied answer is about one move of one scope. */
  const namesMove = (answer: Extract<RedeployAnswer, { question: "occupied" }>, move: FixtureRedeployMove) =>
    answer.project_id === (move.projectId ?? null) &&
    answer.skill_id === move.skillId &&
    answer.folder_key === move.folderKey;
  const rowIds = (move: FixtureRedeployMove) => rowsIn(move).map((row) => row.rowId).join();
  /** Rust `Planned::question`, and the token its occupied question carries. */
  const occupiedQuestion = (move: FixtureRedeployMove) =>
    ["occupied", move.projectId ?? "", move.skillId, move.folderKey, rowIds(move)].join("\n");
  const issueOccupied = (move: FixtureRedeployMove) => {
    const token = crypto.randomUUID();
    shownCopies.set(token, { question: occupiedQuestion(move), path: move.to, entry: move.newEntry, content: move.newContent });
    return token;
  };
  /**
   * What an admitted answer comes to now: applied, or — what it showed is no
   * longer there — `replaced` (another entry) or `changed` (other contents).
   */
  const answerNow = (answer: EditedAnswer | undefined, question: string, move: FixtureRedeployMove) => {
    const shown = answer && shownCopy(answer.identity, question, move.from);
    if (!answer || !shown) return null;
    if (shown.entry !== move.oldEntry) return "replaced";
    return shown.content === move.oldContent ? answer.decision : "changed";
  };

  /**
   * The harnesses showing an old copy left in `move.from`'s folder: Kimi
   * Code's old folder is Amp's own (Rust `placement::readers_of_global_dir`).
   */
  const oldCopyReaders = (move: FixtureRedeployMove) =>
    // Who still reads a project's old folder is not known (Rust `readers_of_project_dir`).
    move.projectId !== undefined ? [] :
    (move.tool === "kimi_cli" ? ["amp"] : [move.tool]).filter((key) => isInstalled(key));

  /**
   * Rust `redeploy::redeploy`: finish the journal (edited copies awaiting an
   * answer: Delete removes, Leave disowns, no answer asks again), then every
   * move — a folder in the way asks (`TARGET_EXISTS`) unless answered, Keep
   * leaves the move (and its edited old copy's question) pending, otherwise the row moves to its folder and an
   * edited old copy is asked about. A project's assignments move by the same
   * rules; one whose folder is missing is skipped once, its rows untouched. Last,
   * the harness entries under a key no catalog lists are re-keyed.
   */
  const redeployDeployments = async (
    request: RedeployRequest,
    onProgress: ProgressSink<RedeployProgress>,
  ): Promise<RedeployResultDto> => {
    placeMoves();
    // Rust: the work the offer showed, or nothing; a retry does what its answers name.
    if (request.request === "offered" && request.fingerprint !== redeployPreview().fingerprint)
      fail({ code: "REDEPLOY_PREVIEW_CHANGED" });
    const answers = request.request === "answered" ? request.answers : [];
    const offered = request.request === "offered";
    const entryNamed = (move: FixtureRedeployMove) =>
      offered || answers.some((a) => a.question === "edited_copy" && a.entry_id === (move.entryId ?? ""));
    const moveNamed = (move: FixtureRedeployMove) =>
      offered || answers.some((a) => a.question === "occupied" && namesMove(a, move));
    const staleBefore = offered ? state.projects.flatMap(staleProjectTools) : [];
    const selectedBefore = offered ? retiredSelection() : [];
    const report: RedeployReport = {
      moves: [],
      journal: [],
      left_behind: [],
      edited_copies: [],
      lost_disables: [],
      refused_answers: [],
      skipped_projects: [],
      rekeyed: [],
    };
    // Rust: a missing project's rows and journal entries stay as recorded.
    const skipGone = (move: FixtureRedeployMove): boolean => {
      if (!folderGone(move) || move.projectId === undefined) return false;
      if (!report.skipped_projects.some((skip) => skip.project_id === move.projectId))
        report.skipped_projects.push({ project_id: move.projectId, reason: { reason: "folder_missing" } });
      return true;
    };
    const nameOf = (skillId: string) => state.skills.find((s) => s.dto.id === skillId)?.dto.name ?? skillId;
    const editedCopy = (move: FixtureRedeployMove, ahead = false) => {
      // Rust `core::occupants`: the ask shows it, so it may be read and revealed.
      const skill = state.skills.find((s) => s.dto.id === move.skillId);
      reportOccupant(move.from, false, skill);
      // Asked ahead of its move (Sol 104), the question is the moved row.
      const question = ahead ? move.rowId : (move.entryId ?? "");
      return {
        entry_id: question,
        ahead,
        identity: issueToken(question, move),
        project_id: move.projectId ?? null,
        skill_id: move.skillId,
        skill_name: nameOf(move.skillId),
        tool: move.tool,
        path: move.from,
        modified_at: now() - 3 * 60 * 60 * 1000,
        readers: oldCopyReaders(move),
        // No fixture reader is proven to read both folders (Sol 102).
        duplicate_readers: [],
      };
    };
    const leftBehind = (move: FixtureRedeployMove, reason: "edited" | "replaced"): LeftBehindCopy => ({
      project_id: move.projectId ?? null,
      skill_id: move.skillId,
      skill_name: nameOf(move.skillId),
      tool: move.tool,
      path: move.from,
      reason,
      // Something else at that place is not shown to hold the skill.
      readers: reason === "replaced" ? [] : oldCopyReaders(move),
      duplicate_readers: [],
      error: null,
      in_use_by: null,
    });
    const total = [
      ...state.redeploy.awaiting.filter((move) => entryNamed(move) && !waitsForSuccessor(move.tool)),
      ...state.redeploy.moves.filter((move) => moveNamed(move) && isPlanned(move)),
    ].filter((move) => !folderGone(move)).length;
    let done = 0;
    const awaiting: FixtureRedeployMove[] = [];
    for (const move of state.redeploy.awaiting) {
      if (!entryNamed(move) || skipGone(move) || waitsForSuccessor(move.tool)) {
        awaiting.push(move);
        continue;
      }
      emit(onProgress, { done: done++, total, name: nameOf(move.skillId) });
      await pause(120);
      // An answer names its journal entry, the path it showed and its token;
      // any other naming the entry is refused (Rust `edited_answer`).
      const question = move.entryId ?? "";
      const named = answers.find((a): a is EditedAnswer => a.question === "edited_copy" && a.entry_id === question);
      const admitted =
        named &&
        named.project_id === (move.projectId ?? null) &&
        named.path === move.from &&
        shownCopy(named.identity, question, named.path);
      if (named && !admitted) report.refused_answers.push(refusedAnswer(named.path, question, named.project_id));
      const settled = answerNow(admitted ? named : undefined, question, move);
      const entry = {
        entry_id: question,
        project_id: move.projectId ?? null,
        skill_id: move.skillId,
        skill_name: nameOf(move.skillId),
        tool: move.tool,
        path: move.from,
        error: null,
      };
      if (settled === "delete") {
        report.journal.push({ ...entry, status: "finished" });
      } else if (settled === "leave" || settled === "replaced") {
        report.journal.push({ ...entry, status: "left_behind" });
        report.left_behind.push(leftBehind(move, settled === "leave" ? "edited" : "replaced"));
      } else {
        if (settled === "changed") report.refused_answers.push(refusedAnswer(move.from, question, move.projectId));
        awaiting.push(move);
        report.journal.push({ ...entry, status: "awaiting_answer" });
        report.edited_copies.push(editedCopy(move));
      }
    }
    const remaining: FixtureRedeployMove[] = [];
    for (const move of state.redeploy.moves) {
      if (!moveNamed(move) || !isPlanned(move) || skipGone(move)) {
        remaining.push(move);
        continue;
      }
      emit(onProgress, { done: done++, total, name: nameOf(move.skillId) });
      await pause(Math.max(20, Math.min(160, 2400 / Math.max(total, 1))));
      const skill = state.skills.find((s) => s.dto.id === move.skillId);
      const { rowId } = move;
      const named = answers.find((a) => a.question === "occupied" && namesMove(a, move));
      const answer = named?.question === "occupied" ? named : undefined;
      const base = {
        project_id: move.projectId ?? null,
        skill_id: move.skillId,
        skill_name: nameOf(move.skillId),
        folder_key: move.folderKey,
        path: move.to,
        cause: "correction" as const,
        rows: rowsIn(move).map((row) => ({ id: row.rowId, tool: row.tool, from: row.from, entry_id: null as string | null })),
        identity: null as string | null,
        overwritten: false,
      };
      const stored = rowOf(move);
      if (isBlocked(move)) {
        // A Disable that did not finish: nothing re-recorded, still pending.
        remaining.push(move);
        report.moves.push({ ...base, status: { status: "skipped", reason: "disable_unfinished" } });
        continue;
      }
      if (!movesOnDisk(move)) {
        if (stored) stored.tool = move.folderKey;
        // A record that deployed nothing names the new place (Rust `pointed`).
        if (stored && "target_path" in stored) collapseInto(move, stored);
        delete projectOf(move)?.places?.[rowId];
        report.moves.push({
          ...base,
          status: move.recordOnly
            ? { status: "unchanged" }
            : { status: "skipped", reason: stored?.status === "disabled" ? "disabled" : "not_deployed" },
        });
        continue;
      }
      // An answer names the move's rows and the place it showed (Rust
      // `execute`): another is stale, the move fails and nothing is touched.
      if (answer && (answer.path !== move.to || answer.row_ids.join() !== rowIds(move))) {
        remaining.push(move);
        report.moves.push({
          ...base,
          status: {
            status: "failed",
            error:
              answer.path !== move.to
                ? { code: "NOT_FOUND", kind: "target", id: answer.path }
                : { code: "NOT_FOUND", kind: "redeploy_question", id: answer.row_ids.join(",") },
          },
        });
        continue;
      }
      // An Overwrite is about what its question showed (Rust `shown_copies`):
      // without its token, or for another folder since, it is refused and what
      // is there now is asked about.
      const shown = answer && shownCopy(answer.identity, occupiedQuestion(move), answer.path);
      const applies = shown !== undefined && shown.entry === move.newEntry && shown.content === move.newContent;
      const unusable = answer?.decision === "overwrite" && (!shown || (move.occupied && !applies));
      if (unusable) report.refused_answers.push(refusedAnswer(answer.path, occupiedQuestion(move), move.projectId));
      if (move.occupied && (!answer || unusable)) {
        remaining.push(move);
        report.moves.push({
          ...base,
          identity: issueOccupied(move),
          status: { status: "failed", error: targetExists(move.to, false, skill) },
        });
        // The edited old copy is asked in the same ask (Sol 104).
        if (move.edited) report.edited_copies.push(editedCopy(move, true));
        continue;
      }
      if (answer?.decision === "keep") {
        remaining.push(move);
        report.moves.push({ ...base, status: { status: "kept", reason: "declined" } });
        // The kept move never reaches its edited old copy: still to be decided.
        if (move.edited) report.edited_copies.push(editedCopy(move, true));
        continue;
      }
      const project = projectOf(move);
      const assignment = project?.assignments.find((a) => a.id === rowId);
      if (project && assignment) {
        // The rows of one folder collapse into one (spec Q24).
        project.assignments = project.assignments.filter(
          (a) => a === assignment || a.skill_id !== move.skillId || a.tool !== move.folderKey,
        );
        assignment.tool = move.folderKey;
        assignment.synced_at = now();
        delete project.places?.[rowId];
      }
      const target = project ? undefined : skill?.dto.targets.find((t) => t.tool === move.tool);
      if (target) {
        collapseInto(move, target);
        target.tool = move.folderKey;
        target.synced_at = now();
      }
      const overwritten = answer?.decision === "overwrite" && move.occupied === true;
      if (overwritten) {
        move.occupied = false;
        state.foreign = state.foreign.filter((f) => `${globalRoot(f.tool)}/${f.name}` !== move.to);
      }
      // An answer asked ahead of this move: its row, the old copy's path and its token.
      const settled = answerNow(
        answers.find((a): a is EditedAnswer => a.question === "edited_copy" && a.entry_id === rowId && a.path === move.from && a.project_id === (move.projectId ?? null)),
        rowId,
        move,
      );
      if (!move.edited || settled === "delete") {
        report.moves.push({ ...base, overwritten, status: { status: "moved" } });
      } else if (settled === "leave" || settled === "replaced") {
        report.left_behind.push(leftBehind(move, settled === "leave" ? "edited" : "replaced"));
        report.moves.push({ ...base, overwritten, status: { status: "left_old", edited: settled === "leave" } });
      } else {
        move.entryId = `journal-${(nextJournalEntry += 1)}`;
        // Refused by the question it answered, the moved row; the copy asks a new one.
        if (settled === "changed") report.refused_answers.push(refusedAnswer(move.from, rowId, move.projectId));
        awaiting.push(move);
        report.edited_copies.push(editedCopy(move));
        report.moves.push({
          ...base,
          rows: [{ ...base.rows[0], entry_id: move.entryId }, ...base.rows.slice(1)],
          overwritten,
          status: { status: "left_old", edited: true },
        });
      }
    }
    // Answers naming no question this run asked (Rust
    // `refuse_unasked_answers`).
    for (const a of answers) {
      if (
        a.question === "edited_copy" &&
        !state.redeploy.awaiting.some((m) => m.entryId === a.entry_id && !waitsForSuccessor(m.tool)) &&
        !(
          shownCopy(a.identity, a.entry_id, a.path) &&
          state.redeploy.moves.some(
            (m) => m.rowId === a.entry_id && m.from === a.path && a.project_id === (m.projectId ?? null),
          )
        )
      ) {
        report.refused_answers.push(refusedAnswer(a.path, a.entry_id, a.project_id));
      }
      if (a.question === "occupied" && !state.redeploy.moves.some((m) => isPlanned(m) && !folderGone(m) && namesMove(a, m))) {
        report.refused_answers.push(refusedAnswer(a.path, a.row_ids.join(","), a.project_id));
      }
    }
    state.redeploy = { moves: remaining, awaiting };
    for (const from of selectedBefore) {
      const to = toolByKey(from)!.key;
      report.rekeyed.push({ project_id: null, from, to });
      const selected = state.settings.global_selected_tools ?? [];
      state.settings.global_selected_tools = [...new Set(selected.map((tool) => (tool === from ? to : tool)))];
    }
    for (const project of state.projects) {
      // The entries offered, and each one a move of this run emptied.
      const stale = staleProjectTools(project).filter(
        ({ from }) =>
          staleBefore.some((entry) => entry.project_id === project.id && entry.from === from) ||
          report.moves.some((moved) => moved.project_id === project.id && moved.rows.some((row) => row.tool === from)),
      );
      report.rekeyed.push(...stale);
      const became = new Map(stale.map((entry) => [entry.from, entry.to]));
      project.tools = [...new Set(project.tools.map((tool) => became.get(tool) ?? tool))];
    }
    return { report, skills: skillsDto(), preview: redeployPreview() };
  };

  // Rust `catalog::duplicate_reads`: an installed reader's snapshot pairs,
  // kept to the installed entries (the snapshot never names a sibling).
  const duplicateReads = (key: string): ToolInfoDto["duplicate_readers"] => {
    const reads = DUPLICATE_READS[key];
    if (!reads || !isInstalled(key)) return null;
    const keys = reads.keys.filter((other) => isInstalled(other));
    return keys.length > 0 ? { keys, behaviour: reads.behaviour } : null;
  };

  // The same rule for a detected reader-only harness, its deploy dir being the
  // `.agents/skills` entry's (Rust `catalog::pairs_of`).
  const readerDuplicateReads = (reader: (typeof READER_REGISTRY)[number]): ToolInfoDto["duplicate_readers"] => {
    if (!reader.duplicates || !isReaderDetected(reader.key)) return null;
    const keys = reader.duplicates.keys.filter((other) => isInstalled(other));
    return keys.length > 0 ? { keys, behaviour: reader.duplicates.behaviour } : null;
  };

  const toolStatus = (recordDetected: boolean): ToolStatusDto => {
    const installed = TOOL_REGISTRY.filter((t) => isInstalled(t.key)).map((t) => t.key);
    // Rust: a read that records nothing leaves a new harness to the one that announces it.
    const newly = recordDetected ? installed.filter((k) => !state.seenTools.includes(k)) : [];
    if (recordDetected) state.seenTools = [...installed];
    return {
      tools: TOOL_REGISTRY.map((t) => ({
        key: t.key,
        label: t.label,
        installed: isInstalled(t.key),
        folder_key: servingFolder(t.key),
        shared_with: TOOL_REGISTRY.filter((other) => ownFolderOf(other.key) === ownFolderOf(t.key)).map((other) => other.key),
        constituents: [],
        readers:
          t.key === VIRTUAL_GROUP_KEY
            ? READER_REGISTRY.map((r) => ({
                key: r.key,
                label: r.label,
                installed: isReaderDetected(r.key),
                duplicate_readers: readerDuplicateReads(r),
              }))
            : [],
        placement: {
          skills_dir: `~/${t.correctedDir ?? t.globalDir}`,
          detect_dirs: [`~/${fixtureDetectDir(t.globalDir)}`],
          supports_symlink: t.supportsSymlink ?? true,
        },
        duplicate_readers: duplicateReads(t.key),
      })),
      installed,
      newly_installed: newly,
    };
  };

  const projectToolStatus = (): ToolStatusDto => {
    const catalog = projectCatalog();
    const tools = catalog.map((t) => ({
      key: t.key,
      label: t.label,
      installed: isProjectToolInstalled(state, t.key),
      folder_key: projectFolderOf(t.key),
      shared_with: catalog.filter((o) => o.projectDir === t.projectDir).map((o) => o.key),
      constituents:
        t.key === VIRTUAL_GROUP_KEY
          ? [...TOOL_REGISTRY.filter((o) => o.grouped).map((o) => o.label), ...READER_REGISTRY.map((r) => r.label)]
          : [],
      readers: [],
      placement: null,
      duplicate_readers: null,
    }));
    return { tools, installed: tools.filter((t) => t.installed).map((t) => t.key), newly_installed: [] };
  };

  // -------------------------------------------------------------------------
  // The handler table
  // -------------------------------------------------------------------------

  const skillResult = (report: RefreshReport): SkillMutationResultDto => ({ report, skills: skillsDto() });

  /**
   * The Add batch (Rust `install_batch::install_selection_with`): per
   * candidate, acquire (a latency step, cancellable between candidates and
   * after an acquisition — a cancelled candidate finalizes nothing), then
   * finalize + first sync through the global batch with the same-content
   * policy. Collisions are collected as `TARGET_EXISTS` rows, never asked.
   */
  const installBatch = async (
    request: InstallRequest,
    onProgress: ProgressSink<InstallProgressDto>,
  ): Promise<InstallBatchReport> => {
    state.cancelRequested = false;
    const total = request.candidates.length;
    const candidates: InstallCandidateOutcome[] = [];
    const labelOf = (subpath: string, name: string | null) =>
      name || (subpath === "." ? null : subpath.split("/").pop()) || subpath;
    for (const [i, candidate] of request.candidates.entries()) {
      const label = labelOf(candidate.subpath, candidate.name_override);
      const settle = (status: InstallCandidateOutcome["status"], name = label) =>
        candidates.push({ subpath: candidate.subpath, name, status });
      if (state.cancelRequested) {
        settle({ status: "cancelled" });
        continue;
      }
      emit(onProgress, { index: i + 1, total, name: label });
      await pause(request.source.kind === "git" ? 650 : 400);
      try {
        const staged =
          request.source.kind === "git"
            ? (() => {
                const { repo } = findRepo(request.source.url);
                const found =
                  repo.candidates.find((c) => c.subpath === candidate.subpath) ??
                  fail({ code: "SUBPATH_MISSING", subpath: candidate.subpath });
                // A transient acquisition failure: the first attempt fails,
                // a retry succeeds (ticket 16's Retry).
                if (found.failOnce) {
                  const error = found.failOnce;
                  delete found.failOnce;
                  fail(error);
                }
                return {
                  name: candidate.name_override ?? found.name,
                  description: found.description,
                  sourceType: "git" as const,
                  sourceRef: request.source.url.trim(),
                  invocation: found.invocation,
                };
              })()
            : (() => {
                const local = findLocal(request.source.root);
                const found =
                  local.candidates.find((c) => c.subpath === candidate.subpath) ??
                  fail({ code: "SUBPATH_MISSING", subpath: candidate.subpath });
                if (!found.valid) fail({ code: "SKILL_INVALID", reason: found.reason ?? "missing_skill_md" });
                const tool = insideToolDir(local.path);
                if (tool) fail({ code: "LOCAL_SOURCE_INSIDE_TOOL_DIR", path: local.path, tool: tool.key });
                return {
                  name: candidate.name_override ?? found.name,
                  description: found.description ?? found.name,
                  sourceType: "local" as const,
                  sourceRef: candidate.subpath === "." ? local.path : `${local.path}/${candidate.subpath}`,
                };
              })();
        // Cancelled while acquiring: the staged bytes are discarded.
        if (state.cancelRequested) {
          settle({ status: "cancelled" });
          continue;
        }
        const skill = finalize(staged);
        const targets =
          request.deploy && request.tools.length > 0
            ? await syncBatch(
                [{ skill_id: skill.dto.id, name: skill.dto.name, source_path: skill.dto.central_path }],
                request.tools,
                {
                  overwrite: false,
                  overwrite_if_same_content: request.overwrite_if_same_content,
                  overrides: request.overrides
                    .filter((o) => o.skill_name === skill.dto.name)
                    .map((o) => ({ skill_id: skill.dto.id, tool: o.tool, path: null, decision: o.decision })),
                },
                null,
              )
            : [];
        settle({ status: "installed", skill: installResult(skill), targets }, skill.dto.name);
      } catch (error) {
        settle({ status: "failed", error: error as CommandError });
      }
    }
    return { candidates };
  };

  /**
   * The overwrite ask's project retry (Rust `project_sync::resolve_collisions`):
   * Overwrite re-syncs over the folder; Keep keeps the row `disabled`, owning
   * nothing, reported `declined`. A collision in a project whose folder has
   * since gone is not answered: the project is one skip (`null` here).
   */
  const resolveCollision = (decision: AssignmentDecision): ProjectSyncOutcome | null => {
    // Rust `resolve_collisions_unlocked` looks the assignment row up: a gone
    // project, like a gone row, is that decision's NOT_FOUND row (#90).
    const project = state.projects.find((p) => p.id === decision.project_id);
    // The answer applies to exactly the row it was asked about: its own key.
    const a = project?.assignments.find((x) => x.skill_id === decision.skill_id && x.tool === decision.tool);
    if (!project || !a) {
      return {
        assignment_id: null,
        project_id: decision.project_id,
        skill_id: decision.skill_id,
        skill_name: "",
        tool: decision.tool,
        folder_key: projectFolderOf(decision.tool),
        status: { status: "failed", error: { code: "NOT_FOUND", kind: "assignment", id: `${decision.project_id}/${decision.skill_id}/${decision.tool}` } },
      };
    }
    // Rust `resolve_collisions_unlocked`: the answer applies to the path its
    // ask showed — a row that resolves elsewhere now (the project moved, the
    // stored name changed) is a stale answer, nothing touched.
    if (assignmentPath(project, a) !== decision.path)
      return outcomeOf(project, a, { status: "failed", error: { code: "NOT_FOUND", kind: "target", id: decision.path } });
    if (isDisabledAssignment(a)) return outcomeOf(project, a, skippedDisabled);
    // Only a row whose path holds its own artifact again has nothing left to
    // answer; a claiming row another folder took the path of is answered.
    if (a.synced_at !== null && !state.projectOccupants.includes(assignmentPath(project, a)))
      return outcomeOf(project, a, { status: "already_assigned" });
    if (!project.path_exists) return null;
    if (decision.decision === "keep") {
      a.status = "disabled";
      a.last_error = null;
      a.synced_at = null;
      a.content_hash = null;
      return outcomeOf(project, a, { status: "declined" });
    }
    const occupied = state.projectOccupants.includes(assignmentPath(project, a));
    const settled = syncAssignment(project, a, true);
    // Rust `resolve_collisions_unlocked`: an Overwrite that replaced a folder is its own kind.
    return outcomeOf(
      project,
      a,
      occupied && settled.status === "synced" ? { status: "overwritten", path: assignmentPath(project, a) } : settled,
    );
  };

  const handlers = {
    getSettings: async () => {
      await pause(40);
      return settingsDto();
    },
    updateSetting: async (update) => {
      await pause(60);
      return applySetting(update);
    },
    getGlobalFolders: async () => {
      await pause(40);
      return folderCatalog();
    },
    saveSharedFolderPreference: async (save) => {
      await pause(60);
      return saveSharedFolderPreference(save);
    },
    saveBothFolders: async (choice) => {
      await pause(60);
      return saveBothFolders(choice);
    },
    saveFolderSelection: async (folders) => {
      await pause(60);
      return saveFolderSelection(folders);
    },
    previewLibraryMove: async (destination) => {
      await pause(120);
      const dest = admitLibraryDestination(destination);
      const moving = state.skills.filter(locatable).length;
      return {
        destination: dest,
        skills: moving,
        missing: state.skills.length - moving,
        kept: 0,
        cloud_sync: cloudSyncOf(dest),
      };
    },
    moveLibrary: async (destination, onProgress) => moveLibrary(destination, onProgress),
    // The fixture's moves never crash, so no resume ever waits to be taken.
    takeResumedLibraryMove: async () => null,
    // Nor does a redeploy: the launch check finishes no journal.
    getRedeployLaunchCheck: async () => {
      await pause(60);
      return { finished: null, preview: redeployPreview() };
    },
    redeployDeployments: async (request, onProgress) => redeployDeployments(request, onProgress),
    getToolStatus: async (recordDetected) => {
      await pause(80);
      return toolStatus(recordDetected);
    },
    getProjectToolStatus: async () => {
      await pause(60);
      return projectToolStatus();
    },
    clearGitCacheNow: async () => {
      await pause(300);
      // An entry an acquisition is using is skipped and counted, and stays.
      const cleared = state.gitCacheEntries - state.gitCacheEntriesInUse;
      state.gitCacheEntries = state.gitCacheEntriesInUse;
      return { cleared, in_use: state.gitCacheEntriesInUse };
    },
    getOnboardingPlan: async () => {
      await pause(350);
      return buildPlan();
    },
    listLocalSkillsCmd: async (basePath) => {
      await pause(250);
      return clone(findLocal(basePath).candidates);
    },
    listGitSkillsCmd: async (repoUrl, targetName) => {
      await pause(700);
      const { repo, parsed } = findRepo(repoUrl);
      const inScope = parsed.subpath
        ? repo.candidates.filter((c) => c.subpath === parsed.subpath || c.subpath.startsWith(`${parsed.subpath}/`))
        : repo.candidates;
      if (parsed.subpath && inScope.length === 0) fail({ code: "SUBPATH_MISSING", subpath: parsed.subpath });
      const candidates = listingCandidates(inScope, parsed.branch);
      let target_match: CandidateMatch | null = null;
      if (targetName !== null) {
        const hits = candidates.filter((c) => c.name.toLowerCase() === targetName.toLowerCase());
        target_match =
          hits.length === 1
            ? { kind: "resolved", subpath: hits[0].subpath }
            : hits.length > 1
              ? { kind: "ambiguous", subpaths: hits.map((h) => h.subpath) }
              : { kind: "none" };
      }
      return { candidates, target_match };
    },
    syncSkillsToTools: async (skills, tools, policy, onProgress) => {
      await pause(120);
      return syncBatch(skills, tools, policy, onProgress);
    },
    resolveTargetCollisions: async (decisions) => {
      await pause(160);
      return decisions.map(resolveTargetCollision);
    },
    installSelection: async (request, onProgress) => installBatch(request, onProgress),
    refreshManagedSkills: async (skillIds, onProgress) => refreshBatch(skillIds, onProgress),
    updateManagedSkill: async (skillId, onProgress) => skillResult(await refreshBatch([skillId], onProgress)),
    repointSkillSource: async (skillId, target: RepointTarget) => {
      // Rust `repoint::repoint_skill_source_with`: validate (thrown), then a
      // batch-of-one Update through `refresh_managed_skills_with` — the same
      // cancellation contract and report shape as Update.
      state.cancelRequested = false;
      const skill = findSkill(skillId);
      // A failure after validation is the batch's report row, and settles as
      // the skill's `repoint_failed` health (a cancellation records nothing).
      const refused = (error: CommandError): SkillMutationResultDto => {
        recordUpdateFailure(skill, true, error);
        return skillResult({ skills: [refreshRow(skill, { status: "failed", error })] });
      };
      const parsed =
        target.kind === "git" ? (parseGithub(target.url) ?? fail({ code: "INVALID_GITHUB_URL", url: target.url })) : null;
      if (target.kind === "local") {
        const path = expandHome(target.path);
        const tool = insideToolDir(path);
        if (tool) fail({ code: "LOCAL_SOURCE_INSIDE_TOOL_DIR", path, tool: tool.key });
        findLocal(path);
      }
      // A batch of one: a skill whose Delete was incomplete is set aside
      // before acquisition (Rust `refresh::select_skills`, D35).
      if (skill.dto.health?.kind === "delete_incomplete")
        return skillResult({ skills: [refreshRow(skill, { status: "skipped", reason: { kind: "delete_incomplete" } })] });
      await pause(600);
      // A cancel is the batch's cancelled row, never a failure, no health.
      if (state.cancelRequested) return skillResult({ skills: [refreshRow(skill, { status: "cancelled" })] });
      if (target.kind === "git" && parsed) {
        const repo = state.repos.find((r) => r.slug.toLowerCase() === parsed.slug.toLowerCase());
        if (!repo) return refused({ code: "GIT_CLONE_FAILED", kind: "notFound", detail: `remote: Repository not found (${parsed.slug})` });
        if (repo.listingError) return refused(repo.listingError);
        // A candidate the operator picked (Rust `RepointSelection`) is that folder.
        const chosen = target.kind === "git" ? (target.selection?.subpath ?? null) : null;
        const pick = chosen
          ? repo.candidates.find((c) => c.subpath === chosen)
          : parsed.subpath
          ? repo.candidates.find((c) => c.subpath === parsed.subpath)
          : repo.candidates.length === 1
            ? repo.candidates[0]
            : repo.candidates.find((c) => c.name === skill.dto.name);
        if (!pick) return refused(parsed.subpath ? { code: "SUBPATH_MISSING", subpath: parsed.subpath } : { code: "MULTI_SKILLS" });
        skill.dto.source_type = "git";
        skill.dto.source_ref = target.url.trim();
      } else if (target.kind === "local") {
        skill.dto.source_type = "local";
        skill.dto.source_ref = expandHome(target.path);
      }
      skill.dto.imported_from_tool = null;
      skill.dto.refreshable = true;
      skill.acquisition = {};
      landBytes(skill, 1);
      const targets = propagate(skill);
      settleUpdateHealth(skill, null);
      return skillResult({
        skills: [
          refreshRow(skill, {
            status: "refreshed",
            content_hash: skill.contentHash,
            source_revision: target.kind === "git" ? fingerprint(skill.dto.source_ref ?? "") : null,
            targets,
            edit_conflict: null,
          }),
        ],
      });
    },
    previewRepointSource: async (skillId, target: RepointTarget) => {
      // Rust `repoint::preview_repoint_source_with`: the Re-point's validation
      // and acquisition intent (the skill's own name), writing nothing. A
      // refusal throws; a multi-skill repository answers its candidates.
      state.cancelRequested = false;
      const skill = findSkill(skillId);
      const sameName = (name: string) => name.trim().toLowerCase() === skill.dto.name.trim().toLowerCase();
      if (target.kind === "local") {
        const path = expandHome(target.path);
        const folder = state.localFolders.find((f) => f.path === path);
        const own = folder
          ? folder.candidates.find((c) => c.subpath === ".")
          : state.localFolders.flatMap((f) => f.candidates.filter((c) => `${f.path}/${c.subpath}` === path))[0];
        if (!folder && !own) fail({ code: "SOURCE_PATH_MISSING", path });
        if (!own || own.reason === "missing_skill_md") fail({ code: "SKILL_INVALID", reason: "missing_skill_md" });
        const tool = insideToolDir(path);
        if (tool) fail({ code: "LOCAL_SOURCE_INSIDE_TOOL_DIR", path, tool: tool.key });
        const name = own!.name;
        return { resolved_name: name, ref: null, subpath: null, name_matches: sameName(name), candidates: null };
      }
      const parsed = parseGithub(target.url) ?? fail({ code: "INVALID_GITHUB_URL", url: target.url });
      await pause(500);
      if (state.cancelRequested) fail({ code: "CANCELLED" });
      const { repo } = findRepo(target.url);
      if (target.selection) {
        // A picked candidate (Rust `RepointSelection`): acquired as that
        // folder, on the listing's branch — the pick is already the choice.
        const chosen = target.selection.subpath;
        const pick =
          repo.candidates.find((c) => c.subpath === chosen) ?? fail({ code: "SUBPATH_MISSING", subpath: chosen });
        const branch = target.selection.resolution?.branch ?? parsed.branch;
        return { resolved_name: pick.name, ref: branch, subpath: pick.subpath, name_matches: sameName(pick.name), candidates: null };
      }
      if (parsed.subpath) {
        // The fast path: a named folder, on the named (or assumed) branch.
        const branch = parsed.branch ?? "main";
        const pick =
          repo.candidates.find((c) => c.subpath === parsed.subpath) ??
          fail({ code: "GITHUB_SKILL_NOT_FOUND", url: `https://github.com/${repo.slug}/tree/${branch}/${parsed.subpath}` });
        return { resolved_name: pick.name, ref: branch, subpath: pick.subpath, name_matches: sameName(pick.name), candidates: null };
      }
      // A repository URL: the clone follows the default branch unnamed.
      const candidates = listingCandidates(repo.candidates, parsed.branch);
      const pick = repo.candidates.length === 1 ? repo.candidates[0] : repo.candidates.find((c) => sameName(c.name));
      return {
        resolved_name: pick?.name ?? null,
        ref: parsed.branch,
        subpath: pick?.subpath ?? null,
        name_matches: pick ? sameName(pick.name) : false,
        candidates: candidates.length > 1 ? candidates : null,
      };
    },
    detachSkillFromSource: async (skillId) => {
      await pause(150);
      const skill = findSkill(skillId);
      if (!skill.dto.detachable) {
        fail({ code: "OTHER", message: "only a local skill whose central copy exists can be detached" });
      }
      Object.assign(skill.dto, { source_type: "imported", source_ref: null, imported_from_tool: null, refreshable: false, unlocatable: null, detachable: false });
      return null;
    },
    // Rust `skill_health::dismiss_outcome`: only `import_failed` is
    // dismissable; a newer outcome of another kind is left alone.
    clearSkillHealth: async (skillId, kind) => {
      await pause(60);
      if (kind !== "import_failed") fail({ code: "OTHER", message: `skill health ${kind} is not dismissable` });
      clearHealth(findSkill(skillId), ["import_failed"]);
      return null;
    },
    importOnboardingSelection: async (selections, policy, onProgress: ProgressSink<ImportProgressDto>) => {
      await pause(150);
      const plan = buildPlan();
      const groups: ImportGroupOutcome[] = [];
      const total = selections.length;
      for (const [i, selection] of selections.entries()) {
        emit(onProgress, { index: i + 1, total, group_name: selection.group_name, phase: "admitting" });
        await step(total * 2);
        const admitted = admit(selection, plan);
        let status: ImportGroupStatus;
        if (admitted.ok) {
          emit(onProgress, { index: i + 1, total, group_name: selection.group_name, phase: "applying" });
          await step(total * 2);
          status =
            admitted.replace !== null
              ? await replaceGroup(admitted.group, admitted.replace)
              : await importGroup(selection, admitted.group, policy);
        } else {
          status = admitted.status;
        }
        groups.push({ group_name: selection.group_name, status });
      }
      return { groups };
    },
    getManagedSkills: async () => {
      await pause(90);
      return skillsDto();
    },
    setSkillInvocationOverride: async (skillId, mode) => {
      await pause(250);
      const skill = findSkill(skillId);
      if (skill.files.length === 0) fail({ code: "CENTRAL_PATH_MISSING", path: skill.dto.central_path });
      const base = skill.dto.invocation_override?.base_mode ?? skill.dto.invocation_mode;
      skill.dto.invocation_override = mode === null ? null : { mode, base_mode: base, conflict: false };
      skill.dto.invocation_mode = mode ?? base;
      skill.files = skillFiles(skill.dto.name, skill.dto.description ?? skill.dto.name, skill.dto.invocation_mode);
      skill.contentHash = hashFiles(skill.files);
      skill.dto.updated_at = now();
      const targets = propagate(skill);
      // A saved (or cleared) Edit is the Edit family's success.
      clearHealth(skill, EDIT_FAMILY);
      return {
        report: { skill_id: skill.dto.id, skill_name: skill.dto.name, propagation: { targets } },
        skills: skillsDto(),
      };
    },
    deleteManagedSkill: async (skillId) => {
      await pause(300);
      const skill = findSkill(skillId);
      const parts = [removeGlobalRows(skill, skill.dto.targets.map((t) => t.tool))];
      for (const project of state.projects) {
        parts.push(removeAssignments(project, (a) => a.skill_id !== skillId));
      }
      const failure = parts
        .flatMap((part) => part.targets)
        .find((target) => target.status.status === "failed");
      if (failure && failure.status.status === "failed") {
        // A kept Delete settles as the skill's `delete_incomplete` health.
        recordHealth(skill, "delete_incomplete", failure.status.error);
        return removal(parts);
      }
      state.skills = state.skills.filter((s) => s !== skill);
      return removal(parts, { central_removed: true, record_deleted: true });
    },
    disableSkillTargets: async (scope: DisableScope) => {
      await pause(200);
      if (scope.kind === "skill_tool") return removal(disablePair(findSkill(scope.skill_id), scope.tool));
      const skills =
        scope.kind === "skill"
          ? [findSkill(scope.skill_id)]
          : state.skills.filter((s) => scope.skill_ids.includes(s.dto.id));
      return removal(skills.flatMap(disableSkill));
    },
    enableSkillTargets: async (scope: DisableScope, overrides) => {
      await pause(200);
      if (scope.kind === "skill_tool") return enablePair(findSkill(scope.skill_id), scope.tool, overrides);
      const skills =
        scope.kind === "skill"
          ? [findSkill(scope.skill_id)]
          : state.skills.filter((s) => scope.skill_ids.includes(s.dto.id));
      const report: EnableReport = { global: [], projects: { skipped_projects: [], items: [] } };
      for (const skill of skills) {
        const one = await enableSkill(skill, overrides);
        report.global.push(...one.global);
        absorb(report.projects, one.projects);
      }
      return report;
    },
    getFeaturedSkills: async () => {
      await pause(300);
      return clone(state.featured);
    },
    searchSkillsOnline: async (query, limit) => {
      await pause(450);
      const q = query.trim().toLowerCase();
      if (!q) return [];
      return clone(state.online.filter((s) => s.name.includes(q) || s.source.includes(q)).slice(0, limit ?? 20));
    },
    listSkillFiles: async (centralPath) => {
      await pause(80);
      const files =
        state.skills.find((s) => s.dto.central_path === centralPath)?.files ?? previews.get(centralPath) ?? [];
      if (files.length === 0) fail({ code: "CENTRAL_PATH_MISSING", path: centralPath });
      return files.map((f) => ({ path: f.path, size: new TextEncoder().encode(f.content).length }));
    },
    listOccupantFiles: async (path, skillId) => {
      await pause(80);
      // Rust `admit_occupant`: only a folder an ask reported, exactly.
      const theirs = state.reportedOccupants[path] ?? fail({ code: "NOT_FOUND", kind: "occupant", id: path });
      const ours = state.skills.find((s) => s.dto.id === skillId)?.files ?? [];
      const size = (content: string) => new TextEncoder().encode(content).length;
      // Rust `OCCUPANT_FILES_MAX`: the folder's listing is bounded; the
      // skill's files are probed in full, so one past the bound is compared.
      const listed = theirs.slice(0, OCCUPANT_FILES_MAX);
      const compare = (file: { path: string; content: string }): FileComparison => {
        const mine = ours.find((f) => f.path === file.path);
        return !mine ? "only_here" : mine.content === file.content ? "same" : "changed";
      };
      return {
        entries: [
          ...listed.map((file) => ({ path: file.path, size: size(file.content), compared: compare(file) })),
          ...ours
            .filter((mine) => !listed.some((file) => file.path === mine.path))
            .map((mine) => {
              const file = theirs.find((f) => f.path === mine.path);
              return file
                ? { path: file.path, size: size(file.content), compared: compare(file) }
                : { path: mine.path, size: size(mine.content), compared: "only_in_skill" as const };
            }),
        ],
        truncated: theirs.length > OCCUPANT_FILES_MAX,
      };
    },
    readOccupantFile: async (path, skillId, filePath) => {
      await pause(50);
      const theirs = state.reportedOccupants[path] ?? fail({ code: "NOT_FOUND", kind: "occupant", id: path });
      const ours = state.skills.find((s) => s.dto.id === skillId)?.files ?? [];
      return {
        occupant: theirs.find((f) => f.path === filePath)?.content ?? null,
        skill: ours.find((f) => f.path === filePath)?.content ?? null,
      };
    },
    readSkillFile: async (centralPath, filePath) => {
      await pause(50);
      const files = state.skills.find((s) => s.dto.central_path === centralPath)?.files ?? previews.get(centralPath) ?? [];
      const file = files.find((f) => f.path === filePath);
      return file ? file.content : fail({ code: "NOT_FOUND", kind: "file", id: filePath });
    },
    cloneExploreSkill: async (sourceUrl, skillName) => {
      state.cancelRequested = false;
      await pause(800);
      if (state.cancelRequested) fail({ code: "CANCELLED" });
      const { repo, parsed } = findRepo(sourceUrl);
      const candidate =
        repo.candidates.find((c) => (parsed.subpath ? c.subpath === parsed.subpath : c.name === skillName)) ??
        repo.candidates[0] ??
        fail({ code: "SUBPATH_MISSING", subpath: parsed.subpath ?? skillName ?? "." });
      const path = `${HOME}/Library/Caches/com.skillshub.app/explore/${repo.slug.replace("/", "__")}/${candidate.name}`;
      previews.set(path, skillFiles(candidate.name, candidate.description, candidate.invocation ?? "user-and-model"));
      return path;
    },
    hideExploreSkill: async (sourceUrl) => {
      if (!state.hiddenExplore.includes(sourceUrl)) state.hiddenExplore.push(sourceUrl);
      return null;
    },
    unhideExploreSkill: async (sourceUrl) => {
      state.hiddenExplore = state.hiddenExplore.filter((u) => u !== sourceUrl);
      return null;
    },
    getHiddenExploreSkills: async () => [...state.hiddenExplore],
    cancelCurrentOperation: async () => {
      state.cancelRequested = true;
      return null;
    },
    revealPath: async (path) => {
      state.revealed.push(path);
      console.info(`[fixture] reveal_path: would show ${path} in the file manager`);
      return null;
    },
    openLogFolder: async () => {
      console.info("[fixture] open_log_folder: would reveal ~/Library/Logs/com.skillshub.app/skills-hub.log");
      return null;
    },
    registerProject: async (path) => {
      await pause(200);
      const resolved = expandHome(path);
      if (!resolved.startsWith("/")) fail({ code: "INVALID_PATH", path, reason: "missing" });
      if (state.projects.some((p) => p.path === resolved)) fail({ code: "DUPLICATE_PROJECT", path: resolved });
      const at = now();
      const project: FixtureProject = {
        id: newId("prj"),
        name: basename(resolved),
        path: resolved,
        created_at: at,
        updated_at: at,
        path_exists: true,
        tools: [],
        assignments: [],
        gitignore: { in_gitignore: false, in_exclude: false },
      };
      state.projects.push(project);
      return viewOf(project);
    },
    removeProject: async (projectId) => {
      await pause(250);
      const project = findProject(projectId);
      const removed = removeAssignments(project, () => false);
      const report = removal(removed);
      if (!failedIn(removed.targets)) {
        state.projects = state.projects.filter((p) => p !== project);
      }
      return { projects: projectsDto(), report };
    },
    listProjects: async () => {
      await pause(80);
      return projectsDto();
    },
    updateProjectPath: async (projectId, path) => {
      await pause(150);
      const project = findProject(projectId);
      const resolved = expandHome(path);
      if (state.projects.some((p) => p !== project && p.path === resolved)) fail({ code: "DUPLICATE_PROJECT", path: resolved });
      // Rust `SkillStore::update_project_path`: every recorded place follows the root.
      const moved = (path: string) => (path.startsWith(`${project.path}/`) ? resolved + path.slice(project.path.length) : path);
      for (const [id, place] of Object.entries(project.places ?? {})) project.places![id] = moved(place);
      for (const move of [...state.redeploy.moves, ...state.redeploy.awaiting])
        if (move.projectId === projectId) Object.assign(move, { from: moved(move.from), to: moved(move.to) });
      Object.assign(project, { path: resolved, name: basename(resolved), path_exists: true, updated_at: now() });
      return viewOf(project);
    },
    configureProjectTools: async (projectId, tools, gitignore) => {
      await pause(250);
      const project = findProject(projectId);
      for (const tool of tools) {
        if (!projectCatalog().some((t) => t.key === projectEntryKey(tool))) fail({ code: "UNKNOWN_TOOL", tool });
      }
      const dropped = project.tools.filter((t) => !tools.includes(t));
      // Rust `configure_project_tools_unlocked`: a dropped Tool whose project
      // folder a kept Tool still uses (Trae and Trae CN) leaves its rows.
      // (A kept key no catalog lists holds its folder too, unless that folder's
      // own entry is being dropped.)
      const listed = (tool: string) => projectEntryKey(tool) === tool;
      const entryDropped = (folder: string) => dropped.some((tool) => listed(tool) && projectFolderOf(tool) === folder);
      const keptFolders = new Set(
        tools.filter((tool) => listed(tool) || !entryDropped(projectFolderOf(tool))).map(projectFolderOf),
      );
      const goneFolders = new Set(dropped.map(projectFolderOf).filter((folder) => !keptFolders.has(folder)));
      // A dropped harness's own rows under a key that is not its folder's go
      // with it, whoever still serves the folder.
      const goes = (a: StoredAssignment) =>
        !tools.includes(a.tool) &&
        (goneFolders.has(projectFolderOf(a.tool)) || (dropped.includes(a.tool) && projectFolderOf(a.tool) !== a.tool));
      const report = removal(removeAssignments(project, (a) => !goes(a)));
      const stuck = new Set(project.assignments.filter(goes).map((a) => projectFolderOf(a.tool)));
      project.tools = [...tools, ...dropped.filter((t) => stuck.has(projectFolderOf(t)))];
      if (gitignore) project.gitignore = { in_gitignore: gitignore.add_to_gitignore, in_exclude: gitignore.add_to_exclude };
      project.updated_at = now();
      return { view: viewOf(project), report };
    },
    getProjectView: async (projectId) => {
      await pause(90);
      return viewOf(findProject(projectId));
    },
    toggleProjectSkillAssignment: async (projectId, skillId, tool) => {
      await pause(180);
      const project = findProject(projectId);
      const skill = findSkill(skillId);
      if (folderAssignments(project, skillId, tool).length > 0) {
        const folder = projectFolderOf(tool);
        const report = removal(
          removeAssignments(project, (a) => !(a.skill_id === skillId && projectFolderOf(a.tool) === folder)),
        );
        return { kind: "unassigned", view: viewOf(project), report };
      }
      if (!project.path_exists) return { kind: "assigned", view: viewOf(project), report: folderMissing(project) };
      if (!project.tools.includes(tool)) fail({ code: "UNKNOWN_TOOL", tool });
      const item = assign(project, skill, tool);
      return { kind: "assigned", view: viewOf(project), report: { items: [item], skipped_projects: [] } };
    },
    resyncProject: async (projectId) => {
      await pause(400);
      const project = findProject(projectId);
      const report = resyncAssignments(project, project.assignments);
      return { view: viewOf(project), report };
    },
    resyncProjectAssignment: async (projectId, skillId, tool) => {
      await pause(220);
      const project = findProject(projectId);
      // Every row of the cell's folder, each by itself (Rust `resync_assignment`).
      const rows = folderAssignments(project, skillId, tool);
      if (rows.length === 0) return fail({ code: "NOT_FOUND", kind: "assignment", id: `${projectId}/${skillId}/${tool}` });
      const report = resyncAssignments(project, rows);
      return { view: viewOf(project), report };
    },
    resolveProjectCollisions: async (decisions) => {
      await pause(200);
      const report: ProjectSyncReport = { items: [], skipped_projects: [] };
      for (const decision of decisions) {
        const item = resolveCollision(decision);
        absorb(report, item ? { items: [item], skipped_projects: [] } : folderMissing(findProject(decision.project_id)));
      }
      return report;
    },
    resyncAllProjects: async () => {
      await pause(700);
      const report: ProjectSyncReport = { items: [], skipped_projects: [] };
      for (const project of state.projects) absorb(report, resyncAssignments(project, project.assignments));
      return { report, projects: projectsDto() };
    },
    bulkAssignSkill: async (projectId, skillId) => {
      await pause(300);
      const project = findProject(projectId);
      const skill = findSkill(skillId);
      // Rust `assign_skill_to_tools`: a missing folder is not entered.
      if (!project.path_exists) return { view: viewOf(project), report: folderMissing(project) };
      // One folder, one assignment: tools sharing a project folder are one item.
      const folders = [...new Set(project.tools.map(projectFolderOf))];
      const items = folders.map((tool) => {
        // The folder's state is the one presentation fold over its rows.
        const [existing] = foldFolderRows(folderAssignments(project, skillId, tool), projectFolderOf);
        if (!existing) return assign(project, skill, tool);
        // Rust: the folder's disabled intent (any row `disabled`) or a skill
        // disabled at skill grain answers Disabled.
        const off = existing.disabled || isDisabledAssignment(existing);
        if (off) return outcomeOf(project, existing, skippedDisabled);
        // Rust: what the project view marks waiting (`redeploy::pending_in_project`).
        const waitsAt = pendingPlace(project, { skill_id: skillId, tool: projectFolderOf(tool) });
        return outcomeOf(
          project,
          existing,
          waitsAt !== null
            ? { status: "skipped", reason: { reason: "redeploy_pending", path: waitsAt } }
            : { status: "already_assigned" },
        );
      });
      return { view: viewOf(project), report: { items, skipped_projects: [] } };
    },
    bulkUnassignSkill: async (projectId, skillId) => {
      await pause(250);
      const project = findProject(projectId);
      const report = removal(removeAssignments(project, (a) => a.skill_id !== skillId));
      return { view: viewOf(project), report };
    },
    updateProjectGitignore: async (projectId, gitignore) => {
      await pause(120);
      const project = findProject(projectId);
      project.gitignore = { in_gitignore: gitignore.add_to_gitignore, in_exclude: gitignore.add_to_exclude };
      return null;
    },
    getProjectGitignoreStatus: async (projectId) => {
      await pause(60);
      return clone(findProject(projectId).gitignore);
    },
  } satisfies FixtureHandlers;

  /** The fixture counterpart of `invokeTauri`: same name, same positional args. */
  const invoke = <K extends CommandName>(
    command: K,
    ...args: Parameters<Commands[K]>
  ): Promise<Awaited<ReturnType<Commands[K]>>> => {
    const handler = (handlers as FixtureHandlers)[command] as (
      ...handlerArgs: Parameters<Commands[K]>
    ) => Promise<Awaited<ReturnType<Commands[K]>>>;
    return handler(...args);
  };

  return { state, handlers: handlers as FixtureHandlers, invoke };
}

export type FixtureBackend = ReturnType<typeof createFixtureBackend>;
