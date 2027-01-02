//! Redeploy: move every Deployment, global or in a project, whose recorded
//! place differs from placement's answer, deploy first, then remove the old
//! artifact only when it is provably ours (round 20 #108 and #87, ADR-0007
//! rule 2).
//!
//! Each recorded Deployment row — its folder key, its path and its
//! mode — is compared with placement's answer for the harness it was written
//! for (`core::placement`, each scope's layout read once per operation). Every
//! difference is a **move**; the module names no cause (a registry
//! correction, a retired key, the shared-folder preference and link/copy are
//! all just a different answer). The rows of one skill that land in one
//! Deployment folder are one move: they collapse into that folder's one row
//! (spec Q24), which is how the per-harness rows written before 1.4.0 are
//! converted explicitly, never reinterpreted in place.
//!
//! **Two scopes, one mechanism.** A run moves the global rows, then each
//! project's assignments, under the same rules and into one report; [`Scope`]
//! answers the few things that differ (the table, the managed folders, who reads
//! a folder, and that a project write never recreates the project's folder). An
//! assignment's old place is the one its row recorded (`target_path`), never the
//! registry's current project dir. A project whose folder is missing is reported
//! once (`skipped_projects`) with every row and journal entry of it left as
//! recorded, and is not counted by the preview until the folder is back. Last, a
//! run rewrites the stored harness keys that name no entry any more
//! ([`rekey_harnesses`]); a row's own key is rewritten by its move, and until
//! then a retired key reads as the harness it became
//! (`tool_adapters::current_key`).
//!
//! Two entry points, plus the journal finish:
//!
//! * [`preview`] — read-only: per scope, what moves, what only changes a record
//!   and what a Disable holds, and the journal entries a run can settle. Feeds
//!   the launch offer, the Harnesses pane's line and (tickets 12, 14) every
//!   confirmation's "would move N".
//! * [`redeploy`] — the mutation, under `mutation_guard::serialized`, with
//!   progress and no cancel: the work a preview showed, by its fingerprint, or
//!   nothing; then, as the same action's retry, what the answers to its ask name
//!   ([`RedeployRequest`]); [`redeploy_unlocked`] is the seam a composite
//!   (a setting change that redeploys) calls inside its own guarded section.
//! * [`finish_journal`] — the launch check's first step: finish every journal
//!   entry a crash left, before anything else can mutate.
//!
//! **Per move, in order (spec Q4):**
//!
//! 0. **Never the operator's own.** A place in, at or around a folder a skill was
//!    added from is refused first (`DESTINATION_REFUSED`, `localSource`), for any
//!    row and whatever would be done there ([`touches_local_source`]).
//! 1. **Deploy** at the new place through `sync_engine`'s capability-aware
//!    path, admitted inside the folder the destination was derived in. A new
//!    place that would nest with a live Deployment (an aliased folder puts
//!    one inside the other) is refused first, nothing written. An occupant
//!    that is ours (the row recorded there, or a link to the Library copy
//!    where links are deployed) or byte-identical to the skill is **adopted**
//!    — recorded as it is, never removed and re-created; anything else is a
//!    `TARGET_EXISTS` row for the one overwrite ask. A Keep answer leaves the
//!    move undone (`kept`, still pending). A genuine replacement — Overwrite,
//!    or ours in the wrong mode — is **staged** ([`staged_replace`]): deployed
//!    beside the occupant, journaled, then swapped in by one atomic exchange.
//!    Where the OS or file system offers none, the occupant is not touched and
//!    the move is refused, still pending (`DESTINATION_REFUSED`,
//!    `cannotReplaceSafely`). A Disabled row and a
//!    row that never deployed (no claim) are re-recorded at the new place with
//!    nothing written.
//! 2. **Switch** in one transaction: the folder's row takes the new key, path
//!    and mode, the rows it absorbs are deleted, and a **journal entry** is
//!    written per old artifact still on disk — its path and physical identity,
//!    the row that records the new place, and what the old row recorded as
//!    deployed.
//! 3. **Remove** each old artifact through `artifact_removal` and the removal
//!    fence, only when it is provably ours — a link resolving by physical
//!    identity to the skill's Library copy, or a copy whose Content identity
//!    equals the one its row recorded or the Library's — **and** no other live
//!    row records it (Amp keeps the folder Kimi Code left) **and** no live
//!    Deployment, the journaled new one included, lies inside it or resolves
//!    into it (`holds_deployment`). A copy that differs is an **edited
//!    copy**: a row of the same ask, delete or leave; leaving it disowns it
//!    and the report names its readers. A link elsewhere is never
//!    ours and is reported left behind. Each settled entry is dropped.
//!
//! **The journal.** Every run and the launch check finish the journal first.
//! An entry is dropped only on positive evidence: the new place verifiably
//! serves the skill (the occupant check returns ours for the moved row's
//! evidence, and it is reachable as a folder), or the skill record, or the
//! project Deployment the operator removed since, is gone.
//! Anything else — the new place absent, unreachable or not ours, a leftover
//! the entry cannot recognise, a removal that failed — keeps it journaled
//! (`unfinished`), counted by the preview and retried by every run and
//! launch; a path that cannot be resolved never authorises forgetting it.
//! Once the new place serves, the old artifact is removed only under the
//! rules of step 3, and what stays is reported left behind. An edited copy
//! awaiting an answer stays in the journal (`edited`) and is asked again by
//! the next run. An answer names exactly its question — an
//! occupied move's rows and place, an edited copy's journal entry and path,
//! or, asked ahead of its move, its row and path — with the token the app
//! issued for that question (`core::shown_copies`); any other is refused with
//! nothing touched. The token's answer is applied only while what stands at
//! the path is still what was shown: a folder edited since is asked about
//! afresh, another one in its place is left behind (`replaced`).
//!
//! A crash at any step leaves at most a duplicate, never a missing skill: the
//! old artifact goes only after the new one is recorded, and a replaced
//! occupant only after the new artifact is in its place.
//!
//! Core never resolves roots: callers pass the host roots and the configured
//! central repo (`commands::installer_paths`).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use uuid::Uuid;

use super::artifact_removal::{
    recorded_artifacts, recorded_target_paths, remove_superseded_artifact_unlocked,
    RecordedArtifact, RowRef, Superseded, SupersededAuthority,
};
use super::content_identity::{self, Source};
use super::environment::HostRoots;
use super::errors::{CommandError, DestinationRefusal, SignalError};
use super::global_sync::OverrideDecision;
use super::mutation_guard;
use super::no_replace::{ExchangeError, HeldDir};
use super::ownership::{self, Deployed, Occupancy};
use super::placement::{
    self, capability_entry, duplicate_readers_of_global_dirs, duplicate_readers_of_project_dirs,
    managed_global_dirs, managed_project_dirs, readers_of_global_dir, readers_of_project_dir,
    waits_for_successor, DeployMode, InstalledSet, Placement, PlacementScope, ScopeKind,
};
use super::project_ops;
use super::project_sync::{ProjectSkipReason, ProjectSkipped};
use super::removal_fence::{
    self, resolves_through, Claim, EntryId, Fence, Place, ProtectedLibrary,
};
use super::settings::{self, PlacementSettings};
use super::shown_copies::{self, ShownCopy};
use super::skill_store::{
    AssignmentTransition, ProjectRecord, ProjectSkillAssignmentRecord, RedeployJournalRecord,
    RowTable, SkillRecord, SkillStore, SkillTargetRecord, SwitchedRow, TargetTransition,
};
use super::sync_engine::{self, Occupant, Replace, TargetExistsError};
use super::sync_status::{SyncMode, SyncStatus};
use super::tool_adapters::{installed_set_in, project_entry_key, ToolAdapter};

// ---------------------------------------------------------------------------
// Wire types
// ---------------------------------------------------------------------------

/// What a redeploy would do, answered before anything is written. Three kinds
/// of work, told apart here once so that no surface calls a record a move:
/// Deployments that move on disk (`moves`), records that change with nothing
/// moved (`records`, `harness_entries`), and old copies still owed (`journal`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct RedeployPreview {
    /// Global Deployments whose place differs from placement's answer.
    pub global: RedeployCounts,
    /// The same for every project whose folder is there. A project whose
    /// folder is missing counts nothing until it is back: a run could not move
    /// it.
    pub projects: RedeployCounts,
    /// Stored harness keys to rewrite with nothing deployed under them: a
    /// project's harness entries ([`stale_project_tools`]) and the saved
    /// selection's. (A row's own key is rewritten by its move.)
    pub harness_entries: u32,
    /// Journal entries still owed: an old artifact a crash left, or an edited
    /// copy awaiting the operator's answer (a missing project's aside).
    pub journal: u32,
    /// The harnesses (stored keys) whose Deployments move, in first-seen
    /// order: what the launch offer says moves.
    pub harnesses: Vec<String>,
    /// The harnesses only records of which change: what it says is updated. One
    /// with a Deployment to move is in `harnesses` too.
    pub record_harnesses: Vec<String>,
    /// The work itself, opaque: what a run of this offer names back
    /// ([`RedeployRequest::Offered`]), so that it does this or nothing. Equal for
    /// the same work ([`Work::fingerprint`]); empty when there is none.
    pub fingerprint: String,
}

/// A scope's planned work, by whether anything on disk moves.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct RedeployCounts {
    /// A live Deployment is not at its place, or not in its mode.
    pub moves: u32,
    /// Only the record changes: rows converted into their folder's one row
    /// where they already are, a switched-off or never-deployed one pointed at
    /// its folder.
    pub records: u32,
    /// What no run would do anything about yet: the skill is switched off and
    /// its Disable did not finish (`RedeploySkip::DisableUnfinished`). Known, and
    /// never offered as work.
    pub blocked: u32,
}

/// Why a move is planned: its rows' place is wrong (`correction`), or only
/// their keys are (`migration`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RedeployCause {
    Correction,
    Migration,
}

/// A streamed step of the redeploy.
#[derive(Debug, Clone, Serialize, Type)]
pub struct RedeployProgress {
    /// Steps done before this one.
    pub done: u32,
    pub total: u32,
    /// The skill this step is about.
    pub name: String,
}

/// What a redeploy did. Crosses the wire as itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct RedeployReport {
    /// This run's moves, one per (skill, Deployment folder).
    pub moves: Vec<RedeployMove>,
    /// Journal entries an earlier run (or a crash) left, finished first.
    pub journal: Vec<JournalOutcome>,
    /// Old artifacts left on disk, each with the harnesses that will show it:
    /// duplicates, and a folder another live row still records (`in_use`).
    pub left_behind: Vec<LeftBehindCopy>,
    /// Edited copies awaiting the operator's answer (rows of the one ask).
    pub edited_copies: Vec<EditedCopy>,
    /// Per-harness disables a collapse into one folder row no longer holds
    /// (spec Q24).
    pub lost_disables: Vec<LostDisable>,
    /// Answers that named no question this run asks — an edited copy whose
    /// journal entry is gone or another, a move no longer planned. Refused:
    /// nothing was touched for them. (An answer naming a planned move whose
    /// rows or place changed fails that move instead.)
    pub refused_answers: Vec<RefusedAnswer>,
    /// Projects with work this run could not do because their folder is
    /// missing: one entry each, whatever it held, every row left as recorded.
    pub skipped_projects: Vec<ProjectSkipped>,
    /// Stored harness keys that name no entry any more, rewritten as the one
    /// they became: a project's harnesses and the saved selection. (A row's own
    /// key is rewritten by its move.)
    pub rekeyed: Vec<RekeyedHarness>,
}

/// One stored harness key rewritten ([`RedeployReport::rekeyed`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct RekeyedHarness {
    /// The project whose harness entry it was; `None`: the saved selection.
    pub project_id: Option<String>,
    pub from: String,
    pub to: String,
}

impl RedeployReport {
    fn is_empty(&self) -> bool {
        self.moves.is_empty()
            && self.journal.is_empty()
            && self.left_behind.is_empty()
            && self.edited_copies.is_empty()
            && self.lost_disables.is_empty()
            && self.refused_answers.is_empty()
            && self.skipped_projects.is_empty()
            && self.rekeyed.is_empty()
    }

    /// Record `project_id` as skipped for a missing folder, once.
    fn skip_folder_missing(&mut self, project_id: &str) {
        let skipped = ProjectSkipped {
            project_id: project_id.to_string(),
            reason: ProjectSkipReason::FolderMissing,
        };
        if !self.skipped_projects.contains(&skipped) {
            self.skipped_projects.push(skipped);
        }
    }
}

/// An answer refused because the question it answered is no longer asked:
/// `error` is the typed `NOT_FOUND` (`kind` `redeploy_question`, `id` the
/// question's identity — the journal entry, or the move's rows).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct RefusedAnswer {
    /// The project the answer named; `None`: a global Deployment.
    pub project_id: Option<String>,
    /// The path the answer's ask showed.
    pub path: String,
    pub error: CommandError,
}

/// One move: a skill's rows that land in one Deployment folder.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct RedeployMove {
    /// The project whose Deployment moves; `None`: a global one.
    pub project_id: Option<String>,
    pub skill_id: String,
    pub skill_name: String,
    /// The Deployment folder the rows land in.
    pub folder_key: String,
    /// The skill's place in it.
    pub path: String,
    pub cause: RedeployCause,
    /// The rows as recorded before the move.
    pub rows: Vec<MovedRow>,
    pub status: RedeployStatus,
    /// The token issued for the question this move raises (a `TARGET_EXISTS`
    /// `failed`), which an Overwrite answer names back
    /// (`core::shown_copies`). `None` when no question was raised, or what is
    /// in the way could not be read to be checked again: an Overwrite is then
    /// refused.
    pub identity: Option<String>,
    /// The operator's Overwrite replaced the folder that stood at the new
    /// place (round 20 #70): recorded in the run beside `kept`.
    pub overwritten: bool,
}

/// One row of a move, as it was recorded.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct MovedRow {
    pub id: String,
    pub tool: String,
    /// Where it recorded its artifact.
    pub from: String,
    /// The journal entry this run left for the row's old artifact, when it
    /// is still owed (an edited copy asked, or one left): what a later run's
    /// settlement of it is associated by.
    pub entry_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RedeployStatus {
    /// Deployed at the new place and every old artifact settled.
    Moved,
    /// Ours or identical content was already at the new place and is kept.
    Adopted,
    /// Only the record changed: the artifact already was at the new place.
    Unchanged,
    /// Deployed and recorded, but an old artifact stays: an edited copy
    /// (`edited`, asked or left by the answer) or something not ours.
    LeftOld { edited: bool },
    /// Not moved: the operator kept the folder in the way. Still pending.
    Kept { reason: RedeployKept },
    /// Nothing written, by design: re-recorded at the new place, or
    /// (`disable_unfinished`) not even that.
    Skipped { reason: RedeploySkip },
    /// Not moved; nothing was switched. Still pending.
    Failed { error: CommandError },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RedeployKept {
    Declined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RedeploySkip {
    /// Disabled: re-recorded with nothing written (Enable deploys it there).
    Disabled,
    /// Never deployed (no claim): re-recorded with nothing written.
    NotDeployed,
    /// Its skill is off everywhere, but the Disable left the artifact on disk
    /// (ADR-0002): nothing was written **or** re-recorded, or the artifact
    /// would lose its row. Still pending; finishing the Disable, or Enable,
    /// frees it.
    DisableUnfinished,
}

/// A journal entry an earlier run or a crash left, as this run settled it.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct JournalOutcome {
    /// The journal entry.
    pub entry_id: String,
    pub project_id: Option<String>,
    pub skill_id: String,
    pub skill_name: String,
    /// The key of the row that owned the old artifact.
    pub tool: String,
    /// The old artifact.
    pub path: String,
    pub status: JournalStatus,
    /// What an `unfinished` one waits for, when the operator can settle it: a
    /// skill whose source cannot be located (`DESTINATION_REFUSED` `useUnknown`
    /// with `relativeSourceOf`).
    pub error: Option<CommandError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum JournalStatus {
    /// Removed, or already gone.
    Finished,
    /// Another live row records it: it stays as that row's Deployment.
    Retained,
    /// Left on disk and no longer journaled (see `left_behind`).
    LeftBehind,
    /// An edited copy still awaiting the operator's answer (see
    /// `edited_copies`); still journaled.
    AwaitingAnswer,
    /// Not finished: the new place does not verifiably serve the skill
    /// (absent, unreachable, not ours), or what the entry journaled could not
    /// be recognised or settled. Still journaled; every run and launch
    /// retries it.
    Unfinished,
}

/// An old artifact the redeploy left on disk: a duplicate of a moved skill.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct LeftBehindCopy {
    /// The project it was deployed in; `None`: globally.
    pub project_id: Option<String>,
    pub skill_id: String,
    pub skill_name: String,
    pub tool: String,
    pub path: String,
    pub reason: RedeployLeftReason,
    /// The detected harnesses known to read its folder: the copy is still
    /// visible in each. None are named where what is at `path` was not
    /// established to be the skill's copy (`replaced`, `stale`), nor for a
    /// project folder no harness deploys to now, whose readers are unknown.
    pub readers: Vec<String>,
    /// Those of `readers` proven to show the skill twice: they also read the
    /// folder it is deployed in now, and list every copy (Sol 102).
    pub duplicate_readers: Vec<String>,
    /// Why its removal failed (`removal_failed`).
    pub error: Option<CommandError>,
    /// The keys of the other live rows that record it (`in_use`).
    pub in_use_by: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RedeployLeftReason {
    /// An edited copy the operator chose to leave: no longer the app's.
    Edited,
    /// Not provably ours (a link elsewhere, a file): never removed.
    NotOurs,
    /// Something else occupies the old path since it was journaled.
    Replaced,
    /// Its skill, or the project Deployment that moved, is gone, or its
    /// journal entry could not be read: nothing was touched.
    Stale,
    /// Its removal failed or was refused.
    RemovalFailed,
    /// A live Deployment (the journaled new one, or another row's) lies
    /// inside it, or is reached through it (an aliased folder, a link to this
    /// one): removing it would take that Deployment too.
    HoldsDeployment,
    /// It is, or holds, a folder the operator added a skill from, or the link
    /// that folder was recorded through: theirs, whatever was deployed there.
    LocalSource,
    /// Another live row records it (`in_use_by`): it stays as that row's
    /// Deployment, whatever its content — the removal's in-use rule.
    InUse,
    /// A recorded Deployment, or a local source, could not be read, so whether it
    /// is this folder, or lies inside it, is unknown: kept, and no longer
    /// journaled. Nobody is named. (A source whose recorded path is not absolute
    /// keeps the entry journaled instead: `JournalOutcome::error`.)
    UseUnknown,
}

/// An edited copy: a row of the one overwrite ask (delete / leave).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct EditedCopy {
    /// The question's identity — what an answer names: the journal entry
    /// that asks, or (`ahead`) the moved row whose old artifact it is.
    pub entry_id: String,
    /// Asked **ahead** of its move (Sol 104): the move could not deploy yet
    /// (a folder in its way, asked in the same ask), so the copy is not
    /// journaled; the answer applies when the answered move removes its old
    /// artifact, in the same retry. Otherwise asked by its journal entry.
    pub ahead: bool,
    /// The token issued for this question (`core::shown_copies`), which its
    /// answer names back. `None` when the folder could not be read to be
    /// checked again later: an answer is then refused.
    pub identity: Option<String>,
    /// The project it was deployed in; `None`: globally.
    pub project_id: Option<String>,
    pub skill_id: String,
    pub skill_name: String,
    /// The key of the row that owned it.
    pub tool: String,
    pub path: String,
    pub modified_at: Option<i64>,
    /// The detected harnesses known to read its folder: if it is left, it
    /// stays visible in each. Empty for a project folder no harness deploys to
    /// now means its readers are unknown, not that it has none.
    pub readers: Vec<String>,
    /// Those of `readers` proven to show the skill twice if it is left: they
    /// also read the folder it is deployed in, and list every copy (Sol 102).
    pub duplicate_readers: Vec<String>,
}

/// A per-harness Disable that no longer holds once its row collapsed into a
/// folder row where another harness had the skill live (spec Q24).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct LostDisable {
    pub project_id: Option<String>,
    pub skill_id: String,
    pub skill_name: String,
    /// The key of the disabled row.
    pub tool: String,
    pub folder_key: String,
}

/// The operator's answer to one row of the ask, naming exactly the question
/// it was asked — which rows or which journal entry, and the path it showed.
/// It applies only while that question is still the one asked: checked under
/// the guard, and a stale answer is refused with nothing touched. Input only.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "question", rename_all = "snake_case")]
pub enum RedeployAnswer {
    /// The folder in a move's way (`TARGET_EXISTS`): Overwrite or Keep.
    /// `row_ids` are the move's rows as the ask's report listed them
    /// (`RedeployMove.rows`); the move must still be exactly those rows, in the
    /// same scope (`RedeployMove.project_id`). `identity` is the token that
    /// question carried (`RedeployMove.identity`): an Overwrite is about what
    /// was shown then, never about what the path holds since. Keep replaces
    /// nothing and needs none.
    Occupied {
        project_id: Option<String>,
        skill_id: String,
        folder_key: String,
        row_ids: Vec<String>,
        path: String,
        identity: Option<String>,
        decision: OverrideDecision,
    },
    /// An edited old copy: delete it, or leave it (disowned). `entry_id` is
    /// the question that asked (`EditedCopy.entry_id`): its journal entry,
    /// or — asked ahead of its move — the moved row whose old artifact it
    /// is. `identity` is the token that question carried: the answer is about
    /// what was shown then, never about what its path holds since. `project_id`
    /// is the question's scope (`EditedCopy.project_id`), checked with the rest
    /// and carried on a refusal: by then the question may be gone.
    EditedCopy {
        project_id: Option<String>,
        entry_id: String,
        path: String,
        identity: Option<String>,
        decision: EditedCopyDecision,
    },
}

/// What a run is asked to do. Input only.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum RedeployRequest {
    /// The work an offer showed, by its [`RedeployPreview::fingerprint`]. Planned
    /// again under the guard: if it is not that work any more, nothing is done
    /// (`REDEPLOY_PREVIEW_CHANGED`).
    Offered { fingerprint: String },
    /// The answers to the one ask the run raised: only the moves and the old copies
    /// they name, each as the ask showed it. Work that appeared since waits for the
    /// next offer.
    Answered { answers: Vec<RedeployAnswer> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum EditedCopyDecision {
    Delete,
    Leave,
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// What a redeploy under `settings` would do now. Read-only. The settings are the
/// caller's: the ones in force (`settings::placement_settings`), or the ones a
/// change would put in force.
pub fn preview(
    store: &SkillStore,
    roots: &HostRoots,
    settings: &PlacementSettings,
) -> Result<RedeployPreview> {
    let installed = installed_set_in(roots);
    let work = Work::read(store, roots, &installed, settings)?;
    let mut preview = RedeployPreview {
        journal: work.journal.len() as u32,
        fingerprint: work.fingerprint()?,
        ..RedeployPreview::default()
    };
    let name = |key: &str, harnesses: &mut Vec<String>| {
        if !harnesses.iter().any(|named| named == key) {
            harnesses.push(key.to_string());
        }
    };
    for planned in &work.plan.moves {
        let counts = match planned.scope {
            Scope::Global => &mut preview.global,
            Scope::Project(_) => &mut preview.projects,
        };
        let harnesses = if planned.blocked {
            counts.blocked += 1;
            continue;
        } else if planned.moves_on_disk() {
            counts.moves += 1;
            &mut preview.harnesses
        } else {
            counts.records += 1;
            &mut preview.record_harnesses
        };
        // A Deployment the others join where it is moves nowhere.
        let moves = planned.moves_on_disk();
        for row in planned
            .rows
            .iter()
            .filter(|row| !moves || !planned.holds(row))
        {
            name(&row.tool, harnesses);
        }
    }
    let project_entries = work.plan.stale_tools.iter().map(|stale| &stale.from);
    for from in project_entries.chain(work.selection.iter().map(|(from, _)| from)) {
        preview.harness_entries += 1;
        name(from, &mut preview.record_harnesses);
    }
    Ok(preview)
}

/// Run the redeploy: finish the journal, then every move (see the module
/// docs) — the work an offer showed, or nothing; or, in the retry of the same
/// operator action, what the answers to its one ask name ([`RedeployRequest`]).
/// Per-move outcomes are report data; a changed offer and a store failure fail the
/// whole operation.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
pub fn redeploy(
    store: &SkillStore,
    roots: &HostRoots,
    central_dir: &Path,
    request: &RedeployRequest,
    now: i64,
    on_progress: impl FnMut(RedeployProgress),
) -> Result<RedeployReport> {
    mutation_guard::serialized(|| {
        redeploy_unlocked(
            store,
            roots,
            central_dir,
            &settings::placement_settings(store)?,
            request,
            now,
            on_progress,
        )
    })
}

/// [`redeploy`] under `settings`, for a composite already holding the guard
/// (a setting change that redeploys in the same action). Unlocked seam.
pub(crate) fn redeploy_unlocked(
    store: &SkillStore,
    roots: &HostRoots,
    central_dir: &Path,
    settings: &PlacementSettings,
    request: &RedeployRequest,
    now: i64,
    mut on_progress: impl FnMut(RedeployProgress),
) -> Result<RedeployReport> {
    let installed = installed_set_in(roots);
    let ctx = Ctx {
        store,
        roots,
        central_dir,
        installed: &installed,
        now,
    };
    // Read once for the whole operation: what is compared is what is done.
    let mut work = Work::read(store, roots, &installed, settings)?;
    let answers: &[RedeployAnswer] = match request {
        RedeployRequest::Offered { fingerprint } => {
            if work.fingerprint()? != *fingerprint {
                anyhow::bail!(SignalError::RedeployPreviewChanged);
            }
            &[]
        }
        RedeployRequest::Answered { answers } => {
            work.keep_named_by(answers);
            answers
        }
    };
    let mut report = RedeployReport::default();
    for project_id in work.journal_waits.iter().chain(&work.plan.missing_projects) {
        report.skip_folder_missing(project_id);
    }
    let Work {
        journal,
        plan,
        selection,
        ..
    } = work;
    let planned = plan.moves;
    let total = (journal.len() + planned.len()) as u32;
    let mut done = 0u32;

    refuse_unasked_answers(answers, &journal, &planned, &mut report);
    for entry in journal {
        on_progress(RedeployProgress {
            done,
            total,
            name: skill_name_of(store, &entry.skill_id)?,
        });
        done += 1;
        let answer = edited_answer(answers, &entry, &mut report);
        let settled = settle_answered(&ctx, &entry, answer, &mut report)?;
        let (status, error) = record_settled(&ctx, &entry, settled, &mut report)?;
        report.journal.push(JournalOutcome {
            entry_id: entry.id.clone(),
            project_id: entry.project_id.clone(),
            skill_id: entry.skill_id.clone(),
            skill_name: skill_name_of(store, &entry.skill_id)?,
            tool: entry.tool.clone(),
            path: entry.old_path.clone(),
            status,
            error,
        });
    }

    for planned in planned {
        on_progress(RedeployProgress {
            done,
            total,
            name: planned.skill.name.clone(),
        });
        done += 1;
        let moved = execute(&ctx, &planned, answers, &mut report)?;
        report.moves.push(moved);
    }
    settle_in_use(&ctx, &mut report)?;
    rekey_harnesses(
        store,
        &installed,
        &plan.stale_tools,
        !selection.is_empty(),
        &mut report,
    )?;
    Ok(report)
}

/// Everything there is to do now: what an offer shows and a run of it does, read
/// in one place so that the two can be compared ([`Work::fingerprint`]).
struct Work {
    journal: Vec<RedeployJournalRecord>,
    /// The projects journal entries wait for, their folder missing.
    journal_waits: Vec<String>,
    plan: Plan,
    /// The saved selection's entries to re-key, as `(from, to)`.
    selection: Vec<(String, String)>,
}

impl Work {
    fn read(
        store: &SkillStore,
        roots: &HostRoots,
        installed: &InstalledSet,
        settings: &PlacementSettings,
    ) -> Result<Self> {
        let journal = workable_journal(store, installed)?;
        Ok(Self {
            journal: journal.entries,
            journal_waits: journal.missing_projects,
            plan: plan(store, roots, installed, settings)?,
            selection: settings::retired_selection_keys(store, installed)?,
        })
    }

    /// The work as one opaque text: the journal entries to settle, each move's rows
    /// with where they are, where they go and in which mode, and whether that moves
    /// anything or changes a record, and the harness entries to re-key. Not counted:
    /// what a run would do nothing about ([`Planned::blocked`], a missing project),
    /// nor what changes none of it (a row's last status). Empty for no work.
    ///
    /// Equal work has an equal text on any run of the app, so it can also be kept: a
    /// declined offer's is that offer's (ticket 12).
    fn fingerprint(&self) -> Result<String> {
        let mut items = Vec::new();
        for entry in &self.journal {
            items.push(serde_json::to_string(&(
                "journal",
                &entry.id,
                &entry.state,
                &entry.old_path,
                &entry.new_path,
            ))?);
        }
        for planned in self.plan.moves.iter().filter(|planned| !planned.blocked) {
            let mut rows: Vec<_> = planned
                .rows
                .iter()
                .map(|row| {
                    let disabled = row.status == SyncStatus::Disabled;
                    (
                        &row.id,
                        &row.tool,
                        &row.target_path,
                        row.mode.as_str(),
                        disabled,
                        row.owns_artifact(),
                    )
                })
                .collect();
            rows.sort();
            items.push(serde_json::to_string(&(
                "move",
                planned.scope.project_id(),
                &planned.skill.id,
                planned.folder_key,
                planned.dest.to_string_lossy(),
                planned.mode.first_attempt().as_str(),
                planned.moves_on_disk(),
                rows,
            ))?);
        }
        for stale in &self.plan.stale_tools {
            items.push(serde_json::to_string(&("entry", stale))?);
        }
        for selected in &self.selection {
            items.push(serde_json::to_string(&("selected", selected))?);
        }
        if items.is_empty() {
            return Ok(String::new());
        }
        items.sort();
        Ok(hex::encode(Sha256::digest(items.join("\n"))))
    }

    /// Keep what `answers` name, and nothing else: the moves asked about, the
    /// journaled old copies, and the projects of theirs whose folder is gone.
    fn keep_named_by(&mut self, answers: &[RedeployAnswer]) {
        let about = |project: &Option<String>| {
            answers.iter().any(|answer| match answer {
                RedeployAnswer::Occupied { project_id, .. }
                | RedeployAnswer::EditedCopy { project_id, .. } => project_id == project,
            })
        };
        self.journal_waits.retain(|id| about(&Some(id.clone())));
        self.plan
            .missing_projects
            .retain(|id| about(&Some(id.clone())));
        self.journal.retain(|entry| {
            answers.iter().any(|answer| {
                matches!(answer, RedeployAnswer::EditedCopy { entry_id, .. } if *entry_id == entry.id)
            })
        });
        self.plan.moves.retain(|planned| {
            answers.iter().any(|answer| {
                matches!(answer, RedeployAnswer::Occupied { project_id, skill_id, folder_key, .. }
                    if planned.is_named_by(project_id.as_deref(), skill_id, folder_key))
            })
        });
        self.plan.stale_tools.clear();
        self.selection.clear();
    }
}

/// The journal entries a run can settle now ([`workable_journal`]).
struct Workable {
    entries: Vec<RedeployJournalRecord>,
    /// The projects entries wait for, their folder missing.
    missing_projects: Vec<String>,
}

/// The one door to the journal: what the preview counts, a run finishes first
/// and the launch check finishes. Left out, exactly as they are: the entries of a
/// project whose folder is missing, and those owing the removal of what a
/// **retired** key recorded while the harness it became is gone
/// ([`waits_for_successor`]) — the old install reads that folder.
fn workable_journal(store: &SkillStore, installed: &InstalledSet) -> Result<Workable> {
    let mut workable = Workable {
        entries: Vec::new(),
        missing_projects: Vec::new(),
    };
    for entry in store.list_redeploy_journal()? {
        if let EntryScope::ProjectMissing(project_id) = Scope::of_entry(store, &entry)? {
            workable.missing_projects.push(project_id);
        } else if !waits_for_successor(&entry.tool, installed) {
            workable.entries.push(entry);
        }
    }
    Ok(workable)
}

/// The last step of a run: rewrite every stored harness key that names no entry
/// any more as the one it became (`tool_adapters::project_entry_key`) in the
/// saved selection, and in each project ([`stale_project_tools`] — a key some
/// row of the project still carries stays, or dropping that harness would no
/// longer reach the row). A retired key waits for its successor, as its rows do
/// ([`plan`]). Only what the run was for: the entries `planned` and, with
/// `selection`, the saved selection's, plus the entry each move of this run emptied,
/// which goes with the move.
fn rekey_harnesses(
    store: &SkillStore,
    installed: &InstalledSet,
    planned: &[RekeyedHarness],
    selection: bool,
    report: &mut RedeployReport,
) -> Result<()> {
    if selection {
        for (from, to) in settings::rekey_folder_selection(store, installed)? {
            report.rekeyed.push(RekeyedHarness {
                project_id: None,
                from,
                to,
            });
        }
    }
    let emptied: HashSet<(String, String)> = report
        .moves
        .iter()
        .filter_map(|moved| Some((moved.project_id.clone()?, &moved.rows)))
        .flat_map(|(project, rows)| {
            rows.iter()
                .map(move |row| (project.clone(), row.tool.clone()))
        })
        .collect();
    for project in store.list_projects()? {
        if !project_ops::project_folder_exists(&project) {
            continue;
        }
        for stale in stale_project_tools(store, &project, installed)? {
            let moved = emptied.contains(&(project.id.clone(), stale.from.clone()));
            if !moved && !planned.contains(&stale) {
                continue;
            }
            store.rekey_project_tool(&project.id, &stale.from, &stale.to)?;
            report.rekeyed.push(stale);
        }
    }
    Ok(())
}

/// The harness entries of `project` stored under a key its catalog lists no
/// more — a harness absorbed into a group, a retired one — that no assignment
/// row carries any more; a retired one only once its successor is detected.
fn stale_project_tools(
    store: &SkillStore,
    project: &ProjectRecord,
    installed: &InstalledSet,
) -> Result<Vec<RekeyedHarness>> {
    let rows = store.list_project_skill_assignments(&project.id)?;
    Ok(store
        .list_project_tools(&project.id)?
        .into_iter()
        .filter(|entry| rows.iter().all(|row| row.tool != entry.tool))
        .filter(|entry| !waits_for_successor(&entry.tool, installed))
        .filter_map(|entry| {
            let to = project_entry_key(&entry.tool).to_string();
            (to != entry.tool).then(|| RekeyedHarness {
                project_id: Some(project.id.clone()),
                from: entry.tool,
                to,
            })
        })
        .collect())
}

/// The launch check's first step: finish every journal entry an interrupted
/// run left (see the module docs), before anything else can mutate. Its
/// report, when it settled anything, is recorded for the frontend to take
/// once ([`take_finished_journal`]). Moves nothing else.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
pub fn finish_journal(
    store: &SkillStore,
    roots: &HostRoots,
    central_dir: &Path,
    now: i64,
) -> Result<Option<RedeployReport>> {
    mutation_guard::serialized(|| finish_journal_unlocked(store, roots, central_dir, now))
}

pub(crate) fn finish_journal_unlocked(
    store: &SkillStore,
    roots: &HostRoots,
    central_dir: &Path,
    now: i64,
) -> Result<Option<RedeployReport>> {
    let installed = installed_set_in(roots);
    let ctx = Ctx {
        store,
        roots,
        central_dir,
        installed: &installed,
        now,
    };
    let mut report = RedeployReport::default();
    let workable = workable_journal(store, &installed)?;
    for project_id in &workable.missing_projects {
        report.skip_folder_missing(project_id);
    }
    for entry in workable.entries {
        let settled = settle_entry(&ctx, &entry, None)?;
        let (status, error) = record_settled(&ctx, &entry, settled, &mut report)?;
        report.journal.push(JournalOutcome {
            entry_id: entry.id.clone(),
            project_id: entry.project_id.clone(),
            skill_id: entry.skill_id.clone(),
            skill_name: skill_name_of(store, &entry.skill_id)?,
            tool: entry.tool.clone(),
            path: entry.old_path.clone(),
            status,
            error,
        });
    }
    // An entry still awaiting its answer changed nothing: the launch offer
    // (the preview counts it) asks again, so it is not a run of its own. Nor is
    // a missing project, whose entries wait for its folder.
    let settled_any = report
        .journal
        .iter()
        .any(|entry| entry.status != JournalStatus::AwaitingAnswer);
    if report.is_empty() || !settled_any {
        return Ok(None);
    }
    settings::record_redeploy_report(store, &serde_json::to_string(&report)?)?;
    Ok(Some(report))
}

/// The report of the launch check's journal finish, handed out once: taking
/// it removes it. A stored report that cannot be read is dropped and logged.
pub fn take_finished_journal(store: &SkillStore) -> Result<Option<RedeployReport>> {
    let Some(raw) = settings::take_redeploy_report(store)? else {
        return Ok(None);
    };
    match read_report(&raw) {
        Ok(report) => Ok(Some(report)),
        Err(err) => {
            log::warn!("[redeploy] dropped an unreadable journal report: {err}");
            Ok(None)
        }
    }
}

/// A stored report, one 1.3.5 or 1.3.6 recorded included: it knew neither
/// projects nor re-keyed harnesses, so it had none.
fn read_report(raw: &str) -> serde_json::Result<RedeployReport> {
    let mut report: serde_json::Value = serde_json::from_str(raw)?;
    if let Some(fields) = report.as_object_mut() {
        for list in ["skipped_projects", "rekeyed"] {
            fields
                .entry(list)
                .or_insert_with(|| serde_json::Value::Array(Vec::new()));
        }
    }
    serde_json::from_value(report)
}

// ---------------------------------------------------------------------------
// The two scopes
// ---------------------------------------------------------------------------

/// A project a move or a journal entry is in, its folder there.
#[derive(Debug, Clone)]
struct ProjectScope {
    id: String,
    root: PathBuf,
}

/// Where Deployments are recorded and written. Everything the two scopes do
/// differently is answered here; the move, the journal and the removal rules are
/// one.
#[derive(Debug, Clone)]
enum Scope {
    Global,
    Project(ProjectScope),
}

/// The scope a journal entry's row is in.
enum EntryScope {
    Here(Scope),
    /// Its project's folder is missing: nothing in it can be judged.
    ProjectMissing(String),
    /// Its project is no longer registered.
    ProjectGone,
}

impl Scope {
    fn of_entry(store: &SkillStore, entry: &RedeployJournalRecord) -> Result<EntryScope> {
        let Some(project_id) = &entry.project_id else {
            return Ok(EntryScope::Here(Scope::Global));
        };
        Ok(match store.get_project_by_id(project_id)? {
            None => EntryScope::ProjectGone,
            Some(project) if project_ops::project_folder_exists(&project) => {
                EntryScope::Here(Scope::Project(ProjectScope {
                    root: PathBuf::from(&project.path),
                    id: project.id,
                }))
            }
            Some(project) => EntryScope::ProjectMissing(project.id),
        })
    }

    fn kind(&self) -> ScopeKind {
        match self {
            Scope::Global => ScopeKind::Global,
            Scope::Project(_) => ScopeKind::Project,
        }
    }

    fn table(&self) -> RowTable {
        match self {
            Scope::Global => RowTable::Global,
            Scope::Project(_) => RowTable::Assignments,
        }
    }

    fn project_id(&self) -> Option<String> {
        match self {
            Scope::Global => None,
            Scope::Project(project) => Some(project.id.clone()),
        }
    }

    /// The skills folders an artifact recorded under `key` may be removed in.
    fn managed_dirs(&self, roots: &HostRoots, key: &str) -> Vec<PathBuf> {
        match self {
            Scope::Global => managed_global_dirs(roots, key),
            Scope::Project(project) => managed_project_dirs(&project.root, key),
        }
    }

    /// The row `id`, with the place it records now.
    fn row(&self, store: &SkillStore, id: &str) -> Result<Option<Row>> {
        Ok(match self {
            Scope::Global => store.get_skill_target_by_id(id)?.map(Row::of_target),
            Scope::Project(project) => store
                .get_project_skill_assignment_by_id(id)?
                .filter(|row| row.project_id == project.id)
                .and_then(Row::of_assignment),
        })
    }

    /// Write `source` at `target`: a project's target never recreates the
    /// project's folder (`TargetParents::WithinRoot`).
    fn sync(
        &self,
        capability: &ToolAdapter,
        source: &Path,
        identity: Source<'_>,
        target: &Path,
        replace: Replace<'_>,
        library: &ProtectedLibrary<'_>,
    ) -> Result<sync_engine::SyncOutcome> {
        match self {
            Scope::Global => sync_engine::sync_dir_for_tool_with_overwrite(
                capability, source, identity, target, replace, library,
            ),
            Scope::Project(project) => sync_engine::sync_dir_for_tool_within_root(
                capability,
                source,
                identity,
                target,
                replace,
                &project.root,
                library,
            ),
        }
    }

    /// Settle a row `error`, its claim and place kept (ADR-0002).
    fn settle_error(&self, store: &SkillStore, row_id: &str, error: &str) -> Result<()> {
        match self {
            Scope::Global => {
                store.transition_skill_target(row_id, TargetTransition::SyncFailed { error })
            }
            Scope::Project(_) => {
                store.transition_assignment(row_id, AssignmentTransition::SyncFailed { error })
            }
        }
    }
}

/// A Deployment row of either table, as a move reads it.
#[derive(Debug, Clone)]
struct Row {
    table: RowTable,
    id: String,
    tool: String,
    /// The place it recorded, never one derived from the registry.
    target_path: String,
    mode: SyncMode,
    status: SyncStatus,
    last_error: Option<String>,
    synced_at: Option<i64>,
    content_hash: Option<String>,
}

impl Row {
    fn of_target(row: SkillTargetRecord) -> Self {
        Self {
            table: RowTable::Global,
            id: row.id,
            tool: row.tool,
            target_path: row.target_path,
            mode: row.mode,
            status: row.status,
            last_error: row.last_error,
            synced_at: row.synced_at,
            content_hash: row.content_hash,
        }
    }

    /// `None` for a row with no recorded place: the V13 backfill could not
    /// locate it, so there is no old place to move from (its name is not a
    /// folder name, or nothing knows its harness) and it is left as it is.
    fn of_assignment(row: ProjectSkillAssignmentRecord) -> Option<Self> {
        Some(Self {
            table: RowTable::Assignments,
            id: row.id,
            tool: row.tool,
            target_path: row.target_path?,
            mode: row.mode,
            status: row.status,
            last_error: row.last_error,
            synced_at: row.synced_at,
            content_hash: row.content_hash,
        })
    }

    /// Its claim on the path (`SkillTargetRecord::owns_artifact`).
    fn owns_artifact(&self) -> bool {
        self.synced_at.is_some()
    }

    /// What it recorded deploying there: the occupant check's evidence.
    fn deployed(&self, skill: &SkillRecord) -> Deployed {
        Deployed::recorded(
            self.owns_artifact(),
            Some(Path::new(&skill.central_path)),
            self.content_hash.as_deref(),
        )
    }

    /// Whether `row` refers to this row: its id in its table.
    fn is(&self, row: &RowRef) -> bool {
        match row {
            RowRef::GlobalTarget { id, .. } => self.table == RowTable::Global && self.id == *id,
            RowRef::Assignment { id, .. } => self.table == RowTable::Assignments && self.id == *id,
        }
    }
}

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------

/// Everything a run under one layout would do.
struct Plan {
    moves: Vec<Planned>,
    /// Projects whose folder is missing that hold a row placement would move:
    /// not planned, their rows left as recorded, reported once each.
    missing_projects: Vec<String>,
    /// Harness entries of the projects that are there to re-key, which no row
    /// carries: nothing else of the plan would count them.
    stale_tools: Vec<RekeyedHarness>,
}

/// One move as planned: the rows of one skill, in one scope, that land in one
/// folder.
struct Planned {
    scope: Scope,
    skill: SkillRecord,
    folder_key: &'static str,
    folder_path: PathBuf,
    mode: DeployMode,
    /// The skill's place in the folder (joined lexically for a refused name,
    /// for the report only).
    dest: PathBuf,
    /// The refusal of a name that is not one folder name.
    refused: Option<CommandError>,
    rows: Vec<Row>,
    cause: RedeployCause,
    /// The skill is off everywhere and a row still holds its artifact: a Disable
    /// that did not finish (ADR-0002). A run leaves it as recorded.
    blocked: bool,
}

/// Every move placement asks for under `settings`, global ones first, then
/// project by project. Each scope's layout is read once.
///
/// Which rows are asked about follows how each scope deploys. **Globally** only
/// to a detected harness, so a row that is not reachable
/// (`Placement::row_reachable` — a legacy row through its own harness, a folder
/// row through its folder, the own folder of a harness another one serves
/// included) stays as recorded. **In a project** to the harnesses
/// the operator configured, here or not (`core::project_sync` never asks), so
/// every row is planned: one held back would stay in the old folder while new
/// assignments go to the current one. **At either scope** a row under a retired
/// key waits until the harness it became is detected ([`waits_for_successor`]):
/// before that, only the old install can be reading it, where it is.
fn plan(
    store: &SkillStore,
    roots: &HostRoots,
    installed: &InstalledSet,
    settings: &PlacementSettings,
) -> Result<Plan> {
    let mut plan = Plan {
        moves: Vec::new(),
        missing_projects: Vec::new(),
        stale_tools: Vec::new(),
    };
    let layout = placement::place(PlacementScope::Global { roots, settings }, installed);
    let skills = store.list_skills()?;
    for skill in &skills {
        let rows = store
            .list_skill_targets(&skill.id)?
            .into_iter()
            .filter(|row| layout.row_reachable(&row.tool))
            .map(Row::of_target)
            .collect();
        plan.moves.extend(plan_rows(
            &Scope::Global,
            skill,
            store.skill_disabled_at(&skill.id)?.is_some(),
            |_| skill.name.clone(),
            rows,
            &layout,
        ));
    }
    for project in store.list_projects()? {
        let moves = plan_project(store, &project, &skills, installed)?;
        if project_ops::project_folder_exists(&project) {
            plan.moves.extend(moves);
            plan.stale_tools
                .extend(stale_project_tools(store, &project, installed)?);
        } else if !moves.is_empty() {
            plan.missing_projects.push(project.id);
        }
    }
    Ok(plan)
}

/// The moves of one project's assignments ([`plan`]), whether or not its folder
/// is there. The global settings have no say in them (`PlacementScope::Project`).
fn plan_project(
    store: &SkillStore,
    project: &ProjectRecord,
    skills: &[SkillRecord],
    installed: &InstalledSet,
) -> Result<Vec<Planned>> {
    let root = Path::new(&project.path);
    let scope = Scope::Project(ProjectScope {
        id: project.id.clone(),
        root: root.to_path_buf(),
    });
    let layout = placement::place(PlacementScope::Project(root), installed);
    let mut assignments = store.list_project_skill_assignments(&project.id)?;
    assignments.retain(|row| !waits_for_successor(&row.tool, installed));
    let mut moves = Vec::new();
    for skill in skills {
        let of_skill = || assignments.iter().filter(|row| row.skill_id == skill.id);
        // A move keeps the name the row was deployed under, never the
        // skill's current one: a rename is not this module's to apply.
        let name_of = |id: &str| {
            of_skill()
                .find(|row| row.id == id)
                .map(|row| row.skill_name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| skill.name.clone())
        };
        let rows = of_skill().cloned().filter_map(Row::of_assignment).collect();
        moves.extend(plan_rows(
            &scope,
            skill,
            store.skill_disabled_at(&skill.id)?.is_some(),
            name_of,
            rows,
            &layout,
        ));
    }
    Ok(moves)
}

/// What one project waits for a redeploy to settle ([`pending_in_project`]).
#[derive(Debug, Default)]
pub struct PendingInProject {
    /// Where the Deployments a redeploy would move into a folder are recorded, by
    /// `(skill id, folder key)`, while nothing of the skill is recorded in that
    /// folder. What the matrix marks, and what an assignment to the folder is told
    /// to move first. The path is the record's: nothing says a copy is there.
    pub places: HashMap<(String, String), String>,
    /// Its harness entries stored under a key its catalog lists no more.
    pub harnesses: HashMap<String, HarnessRekey>,
}

/// A harness entry stored under a key the project catalog lists no more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct HarnessRekey {
    /// The catalog entry it becomes.
    pub to: String,
    pub waits: RekeyWait,
}

/// What an entry's new key waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RekeyWait {
    /// A Deployment of it that a redeploy moves.
    Move,
    /// Nothing but the run that updates the record.
    Record,
    /// The harness it became, which is not detected: no run touches it
    /// ([`waits_for_successor`]).
    Successor,
    /// A Disable that did not finish, which holds the Deployment where it is.
    Disable,
}

/// What `project_id` waits for a redeploy to settle: what the project view marks.
/// Read-only, and the plan's own answer, so a surface never calls pending what
/// no run would do.
pub fn pending_in_project(
    store: &SkillStore,
    installed: &InstalledSet,
    project_id: &str,
) -> Result<PendingInProject> {
    let Some(project) = store.get_project_by_id(project_id)? else {
        return Ok(PendingInProject::default());
    };
    let moves = plan_project(store, &project, &store.list_skills()?, installed)?;
    let places = moves
        .iter()
        .filter(|planned| !planned.blocked)
        .filter_map(|planned| {
            // With one of its rows in place the skill is where the folder reads:
            // what another row still records elsewhere is the offer's to move.
            if planned.live().any(|row| planned.holds(row)) {
                return None;
            }
            let unmoved = planned.live().next()?;
            Some((
                (planned.skill.id.clone(), planned.folder_key.to_string()),
                unmoved.target_path.clone(),
            ))
        })
        .collect();
    let waits = |key: &str| {
        let of_key = |blocked: bool| {
            moves.iter().any(|planned| {
                planned.blocked == blocked
                    && planned
                        .live()
                        .any(|row| row.tool == key && (blocked || !planned.holds(row)))
            })
        };
        if waits_for_successor(key, installed) {
            RekeyWait::Successor
        } else if of_key(true) {
            RekeyWait::Disable
        } else if of_key(false) {
            RekeyWait::Move
        } else {
            RekeyWait::Record
        }
    };
    let harnesses = store
        .list_project_tools(&project.id)?
        .into_iter()
        .filter_map(|entry| {
            let to = project_entry_key(&entry.tool).to_string();
            (to != entry.tool).then(|| {
                let waits = waits(&entry.tool);
                (entry.tool, HarnessRekey { to, waits })
            })
        })
        .collect();
    Ok(PendingInProject { places, harnesses })
}

/// The moves of one skill's `rows` in one scope: grouped by the folder that
/// serves each row's harness (an unknown key has no placement and is left as it
/// is), keeping a group only when some row differs from its place there. The folder's own row survives,
/// else the first; `name_of` answers the name that row's place is under, and
/// `skill_disabled` whether the skill is off everywhere.
fn plan_rows(
    scope: &Scope,
    skill: &SkillRecord,
    skill_disabled: bool,
    name_of: impl Fn(&str) -> String,
    rows: Vec<Row>,
    layout: &Placement,
) -> Vec<Planned> {
    let mut groups: Vec<(&'static str, Vec<Row>)> = Vec::new();
    for row in rows {
        let Some(folder) = layout.folder_of(&row.tool) else {
            continue;
        };
        match groups.iter_mut().find(|(key, _)| *key == folder.key) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((folder.key, vec![row])),
        }
    }
    let mut planned = Vec::new();
    for (folder_key, rows) in groups {
        let Some(folder) = layout.folder(folder_key) else {
            continue;
        };
        let name = name_of(&survivor_of(folder_key, &rows).id);
        let (dest, refused) = match placement::deployment_path(&folder.path, &name) {
            Ok(dest) => (dest, None),
            Err(err) => (
                placement::refused_place(&err).unwrap_or_else(|| folder.path.clone()),
                Some(CommandError::from_anyhow(err)),
            ),
        };
        let placed =
            |row: &Row| Path::new(&row.target_path) == dest && mode_holds(folder.mode, row);
        if rows.iter().all(|row| row.tool == folder_key && placed(row)) {
            continue;
        }
        let cause = if rows.iter().all(placed) {
            RedeployCause::Migration
        } else {
            RedeployCause::Correction
        };
        planned.push(Planned {
            scope: scope.clone(),
            skill: skill.clone(),
            folder_key,
            folder_path: folder.path.clone(),
            mode: folder.mode,
            dest,
            refused,
            blocked: skill_disabled && rows.iter().any(Row::owns_artifact),
            rows,
            cause,
        });
    }
    planned
}

/// The row a move's other rows collapse into: the folder's own, else the first.
fn survivor_of<'r>(folder_key: &str, rows: &'r [Row]) -> &'r Row {
    rows.iter()
        .find(|row| row.tool == folder_key)
        .unwrap_or(&rows[0])
}

impl Planned {
    /// Whether an answer's scope, skill and folder name this move.
    fn is_named_by(&self, project_id: Option<&str>, skill_id: &str, folder_key: &str) -> bool {
        self.scope.project_id().as_deref() == project_id
            && self.skill.id == skill_id
            && self.folder_key == folder_key
    }

    /// Its rows with something deployed.
    fn live(&self) -> impl Iterator<Item = &Row> {
        self.rows
            .iter()
            .filter(|row| row.owns_artifact() && row.status != SyncStatus::Disabled)
    }

    /// Whether `row`'s artifact already is the new place (the record names it,
    /// or an aliased folder makes it physically the same entry) in its mode.
    fn holds(&self, row: &Row) -> bool {
        let at = Path::new(&row.target_path);
        (at == self.dest || same_entry(at, &self.dest)) && mode_holds(self.mode, row)
    }

    /// How this move claims its new place: as what it recorded there before (by
    /// this path, or the same entry under another), or anew. Where something is
    /// deployed, only a row that deployed it there vouches for it: one that owns
    /// nothing says nothing of what stands at its path. With nothing deployed
    /// nothing will be written or adopted, and a record already naming the place
    /// stays as it is.
    fn claims(&self) -> Touch {
        let nothing_deployed = self.live().next().is_none();
        let recorded = self
            .rows
            .iter()
            .filter(|row| nothing_deployed || self.live().any(|live| live.id == row.id))
            .any(|row| {
                let at = Path::new(&row.target_path);
                at == self.dest || same_entry(at, &self.dest)
            });
        if recorded {
            Touch::Recorded
        } else {
            Touch::New
        }
    }

    /// Whether carrying it out moves a Deployment, or only changes records.
    fn moves_on_disk(&self) -> bool {
        self.live().any(|row| !self.holds(row))
    }

    /// The identity of the question this move raises about the folder in its
    /// way: its scope, skill, folder and rows.
    fn question(&self) -> String {
        let mut rows: Vec<&str> = self.rows.iter().map(|row| row.id.as_str()).collect();
        rows.sort_unstable();
        let project = self.scope.project_id().unwrap_or_default();
        format!(
            "occupied\n{project}\n{}\n{}\n{}",
            self.skill.id,
            self.folder_key,
            rows.join("\n")
        )
    }
}

/// Whether a row's recorded mode is what its folder's mode asks for. Only a
/// copy-mode folder is strict: a link-mode folder's hybrid deploy may itself
/// land on a copy (junction / copy fallback), so a recorded copy there is
/// already its answer. A row that owns nothing has nothing deployed to judge.
fn mode_holds(mode: DeployMode, row: &Row) -> bool {
    !(mode == DeployMode::Copy && row.owns_artifact() && row.mode != SyncMode::Copy)
}

// ---------------------------------------------------------------------------
// Executing one move
// ---------------------------------------------------------------------------

struct Ctx<'a> {
    store: &'a SkillStore,
    roots: &'a HostRoots,
    central_dir: &'a Path,
    installed: &'a InstalledSet,
    now: i64,
}

/// A journal entry's state (`RedeployJournalRecord::state`): an old
/// artifact's removal is owed (`pending`); an edited copy awaits its answer
/// (`edited`); a folder the operator answered Overwrite for, set aside, is
/// owed its removal under that answer (`overwritten`); a staged replacement
/// is in progress (`replacing`, `replacing_answered` — [`staged_replace`]).
const STATE_PENDING: &str = "pending";
const STATE_EDITED: &str = "edited";
const STATE_OVERWRITTEN: &str = "overwritten";
const STATE_REPLACING: &str = "replacing";
const STATE_REPLACING_ANSWERED: &str = "replacing_answered";

fn execute(
    ctx: &Ctx<'_>,
    planned: &Planned,
    answers: &[RedeployAnswer],
    report: &mut RedeployReport,
) -> Result<RedeployMove> {
    let store = ctx.store;
    let skill = &planned.skill;
    let mut moved = RedeployMove {
        project_id: planned.scope.project_id(),
        skill_id: skill.id.clone(),
        skill_name: skill.name.clone(),
        folder_key: planned.folder_key.to_string(),
        path: planned.dest.to_string_lossy().into_owned(),
        cause: planned.cause,
        rows: planned
            .rows
            .iter()
            .map(|row| MovedRow {
                id: row.id.clone(),
                tool: row.tool.clone(),
                from: row.target_path.clone(),
                entry_id: None,
            })
            .collect(),
        status: RedeployStatus::Unchanged,
        identity: None,
        overwritten: false,
    };
    if let Some(refused) = &planned.refused {
        moved.status = RedeployStatus::Failed {
            error: refused.clone(),
        };
        return Ok(moved);
    }

    let live: Vec<&Row> = planned.live().collect();
    // A skill off everywhere whose Disable left an artifact (its rows kept
    // `error`, ADR-0002): nothing is written for it and nothing re-recorded,
    // or the artifact would lose its row. Finishing the Disable or Enable
    // settles it; the move stays pending.
    if planned.blocked {
        moved.status = RedeployStatus::Skipped {
            reason: RedeploySkip::DisableUnfinished,
        };
        return Ok(moved);
    }
    // The place this move is about to claim for a row, whatever it goes on to do
    // there (write, adopt, re-record): never one of the operator's sources.
    if let Some(source) = touches_local_source(
        ctx.store,
        ctx.roots,
        library_of(skill),
        &planned.dest,
        planned.claims(),
    )? {
        settle_missing_old(
            ctx,
            &planned.scope,
            &live,
            "the redeploy could not deploy it at its new place",
        )?;
        moved.status = RedeployStatus::Failed {
            error: CommandError::from(
                source.refusal(&planned.dest, DestinationRefusal::LocalSource),
            ),
        };
        return Ok(moved);
    }
    let survivor = survivor_of(planned.folder_key, &planned.rows);
    let absorbed: Vec<&str> = planned
        .rows
        .iter()
        .filter(|row| row.id != survivor.id)
        .map(|row| row.id.as_str())
        .collect();
    let dest = planned.dest.to_string_lossy().into_owned();

    if live.is_empty() {
        // Nothing deployed: re-record at the new place, nothing written.
        let all_disabled = planned
            .rows
            .iter()
            .all(|row| row.status == SyncStatus::Disabled);
        let state = if all_disabled {
            survivor
        } else {
            planned
                .rows
                .iter()
                .find(|row| row.status != SyncStatus::Disabled)
                .unwrap_or(survivor)
        };
        store.switch_redeployed_rows(
            planned.scope.table(),
            &survivor.id,
            SwitchedRow {
                tool: planned.folder_key,
                target_path: &dest,
                mode: planned.mode.first_attempt(),
                status: state.status,
                last_error: state.last_error.as_deref(),
                synced_at: None,
                content_hash: None,
            },
            &absorbed,
            &[],
            &[],
        )?;
        if !all_disabled {
            note_lost_disables(planned, report);
        }
        moved.status = RedeployStatus::Skipped {
            reason: if all_disabled {
                RedeploySkip::Disabled
            } else {
                RedeploySkip::NotDeployed
            },
        };
        return Ok(moved);
    }

    // The operator's answer for this move, if it is about this move: it must
    // name exactly the rows the ask's report listed, and the place it showed.
    // Anything else is a stale answer, refused with nothing touched.
    let answer = answers.iter().find_map(|answer| match answer {
        RedeployAnswer::Occupied {
            project_id,
            skill_id,
            folder_key,
            row_ids,
            path,
            identity,
            decision,
        } if planned.is_named_by(project_id.as_deref(), skill_id, folder_key) => {
            Some((row_ids, path.as_str(), identity.as_deref(), *decision))
        }
        _ => None,
    });
    if let Some((row_ids, asked, ..)) = answer {
        if Path::new(asked) != planned.dest || !same_rows(row_ids, &planned.rows) {
            moved.status = RedeployStatus::Failed {
                error: if Path::new(asked) != planned.dest {
                    CommandError::from(SignalError::NotFound {
                        kind: "target".to_string(),
                        id: asked.to_string(),
                    })
                } else {
                    stale_answer(&row_ids.join(","))
                },
            };
            return Ok(moved);
        }
    }
    if matches!(answer, Some((.., OverrideDecision::Keep))) {
        // The kept move never reaches its old copies: an edited one is still
        // to be decided, whatever this run's answers said about it.
        ask_ahead(ctx, planned, &live, report)?;
        settle_missing_old(
            ctx,
            &planned.scope,
            &live,
            "the operator kept the folder at its new place",
        )?;
        moved.status = RedeployStatus::Kept {
            reason: RedeployKept::Declined,
        };
        return Ok(moved);
    }

    // Every live artifact already is the new place, in its mode
    // (`Planned::holds`): only the record changes. Nothing is written or removed, and
    // the folder's row keeps what the artifact's own row recorded about it.
    if !planned.moves_on_disk() {
        let recorded = live
            .iter()
            .find(|row| row.status != SyncStatus::Synced)
            .or_else(|| {
                live.iter()
                    .find(|row| Path::new(&row.target_path) == planned.dest)
            })
            .unwrap_or(&live[0]);
        store.switch_redeployed_rows(
            planned.scope.table(),
            &survivor.id,
            SwitchedRow {
                tool: planned.folder_key,
                target_path: &dest,
                mode: recorded.mode,
                status: recorded.status,
                last_error: recorded.last_error.as_deref(),
                synced_at: recorded.synced_at,
                content_hash: recorded.content_hash.as_deref(),
            },
            &absorbed,
            &[],
            &[],
        )?;
        note_lost_disables(planned, report);
        moved.status = RedeployStatus::Unchanged;
        return Ok(moved);
    }

    // An Overwrite applies only to what its question showed: named by the
    // token issued for it, and still there right before the swap (`deploy`).
    // Without the token it is refused, and the move goes on unanswered: what is
    // in the way is asked about afresh.
    let question = planned.question();
    let overwrite = answer.map(|(_, asked, identity, _)| {
        let shown = shown_copies::shown(identity, &question, asked);
        if shown.is_none() {
            report
                .refused_answers
                .push(refused(moved.project_id.clone(), asked, &question));
        }
        shown
    });
    let answered = overwrite.is_some();
    let overwrite = overwrite.flatten();

    // The new place and a live Deployment must not nest (an aliased folder
    // can put one inside the other): writing there would change that
    // Deployment, and removing the old one later would take the new one with
    // it. Refused before anything is touched; the move stays pending.
    if let Some(blocking) = overlapping_deployment(ctx, &planned.dest)? {
        moved.status = RedeployStatus::Failed {
            error: CommandError::from(
                blocking.refusal(&planned.dest, DestinationRefusal::OverlapsDeployment),
            ),
        };
        return Ok(moved);
    }

    // 1. Deploy at the new place.
    let Some(capability) = capability_entry(planned.scope.kind(), planned.folder_key) else {
        moved.status = RedeployStatus::Failed {
            error: CommandError::from(SignalError::UnknownTool {
                tool: planned.folder_key.to_string(),
            }),
        };
        return Ok(moved);
    };
    let deployment = match deploy(ctx, planned, &survivor.id, capability, overwrite.as_ref()) {
        Ok(deployment) => deployment,
        Err(err) => {
            let error = match err
                .chain()
                .find_map(|cause| cause.downcast_ref::<TargetExistsError>())
            {
                Some(exists) => CommandError::TargetExists {
                    path: dest.clone(),
                    modified_at: exists.occupant.modified_at,
                    same_content: exists.occupant.same_content,
                    owner: exists.occupant.owner.clone(),
                },
                None => CommandError::from_anyhow(err),
            };
            // Truthful status (audit 3 F14): a row whose old artifact is gone
            // and that could not be deployed at its new place is not
            // `synced` anywhere — whether the ask is still to come or not.
            // A folder in the way is asked now; so is every edited old copy
            // the answered move would meet, in the same ask (Sol 104). An
            // Overwrite that could not be carried out leaves them to decide.
            let asks = matches!(error, CommandError::TargetExists { .. });
            if asks || answered {
                ask_ahead(ctx, planned, &live, report)?;
            }
            if asks {
                // What the answer was about is not there any more.
                if overwrite.is_some() {
                    report.refused_answers.push(refused(
                        moved.project_id.clone(),
                        &dest,
                        &question,
                    ));
                }
                moved.identity = shown_copies::issue(&question, &planned.dest);
            }
            settle_missing_old(
                ctx,
                &planned.scope,
                &live,
                "the redeploy could not deploy it at its new place",
            )?;
            moved.status = RedeployStatus::Failed { error };
            return Ok(moved);
        }
    };

    // 2. Switch the rows and journal the old artifacts, in one transaction.
    let new_entry = match JournaledEntry::of(&planned.dest)? {
        Some(entry) => entry,
        None => anyhow::bail!(
            "redeploy: {:?} is gone right after its deploy",
            planned.dest
        ),
    };
    let mut journal: Vec<RedeployJournalRecord> = deployment.set_aside.into_iter().collect();
    // Which moved row each journal entry is for: what an answer asked ahead
    // names, and what the report associates a later settlement by.
    let mut entry_rows: Vec<(String, String)> = Vec::new();
    for row in &live {
        let old = Path::new(&row.target_path);
        if old == planned.dest {
            continue;
        }
        let entry_id = Uuid::new_v4().to_string();
        match JournaledEntry::of(old)? {
            Some(id) if id.id != new_entry.id => {
                // An answer given ahead is about the folder its ask showed:
                // that one is journaled, so another folder there since is
                // settled as `Replaced`, never removed under the answer.
                let id = ahead_answer(answers, planned, &row.id, &row.target_path)
                    .map_or(id, |(shown, _)| shown.entry);
                entry_rows.push((entry_id.clone(), row.id.clone()));
                journal.push(RedeployJournalRecord {
                    id: entry_id,
                    row_id: survivor.id.clone(),
                    skill_id: skill.id.clone(),
                    tool: row.tool.clone(),
                    old_path: row.target_path.clone(),
                    old_entry: serde_json::to_string(&id)?,
                    old_content_hash: row.content_hash.clone(),
                    new_path: dest.clone(),
                    new_entry: serde_json::to_string(&new_entry)?,
                    state: STATE_PENDING.to_string(),
                    created_at: ctx.now,
                    project_id: planned.scope.project_id(),
                });
            }
            // Gone already, or physically the new place itself.
            _ => {}
        }
    }
    #[cfg(test)]
    test_seams::before_switch();
    let finished: Vec<&str> = deployment.replacing.iter().map(String::as_str).collect();
    store.switch_redeployed_rows(
        planned.scope.table(),
        &survivor.id,
        SwitchedRow {
            tool: planned.folder_key,
            target_path: &dest,
            mode: deployment.mode,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(ctx.now),
            content_hash: deployment.content_hash.as_deref(),
        },
        &absorbed,
        &finished,
        &journal,
    )?;
    note_lost_disables(planned, report);
    #[cfg(test)]
    test_seams::after_switch();

    // 3. Remove the old artifacts that are provably ours.
    // An old artifact stays when it is an edited copy (asked, or left by the
    // answer) or anything not provably ours.
    let mut left_old: Option<bool> = None;
    for entry in &journal {
        let row_id = entry_rows
            .iter()
            .find(|(entry_id, _)| *entry_id == entry.id)
            .map(|(_, row_id)| row_id.as_str());
        let answer =
            row_id.and_then(|row_id| ahead_answer(answers, planned, row_id, &entry.old_path));
        let settled = settle_answered(ctx, entry, answer, report)?;
        let stays = match &settled {
            Settled::Awaiting => Some(true),
            Settled::Left { reason, .. } => Some(*reason == RedeployLeftReason::Edited),
            Settled::Unfinished | Settled::Waiting(_) => Some(false),
            Settled::Finished | Settled::Retained { .. } => None,
        };
        if let Some(edited) = stays {
            left_old = Some(left_old.unwrap_or(false) || edited);
        }
        let still_owed = matches!(
            settled,
            Settled::Awaiting | Settled::Unfinished | Settled::Waiting(_)
        );
        if let (true, Some(row_id)) = (still_owed, row_id) {
            if let Some(row) = moved.rows.iter_mut().find(|row| row.id == row_id) {
                row.entry_id = Some(entry.id.clone());
            }
        }
        record_settled(ctx, entry, settled, report)?;
    }
    moved.overwritten = deployment.overwritten;
    moved.status = match left_old {
        Some(edited) => RedeployStatus::LeftOld { edited },
        None if deployment.adopted => RedeployStatus::Adopted,
        None => RedeployStatus::Moved,
    };
    Ok(moved)
}

/// Whether an answer's `row_ids` are exactly the move's rows (in any order).
fn same_rows(row_ids: &[String], rows: &[Row]) -> bool {
    row_ids.len() == rows.len() && rows.iter().all(|row| row_ids.contains(&row.id))
}

/// What step 1 left at the new place, for the switch.
struct Deployment {
    mode: SyncMode,
    /// The Content identity deployed there (a copy).
    content_hash: Option<String>,
    /// Ours or identical content was already there and is recorded as it is.
    adopted: bool,
    /// A staged replacement's journal entry, which the switch drops.
    replacing: Option<String>,
    /// The occupant a staged replacement set aside: an old artifact the
    /// switch journals for removal.
    set_aside: Option<RedeployJournalRecord>,
    /// The operator's Overwrite replaced a folder that was not ours.
    overwritten: bool,
}

/// What occupies the new place, judged for the deploy (ADR-0007).
enum Judged {
    /// What this move would deploy, or what its own row recorded there: kept
    /// and recorded as it is, never removed and re-created.
    Acceptable {
        mode: SyncMode,
        content_hash: Option<String>,
    },
    /// Ours, in the wrong mode (a link where the folder takes copies): a
    /// genuine replacement, staged.
    Ours,
    /// Not provably ours: the overwrite ask decides.
    Foreign,
}

/// Step 1, the deploy at the new place. Nothing there: a first write. An
/// acceptable occupant (ours, or identical content) is adopted as it is. A
/// replacement — ours in the wrong mode, or a folder the operator answered
/// Overwrite for (`overwrite`: what the question showed, still there now) — is
/// staged ([`staged_replace`]). Anything else is the typed `TARGET_EXISTS` for
/// the ask.
///
/// Two things are never taken, whatever they hold and whatever was answered: an
/// entry of a folder a skill was added from ([`touches_local_source`]: the place
/// was refused before this when it is new; before any write, the first as much as
/// a staged one, it is asked again as a new entry, which is what a write makes),
/// and a live Deployment another row records ([`recorded_by_other`]),
/// not replaced (adopting writes nothing there). Refused before the ask, so no
/// answer is raised that could not be carried out.
fn deploy(
    ctx: &Ctx<'_>,
    planned: &Planned,
    survivor: &str,
    capability: &ToolAdapter,
    overwrite: Option<&ShownCopy>,
) -> Result<Deployment> {
    let store = ctx.store;
    let skill = &planned.skill;
    let identity = || Source::Managed {
        store,
        skill_id: &skill.id,
    };
    let managed = [planned.folder_path.clone()];
    let library = ProtectedLibrary::new(store, ctx.central_dir);
    // Admitted like any write — never into the Library, only inside the
    // folder managed for it — before anything is written, replaced or
    // adopted (an adopted Library copy would be recorded as a Deployment).
    sync_engine::admit_destination(&planned.dest, &Replace::never().within(&managed), &library)?;
    let copy_hash = |mode: SyncMode| {
        mode.can_drift()
            .then(|| content_identity::read(identity()))
            .flatten()
    };
    let Some(occupant) = JournaledEntry::of(&planned.dest)? else {
        refuse_writing_in_a_source(ctx, planned)?;
        let outcome = planned.scope.sync(
            capability,
            Path::new(&skill.central_path),
            identity(),
            &planned.dest,
            Replace::never().within(&managed),
            &library,
        )?;
        return Ok(Deployment {
            mode: outcome.mode_used,
            content_hash: copy_hash(outcome.mode_used),
            adopted: false,
            replacing: None,
            set_aside: None,
            overwritten: false,
        });
    };
    let at_dest: Vec<&Row> = planned
        .rows
        .iter()
        .filter(|row| {
            row.owns_artifact()
                && (Path::new(&row.target_path) == planned.dest
                    || same_entry(Path::new(&row.target_path), &planned.dest))
        })
        .collect();
    let judged = judge_occupant(ctx, planned, &at_dest, occupant)?;
    if !matches!(judged, Judged::Acceptable { .. }) {
        refuse_writing_in_a_source(ctx, planned)?;
        if let Some(other) = recorded_by_other(ctx, planned, occupant)? {
            anyhow::bail!(other.refusal(&planned.dest, DestinationRefusal::UsedByDeployment));
        }
    }
    let (shown, evidence_hash) = match judged {
        Judged::Acceptable { mode, content_hash } => {
            return Ok(Deployment {
                mode,
                content_hash,
                adopted: true,
                replacing: None,
                set_aside: None,
                overwritten: false,
            })
        }
        Judged::Ours => (
            None,
            at_dest.iter().find_map(|row| row.content_hash.clone()),
        ),
        Judged::Foreign => match overwrite.filter(|shown| shown.still_there()) {
            Some(shown) => (Some(shown), Some(shown.content.clone())),
            None => anyhow::bail!(TargetExistsError {
                target: planned.dest.clone(),
                occupant: Occupant::observe(identity(), &planned.dest, Some(store)),
            }),
        },
    };
    let staged = staged_replace(
        ctx,
        planned,
        survivor,
        capability,
        occupant,
        Authority {
            shown,
            evidence_hash,
        },
        &managed,
        &library,
    )?;
    Ok(Deployment {
        mode: staged.mode,
        content_hash: copy_hash(staged.mode),
        adopted: false,
        replacing: Some(staged.replacing),
        set_aside: Some(staged.set_aside),
        overwritten: shown.is_some(),
    })
}

/// Judge the occupant of the new place, now: a link resolving to the skill's
/// Library copy is acceptable where links are deployed (ours, in the wrong
/// mode where copies are); a real folder is acceptable when its content is
/// the Library's, or what a row of this move recorded deploying there. Any
/// other entry, or one the check cannot read, is foreign.
fn judge_occupant(
    ctx: &Ctx<'_>,
    planned: &Planned,
    at_dest: &[&Row],
    occupant: JournaledEntry,
) -> Result<Judged> {
    let skill = &planned.skill;
    let dest = &planned.dest;
    let ours = |deployed: &Deployed| match ownership::check(dest, deployed) {
        Ok(occupancy) => occupancy == Occupancy::Ours,
        Err(err) => {
            log::warn!("[redeploy] occupant of {:?} not verified: {err:#}", dest);
            false
        }
    };
    if occupant.link {
        let library_link = Deployed::recorded(true, Some(Path::new(&skill.central_path)), None);
        if !ours(&library_link) {
            return Ok(Judged::Foreign);
        }
        if planned.mode == DeployMode::Copy {
            return Ok(Judged::Ours);
        }
        let mode = at_dest
            .iter()
            .map(|row| row.mode)
            .find(|mode| matches!(mode, SyncMode::Symlink | SyncMode::Junction))
            .unwrap_or(SyncMode::Symlink);
        return Ok(Judged::Acceptable {
            mode,
            content_hash: None,
        });
    }
    if !std::fs::symlink_metadata(dest).is_ok_and(|meta| meta.is_dir()) {
        return Ok(Judged::Foreign);
    }
    let identity = Source::Managed {
        store: ctx.store,
        skill_id: &skill.id,
    };
    if content_identity::same_content(identity, dest) {
        return Ok(Judged::Acceptable {
            mode: SyncMode::Copy,
            content_hash: content_identity::read(Source::Managed {
                store: ctx.store,
                skill_id: &skill.id,
            }),
        });
    }
    for row in at_dest {
        if ours(&row.deployed(skill)) {
            return Ok(Judged::Acceptable {
                mode: SyncMode::Copy,
                content_hash: row.content_hash.clone(),
            });
        }
    }
    Ok(Judged::Foreign)
}

/// The live Deployment, if any, that the new place `dest` would nest with:
/// a recorded artifact (any skill, either scope) that is a real folder `dest`
/// lies inside, or one whose parent chain runs through the real folder at
/// `dest`. An artifact physically at `dest` is the destination itself, never
/// a nesting. One that cannot be read counts as nesting (refused, never
/// guessed).
fn overlapping_deployment(ctx: &Ctx<'_>, dest: &Path) -> Result<Option<Blocking>> {
    let Some(parent) = dest.parent() else {
        return Ok(None);
    };
    // Where the new place is; not knowing refuses (never guessed).
    let placed = (|| -> Result<_> {
        let dest_dir = if real_dir(dest) {
            Some(Place::of(dest)?)
        } else {
            None
        };
        Ok((Place::of(parent)?, EntryId::of(dest)?, dest_dir))
    })();
    let Ok((into, dest_id, dest_dir)) = placed else {
        return Ok(Some(Blocking::Unread(dest.to_path_buf())));
    };
    for path in recorded_target_paths(ctx.store, ctx.roots)? {
        if path == dest {
            continue;
        }
        let id = match EntryId::of(&path) {
            Ok(Some(id)) => id,
            Ok(None) => continue,
            Err(_) => return Ok(Some(Blocking::Unread(path))),
        };
        if Some(id) == dest_id {
            continue;
        }
        let nests = (|| -> Result<bool> {
            if real_dir(&path) && into.within(&Place::of(&path)?) {
                return Ok(true);
            }
            Ok(match (&dest_dir, path.parent()) {
                (Some(dest_dir), Some(parent)) => Place::of(parent)?.within(dest_dir),
                _ => false,
            })
        })();
        match nests {
            Ok(false) => {}
            Ok(true) => return Ok(Some(Blocking::Known(path))),
            Err(_) => return Ok(Some(Blocking::Unread(path))),
        }
    }
    Ok(None)
}

/// Whether `path` names a real folder (not a link, not a file).
fn real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

// ---------------------------------------------------------------------------
// A staged replacement
// ---------------------------------------------------------------------------

/// Why a staged replacement may remove the occupant it sets aside.
struct Authority<'a> {
    /// The operator answered Overwrite for what this showed.
    shown: Option<&'a ShownCopy>,
    /// What it must still hold when it is removed, journaled with it: what the
    /// question showed (`ShownCopy::content`), or — ours — what the move's row
    /// recorded deploying there (evidence beside the Library link).
    evidence_hash: Option<String>,
}

struct Staged {
    mode: SyncMode,
    replacing: String,
    set_aside: RedeployJournalRecord,
}

const STAGE_PREFIX: &str = ".skills-hub-redeploy-";
const STAGE_NEW: &str = ".new";

/// Replace the occupant at the new place so that an interruption at any
/// step is finished from the journal, never leaving the skill missing:
///
/// 1. admit the occupant's removal (the Library, the managed folder, mounts)
///    before anything is written;
/// 2. deploy the skill beside it, at a staged sibling
///    (`.skills-hub-redeploy-<id>.new`);
/// 3. journal the replacement (`replacing`): the occupant and the staged
///    artifact, by path and physical identity;
/// 4. swap them in one atomic exchange (`no_replace::HeldDir::exchange`),
///    the occupant checked to still be the one judged right before: the new
///    place is never empty, and the occupant lands at the staged name;
/// 5. the switch (the caller) drops the `replacing` entry and journals the
///    occupant, now at the staged name, as an old artifact, removed like any
///    other.
///
/// Where the OS or file system offers no exchange (Windows always; SMB,
/// exFAT, …) the occupant is never touched: what was staged is undone, its
/// journal entry dropped, and the move fails with `DESTINATION_REFUSED`
/// (`cannotReplaceSafely`), still pending until the operator moves the
/// folder aside. Two renames would leave the new place empty between them,
/// and no proof that another Deployment keeps serving meanwhile has held
/// (round 20 t10 review, findings 7–12 and the round 4 disposition).
///
/// A failure before the swap undoes what was staged; what an interruption
/// leaves, the journal finish completes ([`settle_replacing`]).
#[allow(clippy::too_many_arguments)]
fn staged_replace(
    ctx: &Ctx<'_>,
    planned: &Planned,
    survivor: &str,
    capability: &ToolAdapter,
    occupant: JournaledEntry,
    authority: Authority<'_>,
    managed: &[PathBuf],
    library: &ProtectedLibrary<'_>,
) -> Result<Staged> {
    let store = ctx.store;
    let answered = authority.shown.is_some();
    let skill = &planned.skill;
    let dest = &planned.dest;
    let central = Path::new(&skill.central_path);
    let (Some(folder), Some(name)) = (dest.parent(), dest.file_name()) else {
        anyhow::bail!("redeploy: {:?} names no entry", dest);
    };
    let id = Uuid::new_v4().to_string();
    let stage_name = format!("{STAGE_PREFIX}{id}{STAGE_NEW}");
    let stage = folder.join(&stage_name);

    // 1. The occupant could be removed at all.
    removal_fence::admit(
        dest,
        &Fence::new(library)
            .sparing(central)
            .claiming(Claim::Within(managed)),
    )?;
    // 2. Stage the new artifact.
    let discard_stage = || {
        if let Err(err) = remove_ours(ctx, skill, &stage, managed, SupersededAuthority::Answered) {
            log::warn!("[redeploy] could not discard {:?}: {err:#}", stage);
        }
    };
    let outcome = match planned.scope.sync(
        capability,
        central,
        Source::Managed {
            store,
            skill_id: &skill.id,
        },
        &stage,
        Replace::never().within(managed),
        library,
    ) {
        Ok(outcome) => outcome,
        Err(err) => {
            discard_stage();
            return Err(err);
        }
    };
    let Some(staged) = JournaledEntry::of(&stage)? else {
        anyhow::bail!("redeploy: {:?} is gone right after its deploy", stage);
    };
    // 3. Journal the replacement before the occupant moves.
    let record = RedeployJournalRecord {
        id: id.clone(),
        row_id: survivor.to_string(),
        skill_id: skill.id.clone(),
        tool: planned.folder_key.to_string(),
        old_path: dest.to_string_lossy().into_owned(),
        old_entry: serde_json::to_string(&occupant)?,
        old_content_hash: authority.evidence_hash.clone(),
        new_path: stage.to_string_lossy().into_owned(),
        new_entry: serde_json::to_string(&staged)?,
        state: if answered {
            STATE_REPLACING_ANSWERED
        } else {
            STATE_REPLACING
        }
        .to_string(),
        created_at: ctx.now,
        project_id: planned.scope.project_id(),
    };
    if let Err(err) = store.insert_redeploy_journal_entry(&record) {
        discard_stage();
        return Err(err);
    }
    let undo = |err: anyhow::Error| -> Result<Staged> {
        discard_stage();
        store.delete_redeploy_journal_entry(&id)?;
        Err(err)
    };
    #[cfg(test)]
    test_seams::before_swap();
    // 4. The occupant is still the one judged, holding what was shown; swap
    // the new one in.
    let unchanged = JournaledEntry::of(dest)? == Some(occupant)
        && authority.shown.is_none_or(ShownCopy::still_there);
    if !unchanged {
        return undo(anyhow::anyhow!(TargetExistsError {
            target: dest.clone(),
            occupant: Occupant::observe(
                Source::Managed {
                    store,
                    skill_id: &skill.id,
                },
                dest,
                Some(store),
            ),
        }));
    }
    let held = match HeldDir::open(folder) {
        Ok(held) => held,
        Err(err) => return undo(err.into()),
    };
    #[cfg(test)]
    let exchanged = if test_seams::no_exchange() {
        Err(ExchangeError::Unsupported)
    } else {
        held.exchange(name, stage_name.as_ref())
    };
    #[cfg(not(test))]
    let exchanged = held.exchange(name, stage_name.as_ref());
    match exchanged {
        Ok(()) => {}
        Err(ExchangeError::Failed(err)) => {
            return undo(anyhow::Error::new(err).context(format!("redeploy: swap at {:?}", dest)))
        }
        // No exchange: the occupant is not touched.
        Err(ExchangeError::Unsupported) => return undo(cannot_replace_safely(dest)),
    }
    #[cfg(test)]
    test_seams::after_swap();
    Ok(Staged {
        mode: outcome.mode_used,
        replacing: id,
        set_aside: RedeployJournalRecord {
            id: Uuid::new_v4().to_string(),
            row_id: survivor.to_string(),
            skill_id: skill.id.clone(),
            tool: planned.folder_key.to_string(),
            old_path: stage.to_string_lossy().into_owned(),
            old_entry: serde_json::to_string(&occupant)?,
            old_content_hash: authority.evidence_hash,
            new_path: dest.to_string_lossy().into_owned(),
            new_entry: serde_json::to_string(&staged)?,
            state: if answered {
                STATE_OVERWRITTEN
            } else {
                STATE_PENDING
            }
            .to_string(),
            created_at: ctx.now,
            project_id: planned.scope.project_id(),
        },
    })
}

/// What keeps the new place from being written: a recorded Deployment known to
/// be in the way, or something that could not be read to tell.
enum Blocking {
    Known(PathBuf),
    Unread(PathBuf),
    /// `skill`'s local source, recorded by a path (`recorded`) that is not
    /// absolute: where it is cannot be established.
    Unlocated {
        recorded: String,
        skill: String,
    },
}

impl Blocking {
    /// The refusal to take `dest`: for `known` when it is, else saying that it
    /// could not be checked.
    fn refusal(&self, dest: &Path, known: DestinationRefusal) -> SignalError {
        match self {
            Blocking::Known(path) => refuse_place(dest, path, known),
            Blocking::Unread(path) => refuse_place(dest, path, DestinationRefusal::UseUnknown),
            Blocking::Unlocated { recorded, skill } => SignalError::DestinationRefused {
                path: dest.to_string_lossy().into_owned(),
                resolved: recorded.clone(),
                reason: DestinationRefusal::UseUnknown,
                relative_source_of: Some(skill.clone()),
            },
        }
    }
}

/// The refusal to take the place `dest`, naming what is in the way.
fn refuse_place(dest: &Path, resolved: &Path, reason: DestinationRefusal) -> SignalError {
    SignalError::DestinationRefused {
        path: dest.to_string_lossy().into_owned(),
        resolved: resolved.to_string_lossy().into_owned(),
        reason,
        relative_source_of: None,
    }
}

/// What a redeploy is about to do with an entry, for [`touches_local_source`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Touch {
    /// Claim it, write it or stage beside it: an entry no row of the move has
    /// recorded.
    New,
    /// Claim again, or remove, what a row recorded before this run.
    Recorded,
}

/// The local source (any skill's) the entry at `entry` belongs to, or is, when
/// that forbids `touch`: no entry a redeploy claims, writes, stages or removes
/// may be, hold, or lie in, a folder the operator added a skill from. The one
/// check of that rule, asked at one place per kind of action:
///
/// - claiming a place for a row, before anything else is done with it: a first
///   write, an adoption, a replacement, a row re-recorded or collapsed
///   ([`execute`]);
/// - writing, at the moment of it, the stage beside an occupant included: always
///   as [`Touch::New`] ([`refuse_writing_in_a_source`]);
/// - removing, whatever asks for it ([`remove_ours`]), and asking ahead about
///   what could then not be removed ([`edited_ahead`]), both through
///   [`source_keeps`].
///
/// An entry **is** the source when resolving the recorded source passes through
/// it ([`resolves_through`]: the folder itself, or a link its path goes by, even
/// one that leads nowhere now). It **holds** it when the folder there, or the one
/// a link there leads to, contains it. It **lies in** it when the folder the entry
/// is in does, wherever the entry itself leads, or when a link there leads into it
/// — except a link to `library`, the moving skill's own Library copy, which is no
/// folder of the operator's even in a source that holds the Library. Lying in a larger source forbids only [`Touch::New`]: a
/// Deployment recorded there before the run stays ours.
///
/// Every comparison is physical: aliases and, on a volume that ignores it, case
/// make no difference, and everything is placed from one observation in which a
/// failed read is never absence ([`Place::observed`]). A source that is gone
/// matches only through the folders still around it (BACKLOG #133). One that
/// cannot be placed, or an entry that cannot, is [`Blocking::Unread`], and one
/// whose recorded path is not absolute is [`Blocking::Unlocated`] wherever it leads
/// now ([`LocalSource::unlocated`]): it can forbid `touch`, never clear it. Both
/// only when no source is known to forbid it.
fn touches_local_source(
    store: &SkillStore,
    roots: &HostRoots,
    library: &Path,
    entry: &Path,
    touch: Touch,
) -> Result<Option<Blocking>> {
    let sources = local_sources(store, roots)?;
    if sources.is_empty() {
        return Ok(None);
    }
    let placed = (|| -> Result<_> {
        let there = JournaledEntry::of(entry)?;
        // Where the entry is, and where a link there leads, matter to a claim
        // alone.
        let claiming = touch == Touch::New;
        let folder = entry
            .parent()
            .filter(|_| claiming)
            .map(Place::observed)
            .transpose()?;
        let leads_to = match there {
            Some(there) if there.link => {
                if claiming {
                    let to = Place::observed(entry)?;
                    let library = Place::observed(library)?;
                    (!to.same(&library)).then_some(to)
                } else {
                    None
                }
            }
            Some(_) => Some(Place::observed(entry)?),
            None => None,
        };
        Ok((there, folder, leads_to))
    })();
    let Ok((there, folder, leads_to)) = placed else {
        return Ok(Some(Blocking::Unread(entry.to_path_buf())));
    };
    let mut unread = None;
    for source in sources {
        let forbids = (|| -> Result<bool> {
            let place = source.placed()?;
            let is = match there {
                Some(there) => resolves_through(&source.path, there.id)?,
                None => false,
            };
            let holds = leads_to.as_ref().is_some_and(|entry| place.within(entry));
            let lies_in =
                touch == Touch::New && folder.iter().chain(&leads_to).any(|at| at.within(&place));
            Ok(is || holds || lies_in)
        })();
        match forbids {
            Ok(true) => return Ok(Some(Blocking::Known(source.path))),
            Ok(false) if source.unlocated.is_none() => {}
            Ok(false) | Err(_) => {
                unread = unread.or(Some(match source.unlocated {
                    Some(skill) => Blocking::Unlocated {
                        recorded: source.recorded,
                        skill,
                    },
                    None => Blocking::Unread(source.path),
                }))
            }
        }
    }
    Ok(unread)
}

/// Refuse the write `planned` is about to make at its new place, or beside it,
/// when a local source forbids it ([`touches_local_source`]).
fn refuse_writing_in_a_source(ctx: &Ctx<'_>, planned: &Planned) -> Result<()> {
    refuse_taking_a_source(
        ctx.store,
        ctx.roots,
        library_of(&planned.skill),
        &planned.dest,
        false,
    )
}

/// The local-source rule ([`touches_local_source`]) as an admission: refuse to write at
/// `dest` the skill whose Library copy is `library`, when a source forbids it or whether
/// one does cannot be told. `ours`: what is there now is the row's own Deployment, so
/// only a source it is, or holds, forbids writing it again. Also what a global deploy asks
/// before it writes at the place a move waits for (`core::global_sync`): the two never
/// disagree about that place.
pub(crate) fn refuse_taking_a_source(
    store: &SkillStore,
    roots: &HostRoots,
    library: &Path,
    dest: &Path,
    ours: bool,
) -> Result<()> {
    let touch = if ours { Touch::Recorded } else { Touch::New };
    match touches_local_source(store, roots, library, dest, touch)? {
        Some(source) => Err(source.refusal(dest, DestinationRefusal::LocalSource).into()),
        None => Ok(()),
    }
}

/// The Library copy of `skill`.
fn library_of(skill: &SkillRecord) -> &Path {
    Path::new(&skill.central_path)
}

/// A folder a `local` skill was added from.
struct LocalSource {
    path: PathBuf,
    /// As the record spells it.
    recorded: String,
    /// The skill's name, when `recorded` is not absolute: nothing says what it led
    /// from when the skill was added, so `path`, where it leads now, may be another
    /// folder. Touching that one is refused all the same; not touching it shows
    /// nothing about where the source is.
    unlocated: Option<String>,
}

impl LocalSource {
    /// Every way the folder `skill` was added from, recorded as `recorded`, is read.
    ///
    /// Byte for byte, as Update reads it (`skill_update`: the stored text is the
    /// path it opens, a space at either end part of a name): an absolute path is
    /// that path, and a relative one leads from `here`, the folder the app runs
    /// in. `~` leading one is the home folder as well, as everywhere a path is
    /// typed; Update, like the Add that recorded it, opens a folder of that name, so
    /// it is a relative path all the same.
    fn read(skill: &str, recorded: &str, home: &Path, here: Option<&Path>) -> Vec<Self> {
        let path = Path::new(recorded);
        let source = |path: PathBuf, unlocated: Option<String>| Self {
            path,
            recorded: recorded.to_string(),
            unlocated,
        };
        if path.is_absolute() {
            return vec![source(path.to_path_buf(), None)];
        }
        if recorded.is_empty() {
            // Names nothing, and opens nothing.
            return Vec::new();
        }
        let from_here = here.map_or_else(|| path.to_path_buf(), |here| here.join(path));
        path.strip_prefix("~")
            .ok()
            .map(|under_home| home.join(under_home))
            .into_iter()
            .chain([from_here])
            .map(|path| source(path, Some(skill.to_string())))
            .collect()
    }

    /// Where it is now; for one that is gone, where the folders still around it
    /// are. An error when that cannot be told: a path the OS cannot follow now, one
    /// recorded after bytes of it that are no Unicode were replaced
    /// (`to_string_lossy`), which names no path any more, or one that is not absolute
    /// and leads nowhere, which names a folder somewhere else.
    fn placed(&self) -> Result<Place> {
        if !self.path.is_absolute() {
            anyhow::bail!("{:?} leads from a folder that cannot be read", self.path);
        }
        let place = Place::observed(&self.path)?;
        let lossy = self
            .path
            .to_string_lossy()
            .contains(char::REPLACEMENT_CHARACTER);
        if !place.exists() && (lossy || self.unlocated.is_some()) {
            anyhow::bail!("{:?} does not say where the source is", self.path);
        }
        Ok(place)
    }
}

/// Every folder a `local` skill (any, not only the moving one) was added from, as
/// [`LocalSource::read`] reads the record: none is left out for how it is spelled.
fn local_sources(store: &SkillStore, roots: &HostRoots) -> Result<Vec<LocalSource>> {
    // Where a relative path leads from is where the OS resolves one for Update's
    // read: the folder the process runs in, which core neither chooses nor asks the
    // environment for. Resolved as a path, so that each step from it is a real
    // folder's.
    let here = Path::new(".").canonicalize().ok();
    Ok(store
        .list_skills()?
        .into_iter()
        .filter(|skill| skill.source_type == "local")
        .filter_map(|skill| Some((skill.name, skill.source_ref?)))
        .flat_map(|(skill, recorded)| {
            LocalSource::read(&skill, &recorded, &roots.home, here.as_deref())
        })
        .collect())
}

/// What [`remove_ours`] did.
enum Removal {
    /// Nothing is there: removed now, or it was gone.
    Gone,
    /// Something is there that no evidence proves ours: untouched.
    NotOurs,
    /// A local source forbids it ([`source_keeps`]), whatever the evidence or the
    /// answer says: untouched.
    Kept(Blocking),
}

/// The local source that keeps a redeploy from removing, or asking about, `path`,
/// which a row recorded before ([`touches_local_source`]).
fn source_keeps(ctx: &Ctx<'_>, skill: &SkillRecord, path: &Path) -> Result<Option<Blocking>> {
    touches_local_source(
        ctx.store,
        ctx.roots,
        library_of(skill),
        path,
        Touch::Recorded,
    )
}

/// Remove `path`, an artifact of `skill` a redeploy superseded or staged, under
/// `authority`: every removal a redeploy makes.
fn remove_ours(
    ctx: &Ctx<'_>,
    skill: &SkillRecord,
    path: &Path,
    managed: &[PathBuf],
    authority: SupersededAuthority<'_>,
) -> Result<Removal> {
    if let Some(source) = source_keeps(ctx, skill, path)? {
        return Ok(Removal::Kept(source));
    }
    let removed =
        remove_superseded_artifact_unlocked(ctx.store, ctx.central_dir, path, managed, authority)?;
    Ok(match removed {
        Superseded::Removed | Superseded::Absent => Removal::Gone,
        Superseded::NotOurs => Removal::NotOurs,
    })
}

/// The recorded place of a live Deployment **outside this move** (either table,
/// any skill) that the occupant of the new place is, or is reached through:
/// replacing the occupant would take it. Asked before the occupant is touched:
/// once it is set aside under another name, no row finds it any more. One that
/// cannot be read counts, as unread, when none is known to be it.
fn recorded_by_other(
    ctx: &Ctx<'_>,
    planned: &Planned,
    occupant: JournaledEntry,
) -> Result<Option<Blocking>> {
    let mut unread = None;
    for artifact in recorded_artifacts(ctx.store, ctx.roots)? {
        if rows_besides(&artifact.rows, &planned.rows).next().is_none() {
            continue;
        }
        let path = artifact.path;
        if path == planned.dest {
            return Ok(Some(Blocking::Known(path)));
        }
        match resolves_through(&path, occupant.id) {
            Ok(true) => return Ok(Some(Blocking::Known(path))),
            Ok(false) => {}
            Err(_) => unread = unread.or(Some(Blocking::Unread(path))),
        }
    }
    Ok(unread)
}

/// The refusal to replace the occupant at `dest` (`cannotReplaceSafely`):
/// nothing touched, the move pending until the operator moves it aside.
fn cannot_replace_safely(dest: &Path) -> anyhow::Error {
    let path = dest.to_string_lossy().into_owned();
    anyhow::anyhow!(SignalError::DestinationRefused {
        resolved: path.clone(),
        path,
        reason: DestinationRefusal::CannotReplaceSafely,
        relative_source_of: None,
    })
}

/// Q24: every Disabled row that collapsed into a folder row where another
/// row had the skill live no longer holds — report data naming it.
fn note_lost_disables(planned: &Planned, report: &mut RedeployReport) {
    for row in planned
        .rows
        .iter()
        .filter(|row| row.status == SyncStatus::Disabled)
    {
        report.lost_disables.push(LostDisable {
            project_id: planned.scope.project_id(),
            skill_id: planned.skill.id.clone(),
            skill_name: planned.skill.name.clone(),
            tool: row.tool.clone(),
            folder_key: planned.folder_key.to_string(),
        });
    }
}

/// A live row whose old artifact is gone and that did not move is not
/// deployed anywhere: settle it `error` (its claim kept, ADR-0002) so it
/// never reads `synced` over a missing folder (audit 3 F14).
fn settle_missing_old(ctx: &Ctx<'_>, scope: &Scope, live: &[&Row], detail: &str) -> Result<()> {
    for row in live {
        if std::fs::symlink_metadata(&row.target_path).is_err() {
            let error = format!("{} is missing; {detail}", row.target_path);
            scope.settle_error(ctx.store, &row.id, &error)?;
        }
    }
    Ok(())
}

/// The modification time of the entry at `path` (ms since the epoch), as
/// the ask shows it.
fn modified_at(path: &Path) -> Option<i64> {
    std::fs::symlink_metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_millis() as i64)
}

/// An artifact as the journal records it: its physical identity and whether
/// it is a link. Identity is a necessary condition, never a sufficient one —
/// a volume may reuse an index once an entry is gone — so the kind is
/// compared too, and the occupant check still decides ownership at the moment
/// of removal (an unproven folder is asked about, never removed blind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct JournaledEntry {
    #[serde(flatten)]
    id: EntryId,
    link: bool,
}

impl JournaledEntry {
    pub(crate) fn of(path: &Path) -> std::io::Result<Option<Self>> {
        let Some(id) = EntryId::of(path)? else {
            return Ok(None);
        };
        let link = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta.file_type().is_symlink(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        Ok(Some(Self { id, link }))
    }
}

/// Whether `a` and `b` name one present entry (an aliased folder on the way).
fn same_entry(a: &Path, b: &Path) -> bool {
    matches!((EntryId::of(a), EntryId::of(b)), (Ok(Some(x)), Ok(Some(y))) if x == y)
}

// ---------------------------------------------------------------------------
// Settling one journal entry
// ---------------------------------------------------------------------------

/// How one journal entry settled.
enum Settled {
    /// Removed now, or already gone.
    Finished,
    /// Another live row records it (`by`: those rows' keys). `at`: where it
    /// is, when that is not the entry's old path.
    Retained {
        by: Vec<String>,
        at: Option<PathBuf>,
    },
    /// Left on disk, no longer journaled (the new place serves the skill,
    /// or the skill is gone).
    Left {
        reason: RedeployLeftReason,
        error: Option<CommandError>,
        /// What stays, when it is not the entry's old path (a staged
        /// replacement's artifacts).
        at: Option<PathBuf>,
    },
    /// An edited copy awaiting the answer; stays journaled.
    Awaiting,
    /// No positive evidence to let it go (the module's journal rule); stays
    /// journaled, retried by every run and launch.
    Unfinished,
    /// The same, for what the operator can settle: where a local source is.
    Waiting(CommandError),
}

fn left(reason: RedeployLeftReason) -> Settled {
    Settled::Left {
        reason,
        error: None,
        at: None,
    }
}

fn left_at(reason: RedeployLeftReason, at: &Path) -> Settled {
    Settled::Left {
        reason,
        error: None,
        at: Some(at.to_path_buf()),
    }
}

/// What a local source keeps at `at` ([`Removal::Kept`]). One that cannot be
/// located decides nothing for good: the entry waits until its skill is re-pointed.
fn kept_by(source: Blocking, at: &Path) -> Settled {
    match source {
        Blocking::Known(_) => left_at(RedeployLeftReason::LocalSource, at),
        Blocking::Unread(_) => left_at(RedeployLeftReason::UseUnknown, at),
        Blocking::Unlocated { .. } => Settled::Waiting(CommandError::from_anyhow(
            source.refusal(at, DestinationRefusal::LocalSource).into(),
        )),
    }
}

/// [`settle_entry`] under an admitted answer: the answer applies only while
/// what its question showed is still there, checked right before settling.
/// Otherwise the entry settles as if unanswered; when that asks about what is
/// there now, the unused answer is reported as refused.
fn settle_answered(
    ctx: &Ctx<'_>,
    entry: &RedeployJournalRecord,
    answer: Option<(ShownCopy, EditedCopyDecision)>,
    report: &mut RedeployReport,
) -> Result<Settled> {
    let applies = answer
        .as_ref()
        .filter(|(shown, _)| shown.still_there())
        .map(|(_, decision)| *decision);
    let settled = settle_entry(ctx, entry, applies)?;
    if let (Some((shown, _)), None, Settled::Awaiting) = (&answer, applies, &settled) {
        // By the question it answered: asked ahead, that was the moved row,
        // not this entry.
        report.refused_answers.push(refused(
            entry.project_id.clone(),
            &entry.old_path,
            &shown.question,
        ));
    }
    Ok(settled)
}

/// Settle `entry` now (the module's journal rule). The entry goes only on
/// positive evidence: its skill (or its project row) is gone, or the new place
/// verifiably serves the skill ([`serves`]). Then the old artifact is removed
/// when no live Deployment is it or lies inside it, and it is provably ours or
/// the operator answered Delete (or Overwrite, for a folder set aside); what
/// stays is reported left behind. Anything else keeps the entry
/// ([`Settled::Unfinished`]), an entry of a project whose folder is missing
/// included.
fn settle_entry(
    ctx: &Ctx<'_>,
    entry: &RedeployJournalRecord,
    answer: Option<EditedCopyDecision>,
) -> Result<Settled> {
    let store = ctx.store;
    let Some(skill) = store.get_skill_by_id(&entry.skill_id)? else {
        return Ok(nothing_owed(entry));
    };
    let scope = match Scope::of_entry(store, entry)? {
        EntryScope::Here(scope) => scope,
        EntryScope::ProjectMissing(_) => return Ok(Settled::Unfinished),
        EntryScope::ProjectGone => return Ok(nothing_owed(entry)),
    };
    let row = scope.row(store, &entry.row_id)?;
    // A project row goes only when the operator takes the skill out of the
    // project: like a deleted skill's, its entry owes nothing any more. (A
    // global row outlives a Disable; Enable re-records it under its id.)
    if row.is_none() && matches!(scope, Scope::Project(_)) {
        return Ok(nothing_owed(entry));
    }
    if matches!(
        entry.state.as_str(),
        STATE_REPLACING | STATE_REPLACING_ANSWERED
    ) {
        return settle_replacing(ctx, &scope, entry, &skill, row.as_ref());
    }
    let new = Path::new(&entry.new_path);
    // The moved row still records the new place, and it serves the skill
    // there: otherwise the old artifact may be the only copy.
    let row = row.filter(|row| Path::new(&row.target_path) == new);
    if !row.is_some_and(|row| serves(ctx, &skill, new, Some(&row))) {
        return Ok(Settled::Unfinished);
    }
    let Ok(old_id) = serde_json::from_str::<JournaledEntry>(&entry.old_entry) else {
        log::warn!(
            "[redeploy] unreadable journal entry {}; nothing was removed",
            entry.id
        );
        return Ok(nothing_owed(entry));
    };
    let old = Path::new(&entry.old_path);
    match JournaledEntry::of(old) {
        Ok(None) => return Ok(Settled::Finished),
        Ok(Some(_)) if same_entry(old, new) => return Ok(Settled::Finished),
        Ok(Some(now)) if now != old_id => return Ok(left(RedeployLeftReason::Replaced)),
        Ok(Some(_)) => {}
        Err(err) => {
            log::warn!("[redeploy] cannot read {:?}; kept pending: {err}", old);
            return Ok(Settled::Unfinished);
        }
    }
    if let Some(kept) = protected(ctx, old, old_id, new, &[])? {
        return Ok(kept);
    }
    let authority = if entry.state == STATE_OVERWRITTEN {
        Some(EditedCopyDecision::Delete)
    } else {
        answer
    };
    remove_old(ctx, &scope, &skill, entry, old, authority)
}

/// Whether `path` verifiably serves `skill`: reachable as a folder, and the
/// occupant check finds it ours by `row`'s own evidence (the moved row) or by
/// the Library's (a link resolving to the Library copy, or a copy whose
/// Content identity is the Library's). Anything unreadable does not serve.
fn serves(ctx: &Ctx<'_>, skill: &SkillRecord, path: &Path, row: Option<&Row>) -> bool {
    if !std::fs::metadata(path).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    let central = Path::new(&skill.central_path);
    let library_hash = content_identity::read(Source::Managed {
        store: ctx.store,
        skill_id: &skill.id,
    });
    let library = Deployed::recorded(true, Some(central), library_hash.as_deref());
    row.map(|row| row.deployed(skill))
        .into_iter()
        .chain([library])
        .any(|deployed| matches!(ownership::check(path, &deployed), Ok(Occupancy::Ours)))
}

/// The entry of a skill that is gone (deleted since), or of a project
/// Deployment the operator removed since, or one that cannot be read: nothing is,
/// or can be told to be, owed to it, so the entry goes. What it journaled and is still on disk — the old
/// artifact, or a replacement's staged sibling — is reported left behind,
/// untouched.
fn nothing_owed(entry: &RedeployJournalRecord) -> Settled {
    let stays = if matches!(
        entry.state.as_str(),
        STATE_REPLACING | STATE_REPLACING_ANSWERED
    ) {
        Path::new(&entry.new_path)
    } else {
        Path::new(&entry.old_path)
    };
    if std::fs::symlink_metadata(stays).is_ok() {
        left_at(RedeployLeftReason::Stale, stays)
    } else {
        Settled::Finished
    }
}

/// Whether a live Deployment keeps the old artifact `old` (identity
/// `old_id`): another row (any skill, either scope) records it — it is that
/// row's Deployment (`Retained`) — or the journaled new place `new` or a
/// recorded Deployment depends on it (`HoldsDeployment`): it lies inside it,
/// resolves into it, or passes through it on the way to where it resolves
/// (`removal_fence::resolves_through` — a link to this link reaches the Library
/// only while this one is there). Removing it would take that one too. A path that cannot be read keeps it as well
/// (never removed blind), but shows nothing: only what was read is named, and
/// uncertainty alone is `UseUnknown`. Each artifact's identity is read once,
/// and that one answer decides ([`recorders`]). `moving` are rows about to
/// leave `old` (a move asked ahead has not switched its own yet): they keep
/// nothing.
fn protected(
    ctx: &Ctx<'_>,
    old: &Path,
    old_id: JournaledEntry,
    new: &Path,
    moving: &[Row],
) -> Result<Option<Settled>> {
    let old_place = if real_dir(old) {
        match Place::of(old) {
            Ok(place) => Some(place),
            Err(_) => return Ok(Some(left(RedeployLeftReason::UseUnknown))),
        }
    } else {
        None
    };
    // Resolving it passes through the old entry (a link to the old link), its
    // parent chain runs through the old folder, or the entry itself resolves
    // into it.
    let unread_place = Cell::new(false);
    let holds = |path: &Path| {
        match resolves_through(path, old_id.id) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(_) => unread_place.set(true),
        }
        let Some(old_place) = &old_place else {
            return false;
        };
        path.parent()
            .into_iter()
            .chain([path])
            .any(|at| match Place::of(at) {
                Ok(place) => place.within(old_place),
                Err(_) => {
                    unread_place.set(true);
                    false
                }
            })
    };
    let artifacts = recorded_artifacts(ctx.store, ctx.roots)?;
    let Recorders { by, unread } = recorders(observe(&artifacts), old_id.id, moving);
    if !by.is_empty() {
        return Ok(Some(Settled::Retained { by, at: None }));
    }
    let holding = holds(new)
        || artifacts.iter().any(|artifact| {
            rows_besides(&artifact.rows, moving).next().is_some() && holds(&artifact.path)
        });
    Ok(if holding {
        Some(left(RedeployLeftReason::HoldsDeployment))
    } else {
        (!unread.is_empty() || unread_place.get()).then(|| left(RedeployLeftReason::UseUnknown))
    })
}

/// What reading a recorded artifact's identity answered, and its rows.
type Observation<'a> = (std::io::Result<Option<EntryId>>, &'a [RowRef]);

/// Every artifact's identity, each read once: what [`recorders`] decides from.
fn observe(artifacts: &[RecordedArtifact]) -> impl Iterator<Item = Observation<'_>> {
    artifacts
        .iter()
        .map(|artifact| (EntryId::of(&artifact.path), artifact.rows.as_slice()))
}

/// Who records an entry, by their rows' keys.
#[derive(Debug, Default, PartialEq, Eq)]
struct Recorders {
    /// Shown to record it.
    by: Vec<String>,
    /// Their artifact could not be read: they may record it.
    unread: Vec<String>,
}

impl Recorders {
    /// The keys still to name for a folder reported in use by `earlier`: those
    /// shown to record it now, and those named then that could not be read
    /// again — a failed read takes back nothing.
    fn still_naming(self, earlier: &[String]) -> Vec<String> {
        let Self { mut by, unread } = self;
        for tool in earlier {
            if unread.contains(tool) && !by.contains(tool) {
                by.push(tool.clone());
            }
        }
        by
    }
}

/// Which rows, `moving` aside, record the entry `id`, from one observation
/// of each artifact.
fn recorders<'a>(
    observed: impl IntoIterator<Item = Observation<'a>>,
    id: EntryId,
    moving: &[Row],
) -> Recorders {
    let mut found = Recorders::default();
    for (entry, rows) in observed {
        let keys = match entry {
            Ok(Some(at)) if at == id => &mut found.by,
            Ok(_) => continue,
            Err(_) => &mut found.unread,
        };
        for row in rows_besides(rows, moving) {
            if !keys.iter().any(|tool| tool == row.tool()) {
                keys.push(row.tool().to_string());
            }
        }
    }
    found
}

/// The rows of `rows` that are not `moving`: a moving row of either scope is
/// about to leave what it records and keeps nothing, any other still does.
fn rows_besides<'a>(rows: &'a [RowRef], moving: &'a [Row]) -> impl Iterator<Item = &'a RowRef> {
    rows.iter()
        .filter(|row| !moving.iter().any(|moved| moved.is(row)))
}

/// The folders this run kept because another row recorded them (`in_use`),
/// as they stand at its end: a later move of the run may have moved that row
/// too and settled the folder itself, which its own outcome reports. A read
/// that fails here changes nothing already reported.
fn settle_in_use(ctx: &Ctx<'_>, report: &mut RedeployReport) -> Result<()> {
    let in_use = |item: &LeftBehindCopy| item.reason == RedeployLeftReason::InUse;
    if !report.left_behind.iter().any(in_use) {
        return Ok(());
    }
    let artifacts = recorded_artifacts(ctx.store, ctx.roots)?;
    report.left_behind.retain_mut(|item| {
        if !in_use(item) {
            return true;
        }
        let id = match EntryId::of(Path::new(&item.path)) {
            Ok(Some(id)) => id,
            Ok(None) => return false,
            Err(_) => return true,
        };
        let earlier = item.in_use_by.take().unwrap_or_default();
        let by = recorders(observe(&artifacts), id, &[]).still_naming(&earlier);
        let still = !by.is_empty();
        item.in_use_by = Some(by);
        still
    });
    Ok(())
}

/// Remove the old artifact `old` of `entry`: by evidence (the old row's
/// recorded identity, or the Library's), else as `answer` says for an edited
/// copy — Delete removes it, Leave disowns it, no answer asks.
fn remove_old(
    ctx: &Ctx<'_>,
    scope: &Scope,
    skill: &SkillRecord,
    entry: &RedeployJournalRecord,
    old: &Path,
    answer: Option<EditedCopyDecision>,
) -> Result<Settled> {
    let store = ctx.store;
    let central = Path::new(&skill.central_path);
    let library_hash = content_identity::read(Source::Managed {
        store,
        skill_id: &skill.id,
    });
    let evidence = [
        Deployed::recorded(true, Some(central), entry.old_content_hash.as_deref()),
        Deployed::recorded(true, Some(central), library_hash.as_deref()),
    ];
    let managed = scope.managed_dirs(ctx.roots, &entry.tool);
    let removal = |authority| remove_ours(ctx, skill, old, &managed, authority);
    let failed = |err: anyhow::Error| Settled::Left {
        reason: RedeployLeftReason::RemovalFailed,
        error: Some(CommandError::from_anyhow(err)),
        at: Some(old.to_path_buf()),
    };
    if entry.state == STATE_OVERWRITTEN {
        // The operator answered Overwrite for exactly what was shown: it is
        // removed only while it still holds that. An entry that recorded no
        // such evidence (an earlier version's) vouches for nothing.
        match &entry.old_content_hash {
            Some(content) if shown_copies::holds(old, content) => {}
            Some(_) => return Ok(left_at(RedeployLeftReason::Replaced, old)),
            None => return Ok(left_at(RedeployLeftReason::NotOurs, old)),
        }
        return Ok(match removal(SupersededAuthority::Answered) {
            Ok(Removal::Gone) => Settled::Finished,
            Ok(Removal::NotOurs) => left_at(RedeployLeftReason::NotOurs, old),
            Ok(Removal::Kept(source)) => kept_by(source, old),
            Err(err) => failed(err),
        });
    }
    match removal(SupersededAuthority::Evidence(&evidence)) {
        Ok(Removal::Gone) => return Ok(Settled::Finished),
        // Theirs, not an edited copy of ours: never asked about.
        Ok(Removal::Kept(source)) => return Ok(kept_by(source, old)),
        Ok(Removal::NotOurs) => {}
        Err(err) => return Ok(failed(err)),
    }
    if !real_dir(old) {
        return Ok(left_at(RedeployLeftReason::NotOurs, old));
    }
    match answer {
        Some(EditedCopyDecision::Delete) => match removal(SupersededAuthority::Answered) {
            Ok(Removal::Gone) => Ok(Settled::Finished),
            Ok(Removal::NotOurs) => Ok(left_at(RedeployLeftReason::NotOurs, old)),
            Ok(Removal::Kept(source)) => Ok(kept_by(source, old)),
            Err(err) => Ok(failed(err)),
        },
        Some(EditedCopyDecision::Leave) => Ok(left_at(RedeployLeftReason::Edited, old)),
        None => Ok(Settled::Awaiting),
    }
}

/// Finish a staged replacement an interruption cut short
/// ([`staged_replace`]); its row was never switched, so the next run plans
/// the move again and adopts what is in place. `old_path` is the new place
/// (where the occupant was), `new_path` the staged sibling:
///
/// - the occupant still in place (cut before the swap): the replacement
///   never happened. Aborting it is safe only when a working Deployment
///   stays: the moved row — never switched — still records its old place,
///   and that place serves the skill by the row's own evidence ([`serves`]).
///   Then the staged artifact — the app's own, checked by identity — is
///   removed, and the entry goes once nothing staged is left. Otherwise (the
///   old place gone or not the skill's, the row gone) the staged artifact
///   may be all that is left to serve the skill: it and the entry stay
///   ([`Settled::Unfinished`]) until a later run serves the new place (round
///   20 t10 review, finding 14);
/// - the new place verifiably serving the skill ([`serves`] — the swap
///   happened): the occupant, now at the staged name, is removed under the
///   replacement's authority (ours by evidence, or the operator's
///   Overwrite), else reported left behind;
/// - anything else (the new place absent, unreachable or not the skill's, a
///   leftover the entry cannot recognise, a removal that failed): nothing is
///   touched and the entry stays ([`Settled::Unfinished`]).
fn settle_replacing(
    ctx: &Ctx<'_>,
    scope: &Scope,
    entry: &RedeployJournalRecord,
    skill: &SkillRecord,
    row: Option<&Row>,
) -> Result<Settled> {
    let dest = Path::new(&entry.old_path);
    let stage = Path::new(&entry.new_path);
    let (Ok(occupant), Ok(staged)) = (
        serde_json::from_str::<JournaledEntry>(&entry.old_entry),
        serde_json::from_str::<JournaledEntry>(&entry.new_entry),
    ) else {
        log::warn!(
            "[redeploy] unreadable journal entry {}; kept, nothing was touched",
            entry.id
        );
        return Ok(Settled::Unfinished);
    };
    let (Ok(in_place), Ok(at_stage)) = (JournaledEntry::of(dest), JournaledEntry::of(stage)) else {
        return Ok(Settled::Unfinished);
    };
    let managed = scope.managed_dirs(ctx.roots, &entry.tool);
    let discard_staged = || remove_ours(ctx, skill, stage, &managed, SupersededAuthority::Answered);
    if in_place == Some(occupant) {
        // The moved row was never switched: it records the old place.
        let old_serves =
            || row.is_some_and(|row| serves(ctx, skill, Path::new(&row.target_path), Some(row)));
        return Ok(match at_stage {
            None => Settled::Finished,
            Some(now) if now == staged && !old_serves() => Settled::Unfinished,
            Some(now) if now == staged => match discard_staged() {
                Ok(Removal::Gone) => Settled::Finished,
                Ok(Removal::NotOurs) => left_at(RedeployLeftReason::NotOurs, stage),
                Ok(Removal::Kept(source)) => kept_by(source, stage),
                Err(err) => {
                    log::warn!("[redeploy] could not discard {:?}: {err:#}", stage);
                    Settled::Unfinished
                }
            },
            Some(_) => Settled::Unfinished,
        });
    }
    if !serves(ctx, skill, dest, None) {
        return Ok(Settled::Unfinished);
    }
    match at_stage {
        None => Ok(Settled::Finished),
        // Never swapped in, and the new place serves without it.
        Some(now) if now == staged => Ok(match discard_staged() {
            Ok(Removal::Gone) => Settled::Finished,
            Ok(Removal::NotOurs) => left_at(RedeployLeftReason::NotOurs, stage),
            Ok(Removal::Kept(source)) => kept_by(source, stage),
            Err(err) => Settled::Left {
                reason: RedeployLeftReason::RemovalFailed,
                error: Some(CommandError::from_anyhow(err)),
                at: Some(stage.to_path_buf()),
            },
        }),
        Some(now) if now != occupant => Ok(left_at(RedeployLeftReason::Replaced, stage)),
        // Swapped: the occupant lies at the staged name, owed its removal
        // under the replacement's authority.
        Some(_) => {
            if let Some(kept) = protected(ctx, stage, occupant, dest, &[])? {
                let at = Some(stage.to_path_buf());
                return Ok(match kept {
                    Settled::Left { reason, error, .. } => Settled::Left { reason, error, at },
                    Settled::Retained { by, .. } => Settled::Retained { by, at },
                    other => other,
                });
            }
            let set_aside = RedeployJournalRecord {
                state: if entry.state == STATE_REPLACING_ANSWERED {
                    STATE_OVERWRITTEN
                } else {
                    STATE_PENDING
                }
                .to_string(),
                ..entry.clone()
            };
            Ok(
                match remove_old(ctx, scope, skill, &set_aside, stage, None)? {
                    // A set-aside occupant is never asked about: it was ours by
                    // evidence when it was replaced.
                    Settled::Awaiting => left_at(RedeployLeftReason::NotOurs, stage),
                    settled => settled,
                },
            )
        }
    }
}

/// Record how `entry` settled — drop it, or keep it awaiting the answer or
/// unfinished — and add what the report owes the operator.
fn record_settled(
    ctx: &Ctx<'_>,
    entry: &RedeployJournalRecord,
    settled: Settled,
    report: &mut RedeployReport,
) -> Result<(JournalStatus, Option<CommandError>)> {
    let store = ctx.store;
    // Where the skill is served now: the new place (for a staged
    // replacement's entry, the place it replaced into).
    let serving = if matches!(
        entry.state.as_str(),
        STATE_REPLACING | STATE_REPLACING_ANSWERED
    ) {
        PathBuf::from(&entry.old_path)
    } else {
        PathBuf::from(&entry.new_path)
    };
    let old = Path::new(&entry.old_path);
    let skill_name = skill_name_of(store, &entry.skill_id)?;
    let status = match settled {
        Settled::Finished => {
            store.delete_redeploy_journal_entry(&entry.id)?;
            JournalStatus::Finished
        }
        Settled::Retained { by, at } => {
            store.delete_redeploy_journal_entry(&entry.id)?;
            let path = at.unwrap_or_else(|| old.to_path_buf());
            let (readers, duplicate_readers) =
                readers_of(ctx, entry.project_id.as_deref(), &path, &serving)?;
            report.left_behind.push(LeftBehindCopy {
                project_id: entry.project_id.clone(),
                skill_id: entry.skill_id.clone(),
                skill_name,
                tool: entry.tool.clone(),
                path: path.to_string_lossy().into_owned(),
                reason: RedeployLeftReason::InUse,
                readers,
                duplicate_readers,
                error: None,
                in_use_by: Some(by),
            });
            JournalStatus::Retained
        }
        Settled::Left { reason, error, at } => {
            store.delete_redeploy_journal_entry(&entry.id)?;
            let path = at.unwrap_or_else(|| old.to_path_buf());
            log::info!("[redeploy] left {:?} on disk ({reason:?})", path);
            // What the harnesses read there is the skill only where the old
            // copy itself was found there.
            let (readers, duplicate_readers) = match reason {
                RedeployLeftReason::Replaced | RedeployLeftReason::Stale => Default::default(),
                _ => readers_of(ctx, entry.project_id.as_deref(), &path, &serving)?,
            };
            report.left_behind.push(LeftBehindCopy {
                project_id: entry.project_id.clone(),
                skill_id: entry.skill_id.clone(),
                skill_name,
                tool: entry.tool.clone(),
                path: path.to_string_lossy().into_owned(),
                reason,
                readers,
                duplicate_readers,
                error,
                in_use_by: None,
            });
            JournalStatus::LeftBehind
        }
        Settled::Awaiting => {
            if entry.state != STATE_EDITED {
                store.set_redeploy_journal_state(&entry.id, STATE_EDITED)?;
            }
            // The ask shows it: it may be revealed and read (round 20 #70).
            crate::core::occupants::report(old);
            let (readers, duplicate_readers) =
                readers_of(ctx, entry.project_id.as_deref(), old, &serving)?;
            report.edited_copies.push(EditedCopy {
                entry_id: entry.id.clone(),
                ahead: false,
                identity: shown_copies::issue(&entry.id, old),
                project_id: entry.project_id.clone(),
                skill_id: entry.skill_id.clone(),
                skill_name,
                tool: entry.tool.clone(),
                path: entry.old_path.clone(),
                modified_at: modified_at(old),
                readers,
                duplicate_readers,
            });
            JournalStatus::AwaitingAnswer
        }
        Settled::Unfinished => JournalStatus::Unfinished,
        Settled::Waiting(error) => return Ok((JournalStatus::Unfinished, Some(error))),
    };
    Ok((status, None))
}

/// The answer to the edited-copy question `entry` raised, with what it
/// showed: one naming this journal entry, its scope, the path it showed and the token
/// issued for it, while the entry still awaits it. Any other answer naming
/// the entry is refused (report data), never applied.
fn edited_answer(
    answers: &[RedeployAnswer],
    entry: &RedeployJournalRecord,
    report: &mut RedeployReport,
) -> Option<(ShownCopy, EditedCopyDecision)> {
    let (project_id, path, identity, decision) =
        answers.iter().find_map(|answer| match answer {
            RedeployAnswer::EditedCopy {
                project_id,
                entry_id,
                path,
                identity,
                decision,
            } if *entry_id == entry.id => Some((project_id, path, identity.as_deref(), *decision)),
            _ => None,
        })?;
    if entry.state == STATE_EDITED && *project_id == entry.project_id && *path == entry.old_path {
        if let Some(shown) = shown_copies::shown(identity, &entry.id, path) {
            return Some((shown, decision));
        }
    }
    report
        .refused_answers
        .push(refused(project_id.clone(), path, &entry.id));
    None
}

/// The answer to an edited-copy question asked **ahead** of its move (Sol
/// 104), with what it showed: one naming the moved row (`row`) in its scope, the old
/// artifact's path and the token issued for that question. The folder shown
/// is what the journal then records as the old artifact.
fn ahead_answer(
    answers: &[RedeployAnswer],
    planned: &Planned,
    row_id: &str,
    old_path: &str,
) -> Option<(ShownCopy, EditedCopyDecision)> {
    answers.iter().find_map(|answer| match answer {
        RedeployAnswer::EditedCopy {
            project_id,
            entry_id,
            path,
            identity,
            decision,
        } if *project_id == planned.scope.project_id()
            && entry_id == row_id
            && path == old_path =>
        {
            Some((
                shown_copies::shown(identity.as_deref(), row_id, path)?,
                *decision,
            ))
        }
        _ => None,
    })
}

/// Ask, **ahead** of the move `planned` that does not go ahead now, about
/// every edited old copy it would meet ([`edited_ahead`]).
fn ask_ahead(
    ctx: &Ctx<'_>,
    planned: &Planned,
    live: &[&Row],
    report: &mut RedeployReport,
) -> Result<()> {
    for row in live {
        if !edited_ahead(ctx, planned, row)? {
            continue;
        }
        let old = Path::new(&row.target_path);
        crate::core::occupants::report(old);
        let (readers, duplicate_readers) = readers_of(
            ctx,
            planned.scope.project_id().as_deref(),
            old,
            &planned.dest,
        )?;
        report.edited_copies.push(EditedCopy {
            entry_id: row.id.clone(),
            ahead: true,
            identity: shown_copies::issue(&row.id, old),
            project_id: planned.scope.project_id(),
            skill_id: planned.skill.id.clone(),
            skill_name: planned.skill.name.clone(),
            tool: row.tool.clone(),
            path: row.target_path.clone(),
            modified_at: modified_at(old),
            readers,
            duplicate_readers,
        });
    }
    Ok(())
}

/// Whether the old artifact of `row` would be an edited copy once `planned`
/// deploys — asked ahead, in the ask that asks about the folder in
/// the move's way (Sol 104): a real folder (a link or file is never asked
/// about), not the new place, that no live Deployment outside the move keeps
/// ([`protected`]: the answer could not be carried out), and that neither the
/// row's recorded identity nor the Library's proves ours (`remove_old`'s
/// evidence). Read-only; the answer applies only if the answered move's
/// removal still asks it.
fn edited_ahead(ctx: &Ctx<'_>, planned: &Planned, row: &Row) -> Result<bool> {
    let old = Path::new(&row.target_path);
    if old == planned.dest || same_entry(old, &planned.dest) || !real_dir(old) {
        return Ok(false);
    }
    if source_keeps(ctx, &planned.skill, old)?.is_some() {
        return Ok(false);
    }
    let Ok(Some(entry)) = JournaledEntry::of(old) else {
        return Ok(false);
    };
    let central = Path::new(&planned.skill.central_path);
    let library_hash = content_identity::read(Source::Managed {
        store: ctx.store,
        skill_id: &planned.skill.id,
    });
    let evidence = [
        Deployed::recorded(true, Some(central), row.content_hash.as_deref()),
        Deployed::recorded(true, Some(central), library_hash.as_deref()),
    ];
    let ours = evidence
        .iter()
        .any(|deployed| matches!(ownership::check(old, deployed), Ok(Occupancy::Ours)));
    Ok(!ours && protected(ctx, old, entry, &planned.dest, &planned.rows)?.is_none())
}

/// Who is known to still show a copy left at `left` (the detected harnesses
/// reading its folder, in the project `project_id` or globally) and, of those,
/// who is proven to show the skill twice beside the folder it is served from
/// (`serving`, Sol 102).
fn readers_of(
    ctx: &Ctx<'_>,
    project_id: Option<&str>,
    left: &Path,
    serving: &Path,
) -> Result<(Vec<String>, Vec<String>)> {
    let (Some(left), Some(serving)) = (left.parent(), serving.parent()) else {
        return Ok(Default::default());
    };
    let (readers, duplicates) = match project_id {
        None => (
            readers_of_global_dir(ctx.roots, ctx.installed, left),
            duplicate_readers_of_global_dirs(ctx.roots, ctx.installed, left, serving),
        ),
        Some(project_id) => {
            let Some(project) = ctx.store.get_project_by_id(project_id)? else {
                return Ok(Default::default());
            };
            let root = Path::new(&project.path);
            (
                readers_of_project_dir(root, ctx.installed, left),
                duplicate_readers_of_project_dirs(root, ctx.installed, left, serving),
            )
        }
    };
    let keys = |keys: Vec<&str>| keys.into_iter().map(str::to_string).collect();
    Ok((keys(readers), keys(duplicates)))
}

/// Refuse every answer that names no question this run asks: an edited-copy
/// answer whose journal entry is gone (settled, or never this one), and an
/// Overwrite/Keep answer for a move no longer planned. Nothing is touched for
/// them.
fn refuse_unasked_answers(
    answers: &[RedeployAnswer],
    journal: &[RedeployJournalRecord],
    planned: &[Planned],
    report: &mut RedeployReport,
) {
    for answer in answers {
        match answer {
            RedeployAnswer::EditedCopy {
                project_id,
                entry_id,
                path,
                identity,
                ..
            } => {
                // Its journal entry, or — asked ahead — a moved row of a
                // planned move still recording the path the ask showed, with
                // that question's token.
                let journaled = journal.iter().any(|entry| entry.id == *entry_id);
                let ahead = shown_copies::shown(identity.as_deref(), entry_id, path).is_some()
                    && planned.iter().any(|move_| {
                        move_.scope.project_id() == *project_id
                            && move_
                                .rows
                                .iter()
                                .any(|row| row.id == *entry_id && row.target_path == *path)
                    });
                if !journaled && !ahead {
                    report
                        .refused_answers
                        .push(refused(project_id.clone(), path, entry_id));
                }
            }
            RedeployAnswer::Occupied {
                project_id,
                skill_id,
                folder_key,
                row_ids,
                path,
                ..
            } => {
                let asked = planned
                    .iter()
                    .any(|move_| move_.is_named_by(project_id.as_deref(), skill_id, folder_key));
                if !asked {
                    report.refused_answers.push(refused(
                        project_id.clone(),
                        path,
                        &row_ids.join(","),
                    ));
                }
            }
        }
    }
}

/// A stale answer's typed refusal: the question `id` is no longer asked.
fn stale_answer(id: &str) -> CommandError {
    CommandError::from(SignalError::NotFound {
        kind: "redeploy_question".to_string(),
        id: id.to_string(),
    })
}

fn refused(project_id: Option<String>, path: &str, id: &str) -> RefusedAnswer {
    RefusedAnswer {
        project_id,
        path: path.to_string(),
        error: stale_answer(id),
    }
}

fn skill_name_of(store: &SkillStore, skill_id: &str) -> Result<String> {
    Ok(store
        .get_skill_by_id(skill_id)?
        .map(|skill| skill.name)
        .unwrap_or_else(|| skill_id.to_string()))
}

/// Test seams: interrupt a redeploy where no progress step marks the boundary.
#[cfg(test)]
pub(crate) mod test_seams {
    use std::cell::Cell;

    thread_local! {
        static CRASH_BEFORE_SWITCH: Cell<bool> = const { Cell::new(false) };
        static CRASH_AFTER_SWITCH: Cell<bool> = const { Cell::new(false) };
        static CRASH_BEFORE_SWAP: Cell<bool> = const { Cell::new(false) };
        static CRASH_AFTER_SWAP: Cell<bool> = const { Cell::new(false) };
        static NO_EXCHANGE: Cell<bool> = const { Cell::new(false) };
    }

    /// Staged replacements on this thread find no atomic exchange, as on an
    /// OS or file system without one (Windows always; SMB, exFAT, …).
    pub(crate) fn force_no_exchange() {
        NO_EXCHANGE.with(|cell| cell.set(true));
    }

    pub(super) fn no_exchange() -> bool {
        NO_EXCHANGE.with(Cell::get)
    }

    /// The next staged replacement on this thread panics right after its
    /// swap: the new artifact in place, the occupant at the staged name,
    /// nothing switched.
    pub(crate) fn crash_after_swap() {
        CRASH_AFTER_SWAP.with(|cell| cell.set(true));
    }

    pub(super) fn after_swap() {
        if CRASH_AFTER_SWAP.with(|cell| cell.replace(false)) {
            panic!("simulated crash right after the swap");
        }
    }

    /// The next staged replacement on this thread panics after its staged
    /// artifact is journaled and before the swap.
    pub(crate) fn crash_before_swap() {
        CRASH_BEFORE_SWAP.with(|cell| cell.set(true));
    }

    pub(super) fn before_swap() {
        if CRASH_BEFORE_SWAP.with(|cell| cell.replace(false)) {
            panic!("simulated crash before the swap");
        }
    }

    /// The next move on this thread panics — as a crash would — after its
    /// deploy and before its row switch.
    pub(crate) fn crash_before_switch() {
        CRASH_BEFORE_SWITCH.with(|cell| cell.set(true));
    }

    /// The next move on this thread panics after its row switch (journal
    /// written) and before the old artifact is removed.
    pub(crate) fn crash_after_switch() {
        CRASH_AFTER_SWITCH.with(|cell| cell.set(true));
    }

    pub(super) fn before_switch() {
        if CRASH_BEFORE_SWITCH.with(|cell| cell.replace(false)) {
            panic!("simulated crash before the row switch");
        }
    }

    pub(super) fn after_switch() {
        if CRASH_AFTER_SWITCH.with(|cell| cell.replace(false)) {
            panic!("simulated crash after the row switch");
        }
    }
}

#[cfg(test)]
#[path = "tests/redeploy.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/redeploy_projects.rs"]
mod project_tests;
