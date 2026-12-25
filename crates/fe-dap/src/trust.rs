//! Two separate explicit decisions: inspect the selected local path, then
//! confirm its exact canonical path. Reinspect when creating a session.
//! Adapted from Fe Code's own LSP native-selection boundary. Never launches
//! the binary; header/metadata checks are not a trust guarantee or sandbox.
use std::{
    fmt,
    fs::{self, Metadata},
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};
#[derive(Debug)]
pub enum TrustError {
    Io(io::Error),
    NotAbsolute,
    Unsupported,
    Denied,
    Changed,
}
impl fmt::Display for TrustError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "Inspecting selected adapter: {e}"),
            Self::NotAbsolute => {
                f.write_str("Select an absolute local adapter executable; no PATH lookup")
            }
            Self::Unsupported => {
                f.write_str("Expected a native adapter binary, not a script, shell or interpreter")
            }
            Self::Denied => f.write_str("Adapter selection was not explicitly confirmed"),
            Self::Changed => f.write_str("Selected binary changed; review and confirm again"),
        }
    }
}
impl std::error::Error for TrustError {}
impl From<io::Error> for TrustError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
#[derive(Debug, Eq, PartialEq)]
struct Fingerprint {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    mode: u32,
    #[cfg(unix)]
    ctime: (i64, i64),
}
impl Fingerprint {
    fn new(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            dev: metadata.dev(),
            #[cfg(unix)]
            ino: metadata.ino(),
            #[cfg(unix)]
            mode: metadata.mode(),
            #[cfg(unix)]
            ctime: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}
#[derive(Debug)]
pub struct AdapterSelection {
    path: PathBuf,
    fingerprint: Fingerprint,
}
#[derive(Debug)]
pub struct ApprovedAdapter(AdapterSelection);
impl AdapterSelection {
    /// Only call after a user chooses a specific path. No workspace search,
    /// automatic discovery, environment lookup or command-line arguments.
    pub fn inspect_selected(path: &Path) -> Result<Self, TrustError> {
        if !path.is_absolute() {
            return Err(TrustError::NotAbsolute);
        }
        let path = fs::canonicalize(path)?;
        let fingerprint = inspect(&path)?;
        Ok(Self { path, fingerprint })
    }
    pub fn canonical_path(&self) -> &Path {
        &self.path
    }
    /// Caller displays the canonical path and native-program permission
    /// warning, and passes true only after a separate explicit approval.
    pub fn confirm(
        self,
        shown_path: &Path,
        explicitly_approved: bool,
    ) -> Result<ApprovedAdapter, TrustError> {
        if !explicitly_approved || self.path != shown_path {
            return Err(TrustError::Denied);
        }
        self.recheck()?;
        Ok(ApprovedAdapter(self))
    }
    fn recheck(&self) -> Result<(), TrustError> {
        if fs::canonicalize(&self.path)? != self.path || inspect(&self.path)? != self.fingerprint {
            return Err(TrustError::Changed);
        }
        Ok(())
    }
}
impl ApprovedAdapter {
    pub fn executable(&self) -> &Path {
        self.0.canonical_path()
    }
    pub(crate) fn recheck(&self) -> Result<(), TrustError> {
        self.0.recheck()
    }
}
fn inspect(path: &Path) -> Result<Fingerprint, TrustError> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if matches!(
        name,
        "sh" | "bash"
            | "zsh"
            | "dash"
            | "fish"
            | "ksh"
            | "csh"
            | "tcsh"
            | "pwsh"
            | "powershell"
            | "cmd"
            | "busybox"
            | "node"
            | "deno"
            | "bun"
            | "perl"
            | "ruby"
            | "lua"
            | "swift"
            | "osascript"
            | "env" | "sudo" | "doas" | "php" | "nodejs"
    ) || name.starts_with("pypy") || name.starts_with("python") && name[6..].chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return Err(TrustError::Unsupported);
    }
    let first = fs::metadata(path)?;
    if !first.is_file() {
        return Err(TrustError::Unsupported);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if first.permissions().mode() & 0o111 == 0 {
            return Err(TrustError::Unsupported);
        }
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        fs::OpenOptions::new().read(true).custom_flags(flags.bits() as i32).open(path)?
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let mut file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || Fingerprint::new(&first) != Fingerprint::new(&metadata) {
        return Err(TrustError::Changed);
    }
    let mut header = [0; 4];
    file.read_exact(&mut header)?;
    let yes = if cfg!(target_os = "macos") {
        matches!(
            header,
            [0xcf, 0xfa, 0xed, 0xfe]
                | [0xce, 0xfa, 0xed, 0xfe]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xfe, 0xed, 0xfa, 0xce]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0xbe, 0xba, 0xfe, 0xca]
                | [0xca, 0xfe, 0xba, 0xbf]
                | [0xbf, 0xba, 0xfe, 0xca]
        )
    } else if cfg!(target_os = "linux") {
        header == [0x7f, b'E', b'L', b'F']
    } else if cfg!(target_os = "windows") {
        header[..2] == [b'M', b'Z']
    } else {
        false
    };
    if !yes {
        return Err(TrustError::Unsupported);
    }
    let fingerprint = Fingerprint::new(&metadata);
    if Fingerprint::new(&file.metadata()?) != fingerprint {
        return Err(TrustError::Changed);
    }
    Ok(fingerprint)
}
