//! Onboarding import: adopting skills that already live in a Tool's skills
//! directory as Managed skills — one backend operation, one report.
//!
//! The operator picks one variant per name-group (`ImportSelection`) and the
//! auto-sync policy (`ImportPolicy`); everything else is decided here:
//!
//! * **Which paths a group owns** is re-read from a fresh
//!   [`build_onboarding_plan`], never taken from the caller: a stale UI must
//!   not be able to name a path that is no longer part of the group (and get
//!   it deleted). The selection carries `(group_name, chosen_path)`, and the
//!   copies the review showed as staying, which can only take paths **out** of
//!   what an import touches.
//! * **Admission** (does the chosen variant look like a skill?) runs outside
//!   the mutation guard — it only reads.
//! * **Apply** runs under [`mutation_guard::serialized`], one hold *per
//!   group* rather than one for the whole batch, so other mutations are not
//!   blocked for the length of the run. Inside the guard only the unlocked
//!   seams are used (`sync_skills_to_tools_unlocked`, `remove_path_any`) —
//!   an entry point never calls another entry point.
//! * **Auto-sync on**: the finalized skill is synced to the requested Tools
//!   *plus* every Tool holding a variant byte-identical to the chosen one
//!   (the chosen variant's own Tool always among them), whether or not the
//!   policy names them — otherwise a deselected Tool would keep its original
//!   as an untracked duplicate (a real dir in one Tool with another Tool's
//!   symlink into it is the common shape). Identity is checked against the
//!   finalized central copy. Internal symlinks are not content: hashing ignores
//!   both their names and targets, and copying neither preserves nor follows
//!   them, so they do not make the chosen original diverge from its own copy.
//!   The sync batch rechecks the same-content
//!   policy before replacing a target; a stale plan never authorizes a
//!   force-overwrite. The Tools the policy did not name are reported
//!   as `forced_tools` so the UI can say why a deselected Tool received a
//!   link. A divergent sibling is neither force-included nor overwritten:
//!   it is left in place and reported once — as the pair's askable
//!   `TARGET_EXISTS` target row when its Tool is a target, else as a kept
//!   original, exactly as on the auto-sync-off path.
//! * **Auto-sync off**: the operator decides per run (`remove_originals`).
//!   When true, every original of the group (the chosen variant's own path
//!   included — it now lives in the central repo) is removed *only* when it
//!   is byte-identical to the finalized central copy; when false, nothing is
//!   touched and each identical original is reported `LeftInPlace`. Either
//!   way a divergent sibling is left in place and reported: sharing a name
//!   never proved it was the same skill.
//! * **An original in a harness's former folder** (the plan's `former_dir`) is
//!   never removed or replaced, under any policy or choice: who else still
//!   reads that folder is not established here. Its harness gets the skill in
//!   the folder it reads now, and the copy is reported where it stays
//!   (`LeftInFormerDir`).
//! * **What the review showed as staying, stays** ([`Kept`]): the plan is read
//!   again at import, and between the two a harness can appear whose current
//!   folder is that former one (Amp, for Kimi Code's old
//!   `~/.config/agents/skills`), which would make the copy an ordinary original.
//!   So each selection names the copies its review showed as staying, and the
//!   import keeps those **and** the fresh plan's own, by path and by physical
//!   identity. The list is the client's on purpose: it can only make an import
//!   do less. A deploy whose destination is such a copy is withheld before
//!   anything is written or asked (`DESTINATION_KEPT`), so that harness is not
//!   deployed to in this import and no answer can reach the copy later.
//! * **The other copies of a conflict** (`remove_divergent`, the operator's
//!   keep/remove choice): when set, every copy whose content is *known* to
//!   differ from the finalized central copy is removed first (within the
//!   Tool dirs only, once per physical path, reported per Tool as `Removed`
//!   / `Failed`), so a Tool the sync reaches then gets the link; a copy
//!   whose comparison is unknown is retained and reported `Failed`
//!   (`IDENTITY_UNKNOWN`), and the chosen source is never a candidate. When
//!   unset they stay, as above.
//! * **Managed-name groups** (the plan's `name_is_managed`): never finalized
//!   — the name is taken. Without the operator's `replace` the group is
//!   `Skipped` with a typed reason and nothing is touched. With it, the
//!   Managed skill is synced to every Tool of the group through the global
//!   sync batch's same-content policy: an identical copy is replaced, a
//!   divergent one answers the pair's `TARGET_EXISTS` row — the askable row
//!   the frontend's one overwrite ask retries with an Overwrite override. A
//!   plan is never an authorization to force-overwrite.
//!
//! Continue-and-report: a group that fails admission or finalize is a
//! per-group `Failed` outcome and the rest of the batch proceeds; per-target
//! and per-original outcomes are report data. Only reading the store (the
//! plan) can fail the operation.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::content_identity::{self, Comparison, Source};
use super::errors::{CommandError, SignalError};
use super::global_sync::{
    sync_skills_to_tools_sparing_unlocked, BatchPolicy, BatchSkill, BatchTargetOutcome,
    BatchTargetStatus,
};
use super::installer::{install_imported_skill, InstallerPaths};
use super::mutation_guard;
use super::onboarding::{
    build_onboarding_plan, OnboardingGroup, OnboardingScanScope, OnboardingVariant,
};
use super::placement::{row_folder, ScopeKind};
use super::removal_fence::{Claim, EntryId, Fence, ProtectedLibrary};
use super::skill_discovery::require_skill_md;
use super::skill_store::SkillStore;
use super::sync_engine::remove_path_any;
use super::tool_adapters::{deletable_skills_dirs_in, ensure_path_within_tool_dirs};

/// One name-group the operator chose to import, as the frontend states it.
#[derive(Clone, Debug)]
pub struct ImportSelection {
    pub group_name: String,
    /// The variant whose bytes become the Managed skill. Validated against
    /// the freshly built plan — an unknown path fails the group.
    pub chosen_path: PathBuf,
    /// Operator-supplied name; the group name is used when absent.
    pub name: Option<String>,
    /// For a managed-name group: replace the Tools' copies with the Managed
    /// skill. `false` is "no decision" — the group is skipped. Ignored for a
    /// group whose name is not managed.
    pub replace: bool,
    /// The operator's keep/remove choice for the group's other copies:
    /// remove every copy whose content differs from the chosen one (it is
    /// not the skill the operator kept). `false` leaves them in place, as
    /// before. Ignored for a managed-name group.
    pub remove_divergent: bool,
    /// The copies of the group the review showed as staying where they are
    /// (every variant its plan marked `former_dir`): none is removed or
    /// replaced, whatever the fresh plan calls it now ([`Kept`]).
    pub staying: Vec<StayingCopy>,
}

/// One copy the review showed as staying, as the frontend states it.
#[derive(Clone, Debug)]
pub struct StayingCopy {
    /// The harness it was listed under, named on the report's line.
    pub tool: String,
    pub path: PathBuf,
}

/// The entries an import leaves exactly as they are: every copy any of its
/// selections showed as staying, and every copy the fresh plan finds in a
/// harness's former folder (of any group: a renamed import can be deployed over
/// another group's). Each is known by its path and by its physical identity, read
/// once under the guard.
struct Kept(Vec<(PathBuf, std::io::Result<Option<EntryId>>)>);

impl Kept {
    fn read(groups: &[OnboardingGroup], selections: &[ImportSelection]) -> Self {
        let mut paths: Vec<&Path> = Vec::new();
        let reviewed = selections
            .iter()
            .flat_map(|selection| &selection.staying)
            .map(|copy| copy.path.as_path());
        let former = groups
            .iter()
            .flat_map(|group| &group.variants)
            .filter(|variant| variant.former_dir)
            .map(|variant| variant.path.as_path());
        for path in reviewed.chain(former) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        Self(
            paths
                .into_iter()
                .map(|path| (path.to_path_buf(), EntryId::of(path)))
                .collect(),
        )
    }

    /// Whether `path` is one of them: the same spelling, or the same entry under
    /// another (`Some(true)`). An entry that could not be read, on either side,
    /// cannot be told apart, so it is one (`Some(false)`). One that is gone
    /// keeps nothing.
    fn holds(&self, path: &Path) -> Option<bool> {
        let id = EntryId::of(path);
        let mut unread = false;
        for (kept, kept_id) in &self.0 {
            match (kept_id, &id) {
                (Ok(None), _) => {}
                (_, _) if kept == path => return Some(true),
                (Ok(kept_id), Ok(id)) if kept_id == id => return Some(true),
                (Ok(_), Ok(_)) => {}
                _ => unread = true,
            }
        }
        unread.then_some(false)
    }

    /// The copies of one group that stay, as the report says them: what its
    /// review showed, then whatever else of the group is kept. Each entry once,
    /// and none that is gone.
    fn left(&self, selection: &ImportSelection, group: &OnboardingGroup) -> Vec<OriginalOutcome> {
        let reviewed = selection
            .staying
            .iter()
            .map(|copy| (copy.path.as_path(), copy.tool.as_str()));
        let fresh = group
            .variants
            .iter()
            .filter(|variant| self.holds(&variant.path).is_some())
            .map(|variant| (variant.path.as_path(), variant.tool.as_str()));
        let mut seen: Vec<EntryId> = Vec::new();
        let mut left: Vec<OriginalOutcome> = Vec::new();
        for (path, tool) in reviewed.chain(fresh) {
            if left.iter().any(|copy| copy.path == path) {
                continue;
            }
            // As it was read before anything was written: one gone by then is
            // no copy left, whatever was deployed to its place since.
            let recorded = self.0.iter().find(|(kept, _)| kept == path);
            let id = match recorded {
                Some((_, Ok(None))) => continue,
                Some((_, id)) => id.as_ref().ok().copied().flatten(),
                None => EntryId::of(path).ok().flatten(),
            };
            if id.is_some_and(|id| seen.contains(&id)) {
                continue;
            }
            seen.extend(id);
            left.push(OriginalOutcome {
                path: path.to_path_buf(),
                tool: tool.to_string(),
                status: OriginalStatus::LeftInFormerDir,
            });
        }
        left
    }
}

/// The batch's policy: what happens to the originals.
#[derive(Clone, Debug)]
pub struct ImportPolicy {
    /// On: sync the imported skill to `tools`. Off: settle the originals
    /// per `remove_originals`.
    pub auto_sync: bool,
    /// Auto-sync off: remove the byte-identical originals (`true`) or leave
    /// them and report them `LeftInPlace` (`false`). Ignored when auto-sync
    /// is on — the sync batch takes the identical originals over.
    pub remove_originals: bool,
    /// Tools to sync to when `auto_sync` is on; `None` means every installed
    /// Tool. Ignored when `auto_sync` is off.
    pub tools: Option<Vec<String>>,
    /// The scope the presented plan was built with: the import re-derives
    /// the plan under the same scope, so the originals it takes over or
    /// removes are exactly the ones the operator reviewed.
    pub scan_scope: OnboardingScanScope,
}

/// Which half of a group's import a progress tick is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPhase {
    /// Resolving the group and validating the chosen variant (unlocked).
    Admitting,
    /// Finalize plus sync or original removal (under the mutation guard).
    Applying,
}

/// Progress tick emitted before each phase of each group.
pub struct ImportProgress<'a> {
    /// 1-based index over selections.
    pub index: usize,
    pub total: usize,
    pub group_name: &'a str,
    pub phase: ImportPhase,
}

/// What happened to one original directory.
#[derive(Clone, Debug, serde::Serialize, specta::Type)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum OriginalStatus {
    /// Removed: byte-identical to the central copy (or already gone) under
    /// auto-sync off with `remove_originals`, or a copy that differs from it
    /// when the operator chose to remove the group's other copies
    /// (`remove_divergent`).
    Removed,
    /// Byte-identical to the central copy and left where it was because the
    /// operator chose not to remove originals (auto-sync off).
    LeftInPlace,
    /// Content differs from the central copy, so it was left in place
    /// (either policy).
    KeptDivergent,
    /// It is in a folder its harness used before a correction
    /// (`OnboardingVariant::former_dir`), in the plan the operator reviewed or
    /// in the import's own: left there whatever it holds and whatever was
    /// chosen ([`Kept`]).
    LeftInFormerDir,
    /// The path was refused or could not be removed, or (`IDENTITY_UNKNOWN`)
    /// its content could not be compared so it was retained. Report data.
    Failed { error: CommandError },
}

#[derive(Debug, serde::Serialize, specta::Type)]
pub struct OriginalOutcome {
    pub path: PathBuf,
    pub tool: String,
    pub status: OriginalStatus,
}

#[derive(Debug, serde::Serialize, specta::Type)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ImportGroupStatus {
    Imported {
        skill_id: String,
        skill_name: String,
        /// The new Managed skill's central copy: the source a retry of one
        /// of its `TARGET_EXISTS` rows syncs from.
        central_path: PathBuf,
        /// Sync targets (auto-sync on); empty when auto-sync is off.
        targets: Vec<BatchTargetOutcome>,
        /// The Tools synced beyond the policy's Tools because they held a
        /// variant byte-identical to the chosen one (auto-sync on), in the
        /// order they were appended to the target set; empty when the
        /// policy already named every one of them or auto-sync is off.
        forced_tools: Vec<String>,
        /// Originals settled, per Tool: every variant still present when
        /// auto-sync is off (removed, left in place or kept divergent); when
        /// auto-sync is on, the divergent siblings (kept in place) and every
        /// copy in a harness's former folder (left there) — the other
        /// identical ones are the `targets`.
        originals: Vec<OriginalOutcome>,
    },
    /// A managed-name group the operator chose to replace: the Managed
    /// skill was synced to every Tool holding a copy. A divergent copy is a
    /// `TARGET_EXISTS` target row — askable, never force-overwritten here.
    Replaced {
        skill_id: String,
        skill_name: String,
        /// The Managed skill's central copy: the source a retry of one of its
        /// `TARGET_EXISTS` rows syncs from.
        central_path: PathBuf,
        targets: Vec<BatchTargetOutcome>,
        /// The group's copies in a harness's former folder, where no deploy
        /// lands: each left there (`left_in_former_dir`), and only those.
        originals: Vec<OriginalOutcome>,
    },
    /// Not imported by design; nothing of this group was touched.
    Skipped { reason: ImportSkipReason },
    /// Admission or finalize failed; nothing of this group was touched.
    Failed { error: CommandError },
}

/// Why a selected group was not imported, when that is not a failure.
#[derive(Debug, serde::Serialize, specta::Type)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ImportSkipReason {
    /// A Managed skill already holds the group's name and the selection
    /// carried no `replace` decision.
    NameManaged { skill_id: String },
}

#[derive(Debug, serde::Serialize, specta::Type)]
pub struct ImportGroupOutcome {
    pub group_name: String,
    pub status: ImportGroupStatus,
}

#[derive(Debug, Default, serde::Serialize, specta::Type)]
pub struct ImportReport {
    pub groups: Vec<ImportGroupOutcome>,
}

/// Import the operator's onboarding selections.
///
/// Mutation entry point: each group's apply step is serialised against every
/// other Sync-target mutation; admission is deliberately outside the guard.
pub fn import_onboarding_selection(
    paths: &InstallerPaths,
    store: &SkillStore,
    selections: &[ImportSelection],
    policy: &ImportPolicy,
    now: i64,
    mut on_progress: impl FnMut(ImportProgress),
) -> Result<ImportReport> {
    // The authority on which paths a group owns. Reading it is the only
    // failure that fails the whole operation.
    let plan = build_onboarding_plan(&paths.roots, &paths.central_dir, store, &policy.scan_scope)?;

    let total = selections.len();
    let mut report = ImportReport::default();
    for (index, selection) in selections.iter().enumerate() {
        on_progress(ImportProgress {
            index: index + 1,
            total,
            group_name: &selection.group_name,
            phase: ImportPhase::Admitting,
        });

        let applying = ImportProgress {
            index: index + 1,
            total,
            group_name: &selection.group_name,
            phase: ImportPhase::Applying,
        };
        let status = match admit(&plan.groups, selection) {
            Ok(Admission::Import(group)) => {
                on_progress(applying);
                mutation_guard::serialized(|| {
                    let kept = Kept::read(&plan.groups, selections);
                    apply_one_unlocked(paths, store, selection, group, &kept, policy, now)
                })
            }
            Ok(Admission::Replace { group, skill_id }) => {
                on_progress(applying);
                mutation_guard::serialized(|| {
                    let kept = Kept::read(&plan.groups, selections);
                    replace_with_managed_unlocked(
                        paths, store, selection, group, &kept, skill_id, now,
                    )
                })
            }
            // Decided at admission: nothing to apply, no applying tick.
            Ok(Admission::Skip(reason)) => ImportGroupStatus::Skipped { reason },
            Err(error) => ImportGroupStatus::Failed {
                error: CommandError::from_anyhow(error),
            },
        };

        report.groups.push(ImportGroupOutcome {
            group_name: selection.group_name.clone(),
            status,
        });
    }
    Ok(report)
}

/// What admission decided for one selection.
enum Admission<'a> {
    /// Finalize the chosen variant as a new Managed skill.
    Import(&'a OnboardingGroup),
    /// The name is managed and the operator chose Replace: sync the Managed
    /// skill over the group's copies.
    Replace {
        group: &'a OnboardingGroup,
        skill_id: &'a str,
    },
    /// Nothing to apply.
    Skip(ImportSkipReason),
}

/// Resolve the selection against the freshly built plan and check the chosen
/// variant is admissible. Reads only.
fn admit<'a>(
    groups: &'a [OnboardingGroup],
    selection: &ImportSelection,
) -> Result<Admission<'a>, anyhow::Error> {
    let group = groups
        .iter()
        .find(|group| group.name == selection.group_name)
        .ok_or_else(|| {
            anyhow::anyhow!(SignalError::NotFound {
                kind: "onboarding_group".to_string(),
                id: selection.group_name.clone(),
            })
        })?;
    if !group
        .variants
        .iter()
        .any(|variant| variant.path == selection.chosen_path)
    {
        anyhow::bail!(SignalError::NotFound {
            kind: "onboarding_variant".to_string(),
            id: selection.chosen_path.to_string_lossy().into_owned(),
        });
    }
    // Skill discovery owns the admission rule: no `SKILL.md`, no skill.
    require_skill_md(&selection.chosen_path)?;
    // A managed name is decided here, never by finalize's collision. An
    // operator-supplied different name is an ordinary import (finalize still
    // refuses a name that is taken).
    let keeps_group_name = selection
        .name
        .as_deref()
        .is_none_or(|name| name == group.name);
    match group.managed_skill_id.as_deref() {
        Some(skill_id) if keeps_group_name && selection.replace => {
            Ok(Admission::Replace { group, skill_id })
        }
        Some(skill_id) if keeps_group_name => Ok(Admission::Skip(ImportSkipReason::NameManaged {
            skill_id: skill_id.to_string(),
        })),
        _ => Ok(Admission::Import(group)),
    }
}

/// Replace every copy in a managed-name group with the Managed skill: one
/// global sync batch over the group's Tools, same-content policy, no
/// override. An identical copy is replaced in place; a divergent one is the
/// pair's `TARGET_EXISTS` row (the frontend's overwrite ask retries it with
/// an Overwrite override through `sync_skills_to_tools`). A copy that stays
/// (`kept`) is neither, and the harness it would be replaced for is skipped. The
/// caller holds the mutation guard.
fn replace_with_managed_unlocked(
    paths: &InstallerPaths,
    store: &SkillStore,
    selection: &ImportSelection,
    group: &OnboardingGroup,
    kept: &Kept,
    skill_id: &str,
    now: i64,
) -> ImportGroupStatus {
    let record = match store.get_skill_by_id(skill_id) {
        Ok(Some(record)) => record,
        Ok(None) => {
            return ImportGroupStatus::Failed {
                error: CommandError::from_anyhow(anyhow::anyhow!(SignalError::NotFound {
                    kind: "skill".to_string(),
                    id: skill_id.to_string(),
                })),
            }
        }
        Err(error) => {
            return ImportGroupStatus::Failed {
                error: CommandError::from_anyhow(error),
            }
        }
    };
    let mut tools: Vec<String> = Vec::new();
    for variant in &group.variants {
        if !tools.contains(&variant.tool) {
            tools.push(variant.tool.clone());
        }
    }
    let skills = [BatchSkill {
        skill_id: record.id.clone(),
        skill_name: record.name.clone(),
        source_path: PathBuf::from(&record.central_path),
    }];
    let batch_policy = BatchPolicy {
        overwrite: false,
        overwrite_if_same_content: true,
        overrides: Vec::new(),
    };
    let targets = sync_skills_to_tools_sparing_unlocked(
        &paths.roots,
        store,
        &paths.central_dir,
        &skills,
        &tools,
        &|path| kept.holds(path),
        &batch_policy,
        now,
    );
    ImportGroupStatus::Replaced {
        skill_id: record.id,
        skill_name: record.name,
        central_path: PathBuf::from(record.central_path),
        originals: kept.left(selection, group),
        targets,
    }
}

/// Finalize one group's chosen variant and settle its originals. The caller
/// holds the mutation guard.
fn apply_one_unlocked(
    paths: &InstallerPaths,
    store: &SkillStore,
    selection: &ImportSelection,
    group: &OnboardingGroup,
    kept: &Kept,
    policy: &ImportPolicy,
    now: i64,
) -> ImportGroupStatus {
    let name = selection.name.clone().unwrap_or_else(|| group.name.clone());
    let found_in_tool = chosen_variant(group, selection).map(|variant| variant.tool.as_str());
    let installed = match install_imported_skill(
        paths,
        store,
        &selection.chosen_path,
        Some(name),
        found_in_tool,
    ) {
        Ok(result) => result,
        Err(error) => {
            return ImportGroupStatus::Failed {
                error: CommandError::from_anyhow(error),
            }
        }
    };

    // The operator's keep/remove choice runs first: a divergent copy removed
    // here leaves its path free, so a Tool the sync reaches gets the link.
    let removed_divergent: Vec<OriginalOutcome> = if selection.remove_divergent {
        remove_divergent_copies(
            paths,
            store,
            &installed.skill_id,
            group,
            kept,
            &selection.chosen_path,
        )
    } else {
        Vec::new()
    };
    let settled = |variant: &&OnboardingVariant| {
        !removed_divergent
            .iter()
            .any(|original| original.path == variant.path)
    };
    let (targets, forced_tools, mut originals) = if policy.auto_sync {
        sync_imported_unlocked(paths, store, &installed, group, kept, policy, now, &settled)
    } else {
        (
            Vec::new(),
            Vec::new(),
            group
                .variants
                .iter()
                .filter(settled)
                .filter(|variant| kept.holds(&variant.path).is_none())
                .filter_map(|variant| {
                    if policy.remove_originals {
                        Some(settle_original(
                            paths,
                            store,
                            &installed.skill_id,
                            &variant.path,
                            &variant.tool,
                        ))
                    } else {
                        leave_original(store, &installed.skill_id, &variant.path, &variant.tool)
                    }
                })
                .collect(),
        )
    };
    originals.extend(kept.left(selection, group));
    originals.splice(0..0, removed_divergent);
    // Finalised, then an original could not be settled: that settles here as
    // the new skill's health (its targets' failures are their own `error`
    // rows).
    if let Some(error) = originals
        .iter()
        .find_map(|original| match &original.status {
            OriginalStatus::Failed { error } => Some(error),
            _ => None,
        })
    {
        super::skill_health::note_outcome(
            store,
            &installed.skill_id,
            super::skill_health::SkillOutcomeKind::ImportFailed,
            error,
        );
    }

    ImportGroupStatus::Imported {
        skill_id: installed.skill_id,
        skill_name: installed.name,
        central_path: installed.central_path,
        targets,
        forced_tools,
        originals,
    }
}

/// Auto-sync on: fan the freshly imported skill out to the requested Tools
/// and every Tool holding a variant byte-identical to the chosen one. The
/// target set is `policy.tools ∪ {identical variants' Tools}`: each of those
/// Tools is synced using the same-content policy — never a force-overwrite —
/// so a deselected Tool does not keep an untracked identical duplicate.
/// A variant whose current content differs from the finalized central copy is not
/// touched: it is reported `KeptDivergent`, as the auto-sync-off path
/// reports it; one that stays ([`Kept`]) is not written over, and is the
/// caller's to report. Returns the outcomes, the Tools included beyond the policy,
/// and the divergent originals.
///
/// The identical Tools are appended *after* the policy's Tools; a Tool whose
/// Deployment folder a policy Tool already names is covered by it (one folder,
/// one row — the batch dedupes by folder key) and is not "forced".
#[allow(clippy::too_many_arguments)]
fn sync_imported_unlocked(
    paths: &InstallerPaths,
    store: &SkillStore,
    installed: &super::installer::InstallResult,
    group: &OnboardingGroup,
    kept: &Kept,
    policy: &ImportPolicy,
    now: i64,
    unsettled: &dyn Fn(&&OnboardingVariant) -> bool,
) -> (Vec<BatchTargetOutcome>, Vec<String>, Vec<OriginalOutcome>) {
    // No per-import selection means the operator's recorded global selection,
    // not raw detection (`settings::effective_global_tool_targets`). Detection
    // is only the fallback for a never-configured install.
    // A settings read that fails must fail **closed**: falling back to raw
    // detection here would write to every detected Tool — the exact defect
    // this rule exists to prevent — on an error path the operator never sees.
    // Writing nowhere is recoverable; writing everywhere is what they
    // reported as a bug.
    let mut tools = match policy.tools.clone() {
        Some(selected) => selected,
        None => {
            super::settings::effective_global_tool_targets(store, &paths.roots).unwrap_or_default()
        }
    };
    let mut identical_tools: Vec<String> = Vec::new();
    let mut originals: Vec<OriginalOutcome> = Vec::new();
    for variant in group.variants.iter().filter(unsettled) {
        let stays = kept.holds(&variant.path).is_some();
        // A copy in its harness's current folder that stays takes that harness
        // out of this import: there is nothing to add it for.
        if stays && !variant.former_dir {
            continue;
        }
        if content_identity::same_content(
            Source::Managed {
                store,
                skill_id: &installed.skill_id,
            },
            &variant.path,
        ) {
            if !identical_tools.contains(&variant.tool) {
                identical_tools.push(variant.tool.clone());
            }
        } else if !stays {
            originals.push(OriginalOutcome {
                path: variant.path.clone(),
                tool: variant.tool.clone(),
                status: OriginalStatus::KeptDivergent,
            });
        }
    }
    // A harness is covered when its folder is already among the targets (the
    // batch writes a folder once, whichever harness named it).
    let requested_folders: Vec<String> = tools
        .iter()
        .map(|tool| row_folder(ScopeKind::Global, tool))
        .collect();
    let forced_tools: Vec<String> = identical_tools
        .iter()
        .filter(|tool_key| !requested_folders.contains(&row_folder(ScopeKind::Global, tool_key)))
        .cloned()
        .collect();
    tools.extend(forced_tools.iter().cloned());
    let skills = [BatchSkill {
        skill_id: installed.skill_id.clone(),
        skill_name: installed.name.clone(),
        source_path: installed.central_path.clone(),
    }];
    let batch_policy = BatchPolicy {
        overwrite: false,
        overwrite_if_same_content: true,
        overrides: Vec::new(),
    };
    let targets = sync_skills_to_tools_sparing_unlocked(
        &paths.roots,
        store,
        &paths.central_dir,
        &skills,
        &tools,
        &|path| kept.holds(path),
        &batch_policy,
        now,
    );
    // A divergent sibling sitting where a target lands is that target's
    // `TARGET_EXISTS` row — the askable one (D12). Reported once, there:
    // it is not also a kept original.
    let collided: Vec<&Path> = targets
        .iter()
        .filter_map(|outcome| match &outcome.status {
            BatchTargetStatus::Failed {
                error: CommandError::TargetExists { path, .. },
            } => Some(Path::new(path.as_str())),
            _ => None,
        })
        .collect();
    originals.retain(|original| !collided.contains(&original.path.as_path()));
    (targets, forced_tools, originals)
}

/// The group's variant the selection chose. `admit` proved it is one of
/// them; `None` is unreachable after admission and is passed through as
/// "unknown", never as an empty Tool.
fn chosen_variant<'a>(
    group: &'a OnboardingGroup,
    selection: &ImportSelection,
) -> Option<&'a OnboardingVariant> {
    group
        .variants
        .iter()
        .find(|variant| variant.path == selection.chosen_path)
}

/// Auto-sync off, originals kept: touch nothing and say what stays —
/// `LeftInPlace` when byte-identical to the central copy, `KeptDivergent`
/// otherwise. An original already gone is not reported: nothing is left.
fn leave_original(
    store: &SkillStore,
    skill_id: &str,
    path: &Path,
    tool: &str,
) -> Option<OriginalOutcome> {
    path.symlink_metadata().ok()?;
    let status = if content_identity::same_content(Source::Managed { store, skill_id }, path) {
        OriginalStatus::LeftInPlace
    } else {
        OriginalStatus::KeptDivergent
    };
    Some(OriginalOutcome {
        path: path.to_path_buf(),
        tool: tool.to_string(),
        status,
    })
}

/// The keep/remove choice's "remove" for every copy of the group but those
/// that stay ([`Kept`]): each physical path is settled **once** ([`remove_divergent_copy`]) and its
/// status fanned out to every variant naming it — Tools sharing a skills dir
/// (Amp and Kimi's `.config/agents/skills`) each get the same row; the path is
/// never removed twice, and the second harness never reads the first's
/// removal as "already gone".
fn remove_divergent_copies(
    paths: &InstallerPaths,
    store: &SkillStore,
    skill_id: &str,
    group: &OnboardingGroup,
    kept: &Kept,
    chosen: &Path,
) -> Vec<OriginalOutcome> {
    let mut settled: Vec<(&Path, Option<OriginalStatus>)> = Vec::new();
    let mut outcomes = Vec::new();
    for variant in group
        .variants
        .iter()
        .filter(|copy| kept.holds(&copy.path).is_none())
    {
        let status = match settled.iter().find(|(path, _)| *path == variant.path) {
            Some((_, status)) => status.clone(),
            None => {
                let status = remove_divergent_copy(paths, store, skill_id, chosen, &variant.path);
                settled.push((&variant.path, status.clone()));
                status
            }
        };
        if let Some(status) = status {
            outcomes.push(OriginalOutcome {
                path: variant.path.clone(),
                tool: variant.tool.clone(),
                status,
            });
        }
    }
    outcomes
}

/// Delete one copy of the group whose content is **known** to differ from
/// the imported skill (the operator kept another one). Deletion needs two
/// successfully read identities that are unequal:
///
/// * the chosen source is never a candidate (`None`), whatever it compares as;
/// * a path already gone is `None` — nothing to report;
/// * a known-identical copy (a link to the chosen one) is `None`: it follows
///   the originals policy;
/// * an unknown comparison — either identity unreadable, or the copy's
///   metadata unreadable — retains the path and is `Failed` with
///   `IDENTITY_UNKNOWN`: an inaccessible copy is neither absent nor different.
///
/// A link is removed as a link (`remove_path_any`), never followed. The
/// registry fence runs immediately before the removal, which is then
/// admitted physically ([`remove_original`]). Refusals and removal failures
/// are reported, never thrown.
fn remove_divergent_copy(
    paths: &InstallerPaths,
    store: &SkillStore,
    skill_id: &str,
    chosen: &Path,
    path: &Path,
) -> Option<OriginalStatus> {
    if path == chosen {
        return None;
    }
    let unknown = |detail: String| {
        Some(OriginalStatus::Failed {
            error: CommandError::from(SignalError::IdentityUnknown {
                path: path.to_string_lossy().into_owned(),
                detail,
            }),
        })
    };
    match path.symlink_metadata() {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => return unknown(format!("metadata unreadable: {error}")),
    }
    match content_identity::compare(Source::Managed { store, skill_id }, path) {
        Comparison::Same => None,
        Comparison::Unknown => {
            unknown("the copy's or the managed skill's content could not be read".to_string())
        }
        Comparison::Different => Some(
            match ensure_path_within_tool_dirs(&paths.roots, path)
                .and_then(|()| remove_original(paths, store, path))
            {
                Ok(()) => OriginalStatus::Removed,
                Err(error) => OriginalStatus::Failed {
                    error: CommandError::from_anyhow(error),
                },
            },
        ),
    }
}

/// Remove one original Tool copy, admitted by physical identity: never inside
/// the central library, and physically inside a Tool's skills dir — the
/// lexical registry fence alone would admit a folder reached through a Tool
/// dir linked onto the library.
fn remove_original(paths: &InstallerPaths, store: &SkillStore, path: &Path) -> Result<()> {
    let library = ProtectedLibrary::new(store, &paths.central_dir);
    let dirs = deletable_skills_dirs_in(&paths.roots);
    remove_path_any(path, &Fence::new(&library).claiming(Claim::Within(&dirs)))
}

/// Auto-sync off: remove one original, but only when it is byte-identical to
/// the central copy. The registry owns which paths may be deleted at all
/// ([`ensure_path_within_tool_dirs`]); its refusal is reported, never thrown.
fn settle_original(
    paths: &InstallerPaths,
    store: &SkillStore,
    skill_id: &str,
    path: &Path,
    tool: &str,
) -> OriginalOutcome {
    let status = match ensure_path_within_tool_dirs(&paths.roots, path) {
        Err(error) => OriginalStatus::Failed {
            error: CommandError::from_anyhow(error),
        },
        Ok(()) if path.symlink_metadata().is_err() => OriginalStatus::Removed,
        Ok(()) if !content_identity::same_content(Source::Managed { store, skill_id }, path) => {
            OriginalStatus::KeptDivergent
        }
        Ok(()) => match remove_original(paths, store, path) {
            Ok(()) => OriginalStatus::Removed,
            Err(error) => OriginalStatus::Failed {
                error: CommandError::from_anyhow(error),
            },
        },
    };
    OriginalOutcome {
        path: path.to_path_buf(),
        tool: tool.to_string(),
        status,
    }
}

#[cfg(test)]
#[path = "tests/onboarding_import.rs"]
mod tests;
