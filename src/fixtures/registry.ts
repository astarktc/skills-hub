// Snapshot of the Tool registry (`TOOL_ADAPTERS`, src-tauri/src/core/tool_adapters/mod.rs)
// for the dev-only fixture backend. The real catalog is backend-owned; this copy
// only has to be plausible, so drift is harmless. Regenerate it from mod.rs when
// adapters change and the fixture app should show the new Tool.

import type { DuplicateBehaviour } from "../bindings";

export type FixtureTool = {
  key: string;
  /** Global-scope label (`display_name`). */
  label: string;
  /**
   * The global skills dir its own rows are in, relative to home: the registry's
   * (`skills_dir`), or the one it had until a correction (`correctedDir`).
   */
  globalDir: string;
  /**
   * The registry's global skills dir now, for a harness corrected into a shared
   * folder (Codex: `~/.agents/skills`). Its older rows stay in `globalDir` and
   * keep its key (Rust `placement::former_folder`).
   */
  correctedDir?: string;
  /** Project skills dir, relative to the project root; `null` for a harness with none (no project scope). */
  projectDir: string | null;
  /** Absorbed into the AGENTS-standard virtual group at project scope. */
  grouped: boolean;
  /** The registry's `supports_symlink`; omitted = `true` (every row but Deep Agents Code). */
  supportsSymlink?: false;
};

/**
 * A reader-only harness (`READER_ONLY_HARNESSES` in the registry): detected
 * and listed under the `.agents/skills` entry, never a target. `detected`
 * is where a scenario starts from (`FixtureState.detectedReaders`); `duplicates` snapshots its cross-read pairs
 * as Rust resolves them with every harness installed (its deploy dir being
 * the `.agents/skills` entry's), like `DUPLICATE_READS`.
 */
export type FixtureReader = {
  key: string;
  label: string;
  detected: boolean;
  duplicates?: { keys: readonly string[]; behaviour: DuplicateBehaviour };
};

export const READER_REGISTRY: readonly FixtureReader[] = [
  // round 20 ticket 05 rows
  {
    key: "warp",
    label: "Warp",
    detected: false,
    duplicates: {
      keys: ["cursor", "claude_code", "codex", "gemini_cli", "github_copilot", "droid"],
      behaviour: "shows_all",
    },
  },
  { key: "zed", label: "Zed", detected: true },
  { key: "dexto", label: "Dexto", detected: false },
  {
    key: "fx",
    label: "fx",
    detected: true,
    duplicates: { keys: ["claude_code", "codex", "opencode"], behaviour: "loads_none" },
  },
  { key: "sarvam_code", label: "Sarvam Code", detected: false },
  { key: "vt_code", label: "VT Code", detected: false },
  { key: "dimcode", label: "DimCode", detected: false },
  { key: "crow_cli", label: "crow-cli", detected: false },
  { key: "corust_agent", label: "Corust Agent", detected: false },
];

/**
 * Retired keys and the harness each became (Rust `tool_adapters::current_key`):
 * no catalog lists one, and a row still stored under it is that harness's until
 * the redeploy rewrites it.
 */
export const RETIRED_KEYS: Readonly<Record<string, string>> = { clawdbot: "openclaw", moltbot: "openclaw" };

/** Registry key of the one virtual group entry (project scope). */
export const VIRTUAL_GROUP_KEY = "agents_skills";

export const TOOL_REGISTRY: readonly FixtureTool[] = [
  { key: "agents_skills", label: ".agents/skills", globalDir: ".agents/skills", projectDir: ".agents/skills", grouped: false },
  { key: "cursor", label: "Cursor", globalDir: ".cursor/skills", projectDir: ".agents/skills", grouped: true },
  { key: "claude_code", label: "Claude Code", globalDir: ".claude/skills", projectDir: ".claude/skills", grouped: false },
  { key: "codex", label: "Codex", globalDir: ".codex/skills", correctedDir: ".agents/skills", projectDir: ".agents/skills", grouped: true },
  { key: "opencode", label: "OpenCode", globalDir: ".config/opencode/skills", projectDir: ".agents/skills", grouped: true },
  { key: "antigravity", label: "Antigravity", globalDir: ".gemini/config/skills", projectDir: ".agents/skills", grouped: true },
  { key: "amp", label: "Amp", globalDir: ".config/agents/skills", projectDir: ".agents/skills", grouped: true },
  { key: "kimi_cli", label: "Kimi Code CLI", globalDir: ".config/agents/skills", projectDir: ".agents/skills", grouped: true },
  { key: "augment", label: "Augment", globalDir: ".augment/skills", projectDir: ".augment/skills", grouped: false },
  { key: "openclaw", label: "OpenClaw", globalDir: ".openclaw/skills", projectDir: "skills", grouped: false },
  { key: "copaw", label: "QwenPaw", globalDir: ".copaw/skill_pool", projectDir: ".copaw/skill_pool", grouped: false },
  { key: "cline", label: "Cline", globalDir: ".cline/skills", projectDir: ".agents/skills", grouped: true },
  { key: "codebuddy", label: "CodeBuddy", globalDir: ".codebuddy/skills", projectDir: ".codebuddy/skills", grouped: false },
  { key: "command_code", label: "Command Code", globalDir: ".commandcode/skills", projectDir: ".commandcode/skills", grouped: false },
  { key: "continue", label: "Continue", globalDir: ".continue/skills", projectDir: ".continue/skills", grouped: false },
  { key: "crush", label: "Crush", globalDir: ".config/crush/skills", projectDir: ".crush/skills", grouped: false },
  { key: "junie", label: "Junie", globalDir: ".junie/skills", projectDir: ".junie/skills", grouped: false },
  { key: "iflow_cli", label: "iFlow CLI", globalDir: ".iflow/skills", projectDir: ".iflow/skills", grouped: false },
  { key: "kiro_cli", label: "Kiro CLI", globalDir: ".kiro/skills", projectDir: ".kiro/skills", grouped: false },
  { key: "kode", label: "Kode", globalDir: ".kode/skills", projectDir: ".kode/skills", grouped: false },
  { key: "mcpjam", label: "MCPJam", globalDir: ".mcpjam/skills", projectDir: ".mcpjam/skills", grouped: false },
  { key: "mistral_vibe", label: "Mistral Vibe", globalDir: ".vibe/skills", projectDir: ".vibe/skills", grouped: false },
  { key: "mux", label: "Xum", globalDir: ".xum/skills", projectDir: ".xum/skills", grouped: false },
  { key: "openclaude", label: "OpenClaude IDE", globalDir: ".openclaude/skills", projectDir: ".openclaude/skills", grouped: false },
  { key: "openhands", label: "OpenHands", globalDir: ".openhands/skills", correctedDir: ".agents/skills", projectDir: ".agents/skills", grouped: true },
  { key: "pi", label: "Pi", globalDir: ".pi/agent/skills", projectDir: ".pi/skills", grouped: false },
  { key: "qoder", label: "Qoder", globalDir: ".qoder/skills", projectDir: ".qoder/skills", grouped: false },
  { key: "qoderwork", label: "QoderWork", globalDir: ".qoderwork/skills", projectDir: ".qoderwork/skills", grouped: false },
  { key: "qwen_code", label: "Qwen Code", globalDir: ".qwen/skills", projectDir: ".qwen/skills", grouped: false },
  { key: "trae", label: "Trae", globalDir: ".trae/skills", projectDir: ".trae/skills", grouped: false },
  { key: "trae_cn", label: "Trae CN", globalDir: ".trae-cn/skills", projectDir: ".trae/skills", grouped: false },
  { key: "zencoder", label: "Zencoder / Zenflow", globalDir: ".zencoder/skills", correctedDir: ".agents/skills", projectDir: ".agents/skills", grouped: true },
  { key: "neovate", label: "Neovate", globalDir: ".neovate/skills", projectDir: ".neovate/skills", grouped: false },
  { key: "pochi", label: "Pochi", globalDir: ".pochi/skills", projectDir: ".pochi/skills", grouped: false },
  { key: "adal", label: "AdaL", globalDir: ".adal/skills", projectDir: ".adal/skills", grouped: false },
  { key: "kilo_code", label: "Kilo Code", globalDir: ".kilo/skills", projectDir: ".kilo/skills", grouped: false },
  { key: "roo_code", label: "Roo Code", globalDir: ".roo/skills", projectDir: ".roo/skills", grouped: false },
  { key: "goose", label: "Goose", globalDir: ".config/goose/skills", correctedDir: ".agents/skills", projectDir: ".agents/skills", grouped: true },
  { key: "gemini_cli", label: "Gemini CLI", globalDir: ".gemini/skills", projectDir: ".agents/skills", grouped: true },
  { key: "github_copilot", label: "GitHub Copilot", globalDir: ".copilot/skills", projectDir: ".agents/skills", grouped: true },
  { key: "droid", label: "Droid", globalDir: ".factory/skills", projectDir: ".factory/skills", grouped: false },
  { key: "windsurf", label: "Devin (Windsurf)", globalDir: ".config/devin/skills", projectDir: ".devin/skills", grouped: false },
  { key: "hermes-agent", label: "Hermes Agent", globalDir: ".hermes/skills", projectDir: ".hermes/skills", grouped: false },
  // round 20 ticket 05 rows
  { key: "deepseek_harness", label: "DeepSeek Harness", globalDir: ".dsh/skills", projectDir: ".dsh/skills", grouped: false },
  { key: "zcode", label: "ZCode", globalDir: ".zcode/skills", projectDir: ".zcode/skills", grouped: false },
  { key: "codewhale", label: "Codewhale", globalDir: ".codewhale/skills", projectDir: ".codewhale/skills", grouped: false },
  { key: "workbuddy", label: "WorkBuddy", globalDir: ".workbuddy/skills", projectDir: null, grouped: false },
  // round 20 ticket 07 rows
  { key: "letta_code", label: "Letta Code", globalDir: ".letta/skills", projectDir: ".agents/skills", grouped: true },
  { key: "muse_code", label: "Muse Code", globalDir: ".config/muse/skills", projectDir: ".agents/skills", grouped: true },
  { key: "poolside", label: "Poolside", globalDir: ".config/poolside/skills", projectDir: ".agents/skills", grouped: true },
  { key: "dirac", label: "Dirac", globalDir: ".dirac/skills", projectDir: ".agents/skills", grouped: true },
  { key: "code_studio", label: "Code Studio", globalDir: ".codestudio/skills", projectDir: ".codestudio/skills", grouped: false },
  { key: "codearts_agent", label: "CodeArts Agent", globalDir: ".codeartsdoer/skills", projectDir: ".codeartsdoer/skills", grouped: false },
  { key: "qoder_cn", label: "Qoder CN", globalDir: ".lingma/skills", projectDir: ".lingma/skills", grouped: false },
  { key: "qoder_cn_cli", label: "Qoder CN CLI", globalDir: ".qoder-cn/skills", projectDir: ".qoder/skills", grouped: false },
  { key: "kimchi", label: "Kimchi", globalDir: ".config/kimchi/harness/skills", projectDir: ".kimchi/skills", grouped: false },
  { key: "astrbot", label: "AstrBot", globalDir: ".astrbot/data/skills", projectDir: null, grouped: false },
  { key: "oh_my_pi", label: "oh-my-pi", globalDir: ".omp/agent/skills", projectDir: ".omp/skills", grouped: false },
  { key: "stakpak", label: "Stakpak", globalDir: ".stakpak/skills", projectDir: ".stakpak/skills", grouped: false },
  // round 20 ticket 06 rows (Reasonix's Windows `%APPDATA%` override is not modelled)
  { key: "grok_build", label: "Grok Build", globalDir: ".grok/skills", projectDir: ".grok/skills", grouped: false },
  { key: "deep_agents_code", label: "Deep Agents Code", globalDir: ".deepagents/agent/skills", projectDir: ".deepagents/skills", grouped: false, supportsSymlink: false },
  { key: "reasonix", label: "Reasonix", globalDir: ".reasonix/skills", projectDir: ".reasonix/skills", grouped: false },
  { key: "cortex_code", label: "Cortex Code", globalDir: ".snowflake/cortex/skills", projectDir: ".cortex/skills", grouped: false },
  { key: "rovo_dev", label: "Rovo Dev", globalDir: ".rovodev/skills", projectDir: ".rovodev/skills", grouped: false },
  { key: "ibm_bob", label: "IBM Bob", globalDir: ".bob/skills", projectDir: ".bob/skills", grouped: false },
  { key: "forgecode", label: "ForgeCode", globalDir: ".forge/skills", projectDir: ".forge/skills", grouped: false },
  { key: "firebender", label: "Firebender", globalDir: ".firebender/skills", projectDir: ".firebender/skills", grouped: false },
  { key: "minimax_code", label: "MiniMax Code", globalDir: ".minimax/skills", projectDir: ".minimax/skills", grouped: false },
  { key: "posit_assistant", label: "Posit Assistant", globalDir: ".posit/assistant/skills", projectDir: ".posit/assistant/skills", grouped: false },
  { key: "aider_desk", label: "AiderDesk", globalDir: ".aider-desk/skills", projectDir: ".aider-desk/skills", grouped: false },
  { key: "autohand_code", label: "Autohand Code CLI", globalDir: ".autohand/skills", projectDir: ".autohand/skills", grouped: false },
];

/**
 * Snapshot of the registry's cross-read facts as Rust resolves them with
 * every harness installed (`catalog::duplicate_reads`, round 20 ticket 02):
 * reader key → the entries whose deploy dir it reads by default, beside its
 * own, and its duplicate behaviour. The fixture backend keeps the installed
 * ones, as Rust does. Drift is harmless; regenerate from the Rust catalog.
 */
export const DUPLICATE_READS: Readonly<Record<string, { keys: readonly string[]; behaviour: DuplicateBehaviour }>> = {
  cursor: { keys: ["agents_skills", "claude_code", "codex"], behaviour: "shows_all" },
  codex: { keys: ["agents_skills"], behaviour: "shows_all" },
  opencode: { keys: ["agents_skills", "claude_code"], behaviour: "shows_all" },
  amp: { keys: ["agents_skills", "claude_code"], behaviour: "shadows" },
  kimi_cli: { keys: ["agents_skills"], behaviour: "unknown" },
  augment: { keys: ["agents_skills", "claude_code"], behaviour: "shadows" },
  cline: { keys: ["agents_skills"], behaviour: "unknown" },
  command_code: { keys: ["agents_skills"], behaviour: "shadows" },
  crush: { keys: ["agents_skills", "claude_code", "amp", "kimi_cli"], behaviour: "unknown" },
  junie: { keys: ["agents_skills"], behaviour: "unknown" },
  mcpjam: { keys: ["agents_skills", "claude_code"], behaviour: "unknown" },
  mistral_vibe: { keys: ["agents_skills"], behaviour: "unknown" },
  mux: { keys: ["agents_skills"], behaviour: "shadows" },
  openhands: { keys: ["agents_skills"], behaviour: "shadows" },
  pi: { keys: ["agents_skills"], behaviour: "shadows" },
  qwen_code: { keys: ["agents_skills"], behaviour: "shadows" },
  zencoder: { keys: ["agents_skills"], behaviour: "unknown" },
  neovate: { keys: ["claude_code"], behaviour: "shadows" },
  pochi: { keys: ["agents_skills"], behaviour: "shadows" },
  kilo_code: { keys: ["agents_skills"], behaviour: "unknown" },
  roo_code: { keys: ["agents_skills"], behaviour: "shadows" },
  goose: { keys: ["agents_skills", "claude_code"], behaviour: "unknown" },
  gemini_cli: { keys: ["agents_skills"], behaviour: "shadows" },
  github_copilot: { keys: ["agents_skills"], behaviour: "unknown" },
  droid: { keys: ["agents_skills"], behaviour: "shadows" },
  windsurf: { keys: ["agents_skills", "github_copilot"], behaviour: "unknown" },
  // round 20 ticket 05 rows
  deepseek_harness: { keys: ["agents_skills"], behaviour: "shadows" },
  zcode: { keys: ["agents_skills"], behaviour: "shadows" },
  codewhale: { keys: ["agents_skills", "claude_code"], behaviour: "shadows" },
  // round 20 ticket 07 rows
  muse_code: { keys: ["agents_skills", "claude_code", "codex"], behaviour: "unknown" },
  poolside: { keys: ["agents_skills"], behaviour: "unknown" },
  dirac: { keys: ["agents_skills", "claude_code"], behaviour: "shadows" },
  code_studio: { keys: ["agents_skills", "claude_code", "github_copilot"], behaviour: "unknown" },
  kimchi: { keys: ["pi"], behaviour: "shadows" },
  oh_my_pi: { keys: ["agents_skills", "claude_code", "codex", "opencode"], behaviour: "shadows" },
  // round 20 ticket 06 rows
  grok_build: { keys: ["agents_skills", "cursor", "claude_code"], behaviour: "shadows" },
  deep_agents_code: { keys: ["agents_skills", "claude_code"], behaviour: "shadows" },
  reasonix: { keys: ["agents_skills", "claude_code"], behaviour: "unknown" },
  cortex_code: { keys: ["claude_code"], behaviour: "flags_conflict" },
  rovo_dev: { keys: ["agents_skills"], behaviour: "unknown" },
  forgecode: { keys: ["agents_skills"], behaviour: "shadows" },
  firebender: { keys: ["agents_skills", "cursor", "claude_code", "codex"], behaviour: "shows_all" },
  minimax_code: { keys: ["agents_skills", "claude_code", "codex"], behaviour: "shadows" },
  posit_assistant: { keys: ["agents_skills"], behaviour: "shadows" },
  autohand_code: { keys: ["agents_skills", "claude_code", "codex"], behaviour: "shadows" },
};

/**
 * The harnesses whose own copy of a skill is known to win over the one in a shared
 * folder (Rust `Precedence::Own`), of those `DUPLICATE_READS` names.
 */
export const OWN_COPY_WINS: ReadonlySet<string> = new Set([
  "amp",
  "augment",
  "command_code",
  "mux",
  "qwen_code",
  "neovate",
  "pochi",
  "roo_code",
  "deepseek_harness",
  "zcode",
  "codewhale",
  "oh_my_pi",
  "grok_build",
  "posit_assistant",
  "autohand_code",
]);
