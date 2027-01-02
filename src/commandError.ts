// The single frontend consumer of the backend's structured CommandError
// (see src-tauri/src/core/errors.rs and the generated union in
// src/bindings/index.ts). All user-facing error copy is composed here
// via i18n; nothing else in the frontend should inspect command failures.

import type {
  CommandError,
  DestinationRefusal,
  LibraryDestinationRefusal,
  RemovalRefusal,
} from "./bindings";
import { INVOCATION_LABEL_KEY, toolLabel } from "./lib/skillPresentation";

type TranslateFn = (key: string, opts?: Record<string, unknown>) => string;

// Compiler-derived whitelist of wire codes: `satisfies` forces this map to
// stay in exact sync with the generated union, so adding a Rust variant
// (which regenerates src/bindings/index.ts) fails `npm run build`
// until the frontend handles the new code here and in describeCommandError.
const COMMAND_ERROR_CODE_MAP = {
  TOOL_NOT_INSTALLED: true,
  TARGET_DISABLED: true,
  REDEPLOY_PENDING: true,
  REDEPLOY_PREVIEW_CHANGED: true,
  FOLDER_CHOICES_CHANGED: true,
  TARGET_EXISTS: true,
  TOOL_NOT_WRITABLE: true,
  SKILL_INVALID: true,
  MULTI_SKILLS: true,
  SKILL_EXISTS: true,
  SKILL_NAME_INVALID: true,
  FINALIZE_ROLLBACK_FAILED: true,
  DUPLICATE_PROJECT: true,
  ASSIGNMENT_EXISTS: true,
  NOT_FOUND: true,
  UNKNOWN_TOOL: true,
  INVALID_PATH: true,
  CANCELLED: true,
  RATE_LIMITED: true,
  GIT_CLONE_FAILED: true,
  GITHUB_SKILL_NOT_FOUND: true,
  INVALID_GITHUB_URL: true,
  PATH_OUTSIDE_TOOL_DIRS: true,
  SKILL_MANIFEST_IO: true,
  SOURCE_PATH_MISSING: true,
  CENTRAL_PATH_MISSING: true,
  SUBPATH_MISSING: true,
  REVEAL_LOG_FAILED: true,
  REVEAL_PATH_FAILED: true,
  SYMLINK_ESCAPES_REPO: true,
  SYMLINK_CHAIN_TOO_DEEP: true,
  NOT_REFRESHABLE: true,
  LOCAL_SOURCE_INSIDE_TOOL_DIR: true,
  SETTING_CORRUPT: true,
  CREDENTIAL_STORE_UNAVAILABLE: true,
  IDENTITY_UNKNOWN: true,
  REMOVAL_REFUSED: true,
  REMOVAL_PERMISSION_DENIED: true,
  LIBRARY_DESTINATION_REFUSED: true,
  LIBRARY_COPY_FAILED: true,
  DESTINATION_REFUSED: true,
  EDIT_CONFLICT: true,
  OTHER: true,
} as const satisfies Record<CommandError["code"], true>;

const COMMAND_ERROR_CODES: ReadonlySet<string> = new Set(
  Object.keys(COMMAND_ERROR_CODE_MAP),
);

function isCommandError(err: unknown): err is CommandError {
  return (
    typeof err === "object" &&
    err !== null &&
    "code" in err &&
    typeof (err as { code: unknown }).code === "string" &&
    COMMAND_ERROR_CODES.has((err as { code: string }).code)
  );
}

/** Normalize any rejection (structured payload, Error, string) to the union. */
export function toCommandError(err: unknown): CommandError {
  if (isCommandError(err)) return err;
  if (err instanceof Error) return { code: "OTHER", message: err.message };
  return { code: "OTHER", message: String(err) };
}

const GIT_CLONE_HINT_KEYS: Record<string, string> = {
  tls: "errors.gitCloneTls",
  auth: "errors.gitCloneAuth",
  notFound: "errors.gitCloneNotFound",
  dns: "errors.gitCloneDns",
  timeout: "errors.gitCloneTimeout",
  refused: "errors.gitCloneRefused",
  execFailed: "errors.gitCloneExecFailed",
  unknown: "errors.gitCloneUnknown",
};

// Exhaustive over the generated reason union: a new refusal fails the build
// until it has copy.
const REMOVAL_REFUSAL_KEYS: Record<RemovalRefusal, string> = {
  centralLibrary: "errors.removalRefusedCentralLibrary",
  resolvesElsewhere: "errors.removalRefusedResolvesElsewhere",
  containsMount: "errors.removalRefusedContainsMount",
  mountPoint: "errors.removalRefusedMountPoint",
  mountTableUnreadable: "errors.removalRefusedMountTableUnreadable",
};

// Exhaustive over the generated reason union: a new refusal fails the build
// until it has copy.
const DESTINATION_REFUSAL_KEYS: Record<DestinationRefusal, string> = {
  inLibrary: "errors.destinationRefused.inLibrary",
  outsideSkillsFolder: "errors.destinationRefused.outsideSkillsFolder",
  overlapsDeployment: "errors.destinationRefused.overlapsDeployment",
  cannotReplaceSafely: "errors.destinationRefused.cannotReplaceSafely",
  localSource: "errors.destinationRefused.localSource",
  usedByDeployment: "errors.destinationRefused.usedByDeployment",
  useUnknown: "errors.destinationRefused.useUnknown",
  projectDeployment: "errors.destinationRefused.projectDeployment",
  recordedDeployment: "errors.destinationRefused.recordedDeployment",
};

// Exhaustive over the generated reason union: a new refusal fails the build
// until it has copy.
const LIBRARY_DESTINATION_KEYS: Record<LibraryDestinationRefusal, string> = {
  notAbsolute: "errors.libraryDestination.notAbsolute",
  overlapsLibrary: "errors.libraryDestination.overlapsLibrary",
  insideHarnessDir: "errors.libraryDestination.insideHarnessDir",
  insideProjectDir: "errors.libraryDestination.insideProjectDir",
  insideGitCache: "errors.libraryDestination.insideGitCache",
  notEmpty: "errors.libraryDestination.notEmpty",
  notWritable: "errors.libraryDestination.notWritable",
};

const INVALID_PATH_KEYS: Record<string, string> = {
  missing: "errors.invalidPathMissing",
  not_a_directory: "errors.invalidPathNotADirectory",
  not_a_folder_name: "errors.invalidPathNotAFolderName",
};

/** A localized sentence followed by a structured detail (a path, a subpath,
 * diagnostics) on its own line — the detail never travels inside the prose. */
function withDetail(message: string, detail: string): string {
  return detail ? `${message}\n\n${detail}` : message;
}

/**
 * Localized user-facing message for a command failure, or `null` when the
 * failure should be silently ignored (user-initiated cancellation).
 */
export function describeCommandError(
  err: unknown,
  t: TranslateFn,
): string | null {
  const e = toCommandError(err);
  switch (e.code) {
    case "TOOL_NOT_INSTALLED":
      return t("errors.toolNotInstalled");
    case "TARGET_DISABLED":
      // A skip reason, not a failure: the pair (or the whole skill) is
      // Disabled and only Enable brings it back.
      return t("errors.targetDisabled", { tool: toolLabel(t, e.tool) });
    case "REDEPLOY_PENDING":
      // A skip reason, not a failure: the Deployment waits for Move
      // Deployments, which moves it without orphaning its old folder.
      return t("errors.redeployPending", { tool: toolLabel(t, e.tool), path: e.path });
    case "REDEPLOY_PREVIEW_CHANGED":
      // Refused whole: what there is now is offered again.
      return t("errors.redeployPreviewChanged");
    case "FOLDER_CHOICES_CHANGED":
      // Refused whole: the question is asked again over what is there now.
      return t("errors.folderChoicesChanged");
    case "TARGET_EXISTS":
      return t("errors.targetExists");
    case "TOOL_NOT_WRITABLE":
      return t("errors.toolNotWritable", { tool: e.tool, path: e.path });
    case "SKILL_INVALID":
      return e.reason === "missing_skill_md"
        ? t("errors.skillInvalidMissingSkillMd")
        : t("errors.skillInvalid", { reason: e.reason });
    case "MULTI_SKILLS":
      return t("errors.multiSkillsRepo");
    case "SKILL_EXISTS":
      return t("errors.skillExistsInHubNamed", { name: e.name });
    case "SKILL_NAME_INVALID":
      return t("errors.skillNameInvalid", { name: e.name });
    case "FINALIZE_ROLLBACK_FAILED":
      return withDetail(
        e.backup !== null
          ? t("errors.finalizeRollbackFailed", { central: e.central, backup: e.backup })
          : t("errors.finalizeRollbackFailedNoBackup", { central: e.central }),
        e.detail,
      );
    case "DUPLICATE_PROJECT":
      return t("projects.duplicateError") + (e.path ? `: ${e.path}` : "");
    case "ASSIGNMENT_EXISTS":
      return t("projects.assignmentExistsError");
    case "NOT_FOUND":
      // A stale overwrite answer (Sol N3): the Deployment changed under the ask.
      if (e.kind === "target") return t("errors.staleAnswer");
      // A folder card's switch, for a folder that serves no harness any more.
      if (e.kind === "folder") return t("errors.folderGone");
      // A folder no ask reported (or one reported too long ago) is never read or revealed.
      if (e.kind === "occupant") return t("errors.occupantNotReported");
      return t("projects.notFoundError") + `: ${e.kind}:${e.id}`;
    case "UNKNOWN_TOOL":
      return t("errors.unknownTool", { tool: e.tool });
    case "INVALID_PATH": {
      const key = INVALID_PATH_KEYS[e.reason];
      return key
        ? t(key, { path: e.path })
        : t("errors.invalidPath", { path: e.path, reason: e.reason });
    }
    case "CANCELLED":
      return null;
    case "RATE_LIMITED":
      return e.resetMinutes > 0
        ? t("errors.rateLimited", { minutes: e.resetMinutes })
        : t("errors.rateLimitedNoEta");
    case "GIT_CLONE_FAILED":
      return withDetail(
        t(GIT_CLONE_HINT_KEYS[e.kind] ?? "errors.gitCloneUnknown"),
        e.detail,
      );
    case "GITHUB_SKILL_NOT_FOUND":
      return t("errors.githubSkillNotFound", { url: e.url });
    case "INVALID_GITHUB_URL":
      return t("errors.invalidGithubUrl", { url: e.url });
    case "PATH_OUTSIDE_TOOL_DIRS":
      return t("errors.pathOutsideToolDirs", { path: e.path });
    case "REMOVAL_REFUSED":
      // Physical admission refused the removal: a folder on the way is an
      // alias (the copy says where the path really leads), or a folder
      // inside it is a mount (the copy names it).
      return t(REMOVAL_REFUSAL_KEYS[e.reason], { path: e.path, resolved: e.resolved });
    case "DESTINATION_REFUSED":
      // Refused before anything was written: the folder resolves into the
      // Library, outside the folder Skills Hub manages for the row, or into
      // (or around) another Deployment — or (the redeploy) the folder at the
      // new place could not be replaced without a moment the skill is missing.
      // A source recorded by a path that is not absolute has its own remedy,
      // and its own skill, which need not be the one that was moving.
      if (e.relativeSourceOf)
        return t("errors.destinationRefused.relativeSource", { path: e.path, resolved: e.resolved, name: e.relativeSourceOf });
      return t(DESTINATION_REFUSAL_KEYS[e.reason], { path: e.path, resolved: e.resolved });
    case "REMOVAL_PERMISSION_DENIED":
      // The OS refused for lack of permission: say what to check and that a
      // retry fails the same way; the I/O chain stays in `detail` for the log.
      return t("errors.removalPermissionDenied", { path: e.path });
    case "SKILL_MANIFEST_IO":
      return withDetail(t("errors.skillManifestIo", { path: e.path }), e.detail);
    case "SOURCE_PATH_MISSING":
      return withDetail(t("errors.sourcePathMissing"), e.path);
    case "CENTRAL_PATH_MISSING":
      return withDetail(t("errors.centralPathMissing"), e.path);
    case "SUBPATH_MISSING":
      return withDetail(t("errors.subpathMissing"), e.subpath);
    case "REVEAL_LOG_FAILED":
      return withDetail(t("errors.revealLogFailed"), e.detail);
    case "REVEAL_PATH_FAILED":
      // A refusal says why (no diagnostics to show); the opener's failure
      // keeps its chain as the detail line.
      if (e.reason === "notManaged") return t("revealRefusal.notManaged", { path: e.path });
      if (e.reason === "gone") return t("revealRefusal.gone", { path: e.path });
      return withDetail(t("revealPath.failed", { path: e.path }), e.detail);
    case "SYMLINK_ESCAPES_REPO":
      return t("errors.symlinkEscapesRepo", {
        subpath: e.subpath,
        target: e.target,
      });
    case "SYMLINK_CHAIN_TOO_DEEP":
      return t("errors.symlinkChainTooDeep", { subpath: e.subpath });
    case "NOT_REFRESHABLE":
      return t("errors.notRefreshable", { name: e.name });
    case "LOCAL_SOURCE_INSIDE_TOOL_DIR":
      // The wire carries the Tool's registry key; its label is the same
      // rule the cards use.
      return withDetail(
        t("errors.localSourceInsideToolDir", { tool: toolLabel(t, e.tool) }),
        e.path,
      );
    case "SETTING_CORRUPT":
      // The copy names the repair (re-save under Configure Tools); the
      // storage key and parser message are diagnostics.
      return withDetail(t("errors.settingCorrupt"), `${e.key}: ${e.detail}`);
    case "CREDENTIAL_STORE_UNAVAILABLE":
      // The copy names the repair (unlock / allow access); the store's own
      // diagnostic is a detail line. Never a plaintext fallback.
      return withDetail(t("errors.credentialStoreUnavailable"), e.detail);
    case "IDENTITY_UNKNOWN":
      // A copy Import was asked to remove could not be compared with the
      // skill, so it was left in place; the folder is the detail line (the
      // read diagnostic stays in `detail` for the log).
      return withDetail(t("errors.identityUnknown"), e.path);
    case "LIBRARY_DESTINATION_REFUSED":
      // Move Library folder refused the folder before writing anything; the
      // copy says why and names what it overlaps, when there is one.
      return t(LIBRARY_DESTINATION_KEYS[e.reason], { path: e.path, conflict: e.conflict ?? "" });
    case "LIBRARY_COPY_FAILED":
      // Nothing was switched: the Library is as it was. The I/O chain is
      // the detail line.
      return withDetail(t("errors.libraryCopyFailed", { name: e.name }), e.detail);
    case "EDIT_CONFLICT":
      // Stored as a skill's health: upstream changed its own invocation
      // setting after the operator overrode it; the override was kept.
      return t("errors.editConflict", {
        upstream: t(INVOCATION_LABEL_KEY[e.upstreamMode]),
        override: t(INVOCATION_LABEL_KEY[e.overrideMode]),
      });
    case "OTHER":
      return e.message;
  }
}
