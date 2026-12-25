//! Read-only inspection for an explicitly selected, ordinary local Git checkout.
//!
//! Uses Rust bindings to libgit2. No subprocesses, hook execution,
//! external diff/textconv commands, staging, index refresh writes, or fetches.
//! The caller should run Git scans away from the GUI thread.
//!
//! Linked worktrees, separate gitdirs, bare repositories, submodule status,
//! and external clean/smudge drivers are not supported by this first adapter.
//! Rename similarity discovery is disabled: renames may appear as add/delete.

use std::fmt;
use std::path::{Component, Path, PathBuf};
mod conflict;
mod history;
pub use history::{CommitSummary, HistoryCursor, HistoryPage, HISTORY_PAGE_SIZE};
pub use conflict::{Conflict,ConflictSnapshot,StageSnapshot,Choice,ConflictRegion,MergeEdit,MergePlan};

/// Maximum number of changed paths returned for one scan.
pub const MAX_STATUS_ENTRIES: usize = 50_000;
/// Maximum size of a rendered patch (before conversion to display text).
pub const MAX_PATCH_BYTES: usize = 2 * 1024 * 1024;
/// Files larger than this are shown by libgit2 as binary, not rendered as text.
pub const MAX_DIFF_FILE_BYTES: i64 = 8 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Git(git2::Error),
    NotRepository,
    UnsupportedRepository(&'static str),
    InvalidPath,
    UnsupportedPathEncoding,
    TooManyChanges(usize),
    PatchTooLarge,
    UnreadablePath(PathBuf),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "Git workspace access: {err}"),
            Self::Git(err) => write!(f, "Git inspection: {err}"),
            Self::NotRepository => write!(f, "Selected folder is not a Git repository root."),
            Self::UnsupportedRepository(reason) => write!(f, "Unsupported Git checkout: {reason}"),
            Self::InvalidPath => write!(f, "Provide one file path inside the selected Git checkout."),
            Self::UnsupportedPathEncoding => write!(f, "File path encoding cannot be represented on this platform."),
            Self::TooManyChanges(count) => write!(f, "Git reports {count} changed paths (limit {MAX_STATUS_ENTRIES})."),
            Self::PatchTooLarge => write!(f, "Patch exceeds {MAX_PATCH_BYTES} bytes; open the file instead."),
            Self::UnreadablePath(path) => write!(f, "Git cannot read path {}", path.display()),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Git(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<git2::Error> for Error {
    fn from(err: git2::Error) -> Self {
        Self::Git(err)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Unchanged,
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
    Untracked,
    Ignored,
}

impl Change {
    /// Conventional Git short-status character; untracked and ignored paths
    /// are reported in the working tree column only.
    pub fn code(self) -> char {
        match self {
            Self::Unchanged => ' ',
            Self::Modified => 'M',
            Self::Added => 'A',
            Self::Deleted => 'D',
            Self::Renamed => 'R',
            Self::Copied => 'C',
            Self::TypeChanged => 'T',
            Self::Unmerged => 'U',
            Self::Untracked => '?',
            Self::Ignored => '!',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    /// Path relative to the explicit repository root.
    pub path: PathBuf,
    pub index: Change,
    pub worktree: Change,
    pub original_path: Option<PathBuf>,
    /// For unmerged rows, the classification from the three Git index stages.
    pub conflict: Option<Conflict>,
}

impl StatusEntry {
    /// Two-column Code OSS-style status for display. Untracked and ignored
    /// rows are rendered as ?? or !!, while a staged/unstaged change remains
    /// distinct. Unmerged rows use Git's two-character conflict classification.
    pub fn xy(&self) -> [char; 2] {
        if let Some(conflict) = self.conflict {
            return conflict.xy();
        }
        match (self.index, self.worktree) {
            (Change::Unchanged, Change::Untracked) => ['?', '?'],
            (Change::Unchanged, Change::Ignored) => ['!', '!'],
            (index, worktree) => [index.code(), worktree.code()],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSide {
    /// HEAD → index (or an empty tree for an unborn branch).
    Staged,
    /// Index → current worktree. Includes untracked content.
    Unstaged,
    /// Read the unmerged index stages for this path.
    Conflict,
}

#[derive(Debug, Clone)]
pub struct Repository {
    root: PathBuf,
}

impl Repository {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, Error> {
        let root = root.as_ref().canonicalize()?;
        let handle = Self { root };
        handle.open_inner()?;
        Ok(handle)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A fresh handle is loaded on every request, so external Git operations are
    /// seen without a refresh-write to the user's index.
    fn open_inner(&self) -> Result<git2::Repository, Error> {
        let meta = match std::fs::symlink_metadata(self.root.join(".git")) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::NotRepository);
            }
            Err(err) => return Err(err.into()),
        };
        if !meta.file_type().is_dir() {
            return Err(Error::UnsupportedRepository("linked or separate Git directory"));
        }
        for relative in [
            ".git/commondir",
            ".git/objects/info/alternates",
            ".git/objects/info/http-alternates",
        ] {
            match std::fs::symlink_metadata(self.root.join(relative)) {
                Ok(_) => {
                    return Err(Error::UnsupportedRepository("shared object store or metadata"));
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        let repo = git2::Repository::open_ext(
            &self.root,
            git2::RepositoryOpenFlags::NO_SEARCH,
            std::iter::empty::<&Path>(),
        )?;
        let workdir = repo.workdir().ok_or(Error::UnsupportedRepository("bare repository"))?;
        if workdir.canonicalize()? != self.root
            || repo.path().canonicalize()? != self.root.join(".git").canonicalize()?
        {
            return Err(Error::UnsupportedRepository("metadata or worktree outside selected folder"));
        }
        Ok(repo)
    }

    pub fn status(&self) -> Result<Vec<StatusEntry>, Error> {
        let repo = self.open_inner()?;
        let mut opts = git2::StatusOptions::new();
        opts.show(git2::StatusShow::IndexAndWorkdir)
            .include_untracked(true)
            .recurse_untracked_dirs(true)
            .include_ignored(false)
            .exclude_submodules(true)
            .renames_head_to_index(false)
            .renames_index_to_workdir(false)
            .update_index(false);
        let statuses = repo.statuses(Some(&mut opts))?;
        if statuses.len() > MAX_STATUS_ENTRIES {
            return Err(Error::TooManyChanges(statuses.len()));
        }
        let mut out = Vec::with_capacity(statuses.len());
        let mut conflict_index = None;
        for entry in statuses.iter() {
            let flags = entry.status();
            let (index, worktree) = decode_changes(flags);
            let path = path_from_bytes(entry.path_bytes())?;
            if flags.contains(git2::Status::WT_UNREADABLE) {
                return Err(Error::UnreadablePath(path));
            }
            ensure_no_external_filter(&repo, &path)?;
            let original_path = if index == Change::Renamed || worktree == Change::Renamed {
                entry.head_to_index()
                    .filter(|d| d.status() == git2::Delta::Renamed)
                    .or_else(|| entry.index_to_workdir().filter(|d| d.status() == git2::Delta::Renamed))
                    .and_then(|d| d.old_file().path_bytes())
                    .map(path_from_bytes)
                    .transpose()?
            } else {
                None
            };
            let conflict = if flags.contains(git2::Status::CONFLICTED) {
                if conflict_index.is_none() {
                    conflict_index = Some(repo.index()?);
                }
                let stages = conflict_index.as_ref().unwrap().conflict_get(&path)?;
                Some(Conflict::from_stages(&stages)?)
            } else {
                None
            };
            out.push(StatusEntry { path, original_path, index, worktree, conflict });
        }
        Ok(out)
    }

    pub fn conflict_snapshot(&self,path:impl AsRef<Path>)->Result<ConflictSnapshot,Error>{
        let path=self.check_path(path.as_ref())?;
        let repo=self.open_inner()?;
        ensure_no_external_filter(&repo,&path)?;
        conflict::snapshot(&repo,&path)
    }

    pub fn diff(&self, path: impl AsRef<Path>, side: DiffSide) -> Result<String, Error> {
        let path = self.check_path(path.as_ref())?;
        let repo = self.open_inner()?;
        ensure_no_external_filter(&repo, &path)?;
        let mut opts = git2::DiffOptions::new();
        opts.disable_pathspec_match(true)
            .include_ignored(false)
            .ignore_submodules(true)
            .include_typechange(true)
            .update_index(false)
            .max_size(MAX_DIFF_FILE_BYTES)
            .context_lines(3);
        opts.pathspec(&path)?;
        let diff = match side {
            DiffSide::Conflict => return conflict::preview(&repo, &path),
            DiffSide::Staged => {
                let tree = match repo.head() {
                    Ok(head) => Some(head.peel_to_tree()?),
                    Err(err) if err.code() == git2::ErrorCode::UnbornBranch => None,
                    Err(err) => return Err(err.into()),
                };
                repo.diff_tree_to_index(tree.as_ref(), None, Some(&mut opts))?
            }
            DiffSide::Unstaged => {
                opts.include_untracked(true).show_untracked_content(true);
                repo.diff_index_to_workdir(None, Some(&mut opts))?
            }
        };
        // A literal path may denote a directory prefix in Git. This API is
        // deliberately per-file, so never render a directory-wide patch.
        for delta in diff.deltas() {
            let check = |p: Option<&Path>| p.is_none_or(|p| p == path);
            if !check(delta.old_file().path()) || !check(delta.new_file().path()) {
                return Err(Error::InvalidPath);
            }
        }
        render_patch(&diff)
    }

    /// Validate a repository-relative path without following symlinked parent
    /// directories. The final symlink itself is allowed for showing its target
    /// text as Git records it.
    fn check_path(&self, path: &Path) -> Result<PathBuf, Error> {
        let mut rel = PathBuf::new();
        let mut components = path.components().peekable();
        if components.peek().is_none() {
            return Err(Error::InvalidPath);
        }
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                return Err(Error::InvalidPath);
            };
            if name.to_string_lossy().eq_ignore_ascii_case(".git") {
                return Err(Error::InvalidPath);
            }
            rel.push(name);
            match std::fs::symlink_metadata(self.root.join(&rel)) {
                Ok(meta) if components.peek().is_some() && !meta.file_type().is_dir() => {
                    return Err(Error::InvalidPath);
                }
                Ok(meta) if components.peek().is_none() && meta.file_type().is_dir() => {
                    return Err(Error::InvalidPath);
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok(rel)
    }
}

/// Shared bounded text rendering for working/index/immutable-tree diffs.
fn render_patch(diff: &git2::Diff<'_>) -> Result<String, Error> {
    let mut bytes = Vec::new();
    let mut limit_reached = false;
    let result = diff.print(git2::DiffFormat::Patch, |_, _, line| {
        let origin = line.origin();
        let prefix = matches!(origin, '+' | '-' | ' ');
        if bytes.len().saturating_add(line.content().len()).saturating_add(prefix as usize)
            > MAX_PATCH_BYTES
        {
            limit_reached = true;
            return false;
        }
        if prefix {
            bytes.push(origin as u8);
        }
        bytes.extend_from_slice(line.content());
        true
    });
    if limit_reached {
        return Err(Error::PatchTooLarge);
    }
    result?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Never invoke external transformations named by Git attributes. libgit2
/// doesn't run arbitrary configured filter programs; an actively filtered
/// changed file or explicitly selected diff is rejected instead of claiming
/// Git CLI-equivalent content for it.
fn ensure_no_external_filter(repo: &git2::Repository, path: &Path) -> Result<(), Error> {
    let value = repo.get_attr_bytes(path, "filter", git2::AttrCheckFlags::FILE_THEN_INDEX)?;
    if matches!(git2::AttrValue::from_bytes(value),
        git2::AttrValue::String(_) | git2::AttrValue::Bytes(_) | git2::AttrValue::True)
    {
        return Err(Error::UnsupportedRepository("selected or changed path uses an external filter"));
    }
    Ok(())
}

fn decode_changes(flags: git2::Status) -> (Change, Change) {
    use git2::Status as S;
    use Change::*;
    if flags.contains(S::CONFLICTED) {
        return (Unmerged, Unmerged);
    }
    let index = if flags.contains(S::INDEX_RENAMED) {
        Renamed
    } else if flags.contains(S::INDEX_NEW) {
        Added
    } else if flags.contains(S::INDEX_DELETED) {
        Deleted
    } else if flags.contains(S::INDEX_TYPECHANGE) {
        TypeChanged
    } else if flags.contains(S::INDEX_MODIFIED) {
        Modified
    } else {
        Unchanged
    };
    let worktree = if flags.contains(S::WT_RENAMED) {
        Renamed
    } else if flags.contains(S::WT_NEW) {
        Untracked
    } else if flags.contains(S::WT_DELETED) {
        Deleted
    } else if flags.contains(S::WT_TYPECHANGE) {
        TypeChanged
    } else if flags.contains(S::WT_MODIFIED) {
        Modified
    } else if flags.contains(S::IGNORED) {
        Ignored
    } else {
        Unchanged
    };
    (index, worktree)
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf, Error> {
    use std::os::unix::ffi::OsStrExt;
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf, Error> {
    let path = std::str::from_utf8(bytes).map_err(|_| Error::UnsupportedPathEncoding)?;
    Ok(PathBuf::from(path))
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn raw_unix_path_roundtrip() {
        use std::os::unix::ffi::OsStrExt;
        let raw = b"raw\xff.txt";
        assert_eq!(super::path_from_bytes(raw).unwrap().as_os_str().as_bytes(), raw);
    }
}
