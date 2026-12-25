//! Bounded first-parent history for an explicitly selected local repository.
//! Every continuation names an immutable commit, not a branch + skip count.
use super::{Error, Repository};
use git2::{ErrorCode, ObjectType, Oid};
use std::path::PathBuf;

pub const HISTORY_PAGE_SIZE: usize = 32;
const MAX_COMMIT_OBJECT_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCursor {
    root: PathBuf,
    id: Oid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitSummary {
    pub id: String,
    pub author: String,
    pub subject: String,
    /// Bounded preview only; never HTML and never a link/command target.
    pub message: String,
    pub parent_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPage {
    pub start: Option<HistoryCursor>,
    pub entries: Vec<CommitSummary>,
    pub older: Option<HistoryCursor>,
}

impl Repository {
    /// Diff exactly one immutable commit against its first parent (or the
    /// empty tree for a root commit). No HEAD, index or working file is used.
    /// Only a full SHA-1 object ID is accepted, never a revision expression.
    pub fn history_patch(&self, full_id: &str) -> Result<String, Error> {
        if full_id.len() != 40 || !full_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::UnsupportedRepository("history diff requires one full commit ID"));
        }
        let id = Oid::from_str(full_id)?;
        let repo = self.open_inner()?;
        let commit = bounded_commit(&repo, id)?;
        let tree = commit.tree()?;
        let parent_tree = if commit.parent_count() == 0 {
            None
        } else {
            Some(bounded_commit(&repo, commit.parent_id(0)?)?.tree()?)
        };
        let mut opts = git2::DiffOptions::new();
        opts.include_typechange(true)
            .ignore_submodules(true)
            .max_size(super::MAX_DIFF_FILE_BYTES)
            .context_lines(3);
        let diff = repo.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut opts))?;
        if diff.deltas().len() > super::MAX_STATUS_ENTRIES {
            return Err(Error::TooManyChanges(diff.deltas().len()));
        }
        super::render_patch(&diff)
    }

    /// Read up to 32 commits following only first parents. None starts at
    /// current HEAD; a continuation (including the original page's start)
    /// stays anchored even if another process commits or switches branches.
    pub fn history(&self, start: Option<&HistoryCursor>) -> Result<HistoryPage, Error> {
        let repo = self.open_inner()?;
        let first = match start {
            Some(cursor) if cursor.root == self.root() => cursor.id,
            Some(_) => return Err(Error::UnsupportedRepository("history cursor belongs to another repository")),
            None => match repo.head() {
                Ok(head) => head.target().ok_or(Error::UnsupportedRepository("HEAD does not name a commit"))?,
                Err(e) if e.code() == ErrorCode::UnbornBranch => {
                    return Ok(HistoryPage { start: None, entries: Vec::new(), older: None });
                }
                Err(e) => return Err(e.into()),
            },
        };
        let cursor = |id| HistoryCursor { root: self.root().to_owned(), id };
        let mut entries = Vec::new();
        let mut next = Some(first);
        while let Some(id) = next {
            if entries.len() == HISTORY_PAGE_SIZE { break; }
            let c = bounded_commit(&repo, id)?;
            let subject = bounded_text(c.summary_bytes().unwrap_or_default(), 180, false);
            let subject = if subject.trim().is_empty() { "(no subject)".into() } else { subject };
            entries.push(CommitSummary {
                id: id.to_string(),
                subject,
                author: bounded_text(c.author().name_bytes(), 128, false),
                message: bounded_text(c.message_bytes(), 2048, true),
                parent_count: c.parent_count(),
            });
            next = if c.parent_count() == 0 { None } else { Some(c.parent_id(0)?) };
        }
        Ok(HistoryPage {
            start: Some(cursor(first)),
            entries,
            older: next.map(cursor),
        })
    }
}

fn bounded_commit(repo: &git2::Repository, id: Oid) -> Result<git2::Commit<'_>, Error> {
    let (size, kind) = repo.odb()?.read_header(id)?;
    if kind != ObjectType::Commit || size > MAX_COMMIT_OBJECT_BYTES {
        return Err(Error::UnsupportedRepository("invalid or over-budget history commit"));
    }
    Ok(repo.find_commit(id)?)
}

fn bounded_text(bytes: &[u8], max_chars: usize, multiline: bool) -> String {
    // Four bytes per scalar suffices; avoid first converting a whole commit
    // object or displaying untrusted bidi/control sequences in the native UI.
    let prefix = &bytes[..bytes.len().min(max_chars * 4 + 4)];
    let decoded = String::from_utf8_lossy(prefix);
    let mut chars = decoded.chars();
    let mut result = String::new();
    for ch in chars.by_ref().take(max_chars) {
        result.push(match ch {
            '\n' if multiline => '\n',
            '\r' | '\n' | '\t' => ' ',
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' |
            '\u{2066}'..='\u{2069}' => '\u{fffd}',
            c if c.is_control() => '\u{fffd}',
            c => c,
        });
    }
    if chars.next().is_some() || prefix.len() != bytes.len() { result.push('…'); }
    result
}
