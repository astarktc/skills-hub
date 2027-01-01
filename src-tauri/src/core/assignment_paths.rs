//! Schema V13's backfill: where 1.3.6 and earlier wrote each project
//! assignment's Deployment (round 20 ticket 11).
//!
//! Until V13 an assignment row recorded no path: every reader joined its
//! project's root, the harness's **current** project skills dir and the stored
//! name. A corrected project dir would then have repointed every existing row at
//! a place nothing was deployed to, and orphaned the artifact at the old one.
//! V13 records the path on the row. What it records for an existing row is what
//! the code resolved up to 1.3.6, so the dirs are **frozen here**: the table is
//! history, never updated with the registry (a database may skip releases and
//! meet a registry corrected twice since).
//!
//! The table answers one more question, the removal fence's: which project
//! folders the app has written to for a harness ([`dir_in_1_3_6`], read by
//! `placement::managed_project_dirs`). It decides no Deployment's place: the
//! row's recorded path does.

use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::{params, Connection};

use super::placement::is_folder_name;
use super::tool_adapters::join_relative;

/// Every harness's project skills dir as the registry had it in 1.3.6.
const PROJECT_DIRS_1_3_6: &[(&str, &str)] = &[
    ("agents_skills", ".agents/skills"),
    ("cursor", ".agents/skills"),
    ("claude_code", ".claude/skills"),
    ("codex", ".agents/skills"),
    ("opencode", ".agents/skills"),
    ("antigravity", ".agents/skills"),
    ("amp", ".agents/skills"),
    ("kimi_cli", ".agents/skills"),
    ("augment", ".augment/skills"),
    ("openclaw", "skills"),
    ("copaw", ".copaw/skill_pool"),
    ("cline", ".agents/skills"),
    ("codebuddy", ".codebuddy/skills"),
    ("command_code", ".commandcode/skills"),
    ("continue", ".continue/skills"),
    ("crush", ".crush/skills"),
    ("junie", ".junie/skills"),
    ("iflow_cli", ".iflow/skills"),
    ("kiro_cli", ".kiro/skills"),
    ("kode", ".kode/skills"),
    ("mcpjam", ".mcpjam/skills"),
    ("mistral_vibe", ".vibe/skills"),
    ("mux", ".mux/skills"),
    ("openclaude", ".openclaude/skills"),
    ("openhands", ".openhands/skills"),
    ("pi", ".pi/skills"),
    ("qoder", ".qoder/skills"),
    ("qoderwork", ".qoderwork/skills"),
    ("qwen_code", ".qwen/skills"),
    ("trae", ".trae/skills"),
    ("trae_cn", ".trae/skills"),
    ("zencoder", ".zencoder/skills"),
    ("neovate", ".neovate/skills"),
    ("pochi", ".pochi/skills"),
    ("adal", ".adal/skills"),
    ("kilo_code", ".kilocode/skills"),
    ("roo_code", ".roo/skills"),
    ("goose", ".goose/skills"),
    ("gemini_cli", ".agents/skills"),
    ("github_copilot", ".agents/skills"),
    ("clawdbot", ".clawdbot/skills"),
    ("droid", ".factory/skills"),
    ("windsurf", ".windsurf/skills"),
    ("moltbot", ".moltbot/skills"),
    ("hermes-agent", ".hermes/skills"),
    ("deepseek_harness", ".dsh/skills"),
    ("zcode", ".zcode/skills"),
    ("codewhale", ".codewhale/skills"),
    ("letta_code", ".agents/skills"),
    ("muse_code", ".agents/skills"),
    ("poolside", ".agents/skills"),
    ("dirac", ".agents/skills"),
    ("code_studio", ".codestudio/skills"),
    ("codearts_agent", ".codeartsdoer/skills"),
    ("qoder_cn", ".lingma/skills"),
    ("qoder_cn_cli", ".qoder/skills"),
    ("kimchi", ".kimchi/skills"),
    ("oh_my_pi", ".omp/skills"),
    ("stakpak", ".stakpak/skills"),
    ("grok_build", ".grok/skills"),
    ("deep_agents_code", ".deepagents/skills"),
    ("reasonix", ".reasonix/skills"),
    ("cortex_code", ".cortex/skills"),
    ("rovo_dev", ".rovodev/skills"),
    ("ibm_bob", ".bob/skills"),
    ("forgecode", ".forge/skills"),
    ("firebender", ".firebender/skills"),
    ("minimax_code", ".minimax/skills"),
    ("posit_assistant", ".posit/assistant/skills"),
    ("aider_desk", ".aider-desk/skills"),
    ("autohand_code", ".autohand/skills"),
];

/// The project skills dir 1.3.6 deployed `key` into, project-relative; `None`
/// for a key it did not know or a harness with no project dir.
pub(crate) fn dir_in_1_3_6(key: &str) -> Option<&'static str> {
    PROJECT_DIRS_1_3_6
        .iter()
        .find(|(known, _)| *known == key)
        .map(|(_, dir)| *dir)
}

/// Every project skills dir 1.3.6 deployed into.
pub(crate) fn dirs_in_1_3_6() -> impl Iterator<Item = &'static str> {
    PROJECT_DIRS_1_3_6.iter().map(|(_, dir)| *dir)
}

/// Record on every assignment row without a path the place 1.3.6 resolved for
/// it: its project's root, its own harness's project skills dir, and its stored
/// name (the skill's current name only for a pre-V6 row that stored none). A
/// row nothing could locate — an unknown harness, a name that is not one
/// folder name — keeps no path, and stays refused or unlocated as it was.
/// Idempotent: a row that has a path is not touched.
pub(crate) fn backfill_v13(conn: &Connection) -> Result<()> {
    let mut located: Vec<(String, String)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT a.id, p.path, a.tool,
                    CASE a.skill_name WHEN '' THEN COALESCE(s.name, '') ELSE a.skill_name END
             FROM project_skill_assignments a
             JOIN projects p ON p.id = a.project_id
             LEFT JOIN skills s ON s.id = a.skill_id
             WHERE a.target_path IS NULL",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let (id, project): (String, String) = (row.get(0)?, row.get(1)?);
            let (tool, name): (String, String) = (row.get(2)?, row.get(3)?);
            if let Some(place) = place_in_1_3_6(Path::new(&project), &tool, &name) {
                located.push((id, place.to_string_lossy().into_owned()));
            }
        }
    }
    for (id, place) in located {
        conn.execute(
            "UPDATE project_skill_assignments SET target_path = ?1 WHERE id = ?2",
            params![place, id],
        )?;
    }
    Ok(())
}

/// Where 1.3.6 resolved the assignment of `tool` named `name` under `project`,
/// spelled component by component as it spelled it (the platform's separator).
fn place_in_1_3_6(project: &Path, tool: &str, name: &str) -> Option<PathBuf> {
    let dir = join_relative(project, dir_in_1_3_6(tool)?);
    is_folder_name(name).then(|| dir.join(name))
}
