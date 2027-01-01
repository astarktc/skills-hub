//! A write never doubles a Deployment that is waiting to move.
//!
//! With the shared-folder preference on, placement may put a row in another folder than
//! the one it recorded. Until the redeploy moves it, its harness reads both, so the
//! skill live in both is shown twice. A row is **waiting to move** when the place it
//! recorded, P, is not the place placement puts it, T. For one skill, a write at D is
//! **withheld** when some waiting row has
//!
//! - D at its T while something is live at its P, or
//! - D at its P while something is live at its T.
//!
//! The row withheld keeps its identity and state, and the report names the place that
//! holds it back (`REDEPLOY_PENDING`). Only the redeploy moves an artifact or collapses
//! the rows (spec Q24), and every withheld write has a move of its behind it: T is the
//! answer `redeploy::plan` itself acts on (`Placement::home_of`, `DeploymentFolder::place_of`),
//! so a row it will not move (one nothing installed reaches, an unknown key) holds
//! nothing.
//!
//! **What it does not prevent.** A duplicate no move would settle is reported, not
//! withheld: withholding for ever would leave a harness without the skill. Pi's folder
//! made a link to Claude Code's, with no row of Pi's; a harness that reads several
//! folders by design; two places that exist already. A folder no row records is no
//! Deployment here.
//!
//! **Places, not keys.** A place is a [`Slot`]: the physical folder and the name in it.
//! Two spellings of one are the same place, whether or not anything is there yet, and
//! through a link whose target is missing. What is live at one is live whatever the key
//! of the row that recorded it.
//!
//! | The rows | The answer |
//! |---|---|
//! | two recorded one place, each with its own T | a write there is withheld while the skill is live at either T |
//! | one of them is off | the place is live through the other |
//! | one is still where a corrected harness used to be | it waits, and its T is withheld |
//! | its P and T are one slot (an aliased folder) | it does not wait |
//! | its harness is not detected | it does not wait: the redeploy leaves it. Detected later, its harness may have two places until then |
//! | nothing is at the place | not live |
//! | the place cannot be read | it may be live (`artifact_removal::is_present`) |
//! | a folder on the way cannot be read | it may be any place of that name: unknown withholds |
//! | what the row written deployed is at D | refreshed: nothing is doubled |
//! | an unanswered question is about the place ([`Asked`]) | live: the answer may deploy it there |
//!
//! The waiting rows are those the skill had when the operation began, what Enable took
//! out of the store included ([`Recorded`]), and those it has now. The row being written
//! is judged as the write would record it, at D.
//!
//! Every writer of a global row asks [`LivePlaces::holding`] right before it writes: the
//! global batch (`global_sync::run_planned`, so Install, Import, Retry, an ask's answers
//! and both grains of Enable), Propagation and its ask's answers (`core::propagation`).
//! The redeploy does not, being the one that moves; Library move re-makes only a link
//! that is there. The answer only ever withholds: no row lends another its ownership or
//! is settled by another's write.
//!
//! While every harness is served by its own folder the rule is off: nothing is held and
//! nothing is read. (A row a registry correction moved is then the batch's own check
//! alone, `global_sync::moved_elsewhere`.)

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::artifact_removal::is_present;
use super::ownership::{self, Deployed, Occupancy};
use super::placement::Placement;
use super::removal_fence::{resolved_folder, EntryId};
use super::skill_store::{SkillStore, SkillTargetRecord};
use super::sync_status::SyncStatus;

/// A row whose write met a folder in its way during this operation: the operator is
/// asked about `path` and has not answered.
#[derive(Debug)]
pub(crate) struct Asked {
    pub key: String,
    pub path: PathBuf,
}

/// Where a row was recorded when the operation began.
#[derive(Clone, Debug)]
pub(crate) struct Recorded {
    pub key: String,
    pub path: PathBuf,
}

impl Recorded {
    pub fn of(row: &SkillTargetRecord) -> Self {
        Self {
            key: row.tool.clone(),
            path: PathBuf::from(&row.target_path),
        }
    }
}

/// The physical folder, as `removal_fence::resolved_folder` answers it; `None` when it
/// cannot be told.
type Folder = Option<(EntryId, PathBuf)>;

/// The place of one skill folder: its physical folder, and its name there.
#[derive(Clone, Debug)]
struct Slot {
    path: PathBuf,
    folder: Folder,
    name: OsString,
}

impl Slot {
    /// Whether both are one place; `None` when a folder cannot be told.
    fn same(&self, other: &Slot) -> Option<bool> {
        if self.path == other.path {
            return Some(true);
        }
        if self.name != other.name {
            return Some(false);
        }
        match (&self.folder, &other.folder) {
            (Some(a), Some(b)) => Some(a == b),
            _ => None,
        }
    }

    fn may_be(&self, other: &Slot) -> bool {
        self.same(other) != Some(false)
    }
}

/// Each folder resolved once, for one decision.
#[derive(Default)]
struct Folders(RefCell<HashMap<PathBuf, Folder>>);

impl Folders {
    fn slot(&self, path: &Path) -> Slot {
        let folder = path.parent().unwrap_or(path);
        let mut known = self.0.borrow_mut();
        let resolved = known
            .entry(folder.to_path_buf())
            .or_insert_with(|| resolved_folder(folder).ok());
        Slot {
            path: path.to_path_buf(),
            folder: resolved.clone(),
            name: path.file_name().unwrap_or_default().to_os_string(),
        }
    }
}

/// A row waiting to move, `from` the place it recorded `to` the one it belongs at.
struct Waiting {
    from: Slot,
    to: Slot,
}

/// One row the skill has now, as the batch reads it.
#[derive(Debug)]
pub(crate) struct PlacedRow {
    pub key: String,
    /// The folder it belongs in, when that is another than the one it is in.
    moves_to: Option<&'static str>,
    /// Where it is live, or may be.
    pub place: Option<PathBuf>,
    /// The store has it `disabled`.
    pub disabled: bool,
}

/// One skill's waiting moves and live places: take it right before the write it decides,
/// as an earlier write of the same operation changes it.
pub(crate) struct LivePlaces<'a> {
    layout: &'a Placement,
    /// The skill's name, which is its folder's.
    name: &'a str,
    folders: Folders,
    waiting: Vec<Waiting>,
    live: Vec<Slot>,
    rows: Vec<PlacedRow>,
}

impl<'a> LivePlaces<'a> {
    /// The skill named `name`, whose rows are `stored` now and were recorded as `began`
    /// says when the operation began.
    pub fn of(
        layout: &'a Placement,
        name: &'a str,
        began: &[Recorded],
        stored: &[SkillTargetRecord],
        asked: &[Asked],
    ) -> Self {
        let mut places = Self {
            layout,
            name,
            folders: Folders::default(),
            waiting: Vec::new(),
            live: Vec::new(),
            rows: Vec::new(),
        };
        if !layout.any_harness_moves() {
            return places;
        }
        let now: Vec<Recorded> = stored.iter().map(Recorded::of).collect();
        for row in began.iter().chain(&now) {
            let from = places.folders.slot(&row.path);
            places.waiting.extend(places.waits(&row.key, from));
        }
        // Each place looked at once, however many rows recorded it.
        let mut seen: Vec<(Slot, bool)> = Vec::new();
        for row in stored {
            let slot = places.folders.slot(Path::new(&row.target_path));
            let question = asked.iter().find(|asked| asked.key == row.tool);
            let disabled = row.status == SyncStatus::Disabled;
            let live = question.is_none() && row.owns_artifact() && !disabled && {
                match seen
                    .iter()
                    .find(|(known, _)| known.same(&slot) == Some(true))
                {
                    Some((_, present)) => *present,
                    None => {
                        let present = is_present(&slot.path);
                        seen.push((slot.clone(), present));
                        present
                    }
                }
            };
            places.rows.push(PlacedRow {
                key: row.tool.clone(),
                moves_to: places.other_folder(&row.tool, &slot),
                place: question
                    .map(|asked| asked.path.clone())
                    .or_else(|| live.then(|| slot.path.clone())),
                disabled: disabled && question.is_none(),
            });
            if live {
                places.live.push(slot);
            }
        }
        for asked in asked {
            let slot = places.folders.slot(&asked.path);
            // One Enable took out is asked about with no row in the store.
            if stored.iter().all(|row| row.tool != asked.key) {
                places.rows.push(PlacedRow {
                    key: asked.key.clone(),
                    moves_to: places.other_folder(&asked.key, &slot),
                    place: Some(asked.path.clone()),
                    disabled: false,
                });
            }
            places.live.push(slot);
        }
        places
    }

    /// [`Self::of`] over the rows `store` has now.
    pub fn read(
        store: &SkillStore,
        layout: &'a Placement,
        (skill_id, name): (&str, &'a str),
        began: &[Recorded],
        asked: &[Asked],
    ) -> Result<Self> {
        let stored = if layout.any_harness_moves() {
            store.list_skill_targets(skill_id)?
        } else {
            Vec::new()
        };
        Ok(Self::of(layout, name, began, &stored, asked))
    }

    /// The row keyed `key` at `from` as one waiting to move, when it is.
    fn waits(&self, key: &str, from: Slot) -> Option<Waiting> {
        let to = self.layout.home_of(key)?.place_of(self.name).ok()?;
        let to = self.folders.slot(&to);
        (from.same(&to) != Some(true)).then_some(Waiting { from, to })
    }

    /// The folder a row keyed `key` recorded at `slot` belongs in, when that is not the
    /// one it is in, under whatever name.
    fn other_folder(&self, key: &str, slot: &Slot) -> Option<&'static str> {
        let home = self.layout.home_of(key)?;
        let there = self.folders.slot(&home.path.join(&slot.name));
        (slot.same(&there) != Some(true)).then_some(home.key)
    }

    /// The rows that belong in the folder keyed `folder` and are in another one,
    /// whatever their state.
    pub fn incoming(&self, folder: &str) -> Vec<&PlacedRow> {
        self.rows
            .iter()
            .filter(|row| row.moves_to == Some(folder))
            .collect()
    }

    /// Whether the row keyed `key` is in another folder than it belongs in.
    pub fn to_move(&self, key: &str) -> bool {
        self.rows
            .iter()
            .any(|row| row.key == key && row.moves_to.is_some())
    }

    /// The place that holds back a write of the row keyed `key` at `destination` (see
    /// the module docs), or `None` where it doubles no waiting Deployment.
    ///
    /// What the row deployed there itself (`deployed`, its evidence) is refreshed.
    /// Anything else there, something unreadable included, is not that.
    pub fn holding(&self, key: &str, destination: &Path, deployed: &Deployed) -> Option<&Path> {
        if !self.layout.any_harness_moves() {
            return None;
        }
        let written = self.folders.slot(destination);
        let live_at = |place: &Slot| {
            self.live
                .iter()
                .find(|live| live.may_be(place) && live.same(&written) != Some(true))
        };
        let itself = self.waits(key, written.clone());
        let holder = self.waiting.iter().chain(&itself).find_map(|row| {
            let at_its_place = written.may_be(&row.to).then(|| live_at(&row.from));
            let where_it_was = || written.may_be(&row.from).then(|| live_at(&row.to));
            at_its_place.flatten().or_else(|| where_it_was().flatten())
        })?;
        let refreshed = matches!(ownership::check(destination, deployed), Ok(Occupancy::Ours));
        (!refreshed).then_some(holder.path.as_path())
    }
}

#[cfg(test)]
#[path = "tests/live_places.rs"]
mod tests;
