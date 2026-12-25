//! Narrow local Fe Code session metadata. Source-derived concepts: Code-OSS
//! WorkspacesHistoryMainService, editor group serialization and layout state.
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! MIT: see LICENSE-CODE-OSS.txt and the source map in README.
//!
//! This crate does not open workspaces, inspect workspace contents, restore
//! file buffers, import other editors' state, or store command history.
//! Only Fe Code's own app-data directory is read/written.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fmt, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

pub use fe_ui_layout::LayoutState;
mod split;
pub use split::*;

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
mod backend;
#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
#[path = "unsupported.rs"]
mod backend;

pub const SESSION_FILENAME: &str = "session.json";
pub const VERSION: u32 = 2;
const LEGACY_VERSION: u32 = 1;
pub const MAX_RECENT: usize = 50;
pub const MAX_TABS: usize = 100;
pub const MAX_PATH_BYTES: usize = 4096;
pub const MAX_SESSION_BYTES: usize = 512 * 1024;
pub const MAX_SELECTION_INDEX: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum SessionError {
    Io(io::Error),
    Json(serde_json::Error),
    Version(u32),
    Invalid(&'static str),
}
impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "Session I/O: {e}"),
            Self::Json(e) => write!(f, "Session JSON: {e}"),
            Self::Version(v) => write!(f, "Unsupported session version {v}"),
            Self::Invalid(e) => f.write_str(e),
        }
    }
}
impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Json(e) => Some(e),
            _ => None,
        }
    }
}
impl From<io::Error> for SessionError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<serde_json::Error> for SessionError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    /// Zero-based absolute Unicode scalar index (not a UTF-8 byte offset).
    pub anchor: usize,
    pub head: usize,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabSession {
    /// A workspace-relative path, never file text or an unsaved buffer.
    pub path: PathBuf,
    pub selection: Selection,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSession {
    pub root: PathBuf,
    pub tabs: Vec<TabSession>,
    pub active_tab: Option<usize>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub version: u32,
    pub layout: LayoutState,
    /// Most recently selected first (lexical path uniqueness).
    pub recent_workspaces: Vec<PathBuf>,
    pub last_workspace: Option<WorkspaceSession>,
    /// Mutually exclusive split-session metadata; absent in v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_workspace: Option<SplitWorkspaceSession>,
}
impl Default for Session {
    fn default() -> Self {
        Self {
            version: VERSION,
            layout: LayoutState::default(),
            recent_workspaces: Vec::new(),
            last_workspace: None,
            split_workspace: None,
        }
    }
}
impl Session {
    pub fn remember_workspace(&mut self, path: impl AsRef<Path>) -> Result<(), SessionError> {
        let path = path.as_ref();
        validate_absolute(path)?;
        self.recent_workspaces.retain(|p| p != path);
        self.recent_workspaces.insert(0, path.to_path_buf());
        self.recent_workspaces.truncate(MAX_RECENT);
        Ok(())
    }
    /// The caller must pass true only following explicit restore approval.
    /// Consent is not persisted. This only hands out the existing metadata,
    /// and never opens the saved root or a file.
    pub fn restore_plan(&self, explicitly_approved: bool) -> Option<&WorkspaceSession> {
        if explicitly_approved && self.validate().is_ok() {
            self.last_workspace.as_ref()
        } else {
            None
        }
    }
    /// Explicit approval returns metadata only, never an authorization token
    /// retained across reloads or a filesystem handle.
    pub fn split_restore_plan(&self, explicitly_approved: bool) -> Option<&SplitWorkspaceSession> {
        if explicitly_approved && self.validate().is_ok() {
            self.split_workspace.as_ref()
        } else {
            None
        }
    }
    pub fn clear_workspace_history(&mut self) {
        self.recent_workspaces.clear();
        self.last_workspace = None;
        self.split_workspace = None;
    }
    pub fn validate(&self) -> Result<(), SessionError> {
        if !matches!(self.version, LEGACY_VERSION | VERSION) {
            return Err(SessionError::Version(self.version));
        }
        if self.split_workspace.is_some()
            && (self.version != VERSION || self.last_workspace.is_some())
        {
            return Err(SessionError::Invalid(
                "Split workspace requires exclusive v2 metadata.",
            ));
        }
        if let Some(split) = &self.split_workspace {
            split.validate()?;
        }
        if [
            self.layout.sidebar_width,
            self.layout.auxiliary_width,
            self.layout.panel_width,
            self.layout.panel_height,
        ]
        .iter()
        .any(|s| !s.is_finite() || *s < 0. || *s > 1e6)
        {
            return Err(SessionError::Invalid(
                "Invalid persisted layout dimensions.",
            ));
        }
        if self.recent_workspaces.len() > MAX_RECENT {
            return Err(SessionError::Invalid("Too many recent workspaces."));
        }
        let mut seen = HashSet::new();
        for p in &self.recent_workspaces {
            validate_absolute(p)?;
            if !seen.insert(p) {
                return Err(SessionError::Invalid("Duplicate recent workspace."));
            }
        }
        if let Some(w) = &self.last_workspace {
            validate_absolute(&w.root)?;
            if w.tabs.len() > MAX_TABS {
                return Err(SessionError::Invalid("Too many persisted tabs."));
            }
            if w.active_tab.is_some_and(|i| i >= w.tabs.len()) {
                return Err(SessionError::Invalid(
                    "Active tab index does not name a saved tab.",
                ));
            }
            seen.clear();
            for tab in &w.tabs {
                validate_relative(&tab.path)?;
                if !seen.insert(&tab.path) {
                    return Err(SessionError::Invalid("Duplicate saved tab."));
                }
                if tab.selection.anchor > MAX_SELECTION_INDEX
                    || tab.selection.head > MAX_SELECTION_INDEX
                {
                    return Err(SessionError::Invalid("Selection index is out of bounds."));
                }
            }
        }
        Ok(())
    }
}
fn bounded_text(path: &Path) -> Result<(), SessionError> {
    let raw = path
        .to_str()
        .ok_or(SessionError::Invalid("Session paths must be valid UTF-8."))?;
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES || raw.contains('\0') {
        return Err(SessionError::Invalid(
            "Empty, oversized or NUL-containing session path.",
        ));
    }
    Ok(())
}
fn validate_absolute(path: &Path) -> Result<(), SessionError> {
    bounded_text(path)?;
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(SessionError::Invalid(
            "A workspace root must be an absolute path without traversal.",
        ));
    }
    Ok(())
}
fn validate_relative(path: &Path) -> Result<(), SessionError> {
    bounded_text(path)?;
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(SessionError::Invalid(
            "A saved tab must be a relative path without traversal.",
        ));
    }
    // Do not persist VCS internals; only open-document workspace paths.
    if path.components().any(|c|matches!(c,Component::Normal(n) if matches!(n.to_string_lossy().to_ascii_lowercase().as_str(),".git"|".hg"|".svn"))){
        return Err(SessionError::Invalid("Version-control metadata cannot be restored as a tab."));
    }
    Ok(())
}

fn decode(bytes: &[u8]) -> Result<Session, SessionError> {
    if bytes.len() > MAX_SESSION_BYTES {
        return Err(SessionError::Invalid("Session exceeds the storage limit."));
    }
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    let version = serde_json::from_slice::<Header>(bytes)?.version;
    if !matches!(version, LEGACY_VERSION | VERSION) {
        return Err(SessionError::Version(version));
    }
    let mut s: Session = serde_json::from_slice(bytes)?;
    s.validate()?;
    // In-memory migration only; the original v1 record is left untouched
    // until another explicit Save State succeeds.
    s.version = VERSION;
    Ok(s)
}
fn encode(s: &Session) -> Result<Vec<u8>, SessionError> {
    s.validate()?;
    let bytes = serde_json::to_vec_pretty(s)?;
    if bytes.len() > MAX_SESSION_BYTES {
        return Err(SessionError::Invalid("Session exceeds the storage limit."));
    }
    Ok(bytes)
}
#[derive(Debug, Clone)]
pub struct SessionStore {
    root: PathBuf,
    disk: Arc<backend::Disk>,
    /// Serializes operations sharing this store in the same process.
    gate: Arc<Mutex<()>>,
}
impl SessionStore {
    /// Caller supplies an existing, Fe-Code-owned app-data directory.
    /// This does not create directories, read state, or access any workspace.
    pub fn open(app_data_dir: impl AsRef<Path>) -> io::Result<Self> {
        let requested = app_data_dir.as_ref();
        if !std::fs::symlink_metadata(requested)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "App-data directory must be an existing directory, not a link.",
            ));
        }
        let root = requested.canonicalize()?;
        let disk = Arc::new(backend::Disk::open(&root)?);
        Ok(Self {
            root,
            disk,
            gate: Arc::new(Mutex::new(())),
        })
    }
    pub fn path(&self) -> PathBuf {
        self.root.join(SESSION_FILENAME)
    }
    pub fn load(&self) -> Result<Option<Session>, SessionError> {
        let _guard = self
            .gate
            .lock()
            .map_err(|_| io::Error::other("Session store lock unavailable."))?;
        self.disk
            .read()?
            .map(|record| decode(&record.bytes))
            .transpose()
    }
    /// Validate before writing and replace atomically. A corrupt/unknown
    /// existing record is preserved instead of silently discarded.
    pub fn save(&self, session: &Session) -> Result<(), SessionError> {
        let data = encode(session)?;
        let _guard = self
            .gate
            .lock()
            .map_err(|_| io::Error::other("Session store lock unavailable."))?;
        let prior = self.disk.read()?;
        if let Some(old) = &prior {
            decode(&old.bytes)?;
            if old.bytes == data {
                return Ok(());
            }
        }
        self.disk.write(&data, prior.as_ref().map(|r| r.stamp))?;
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    ctime: (i64, i64),
    mtime: (i64, i64),
}
struct Record {
    bytes: Vec<u8>,
    stamp: Stamp,
}
