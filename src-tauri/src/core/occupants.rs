//! The **reported occupants**: every folder the app itself reported standing
//! in a sync target's way — a `TARGET_EXISTS` row of the one overwrite ask
//! (`sync_engine::Occupant::observe`, where the collision is observed) — or
//! asked about as a redeploy's edited old copy (round 20 #70).
//!
//! The ask lets the operator look before answering: Reveal in Finder
//! (`core::log_reveal::admit_reveal_path`) and a read of the occupant's files
//! against the skill (`core::skill_files::list_occupant_files`). Both admit
//! **only** a path recorded here, exactly as reported — never a path inside
//! one, above one or beside one — so the read and the reveal reach nothing
//! the backend did not itself put in front of the operator.
//!
//! The record lives as long as the process (the asks and the Notifications
//! history that can re-raise one are session state) and holds the most
//! recent [`CAPACITY`] occupants: an older one is no longer admitted, and its
//! row says so (`NOT_FOUND` `occupant`). The app does not bound how many
//! folders one action can meet (skills × projects × harness folders): in an
//! ask about more than [`CAPACITY`] distinct folders, more than a person can
//! answer row by row, the earliest rows lose Reveal and their contents, and
//! can still be answered. Nothing here is ever acted on: it admits reads and
//! reveals, never a write or a removal.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// How many reported occupants are remembered.
pub(crate) const CAPACITY: usize = 16_384;

/// The reported paths and the order of their latest reports.
struct Record {
    by_path: BTreeMap<PathBuf, u64>,
    by_order: BTreeMap<u64, PathBuf>,
    next: u64,
}

impl Record {
    const fn new() -> Self {
        Self {
            by_path: BTreeMap::new(),
            by_order: BTreeMap::new(),
            next: 0,
        }
    }

    fn report(&mut self, path: &Path) {
        let path = normal(path);
        if let Some(earlier) = self.by_path.insert(path.clone(), self.next) {
            self.by_order.remove(&earlier);
        }
        self.by_order.insert(self.next, path);
        self.next += 1;
        while self.by_order.len() > CAPACITY {
            if let Some((_, oldest)) = self.by_order.pop_first() {
                self.by_path.remove(&oldest);
            }
        }
    }

    fn holds(&self, path: &Path) -> bool {
        self.by_path.contains_key(&normal(path))
    }
}

static REPORTED: Mutex<Record> = Mutex::new(Record::new());

fn record() -> MutexGuard<'static, Record> {
    REPORTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The spelling an occupant is recorded and matched by: its components
/// (a trailing separator dropped), never resolved.
fn normal(path: &Path) -> PathBuf {
    path.components().collect()
}

/// Record that the app reported `path` as an occupant in an ask.
pub(crate) fn report(path: &Path) {
    record().report(path);
}

/// Every occupant still recorded, oldest first.
pub fn reported() -> Vec<PathBuf> {
    record().by_order.values().cloned().collect()
}

/// Whether `path`, spelled as reported, is a recorded occupant.
pub fn is_reported(path: &Path) -> bool {
    record().holds(path)
}

#[cfg(test)]
#[path = "tests/occupants.rs"]
mod tests;
