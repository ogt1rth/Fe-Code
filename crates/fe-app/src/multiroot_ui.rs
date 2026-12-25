//! Explicit .code-workspace selection and real grouped lazy Explorer.
//! No configured root is opened until individually approved. All folder/file
//! IO for this Explorer is done on a single background worker at a time.
//! Main owns the shared tabs, approved-root text search and active-folder tools.
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver, TryRecvError},
        Arc,
    },
    time::Duration,
};

use super::egui;
use fe_multiroot::{
    CandidateId, Resource, ResourceKind, RootId, Workspace as ApprovedWorkspace, WorkspaceDraft,
};
use fe_workspace::{Entry, Workspace};

const MAX_CACHED_DIRECTORIES: usize = 128;
const MAX_CACHED_ENTRIES: usize = 32_768;
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone)]
pub struct ActiveRoot {
    pub workspace: Arc<Workspace>,
    pub name: String,
    pub root_count: usize,
    pub id: RootId,
}
pub enum Event {
    ActiveRoot(ActiveRoot),
    OpenFile {
        root: ActiveRoot,
        path: PathBuf,
        text: String,
        identity: (u64, u64),
    },
}

#[derive(Debug)]
struct Model {
    approved: ApprovedWorkspace,
    roots: Vec<ActiveRoot>,
    search: Arc<fe_workspace::SearchRoots>,
}
impl Model {
    fn activate(draft: &WorkspaceDraft, ids: &[CandidateId]) -> Result<Self, String> {
        let approved = draft.activate(ids).map_err(|e| e.to_string())?;
        if approved.roots().is_empty() {
            return Err("Choose at least one workspace folder.".into());
        }
        let count = approved.roots().len();
        let mut roots = Vec::with_capacity(count);
        for root in approved.roots() {
            let resource = approved
                .resource(root.id(), Path::new(""))
                .map_err(|e| e.to_string())?;
            approved
                .check_existing(&resource)
                .map_err(|e| e.to_string())?;
            // Attach the existing native root-confined IO adapter only for
            // approved roots. No directory listing or file contents here.
            let workspace = Workspace::open(root.canonical_path()).map_err(|e| e.to_string())?;
            let expected = root.identity();
            if workspace.root_identity().map_err(|e| e.to_string())?
                != (expected.device, expected.inode)
            {
                return Err(
                    "Approved folder identity changed during activation; no workspace opened."
                        .into(),
                );
            }
            if workspace.root() != root.canonical_path() {
                return Err("Approved folder canonical path changed; select it again.".into());
            }
            approved
                .check_existing(&resource)
                .map_err(|e| e.to_string())?;
            roots.push(ActiveRoot {
                workspace: Arc::new(workspace),
                name: root.name().to_owned(),
                root_count: count,
                id: root.id(),
            });
        }
        let search = fe_workspace::SearchRoots::new(roots.iter().map(|r| r.workspace.clone()).collect())
            .map_err(|e| e.to_string())?;
        Ok(Self { approved, roots, search: Arc::new(search) })
    }
    fn root(&self, id: RootId) -> Result<&ActiveRoot, String> {
        self.roots
            .iter()
            .find(|r| r.id == id)
            .ok_or_else(|| "Folder is no longer approved.".into())
    }
    fn checked_root(&self, id: RootId) -> Result<ActiveRoot, String> {
        let resource = self
            .approved
            .resource(id, Path::new(""))
            .map_err(|e| e.to_string())?;
        self.approved
            .check_existing(&resource)
            .map_err(|e| e.to_string())?;
        self.root(id).cloned()
    }
    fn workspace_for_path(&self, path: &Path) -> Result<Option<Arc<Workspace>>, String> {
        let Some(resource) = self
            .approved
            .locate_absolute(path)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        Ok(Some(self.checked_root(resource.root_id())?.workspace))
    }
    fn clicked_resource(&self, key: &Key) -> Result<(PathBuf, Resource), String> {
        // Preserve the group-relative display but route actual IO through
        // the closest approved directory identity (including nested roots).
        self.approved
            .resource(key.root, &key.path)
            .map_err(|e| e.to_string())?;
        let origin = self.checked_root(key.root)?;
        let path = if key.path.as_os_str().is_empty() {
            origin.workspace.root().to_owned()
        } else {
            origin.workspace.root().join(&key.path)
        };
        let resource = self
            .approved
            .locate_absolute(&path)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Resource is outside approved folders.".to_owned())?;
        Ok((path, resource))
    }
    fn list(&self, key: &Key) -> Result<DirectoryListing, String> {
        if key.path.components().count() >= MAX_DEPTH {
            return Err("Explorer nesting limit reached.".into());
        }
        let (_, resource) = self.clicked_resource(key)?;
        if self
            .approved
            .check_existing(&resource)
            .map_err(|e| e.to_string())?
            != ResourceKind::Directory
        {
            return Err("Select an existing directory.".into());
        }
        let native = self
            .root(resource.root_id())?
            .workspace
            .list_dir(resource.relative())
            .map_err(|e| e.to_string())?;
        self.approved
            .check_existing(&resource)
            .map_err(|e| e.to_string())?;
        self.checked_root(key.root)?;
        // Native IO returns owner-root-relative children. Retain the
        // explicitly expanded group's relative names for its display.
        let before = native.len();
        let entries: Vec<_> = native
            .into_iter()
            .filter_map(|entry| {
                if entry.path.parent() != Some(resource.relative()) {
                    return None;
                }
                let path = key.path.join(entry.path.file_name()?);
                self.approved.resource(key.root, &path).ok()?;
                Some(Entry {
                    path,
                    is_dir: entry.is_dir,
                })
            })
            .collect();
        let skipped = before - entries.len();
        Ok(DirectoryListing { entries, skipped })
    }
    fn open_file(&self, key: &Key) -> Result<Opened, String> {
        let (path, resource) = self.clicked_resource(key)?;
        if self
            .approved
            .check_existing(&resource)
            .map_err(|e| e.to_string())?
            != ResourceKind::File
        {
            return Err("Select an existing regular file.".into());
        }
        let root = self.checked_root(resource.root_id())?;
        let observed = root
            .workspace
            .read_document(resource.relative())
            .map_err(|e| e.to_string())?;
        self.approved
            .check_existing(&resource)
            .map_err(|e| e.to_string())?;
        self.checked_root(key.root)?;
        Ok(Opened {
            root,
            path,
            text: observed.text,
            identity: observed.stamp.file_identity(),
        })
    }
}
struct DirectoryListing {
    entries: Vec<Entry>,
    skipped: usize,
}
struct Opened {
    root: ActiveRoot,
    path: PathBuf,
    text: String,
    identity: (u64, u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    root: RootId,
    path: PathBuf,
}
impl Key {
    fn root(id: RootId) -> Self {
        Self {
            root: id,
            path: PathBuf::new(),
        }
    }
}
#[derive(Debug, Clone)]
enum Row {
    Group(RootId),
    Entry {
        key: Key,
        is_dir: bool,
        depth: usize,
    },
}
struct Preview {
    draft: Arc<WorkspaceDraft>,
    selected: HashSet<CandidateId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Preview,
    Activate,
    List,
    Select,
    Open,
}
enum Reply {
    Preview(Result<WorkspaceDraft, String>),
    Activate(Result<Model, String>),
    List(Key, Result<DirectoryListing, String>),
    Select(Result<ActiveRoot, String>),
    Open(Result<Opened, String>),
}
enum Command {
    Toggle(Key),
    Select(RootId),
    Open(Key),
}

#[derive(Default)]
pub struct MultiRootUi {
    model: Option<Arc<Model>>,
    active: Option<RootId>,
    preview: Option<Preview>,
    pending: Option<(Job, Receiver<Reply>)>,
    msg: String,
    cache: HashMap<Key, Vec<Entry>>,
    dirty_dirs: std::collections::VecDeque<Key>,
    requested_folder_search: Option<(RootId, PathBuf)>,
    requested_file_action: Option<(RootId, super::file_actions::Operation, PathBuf)>,
    rows: Vec<Row>,
    rows_dirty: bool,
}
impl MultiRootUi {
    /// Synthetic test-only explicit candidate approval. Exercises the same
    /// parser, identity checks, opening and installation as the UI worker.
    #[cfg(test)]
    pub(crate) fn approve_fixture(
        &mut self,
        path: &Path,
        indices: &[usize],
    ) -> Result<ActiveRoot, String> {
        let draft = WorkspaceDraft::load(path).map_err(|e| e.to_string())?;
        let ids = indices
            .iter()
            .map(|&index| {
                draft
                    .candidates()
                    .get(index)
                    .map(|c| c.id())
                    .ok_or_else(|| "Synthetic folder index missing".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let model = Model::activate(&draft, &ids)?;
        match self.apply_reply(Reply::Activate(Ok(model))) {
            Some(Event::ActiveRoot(root)) => Ok(root),
            _ => Err("Synthetic workspace installation failed".into()),
        }
    }
    pub fn search_roots(&self) -> Option<&Arc<fe_workspace::SearchRoots>> {
        Some(&self.model.as_ref()?.search)
    }
    pub fn search_root_label(&self, index: usize) -> Option<&str> {
        Some(&self.model.as_ref()?.roots.get(index)?.name)
    }
    pub fn approval_generation(&self) -> Option<RootId> {
        Some(self.model.as_ref()?.approved.roots().first()?.id())
    }
    pub fn is_active(&self) -> bool {
        self.model.is_some()
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn active_root(&self) -> Option<ActiveRoot> {
        self.model.as_ref()?.root(self.active?).ok().cloned()
    }
    /// Other workbench panels should label their currently scoped operation.
    /// Existing terminal processes remain bound to their original directory.
    pub fn workspace_name(&self) -> Option<&str> {
        self.model.as_ref()?.approved.configuration().file_stem()?.to_str()
    }
    pub fn scope_label(&self) -> Option<String> {
        let root = self.active_root()?;
        Some(format!(
            "Active folder: {} · {}",
            root.name,
            root.workspace.root().display()
        ))
    }
    pub fn mutation_folders(
        &self,
    ) -> Option<(
        super::multiroot_mutation::ApprovedFolder,
        Vec<super::multiroot_mutation::ApprovedFolder>,
    )> {
        let model = self.model.as_ref()?;
        let id = self.active?;
        let all: Vec<_> = model
            .approved
            .roots()
            .iter()
            .map(|r| {
                let i = r.identity();
                super::multiroot_mutation::ApprovedFolder {
                    id: Some(r.id()),
                    path: r.canonical_path().to_owned(),
                    identity: (i.device, i.inode),
                }
            })
            .collect();
        Some((all.iter().find(|r| r.id == Some(id))?.clone(), all))
    }
    /// A read-only Search action may target an inactive approved folder; it
    /// must never switch the active mutation/task/terminal root.
    pub fn take_folder_search(&mut self)->Option<(Arc<Workspace>,PathBuf)>{
        let (id,relative)=self.requested_folder_search.take()?;
        let model=self.model.as_ref()?;
        let root=model.root(id).ok()?;
        let checked=model.approved.locate_absolute(&root.workspace.root().join(&relative)).ok()??;
        (checked.root_id()==id).then(||(root.workspace.clone(),relative))
    }
    pub fn take_file_action(&mut self) -> Option<(super::file_actions::Operation, PathBuf)> {
        let (id, op, path) = self.requested_file_action.take()?;
        (Some(id) == self.active).then_some((op, path))
    }
    pub fn scope_binding(&self) -> Option<super::scm_panel::ScopeBinding> {
        let model = self.model.as_ref()?;
        let id = self.active?;
        let root = model.approved.root(id)?.identity();
        Some(super::scm_panel::ScopeBinding {
            root_id: Some(id),
            identity: fe_scm_write::RootIdentity {
                device: root.device,
                inode: root.inode,
            },
        })
    }
    /// Construct a no-IO routing token for an open file. The worker verifies
    /// its originally approved root before and after touching file metadata.
    fn disk_permit(&self, path: &Path) -> Option<super::multiroot_disk::RootPermit> {
        let model = self.model.as_ref()?.clone();
        let id = model.approved.locate_absolute(path).ok()??.root_id();
        let root = model.root(id).ok()?;
        let identity = model.approved.root(id)?.identity();
        let ws = root.workspace.clone();
        Some(super::multiroot_disk::RootPermit::new(
            id,
            ws,
            (identity.device, identity.inode),
            Arc::new(move || model.checked_root(id).is_ok()),
        ))
    }
    pub fn disk_target(&self, tab: &super::model::Tab) -> Option<super::multiroot_disk::Target> {
        let path = tab.path.as_deref()?;
        super::multiroot_disk::Target::new(
            tab.id,
            path.to_owned(),
            tab.saved.clone()?,
            tab.file_identity,
            self.disk_permit(path)?,
        )
    }
    pub fn refresh_changed_parent(&mut self, root: RootId, relative: &Path) {
        let Some(model) = &self.model else { return };
        let Ok(r) = model.root(root) else { return };
        let absolute = r.workspace.root().join(relative);
        for k in self.cache.keys() {
            let Ok(folder) = model.root(k.root) else {
                continue;
            };
            if folder.workspace.root().join(&k.path) == absolute
                && !self.dirty_dirs.contains(k)
                && self.dirty_dirs.len() < MAX_CACHED_DIRECTORIES
            {
                self.dirty_dirs.push_back(k.clone());
            }
        }
    }
    /// Pointer-stable owner for cached UI preferences, no root or file IO.
    pub fn lexical_owner(&self, path: &Path) -> Option<Arc<Workspace>> {
        let model = self.model.as_ref()?;
        let owner = model.approved.locate_absolute(path).ok()??;
        Some(model.root(owner.root_id()).ok()?.workspace.clone())
    }
    pub fn workspace_for_path(&self, path: &Path) -> Result<Option<Arc<Workspace>>, String> {
        match &self.model {
            Some(model) => model.workspace_for_path(path),
            None => Ok(None),
        }
    }
    pub fn message(&self) -> &str {
        &self.msg
    }
    fn launch(
        &mut self,
        job: Job,
        message: &str,
        work: impl FnOnce() -> Reply + Send + 'static,
    ) -> bool {
        if self.pending.is_some() {
            self.msg = "Wait for the current workspace operation.".into();
            return false;
        }
        let (tx, rx) = channel();
        match std::thread::Builder::new()
            .name("fe-multiroot".into())
            .spawn(move || {
                let _ = tx.send(work());
            }) {
            Ok(_) => {
                self.pending = Some((job, rx));
                self.msg = message.into();
                true
            }
            Err(e) => {
                self.msg = format!("Could not start workspace operation: {e}");
                false
            }
        }
    }

    /// Called solely in response to the user's explicit Open Workspace action.
    /// Native file dialog is never opened by startup or tests.
    pub fn pick_workspace(&mut self) {
        if self.pending.is_some() {
            self.msg = "Wait for the current workspace operation.".into();
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open Workspace")
            .add_filter("Code Workspace", &["code-workspace"])
            .pick_file()
        {
            self.preview_path(path);
        }
    }
    pub fn preview_path(&mut self, path: PathBuf) {
        if self.pending.is_some() {
            self.msg = "Wait for the current workspace operation.".into();
            return;
        }
        self.preview = None;
        self.launch(
            Job::Preview,
            "Reading selected workspace file…",
            move || Reply::Preview(WorkspaceDraft::load(&path).map_err(|e| e.to_string())),
        );
    }
    fn cancel_preview(&mut self) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(job, _)| matches!(job, Job::Preview | Job::Activate))
        {
            // The worker only parses/opens approved directory descriptors.
            // Dropping the receiver guarantees no stale activation is applied.
            self.pending = None;
        }
        self.preview = None;
        self.msg = "Workspace selection cancelled.".into();
    }
    fn activate_selected(&mut self) {
        let Some(preview) = &self.preview else {
            return;
        };
        if preview.selected.is_empty() {
            self.msg = "Select the folders you want to open.".into();
            return;
        }
        let draft = preview.draft.clone();
        let ids: Vec<_> = preview.selected.iter().copied().collect();
        self.launch(
            Job::Activate,
            "Opening only approved folders…",
            move || Reply::Activate(Model::activate(&draft, &ids)),
        );
    }
    fn toggle(&mut self, key: Key) {
        if self.pending.is_some() || self.preview.is_some() {
            return;
        }
        if self.cache.contains_key(&key) {
            self.cache.retain(|candidate, _| {
                candidate.root != key.root || !candidate.path.starts_with(&key.path)
            });
            self.rows_dirty = true;
            return;
        }
        if self.cache.len() >= MAX_CACHED_DIRECTORIES {
            self.msg=format!("Explorer limit: collapse a folder before opening more than {MAX_CACHED_DIRECTORIES} directories.");
            return;
        }
        let Some(model) = self.model.clone() else {
            return;
        };
        self.launch(Job::List, "Reading directory…", move || {
            let result = model.list(&key);
            Reply::List(key, result)
        });
    }
    fn select_root(&mut self, id: RootId) {
        if self.pending.is_some() || self.preview.is_some() || self.active == Some(id) {
            return;
        }
        let Some(model) = self.model.clone() else {
            return;
        };
        self.launch(Job::Select, "Checking approved folder…", move || {
            Reply::Select(model.checked_root(id))
        });
    }
    fn open(&mut self, key: Key) {
        if self.pending.is_some() || self.preview.is_some() {
            return;
        }
        // Only a file currently visible in its loaded parent may be opened
        // through this Explorer action; arbitrary paths are not inferred.
        let Some(parent) = key.path.parent() else {
            return;
        };
        let parent = Key {
            root: key.root,
            path: parent.to_owned(),
        };
        if !self
            .cache
            .get(&parent)
            .is_some_and(|entries| entries.iter().any(|e| e.path == key.path && !e.is_dir))
        {
            self.msg = "Refresh the folder and select an existing file.".into();
            return;
        }
        let Some(model) = self.model.clone() else {
            return;
        };
        self.launch(Job::Open, "Opening selected file…", move || {
            Reply::Open(model.open_file(&key))
        });
    }
    /// Invalidate directory lists without walking any root. The next explicit
    /// expand pulls a fresh native listing.
    pub fn collapse_folders(&mut self) {
        if self.pending.is_some() || self.preview.is_some() {
            self.msg = "Wait for the current workspace operation before collapsing folders.".into();
            return;
        }
        self.cache.clear();
        self.dirty_dirs.clear();
        self.rows_dirty = true;
        self.msg = "Workspace folders collapsed.".into();
    }
    pub fn refresh(&mut self) {
        if self.pending.is_some() {
            self.msg = "Wait for the current workspace operation before refreshing.".into();
            return;
        }
        self.cache.clear();
        self.dirty_dirs.clear();
        self.rows_dirty = true;
        self.msg = "Folder lists cleared; expand a folder to refresh.".into();
    }
    /// Poll every native frame, even if Explorer is hidden. Main applies an
    /// ActiveRoot or OpenFile result to its one shared editor/tab model.
    pub fn poll(&mut self, c: &egui::Context) -> Option<Event> {
        if self.pending.is_none() && self.preview.is_none() {
            if let Some(key) = self
                .dirty_dirs
                .pop_front()
                .filter(|k| self.cache.contains_key(k))
            {
                if let Some(model) = self.model.clone() {
                    self.launch(Job::List, "Refreshing expanded folder…", move || {
                        let list = model.list(&key);
                        Reply::List(key, list)
                    });
                }
            }
        }
        let result = self.pending.as_ref().map(|(_, rx)| rx.try_recv());
        match result {
            None => None,
            Some(Err(TryRecvError::Empty)) => {
                c.request_repaint_after(Duration::from_millis(50));
                None
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.pending = None;
                self.msg = "Workspace operation interrupted; retry.".into();
                None
            }
            Some(Ok(reply)) => {
                self.pending = None;
                self.apply_reply(reply)
            }
        }
    }
    fn apply_reply(&mut self, reply: Reply) -> Option<Event> {
        match reply {
            Reply::Preview(Ok(draft)) => {
                // Initial approval is always empty, including when replacing
                // an existing project or selecting the same manifest again.
                self.preview = Some(Preview {
                    draft: Arc::new(draft),
                    selected: HashSet::new(),
                });
                self.msg = "Choose which folders to open.".into();
                None
            }
            Reply::Activate(Ok(model)) => {
                let root = model.roots.first()?.clone();
                let duplicates = model.approved.diagnostics().len();
                self.model = Some(Arc::new(model));
                self.active = Some(root.id);
                self.preview = None;
                self.cache.clear();
                self.dirty_dirs.clear();
                self.rows_dirty = true;
                self.msg = format!(
                    "{} approved folders{}.",
                    root.root_count,
                    if duplicates == 0 {
                        String::new()
                    } else {
                        format!(" · {duplicates} duplicate aliases skipped")
                    }
                );
                Some(Event::ActiveRoot(root))
            }
            Reply::List(key, Ok(DirectoryListing { entries, skipped })) => {
                let cached = self
                    .cache
                    .iter()
                    .filter(|(k, _)| **k != key)
                    .map(|(_, v)| v.len())
                    .sum::<usize>();
                if cached.saturating_add(entries.len()) > MAX_CACHED_ENTRIES {
                    self.msg =
                        "Explorer cache limit reached. Collapse another folder and retry.".into();
                } else {
                    self.msg = format!(
                        "{} entries{}",
                        entries.len(),
                        if skipped == 0 {
                            String::new()
                        } else {
                            format!(" · {skipped} unsupported names skipped")
                        }
                    );
                    self.cache.insert(key, entries);
                    self.rows_dirty = true;
                }
                None
            }
            Reply::Select(Ok(root)) => {
                self.active = Some(root.id);
                self.msg = format!("Active folder: {}", root.name);
                Some(Event::ActiveRoot(root))
            }
            Reply::Open(Ok(opened)) => {
                self.active = Some(opened.root.id);
                self.msg = format!("Opened {}", opened.path.display());
                Some(Event::OpenFile {
                    root: opened.root,
                    path: opened.path,
                    text: opened.text,
                    identity: opened.identity,
                })
            }
            Reply::Preview(Err(e))
            | Reply::Activate(Err(e))
            | Reply::List(_, Err(e))
            | Reply::Select(Err(e))
            | Reply::Open(Err(e)) => {
                self.msg = e;
                None
            }
        }
    }
    pub fn preview_visible(&self) -> bool {
        self.preview.is_some()
    }
    pub fn show_dialog(&mut self, c: &egui::Context) {
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        let busy = self.pending.is_some();
        let mut opened = true;
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new("Choose Workspace Folders")
            .open(&mut opened)
            .collapsible(false)
            .resizable(true)
            .default_width(620.)
            .show(c,|ui|{
                ui.label(format!("Configuration: {:?}",preview.draft.configuration()));
                ui.label("Only checked folders will be opened. Tasks, launch configurations and extensions will not run.");
                egui::ScrollArea::vertical().max_height(360.).show(ui,|ui|{
                    for candidate in preview.draft.candidates(){
                        let mut selected=preview.selected.contains(&candidate.id());
                        let changed=ui.add_enabled(!busy,egui::Checkbox::new(&mut selected,candidate.name())).changed();
                        if changed {
                            if selected {preview.selected.insert(candidate.id());}
                            else {preview.selected.remove(&candidate.id());}
                        }
                        // Debug path uses explicit escapes for unusual names.
                        ui.small(format!("{:?}",candidate.proposed_path()));
                        ui.separator();
                    }
                    for diagnostic in preview.draft.diagnostics(){
                        ui.weak(format!("Folder {}: {}",diagnostic.source_index+1,diagnostic.message));
                    }
                });
                ui.small(&self.msg);
                ui.horizontal(|ui|{
                    submit=ui.add_enabled(!busy&&!preview.selected.is_empty(),
                        egui::Button::new(format!("Open {} selected folder(s)",preview.selected.len()))).clicked();
                    cancel=ui.button("Cancel").clicked();
                });
            });
        if cancel || !opened {
            self.cancel_preview();
        } else if submit {
            self.activate_selected();
        }
    }
    fn rebuild_rows(&mut self) {
        if !self.rows_dirty {
            return;
        }
        self.rows.clear();
        if let Some(model) = &self.model {
            for root in &model.roots {
                self.rows.push(Row::Group(root.id));
                Self::flatten(&self.cache, &Key::root(root.id), 0, &mut self.rows);
            }
        }
        self.rows_dirty = false;
    }
    fn flatten(cache: &HashMap<Key, Vec<Entry>>, parent: &Key, depth: usize, rows: &mut Vec<Row>) {
        if depth >= MAX_DEPTH {
            return;
        }
        if let Some(entries) = cache.get(parent) {
            for entry in entries {
                let key = Key {
                    root: parent.root,
                    path: entry.path.clone(),
                };
                rows.push(Row::Entry {
                    key: key.clone(),
                    is_dir: entry.is_dir,
                    depth,
                });
                if entry.is_dir {
                    Self::flatten(cache, &key, depth + 1, rows);
                }
            }
        }
    }
    pub fn show_explorer(&mut self, ui: &mut egui::Ui, active_document: Option<&Path>) {
        let Some(model) = self.model.clone() else {
            ui.weak(&self.msg);
            return;
        };
        let p=super::chrome::paint_palette(ui.ctx());
        // Folder labels below identify the active folder; keep operation results
        // available without duplicating the Explorer header's refresh action.
        if !self.msg.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&self.msg).size(11.).color(p.dim)).truncate())
                .on_hover_text(&self.msg);
        }
        ui.spacing_mut().item_spacing.y=0.;
        self.rebuild_rows();
        let enabled = self.pending.is_none() && self.preview.is_none();
        let count = self.rows.len();
        let mut request = None;
        let mut mutation_request = None;
        let mut folder_request = None;
        egui::ScrollArea::vertical()
            .id_salt("multi-root-explorer")
            .max_height(ui.available_height().max(1.))
            .show_rows(ui, 22., count, |ui, range| {
                for i in range {
                    match &self.rows[i] {
                        Row::Group(id) => {
                            let Ok(root) = model.root(*id) else {
                                continue;
                            };
                            let key = Key::root(*id);
                            let (row,_) = ui.allocate_exact_size(egui::vec2(ui.available_width(),22.),egui::Sense::hover());
                            let twist=egui::Rect::from_min_max(row.min,egui::pos2(row.left()+24.,row.bottom()));
                            let name=egui::Rect::from_min_max(egui::pos2(twist.right(),row.top()),row.max);
                            let sense=if enabled {egui::Sense::click()} else {egui::Sense::hover()};
                            let a=ui.interact(twist,ui.id().with(("multi-twist",i)),sense).on_hover_text("Expand or collapse workspace folder");
                            let b=ui.interact(name,ui.id().with(("multi-root",i)),sense)
                                .on_hover_text(format!("{}\nSelect as the active folder for file operations and Quick Open.",root.workspace.root().display()));
                            if enabled {
                                b.context_menu(|ui|{
                                    if ui.button("Find in Folder...").clicked(){folder_request=Some((*id,PathBuf::new()));ui.close_menu();}
                                });
                            }
                            let selected=self.active==Some(*id);
                            a.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,enabled,"Expand or collapse workspace folder"));
                            b.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,enabled,selected,&root.name));
                            super::chrome::explorer_view::paint_entry(ui,row,&root.name,0,Some(self.cache.contains_key(&key)),
                                if selected {super::chrome::TreeSelection::Active} else {super::chrome::TreeSelection::None},
                                a.hovered()||b.hovered(),p);
                            if a.clicked() {request=Some(Command::Toggle(key));}
                            if b.clicked() {request=Some(Command::Select(*id));}
                        }
                        Row::Entry { key, is_dir, depth } => {
                            let Ok(root) = model.root(key.root) else {
                                continue;
                            };
                            let name = key.path.file_name().unwrap_or_default().to_string_lossy();
                            let path = root.workspace.root().join(&key.path);
                            let selected = active_document == Some(path.as_path());
                            let (bounds,row)=ui.allocate_exact_size(egui::vec2(ui.available_width(),22.),
                                if enabled {egui::Sense::click()} else {egui::Sense::hover()});
                            super::chrome::explorer_view::paint_entry(ui,bounds,&name,*depth + 1,
                                is_dir.then(||self.cache.contains_key(key)),
                                if selected {super::chrome::TreeSelection::Active} else {super::chrome::TreeSelection::None},row.hovered(),p);
                            row.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,enabled,selected,name.as_ref()));
                            let row=row.on_hover_text(path.display().to_string());
                                row.context_menu(|ui| {
                                    let owner =
                                        model.approved.locate_absolute(&path).ok().flatten();
                                    if enabled && *is_dir {
                                        if let Some(owner)=&owner {
                                            if ui.button("Find in Folder...").clicked(){
                                                folder_request=Some((owner.root_id(),owner.relative().to_owned()));
                                                ui.close_menu();
                                            }
                                        }
                                    }
                                    let target = owner.filter(|r| Some(r.root_id()) == self.active);
                                    if let Some(target) = target {
                                        let rel = target.relative();
                                        if *is_dir {
                                            for (op, label) in [
                                                (super::file_actions::Operation::File, "New File…"),
                                                (
                                                    super::file_actions::Operation::Folder,
                                                    "New Folder…",
                                                ),
                                            ] {
                                                if ui.button(label).clicked() {
                                                    mutation_request = Some((
                                                        target.root_id(),
                                                        op,
                                                        rel.to_owned(),
                                                    ));
                                                    ui.close_menu();
                                                }
                                            }
                                        }
                                        if !rel.as_os_str().is_empty()
                                            && ui.button("Rename or Move…").clicked()
                                        {
                                            mutation_request = Some((
                                                target.root_id(),
                                                super::file_actions::Operation::Rename,
                                                rel.to_owned(),
                                            ));
                                            ui.close_menu();
                                        }
                                    } else {
                                        ui.weak("Select this workspace folder first.");
                                    }
                                });
                                if row.clicked() {
                                    request = Some(if *is_dir {
                                        Command::Toggle(key.clone())
                                    } else {
                                        Command::Open(key.clone())
                                    });
                                }
                        }
                    }
                }
            });
        if let Some(selected)=folder_request {self.requested_folder_search=Some(selected);}
        if let Some(action) = mutation_request {
            self.requested_file_action = Some(action);
        }
        match request {
            Some(Command::Toggle(key)) => self.toggle(key),
            Some(Command::Select(id)) => self.select_root(id),
            Some(Command::Open(key)) => self.open(key),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};
    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            Self { _tmp: tmp, root }
        }
        fn dir(&self, p: &str) -> PathBuf {
            let path = self.root.join(p);
            fs::create_dir_all(&path).unwrap();
            path
        }
        fn file(&self, p: &str, text: &str) -> PathBuf {
            let path = self.root.join(p);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }
        fn draft(&self, name: &str, folders: &str) -> PathBuf {
            self.file(name, &format!("{{\"folders\":[{folders}]}}"))
        }
    }
    fn finish(ui: &mut MultiRootUi) -> Option<Event> {
        let c = egui::Context::default();
        let start = Instant::now();
        loop {
            let event = ui.poll(&c);
            if ui.pending.is_none() {
                return event;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "background worker timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn select(ui: &mut MultiRootUi, indices: &[usize]) {
        let preview = ui.preview.as_mut().unwrap();
        for index in indices {
            preview
                .selected
                .insert(preview.draft.candidates()[*index].id());
        }
    }
    fn activated(ui: &mut MultiRootUi) -> ActiveRoot {
        ui.activate_selected();
        match finish(ui) {
            Some(Event::ActiveRoot(root)) => root,
            _ => panic!("activation failed: {}", ui.message()),
        }
    }
    fn group_ids(ui: &MultiRootUi) -> Vec<RootId> {
        ui.model
            .as_ref()
            .unwrap()
            .roots
            .iter()
            .map(|r| r.id)
            .collect()
    }
    #[test]
    fn preview_has_no_implicit_selection_or_automatic_listing() {
        let f = Fixture::new();
        let one = f.dir("one");
        let manifest = f.draft(
            "test.code-workspace",
            r#"{"path":"one","name":"One"},{"path":"missing"}"#,
        );
        let mut ui = MultiRootUi::default();
        ui.preview_path(manifest);
        assert!(finish(&mut ui).is_none());
        assert!(ui.preview.as_ref().unwrap().selected.is_empty());
        assert!(!ui.is_active());
        ui.activate_selected();
        assert!(ui.pending.is_none());
        select(&mut ui, &[0]);
        let root = activated(&mut ui);
        assert_eq!(root.workspace.root(), one);
        assert_eq!(root.root_count, 1);
        assert!(ui.cache.is_empty());
        assert_eq!(ui.active_root().unwrap().id, root.id);
        assert!(ui
            .workspace_for_path(&f.root.join("missing"))
            .unwrap()
            .is_none());
        assert!(ui.preview.is_none());
    }

    #[test]
    fn grouped_explorer_reads_real_files_and_chooses_nested_owner() {
        let f = Fixture::new();
        let a = f.dir("a");
        let nested = f.dir("a/nested");
        let b = f.dir("b");
        let file = f.file("a/nested/actual.txt", "actual saved text");
        f.file("a/outer.txt", "outer");
        f.file("b/other.txt", "other");
        f.dir("a/node_modules");
        f.file("a/node_modules/ignored.txt", "ignored");
        let manifest=f.draft("test.code-workspace",r#"{"path":"a","name":"A"},{"path":"a/nested","name":"Nested"},{"path":"b","name":"B"}"#);
        let mut ui = MultiRootUi::default();
        ui.preview_path(manifest);
        finish(&mut ui);
        select(&mut ui, &[0, 1, 2]);
        let initial = activated(&mut ui);
        assert_eq!(initial.workspace.root(), a);
        let ids = group_ids(&ui);
        assert_eq!(ids.len(), 3);
        ui.rebuild_rows();
        assert_eq!(ui.rows.len(), 3); // just root headers until explicitly expanded
                                      // A root is separate from B, not a relabelled list.
        ui.toggle(Key::root(ids[0]));
        finish(&mut ui);
        assert!(ui.cache[&Key::root(ids[0])]
            .iter()
            .any(|e| e.path == Path::new("outer.txt")));
        assert!(!ui.cache[&Key::root(ids[0])]
            .iter()
            .any(|e| e.path == Path::new("other.txt") || e.path == Path::new("node_modules")));
        ui.toggle(Key::root(ids[2]));
        finish(&mut ui);
        assert!(ui.cache[&Key::root(ids[2])]
            .iter()
            .any(|e| e.path == Path::new("other.txt")));
        assert!(!ui.cache[&Key::root(ids[2])]
            .iter()
            .any(|e| e.path == Path::new("outer.txt")));
        ui.toggle(Key {
            root: ids[0],
            path: PathBuf::from("nested"),
        });
        finish(&mut ui);
        ui.open(Key {
            root: ids[0],
            path: PathBuf::from("nested/actual.txt"),
        });
        match finish(&mut ui) {
            Some(Event::OpenFile {
                root, path, text, ..
            }) => {
                assert_eq!(root.workspace.root(), nested);
                assert_eq!(path, file);
                assert_eq!(text, "actual saved text");
            }
            _ => panic!("selected real file was not opened: {}", ui.message()),
        }
        assert_eq!(ui.active_root().unwrap().id, ids[1]);
        assert_eq!(
            ui.workspace_for_path(&file).unwrap().unwrap().root(),
            nested
        );
        ui.select_root(ids[2]);
        match finish(&mut ui) {
            Some(Event::ActiveRoot(root)) => assert_eq!(root.workspace.root(), b),
            _ => panic!("switch must be a real root event, not file open"),
        }
        assert_eq!(ui.active_root().unwrap().id, ids[2]);
    }

    #[test]
    fn inactive_owner_drives_workbench_settings_and_explicit_reload_without_losing_dirty_text() {
        let f = Fixture::new();
        let a = f.dir("a");
        let b = f.dir("b");
        let first = f.file("a/main.rs", "orig");
        f.file("b/main.rs", "different");
        f.file(
            "a/.vscode/settings.json",
            r#"{"[rust]":{"editor.tabSize":3}}"#,
        );
        f.file(
            "b/.vscode/settings.json",
            r#"{"[rust]":{"editor.tabSize":7}}"#,
        );
        let c = egui::Context::default();
        let mut app = crate::App::new(&c, None);
        app.multi_root
            .preview_path(f.draft("test.code-workspace", r#"{"path":"a"},{"path":"b"}"#));
        finish(&mut app.multi_root);
        select(&mut app.multi_root, &[0, 1]);
        let initial = activated(&mut app.multi_root);
        app.apply_workspace_event(Event::ActiveRoot(initial));
        app.open(first.clone());
        let ids = group_ids(&app.multi_root);
        app.multi_root.select_root(ids[1]);
        let event = finish(&mut app.multi_root).unwrap();
        app.apply_workspace_event(event);
        assert_eq!(app.root.as_ref().unwrap().root(), b);
        assert_eq!(app.tabs[0].path.as_deref(), Some(first.as_path()));
        let _ = c.run(egui::RawInput::default(), |c| app.draw(c));
        assert_eq!(
            app.prefs.values.tab_size, 3,
            "selected tab in A must not inherit active search folder B's settings"
        );
        fs::write(&first, "new bytes on disk").unwrap();
        app.tabs[0].disk_state = Some(crate::disk_changes::DiskState::Changed);
        app.reload_external(0);
        assert_eq!(app.tabs[0].model.text, "new bytes on disk");
        egui::TextBuffer::insert_text(&mut app.tabs[0].model, "?", 0);
        fs::write(&first, "external").unwrap();
        app.tabs[0].disk_state = Some(crate::disk_changes::DiskState::Changed);
        app.reload_external(0);
        assert_eq!(app.tabs[0].model.text, "?new bytes on disk");
        fs::rename(&a, f.root.join("old-a")).unwrap();
        f.file("a/main.rs", "replacement");
        app.save_tab_to(0, &first);
        assert_eq!(fs::read_to_string(&first).unwrap(), "replacement");
        assert!(app.tabs[0].model.doc.is_dirty());
    }
    #[test]
    fn confirmed_active_folder_rename_preserves_dirty_model_and_rejects_nested_or_substituted_targets(
    ) {
        use crate::file_actions::Operation;
        let f = Fixture::new();
        let a = f.dir("a");
        let b = f.dir("b");
        f.dir("a/inner/nested");
        let original = f.file("a/src/data.rs", "saved");
        let namesake = f.file("b/src/data.rs", "other root");
        let c = egui::Context::default();
        let mut app = crate::App::new(&c, None);
        app.multi_root.preview_path(f.draft(
            "test.code-workspace",
            r#"{"path":"a"},{"path":"b"},{"path":"a/inner/nested"}"#,
        ));
        finish(&mut app.multi_root);
        select(&mut app.multi_root, &[0, 1, 2]);
        let active = activated(&mut app.multi_root);
        app.apply_workspace_event(Event::ActiveRoot(active));
        app.open(original.clone());
        let id = app.tabs[0].id;
        egui::TextBuffer::insert_text(&mut app.tabs[0].model, "!", 5);
        app.file_prompt(Operation::Rename, Path::new("src"));
        app.confirm_current_file_dialog(Path::new("moved")).unwrap();
        let moved = a.join("moved/data.rs");
        assert_eq!(app.tabs[0].path.as_ref(), Some(&moved));
        assert_eq!(app.tabs[0].id, id);
        assert!(app.tabs[0].model.doc.is_dirty());
        assert_eq!(app.tabs[0].model.text, "saved!");
        assert_eq!(fs::read_to_string(&moved).unwrap(), "saved");
        assert_eq!(fs::read_to_string(&namesake).unwrap(), "other root");
        app.file_prompt(Operation::Rename, Path::new("inner"));
        assert!(app.confirm_current_file_dialog(Path::new("wrong")).is_err());
        assert!(a.join("inner/nested").is_dir());
        assert!(!a.join("wrong").exists());
        app.file_prompt(Operation::Folder, Path::new(""));
        assert!(app.fs_prompt.is_some());
        fs::rename(&a, f.root.join("old-a")).unwrap();
        f.dir("a");
        assert!(app
            .confirm_current_file_dialog(Path::new("must-not-exist"))
            .is_err());
        assert!(!a.join("must-not-exist").exists());
        assert!(!b.join("must-not-exist").exists());
        assert!(!f.root.join("old-a/must-not-exist").exists());
    }
    #[test]
    fn grouped_listing_collapse_refresh_and_unlisted_path_no_open() {
        let f = Fixture::new();
        f.file("a/nested/deep.txt", "text");
        f.file("a/top.txt", "top");
        let manifest = f.draft("test.code-workspace", r#"{"path":"a"}"#);
        let mut ui = MultiRootUi::default();
        ui.preview_path(manifest);
        finish(&mut ui);
        select(&mut ui, &[0]);
        let id = activated(&mut ui).id;
        ui.open(Key {
            root: id,
            path: PathBuf::from("top.txt"),
        });
        assert!(ui.pending.is_none()); // cannot open an unlisted Explorer path
        ui.toggle(Key::root(id));
        finish(&mut ui);
        let sub = Key {
            root: id,
            path: PathBuf::from("nested"),
        };
        ui.toggle(sub.clone());
        finish(&mut ui);
        assert!(ui.cache.contains_key(&sub));
        ui.rebuild_rows();
        assert!(ui
            .rows
            .iter()
            .any(|row| matches!(row,Row::Entry{key,..} if key.path==Path::new("nested/deep.txt"))));
        ui.toggle(Key::root(id));
        assert!(ui.cache.is_empty());
        ui.rebuild_rows();
        assert_eq!(ui.rows.len(), 1);
        ui.toggle(Key::root(id));
        finish(&mut ui);
        ui.refresh();
        assert!(ui.cache.is_empty());
        assert!(ui.pending.is_none()); // refresh doesn't walk any root
    }

    #[test]
    fn stale_or_linked_resources_cannot_be_opened() {
        let f = Fixture::new();
        let a = f.dir("a");
        let outside = f.file("outside/secret.txt", "not in approved folder");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, a.join("link")).unwrap();
        f.file("a/still.txt", "before");
        let manifest = f.draft("test.code-workspace", r#"{"path":"a"}"#);
        let mut ui = MultiRootUi::default();
        ui.preview_path(manifest);
        finish(&mut ui);
        select(&mut ui, &[0]);
        let id = activated(&mut ui).id;
        let model = ui.model.as_ref().unwrap().clone();
        assert!(model
            .open_file(&Key {
                root: id,
                path: PathBuf::from("link")
            })
            .is_err());
        assert!(ui.workspace_for_path(&outside).unwrap().is_none());
        fs::rename(&a, f.root.join("old")).unwrap();
        f.file("a/still.txt", "replacement");
        assert!(ui.workspace_for_path(&a.join("still.txt")).is_err());
        ui.toggle(Key::root(id));
        assert!(finish(&mut ui).is_none());
        assert!(ui.cache.is_empty());
        assert!(
            ui.message().contains("changed") || ui.message().contains("reapprove"),
            "{}",
            ui.message()
        );
    }

    #[test]
    fn cancellation_or_failed_new_approval_preserves_prior_workspace() {
        let f = Fixture::new();
        f.dir("a");
        f.dir("b");
        let first = f.draft("first.code-workspace", r#"{"path":"a"}"#);
        let second = f.draft(
            "second.code-workspace",
            r#"{"path":"b"},{"path":"missing"}"#,
        );
        let mut ui = MultiRootUi::default();
        ui.preview_path(first);
        finish(&mut ui);
        select(&mut ui, &[0]);
        let old = activated(&mut ui);
        ui.preview_path(second.clone());
        finish(&mut ui);
        assert!(ui.preview.as_ref().unwrap().selected.is_empty());
        select(&mut ui, &[0, 1]);
        ui.activate_selected();
        assert!(finish(&mut ui).is_none());
        assert_eq!(ui.active_root().unwrap().id, old.id);
        assert!(ui.preview.is_some()); // keep checkboxes for retry
        assert!(ui.message().contains("missing"));
        ui.cancel_preview();
        assert!(ui.preview.is_none());
        ui.preview_path(second);
        finish(&mut ui);
        select(&mut ui, &[0]);
        ui.activate_selected();
        ui.cancel_preview();
        assert!(ui.pending.is_none());
        assert_eq!(ui.active_root().unwrap().id, old.id);
        ui.clear();
        assert!(!ui.is_active());
    }

    #[test]
    fn actual_headless_ui_render_does_not_approve_or_open() {
        let f = Fixture::new();
        f.dir("a");
        let manifest = f.draft("test.code-workspace", r#"{"path":"a","name":"A"}"#);
        let mut ui = MultiRootUi::default();
        ui.preview_path(manifest);
        finish(&mut ui);
        let c = egui::Context::default();
        super::super::chrome::font_setup(&c);
        let _ = c.run(egui::RawInput::default(), |c| ui.show_dialog(c));
        assert!(ui.preview.as_ref().unwrap().selected.is_empty());
        assert!(!ui.is_active());
        select(&mut ui, &[0]);
        activated(&mut ui);
        let _ = c.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |u| ui.show_explorer(u, None));
        });
        assert!(ui.cache.is_empty());
        assert!(ui.pending.is_none());
    }
    #[test]
    fn nested_approved_owner_cannot_be_bypassed_by_outer_group() {
        let f = Fixture::new();
        let nested = f.dir("a/nested");
        f.file("a/nested/file.txt", "original");
        let manifest = f.draft("test.code-workspace", r#"{"path":"a"},{"path":"a/nested"}"#);
        let mut ui = MultiRootUi::default();
        ui.preview_path(manifest);
        finish(&mut ui);
        select(&mut ui, &[0, 1]);
        activated(&mut ui);
        let ids = group_ids(&ui);
        let model = ui.model.as_ref().unwrap().clone();
        fs::rename(&nested, f.root.join("old-nested")).unwrap();
        f.file("a/nested/file.txt", "replacement");
        let directory = Key {
            root: ids[0],
            path: PathBuf::from("nested"),
        };
        let file = Key {
            root: ids[0],
            path: PathBuf::from("nested/file.txt"),
        };
        assert!(model.list(&directory).is_err());
        assert!(model.open_file(&file).is_err());
    }

    #[test]
    fn cache_budget_never_publishes_partial_oversized_listing() {
        let mut ui = MultiRootUi::default();
        let f = Fixture::new();
        f.dir("a");
        ui.preview_path(f.draft("test.code-workspace", r#"{"path":"a"}"#));
        finish(&mut ui);
        select(&mut ui, &[0]);
        let id = activated(&mut ui).id;
        // A pure state-limit regression fixture; actual listings are
        // independently bounded by fe-workspace and tested above.
        let entries = (0..MAX_CACHED_ENTRIES + 1)
            .map(|i| Entry {
                path: PathBuf::from(format!("entry-{i}")),
                is_dir: false,
            })
            .collect();
        assert!(ui
            .apply_reply(Reply::List(
                Key::root(id),
                Ok(DirectoryListing {
                    entries,
                    skipped: 0
                })
            ))
            .is_none());
        assert!(ui.cache.is_empty());
        assert!(ui.message().contains("limit"));
    }
}
