//! Parse then explicitly approve local .code-workspace folders. Parsing never
//! opens or probes configured roots; activation touches only approved roots.
//! The model routes resources, not executable settings, tasks, or extensions.
//! Actual content IO remains the responsibility of a root-confined adapter.
use serde_json::Value;
use std::{
    collections::HashSet,
    fmt, io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
#[cfg(unix)]
mod unix;

pub const MAX_CONFIG_BYTES: usize = fe_settings::MAX_CONFIG_BYTES;
pub const MAX_FOLDERS: usize = 64;
const MAX_PATH_BYTES: usize = 4096;
const MAX_COMPONENTS: usize = 128;
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub enum Error {
    InvalidConfigPath,
    ConfigTooLarge,
    Jsonc(String),
    InvalidFolders,
    TooManyFolders,
    InvalidApproval,
    UnsupportedPlatform,
    RootUnavailable { path: PathBuf, source: io::Error },
    UnknownRoot,
    InvalidResource,
    UnsupportedUri,
    ChangedRoot(PathBuf),
    Io(io::Error),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfigPath => {
                f.write_str("Choose an absolute local .code-workspace file.")
            }
            Self::ConfigTooLarge => write!(f, "Workspace file exceeds {MAX_CONFIG_BYTES} bytes."),
            Self::Jsonc(e) => write!(f, "Invalid workspace JSONC: {e}"),
            Self::InvalidFolders => {
                f.write_str("Workspace configuration must contain a folders array.")
            }
            Self::TooManyFolders => write!(f, "Workspace exceeds the {MAX_FOLDERS}-folder limit."),
            Self::InvalidApproval => {
                f.write_str("Folder approval is not for this workspace preview.")
            }
            Self::UnsupportedPlatform => {
                f.write_str("Safe local workspace activation is unavailable on this platform.")
            }
            Self::RootUnavailable { path, source } => write!(
                f,
                "Cannot activate approved folder {}: {source}",
                path.display()
            ),
            Self::UnknownRoot => {
                f.write_str("This resource does not belong to an approved workspace root.")
            }
            Self::InvalidResource => {
                f.write_str("Provide an unambiguous path inside an approved local root.")
            }
            Self::UnsupportedUri => f.write_str("Only local absolute file URIs are supported."),
            Self::ChangedRoot(path) => write!(
                f,
                "Approved root changed on disk: {}. Reapprove it.",
                path.display()
            ),
            Self::Io(e) => write!(f, "Workspace file access: {e}"),
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RootUnavailable { source, .. } | Self::Io(source) => Some(source),
            _ => None,
        }
    }
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Session-local opaque identifier: a selection from a previous preview cannot
/// approve a changed configuration just because the array index is the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CandidateId {
    generation: u64,
    source_index: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RootId {
    generation: u64,
    index: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RootIdentity {
    pub device: u64,
    pub inode: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticKind {
    InvalidFolder,
    UnsupportedUri,
    DuplicatePath,
    DuplicateIdentity,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub source_index: usize,
    pub kind: DiagnosticKind,
    pub message: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclaredLocation {
    Path(String),
    Uri(String),
}
#[derive(Debug, Clone)]
pub struct FolderCandidate {
    id: CandidateId,
    path: PathBuf,
    alias: Option<String>,
    name: String,
    declared: DeclaredLocation,
}
impl FolderCandidate {
    pub fn id(&self) -> CandidateId {
        self.id
    }
    pub fn source_index(&self) -> usize {
        self.id.source_index
    }
    /// Lexically normalized preview. No canonicalization or IO until approved.
    pub fn proposed_path(&self) -> &Path {
        &self.path
    }
    pub fn alias(&self) -> Option<&str> {
        self.alias.as_deref()
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn declared_location(&self) -> &DeclaredLocation {
        &self.declared
    }
}

#[derive(Debug)]
pub struct WorkspaceDraft {
    generation: u64,
    configuration: PathBuf,
    candidates: Vec<FolderCandidate>,
    diagnostics: Vec<Diagnostic>,
}
impl WorkspaceDraft {
    /// Reads precisely the explicitly selected file. Folder declarations are
    /// inert until activate() receives the user's exact chosen candidate IDs.
    pub fn load(path: &Path) -> Result<Self, Error> {
        check_config_path(path)?;
        #[cfg(unix)]
        {
            let (configuration, text) = unix::read_selected(path)?;
            Self::parse(&configuration, &text)
        }
        #[cfg(not(unix))]
        {
            Err(Error::UnsupportedPlatform)
        }
    }
    /// Parse a supplied UTF-8 config snapshot. No filesystem access.
    pub fn parse(configuration: &Path, text: &str) -> Result<Self, Error> {
        check_config_path(configuration)?;
        if text.len() > MAX_CONFIG_BYTES {
            return Err(Error::ConfigTooLarge);
        }
        let configuration = normalize_absolute(configuration).ok_or(Error::InvalidConfigPath)?;
        let parent = configuration.parent().ok_or(Error::InvalidConfigPath)?;
        let value = fe_settings::parse_jsonc(text).map_err(Error::Jsonc)?;
        let folders = value
            .as_object()
            .and_then(|o| o.get("folders"))
            .and_then(Value::as_array)
            .ok_or(Error::InvalidFolders)?;
        if folders.len() > MAX_FOLDERS {
            return Err(Error::TooManyFolders);
        }
        let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        let mut candidates = Vec::new();
        let mut diagnostics = Vec::new();
        let mut seen = HashSet::new();
        for (source_index, folder) in folders.iter().enumerate() {
            let candidate = match parse_folder(
                folder,
                parent,
                CandidateId {
                    generation,
                    source_index,
                },
            ) {
                Ok(candidate) => candidate,
                Err((kind, message)) => {
                    diagnostics.push(Diagnostic {
                        source_index,
                        kind,
                        message,
                    });
                    continue;
                }
            };
            if !seen.insert(candidate.path.clone()) {
                diagnostics.push(Diagnostic {
                    source_index,
                    kind: DiagnosticKind::DuplicatePath,
                    message: "Duplicate normalized folder; first declaration wins.",
                });
                continue;
            }
            candidates.push(candidate);
        }
        Ok(Self {
            generation,
            configuration,
            candidates,
            diagnostics,
        })
    }
    pub fn configuration(&self) -> &Path {
        &self.configuration
    }
    pub fn candidates(&self) -> &[FolderCandidate] {
        &self.candidates
    }
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
    /// The caller must supply exactly the IDs the person selected, never
    /// approve every declaration automatically. An empty selection opens no
    /// root. IDs from another preview are rejected before any root access.
    pub fn activate(&self, approved: &[CandidateId]) -> Result<Workspace, Error> {
        if approved.len() > MAX_FOLDERS
            || approved.iter().any(|id| {
                id.generation != self.generation || !self.candidates.iter().any(|c| c.id == *id)
            })
        {
            return Err(Error::InvalidApproval);
        }
        let approved: HashSet<CandidateId> = approved.iter().copied().collect();
        let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        let mut roots = Vec::<WorkspaceRoot>::new();
        let mut diagnostics = Vec::new();
        // Choose first approved declaration in manifest order, not click order.
        for candidate in self.candidates.iter().filter(|c| approved.contains(&c.id)) {
            #[cfg(unix)]
            {
                let opened = unix::ApprovedRoot::open(&candidate.path).map_err(|source| {
                    Error::RootUnavailable {
                        path: candidate.path.clone(),
                        source,
                    }
                })?;
                if roots.iter().any(|r| r.identity() == opened.identity()) {
                    diagnostics.push(Diagnostic{source_index:candidate.source_index(),kind:DiagnosticKind::DuplicateIdentity,message:"Approved folder aliases an already approved directory; first approved declaration wins."});
                    continue;
                }
                let id = RootId {
                    generation,
                    index: roots.len(),
                };
                roots.push(WorkspaceRoot {
                    id,
                    name: candidate.name.clone(),
                    alias: candidate.alias.clone(),
                    source_index: candidate.source_index(),
                    proposed_path: candidate.path.clone(),
                    opened,
                });
            }
            #[cfg(not(unix))]
            {
                let _ = candidate;
                return Err(Error::UnsupportedPlatform);
            }
        }
        Ok(Workspace {
            generation,
            configuration: self.configuration.clone(),
            roots,
            diagnostics,
        })
    }
}

/// An approved root owns an open directory descriptor on Unix; no workspace
/// walk or file content read is triggered by construction.
#[derive(Debug)]
pub struct WorkspaceRoot {
    id: RootId,
    name: String,
    alias: Option<String>,
    source_index: usize,
    proposed_path: PathBuf,
    #[cfg(unix)]
    opened: unix::ApprovedRoot,
}
impl WorkspaceRoot {
    pub fn id(&self) -> RootId {
        self.id
    }
    pub fn index(&self) -> usize {
        self.id.index
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn alias(&self) -> Option<&str> {
        self.alias.as_deref()
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn proposed_path(&self) -> &Path {
        &self.proposed_path
    }
    pub fn canonical_path(&self) -> &Path {
        #[cfg(unix)]
        {
            self.opened.path()
        }
        #[cfg(not(unix))]
        {
            &self.proposed_path
        }
    }
    pub fn identity(&self) -> RootIdentity {
        #[cfg(unix)]
        {
            self.opened.identity()
        }
        #[cfg(not(unix))]
        {
            unreachable!("unsupported platform never activates a root")
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    root: RootId,
    relative: PathBuf,
}
impl Resource {
    pub fn root_id(&self) -> RootId {
        self.root
    }
    pub fn relative(&self) -> &Path {
        &self.relative
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    File,
    Directory,
}

#[derive(Debug)]
pub struct Workspace {
    generation: u64,
    configuration: PathBuf,
    roots: Vec<WorkspaceRoot>,
    diagnostics: Vec<Diagnostic>,
}
impl Workspace {
    pub fn configuration(&self) -> &Path {
        &self.configuration
    }
    pub fn roots(&self) -> &[WorkspaceRoot] {
        &self.roots
    }
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
    pub fn root(&self, id: RootId) -> Option<&WorkspaceRoot> {
        (id.generation == self.generation)
            .then(|| self.roots.get(id.index))
            .flatten()
    }
    /// Construct a root-relative resource without IO. Root itself is the empty
    /// relative path. Parent traversal, absolute and ambiguous syntax refused.
    pub fn resource(&self, root: RootId, relative: &Path) -> Result<Resource, Error> {
        self.root(root).ok_or(Error::UnknownRoot)?;
        check_relative(relative)?;
        Ok(Resource {
            root,
            relative: relative.to_owned(),
        })
    }
    /// Component-wise lexical membership, most-specific approved root wins.
    /// Does not canonicalize arbitrary paths, inspect unapproved folders, or
    /// confer permission to follow a symlink under an approved root.
    pub fn locate_absolute(&self, path: &Path) -> Result<Option<Resource>, Error> {
        check_absolute_resource(path)?;
        let Some((root, relative)) = self
            .roots
            .iter()
            .filter_map(|r| {
                path.strip_prefix(r.canonical_path())
                    .ok()
                    .map(|rel| (r, rel))
            })
            .max_by_key(|(r, _)| r.canonical_path().components().count())
        else {
            return Ok(None);
        };
        self.resource(root.id(), relative).map(Some)
    }
    /// Like Code OSS membership lookup, query and fragment do not change
    /// the local resource path. No nonlocal or remote scheme is resolved.
    pub fn locate_uri(&self, uri: &str) -> Result<Option<Resource>, Error> {
        let path = file_uri_path(uri, true)?;
        self.locate_absolute(&path)
    }
    /// A lexical, percent-encoded local file URI, not a filesystem handle.
    pub fn resource_uri(&self, resource: &Resource) -> Result<String, Error> {
        let root = self.root(resource.root).ok_or(Error::UnknownRoot)?;
        check_relative(&resource.relative)?;
        if resource.relative.as_os_str().is_empty() {
            local_uri(root.canonical_path())
        } else {
            local_uri(&root.canonical_path().join(&resource.relative))
        }
    }
    /// Revalidate root identity and existing resource using nofollow native
    /// traversal; no content read. Callers still need a root-confined file IO
    /// adapter, not a plain path open based solely on this result.
    pub fn check_existing(&self, resource: &Resource) -> Result<ResourceKind, Error> {
        let root = self.root(resource.root).ok_or(Error::UnknownRoot)?;
        check_relative(&resource.relative)?;
        #[cfg(unix)]
        {
            root.opened.check_existing(&resource.relative)
        }
        #[cfg(not(unix))]
        {
            Err(Error::UnsupportedPlatform)
        }
    }
}

fn forbidden_text(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_control()
            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}')
    })
}
fn safe_path_text(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_PATH_BYTES && !forbidden_text(s) && !s.contains('\\')
}
fn check_config_path(path: &Path) -> Result<(), Error> {
    if !path.is_absolute()
        || !path.to_str().is_some_and(safe_path_text)
        || path.extension().and_then(|e| e.to_str()) != Some("code-workspace")
    {
        return Err(Error::InvalidConfigPath);
    }
    Ok(())
}
fn normalize_absolute(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || !path.to_str().is_some_and(safe_path_text) {
        return None;
    }
    let mut out = PathBuf::new();
    for (i, part) in path.components().enumerate() {
        if i >= MAX_COMPONENTS {
            return None;
        }
        match part {
            Component::Prefix(_) => return None,
            Component::RootDir => out.push(Path::new("/")),
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
        }
    }
    if out.is_absolute() {
        Some(out)
    } else {
        None
    }
}
fn parse_folder(
    value: &Value,
    parent: &Path,
    id: CandidateId,
) -> Result<FolderCandidate, (DiagnosticKind, &'static str)> {
    use DiagnosticKind::{InvalidFolder, UnsupportedUri};
    let invalid = (
        InvalidFolder,
        "Expected one nonempty local path or file URI, with an optional safe string name.",
    );
    let object = value.as_object().ok_or(invalid)?;
    let alias = match object.get("name") {
        None => None,
        Some(Value::String(s)) if s.len() <= 256 && !forbidden_text(s) => {
            if s.is_empty() {
                None
            } else {
                Some(s.clone())
            }
        }
        _ => return Err(invalid),
    };
    let (declared, path) = match (object.get("path"), object.get("uri")) {
        (Some(Value::String(s)), None)
            if safe_path_text(s)
                && !s.starts_with("//")
                && !s.contains("://")
                && s.as_bytes().get(1).is_none_or(|&c| c != b':') =>
        {
            let path = Path::new(s);
            let absolute = if path.is_absolute() {
                path.to_owned()
            } else {
                parent.join(path)
            };
            (DeclaredLocation::Path(s.clone()), absolute)
        }
        (None, Some(Value::String(s))) => {
            let path = file_uri_path(s, false).map_err(|_| {
                (
                    UnsupportedUri,
                    "Only explicit local file URIs without query/fragment are supported.",
                )
            })?;
            (DeclaredLocation::Uri(s.clone()), path)
        }
        _ => return Err(invalid),
    };
    let path = normalize_absolute(&path).ok_or(invalid)?;
    // Refuse an inadvertently very broad filesystem root selection.
    let basename = path.file_name().and_then(|s| s.to_str()).ok_or(invalid)?;
    let name = alias.clone().unwrap_or_else(|| basename.to_owned());
    Ok(FolderCandidate {
        id,
        path,
        alias,
        name,
        declared,
    })
}
fn check_relative(path: &Path) -> Result<(), Error> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    let s = path.to_str().ok_or(Error::InvalidResource)?;
    if !safe_path_text(s)
        || path.is_absolute()
        || s.split('/').any(|p| p.is_empty() || p == "." || p == "..")
        || path.components().count() > MAX_COMPONENTS
        || !path.components().all(|p| matches!(p, Component::Normal(_)))
    {
        return Err(Error::InvalidResource);
    }
    Ok(())
}
fn check_absolute_resource(path: &Path) -> Result<(), Error> {
    let s = path.to_str().ok_or(Error::InvalidResource)?;
    if !safe_path_text(s)
        || !path.is_absolute()
        || s.starts_with("//")
        || s.split('/').skip(1).any(|p| p == "." || p == "..")
    {
        return Err(Error::InvalidResource);
    }
    let normalized = normalize_absolute(path).ok_or(Error::InvalidResource)?;
    // Root and a single trailing slash are valid URI representations;
    // duplicate interior separators and dot segments are rejected.
    if normalized.as_path() != path || s.contains("//") {
        return Err(Error::InvalidResource);
    }
    Ok(())
}
fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
/// Deliberately local-only POSIX URI parser. No URL resolution, IDNA, network,
/// shell or environment expansion. Decode exactly once; encoded separators
/// and NUL are rejected rather than changing component boundaries.
fn file_uri_path(uri: &str, ignore_suffix: bool) -> Result<PathBuf, Error> {
    if uri.len() > MAX_PATH_BYTES * 3 || forbidden_text(uri) || uri.contains('\\') {
        return Err(Error::UnsupportedUri);
    }
    let (scheme, rest) = uri.split_once(':').ok_or(Error::UnsupportedUri)?;
    if !scheme.eq_ignore_ascii_case("file") {
        return Err(Error::UnsupportedUri);
    }
    let rest = rest.strip_prefix("//").ok_or(Error::UnsupportedUri)?;
    let slash = rest.find('/').ok_or(Error::UnsupportedUri)?;
    let (authority, tail) = rest.split_at(slash);
    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        return Err(Error::UnsupportedUri);
    }
    let encoded = match tail.find(['?', '#']) {
        Some(i) if ignore_suffix => &tail[..i],
        Some(_) => return Err(Error::UnsupportedUri),
        None => tail,
    };
    if encoded.starts_with("//") {
        return Err(Error::UnsupportedUri);
    }
    let mut out = Vec::new();
    let mut pos = 0;
    let b = encoded.as_bytes();
    while pos < b.len() {
        if b[pos] == b'%' {
            let first = b
                .get(pos + 1)
                .copied()
                .and_then(hex)
                .ok_or(Error::UnsupportedUri)?;
            let second = b
                .get(pos + 2)
                .copied()
                .and_then(hex)
                .ok_or(Error::UnsupportedUri)?;
            let decoded = (first << 4) | second;
            if matches!(decoded, b'/' | b'\\' | 0) {
                return Err(Error::UnsupportedUri);
            }
            out.push(decoded);
            pos += 3;
        } else {
            out.push(b[pos]);
            pos += 1;
        }
    }
    let path = String::from_utf8(out).map_err(|_| Error::UnsupportedUri)?;
    if !safe_path_text(&path) || !path.starts_with('/') {
        return Err(Error::UnsupportedUri);
    }
    Ok(PathBuf::from(path))
}
fn local_uri(path: &Path) -> Result<String, Error> {
    check_absolute_resource(path)?;
    let mut uri = String::from("file://");
    for b in path.to_str().ok_or(Error::InvalidResource)?.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(b));
        } else {
            use std::fmt::Write;
            write!(&mut uri, "%{b:02X}").map_err(|_| Error::InvalidResource)?;
        }
    }
    Ok(uri)
}
