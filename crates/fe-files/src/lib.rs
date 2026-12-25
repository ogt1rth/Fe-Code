//! Selected local-workspace explorer mutations, derived from Code-OSS
//! create/validate/move/no-overwrite contracts (see README).
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! Upstream MIT notice in LICENSE-CODE-OSS.txt.
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;

mod sorting;
pub use sorting::{
    compare_file_extensions, compare_file_names, ExplorerEntry, ExplorerSort, NameOrder, SortOrder,
};

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
mod backend;
#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
#[path = "unsupported.rs"]
mod backend;

pub const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
}
/// Device/inode from an opened directory descriptor, not a pathname check.
pub type DirectoryIdentity = (u64, u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryIdentity {
    pub kind: EntryKind,
    pub device: u64,
    pub inode: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenameIdentity {
    pub source: EntryIdentity,
    pub from_parent: DirectoryIdentity,
    pub to_parent: DirectoryIdentity,
}
/// Conservative Unicode-normalized case key for *refusing* ambiguous scope or
/// working-copy aliases. It is not a filesystem-equivalence proof, and can
/// deliberately reject distinct spellings on a case-sensitive volume.
pub fn conservative_path_key(path: &Path) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::RootDir => parts.push(String::new()),
            Component::Normal(s) => {
                parts.push(s.to_str()?.nfd().flat_map(char::to_lowercase).collect())
            }
            _ => return None,
        }
    }
    Some(parts)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub from: Option<PathBuf>,
    pub to: PathBuf,
    pub kind: EntryKind,
    pub unchanged: bool,
}
impl Change {
    /// Parent directories to invalidate after this operation (once each).
    pub fn affected_parents(&self) -> Vec<PathBuf> {
        if self.unchanged {
            return Vec::new();
        }
        let mut dirs = Vec::new();
        if let Some(old) = &self.from {
            if let Some(parent) = old.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
        if let Some(parent) = self.to.parent() {
            if !dirs.iter().any(|p| p == parent) {
                dirs.push(parent.to_path_buf());
            }
        }
        dirs
    }
    /// Map an open document path (workspace-relative) across a successful
    /// rename; descendants of a moved directory change too. No create
    /// operation retargets an existing document.
    pub fn retarget(&self, relative: impl AsRef<Path>) -> Option<PathBuf> {
        if self.unchanged {
            return None;
        }
        let from = self.from.as_ref()?;
        let relative = relative.as_ref();
        if relative == from {
            return Some(self.to.clone());
        }
        if self.kind == EntryKind::Directory {
            let tail = relative.strip_prefix(from).ok()?;
            if tail.as_os_str().is_empty() {
                return Some(self.to.clone());
            }
            // Retarget only canonical relative lexical paths, never paths
            // involving parent traversal, prefixes or rooted suffixes.
            if tail.components().all(|c| matches!(c, Component::Normal(_))) {
                return Some(self.to.join(tail));
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct FileOps {
    root: PathBuf,
    backend: Arc<backend::Disk>,
}
impl FileOps {
    /// Open a directory explicitly chosen by the user. Read-only operation.
    /// On Unix subsequent mutations stay anchored to its directory handle.
    pub fn open(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = root.as_ref().canonicalize()?;
        validate_root(&root)?;
        let backend = Arc::new(backend::Disk::open(&root)?);
        Ok(Self { root, backend })
    }
    /// Open the original explicitly approved absolute root. Do not
    /// canonicalize a potentially substituted path; walk each component
    /// no-follow, verify the actual opened device/inode and retain the FD.
    pub fn open_expected(root: &Path, expected: DirectoryIdentity) -> io::Result<Self> {
        validate_root(root)?;
        let backend = Arc::new(backend::Disk::open_expected(root, expected)?);
        Ok(Self {
            root: root.to_owned(),
            backend,
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn verify(&self) -> io::Result<()> {
        self.backend.verify_root()
    }
    /// Inspect only the expected existing parent; no traversal or contents.
    pub fn parent_identity(&self, relative: impl AsRef<Path>) -> io::Result<DirectoryIdentity> {
        let path = normalized(relative.as_ref())?;
        self.backend.parent_identity(&path)
    }
    /// Metadata-only exact existing source identity.
    pub fn inspect_existing(&self, relative: impl AsRef<Path>) -> io::Result<EntryIdentity> {
        let path = normalized(relative.as_ref())?;
        self.backend.inspect(&path)
    }
    pub fn create_file(&self, relative: impl AsRef<Path>, text: &str) -> io::Result<Change> {
        self.create_file_impl(relative.as_ref(), text, None)
    }
    pub fn create_file_expected(
        &self,
        relative: impl AsRef<Path>,
        text: &str,
        parent: DirectoryIdentity,
    ) -> io::Result<Change> {
        self.create_file_impl(relative.as_ref(), text, Some(parent))
    }
    fn create_file_impl(
        &self,
        relative: &Path,
        text: &str,
        parent: Option<DirectoryIdentity>,
    ) -> io::Result<Change> {
        let path = normalized(relative)?;
        if text.len() > MAX_FILE_BYTES || text.contains('\0') {
            return Err(invalid("Only bounded UTF-8 text can be created."));
        }
        self.backend.create_file(&path, text, parent)?;
        Ok(Change {
            from: None,
            to: path,
            kind: EntryKind::File,
            unchanged: false,
        })
    }
    /// Creates exactly one directory; parent must already exist. Existing
    /// directories (including empty ones) are conflicts rather than success.
    pub fn create_dir(&self, relative: impl AsRef<Path>) -> io::Result<Change> {
        self.create_dir_impl(relative.as_ref(), None)
    }
    pub fn create_dir_expected(
        &self,
        relative: impl AsRef<Path>,
        parent: DirectoryIdentity,
    ) -> io::Result<Change> {
        self.create_dir_impl(relative.as_ref(), Some(parent))
    }
    fn create_dir_impl(
        &self,
        relative: &Path,
        parent: Option<DirectoryIdentity>,
    ) -> io::Result<Change> {
        let path = normalized(relative)?;
        self.backend.create_dir(&path, parent)?;
        Ok(Change {
            from: None,
            to: path,
            kind: EntryKind::Directory,
            unchanged: false,
        })
    }
    /// Rename/move a regular file or directory in the selected workspace.
    /// No overwrite, implicit parent creation or cross-device copy fallback.
    pub fn rename(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<Change> {
        self.rename_impl(from.as_ref(), to.as_ref(), None)
    }
    pub fn rename_expected(
        &self,
        from: impl AsRef<Path>,
        to: impl AsRef<Path>,
        expected: RenameIdentity,
    ) -> io::Result<Change> {
        self.rename_impl(from.as_ref(), to.as_ref(), Some(expected))
    }
    fn rename_impl(
        &self,
        from: &Path,
        to: &Path,
        expected: Option<RenameIdentity>,
    ) -> io::Result<Change> {
        let from = normalized(from)?;
        let to = normalized(to)?;
        let unchanged = from == to;
        let kind = self.backend.rename(&from, &to, expected)?;
        Ok(Change {
            from: Some(from),
            to,
            kind,
            unchanged,
        })
    }
    pub fn move_path(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<Change> {
        self.rename(from, to)
    }
    /// System Trash is deliberately unavailable in this build. No project
    /// local trash folder, permanent-delete fallback, or real OS Trash access.
    pub const fn system_trash_available() -> bool {
        false
    }
    /// Confirmation is checked before even validating the path. The native
    /// path-based provider is not enabled until confinement and recovery can
    /// be verified safely. See TRASH-DESIGN.md.
    pub fn move_to_system_trash(
        &self,
        relative: impl AsRef<Path>,
        confirmed: bool,
    ) -> io::Result<()> {
        if !confirmed {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Move to system Trash was not confirmed.",
            ));
        }
        let _ = normalized(relative.as_ref())?;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Native system Trash is not verified in this build. No files were changed.",
        ))
    }
}
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, s)
}
fn protected_component(name: &std::ffi::OsStr) -> bool {
    let lower = name.to_string_lossy().to_ascii_lowercase();
    matches!(lower.as_str(), ".git" | ".hg" | ".svn") || lower.starts_with(".fe-files-create-")
}
fn validate_root(root: &Path) -> io::Result<()> {
    if root
        .components()
        .any(|part| matches!(part,Component::Normal(name) if protected_component(name)))
    {
        return Err(invalid("Version-control metadata and transaction staging directories cannot be selected as mutation roots."));
    }
    Ok(())
}
fn normalized(path: &Path) -> io::Result<PathBuf> {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(name) => {
                if protected_component(name) {
                    return Err(invalid("Version-control metadata and transaction staging names are not explorer mutation targets."));
                }
                clean.push(name)
            }
            _ => return Err(invalid("Choose a relative path inside the workspace.")),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(invalid(
            "The workspace root itself is not an operation target.",
        ));
    }
    Ok(clean)
}
