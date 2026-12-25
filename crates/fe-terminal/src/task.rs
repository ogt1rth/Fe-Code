//! Explicitly reviewed version-2 process tasks. Parsing is inert and no
//! task/config discovery, variable expansion, shell/provider activation or
//! automatic run is performed. The narrow supported argv is shown literally.
use crate::{Error, LaunchConsent, TerminalSession, TerminalSize};
use fe_workspace::{FileStamp, Workspace};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, Arc},
};

const TASKS_FILE: &str = ".vscode/tasks.json";
const MAX_CONFIG: usize = 256 * 1024;
const MAX_TASKS: usize = 256;
const MAX_ARGS: usize = 64;
const MAX_ARG_BYTES: usize = 4096;
const MAX_ARG_TOTAL: usize = 16 * 1024;

#[derive(Debug, Clone)]
struct ProcessSpec {
    command: PathBuf,
    args: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct TaskEntry {
    label: String,
    kind: String,
    process: Result<ProcessSpec, String>,
}
impl TaskEntry {
    pub fn label(&self) -> &str { &self.label }
    pub fn kind(&self) -> &str { &self.kind }
    pub fn unsupported_reason(&self) -> Option<&str> {
        self.process.as_ref().err().map(String::as_str)
    }
}
pub struct TaskCatalog {
    root: Arc<Workspace>,
    identity: (u64, u64),
    stamp: FileStamp,
    contents: String,
    entries: Vec<TaskEntry>,
}
impl TaskCatalog {
    /// Called only after an explicit review/load of this exact selected
    /// folder. Opens no executable and does not create any process.
    pub fn load(root: Arc<Workspace>) -> Result<Self, Error> {
        if !root.root().to_str().is_some_and(|s| safe_literal(s, 4096)) {
            return Err(Error::System("Approved workspace path cannot be reviewed unambiguously.".into()));
        }
        let identity = root.root_identity().map_err(system)?;
        if !root_matches(&root, identity) { return Err(Error::InvalidDirectory); }
        let (stamp, contents) = read_config(&root, identity)?;
        let entries = parse_catalog(&contents, root.root())?;
        Ok(Self { root, identity, stamp, contents, entries })
    }
    pub fn entries(&self) -> &[TaskEntry] { &self.entries }
    pub fn directory(&self) -> &Path { self.root.root() }
    pub fn belongs_to(&self, root: &Arc<Workspace>) -> bool { Arc::ptr_eq(&self.root, root) }
    fn recheck(&self) -> Result<(), Error> {
        // Check the same reviewed stamp before reading any replacement.
        if !root_matches(&self.root, self.identity)
            || self.root.file_stamp(TASKS_FILE).ok() != Some(self.stamp)
        {
            return Err(Error::System("Workspace tasks changed; load and review again.".into()));
        }
        let (stamp, contents) = read_config(&self.root, self.identity)?;
        if stamp != self.stamp || contents != self.contents {
            return Err(Error::System("Workspace tasks changed; load and review again.".into()));
        }
        Ok(())
    }
    /// Select one catalog row for an executable identity review. Does not
    /// start the executable. Duplicate labels are distinct indexed entries.
    pub fn review(self: &Arc<Self>, index: usize) -> Result<TaskPlan, Error> {
        self.recheck()?;
        let entry = self.entries.get(index).ok_or(Error::InvalidInput)?;
        let spec = entry.process.as_ref().map_err(|e| Error::System(e.clone()))?;
        let executable = Executable::review(&spec.command)?;
        Ok(TaskPlan {
            catalog: self.clone(), index, label: entry.label.clone(),
            executable, args: spec.args.clone(),
        })
    }
}

// The held descriptor's cached identity alone cannot detect pathname
// replacement before a path-based process spawn. Reopen and compare the
// same canonical directory, without reading any replacement task file.
fn root_matches(root: &Workspace, identity: (u64, u64)) -> bool {
    root.root_identity().ok() == Some(identity)
        && Workspace::open(root.root()).is_ok_and(|fresh| {
            fresh.root() == root.root() && fresh.root_identity().ok() == Some(identity)
        })
}

fn read_config(root: &Workspace, identity: (u64, u64)) -> Result<(FileStamp, String), Error> {
    if root.root_identity().ok() != Some(identity) {
        return Err(Error::InvalidDirectory);
    }
    let stamp = root.file_stamp(TASKS_FILE).map_err(system)?;
    if stamp.file_identity().0 != identity.0 || stamp.len_bytes() > MAX_CONFIG as u64 {
        return Err(Error::System("Tasks file is too large or outside the approved root device.".into()));
    }
    let opened = root.read_document_matching(TASKS_FILE, &stamp).map_err(system)?;
    if opened.stamp != stamp
        || root.root_identity().ok() != Some(identity)
        || root.file_stamp(TASKS_FILE).ok() != Some(stamp)
    {
        return Err(Error::System("Tasks file changed during review; try again.".into()));
    }
    Ok((stamp, opened.text))
}
fn system(e: impl std::fmt::Display) -> Error { Error::System(e.to_string()) }
fn safe_literal(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(|c| c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}
fn parse_catalog(text: &str, root: &Path) -> Result<Vec<TaskEntry>, Error> {
    if text.len() > MAX_CONFIG { return Err(Error::InvalidInput); }
    let value = fe_settings::parse_jsonc(text).map_err(system)?;
    let object = value.as_object().ok_or(Error::InvalidInput)?;
    if object.get("version").and_then(Value::as_str) != Some("2.0.0") {
        return Err(Error::System("Only tasks.json version 2.0.0 is supported.".into()));
    }
    let global_supported = object.keys().all(|k| matches!(k.as_str(), "version" | "tasks" | "$schema"));
    let rows = object.get("tasks").and_then(Value::as_array).ok_or(Error::InvalidInput)?;
    if rows.len() > MAX_TASKS { return Err(Error::System("Task count exceeds 256.".into())); }
    Ok(rows.iter().enumerate().map(|(index, row)| {
        let label = row.get("label").and_then(Value::as_str).filter(|s| !s.is_empty() && safe_literal(s, 256));
        let kind = row.get("type").and_then(Value::as_str).filter(|s| safe_literal(s, 80)).unwrap_or("unknown");
        let process = if !global_supported {
            Err("Global task defaults, inputs and OS overrides are unsupported.".into())
        } else if label.is_none() {
            Err("Task needs a bounded, unambiguous label.".into())
        } else {
            parse_process(row, root)
        };
        TaskEntry { label: label.map(str::to_owned).unwrap_or_else(|| format!("Task {}", index+1)),
            kind: kind.into(), process }
    }).collect())
}
fn parse_process(row: &Value, root: &Path) -> Result<ProcessSpec, String> {
    let object = row.as_object().ok_or("Task must be an object.")?;
    if object.get("type").and_then(Value::as_str) != Some("process") {
        return Err("Only direct process tasks are supported; shell and extension-provided tasks do not run.".into());
    }
    // No ignored executable semantics. Even benign unsupported overrides
    // remain visible as unsupported instead of changing task behavior.
    if !object.keys().all(|k| matches!(k.as_str(), "label" | "type" | "command" | "args" | "options" | "group" | "detail" | "problemMatcher")) {
        return Err("Task has unsupported dependencies, options, providers or run settings.".into());
    }
    if object.get("problemMatcher").is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty)) {
        return Err("Task problem matchers are not implemented.".into());
    }
    if let Some(options) = object.get("options") {
        let options = options.as_object().ok_or("Unsupported task options.")?;
        if options.keys().any(|k| k != "cwd") || options.get("cwd").is_some_and(|v| {
            !v.as_str().is_some_and(|s| s == "${workspaceFolder}" || root.to_str() == Some(s))
        }) {
            return Err("Only the approved workspace root as cwd is supported; task env and shell overrides are not.".into());
        }
    }
    let command = object.get("command").and_then(Value::as_str)
        .filter(|s| !s.is_empty() && safe_literal(s, 4096) && !s.contains("${"))
        .ok_or("Command must be a literal absolute native executable path.")?;
    let command = PathBuf::from(command);
    if !command.is_absolute() {
        return Err("Use an absolute native executable path (no PATH lookup or shell).".into());
    }
    let mut args = Vec::new();
    let mut total = 0;
    if let Some(raw) = object.get("args") {
        let values = raw.as_array().ok_or("Only literal string argv arrays are supported.")?;
        if values.len() > MAX_ARGS { return Err("Too many task arguments.".into()); }
        for value in values {
            let arg = value.as_str().filter(|s| safe_literal(s, MAX_ARG_BYTES) && !s.contains("${"))
                .ok_or("Arguments must be bounded literal strings with no variables or control formatting.")?;
            total += arg.len();
            if total > MAX_ARG_TOTAL { return Err("Task arguments exceed 16 KiB.".into()); }
            args.push(arg.into());
        }
    }
    Ok(ProcessSpec { command, args })
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[derive(Debug, Eq, PartialEq)]
struct Fingerprint {
    dev: u64, ino: u64, mode: u32, len: u64, mtime: (i64,i64), ctime: (i64,i64),
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
impl Fingerprint {
    fn of(meta: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self { dev: meta.dev(), ino: meta.ino(), mode: meta.mode(), len: meta.len(),
            mtime: (meta.mtime(), meta.mtime_nsec()), ctime: (meta.ctime(), meta.ctime_nsec()) }
    }
}
struct Executable {
    path: PathBuf,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    identity: Fingerprint,
}
impl Executable {
    fn review(path: &Path) -> Result<Self, Error> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let path = path.canonicalize().map_err(system)?;
            let identity = inspect_executable(&path)?;
            Ok(Self { path, identity })
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        { let _ = path; Err(Error::Unsupported) }
    }
    fn recheck(&self) -> Result<(), Error> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            if self.path.canonicalize().map_err(system)? != self.path
                || inspect_executable(&self.path)? != self.identity
            {
                return Err(Error::System("Task executable changed; review again.".into()));
            }
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        { Err(Error::Unsupported) }
    }
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn inspect_executable(path: &Path) -> Result<Fingerprint, Error> {
    use std::{fs::{self, OpenOptions}, io::Read, os::unix::fs::OpenOptionsExt};
    if !path.to_str().is_some_and(|p| safe_literal(p, 4096)) {
        return Err(Error::InvalidInput);
    }
    let name = path.file_name().and_then(|n| n.to_str()).ok_or(Error::InvalidInput)?.to_ascii_lowercase();
    // Direct invocation of a shell/commonly named scripting interpreter is
    // intentionally not supported. Native programs can still run arbitrary
    // code with the user account; review is not a sandbox or certification.
    if matches!(name.as_str(), "sh"|"bash"|"zsh"|"dash"|"fish"|"ksh"|"csh"|"tcsh"|"ash"|"pwsh"|"powershell"|
        "cmd"|"env"|"sudo"|"doas"|"osascript"|"node"|"nodejs"|"deno"|"bun"|"ruby"|"perl"|"php"|"lua"|"swift"|"swiftc")
        || name.starts_with("python") || name.starts_with("pypy")
    {
        return Err(Error::System("Shells, interpreters and privilege launchers are unsupported.".into()));
    }
    let metadata = fs::symlink_metadata(path).map_err(system)?;
    let first = Fingerprint::of(&metadata);
    if !metadata.is_file() || first.mode & 0o111 == 0 {
        return Err(Error::System("Task command must be a regular executable binary.".into()));
    }
    let mut file = OpenOptions::new().read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path).map_err(system)?;
    let held = file.metadata().map_err(system)?;
    if !held.is_file() || Fingerprint::of(&held) != first {
        return Err(Error::System("Task executable changed during review.".into()));
    }
    let mut header = [0;4];
    file.read_exact(&mut header).map_err(system)?;
    let native = if cfg!(target_os = "macos") {
        matches!(header, [0xcf,0xfa,0xed,0xfe] | [0xce,0xfa,0xed,0xfe] |
            [0xfe,0xed,0xfa,0xcf] | [0xfe,0xed,0xfa,0xce] | [0xca,0xfe,0xba,0xbe] |
            [0xbe,0xba,0xfe,0xca] | [0xca,0xfe,0xba,0xbf] | [0xbf,0xba,0xfe,0xca])
    } else { header == [0x7f,b'E',b'L',b'F'] };
    if !native || Fingerprint::of(&file.metadata().map_err(system)?) != first {
        return Err(Error::System("Task command is not a reviewed native binary.".into()));
    }
    Ok(first)
}

/// Immutable reviewed executable, root, config stamp and argument list.
/// Consumed by the explicit Start action; never created by ordinary startup.
pub struct TaskPlan {
    catalog: Arc<TaskCatalog>,
    index: usize,
    label: String,
    executable: Executable,
    args: Vec<String>,
}
impl TaskPlan {
    pub fn label(&self) -> &str { &self.label }
    pub fn directory(&self) -> &Path { self.catalog.directory() }
    pub fn executable(&self) -> &Path { &self.executable.path }
    pub fn args(&self) -> &[String] { &self.args }
    pub fn belongs_to(&self, root: &Arc<Workspace>) -> bool { self.catalog.belongs_to(root) }
    pub(crate) fn recheck(&self, cancelled: &AtomicBool) -> Result<(), Error> {
        if cancelled.load(Ordering::Acquire) { return Err(Error::Denied); }
        self.catalog.recheck()?;
        self.executable.recheck()?;
        if cancelled.load(Ordering::Acquire) { return Err(Error::Denied); }
        Ok(())
    }
    /// User explicitly approved the exact immutable plan. The PTY backend
    /// rechecks file/root/config identities immediately before process spawn.
    pub fn start(self, size: TerminalSize, consent: LaunchConsent, cancelled: &AtomicBool) -> Result<StartedTask, Error> {
        if consent != LaunchConsent::Confirmed || cancelled.load(Ordering::Acquire) {
            return Err(Error::Denied);
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let session = TerminalSession::start_reviewed_task(&self, size, cancelled)?;
            if cancelled.load(Ordering::Acquire) { return Err(Error::Denied); }
            let repeat = TaskRepeat { catalog: self.catalog.clone(), index: self.index };
            Ok(StartedTask { label: self.label, cwd: self.catalog.directory().to_owned(), session, repeat })
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        { let _ = size; Err(Error::Unsupported) }
    }
}
/// Opaque identity of a previously started task's exact indexed catalog
/// row, not a label, path-only lookup, or cached launch approval. Re-review
/// reads only the same config stamp and checks a fresh executable identity.
#[derive(Clone)]
pub struct TaskRepeat {
    catalog: Arc<TaskCatalog>,
    index: usize,
}
impl TaskRepeat {
    pub fn label(&self) -> &str { self.catalog.entries[self.index].label() }
    pub fn belongs_to(&self, root: &Arc<Workspace>) -> bool { self.catalog.belongs_to(root) }
    pub fn review(&self, root: &Arc<Workspace>) -> Result<TaskPlan, Error> {
        if !self.belongs_to(root) { return Err(Error::Denied); }
        self.catalog.review(self.index)
    }
}
pub struct StartedTask {
    pub(crate) label: String,
    pub(crate) cwd: PathBuf,
    pub(crate) session: TerminalSession,
    repeat: TaskRepeat,
}
impl StartedTask {
    /// The app should remember this only after adopting the owned child.
    pub fn repeat(&self) -> TaskRepeat { self.repeat.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn fixture_catalog(rows: Vec<Value>) -> (tempfile::TempDir, Arc<Workspace>) {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join(".vscode")).unwrap();
        let config = json!({"version":"2.0.0","tasks":rows});
        fs::write(temp.path().join(TASKS_FILE), format!("// Explicit synthetic tasks.\n{config}")).unwrap();
        let root = Arc::new(Workspace::open(temp.path()).unwrap());
        (temp, root)
    }

    #[test]
    fn parsing_is_inert_and_unsupported_execution_semantics_are_reported() {
        let rows = vec![
            json!({"label":"process","type":"process","command":"/usr/bin/tool","args":["hello world",";literal"],"problemMatcher":[]}),
            json!({"label":"shell","type":"shell","command":"must-not-run"}),
            json!({"label":"PATH","type":"process","command":"cargo"}),
            json!({"label":"variable","type":"process","command":"/usr/bin/tool","args":["${command:unsafe}"]}),
            json!({"label":"autorun","type":"process","command":"/usr/bin/tool","runOptions":{"runOn":"folderOpen"}}),
            json!({"label":"deps","type":"process","command":"/usr/bin/tool","dependsOn":["shell"]}),
            json!({"label":"cwd","type":"process","command":"/usr/bin/tool","options":{"cwd":"/other"}}),
            json!({"label":"env","type":"process","command":"/usr/bin/tool","options":{"env":{"TOKEN":"x"}}}),
            json!({"label":"problem","type":"process","command":"/usr/bin/tool","problemMatcher":"$some"}),
        ];
        let (_temp, root) = fixture_catalog(rows);
        let catalog = TaskCatalog::load(root).unwrap();
        assert_eq!(catalog.entries().len(), 9);
        assert!(catalog.entries()[0].unsupported_reason().is_none());
        for row in &catalog.entries()[1..] {
            assert!(row.unsupported_reason().is_some(), "{}", row.label());
        }
        assert!(catalog.entries()[0].process.as_ref().unwrap().args == ["hello world", ";literal"]);
        let entries = parse_catalog(r#"{"version":"2.0.0","command":"other", "tasks":[{"label":"x","type":"process","command":"/usr/bin/tool",},],}"#, Path::new("/tmp")).unwrap();
        assert!(entries[0].unsupported_reason().is_some());
        let entries = parse_catalog(r#"{"version":"2.0.0","tasks":[{"label":"x","type":"process","command":"/usr/bin/tool", "options":{"cwd":"${workspaceFolder}"},},],}"#, Path::new("/tmp")).unwrap();
        assert!(entries[0].unsupported_reason().is_none());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn process_row() -> Value {
        json!({"label":"fixed synthetic task","type":"process",
            "command":std::env::current_exe().unwrap().to_str().unwrap(),
            "args":["--exact","task::tests::fixed_task_fixture_child","--nocapture"]})
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn fixed_task_fixture_child() {
        use std::io::{IsTerminal, Write};
        let cwd = std::env::current_dir().unwrap();
        // Inert in ordinary tests. Only this fixed synthetic PTY task
        // harness creates the temporary marker and restricted HOME.
        if !std::io::stdin().is_terminal()
            || std::env::var_os("HOME").as_deref() != Some(cwd.as_os_str())
            || fs::read(cwd.join(".fe-task-test-approval")).ok().as_deref() != Some(b"fixed fixture")
        { return; }
        assert!(std::io::stdout().is_terminal());
        assert_eq!(std::env::var("TERM").unwrap(), "xterm-256color");
        assert!(std::env::var_os("SSH_AUTH_SOCK").is_none());
        assert!(std::env::var_os("BASH_ENV").is_none());
        fs::write(cwd.join("executed"), b"exact cwd").unwrap();
        println!("\x1b[32mTASK_READY\x1b[0m");
        std::io::stdout().flush().unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn explicit_task_plan_starts_fixed_native_fixture_in_pty_and_retains_output() {
        let _scenario = crate::pty_fixture_guard();
        use std::{time::{Duration,Instant}, thread};
        let (_temp, root) = fixture_catalog(vec![process_row()]);
        let directory = root.root().to_owned();
        fs::write(directory.join(".fe-task-test-approval"), b"fixed fixture").unwrap();
        let catalog = Arc::new(TaskCatalog::load(root).unwrap());
        let cancelled = AtomicBool::new(false);
        let denied = catalog.review(0).unwrap();
        assert_eq!(denied.directory(), directory);
        assert!(matches!(denied.start(TerminalSize::default(), LaunchConsent::Denied, &cancelled), Err(Error::Denied)));
        assert!(!directory.join("executed").exists());
        let plan = catalog.review(0).unwrap();
        assert_eq!(plan.args()[0], "--exact");
        assert!(!directory.join("executed").exists());
        let task = plan.start(TerminalSize::new(16,80).unwrap(), LaunchConsent::Confirmed, &cancelled).unwrap();
        let mut tabs = crate::TerminalTabs::default();
        tabs.adopt_task(task).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !tabs.active().unwrap().session().status().is_finished() {
            tabs.poll();
            assert!(Instant::now() < deadline, "task fixture timeout");
            thread::sleep(Duration::from_millis(10));
        }
        let tab = tabs.active().unwrap();
        assert_eq!(tab.task_label(), Some("fixed synthetic task"));
        assert_eq!(tab.directory(), directory);
        assert_eq!(tab.session().status(), &crate::SessionStatus::Exited { code:0, signal:None });
        assert!(tab.session().model().contents().contains("TASK_READY"), "{:?}", tab.session().model().contents());
        assert_eq!(fs::read(directory.join("executed")).unwrap(), b"exact cwd");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn rerun_keeps_exact_index_requires_new_consent_and_rejects_changed_scope_or_config() {
        let _scenario=crate::pty_fixture_guard();
        use std::{thread,time::{Duration,Instant}};
        let second=process_row();
        let mut first=second.clone();first["args"]=json!(["--list"]);
        let (temp,root)=fixture_catalog(vec![first,second]);
        let directory=root.root().to_owned();
        fs::write(directory.join(".fe-task-test-approval"),b"fixed fixture").unwrap();
        let catalog=Arc::new(TaskCatalog::load(root.clone()).unwrap());
        let cancelled=AtomicBool::new(false);
        let mut tabs=crate::TerminalTabs::default();
        let task=catalog.review(1).unwrap().start(TerminalSize::default(),LaunchConsent::Confirmed,&cancelled).unwrap();
        let repeat=task.repeat();
        assert_eq!(repeat.label(),"fixed synthetic task");
        assert!(repeat.belongs_to(&root));
        let first_id=tabs.adopt_task(task).unwrap();
        fn await_exit(tabs:&mut crate::TerminalTabs){
            let deadline=Instant::now()+Duration::from_secs(15);
            while !tabs.active().unwrap().session().status().is_finished(){
                tabs.poll();assert!(Instant::now()<deadline,"repeat fixture timeout");thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(tabs.active().unwrap().session().status(),&crate::SessionStatus::Exited{code:0,signal:None});
        }
        await_exit(&mut tabs);
        assert!(tabs.dismiss_finished(first_id));
        fs::remove_file(directory.join("executed")).unwrap();
        let same_path_unapproved=Arc::new(Workspace::open(&directory).unwrap());
        assert!(!repeat.belongs_to(&same_path_unapproved));
        assert!(repeat.review(&same_path_unapproved).is_err());
        let plan=repeat.review(&root).unwrap();
        assert_eq!(plan.args()[0],"--exact","same label must not select first row");
        assert!(!directory.join("executed").exists());
        assert!(matches!(plan.start(TerminalSize::default(),LaunchConsent::Denied,&cancelled),Err(Error::Denied)));
        assert!(!directory.join("executed").exists());
        let task=repeat.review(&root).unwrap().start(TerminalSize::default(),LaunchConsent::Confirmed,&cancelled).unwrap();
        tabs.adopt_task(task).unwrap();await_exit(&mut tabs);
        assert_eq!(fs::read(directory.join("executed")).unwrap(),b"exact cwd");
        fs::remove_file(directory.join("executed")).unwrap();
        fs::write(directory.join(TASKS_FILE),b"{\"version\":\"2.0.0\",\"tasks\":[]}").unwrap();
        assert!(repeat.review(&root).is_err());assert!(!directory.join("executed").exists());
        // Separately verify a physically replaced approved path refuses even
        // while its old held directory's original config remains accessible.
        let new_dir=temp.path().join("replacement-root");fs::create_dir(&new_dir).unwrap();
        let new_root=Arc::new(Workspace::open(&new_dir).unwrap());
        fs::create_dir(new_dir.join(".vscode")).unwrap();
        fs::write(new_dir.join(TASKS_FILE),serde_json::to_vec(&json!({"version":"2.0.0","tasks":[process_row()]})).unwrap()).unwrap();
        let catalog=Arc::new(TaskCatalog::load(new_root.clone()).unwrap());
        let plan=catalog.review(0).unwrap();
        fs::rename(&new_dir,temp.path().join("old-root")).unwrap();fs::create_dir(&new_dir).unwrap();
        assert!(plan.start(TerminalSize::default(),LaunchConsent::Confirmed,&cancelled).is_err());
        assert!(TaskCatalog::load(new_root).is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn changed_config_native_binary_and_cancelled_start_never_execute() {
        let _scenario = crate::pty_fixture_guard();
        use std::{io::Read, os::unix::fs::PermissionsExt};
        let (_temp, root) = fixture_catalog(vec![process_row()]);
        let dir = root.root().to_owned();
        let catalog = Arc::new(TaskCatalog::load(root.clone()).unwrap());
        let plan = catalog.review(0).unwrap();
        fs::write(dir.join(TASKS_FILE), b"{\"version\":\"2.0.0\",\"tasks\":[]}").unwrap();
        assert!(plan.start(TerminalSize::default(), LaunchConsent::Confirmed, &AtomicBool::new(false)).is_err());
        assert!(!dir.join("executed").exists());
        let candidate = dir.join("native-header-test");
        let mut magic = [0; 32];
        fs::File::open(std::env::current_exe().unwrap()).unwrap().read_exact(&mut magic).unwrap();
        fs::write(&candidate, magic).unwrap();
        fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join(TASKS_FILE), serde_json::to_vec(&json!({"version":"2.0.0","tasks":[{"label":"header-only","type":"process","command":candidate}]})).unwrap()).unwrap();
        let catalog = Arc::new(TaskCatalog::load(root).unwrap());
        let plan = catalog.review(0).unwrap();
        fs::write(&candidate, b"not a native executable").unwrap();
        assert!(plan.start(TerminalSize::default(), LaunchConsent::Confirmed, &AtomicBool::new(false)).is_err());
        assert!(Executable::review(Path::new("/bin/bash")).is_err());
        let (_other, root) = fixture_catalog(vec![process_row()]);
        let catalog = Arc::new(TaskCatalog::load(root).unwrap());
        let plan = catalog.review(0).unwrap();
        assert!(matches!(plan.start(TerminalSize::default(), LaunchConsent::Confirmed, &AtomicBool::new(true)), Err(Error::Denied)));
    }
}
