//! The **shown copies**: what stood at an edited old copy's path when the app
//! asked about it (`core::redeploy`'s edited-copy question), kept so that the
//! answer is applied to that and nothing else.
//!
//! Each question gets its own random token ([`issue`]). The client only
//! echoes it: it names a record held here — the question it was issued for
//! (its id and the path shown), the folder's physical identity and its
//! Content identity, both read when it was asked — and says nothing about the
//! folder by itself. An answer is admitted only with the token issued for
//! exactly its question ([`shown`]), and applied only while the folder at the
//! path still matches both identities ([`ShownCopy::still_there`]).
//!
//! **What a match proves.** The entry at the path has the same index on the
//! same volume and the same skill content as when the operator was asked. An
//! index can be reused once its folder is deleted, so this is not proof of
//! the very same directory: another folder with the same content under a
//! reused index matches, and is what the operator was shown. What Content
//! identity leaves out is not compared either: `.git`, `.gitignore` and the
//! other names `skill_files::is_ignored` skips, links inside the folder, and
//! permissions. A change to those alone does not make an answer stale.
//!
//! The record lives as long as the process and holds the most recent
//! [`CAPACITY`] questions. A token that is unknown, evicted or from an
//! earlier process admits nothing. The record authorises nothing by itself:
//! it only withholds an answer the removal's own rules would still have to
//! admit.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use uuid::Uuid;

use super::content_identity::{self, Comparison, Source};
use super::redeploy::JournaledEntry;

/// How many questions are remembered: one for each folder an ask can report.
const CAPACITY: usize = super::occupants::CAPACITY;

/// The folder one question was asked about, as it was when it was asked.
#[derive(Clone, Debug)]
pub(crate) struct ShownCopy {
    token: String,
    /// The question it was issued for: what its answer names.
    pub(crate) question: String,
    path: PathBuf,
    /// Its physical identity.
    pub(crate) entry: JournaledEntry,
    content: String,
}

impl ShownCopy {
    /// Whether the folder at the path is, now, what was shown (see the
    /// module docs). One that cannot be read is not.
    pub(crate) fn still_there(&self) -> bool {
        matches!(JournaledEntry::of(&self.path), Ok(Some(now)) if now == self.entry)
            && content_identity::compare_recorded(&self.content, &self.path) == Comparison::Same
    }
}

static SHOWN: Mutex<VecDeque<ShownCopy>> = Mutex::new(VecDeque::new());

fn record() -> MutexGuard<'static, VecDeque<ShownCopy>> {
    SHOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Read what the question `question` shows at `path` now, and issue its
/// token. `None` when that cannot be read: an answer to the question then has
/// nothing to be checked against, and is refused.
pub(crate) fn issue(question: &str, path: &Path) -> Option<String> {
    let entry = JournaledEntry::of(path).ok().flatten()?;
    let content = content_identity::read(Source::Directory(path))?;
    let token = Uuid::new_v4().to_string();
    let mut shown = record();
    if shown.len() == CAPACITY {
        shown.pop_front();
    }
    shown.push_back(ShownCopy {
        token: token.clone(),
        question: question.to_string(),
        path: path.to_path_buf(),
        entry,
        content,
    });
    Some(token)
}

/// What the question `question` at `path` showed, when `token` was issued
/// for it.
pub(crate) fn shown(token: Option<&str>, question: &str, path: &str) -> Option<ShownCopy> {
    let token = token?;
    record()
        .iter()
        .rev()
        .find(|shown| shown.token == token)
        .filter(|shown| shown.question == question && shown.path == Path::new(path))
        .cloned()
}
