//! The global folder settings as the operator sees and saves them: the shared-folder
//! preference, the both-folders choice and which Deployment folders are on.
//!
//! **Saving is not applying** (`CONTEXT.md` § Deployment decisions). A save here writes
//! the settings table and nothing else: no Deployment row, no skills folder, no project,
//! no redeploy journal entry. Where that leaves recorded Deployments somewhere else than
//! placement now says, they are pending moves, as after an upgrade.
//!
//! The preference and the both-folders choice decide what a stored selection **means**,
//! so each save runs under the mutation guard (an operation never sees half of it) and
//! writes the setting and the selection it goes with in one transaction. What was never
//! chosen stays so: an unconfigured selection is not turned into an explicit one unless
//! the operator was asked, an empty one stays empty, and one that cannot be read keeps
//! refusing until [`save_folder_selection`] replaces it.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::{
    add_once, global_layout, keys, selection_row, FolderSettings, PlacementSettings, SharedFolder,
    StoredSelection,
};
use crate::core::environment::HostRoots;
use crate::core::errors::SignalError;
use crate::core::mutation_guard;
use crate::core::placement::{
    global_serving_folder, is_shared_folder, loads_deployments, own_folder, readers_of_global_dir,
    DeploymentFolder, Placement, ScopeKind,
};
use crate::core::skill_store::SkillStore;
use crate::core::tool_adapters::reads::{DuplicateBehaviour, Precedence};
use crate::core::tool_adapters::{adapter_by_key, catalog_rows, reader_only_harnesses};

/// The global Deployment folders as Settings shows them: one card per folder, with one
/// switch each ([`save_folder_selection`]), and what turning the preference off asks.
/// Every answer is a registry fact, a detection or a saved setting, resolved here: no
/// surface derives a folder, a reader or a duplicate. Harnesses are named by key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct GlobalFolderCatalog {
    pub selection: FolderSelectionState,
    /// Every folder that serves a harness, detected or not, in registry order.
    pub folders: Vec<FolderCard>,
    /// The detected harnesses that would find a skill deployed to every folder that is
    /// on more than once, selected or not (spec Q20). A card's own duplicates are the
    /// entries naming it. About the folders deployed to from now on, not about copies
    /// an earlier deploy left elsewhere.
    pub seen_twice: Vec<SeenTwice>,
    /// What turning the shared-folder preference off has to ask (spec Q30), each one
    /// ticked to begin with. The answers go to [`SharedFolderPreferenceSave::Off`].
    /// Empty while the preference is off.
    pub own_folder_choices: Vec<OwnFolderChoice>,
}

/// Where the cards' on / off comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FolderSelectionState {
    /// Nothing was ever saved: a folder is on while it serves a detected harness.
    Unconfigured,
    Configured,
    /// The saved selection cannot be read. No card is on and every global deploy is
    /// refused until a selection is saved.
    Corrupt,
}

/// One global Deployment folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct FolderCard {
    /// The folder key: what the selection stores.
    pub key: &'static str,
    /// For display (`~/.agents/skills`).
    pub path: String,
    pub on: bool,
    /// The detected harnesses it serves. Like every list here, without the entry that
    /// stands for the shared folder itself, which is no harness.
    pub served: Vec<&'static str>,
    /// The other detected harnesses that see what is deployed here.
    pub readers: Vec<&'static str>,
    /// The detected harnesses with no folder of their own that it serves.
    pub reader_only: Vec<&'static str>,
    /// The harnesses it serves that are not detected.
    pub undetected: Vec<&'static str>,
}

/// One detected harness that reads more than one of the folders that are on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct SeenTwice {
    pub harness: &'static str,
    /// Folder keys (len >= 2).
    pub folders: Vec<&'static str>,
    /// What it does with a skill it finds twice.
    pub behaviour: DuplicateBehaviour,
    /// The copy in its own folder is known to win over the one in a shared folder, both
    /// being among `folders`: what changes in the shared one does not show there.
    /// `false` when another copy wins, or when which one does is not known.
    pub own_copy_wins: bool,
}

/// One detected harness served by a folder that is on, and the folder that would serve
/// it with the preference off. Several can have the same one (`~/.agents/skills` is
/// Codex's own, and a reader-only harness's only one): it is on when any is ticked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct OwnFolderChoice {
    pub harness: &'static str,
    pub folder: &'static str,
    /// For display.
    pub path: String,
}

/// A save of the shared-folder preference.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(tag = "preference", rename_all = "snake_case")]
pub enum SharedFolderPreferenceSave {
    /// A folder is on when it serves a harness whose folder was (spec Q26).
    On,
    /// With an answer for each of [`GlobalFolderCatalog::own_folder_choices`], no more
    /// and no fewer: anything else was asked about another state and is refused
    /// (`FOLDER_CHOICES_CHANGED`) with nothing saved.
    Off { answers: Vec<OwnFolderAnswer> },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
pub struct OwnFolderAnswer {
    pub harness: String,
    /// Whether the harness's own folder is to be on.
    pub on: bool,
}

/// Read-only. Detection is sampled here, so a catalog read earlier can be out of date:
/// [`save_shared_folder_preference`] checks the answers against its own.
pub fn global_folder_catalog(store: &SkillStore, roots: &HostRoots) -> Result<GlobalFolderCatalog> {
    let now = Folders::read(store, roots)?;
    let folders = now
        .layout
        .folders
        .iter()
        .map(|folder| FolderCard {
            key: folder.key,
            path: display_path(folder.key, roots),
            on: now.is_on(folder.key),
            served: harnesses(&folder.served),
            readers: harnesses(&folder.readers),
            reader_only: folder.reader_only.clone(),
            undetected: harnesses(&folder.undetected),
        })
        .collect();
    Ok(GlobalFolderCatalog {
        selection: match now.stored {
            StoredSelection::Unconfigured => FolderSelectionState::Unconfigured,
            StoredSelection::Configured(_) => FolderSelectionState::Configured,
            StoredSelection::Corrupt { .. } => FolderSelectionState::Corrupt,
        },
        folders,
        seen_twice: now.seen_twice(roots),
        own_folder_choices: now.own_folder_choices(roots),
    })
}

/// Save the shared-folder preference, and with it the selection that means under it
/// what the operator chose ([`SharedFolderPreferenceSave`]). Saving what is already in
/// force changes no folder.
pub fn save_shared_folder_preference(
    store: &SkillStore,
    roots: &HostRoots,
    save: SharedFolderPreferenceSave,
) -> Result<()> {
    mutation_guard::serialized(|| {
        let now = Folders::read(store, roots)?;
        let placing = PlacementSettings {
            prefer_shared_folders: save == SharedFolderPreferenceSave::On,
            ..now.settings.placing
        };
        let selection = match save {
            SharedFolderPreferenceSave::On if now.settings.placing.prefer_shared_folders => None,
            // The reader's own translation: a folder key that serves no one any more
            // stands for what serves its harnesses.
            SharedFolderPreferenceSave::On => {
                now.settings.selected_folders_under(&placing).configured()
            }
            SharedFolderPreferenceSave::Off { answers } => now.own_folders(roots, &answers)?,
        };
        write(store, &now.settings, &placing, selection)
    })
}

/// Save which shared folder serves a harness that reads both. No folder is turned on
/// or off by it: each such harness goes on reading the one that is on, and turning the
/// other on would deploy to everyone else that reads it. An unconfigured selection stays
/// whatever serves the detected harnesses, under the new choice.
pub fn save_both_folders(store: &SkillStore, both_folders: SharedFolder) -> Result<()> {
    mutation_guard::serialized(|| {
        let now = FolderSettings::read(store)?;
        // As it is meant now. Under the new choice a row an older version stored by
        // harness would mean the other folder.
        let selection = if now.placing.prefer_shared_folders {
            now.selected_folders().configured()
        } else {
            None
        };
        let placing = PlacementSettings {
            both_folders,
            ..now.placing
        };
        write(store, &now, &placing, selection)
    })
}

/// Save the folders that are on: exactly `folders`, replacing whatever was stored, a
/// selection that could not be read included. None is a selection too: deploy nowhere.
/// Each is a [`FolderCard::key`] in force; any other key names no folder now and the
/// save is refused (`NOT_FOUND` of kind `folder`).
pub fn save_folder_selection(store: &SkillStore, folders: &[String]) -> Result<()> {
    mutation_guard::serialized(|| {
        let now = FolderSettings::read(store)?;
        let serves = |folder: &str| {
            catalog_rows()
                .any(|harness| global_serving_folder(&now.placing, harness.key()) == Some(folder))
        };
        if let Some(unknown) = folders.iter().find(|folder| !serves(folder)) {
            bail!(SignalError::NotFound {
                kind: "folder".to_string(),
                id: unknown.clone(),
            });
        }
        let folders = folders.iter().cloned().fold(Vec::new(), add_once);
        write(store, &now, &now.placing, Some(folders))
    })
}

/// Write `placing` and, when there is one to write, the `selection` of folders that
/// goes with it, over what was stored (`now`), in one transaction.
fn write(
    store: &SkillStore,
    now: &FolderSettings,
    placing: &PlacementSettings,
    selection: Option<Vec<String>>,
) -> Result<()> {
    let selection = selection
        .map(|folders| selection_row(&now.keep_retired_keys(folders, placing)))
        .transpose()?;
    let mut rows = vec![
        (
            keys::PREFER_SHARED_FOLDERS,
            if placing.prefer_shared_folders {
                "true"
            } else {
                "false"
            },
        ),
        (
            keys::BOTH_FOLDERS,
            match placing.both_folders {
                SharedFolder::Agents => "agents",
                SharedFolder::Claude => "claude",
            },
        ),
    ];
    if let Some((key, value)) = &selection {
        rows.push((key, value));
    }
    store.write_settings(&[], &rows)
}

/// The folder settings in force and what they mean on this machine, read once.
struct Folders {
    settings: FolderSettings,
    layout: Placement,
    stored: StoredSelection,
}

impl Folders {
    fn read(store: &SkillStore, roots: &HostRoots) -> Result<Folders> {
        let settings = FolderSettings::read(store)?;
        Ok(Folders {
            layout: global_layout(&settings.placing, roots),
            stored: settings.selected_folders(),
            settings,
        })
    }

    /// Whether a global deploy goes to the folder (`effective_global_tool_targets`).
    fn is_on(&self, folder: &str) -> bool {
        match &self.stored {
            StoredSelection::Configured(on) => on.iter().any(|key| key == folder),
            StoredSelection::Unconfigured => self
                .layout
                .folder(folder)
                .is_some_and(|folder| !folder.served.is_empty()),
            StoredSelection::Corrupt { .. } => false,
        }
    }

    fn seen_twice(&self, roots: &HostRoots) -> Vec<SeenTwice> {
        // A folder nobody detected is reached through is on and not deployed to.
        let deployed: Vec<(&'static str, Vec<&'static str>)> = self
            .layout
            .folders
            .iter()
            .filter(|folder| self.is_on(folder.key) && self.layout.folder_reachable(folder.key))
            .map(|folder| {
                let mut readers =
                    readers_of_global_dir(roots, self.layout.installed(), &folder.path);
                readers.retain(|reader| loads_deployments(reader, folder.mode));
                (folder.key, readers)
            })
            .collect();
        let adapters = catalog_rows()
            .filter(|adapter| adapter.as_virtual_group().is_none())
            .map(|adapter| (adapter.key(), adapter.reads));
        let readers = reader_only_harnesses()
            .into_iter()
            .map(|reader| (reader.key, reader.reads));
        adapters
            .chain(readers)
            .filter_map(|(harness, reads)| {
                let folders: Vec<&'static str> = deployed
                    .iter()
                    .filter(|(_, readers)| readers.contains(&harness))
                    .map(|(folder, _)| *folder)
                    .collect();
                // The fact is about the harness's own folder beside a shared one.
                let own = own_folder(ScopeKind::Global, harness);
                let own_copy_wins = reads.precedence == Precedence::Own
                    && folders.iter().any(|folder| Some(*folder) == own)
                    && folders
                        .iter()
                        .any(|folder| Some(*folder) != own && is_shared_folder(folder));
                (folders.len() > 1).then_some(SeenTwice {
                    harness,
                    folders,
                    behaviour: reads.duplicates,
                    own_copy_wins,
                })
            })
            .collect()
    }

    fn own_folder_choices(&self, roots: &HostRoots) -> Vec<OwnFolderChoice> {
        if !self.settings.placing.prefer_shared_folders {
            return Vec::new();
        }
        self.layout
            .folders
            .iter()
            .filter(|folder| self.is_on(folder.key))
            .flat_map(|folder| choices_in(folder, roots))
            .collect()
    }

    /// The folders that are on once the preference is off, as answered: where a folder
    /// was on, the own folders of the harnesses it served that are ticked. One that
    /// serves nobody detected was not asked about and stays, unless it is the own folder
    /// of a harness another one served: then the answers about it decide. `None` leaves the
    /// selection as it is stored: unreadable, or never made with nobody to ask about.
    fn own_folders(
        &self,
        roots: &HostRoots,
        answers: &[OwnFolderAnswer],
    ) -> Result<Option<Vec<String>>> {
        let ticked: BTreeMap<&str, bool> = answers
            .iter()
            .map(|answer| (answer.harness.as_str(), answer.on))
            .collect();
        let asked = self.own_folder_choices(roots);
        let answered = ticked.len() == answers.len()
            && ticked.len() == asked.len()
            && asked
                .iter()
                .all(|choice| ticked.contains_key(choice.harness));
        if !answered {
            bail!(SignalError::FolderChoicesChanged);
        }
        let on: Vec<&str> = match &self.stored {
            StoredSelection::Corrupt { .. } => return Ok(None),
            StoredSelection::Unconfigured if asked.is_empty() => return Ok(None),
            // In the order it is stored.
            StoredSelection::Configured(on) => on.iter().map(String::as_str).collect(),
            StoredSelection::Unconfigured => {
                let keys = self.layout.folders.iter().map(|folder| folder.key);
                keys.filter(|key| self.is_on(key)).collect()
            }
        };
        let mut folders: Vec<String> = Vec::new();
        for key in on {
            let choices = self
                .layout
                .folder(key)
                .filter(|_| self.settings.placing.prefer_shared_folders)
                .map_or(Vec::new(), |folder| choices_in(folder, roots));
            if choices.is_empty() && !asked.iter().any(|choice| choice.folder == key) {
                folders = add_once(folders, key);
            }
            folders = choices
                .iter()
                .filter(|choice| ticked[choice.harness])
                .map(|choice| choice.folder)
                .fold(folders, add_once);
        }
        Ok(Some(folders))
    }
}

/// The detected harnesses `folder` serves, each with its own folder.
fn choices_in(folder: &DeploymentFolder, roots: &HostRoots) -> Vec<OwnFolderChoice> {
    harnesses(&folder.served)
        .into_iter()
        .chain(folder.reader_only.iter().copied())
        .filter_map(|harness| {
            let own = own_folder_of(harness)?;
            Some(OwnFolderChoice {
                harness,
                folder: own,
                path: display_path(own, roots),
            })
        })
        .collect()
}

/// `harness`'s own folder; a reader-only harness has its group's and no other.
fn own_folder_of(harness: &str) -> Option<&'static str> {
    own_folder(ScopeKind::Global, harness).or_else(|| {
        let reader = reader_only_harnesses()
            .into_iter()
            .find(|reader| reader.key == harness)?;
        own_folder(ScopeKind::Global, reader.group.entry_id().as_key())
    })
}

/// `keys` without a virtual group's entry, which stands for a folder.
fn harnesses(keys: &[&'static str]) -> Vec<&'static str> {
    let is_group =
        |key: &str| adapter_by_key(key).is_some_and(|entry| entry.as_virtual_group().is_some());
    keys.iter().copied().filter(|key| !is_group(key)).collect()
}

fn display_path(folder: &str, roots: &HostRoots) -> String {
    adapter_by_key(folder).map_or_else(String::new, |entry| entry.skills_dir.display(roots))
}

#[cfg(test)]
#[path = "../tests/folder_settings.rs"]
mod tests;
