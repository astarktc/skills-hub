//! One live place per harness: for one skill, a harness has at most one folder it
//! is deployed in.
//!
//! With the shared-folder preference on, a harness is served by one folder while a
//! row of it may still be in another, its own, until the redeploy moves it
//! (`placement::Placement::moves_to`). Both are folders it reads, so a write that
//! puts the skill in one while it is live in the other shows it twice. That write is
//! **withheld**, whichever of the two it is for: the row keeps its state and the
//! report names the place that holds it back. Only the redeploy moves an artifact or
//! collapses the rows (spec Q24).
//!
//! [`LivePlaces::holding`] is the one predicate. Every writer of a global row asks it
//! right before it writes: the global batch (`global_sync::run_planned`, so Install,
//! Import, Retry, an ask's answers and both grains of Enable), Propagation and its
//! ask's answers (`core::propagation`). The redeploy does not, being the one that
//! moves; Library move re-makes only a link that is there, so it makes no place.
//!
//! What is **live**: a row that holds its claim and is not disabled, with something
//! at the place it recorded. Only "nothing is there" is absence
//! (`artifact_removal::is_present`): a place that cannot be read may hold it. A row
//! whose place an unanswered question is about counts too ([`Asked`]): its answer may
//! deploy it there.
//!
//! While every harness is served by its own folder there is nothing to hold, and
//! nothing is read.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::artifact_removal::is_present;
use super::ownership::{self, Deployed, Occupancy};
use super::placement::{row_folder, Placement, ScopeKind};
use super::skill_store::{SkillStore, SkillTargetRecord};
use super::sync_status::SyncStatus;

/// A row whose write met a folder in its way during this operation: the operator is
/// asked about `path` and has not answered.
#[derive(Debug)]
pub(crate) struct Asked {
    pub key: String,
    pub path: PathBuf,
}

/// One row of the skill, as the rule reads it.
#[derive(Debug)]
pub(crate) struct PlacedRow {
    pub key: String,
    /// The folder it is in (`placement::row_folder`).
    folder: String,
    /// The folder the redeploy moves it into, when that is another one.
    moves_to: Option<&'static str>,
    /// Where it is live, or may be.
    pub place: Option<PathBuf>,
    /// The store has it `disabled`.
    pub disabled: bool,
}

/// Where one skill is live, each place looked at once: take it right before the write
/// it decides, as an earlier write of the same operation changes it.
pub(crate) struct LivePlaces<'a> {
    layout: &'a Placement,
    rows: Vec<PlacedRow>,
}

impl<'a> LivePlaces<'a> {
    /// The places of the skill whose stored rows are `stored`.
    pub fn of(layout: &'a Placement, stored: &[SkillTargetRecord], asked: &[Asked]) -> Self {
        let placed = |key: &str, place: Option<PathBuf>, disabled: bool| PlacedRow {
            key: key.to_string(),
            folder: row_folder(ScopeKind::Global, key),
            moves_to: layout.moves_to(key),
            place,
            disabled,
        };
        let mut rows = Vec::new();
        if layout.any_harness_moves() {
            rows.extend(
                asked
                    .iter()
                    .map(|a| placed(&a.key, Some(a.path.clone()), false)),
            );
            for row in stored {
                if asked.iter().any(|asked| asked.key == row.tool) {
                    continue;
                }
                let disabled = row.status == SyncStatus::Disabled;
                let place = (row.owns_artifact() && !disabled)
                    .then(|| PathBuf::from(&row.target_path))
                    .filter(|recorded| is_present(recorded));
                rows.push(placed(&row.tool, place, disabled));
            }
        }
        Self { layout, rows }
    }

    /// [`Self::of`] over the rows `store` has now.
    pub fn read(
        store: &SkillStore,
        layout: &'a Placement,
        skill_id: &str,
        asked: &[Asked],
    ) -> Result<Self> {
        let stored = if layout.any_harness_moves() {
            store.list_skill_targets(skill_id)?
        } else {
            Vec::new()
        };
        Ok(Self::of(layout, &stored, asked))
    }

    /// The rows in another folder that belong in `folder`, whatever their state.
    pub fn incoming(&self, folder: &str) -> Vec<&PlacedRow> {
        self.rows
            .iter()
            .filter(|row| row.moves_to == Some(folder))
            .collect()
    }

    /// The place that holds back a write of the row keyed `key` at `destination`, in
    /// its own folder: a live row that belongs in that folder and is still in another,
    /// or, when this row is the one still to move, a live one in the folder it belongs
    /// in. `None` where the write makes no second place.
    ///
    /// Nor does it where the skill already is: what this row deployed there itself
    /// (`deployed`, its evidence) is refreshed. Anything else there, something
    /// unreadable included, is not that, so replacing it would be.
    pub fn holding(&self, key: &str, destination: &Path, deployed: &Deployed) -> Option<&Path> {
        let folder = row_folder(ScopeKind::Global, key);
        let belongs_in = self.layout.moves_to(key);
        let in_folder = |row: &PlacedRow, folder: &str, place: &Path| {
            row.folder == folder && place.parent() == self.layout.folder_path(folder)
        };
        let holder = self
            .rows
            .iter()
            .filter(|row| row.key != key)
            .find_map(|row| {
                let place = row.place.as_deref()?;
                let holds = row.moves_to == Some(folder.as_str())
                    || belongs_in.is_some_and(|serving| in_folder(row, serving, place));
                holds.then_some(place)
            })?;
        let there = matches!(ownership::check(destination, deployed), Ok(Occupancy::Ours));
        (!there).then_some(holder)
    }
}
