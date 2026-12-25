//! Explicit one-file stage/unstage (including confirmed hunk staging) and
//! reviewed ordinary local commits. No checkout, deletion, subprocesses,
//! hooks, network, external filters, or automatic staging. See README for
//! intentionally narrow repository/configuration support.
use std::{
    fmt, io,
    path::{Path, PathBuf},
};
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
mod unix;

pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    ConfirmationRequired,
    Unsupported(&'static str),
    InvalidPath,
    IndexBusy,
    ChangedOnDisk,
    RootChanged,
    Io(io::Error),
    Git(git2::Error),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfirmationRequired => f.write_str("Select and confirm one Git file action."),
            Self::Unsupported(reason) => write!(f, "Git action unavailable: {reason}."),
            Self::InvalidPath => {
                f.write_str("Select one existing regular file within the Git workspace.")
            }
            Self::IndexBusy => {
                f.write_str("Git index is locked by another operation; retry later.")
            }
            Self::ChangedOnDisk => f.write_str(
                "Git index, repository, or selected file changed during the action; retry.",
            ),
            Self::RootChanged => {
                f.write_str("Selected Git workspace changed on disk; select it again.")
            }
            Self::Io(e) => write!(f, "Git file access: {e}"),
            Self::Git(e) => write!(f, "Git index operation: {e}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<git2::Error> for Error {
    fn from(e: git2::Error) -> Self {
        Self::Git(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub path: PathBuf,
    /// True only if the selected index entry changed.
    pub changed: bool,
}
#[derive(Clone, Copy)]
enum Action {
    Stage,
    Unstage,
}

/// Identity from the explicitly selected native root handle. Values supplied
/// by an approval model must describe the originally approved directory,
/// not a freshly substituted path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootIdentity {
    pub device: u64,
    pub inode: u64,
}
impl RootIdentity {
    /// Capture an existing canonical absolute directory without following any
    /// ancestor or final symlinks. Only for an explicit ordinary folder
    /// selection; never recapture an already-approved replaced root.
    pub fn capture(root: &Path) -> Result<Self, Error> {
        #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
        {
            unix::capture_root_identity(root)
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
        {
            let _ = root;
            Err(Error::Unsupported("native root identity on this platform"))
        }
    }
    pub fn verify(self, root: &Path) -> Result<(), Error> {
        if Self::capture(root).map_err(|_| Error::RootChanged)? == self {
            Ok(())
        } else {
            Err(Error::RootChanged)
        }
    }
}
/// Identity of the selected worktree and its existing ordinary .git directory.
/// This is not a path-based permission to inspect a different checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepositoryIdentity {
    root: RootIdentity,
    metadata: RootIdentity,
}
impl RepositoryIdentity {
    pub fn capture(root: &Path, expected: RootIdentity) -> Result<Self, Error> {
        #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
        {
            unix::capture_repository(root, expected)
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
        {
            let _ = (root, expected);
            Err(Error::Unsupported(
                "native repository identity on this platform",
            ))
        }
    }
    pub fn root(self) -> RootIdentity {
        self.root
    }
    /// Best-effort revalidation for the ordinary read-only path-based Git
    /// adapter. Does not make a path-based native library descriptor safe.
    pub fn verify(self, root: &Path) -> Result<(), Error> {
        let actual = Self::capture(root, self.root)?;
        if actual == self {
            Ok(())
        } else {
            Err(Error::ChangedOnDisk)
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileVersion {
    identity: RootIdentity,
    len: u64,
    mode: u32,
    mtime: (i64, i64),
    ctime: (i64, i64),
}
/// Opaque exact path and version captured only after the user selects one
/// file, but before the final confirmation. No file contents are read here.
/// Any substitution or edit before execution requires selecting again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTarget {
    repository: RepositoryIdentity,
    relative: PathBuf,
    version: FileVersion,
}
impl FileTarget {
    pub fn capture(
        root: &Path,
        relative: &Path,
        repository: RepositoryIdentity,
    ) -> Result<Self, Error> {
        #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
        {
            unix::capture_target(root, relative, repository)
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
        {
            let _ = (root, relative, repository);
            Err(Error::Unsupported("native file identity on this platform"))
        }
    }
    pub fn repository(&self) -> RepositoryIdentity {
        self.repository
    }
    pub fn relative(&self) -> &Path {
        &self.relative
    }
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum HunkSide { Unstaged, Staged }
impl HunkSide{
    fn action(self)->Action{match self{Self::Unstaged=>Action::Stage,Self::Staged=>Action::Unstage}}
}

/// Opaque reviewed one-hunk target. The original physical file, HEAD,
/// full index/config versions and bytes, and computed selected result
/// are bound together; clients cannot forge or alter any of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkTarget {
    file: FileTarget,
    side: HunkSide,
    ordinal: usize,
    index_version: FileVersion,
    index_digest: git2::Oid,
    config_version: FileVersion,
    config_digest: git2::Oid,
    head: git2::Oid,
    worktree_digest: git2::Oid,
    result_digest: git2::Oid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkReview {
    pub target: HunkTarget,
    pub side: HunkSide,
    pub ordinal: usize,
    pub count: usize,
    /// Exact bounded unified hunk including its line coordinates and context.
    pub preview: String,
}

/// Read one unstaged hunk of an ordinary tracked text file. Reads from
/// descriptor-verified snapshots and a scratch index, without taking an
/// actual Git index lock or writing the selected repository.
pub fn review_hunk(
    root: &Path, relative: &Path, repository: RepositoryIdentity, ordinal: usize,
) -> Result<HunkReview, Error> {
    review_one_hunk(root,relative,repository,ordinal,HunkSide::Unstaged)
}
/// Review a staged HEAD→index hunk without writing any repository data.
pub fn review_staged_hunk(
    root:&Path,relative:&Path,repository:RepositoryIdentity,ordinal:usize,
)->Result<HunkReview,Error>{
    review_one_hunk(root,relative,repository,ordinal,HunkSide::Staged)
}
fn review_one_hunk(root:&Path,relative:&Path,repository:RepositoryIdentity,ordinal:usize,side:HunkSide)->Result<HunkReview,Error>{
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    {
        let target = FileTarget::capture(root, relative, repository)?;
        unix::review_hunk(root, relative, &target, ordinal,side)
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    {
        let _ = (root, relative, repository, ordinal,side);
        Err(Error::Unsupported("native hunk review on this platform"))
    }
}

/// Publish exactly the reviewed hunk to the index. Does not rewrite the
/// working file, commit, alter refs, or stage any other hunk.
pub fn stage_hunk(
    root: &Path, relative: &Path, confirmed: bool, target: &HunkTarget,
) -> Result<Outcome, Error> {
    publish_one_hunk(root,relative,confirmed,target,HunkSide::Unstaged)
}
/// Reverse precisely the reviewed HEAD→index hunk in the index, keeping
/// all other staged changes and the entire working file intact.
pub fn unstage_hunk(
    root:&Path,relative:&Path,confirmed:bool,target:&HunkTarget,
)->Result<Outcome,Error>{
    publish_one_hunk(root,relative,confirmed,target,HunkSide::Staged)
}
fn publish_one_hunk(root:&Path,relative:&Path,confirmed:bool,target:&HunkTarget,side:HunkSide)->Result<Outcome,Error>{
    if !confirmed { return Err(Error::ConfirmationRequired); }
    if target.side!=side{return Err(Error::ChangedOnDisk);}
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    { unix::stage_hunk(root, relative, target) }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    {
        let _ = (root, relative, target);
        Err(Error::Unsupported("native hunk staging on this platform"))
    }
}

/// Opaque exact local stage-0 tree and branch identity approved for a
/// single unsigned commit. No caller can substitute its indexed bytes,
/// author, message, HEAD, branch, or repository identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitTarget {
    repository: RepositoryIdentity,
    head_version: FileVersion,
    head_digest: git2::Oid,
    branch: String,
    branch_version: FileVersion,
    parent: git2::Oid,
    index_version: FileVersion,
    index_digest: git2::Oid,
    config_version: FileVersion,
    config_digest: git2::Oid,
    tree: git2::Oid,
    name: String,
    email: String,
    message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFile {
    pub path: String,
    pub change: char,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitReview {
    pub target: CommitTarget,
    pub branch: String,
    pub parent: String,
    pub tree: String,
    pub author_name: String,
    pub author_email: String,
    pub message: String,
    pub files: Vec<CommitFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOutcome {
    pub id: String,
    pub branch: String,
    /// A post-publication reflog error never turns a successful branch
    /// update into an alleged failure. The caller must not blindly retry.
    pub reflog_warning: Option<String>,
}

/// Inspect exactly the staged tree without writing the selected repository.
pub fn review_commit(root:&Path,repository:RepositoryIdentity,message:&str)->Result<CommitReview,Error>{
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    {unix::review_commit(root,repository,message)}
    #[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
    {let _=(root,repository,message);Err(Error::Unsupported("native local commit on this platform"))}
}

/// Advance exactly the reviewed ordinary local branch by one unsigned
/// commit. No hooks, network, working-tree edits, or index replacement.
pub fn commit_reviewed(root:&Path,confirmed:bool,target:&CommitTarget)->Result<CommitOutcome,Error>{
    if !confirmed{return Err(Error::ConfirmationRequired);}
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    {unix::commit_reviewed(root,target)}
    #[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
    {let _=(root,target);Err(Error::Unsupported("native local commit on this platform"))}
}

#[derive(Clone, Copy)]
enum Expected<'a> {
    Legacy,
    Root(RootIdentity),
    Target(&'a FileTarget),
}
impl Expected<'_> {
    fn root(self) -> Option<RootIdentity> {
        match self {
            Self::Legacy => None,
            Self::Root(root) => Some(root),
            Self::Target(target) => Some(target.repository.root),
        }
    }
}
pub fn stage(root: &Path, relative: &Path, confirmed: bool) -> Result<Outcome, Error> {
    act(root, relative, confirmed, Action::Stage, Expected::Legacy)
}
pub fn unstage(root: &Path, relative: &Path, confirmed: bool) -> Result<Outcome, Error> {
    act(root, relative, confirmed, Action::Unstage, Expected::Legacy)
}
/// Enforce the originally approved root identity at mutation execution.
pub fn stage_expected(
    root: &Path,
    relative: &Path,
    confirmed: bool,
    expected: RootIdentity,
) -> Result<Outcome, Error> {
    act(
        root,
        relative,
        confirmed,
        Action::Stage,
        Expected::Root(expected),
    )
}
pub fn unstage_expected(
    root: &Path,
    relative: &Path,
    confirmed: bool,
    expected: RootIdentity,
) -> Result<Outcome, Error> {
    act(
        root,
        relative,
        confirmed,
        Action::Unstage,
        Expected::Root(expected),
    )
}
/// additionally bind the final confirmation to the exact selected file and
/// Git directory, not merely to a pathname or a freshly captured root.
pub fn stage_target(
    root: &Path,
    relative: &Path,
    confirmed: bool,
    expected: &FileTarget,
) -> Result<Outcome, Error> {
    act(
        root,
        relative,
        confirmed,
        Action::Stage,
        Expected::Target(expected),
    )
}
pub fn unstage_target(
    root: &Path,
    relative: &Path,
    confirmed: bool,
    expected: &FileTarget,
) -> Result<Outcome, Error> {
    act(
        root,
        relative,
        confirmed,
        Action::Unstage,
        Expected::Target(expected),
    )
}
fn act(
    root: &Path,
    relative: &Path,
    confirmed: bool,
    action: Action,
    expected: Expected<'_>,
) -> Result<Outcome, Error> {
    if !confirmed {
        return Err(Error::ConfirmationRequired);
    }
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    {
        unix::apply(root, relative, action, expected)
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    {
        let _ = (root, relative, action, expected);
        Err(Error::Unsupported(
            "safe native index publication on this platform",
        ))
    }
}
