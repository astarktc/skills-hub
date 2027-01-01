//! One live place per harness: for one skill, a new write gives no harness a second
//! folder it is deployed in.
//!
//! With the shared-folder preference on, a harness is served by one folder while its
//! Deployment may still be in another, until the redeploy moves it. It reads both, so
//! the skill live in both is shown twice. A write that would make it so is
//! **withheld**: the row keeps its state and the report names the place that holds it
//! back. Only the redeploy moves an artifact or collapses the rows (spec Q24); two
//! places that exist already are left as they are.
//!
//! **Places, not keys.** [`LivePlaces::holding`] is the one predicate, and it is
//! decided from where the write lands and what the skill's rows *recorded*. A key names
//! the folder its harness has now, which a registry correction or a legacy row makes
//! another than the one its Deployment is in.
//!
//! - Writing at D gives D to the harness of the row written, of every row that recorded
//!   D, and of every row whose harness D's folder serves.
//! - Each of them has, besides, the place its own row recorded, and the folders that
//!   serve it and that are its own.
//! - The skill live at any of those but D withholds the write.
//!
//! | The rows | The answer |
//! |---|---|
//! | two recorded D (a folder harnesses once shared) | judged for both harnesses |
//! | one recorded D by another spelling (an aliased folder) | the same: the physical folder and the leaf name, for a missing entry too ([`At`]) |
//! | one is still where a corrected harness used to be | not moved: it holds the folder it belongs in |
//! | one recorded neither D nor a folder of a harness given D | nothing |
//! | no installed harness reaches the row (`Placement::row_reachable`) | it is given nothing, as the redeploy leaves it. What it recorded still holds another harness whose folder it is in. Detected later, its harness may have two places until the redeploy |
//! | nothing is at the recorded place | it holds nothing |
//! | the recorded place cannot be read | it may hold the Deployment, so it holds (`artifact_removal::is_present`) |
//! | its folder cannot be resolved | compared by spelling alone |
//! | the row written deployed what is at D | refreshed: no new place |
//! | an unanswered question is about the place ([`Asked`]) | it holds: the answer may deploy it there |
//!
//! Every writer of a global row asks right before it writes: the global batch
//! (`global_sync::run_planned`, so Install, Import, Retry, an ask's answers and both
//! grains of Enable), Propagation and its ask's answers (`core::propagation`). The
//! redeploy does not, being the one that moves; Library move re-makes only a link that
//! is there, so it makes no place. A folder no row records is no Deployment here.
//!
//! The answer only ever withholds: no row lends another its ownership or is settled by
//! another's write. While every harness is served by its own folder nothing is held,
//! and nothing is read.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::artifact_removal::is_present;
use super::ownership::{self, Deployed, Occupancy};
use super::placement::{HarnessPlacement, Placement};
use super::removal_fence::EntryId;
use super::skill_store::{SkillStore, SkillTargetRecord};
use super::sync_status::SyncStatus;

/// A row whose write met a folder in its way during this operation: the operator is
/// asked about `path` and has not answered.
#[derive(Debug)]
pub(crate) struct Asked {
    pub key: String,
    pub path: PathBuf,
}

/// Where an entry is or would be: its folder by physical identity, and its name there.
#[derive(Debug)]
struct At {
    path: PathBuf,
    /// The deepest folder on the way that exists, and the rest of the path below it;
    /// `None` when one of them cannot be resolved.
    slot: Option<(EntryId, PathBuf)>,
}

impl At {
    fn of(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            slot: Self::slot(path),
        }
    }

    fn slot(path: &Path) -> Option<(EntryId, PathBuf)> {
        let mut folder = path.parent()?;
        let mut rest = PathBuf::from(path.file_name()?);
        loop {
            match folder.canonicalize() {
                Ok(resolved) => return Some((EntryId::of(&resolved).ok().flatten()?, rest)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    rest = Path::new(folder.file_name()?).join(rest);
                    folder = folder.parent()?;
                }
                Err(_) => return None,
            }
        }
    }

    fn same(&self, other: &At) -> bool {
        self.path == other.path || (self.slot.is_some() && self.slot == other.slot)
    }

    /// Whether the entry is directly in `folder`.
    fn is_in(&self, folder: &Path) -> bool {
        self.path
            .file_name()
            .is_some_and(|name| self.same(&At::of(&folder.join(name))))
    }
}

/// One row of the skill, as the rule reads it.
#[derive(Debug)]
pub(crate) struct PlacedRow<'a> {
    pub key: String,
    at: At,
    /// The row's harness and its two folders, when something installed reaches it.
    harness: Option<&'a HarnessPlacement>,
    /// Whether the skill is live at the recorded place, or may be.
    live: bool,
    /// The store has it `disabled`.
    pub disabled: bool,
}

impl PlacedRow<'_> {
    /// Where the row's Deployment is live, or may be.
    pub fn place(&self) -> Option<&Path> {
        self.live.then_some(self.at.path.as_path())
    }

    /// Whether the redeploy still has to move it: it was recorded elsewhere than in
    /// the folder serving its harness.
    fn to_move(&self) -> bool {
        self.harness
            .is_some_and(|harness| !self.at.is_in(&harness.path))
    }
}

/// Where one skill is live, each place looked at once: take it right before the write
/// it decides, as an earlier write of the same operation changes it.
pub(crate) struct LivePlaces<'a> {
    layout: &'a Placement,
    rows: Vec<PlacedRow<'a>>,
}

impl<'a> LivePlaces<'a> {
    /// The places of the skill whose stored rows are `stored`.
    pub fn of(layout: &'a Placement, stored: &[SkillTargetRecord], asked: &[Asked]) -> Self {
        let placed = |key: &str, path: &Path, live: bool, disabled: bool| PlacedRow {
            key: key.to_string(),
            at: At::of(path),
            harness: layout.harness(key).filter(|_| layout.row_reachable(key)),
            live,
            disabled,
        };
        let mut rows = Vec::new();
        if layout.any_harness_moves() {
            rows.extend(asked.iter().map(|a| placed(&a.key, &a.path, true, false)));
            for row in stored {
                if asked.iter().any(|asked| asked.key == row.tool) {
                    continue;
                }
                let disabled = row.status == SyncStatus::Disabled;
                let path = Path::new(&row.target_path);
                let live = row.owns_artifact() && !disabled && is_present(path);
                rows.push(placed(&row.tool, path, live, disabled));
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

    /// The rows that belong in the folder keyed `folder` and were recorded in another
    /// one, whatever their state.
    pub fn incoming(&self, folder: &str) -> Vec<&PlacedRow<'a>> {
        self.rows
            .iter()
            .filter(|row| row.to_move() && row.harness.is_some_and(|h| h.folder_key == folder))
            .collect()
    }

    /// Whether the row keyed `key` is one the redeploy still has to move.
    pub fn to_move(&self, key: &str) -> bool {
        self.rows.iter().any(|row| row.key == key && row.to_move())
    }

    /// The place that holds back a write of the row keyed `key` at `destination` (see
    /// the module docs), or `None` where it makes no second place.
    ///
    /// What the row deployed there itself (`deployed`, its evidence) is refreshed.
    /// Anything else there, something unreadable included, is not that.
    pub fn holding(&self, key: &str, destination: &Path, deployed: &Deployed) -> Option<&Path> {
        if self.rows.is_empty() {
            return None;
        }
        let destination_at = At::of(destination);
        let given = self.rows.iter().filter_map(|row| {
            let harness = row.harness?;
            let given = row.at.same(&destination_at) || destination_at.is_in(&harness.path);
            given.then_some((row.key.as_str(), harness))
        });
        let holder = self
            .layout
            .harness(key)
            .map(|harness| (key, harness))
            .into_iter()
            .chain(given)
            .find_map(|(key, harness)| {
                self.rows
                    .iter()
                    .filter(|row| row.live && !row.at.same(&destination_at))
                    .find(|row| {
                        row.key == key
                            || row.at.is_in(&harness.path)
                            || row.at.is_in(&harness.own_path)
                    })
            })?;
        let there = matches!(ownership::check(destination, deployed), Ok(Occupancy::Ours));
        (!there).then(|| holder.place()).flatten()
    }
}

#[cfg(test)]
#[path = "tests/live_places.rs"]
mod tests;
