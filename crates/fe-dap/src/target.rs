//! One manually reviewed common local-native launch profile, deliberately
//! distinct from adapter approval. No launch.json/attach/variables/tasks.
use crate::{AdapterSelection, ApprovedAdapter, Error, SessionId};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}};

const MAX_ARGS: usize = 64;
const MAX_ARG_TOTAL: usize = 16 * 1024;

fn literal(value: &str, max: usize) -> bool {
    value.len() <= max && !value.chars().any(|c| c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        && !value.contains("${")
}

#[derive(Debug, PartialEq, Eq)]
struct RootIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}
impl RootIdentity {
    fn inspect(path: &Path) -> Result<Self, Error> {
        let m = fs::symlink_metadata(path).map_err(crate::TrustError::from)?;
        if !m.is_dir() { return Err(Error::Invalid("target working directory")); }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self { dev: m.dev(), ino: m.ino() })
        }
        #[cfg(not(unix))]
        { Ok(Self { created: m.created().ok() }) }
    }
}

#[derive(Debug)]
pub struct TargetSelection {
    executable: AdapterSelection,
    cwd: PathBuf,
    identity: RootIdentity,
    args: Vec<String>,
}
#[derive(Debug)]
pub struct ApprovedTarget {
    program: ApprovedAdapter,
    cwd: PathBuf,
    identity: RootIdentity,
    args: Vec<String>,
    session: SessionId,
}
impl TargetSelection {
    /// Inspect only the exact user-chosen binary and approved local root.
    /// This native header/metadata review neither executes nor certifies the
    /// target. Canonical program must be a descendant of the reviewed root.
    pub fn inspect_selected(program: &Path, cwd: &Path, args: Vec<String>) -> Result<Self, Error> {
        if !program.is_absolute() || !cwd.is_absolute()
            || !program.to_str().is_some_and(|p| literal(p, 4096))
            || !cwd.to_str().is_some_and(|p| literal(p, 4096))
            || args.len() > MAX_ARGS
            || args.iter().any(|arg| !literal(arg, 4096))
            || args.iter().map(String::len).sum::<usize>() > MAX_ARG_TOTAL
        {
            return Err(Error::Invalid("literal absolute local target, root or argv"));
        }
        let cwd = cwd.canonicalize().map_err(crate::TrustError::from)?;
        let identity = RootIdentity::inspect(&cwd)?;
        let executable = AdapterSelection::inspect_selected(program)?;
        if !cwd.to_str().is_some_and(|p| literal(p, 4096))
            || !executable.canonical_path().to_str().is_some_and(|p| literal(p, 4096))
            || !executable.canonical_path().strip_prefix(&cwd).is_ok_and(|p| !p.as_os_str().is_empty())
        {
            return Err(Error::Invalid("target must be inside the approved workspace root"));
        }
        Ok(Self { executable, cwd, identity, args })
    }
    pub fn executable(&self) -> &Path { self.executable.canonical_path() }
    pub fn directory(&self) -> &Path { &self.cwd }
    pub fn args(&self) -> &[String] { &self.args }
    /// Second, separate explicit action acknowledging exactly what will be
    /// disclosed and requesting execution by this specific adapter session.
    pub fn confirm(self, session: SessionId, shown_program: &Path, shown_cwd: &Path, shown_args: &[String], explicitly_approved: bool) -> Result<ApprovedTarget, Error> {
        if !explicitly_approved || self.executable() != shown_program || self.directory() != shown_cwd || self.args() != shown_args {
            return Err(Error::NotApproved);
        }
        if self.cwd.canonicalize().map_err(crate::TrustError::from)? != self.cwd
            || RootIdentity::inspect(&self.cwd)? != self.identity
        {
            return Err(Error::Invalid("target root changed after review"));
        }
        let program = self.executable.confirm(shown_program, true)?;
        Ok(ApprovedTarget { program, cwd: self.cwd, identity: self.identity, args: self.args, session })
    }
}
impl ApprovedTarget {
    /// Recheck on the serialized adapter-owning worker, immediately before
    /// constructing the typed launch request. The actual adapter runs with
    /// normal OS permissions; no sandbox or target identity guarantee after
    /// the adapter receives the path is possible.
    pub(crate) fn launch_arguments(self, session: SessionId) -> Result<Value, Error> {
        if self.session != session { return Err(Error::NotApproved); }
        if self.cwd.canonicalize().map_err(crate::TrustError::from)? != self.cwd
            || RootIdentity::inspect(&self.cwd)? != self.identity
        {
            return Err(Error::Invalid("target root changed after review"));
        }
        self.program.recheck()?;
        let program = self.program.executable().to_str().ok_or(Error::Invalid("target path"))?;
        let cwd = self.cwd.to_str().ok_or(Error::Invalid("target cwd"))?;
        Ok(json!({"program":program,"cwd":cwd,"args":self.args,"stopOnEntry":true,"noDebug":false}))
    }
}
