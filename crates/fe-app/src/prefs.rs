//! Session user overrides plus the selected workspace's optional .vscode/settings.json. No access
//! to system VS Code profiles, external providers or executable settings.
use fe_settings::{Layer, LineNumbers, SessionOverrides, Settings};
use fe_workspace::Workspace;
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender, TrySendError},
    Arc, Weak,
};
use std::time::{Duration, Instant};

struct PreferenceKey {
    owner: Option<Weak<Workspace>>,
    file: Option<PathBuf>,
    file_identity: Option<(u64, u64)>,
    language: String,
}
struct DetectedLanguage {
    owner: Option<Weak<Workspace>>,
    path: PathBuf,
    file_identity: Option<(u64, u64)>,
    language: String,
}

#[derive(Default)]
pub struct Preferences {
    key: Option<PreferenceKey>,
    detected: Option<DetectedLanguage>,
    pub values: Settings,
    pub issues: Vec<String>,
    invalidation: u64,
    user_theme_generation: u64,
    user: Arc<SessionOverrides>,
    origins: BTreeMap<&'static str, Layer>,
}

fn same_owner(cached: &Option<Weak<Workspace>>, owner: Option<&Arc<Workspace>>) -> bool {
    match (cached, owner) {
        (None, None) => true,
        (Some(old), Some(current)) => old.as_ptr() == Arc::as_ptr(current),
        _ => false,
    }
}

impl Preferences {
    pub fn active_language(&self) -> Option<&str> {
        self.key.as_ref().map(|key| key.language.as_str())
    }

    /// The caller supplies the actual held Workspace Arc of the selected
    /// document's owning root. Never reopen the root from a path or choose
    /// another root when ownership is absent. A weak cache key distinguishes
    /// two accepted root handles even when their display path is identical,
    /// without retaining authorization for previously closed workspaces.
    pub fn sync_owned(
        &mut self,
        owner: Option<&Arc<Workspace>>,
        file: Option<&Path>,
        file_identity: Option<(u64, u64)>,
        detected: Option<&str>,
    ) {
        // The supplied root must lexically own the file too. Resolve/authorize
        // ownership in the workbench before this cheap path check. In
        // particular, an unrelated active root cannot supply settings.
        let owner = owner.filter(|root| file.is_none_or(|path| file_owner_matches(root, path)));
        if self.detected.as_ref().is_some_and(|old| {
            Some(old.path.as_path()) != file
                || old.file_identity != file_identity
                || !same_owner(&old.owner, owner)
        }) {
            self.detected = None;
        }
        if let (Some(path), Some(id)) = (file, detected) {
            if self.detected.as_ref().is_none_or(|old| old.language != id) {
                self.detected = Some(DetectedLanguage {
                    owner: owner.map(Arc::downgrade),
                    path: path.into(),
                    file_identity,
                    language: id.into(),
                });
            }
        }
        let fallback_language = fallback_language(file);
        let language = self
            .detected
            .as_ref()
            .map_or(fallback_language, |old| old.language.as_str());
        if self.key.as_ref().is_some_and(|key| {
            same_owner(&key.owner, owner)
                && key.file.as_deref() == file
                && key.file_identity == file_identity
                && key.language == language
        }) {
            return;
        }

        // The only metadata/config reads occur on owner, exact named
        // resource/identity or language changes (or explicit invalidation).
        // Never poll the active file on an ordinary paint. A stale working
        // copy cannot silently inherit the config of a newly approved
        // replacement directory at the same display path.
        let language = language.to_owned();
        let (text, read_issue) =
            match owner.map(|workspace| read_active_config(workspace, file, file_identity)) {
                Some(Ok(text)) => (text, None),
                Some(Err(error)) => (None, Some(error)),
                None => (None, None),
            };
        let (result, issues) = resolved(&self.user, text.as_deref(), &language, read_issue);
        self.origins = fe_settings::REGISTRY.iter()
            .filter_map(|s| result.origin(s.key).map(|origin| (s.key, origin)))
            .collect();
        self.values = result.values;
        self.issues = issues;
        self.key = Some(PreferenceKey {
            owner: owner.map(Arc::downgrade),
            file: file.map(Path::to_path_buf),
            file_identity,
            language,
        });
    }

    pub fn invalidate(&mut self) {
        self.key = None;
        self.invalidation = self.invalidation.wrapping_add(1);
    }

    pub(crate) fn settings_owner(&self) -> Option<Weak<Workspace>> {
        self.key.as_ref().and_then(|key| key.owner.clone())
    }

    pub(crate) fn user_snapshot(&self) -> &Arc<SessionOverrides> {
        &self.user
    }

    /// The built-in theme picker is a second way to edit the same typed
    /// session user setting. A workspace colorTheme still has precedence.
    pub(crate) fn set_session_theme(&mut self, id: &'static str) {
        let mut next = (**self.user_snapshot()).clone();
        if next.set("workbench.colorTheme", fe_settings::SettingValue::Choice(id.into())).is_ok() {
            self.set_user(next);
        }
    }

    /// The title-bar menu and Settings editor both edit the same user override.
    pub(crate) fn set_session_status_bar_visible(&mut self, visible: bool) {
        let mut next = (**self.user_snapshot()).clone();
        if next.set("workbench.statusBar.visible", fe_settings::SettingValue::Bool(visible)).is_ok() {
            self.set_user(next);
        }
    }

    /// Resolve on explicit Save against only the source working copy's held
    /// owner. A Save As dialog is not approval to import a new root's settings.
    pub(crate) fn save_endings(&self, owner: Option<&Arc<Workspace>>, source: Option<&Path>, identity: Option<(u64, u64)>, detected: Option<&str>) -> (bool, bool) {
        let cached = self.detected.as_ref().filter(|old| Some(old.path.as_path()) == source
            && old.file_identity == identity && same_owner(&old.owner, owner));
        let lang = detected.or_else(|| cached.map(|lang| lang.language.as_str())).unwrap_or_else(|| fallback_language(source));
        let workspace = match owner.zip(source) {
            Some((root, path)) => match read_active_config(root, Some(path), identity) {
                Ok(text) => text,
                // No transformations from a stale or unverified settings owner.
                Err(_) => return (false, false),
            },
            None => None,
        };
        let values = fe_settings::resolve(Some(self.user.json()), workspace.as_deref(), Some(lang)).values;
        (values.insert_final_newline, values.trim_final_newlines)
    }

    pub(crate) fn origin(&self, key: &str) -> Layer {
        self.origins.get(key).copied().unwrap_or(Layer::Default)
    }

    pub(crate) fn user_theme_generation(&self) -> u64 { self.user_theme_generation }

    /// Explicitly return from a local declarative request to the typed
    /// builtin setting, even if that builtin's stored value did not change.
    pub(crate) fn invalidate_theme_choice(&mut self) {
        self.user_theme_generation = self.user_theme_generation.wrapping_add(1);
    }

    pub(crate) fn set_user(&mut self, next: SessionOverrides) {
        if self.user.json() != next.json() {
            if self.user.values().color_theme != next.values().color_theme
                || self.user.has_override("workbench.colorTheme") != next.has_override("workbench.colorTheme") {
                self.invalidate_theme_choice();
            }
            self.user = Arc::new(next);
            self.invalidate();
        }
    }

    /// Explicit workspace refresh also invalidates parked view settings.
    pub fn invalidation_generation(&self) -> u64 {
        self.invalidation
    }
}
/// For a named editor, bind the selected root and actual already-open file
/// identity before reading even inert settings. Scope and file probes are
/// metadata only, via the held descriptor, and no file contents are opened.
/// Untitled/no selected named document may use the deliberately selected
/// workspace's ordinary inert defaults; there is no resource to traverse.
fn read_active_config(
    workspace: &Workspace,
    file: Option<&Path>,
    file_identity: Option<(u64, u64)>,
) -> Result<Option<String>, String> {
    let binding = match file {
        Some(path) => {
            if !file_owner_matches(workspace, path) {
                return Err("Editor file is outside the approved settings owner".into());
            }
            let expected = file_identity.ok_or_else(|| {
                "Open file has no approved physical identity for workspace settings".to_owned()
            })?;
            let (device, inode) = workspace
                .root_identity()
                .map_err(|e| format!("Could not verify workspace settings owner: {e}"))?;
            let relative = path
                .strip_prefix(workspace.root())
                .map_err(|_| "Editor path escaped approved owner")?;
            Some((
                fe_scm_write::RootIdentity { device, inode },
                relative,
                expected,
            ))
        }
        None => None,
    };
    let verify = || -> Result<(), String> {
        if let Some((root, relative, expected)) = binding {
            root.verify(workspace.root()).map_err(|_| {
                "Workspace settings owner changed; select the folder again".to_owned()
            })?;
            if !workspace
                .file_stamp(relative)
                .is_ok_and(|stamp| stamp.file_identity() == expected)
            {
                return Err("Open editor no longer matches the approved file identity".into());
            }
        }
        Ok(())
    };
    verify()?;
    let text = match workspace.read_text_bounded(CONFIG, fe_settings::MAX_CONFIG_BYTES) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not read workspace settings: {error}")),
    };
    verify()?;
    Ok(text)
}

fn fallback_language(file: Option<&Path>) -> &'static str {
    match fe_syntax::Language::from_path(file.unwrap_or(Path::new(""))) {
        fe_syntax::Language::Plain => "plaintext",
        fe_syntax::Language::Tsx => "typescriptreact",
        fe_syntax::Language::Rust => "rust",
        fe_syntax::Language::TypeScript => "typescript",
        fe_syntax::Language::JavaScript => "javascript",
        fe_syntax::Language::Python => "python",
        fe_syntax::Language::Json => "json",
    }
}

fn resolved(
    user: &SessionOverrides,
    text: Option<&str>,
    language: &str,
    read_issue: Option<String>,
) -> (fe_settings::ResolvedSettings, Vec<String>) {
    let result = fe_settings::resolve(Some(user.json()), text, Some(language));
    let mut issues: Vec<_> = result.diagnostics.iter().map(|d| d.message.clone()).collect();
    if result.additional_diagnostics > 0 {
        issues.push(format!(
            "{} more settings diagnostics",
            result.additional_diagnostics
        ));
    }
    if let Some(issue) = read_issue {
        issues.push(issue);
    }
    (result, issues)
}

// Source intent: pinned Code-OSS
// src/vs/editor/common/services/textResourceConfigurationService.ts resolves
// editor settings by resource and language, not the active group.
// Microsoft Corporation, MIT; docs/parity/CODE-OSS-LICENSE.txt. The
// native grouped presenter resolves only Fe Code's typed, inert settings
// from the explicitly approved descriptor owner. No IDE profile access.
const CONFIG: &str = ".vscode/settings.json";
const CHECK_INTERVAL: Duration = Duration::from_secs(2);
const RETRY_INTERVAL: Duration = Duration::from_millis(40);
const MAX_VISIBLE: usize = fe_editor_groups::MAX_GROUPS;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProbeStamp {
    Missing,
    File(fe_workspace::FileStamp),
}

struct ViewPreference {
    owner: Weak<Workspace>,
    file: PathBuf,
    file_identity: (u64, u64),
    instance: u64,
    language: String,
    invalidation: u64,
    values: Settings,
    issues: Vec<String>,
    probe: Option<ProbeStamp>,
    checked: Option<Instant>,
    pending: Option<Arc<AtomicBool>>,
}

impl Drop for ViewPreference {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl ViewPreference {
    fn cancel(&mut self) {
        if let Some(job) = self.pending.take() {
            job.store(true, Ordering::Release);
        }
    }

    fn reset(&mut self, user: &SessionOverrides) {
        self.cancel();
        self.values = user.values().clone();
        self.issues.clear();
        self.probe = None;
        self.checked = None;
    }
}

struct PreferenceJob {
    copy: u64,
    owner: Weak<Workspace>,
    relative: PathBuf,
    file_identity: (u64, u64),
    language: String,
    prior: Option<ProbeStamp>,
    user: Arc<SessionOverrides>,
    cancelled: Arc<AtomicBool>,
    repaint: eframe::egui::Context,
}
struct PreferenceReply {
    copy: u64,
    cancelled: Arc<AtomicBool>,
    result: LoadResult,
}
enum LoadResult {
    Unchanged,
    Updated {
        values: Settings,
        issues: Vec<String>,
        probe: Option<ProbeStamp>,
    },
}

fn load_owned(job: &PreferenceJob) -> LoadResult {
    let failure = |reason: String| {
        let (result, issues) = resolved(&job.user, None, &job.language, Some(reason));
        LoadResult::Updated {
            values: result.values,
            issues,
            probe: None,
        }
    };
    let Some(root) = job.owner.upgrade() else {
        return failure("Approved workspace settings owner no longer exists".into());
    };
    let Ok((device, inode)) = root.root_identity() else {
        return failure("Could not verify approved workspace settings owner".into());
    };
    let identity = fe_scm_write::RootIdentity { device, inode };
    let verify = || identity.verify(root.root());
    // Do not open a replacement by pathname, even if it has the same display
    // name. All config metadata/content is read through the original held FD.
    if job.cancelled.load(Ordering::Acquire) || verify().is_err() {
        return failure("Workspace settings owner changed; select the folder again".into());
    }
    // The selected open copy must still identify a regular file in this
    // exact approved root. Reapproval at the same displayed path does not
    // assign the old dirty working copy to a newly substituted inode.
    let file_matches = || {
        root.file_stamp(&job.relative)
            .is_ok_and(|stamp| stamp.file_identity() == job.file_identity)
    };
    if !file_matches() {
        return failure("Open editor no longer matches the approved file identity".into());
    }
    let probe = match root.file_stamp(CONFIG) {
        Ok(stamp) => ProbeStamp::File(stamp),
        Err(e) if e.kind() == ErrorKind::NotFound => ProbeStamp::Missing,
        Err(e) => return failure(format!("Could not read workspace settings metadata: {e}")),
    };
    if job.cancelled.load(Ordering::Acquire) {
        return failure("Workspace settings request was superseded".into());
    }
    let result = if job.prior == Some(probe) {
        LoadResult::Unchanged
    } else {
        let text = match probe {
            ProbeStamp::Missing => None,
            ProbeStamp::File(stamp) => {
                if stamp.len_bytes() > fe_settings::MAX_CONFIG_BYTES as u64 {
                    return failure(
                        "Workspace settings exceed the bounded configuration size".into(),
                    );
                }
                match root.read_document_matching(CONFIG, &stamp) {
                    Ok(opened) => Some(opened.text),
                    Err(e) => {
                        return failure(format!("Could not read exact workspace settings: {e}"))
                    }
                }
            }
        };
        let (result, issues) = resolved(&job.user, text.as_deref(), &job.language, None);
        LoadResult::Updated {
            values: result.values,
            issues,
            probe: Some(probe),
        }
    };
    if job.cancelled.load(Ordering::Acquire) || verify().is_err() || !file_matches() {
        failure("Workspace settings owner or open file identity changed".into())
    } else {
        result
    }
}

struct PreferenceWorker {
    send: SyncSender<PreferenceJob>,
    replies: Receiver<PreferenceReply>,
}
impl PreferenceWorker {
    fn start() -> std::io::Result<Self> {
        let (send, requests) = mpsc::sync_channel::<PreferenceJob>(MAX_VISIBLE);
        let (result, replies) = mpsc::channel();
        std::thread::Builder::new()
            .name("fe-view-prefs".into())
            .spawn(move || {
                // One serialized bounded job lane for every visible pane. A
                // revocation/supersession drops the result and stops queued IO.
                while let Ok(job) = requests.recv() {
                    if job.cancelled.load(Ordering::Acquire) {
                        continue;
                    }
                    let loaded = load_owned(&job);
                    if !job.cancelled.load(Ordering::Acquire) {
                        if result
                            .send(PreferenceReply {
                                copy: job.copy,
                                cancelled: job.cancelled,
                                result: loaded,
                            })
                            .is_err()
                        {
                            break;
                        }
                        job.repaint.request_repaint();
                    }
                }
            })?;
        Ok(Self { send, replies })
    }
}

/// Resource-local defaults and cached resolved settings for visible *copies*
/// (not views). The UI path never reads configuration or filesystem metadata.
/// Every job is rooted in an already granted weak descriptor capability.
#[derive(Default)]
pub struct VisiblePreferences {
    copies: BTreeMap<u64, ViewPreference>,
    worker: Option<PreferenceWorker>,
    unavailable: bool,
}

pub fn file_owner_matches(owner: &Workspace, file: &Path) -> bool {
    file.is_absolute()
        && file.strip_prefix(owner.root()).is_ok_and(|p| {
            !p.as_os_str().is_empty()
                && p.components()
                    .all(|part| matches!(part, Component::Normal(_)))
        })
}

impl VisiblePreferences {
    fn poll(&mut self, now: Instant) {
        let Some(worker) = &self.worker else { return };
        for reply in worker.replies.try_iter() {
            let Some(entry) = self.copies.get_mut(&reply.copy) else {
                continue;
            };
            if !entry
                .pending
                .as_ref()
                .is_some_and(|token| Arc::ptr_eq(token, &reply.cancelled))
            {
                continue;
            }
            entry.pending = None;
            entry.checked = Some(now);
            if let LoadResult::Updated {
                values,
                issues,
                probe,
            } = reply.result
            {
                entry.values = values;
                entry.issues = issues;
                entry.probe = probe;
            }
        }
    }

    /// Called for a visible working copy on paint; repaint is requested only
    /// when metadata check is due (or by the worker when its result arrives).
    #[allow(clippy::too_many_arguments)]
    pub fn settings(
        &mut self,
        c: &eframe::egui::Context,
        copy: u64,
        instance: u64,
        owner: Option<&Arc<Workspace>>,
        file: Option<&Path>,
        file_identity: Option<(u64, u64)>,
        detected: Option<&str>,
        invalidation: u64,
        user: &Arc<SessionOverrides>,
        now: Instant,
    ) -> Settings {
        self.poll(now);
        let Some(((owner, file), file_identity)) = owner
            .zip(file)
            .filter(|(owner, file)| file_owner_matches(owner, file))
            .zip(file_identity)
        else {
            self.copies.remove(&copy);
            return user.values().clone();
        };
        if self.copies.get(&copy).is_some_and(|e| {
            e.owner.as_ptr() != Arc::as_ptr(owner)
                || e.file != file
                || e.instance != instance
                || e.file_identity != file_identity
        }) {
            self.copies.remove(&copy);
        }
        if !self.copies.contains_key(&copy) && self.copies.len() >= MAX_VISIBLE {
            return user.values().clone();
        }
        let entry = self.copies.entry(copy).or_insert_with(|| ViewPreference {
            owner: Arc::downgrade(owner),
            file: file.to_owned(),
            file_identity,
            instance,
            language: detected
                .unwrap_or_else(|| fallback_language(Some(file)))
                .to_owned(),
            invalidation,
            values: user.values().clone(),
            issues: Vec::new(),
            probe: None,
            checked: None,
            pending: None,
        });
        if entry.invalidation != invalidation || detected.is_some_and(|id| id != entry.language) {
            entry.invalidation = invalidation;
            if let Some(language) = detected {
                entry.language = language.to_owned();
            }
            entry.reset(user);
        }
        let elapsed = entry.checked.map(|t| now.saturating_duration_since(t));
        let due = elapsed.is_none_or(|time| time >= CHECK_INTERVAL);
        if entry.pending.is_none() && due && !self.unavailable {
            if self.worker.is_none() {
                match PreferenceWorker::start() {
                    Ok(worker) => self.worker = Some(worker),
                    Err(e) => {
                        self.unavailable = true;
                        entry.issues =
                            vec![format!("Could not start workspace settings worker: {e}")];
                    }
                }
            }
            if let Some(worker) = &self.worker {
                let cancelled = Arc::new(AtomicBool::new(false));
                let job = PreferenceJob {
                    copy,
                    owner: entry.owner.clone(),
                    // Already validated lexical ownership above. Relative
                    // resource is used solely for descriptor metadata.
                    relative: entry
                        .file
                        .strip_prefix(owner.root())
                        .expect("validated file owner")
                        .to_owned(),
                    file_identity: entry.file_identity,
                    language: entry.language.clone(),
                    prior: entry.probe,
                    user: user.clone(),
                    cancelled: cancelled.clone(),
                    repaint: c.clone(),
                };
                match worker.send.try_send(job) {
                    Ok(()) => entry.pending = Some(cancelled),
                    Err(TrySendError::Full(_)) => c.request_repaint_after(RETRY_INTERVAL),
                    Err(TrySendError::Disconnected(_)) => {
                        self.unavailable = true;
                        entry.issues = vec!["Workspace settings worker disconnected".into()];
                    }
                }
            }
        } else if entry.pending.is_none() && !self.unavailable {
            if let Some(elapsed) = elapsed {
                c.request_repaint_after(CHECK_INTERVAL.saturating_sub(elapsed));
            }
        }
        entry.values.clone()
    }

    /// Cancel queued work as soon as a copy is not visible. Do not retain
    /// authorization or detached presentation state for closed editors.
    pub fn retain_visible(&mut self, copies: &BTreeSet<u64>) {
        self.copies.retain(|id, _| copies.contains(id));
    }
}

pub fn line_label(setting: LineNumbers, n: usize, active: usize) -> Option<String> {
    match setting {
        LineNumbers::Off => None,
        LineNumbers::Relative if n != active => Some(n.abs_diff(active).to_string()),
        LineNumbers::Interval if n != 1 && n != active && !n.is_multiple_of(10) => None,
        _ => Some(n.to_string()),
    }
}
/// EditorLayoutInfoComputer.computeLayout from pinned Code OSS editorOptions.ts:
/// one glyph lane, at least five digits, 10px decorations plus 16px folding space.
pub fn content_left(lines: usize, numbers: LineNumbers, line_height: f32, digit_width: f32) -> f32 {
    let digits = (lines.max(1).ilog10() + 1).max(5);
    let numbers = if numbers == LineNumbers::Off {
        0.
    } else {
        (digits as f32 * digit_width).round()
    };
    line_height + numbers + DECORATIONS
}
/// Native counterpart of lineNumbers.css: ordinary line numbers align to
/// the right edge of the measured number lane; the current line in relative
/// mode aligns left inside that same lane. No movement on horizontal scroll.
pub fn line_number_anchor(
    setting: LineNumbers,
    row: usize,
    active: usize,
    editor_left: f32,
    content_left: f32,
    line_height: f32,
) -> (f32, bool) {
    let left_align = setting == LineNumbers::Relative && row == active;
    (if left_align { editor_left + line_height } else { content_left - DECORATIONS }, left_align)
}

/// Code OSS adds a one-pixel top margin for an odd integer line height.
pub fn line_number_y_offset(line_height: f32) -> f32 {
    if line_height.fract() == 0. && (line_height as i32) % 2 == 1 { 1. } else { 0. }
}

/// Source editorOptions.ts EditorLayoutInfoComputer wrap policy, with
/// measured physical glyph advances in logical pixels.
pub fn wrap_width(mode: fe_settings::WordWrap, viewport: f32, columns: u16, cell: f32) -> f32 {
    let viewport = viewport.max(cell);
    let fixed = columns.max(1) as f32 * cell.max(1.);
    match mode {
        fe_settings::WordWrap::Off => f32::INFINITY,
        fe_settings::WordWrap::On => viewport,
        fe_settings::WordWrap::WordWrapColumn => fixed,
        fe_settings::WordWrap::Bounded => fixed.min(viewport),
    }
}
pub const DECORATIONS: f32 = 26.0;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detected_grammar_controls_only_its_selected_paths_language_override() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".vscode")).unwrap();
        std::fs::write(
            dir.path().join(".vscode/settings.json"),
            r#"{"[css]":{"editor.tabSize":3}}"#,
        )
        .unwrap();
        let owner = Arc::new(Workspace::open(dir.path()).unwrap());
        let css = owner.root().join("x.css");
        let other = owner.root().join("unknown.unknown");
        std::fs::write(&css, "body {}").unwrap();
        std::fs::write(&other, "plain").unwrap();
        let css_id = owner.file_stamp("x.css").unwrap().file_identity();
        let other_id = owner.file_stamp("unknown.unknown").unwrap().file_identity();
        let mut p = Preferences::default();
        p.sync_owned(Some(&owner), Some(&css), Some(css_id), Some("css"));
        assert_eq!(p.values.tab_size, 3);
        p.sync_owned(Some(&owner), Some(&css), Some(css_id), None);
        assert_eq!(p.active_language(), Some("css"));
        p.sync_owned(Some(&owner), Some(&other), Some(other_id), None);
        assert_eq!(p.active_language(), Some("plaintext"));
        assert_ne!(p.values.tab_size, 3);
    }
    #[test]
    fn relative_interval_and_off() {
        assert_eq!(
            line_label(LineNumbers::Relative, 5, 3).as_deref(),
            Some("2")
        );
        assert_eq!(line_label(LineNumbers::Interval, 5, 3), None);
        assert_eq!(line_label(LineNumbers::Off, 1, 1), None)
    }
    #[test]
    fn relative_current_line_aligns_to_glyph_lane_and_odd_height_is_offset() {
        let x = 300.;
        let h = 18.;
        let content = x + content_left(999, LineNumbers::Relative, h, 7.);
        assert_eq!(line_number_anchor(LineNumbers::Relative, 12, 12, x, content, h), (318., true));
        assert_eq!(line_number_anchor(LineNumbers::Relative, 13, 12, x, content, h), (353., false));
        assert_eq!(line_number_anchor(LineNumbers::On, 12, 12, x, content, h), (353., false));
        assert_eq!(line_number_y_offset(18.), 0.);
        assert_eq!(line_number_y_offset(19.), 1.);
    }

    #[test]
    fn selected_workspace_settings_reload_without_consuming_other_profiles() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join(".vscode");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            folder.join("settings.json"),
            r#"{"editor.minimap.enabled":false, "[rust]":{"editor.fontSize":17}}"#,
        )
        .unwrap();
        let owner = Arc::new(Workspace::open(d.path()).unwrap());
        let mut p = Preferences::default();
        let file = owner.root().join("x.rs");
        std::fs::write(&file, "fn main() {}").unwrap();
        let file_id = owner.file_stamp("x.rs").unwrap().file_identity();
        p.sync_owned(Some(&owner), Some(&file), Some(file_id), None);
        assert_eq!(p.values.font_size, 17.);
        assert!(!p.values.minimap_enabled);
        p.sync_owned(
            Some(&owner),
            Some(Path::new("/elsewhere/x.rs")),
            Some(file_id),
            None,
        );
        assert!(p.values.minimap_enabled);
    }
    #[test]
    fn owning_root_conflicts_are_not_resolved_from_active_root_and_cache_is_cheap() {
        let sandbox = tempfile::tempdir().unwrap();
        let a = sandbox.path().join("a");
        let b = sandbox.path().join("b");
        for (path, tab_size) in [(&a, 3), (&b, 7)] {
            std::fs::create_dir_all(path.join(".vscode")).unwrap();
            std::fs::write(
                path.join(".vscode/settings.json"),
                format!(r#"{{"[rust]":{{"editor.tabSize":{tab_size}}}}}"#),
            )
            .unwrap();
        }
        let a_root = Arc::new(Workspace::open(&a).unwrap());
        let b_root = Arc::new(Workspace::open(&b).unwrap());
        let af = a_root.root().join("x.rs");
        let bf = b_root.root().join("x.rs");
        let other = b_root.root().join("other.rs");
        for path in [&af, &bf, &other] {
            std::fs::write(path, "fn main() {}").unwrap();
        }
        let aid = a_root.file_stamp("x.rs").unwrap().file_identity();
        let bid = b_root.file_stamp("x.rs").unwrap().file_identity();
        let other_id = b_root.file_stamp("other.rs").unwrap().file_identity();
        let mut prefs = Preferences::default();
        prefs.sync_owned(Some(&a_root), Some(&af), Some(aid), None);
        assert_eq!(prefs.values.tab_size, 3);
        prefs.sync_owned(Some(&a_root), Some(&bf), Some(bid), None);
        assert_eq!(prefs.values.tab_size, Settings::default().tab_size);
        prefs.sync_owned(Some(&b_root), Some(&bf), Some(bid), None);
        assert_eq!(prefs.values.tab_size, 7);
        // The exact same open resource and owner never start another disk
        // read on ordinary repaint. Selecting another physical copy or
        // explicitly invalidating once can observe changed settings.
        std::fs::write(
            b.join(".vscode/settings.json"),
            r#"{"[rust]":{"editor.tabSize":5}}"#,
        )
        .unwrap();
        prefs.sync_owned(Some(&b_root), Some(&bf), Some(bid), None);
        assert_eq!(prefs.values.tab_size, 7);
        prefs.sync_owned(Some(&b_root), Some(&other), Some(other_id), None);
        assert_eq!(prefs.values.tab_size, 5);
        std::fs::write(
            b.join(".vscode/settings.json"),
            r#"{"[rust]":{"editor.tabSize":6}}"#,
        )
        .unwrap();
        prefs.invalidate();
        prefs.sync_owned(Some(&b_root), Some(&other), Some(other_id), None);
        assert_eq!(prefs.values.tab_size, 6);
        prefs.sync_owned(None, Some(&other), Some(other_id), None);
        assert_eq!(prefs.values.tab_size, Settings::default().tab_size);
    }

    #[test]
    #[cfg(unix)]
    fn settings_errors_visible_but_missing_is_default_and_links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let sandbox = tempfile::tempdir().unwrap();
        let local = sandbox.path().join("local");
        let external = sandbox.path().join("external");
        std::fs::create_dir_all(local.join(".vscode")).unwrap();
        std::fs::create_dir_all(&external).unwrap();
        std::fs::write(external.join("settings.json"), r#"{"editor.tabSize":7}"#).unwrap();
        let root = Arc::new(Workspace::open(&local).unwrap());
        let file = root.root().join("x.rs");
        std::fs::write(&file, "fn main() {}").unwrap();
        let file_id = root.file_stamp("x.rs").unwrap().file_identity();
        let path = local.join(".vscode/settings.json");
        let mut prefs = Preferences::default();
        prefs.sync_owned(Some(&root), Some(&file), Some(file_id), None);
        assert!(prefs.issues.is_empty());
        symlink(external.join("settings.json"), &path).unwrap();
        prefs.invalidate();
        prefs.sync_owned(Some(&root), Some(&file), Some(file_id), None);
        assert_eq!(prefs.values.tab_size, Settings::default().tab_size);
        assert!(!prefs.issues.is_empty());
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, "{ invalid json").unwrap();
        prefs.invalidate();
        prefs.sync_owned(Some(&root), Some(&file), Some(file_id), None);
        assert_eq!(prefs.values.tab_size, Settings::default().tab_size);
        assert!(!prefs.issues.is_empty());
    }

    #[test]
    fn theme_choice_generation_tracks_only_explicit_user_theme_edits_or_reset() {
        let mut prefs=Preferences::default();
        let generation=prefs.user_theme_generation();
        let mut next=(**prefs.user_snapshot()).clone();
        next.set("editor.fontSize",fe_settings::SettingValue::Float(18.)).unwrap();
        prefs.set_user(next);
        assert_eq!(prefs.user_theme_generation(),generation);
        prefs.set_session_theme("Light 2026");
        let chosen=prefs.user_theme_generation();
        assert_ne!(chosen,generation);
        prefs.set_session_theme("Light 2026");
        assert_eq!(prefs.user_theme_generation(),chosen);
        let mut reset=(**prefs.user_snapshot()).clone();
        assert!(reset.reset("workbench.colorTheme"));
        prefs.set_user(reset);
        assert_ne!(prefs.user_theme_generation(),chosen);
        let current=prefs.user_theme_generation();
        prefs.invalidate_theme_choice(); // explicit "Use configured builtin"
        assert_ne!(prefs.user_theme_generation(),current);
    }

    #[test]
    fn explicit_theme_picker_selection_updates_session_layer_but_not_workspace_precedence() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join(".vscode")).unwrap();
        std::fs::write(d.path().join(CONFIG), r#"{"workbench.colorTheme":"Dark Modern"}"#).unwrap();
        let workspace = Arc::new(Workspace::open(d.path()).unwrap());
        let mut prefs = Preferences::default();
        prefs.set_session_theme("Light 2026");
        prefs.sync_owned(Some(&workspace), None, None, None);
        assert_eq!(prefs.values.color_theme, "Dark Modern");
        assert_eq!(prefs.origin("workbench.colorTheme"), Layer::Workspace);
        assert_eq!(prefs.user_snapshot().values().color_theme, "Light 2026");
        prefs.sync_owned(None, None, None, None);
        assert_eq!(prefs.values.color_theme, "Light 2026");
        assert_eq!(prefs.origin("workbench.colorTheme"), Layer::User);
        let generation = prefs.invalidation_generation();
        prefs.set_session_theme("Light 2026");
        assert_eq!(prefs.invalidation_generation(), generation);
        prefs.set_session_theme("unregistered");
        assert_eq!(prefs.invalidation_generation(), generation);
    }

    #[test]
    fn user_override_invalidation_reaches_parked_and_unowned_editors_with_workspace_precedence() {
        let sandbox = tempfile::tempdir().unwrap();
        let a = sandbox.path().canonicalize().unwrap().join("root");
        std::fs::create_dir_all(a.join(".vscode")).unwrap();
        std::fs::write(a.join(CONFIG), r#"{"[rust]":{"editor.tabSize":7}}"#).unwrap();
        std::fs::write(a.join("doc.rs"), "fn main() {}").unwrap();
        let owner = Arc::new(Workspace::open(&a).unwrap());
        let path = owner.root().join("doc.rs");
        let identity = owner.file_stamp("doc.rs").unwrap().file_identity();
        let mut prefs = Preferences::default();
        let mut parked = VisiblePreferences::default();
        let c = eframe::egui::Context::default();
        let now = Instant::now();
        let call = |parked: &mut VisiblePreferences, prefs: &Preferences| {
            parked.settings(&c, 5, 9, Some(&owner), Some(&path), Some(identity), Some("rust"), prefs.invalidation_generation(), prefs.user_snapshot(), now)
        };
        // Launch a work item with the old user layer, then replace it while
        // its result may be in flight. Workspace precedence stays intact.
        assert_eq!(call(&mut parked, &prefs).font_size, Settings::default().font_size);
        let mut next = (**prefs.user_snapshot()).clone();
        next.set("editor.fontSize", fe_settings::SettingValue::Float(21.)).unwrap();
        next.set("editor.tabSize", fe_settings::SettingValue::Integer(2)).unwrap();
        prefs.set_user(next);
        prefs.sync_owned(Some(&owner), Some(&path), Some(identity), Some("rust"));
        assert_eq!(prefs.values.tab_size, 7);
        assert_eq!(prefs.origin("editor.tabSize"), Layer::WorkspaceLanguage);
        assert_eq!(prefs.values.font_size, 21.);
        assert_eq!(prefs.origin("editor.fontSize"), Layer::User);

        // The old worker result cannot win after the generation changes.
        assert_eq!(call(&mut parked, &prefs).font_size, 21.);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let value = call(&mut parked, &prefs);
            assert_eq!(value.font_size, 21.);
            if parked.copies.get(&5).is_some_and(|entry| entry.pending.is_none() && entry.checked.is_some()) {
                assert_eq!(value, prefs.values);
                break;
            }
            assert!(Instant::now() < deadline, "settings worker did not settle");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Untitled and unowned copies do not read another root, but they
        // receive the same user defaults immediately.
        let unowned = parked.settings(&c, 8, 10, None, None, None, None, prefs.invalidation_generation(), prefs.user_snapshot(), now);
        assert_eq!(unowned.tab_size, 2);
        assert_eq!(unowned.font_size, 21.);
        let generation = prefs.invalidation_generation();
        prefs.set_user((**prefs.user_snapshot()).clone());
        assert_eq!(prefs.invalidation_generation(), generation);
        prefs.set_user(SessionOverrides::default());
        assert_ne!(prefs.invalidation_generation(), generation);
        assert_eq!(call(&mut parked, &prefs).font_size, Settings::default().font_size);
        prefs.sync_owned(None, None, None, None);
        assert_eq!(prefs.values, Settings::default());
    }

    #[test]
    fn parked_preferences_nonblocking_recheck_rebind_and_exact_file_identity() {
        let sandbox = tempfile::tempdir().unwrap();
        let a = sandbox.path().join("root");
        std::fs::create_dir_all(a.join(".vscode")).unwrap();
        std::fs::write(
            a.join(CONFIG),
            r#"{"[rust]":{"editor.tabSize":3,"editor.lineNumbers":"off"}}"#,
        )
        .unwrap();
        std::fs::write(a.join("doc.rs"), "\tα").unwrap();
        let owner = Arc::new(Workspace::open(&a).unwrap());
        let file = owner.root().join("doc.rs");
        let identity = owner.file_stamp("doc.rs").unwrap().file_identity();
        let c = eframe::egui::Context::default();
        let mut cache = VisiblePreferences::default();
        let now = Instant::now();
        let call =
            |cache: &mut VisiblePreferences, owner: &Arc<Workspace>, identity, generation, now| {
                cache.settings(
                    &c,
                    7,
                    11,
                    Some(owner),
                    Some(&file),
                    Some(identity),
                    Some("rust"),
                    generation,
                    &Arc::default(),
                    now,
                )
            };
        // No disk IO in the caller: the cold first result is always defaults.
        assert_eq!(
            call(&mut cache, &owner, identity, 0, now).tab_size,
            Settings::default().tab_size
        );
        let settle =
            |cache: &mut VisiblePreferences, owner: &Arc<Workspace>, identity, generation, now| {
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    let settings = call(cache, owner, identity, generation, now);
                    if cache
                        .copies
                        .get(&7)
                        .is_some_and(|e| e.checked.is_some() && e.pending.is_none())
                    {
                        break settings;
                    }
                    assert!(Instant::now() < deadline, "settings worker did not settle");
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
        let values = settle(&mut cache, &owner, identity, 0, now);
        assert_eq!(values.tab_size, 3);
        assert_eq!(values.line_numbers, LineNumbers::Off);
        let initial = cache.copies[&7].probe.unwrap();
        std::fs::write(a.join(CONFIG), r#"{"[rust]":{"editor.tabSize":5}}"#).unwrap();
        // Idle UI frames reuse cache, not scan config path.
        assert_eq!(
            call(
                &mut cache,
                &owner,
                identity,
                0,
                now + Duration::from_millis(10)
            )
            .tab_size,
            3
        );
        assert_eq!(cache.copies[&7].probe, Some(initial));
        let due = now + CHECK_INTERVAL + Duration::from_millis(10);
        let changed = settle(&mut cache, &owner, identity, 0, due);
        assert_eq!(changed.tab_size, 5);
        let changed_probe = cache.copies[&7].probe.unwrap();
        let again = due + CHECK_INTERVAL + Duration::from_millis(10);
        assert_eq!(settle(&mut cache, &owner, identity, 0, again).tab_size, 5);
        assert_eq!(cache.copies[&7].probe, Some(changed_probe));
        // Explicit refresh clears immediately, then resolves with a new stamp.
        std::fs::write(a.join(CONFIG), r#"{"[rust]":{"editor.tabSize":6}}"#).unwrap();
        assert_eq!(
            call(&mut cache, &owner, identity, 1, again).tab_size,
            Settings::default().tab_size
        );
        assert_eq!(settle(&mut cache, &owner, identity, 1, again).tab_size, 6);
        // Rename the entire approved root and construct a different directory
        // at the same display path. Neither old approval nor a newly approved
        // root permits an old working-copy identity to consume replacement config.
        std::fs::rename(&a, sandbox.path().join("held")).unwrap();
        std::fs::create_dir_all(a.join(".vscode")).unwrap();
        std::fs::write(a.join(CONFIG), r#"{"[rust]":{"editor.tabSize":99}}"#).unwrap();
        std::fs::write(a.join("doc.rs"), "\tβ").unwrap();
        assert_eq!(
            settle(&mut cache, &owner, identity, 2, again).tab_size,
            Settings::default().tab_size
        );
        assert!(!cache.copies[&7].issues.is_empty());
        let replacement = Arc::new(Workspace::open(&a).unwrap());
        let replacement_file = replacement.file_stamp("doc.rs").unwrap().file_identity();
        assert_ne!(identity, replacement_file);
        assert_eq!(
            settle(&mut cache, &replacement, identity, 2, again).tab_size,
            Settings::default().tab_size
        );
        assert!(!cache.copies[&7].issues.is_empty());
        assert_eq!(
            settle(&mut cache, &replacement, replacement_file, 2, again).tab_size,
            99
        );
        #[cfg(unix)]
        {
            // A newly linked config path is never followed, even after
            // explicit settings refresh and a valid open-file identity.
            let external = sandbox.path().join("external.json");
            std::fs::write(&external, r#"{"[rust]":{"editor.tabSize":88}}"#).unwrap();
            std::fs::remove_file(a.join(CONFIG)).unwrap();
            std::os::unix::fs::symlink(external, a.join(CONFIG)).unwrap();
            assert_eq!(
                settle(&mut cache, &replacement, replacement_file, 3, again).tab_size,
                Settings::default().tab_size
            );
            assert!(!cache.copies[&7].issues.is_empty());
        }
        // No root fallback for a file outside its approved owner.
        let wrong = sandbox.path().join("unowned.rs");
        assert!(!file_owner_matches(&replacement, &wrong));
        assert_eq!(
            cache
                .settings(
                    &c,
                    8,
                    12,
                    Some(&replacement),
                    Some(&wrong),
                    Some(replacement_file),
                    None,
                    2,
                    &Arc::default(),
                    again
                )
                .tab_size,
            Settings::default().tab_size
        );
        assert!(!cache.copies.contains_key(&8));
        cache.retain_visible(&BTreeSet::new());
        assert!(cache.copies.is_empty());
    }
}
