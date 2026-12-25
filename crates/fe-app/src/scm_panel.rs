//! Explicit workspace-scoped Git reads and one-file confirmed index actions.
//! All repository access occurs off the UI thread.
use super::*;
mod history;
mod preview;
mod presentation;
mod commit_ui;
mod merge_ui;
use merge_ui::{BufferKey, MergePane, ReviewPane};
use std::sync::Arc;
use preview::{HunkSelection, Kind as PreviewKind, Preview};
use history::{Movement, Pane as HistoryPane, Request as HistoryRequest};
use fe_scm::{Change, DiffSide, Repository, StatusEntry};
use fe_scm_write::{FileTarget, RepositoryIdentity, RootIdentity};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Stage,
    Unstage,
}
impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Stage => "Stage",
            Self::Unstage => "Unstage",
        }
    }
    fn done(self) -> &'static str {
        match self {
            Self::Stage => "Staged",
            Self::Unstage => "Unstaged",
        }
    }
}
/// Multi-root callers must supply the originally approved opaque RootId
/// and physical identity. The UI currently disables those path-based Git
/// operations pending a real approved repository-handle adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScopeBinding {
    pub root_id: Option<fe_multiroot::RootId>,
    pub identity: RootIdentity,
}
const MULTI_UNAVAILABLE:&str="Source Control is temporarily unavailable for multi-root workspaces: Git reads do not yet share the approved root handle. Open a single folder directly to use local Git. No status, diff or index operation is running.";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ReadContext {
    binding: ScopeBinding,
    repo: RepositoryIdentity,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Intent {
    root: PathBuf,
    path: PathBuf,
    action: Action,
    context: ReadContext,
    target: Option<FileTarget>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct HunkSource {
    root: PathBuf,
    path: PathBuf,
    side: fe_scm_write::HunkSide,
    context: ReadContext,
}
struct HunkIntent {
    source: HunkSource,
    review: fe_scm_write::HunkReview,
    pane: Preview,
}
#[derive(Clone,Debug,PartialEq,Eq)]
struct MergeSource {
    root:PathBuf,
    path:PathBuf,
    context:ReadContext,
}
struct MergeEditor {
    source:MergeSource,
    pane:Box<MergePane>,
}
struct MergeSelection {
    source:MergeSource,
    snapshot:Arc<fe_scm::ConflictSnapshot>,
    buffer:BufferKey,
    edit:fe_scm::MergeEdit,
}
struct MergeIntent {
    selection:MergeSelection,
    pane:ReviewPane,
}
struct CommitIntent {
    root: PathBuf,
    context: ReadContext,
    draft: String,
    review: fe_scm_write::CommitReview,
}
enum ResultView {
    Entries {
        root: PathBuf,
        context: ReadContext,
        entries: Vec<StatusEntry>,
    },
    Patch {
        root: PathBuf,
        context: ReadContext,
        preview: Preview,
        caption: String,
        source: Option<HunkSource>,
    },
    MergeOpened { source:MergeSource,pane:Box<MergePane> },
    MergeReviewed(Box<MergeIntent>),
    MergeApproved(Box<MergeSelection>),
    MergeRejected{source:MergeSource,message:String},
    CommitSelected(Box<CommitIntent>),
    CommitRejected { root: PathBuf, context: ReadContext, message: String },
    CommitApplied { root:PathBuf, context:ReadContext, outcome:fe_scm_write::CommitOutcome,
        status:Result<Vec<StatusEntry>,String> },
    HunkSelected(Box<HunkIntent>),
    HunkRejected { source: HunkSource, message: String },
    HunkApplied {
        source: HunkSource,
        status: Result<Vec<StatusEntry>, String>,
    },
    History {
        root: PathBuf,
        context: ReadContext,
        movement: Movement,
        page: fe_scm::HistoryPage,
    },
    HistoryPatch {
        root: PathBuf,
        context: ReadContext,
        id: String,
        patch: Result<Preview, String>,
    },
    Selected(Intent),
    Mutation {
        intent: Intent,
        outcome: fe_scm_write::Outcome,
        status: Result<Vec<StatusEntry>, String>,
    },
}
// A conflicted path belongs to Merge Changes only. An ordinary file may have
// both an index edit and a separate worktree edit. Cache this flattened row
// list at status refresh, not every frame, so a big repository only paints
// the rows visible in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusRow {
    Header(DiffSide, usize),
    File(DiffSide, usize),
}

fn status_rows(entries: &[StatusEntry], collapsed: [bool; 3]) -> Vec<StatusRow> {
    let mut rows = Vec::new();
    for side in [DiffSide::Conflict, DiffSide::Staged, DiffSide::Unstaged] {
        let first = rows.len();
        rows.push(StatusRow::Header(side, 0));
        let mut count = 0;
        for (i, entry) in entries.iter().enumerate() {
            let include = match side {
                DiffSide::Conflict => entry.conflict.is_some(),
                DiffSide::Staged => entry.conflict.is_none() && entry.index != Change::Unchanged,
                DiffSide::Unstaged => entry.conflict.is_none() && entry.worktree != Change::Unchanged,
            };
            if include {
                count += 1;
                if !collapsed[presentation::side_key(side)] {
                    rows.push(StatusRow::File(side, i));
                }
            }
        }
        if count == 0 && side == DiffSide::Conflict {
            rows.pop();
        } else {
            rows[first] = StatusRow::Header(side, count);
        }
    }
    rows
}

#[derive(Default)]
pub struct Scm {
    scope: Option<PathBuf>,
    binding: Option<ScopeBinding>,
    repo: Option<RepositoryIdentity>,
    entries: Vec<StatusEntry>,
    rows: Vec<StatusRow>,
    collapsed: [bool; 3],
    selected_row: Option<(PathBuf, DiffSide)>,
    status_ready: bool,
    status_error: bool,
    history: HistoryPane,
    pending: Option<Receiver<Result<ResultView, String>>>,
    confirmation: Option<Intent>,
    msg: String,
    patch: Option<Preview>,
    patch_caption: String,
    patch_source: Option<HunkSource>,
    hunk_confirmation: Option<HunkIntent>,
    commit_message:String,
    commit_confirmation:Option<Box<CommitIntent>>,
    merge:Option<MergeEditor>,
    merge_confirmation:Option<Box<MergeIntent>>,
    merge_approved:Option<Box<MergeSelection>>,
}

/// Only for ordinary single-root Git until libgit2 read-side operations
/// have an approved descriptor/capability. Before and after checks reject
/// ordinary replacement and discard stale results; not a hostile race sandbox.
fn read_context(
    root: &Path,
    binding: Option<ScopeBinding>,
    repo: Option<RepositoryIdentity>,
) -> Result<ReadContext, String> {
    let binding = match binding {
        Some(b) if b.root_id.is_some() => return Err(MULTI_UNAVAILABLE.into()),
        Some(b) => b,
        None => ScopeBinding {
            root_id: None,
            identity: RootIdentity::capture(root).map_err(|e| e.to_string())?,
        },
    };
    let repo = match repo {
        Some(r) if r.root() == binding.identity => {
            r.verify(root).map_err(|e| e.to_string())?;
            r
        }
        Some(_) => return Err("Git repository selection changed; open the folder again.".into()),
        None => RepositoryIdentity::capture(root, binding.identity).map_err(|e| match e {
            fe_scm_write::Error::InvalidPath => "Selected folder does not contain an accessible ordinary .git directory. Open an existing Git repository.".into(),
            other => other.to_string(),
        })?,
    };
    Ok(ReadContext { binding, repo })
}
fn read_git<T>(
    root: &Path,
    context: ReadContext,
    read: impl FnOnce(&Repository) -> Result<T, fe_scm::Error>,
) -> Result<T, String> {
    if context.binding.root_id.is_some() {
        return Err(MULTI_UNAVAILABLE.into());
    }
    context.repo.verify(root).map_err(|e| e.to_string())?;
    let result = Repository::open(root)
        .and_then(|r| read(&r))
        .map_err(|e| e.to_string());
    context.repo.verify(root).map_err(|e| e.to_string())?;
    result
}
fn verify_merge_file(source:&MergeSource,key:BufferKey)->Result<(),String>{
    source.context.repo.verify(&source.root).map_err(|e|e.to_string())?;
    let workspace=fe_workspace::Workspace::open(&source.root).map_err(|e|e.to_string())?;
    let (device,inode)=workspace.root_identity().map_err(|e|e.to_string())?;
    if source.context.binding.identity!=(RootIdentity{device,inode}){
        return Err("The selected workspace identity changed.".into());
    }
    let identity=workspace.file_stamp(&source.path).map_err(|e|e.to_string())?.file_identity();
    if identity!=key.file_identity{return Err("The open result file identity changed.".into());}
    source.context.repo.verify(&source.root).map_err(|e|e.to_string())
}
fn verify_merge_stages(source:&MergeSource,snapshot:&fe_scm::ConflictSnapshot,key:BufferKey)->Result<(),String>{
    verify_merge_file(source,key)?;
    let now=read_git(&source.root,source.context,|r|r.conflict_snapshot(&source.path))?;
    if !snapshot.same_stages(&now){return Err("The conflict index stages changed; reopen Merge Changes.".into());}
    verify_merge_file(source,key)
}
fn exact_result_tab<'a>(tabs:&'a [model::Tab],source:&MergeSource)->Option<&'a model::Tab>{
    let full=source.root.join(&source.path);
    let mut found=tabs.iter().filter(|tab|tab.path.as_deref()==Some(full.as_path()));
    let tab=found.next()?;
    if found.next().is_some(){return None;}
    Some(tab)
}
fn unambiguous(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|s| !s.is_empty() && !s.chars().any(char::is_control))
}
fn can_mutate(entry: &StatusEntry, action: Action) -> bool {
    if entry.conflict.is_some()
        || !unambiguous(&entry.path)
        || entry.original_path.is_some()
        || matches!(
            entry.index,
            Change::Unmerged
                | Change::TypeChanged
                | Change::Renamed
                | Change::Copied
                | Change::Ignored
        )
        || matches!(
            entry.worktree,
            Change::Unmerged
                | Change::Deleted
                | Change::TypeChanged
                | Change::Renamed
                | Change::Copied
                | Change::Ignored
        )
    {
        return false;
    }
    match action {
        Action::Stage => matches!(
            entry.worktree,
            Change::Modified | Change::Untracked | Change::Added
        ),
        Action::Unstage => matches!(entry.index, Change::Modified | Change::Added),
    }
}
impl Scm {
    fn set_entries(&mut self, entries: Vec<StatusEntry>) {
        self.rows = status_rows(&entries, self.collapsed);
        if self.selected_row.as_ref().is_some_and(|(path, _)| {
            !entries.iter().any(|e| &e.path == path)
        }) {
            self.selected_row = None;
        }
        self.entries = entries;
        self.status_ready = true;
        self.status_error = false;
    }
    fn close_patch(&mut self) {
        self.patch = None;
        self.patch_caption.clear();
        self.patch_source = None;
        self.hunk_confirmation = None;
        self.merge=None;
        self.merge_confirmation=None;
        self.merge_approved=None;
    }
    pub fn show_patch(&mut self, ctx: &egui::Context, dir: Option<&Path>, binding: Option<ScopeBinding>) {
        self.select_scope(dir, binding);
        self.poll(ctx);
        let mut confirm = false;
        let mut cancel = false;
        if let Some(intent) = self.hunk_confirmation.as_mut() {
            let mut open = true;
            let unstaging=intent.review.side==fe_scm_write::HunkSide::Staged;
            egui::Window::new(if unstaging{"Review and unstage one hunk"}else{"Review and stage one hunk"})
                .id(egui::Id::new("scm-hunk-confirmation"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(700.).open(&mut open).show(ctx, |ui| {
                    ui.label(RichText::new(format!("Hunk {} of {} · {}", intent.review.ordinal+1,
                        intent.review.count, intent.source.path.display())).strong());
                    ui.small(format!("Repository: {}", intent.source.root.display()));
                    ui.label(if unstaging{
                        "Unstage exactly these reviewed index changes. Other staged hunks, unsaved editor text, HEAD and working files remain unchanged."
                    }else{
                        "Stage exactly these saved disk changes. Other hunks, unsaved editor text, HEAD and working files remain unchanged."
                    });
                    ui.horizontal(|ui| {
                        let palette = chrome::paint_palette(ui.ctx());
                        confirm = theme_ui::button(ui,palette,if unstaging{"Unstage this hunk"}else{"Stage this hunk"},
                            theme_ui::ButtonKind::Primary,true).clicked();
                        cancel = theme_ui::button(ui, palette, "Cancel", theme_ui::ButtonKind::Secondary, true).clicked();
                    });
                    intent.pane.draw(ui, false);
                });
            cancel |= !open;
        }
        if cancel {
            self.hunk_confirmation = None;
        } else if confirm {
            self.confirm_hunk();
        }
        self.show_merge_confirmation(ctx);
        if let Some(intent)=self.commit_confirmation.as_ref(){
            match commit_ui::review(ctx,&intent.root,&intent.review){
                commit_ui::Decision::Keep=>{},
                commit_ui::Decision::Cancel=>self.commit_confirmation=None,
                commit_ui::Decision::Confirm=>self.confirm_commit(),
            }
        }
    }
    fn staged_commit_eligible(&self)->bool {
        self.status_ready && self.repo.is_some()
            && self.entries.iter().any(|e|e.index!=Change::Unchanged && e.conflict.is_none())
            && self.entries.iter().all(|e|e.conflict.is_none() && e.index!=Change::Unmerged)
    }
    fn valid_commit(&self,root:&Path,context:ReadContext)->bool{
        self.pending.is_none() && self.confirmation.is_none() && !self.modal_open()
            && self.accepts(root,context) && self.staged_commit_eligible()
    }
    fn ask_commit(&mut self,root:&Path){
        let (Some(binding),Some(repo))=(self.binding,self.repo)else{return;};
        let context=ReadContext{binding,repo};
        if self.commit_confirmation.is_some() || !self.valid_commit(root,context)
            || self.commit_message.trim().is_empty(){return;}
        let draft=self.commit_message.clone();
        let root=root.to_owned();
        self.launch("Reviewing exact staged tree…".into(),move||{
            context.repo.verify(&root).map_err(|e|e.to_string())?;
            let review=fe_scm_write::review_commit(&root,context.repo,&draft);
            context.repo.verify(&root).map_err(|e|e.to_string())?;
            match review{
                Ok(review)=>Ok(ResultView::CommitSelected(Box::new(CommitIntent{root,context,draft,review}))),
                Err(e)=>Ok(ResultView::CommitRejected{root,context,message:e.to_string()}),
            }
        });
    }
    fn confirm_commit(&mut self){
        let Some(intent)=self.commit_confirmation.take()else{return;};
        if !self.valid_commit(&intent.root,intent.context) || self.commit_message!=intent.draft{
            self.msg="Reviewed commit changed. Refresh and review again.".into();return;
        }
        self.close_patch();
        self.launch("Creating reviewed local commit…".into(),move||{
            let outcome=fe_scm_write::commit_reviewed(&intent.root,true,&intent.review.target)
                .map_err(|e|e.to_string())?;
            let status=read_git(&intent.root,intent.context,Repository::status);
            Ok(ResultView::CommitApplied{root:intent.root,context:intent.context,outcome,status})
        });
    }
    pub fn editor_open(&self)->bool { self.patch.is_some() || self.merge.is_some() }
    pub fn modal_open(&self)->bool {self.hunk_confirmation.is_some() || self.commit_confirmation.is_some() || self.merge_confirmation.is_some()}
    pub fn dismiss_modal(&mut self){self.hunk_confirmation=None;self.commit_confirmation=None;self.merge_confirmation=None;}
    pub fn close_editor(&mut self) { self.close_patch() }
    /// Central auxiliary editor; a temporary diff does not insert a fake
    /// document into the editable working-copy group or receive editor input.
    pub fn show_editor(&mut self,ui:&mut egui::Ui)->bool {
        if self.merge.is_some(){return self.show_merge_editor(ui);}
        let reviewable=self.patch_source.as_ref().is_some_and(|s|self.valid_hunk_source(s))
            && !self.modal_open();
        let blocked=self.modal_open();
        let Some(preview)=self.patch.as_mut() else{return false;};
        let caption=if self.patch_caption.is_empty(){"Git diff"}else{&self.patch_caption};
        let (close,toggle)=ui.add_enabled_ui(!blocked,|ui|{
            presentation::diff_tab(ui,caption,preview.can_split().then_some(preview.is_split()))
        }).inner;
        if close && !blocked {self.close_editor();return true;}
        if toggle && !blocked {preview.toggle_layout();ui.ctx().request_repaint();}
        if self.pending.is_some() || self.msg.starts_with("Cannot review"){
            presentation::operation_status(ui,&self.msg,self.pending.is_some());
        }
        let request=ui.add_enabled_ui(!blocked,|ui|preview.draw_editor(ui,reviewable)).inner;
        if !blocked {
            if let (Some(request),Some(source))=(request,self.patch_source.clone()){
                self.review_selected_hunk(source,request);
            }
        }
        true
    }
    /// Synchronize an already-open exact working copy; never open or save a
    /// file as a side effect of selecting a conflict in Source Control.
    pub fn sync_merge_buffer(&mut self,tabs:&[model::Tab]){
        let Some(merge)=self.merge.as_mut()else{return;};
        merge.pane.sync(exact_result_tab(tabs,&merge.source));
        let key=merge.pane.key();
        if self.merge_confirmation.as_ref().is_some_and(|intent|Some(intent.selection.buffer)!=key){
            self.merge_confirmation=None;
            self.msg="Cannot review merge: result working copy changed. Review again.".into();
        }
    }
    fn valid_merge_source(&self,source:&MergeSource,snapshot:&Arc<fe_scm::ConflictSnapshot>,key:BufferKey)->bool{
        self.pending.is_none() && self.confirmation.is_none() && !self.modal_open()
            && self.accepts(&source.root,source.context)
            && unambiguous(&source.path)
            && source.path.components().all(|p|matches!(p,std::path::Component::Normal(_)))
            && self.merge.as_ref().is_some_and(|merge|merge.source==*source
                && Arc::ptr_eq(&merge.pane.snapshot,snapshot) && merge.pane.key()==Some(key))
            && self.entries.iter().any(|e|e.path==source.path && e.conflict.is_some())
    }
    fn show_merge_editor(&mut self,ui:&mut egui::Ui)->bool{
        let blocked=self.modal_open();
        let enabled=self.pending.is_none()&&!blocked&&self.confirmation.is_none();
        let Some(merge)=self.merge.as_mut()else{return false;};
        let name=merge.source.path.file_name().unwrap_or(merge.source.path.as_os_str()).to_string_lossy();
        let caption=format!("{name} (Merge Editor)");
        let (close,_)=ui.add_enabled_ui(!blocked,|ui|presentation::diff_tab(ui,&caption,None)).inner;
        if close&&!blocked{self.close_editor();return true;}
        if !self.msg.is_empty(){presentation::operation_status(ui,&self.msg,self.pending.is_some());}
        let request=ui.add_enabled_ui(!blocked,|ui|merge.pane.show(ui,enabled)).inner;
        if let Some((region,choice))=request{self.review_merge(region,choice);}
        true
    }
    fn review_merge(&mut self,region:usize,choice:fe_scm::Choice){
        let Some(merge)=self.merge.as_ref()else{return;};
        let Some((key,text))=merge.pane.result_snapshot()else{return;};
        let source=merge.source.clone();
        let snapshot=Arc::clone(&merge.pane.snapshot);
        if !self.valid_merge_source(&source,&snapshot,key){return;}
        self.launch("Verifying exact conflict region…".into(),move||{
            let result=(||{
                verify_merge_stages(&source,&snapshot,key)?;
                let edit=snapshot.plan.as_ref().and_then(|p|p.review(&text,region,choice))
                    .ok_or_else(||"This marker region is absent, changed, ambiguous or not a supported exact merge transcript.".to_owned())?;
                Ok::<_,String>(edit)
            })();
            match result{
                Ok(edit)=>{
                    let pane=ReviewPane::new(&edit);
                    Ok(ResultView::MergeReviewed(Box::new(MergeIntent{
                        selection:MergeSelection{source,snapshot,buffer:key,edit},pane
                    })))
                }
                Err(message)=>Ok(ResultView::MergeRejected{source,message}),
            }
        });
    }
    fn show_merge_confirmation(&mut self,ctx:&egui::Context){
        let Some(intent)=self.merge_confirmation.as_mut()else{return;};
        let mut open=true;
        let mut approve=false;
        let mut cancel=false;
        let selection=&intent.selection;
        let label=match selection.edit.choice{
            fe_scm::Choice::Current=>"Current",fe_scm::Choice::Incoming=>"Incoming",fe_scm::Choice::Both=>"Both (Current then Incoming)",
        };
        egui::Window::new("Review one conflict resolution")
            .id(egui::Id::new("scm-merge-confirmation"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO)
            .default_width(740.).open(&mut open).show(ctx,|ui|{
                ui.label(RichText::new(format!("Conflict {} · {} · Accept {label}",selection.edit.region+1,selection.source.path.display())).strong());
                ui.small(format!("Repository: {}",selection.source.root.display()));
                ui.label("Replace only this exact marker block in the already-open working copy. This is one undoable editor edit. No file is saved and nothing is staged.");
                ui.horizontal(|ui|{
                    let p=chrome::paint_palette(ui.ctx());
                    approve=theme_ui::button(ui,p,"Apply one conflict edit",theme_ui::ButtonKind::Primary,true).clicked();
                    cancel=theme_ui::button(ui,p,"Cancel",theme_ui::ButtonKind::Secondary,true).clicked();
                });
                intent.pane.show(ui);
            });
        if cancel||!open{self.merge_confirmation=None;}
        else if approve{self.confirm_merge();}
    }
    fn confirm_merge(&mut self){
        let Some(intent)=self.merge_confirmation.take()else{return;};
        let selection=intent.selection;
        if !self.valid_merge_source(&selection.source,&selection.snapshot,selection.buffer){
            self.msg="Cannot review merge: conflict or working copy changed. Review again.".into();
            return;
        }
        self.launch("Rechecking merge stages and working copy…".into(),move||{
            match verify_merge_stages(&selection.source,&selection.snapshot,selection.buffer){
                Ok(())=>Ok(ResultView::MergeApproved(Box::new(selection))),
                Err(message)=>Ok(ResultView::MergeRejected{source:selection.source,message}),
            }
        });
    }
    /// Apply only the explicitly approved edit to the exact same document,
    /// checking instance, edit epoch, revision, file identity and old bytes.
    /// This never invokes Workspace::save or any Git mutation.
    pub fn apply_approved_merge(&mut self,tabs:&mut [model::Tab])->Option<u64>{
        let selection=self.merge_approved.take()?;
        let reject="Cannot review merge: exact result changed. Review again.";
        if !self.valid_merge_source(&selection.source,&selection.snapshot,selection.buffer){
            self.msg=reject.into();return None;
        }
        let Some(tab)=exact_result_tab(tabs,&selection.source)else{self.msg=reject.into();return None;};
        if BufferKey::of(tab)!=Some(selection.buffer){self.msg=reject.into();return None;}
        let id=tab.id;
        let full=selection.source.root.join(&selection.source.path);
        let tab=tabs.iter_mut().find(|tab|tab.id==id&&tab.path.as_deref()==Some(full.as_path())
            && BufferKey::of(tab)==Some(selection.buffer))?;
        if tab.model.doc.text_in_bytes(selection.edit.range.clone()).ok().as_deref()!=Some(selection.edit.expected.as_str()){
            self.msg=reject.into();return None;
        }
        if !matches!(tab.model.doc.replace_bytes(selection.edit.range,&selection.edit.replacement),Ok(true)){
            self.msg=reject.into();return None;
        }
        tab.model.sync_small_mirror();
        self.msg="Applied one conflict choice to the working copy. Not saved or staged; close Merge Editor to undo or save.".into();
        self.sync_merge_buffer(tabs);
        Some(id)
    }
    fn valid_hunk_source(&self, source: &HunkSource) -> bool {
        self.pending.is_none() && self.confirmation.is_none() && self.commit_confirmation.is_none()
            && self.patch_source.as_ref() == Some(source)
            && self.accepts(&source.root, source.context)
            && self.entries.iter().any(|entry|entry.path==source.path && match source.side{
                fe_scm_write::HunkSide::Unstaged=>entry.worktree==Change::Modified
                    && matches!(entry.index,Change::Unchanged|Change::Modified)
                    && can_mutate(entry,Action::Stage),
                fe_scm_write::HunkSide::Staged=>entry.index==Change::Modified
                    && matches!(entry.worktree,Change::Unchanged|Change::Modified)
                    && can_mutate(entry,Action::Unstage),
            })
    }
    fn review_selected_hunk(&mut self, source: HunkSource, request: HunkSelection) {
        if !self.valid_hunk_source(&source) || self.hunk_confirmation.is_some() { return; }
        self.launch("Verifying selected hunk…".into(), move || {
            source.context.repo.verify(&source.root).map_err(|e| e.to_string())?;
            let reviewed=match source.side{
                fe_scm_write::HunkSide::Unstaged=>fe_scm_write::review_hunk(&source.root,&source.path,source.context.repo,request.ordinal),
                fe_scm_write::HunkSide::Staged=>fe_scm_write::review_staged_hunk(&source.root,&source.path,source.context.repo,request.ordinal),
            };
            source.context.repo.verify(&source.root).map_err(|e| e.to_string())?;
            let review = match reviewed {
                Ok(review) if review.preview==request.text && review.side==source.side => review,
                Ok(_) => return Ok(ResultView::HunkRejected { source, message: "Selected hunk changed or differs from the safe local text diff. Refresh and reopen the file.".into() }),
                Err(e) => return Ok(ResultView::HunkRejected { source, message: e.to_string() }),
            };
            let pane = Preview::new(review.preview.clone(), PreviewKind::Unified);
            Ok(ResultView::HunkSelected(Box::new(HunkIntent { source, review, pane })))
        });
    }
    fn confirm_hunk(&mut self) {
        let Some(intent) = self.hunk_confirmation.take() else { return; };
        if !self.valid_hunk_source(&intent.source) {
            self.msg = "Selected hunk is stale. Refresh Source Control.".into();
            return;
        }
        self.close_patch();
        let verb=if intent.source.side==fe_scm_write::HunkSide::Staged{"Unstaging"}else{"Staging"};
        self.launch(format!("{verb} reviewed hunk…"),move||{
            let source=intent.source;
            match source.side{
                fe_scm_write::HunkSide::Unstaged=>fe_scm_write::stage_hunk(&source.root,&source.path,true,&intent.review.target),
                fe_scm_write::HunkSide::Staged=>fe_scm_write::unstage_hunk(&source.root,&source.path,true,&intent.review.target),
            }.map_err(|e|e.to_string())?;
            let status = read_git(&source.root, source.context, Repository::status);
            Ok(ResultView::HunkApplied { source, status })
        });
    }
    fn disabled_multi(&self) -> bool {
        self.binding.is_some_and(|b| b.root_id.is_some())
    }
    fn select_scope(&mut self, dir: Option<&Path>, supplied: Option<ScopeBinding>) {
        let changed = self.scope.as_deref() != dir
            || match supplied {
                Some(b) => self.binding != Some(b),
                // Keep ordinary root identity captured on explicit refresh. A
                // different approved RootId or a switch away from multi-root
                // invalidates every prior status row, target and result.
                None => self.binding.is_some_and(|b| b.root_id.is_some()),
            };
        if changed {
            self.scope = dir.map(Path::to_owned);
            self.binding = supplied;
            self.repo = None;
            self.pending = None;
            self.history = HistoryPane::default();
            self.confirmation = None;
            self.commit_message.clear();
            self.commit_confirmation=None;
            self.collapsed = [false; 3];
            self.selected_row = None;
            self.set_entries(Vec::new());
            self.status_ready = false;
            self.close_patch();
            self.msg.clear();
        }
        if self.disabled_multi() {
            self.msg = MULTI_UNAVAILABLE.into();
        }
    }
    fn launch(
        &mut self,
        message: String,
        operation: impl FnOnce() -> Result<ResultView, String> + Send + 'static,
    ) {
        if self.pending.is_some() || self.disabled_multi() {
            return;
        }
        let (tx, rx) = channel();
        match std::thread::Builder::new()
            .name("fe-scm".into())
            .spawn(move || {
                let _ = tx.send(operation());
            }) {
            Ok(_) => {
                self.pending = Some(rx);
                self.msg = message;
            }
            Err(e) => self.msg = format!("Unable to start Git operation: {e}"),
        }
    }
    fn start(&mut self, dir: PathBuf, diff: Option<(PathBuf, DiffSide)>) {
        if self.scope.as_ref() != Some(&dir) || self.pending.is_some() || self.modal_open() || self.disabled_multi() {
            return;
        }
        self.confirmation = None;
        self.close_patch();
        if let Some((path, side)) = diff.as_ref() {
            self.selected_row = Some((path.clone(), *side));
        }
        let binding = self.binding;
        let repo = self.repo;
        self.launch("Reading Git…".into(), move || {
            let context = read_context(&dir, binding, repo)?;
            if let Some((path, side)) = diff {
                if side==DiffSide::Conflict{
                    let snapshot=read_git(&dir,context,|r|r.conflict_snapshot(&path))?;
                    let source=MergeSource{root:dir,path,context};
                    return Ok(ResultView::MergeOpened{source,pane:Box::new(MergePane::new(Arc::new(snapshot)))});
                }
                let text = read_git(&dir, context, |r| r.diff(&path, side))?;
                let kind = PreviewKind::Unified;
                let name=path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                let side_label=match side{DiffSide::Staged=>"Index",DiffSide::Unstaged=>"Working Tree",DiffSide::Conflict=>"Merge Stages"};
                let caption=format!("{name} ({side_label})");
                let review_side=match side{
                    DiffSide::Unstaged=>Some(fe_scm_write::HunkSide::Unstaged),
                    DiffSide::Staged=>Some(fe_scm_write::HunkSide::Staged),
                    DiffSide::Conflict=>None,
                };
                let source=review_side.map(|side|HunkSource{root:dir.clone(),path,side,context});
                let mut preview=Preview::new(text,kind);
                if let Some(side)=review_side{preview.set_review_side(side);}
                Ok(ResultView::Patch {
                    root: dir,
                    context,
                    preview,
                    caption,
                    source,
                })
            } else {
                let entries = read_git(&dir, context, Repository::status)?;
                Ok(ResultView::Entries {
                    root: dir,
                    context,
                    entries,
                })
            }
        });
    }
    fn start_history(&mut self, dir: &Path, movement: Movement) {
        if self.scope.as_deref() != Some(dir) || self.pending.is_some()
            || self.confirmation.is_some() || self.modal_open() || self.disabled_multi() { return; }
        let Some(cursor) = self.history.cursor(movement) else { return; };
        let root = dir.to_owned();
        let (binding, repo) = (self.binding, self.repo);
        self.launch("Reading local commit history…".into(), move || {
            let context = read_context(&root, binding, repo)?;
            let page = read_git(&root, context, |r| r.history(cursor.as_ref()))?;
            Ok(ResultView::History { root, context, movement, page })
        });
    }
    fn start_history_patch(&mut self, dir: &Path, id: String) {
        if self.scope.as_deref() != Some(dir) || self.pending.is_some()
            || self.confirmation.is_some() || self.modal_open() || self.disabled_multi()
            || !self.history.is_selected(&id) { return; }
        let (Some(binding), Some(repo)) = (self.binding, self.repo) else { return; };
        let root = dir.to_owned();
        self.close_patch();
        self.launch("Reading committed changes…".into(), move || {
            let context = read_context(&root, Some(binding), Some(repo))?;
            let patch = read_git(&root, context, |r| r.history_patch(&id)).map(|patch| {
                let summary = if patch.is_empty() { "(No supported changes)".into() } else { patch };
                Preview::new(format!("Commit {id} · first-parent changes\n\n{summary}"), PreviewKind::Unified)
            });
            // Keep the page for an ordinary oversized/unavailable patch, but
            // still invalidate everything if the approved repository changed.
            context.repo.verify(&root).map_err(|e| e.to_string())?;
            Ok(ResultView::HistoryPatch { root, context, id, patch })
        });
    }
    pub fn refresh(&mut self, dir: &Path, binding: Option<ScopeBinding>) {
        self.select_scope(Some(dir), binding);
        self.start(dir.to_owned(), None)
    }
    fn accepts(&self, root: &Path, context: ReadContext) -> bool {
        self.scope.as_deref() == Some(root)
            && !self.disabled_multi()
            && context.binding.root_id.is_none()
            && self.binding.is_none_or(|b| b == context.binding)
            && self.repo.is_none_or(|r| r == context.repo)
    }
    fn valid_intent(&self, intent: &Intent) -> bool {
        self.pending.is_none()
            && !self.modal_open()
            && !self.disabled_multi()
            && self.scope.as_ref() == Some(&intent.root)
            && self.binding == Some(intent.context.binding)
            && self.repo == Some(intent.context.repo)
            && unambiguous(&intent.root)
            && self
                .entries
                .iter()
                .any(|entry| entry.path == intent.path && can_mutate(entry, intent.action))
    }
    fn ask(&mut self, root: PathBuf, path: PathBuf, action: Action) -> bool {
        let (Some(binding), Some(repo)) = (self.binding, self.repo) else {
            return false;
        };
        let mut intent = Intent {
            root,
            path,
            action,
            context: ReadContext { binding, repo },
            target: None,
        };
        if !self.valid_intent(&intent) {
            return false;
        }
        // Opening the selected row only captures native metadata, without
        // touching its index or reading file contents. The final confirm
        // button is not shown until the exact target has been captured.
        self.confirmation = None;
        self.launch(
            format!("Checking selected file {}…", intent.path.display()),
            move || {
                let target = FileTarget::capture(&intent.root, &intent.path, intent.context.repo)
                    .map_err(|e| e.to_string())?;
                intent.target = Some(target);
                Ok(ResultView::Selected(intent))
            },
        );
        true
    }
    fn confirm(&mut self) {
        let Some(intent) = self.confirmation.take() else {
            return;
        };
        if !self.valid_intent(&intent) {
            self.msg = "Selected Git file changed; refresh before trying again.".into();
            return;
        }
        let Some(target) = intent.target.clone() else {
            self.msg = "Select the Git file again.".into();
            return;
        };
        self.close_patch();
        self.launch(
            format!("{}: {}…", intent.action.label(), intent.path.display()),
            move || {
                // Only confirmed exact target operations run here. The backend
                // verifies original root, .git directory, selected relative
                // file identity/version before locking/writing its index.
                let outcome = match intent.action {
                    Action::Stage => {
                        fe_scm_write::stage_target(&intent.root, &intent.path, true, &target)
                    }
                    Action::Unstage => {
                        fe_scm_write::unstage_target(&intent.root, &intent.path, true, &target)
                    }
                }
                .map_err(|e| {
                    format!(
                        "{} failed for {}: {e}",
                        intent.action.label(),
                        intent.path.display()
                    )
                })?;
                let status = read_git(&intent.root, intent.context, Repository::status);
                Ok(ResultView::Mutation {
                    intent,
                    outcome,
                    status,
                })
            },
        );
    }
    fn apply_reply(&mut self, result: Result<ResultView, String>) {
        match result {
            Ok(ResultView::Entries {
                root,
                context,
                entries,
            }) if self.accepts(&root, context) => {
                self.binding = Some(context.binding);
                self.repo = Some(context.repo);
                self.set_entries(entries);
                self.msg = format!("{} changed paths", self.entries.len());
            }
            Ok(ResultView::Patch { root, context, preview, caption, source })
                if self.accepts(&root, context) => {
                self.patch_source = source;
                self.patch_caption = caption;
                self.patch = Some(preview);
                self.msg = "Read-only Git preview".into();
            }
            Ok(ResultView::MergeOpened{source,pane}) if self.accepts(&source.root,source.context)
                && self.selected_row.as_ref()==Some(&(source.path.clone(),DiffSide::Conflict))=>{
                self.binding=Some(source.context.binding);
                self.repo=Some(source.context.repo);
                self.merge=Some(MergeEditor{source,pane});
                self.msg="Exact local index stages · no save, stage or Git write.".into();
            }
            Ok(ResultView::MergeReviewed(intent)) if self.valid_merge_source(&intent.selection.source,&intent.selection.snapshot,intent.selection.buffer)=>{
                self.merge_confirmation=Some(intent);
                self.msg="Review exact conflict replacement before applying the editor edit.".into();
            }
            Ok(ResultView::MergeApproved(selection)) if self.valid_merge_source(&selection.source,&selection.snapshot,selection.buffer)=>{
                self.merge_approved=Some(selection);
            }
            Ok(ResultView::MergeRejected{source,message}) if self.accepts(&source.root,source.context)
                && self.merge.as_ref().is_some_and(|m|m.source==source)=>{
                self.msg=format!("Cannot review merge: {message}");
            }
            Ok(ResultView::CommitSelected(intent)) if self.valid_commit(&intent.root,intent.context)
                && self.commit_message==intent.draft => {
                self.commit_confirmation=Some(intent);
                self.msg="Review exact staged tree before local commit.".into();
            }
            Ok(ResultView::CommitRejected{root,context,message}) if self.accepts(&root,context) => {
                self.msg=format!("Cannot review commit: {message}");
            }
            Ok(ResultView::CommitApplied{root,context,outcome,status}) if self.accepts(&root,context)=>{
                self.commit_message.clear();
                let mut note=format!("Committed {} locally on {}.",outcome.id,outcome.branch);
                if let Some(warning)=outcome.reflog_warning{
                    note.push_str(&format!(" Reflog update warning: {warning}. Commit exists; do not retry."));
                }
                match status{
                    Ok(entries)=>self.set_entries(entries),
                    Err(e)=>{self.set_entries(Vec::new());self.status_ready=false;self.status_error=true;
                        note.push_str(&format!(" Status refresh failed: {e}."));}
                }
                self.msg=note;
            }
            Ok(ResultView::HunkSelected(intent)) if self.valid_hunk_source(&intent.source) => {
                self.hunk_confirmation = Some(*intent);
                self.msg = "Review the exact selected hunk.".into();
            }
            Ok(ResultView::HunkRejected { source, message }) if self.valid_hunk_source(&source) => {
                self.msg = format!("Cannot review selected hunk: {message}");
            }
            Ok(ResultView::HunkApplied { source, status })
                if self.accepts(&source.root, source.context) => {
                let verb=if source.side==fe_scm_write::HunkSide::Staged{"Unstaged"}else{"Staged"};
                let label=format!("{verb} one hunk in {}",source.path.display());
                match status {
                    Ok(entries) => { self.set_entries(entries); self.msg = label; }
                    Err(e) => {
                        self.set_entries(Vec::new());
                        self.status_ready = false; self.status_error = true;
                        self.msg = format!("{label}. Status refresh failed: {e}");
                    }
                }
            }
            Ok(ResultView::History { root, context, movement, page })
                if self.accepts(&root, context) => {
                self.binding = Some(context.binding);
                self.repo = Some(context.repo);
                self.msg = format!("{} commits on this page.", page.entries.len());
                self.history.accept(movement, page);
                self.close_patch();
            }
            Ok(ResultView::HistoryPatch { root, context, id, patch })
                if self.accepts(&root, context) && self.history.is_selected(&id) => {
                match patch {
                    Ok(preview) => {
                        self.patch_caption=format!("Commit {}",id.chars().take(8).collect::<String>());
                        self.patch = Some(preview);
                        self.msg = "Read-only commit diff.".into();
                    }
                    Err(e) => self.msg = format!("Cannot show this commit diff: {e}"),
                }
            }
            Ok(ResultView::Selected(intent))
                if self.valid_intent(&intent) && intent.target.is_some() =>
            {
                self.confirmation = Some(intent);
                self.msg = "Confirm the selected file action.".into();
            }
            Ok(ResultView::Mutation {
                intent,
                outcome,
                status,
            }) if self.accepts(&intent.root, intent.context) => {
                let result = if outcome.changed {
                    format!("{} {}", intent.action.done(), outcome.path.display())
                } else {
                    format!("No index change needed for {}", outcome.path.display())
                };
                match status {
                    Ok(entries) => {
                        self.set_entries(entries);
                        self.msg = format!("{result}. {} changed paths.", self.entries.len());
                    }
                    Err(e) => {
                        self.set_entries(Vec::new());
                        self.status_ready = false;
                        self.status_error = true;
                        self.msg = format!("{result}. Status refresh failed: {e}");
                    }
                }
            }
            Err(e) => {
                self.history = HistoryPane::default();
                self.set_entries(Vec::new());
                self.status_ready = false;
                self.status_error = true;
                self.close_patch();
                self.confirmation = None;
                self.commit_confirmation=None;
                self.msg = e;
            }
            _ => {} // stale scope/approval result never populates another project
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    self.apply_reply(result);
                }
                Err(TryRecvError::Empty) => ctx
                    .request_repaint_after(std::time::Duration::from_millis(60)),
                Err(_) => {
                    self.pending = None;
                    self.history = HistoryPane::default();
                    self.set_entries(Vec::new());
                    self.status_ready = false;
                    self.status_error = true;
                    self.confirmation = None;
                    self.commit_confirmation=None;
                    self.close_patch();
                    self.msg =
                        "Git operation interrupted; refresh to inspect current state.".into();
                }
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        dir: Option<&Path>,
        binding: Option<ScopeBinding>,
        verify: impl Fn(&Path) -> Result<(), String>,
    ) {
        self.select_scope(dir, binding);
        if self.disabled_multi() {
            presentation::toolbar(ui, false);
            presentation::notice(ui, "Source Control unavailable", MULTI_UNAVAILABLE, false);
            return;
        }
        let Some(dir) = dir else {
            presentation::toolbar(ui, false);
            presentation::notice(ui, "No folder open", "Open an existing Git repository to inspect changes.", false);
            return;
        };
        self.poll(ui.ctx());
        if self.history.page.is_some() {
            match self.history.show(ui, self.pending.is_none()) {
                Some(HistoryRequest::Load(movement)) => match verify(dir) {
                    Ok(()) => self.start_history(dir, movement),
                    Err(e) => { self.history = HistoryPane::default(); self.msg = e; }
                },
                Some(HistoryRequest::Patch(id)) => match verify(dir) {
                    Ok(()) => self.start_history_patch(dir, id),
                    Err(e) => { self.history = HistoryPane::default(); self.msg = e; }
                },
                Some(HistoryRequest::Close) => {
                    self.history = HistoryPane::default();
                    self.msg = "Refresh to read current changes.".into();
                }
                None => {}
            }
            ui.small(&self.msg);
            if self.pending.is_some() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(60)); }
            return;
        }
        let enabled = self.pending.is_none() && self.confirmation.is_none() && !self.modal_open();
        let toolbar = presentation::toolbar(ui, enabled);
        if toolbar.refresh {
            if let Err(e) = verify(dir) {
                self.status_ready = false;
                self.status_error = true;
                self.msg = e;
                return;
            }
            self.refresh(dir, binding)
        } else if toolbar.history {
            match verify(dir) {
                Ok(()) => self.start_history(dir, Movement::Head),
                Err(e) => self.msg = e,
            }
        }
        if !self.status_ready {
            if self.pending.is_some() {
                presentation::repository(ui, dir);
                presentation::operation_status(ui, &self.msg, true);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
            } else if self.status_error {
                presentation::notice(ui, "Unable to inspect Git", &self.msg, true);
            } else {
                presentation::notice(ui, "No changes loaded",
                    "Refresh to inspect the selected Git repository.", false);
            }
            return;
        }
        presentation::repository(ui, dir);
        let staged=self.staged_commit_eligible();
        if commit_ui::compose(ui,&mut self.commit_message,enabled,staged){self.ask_commit(dir);}
        let mut confirm = false;
        let mut cancel = false;
        if let Some(intent) = &self.confirmation {
            let palette = chrome::paint_palette(ui.ctx());
            egui::Frame::none().fill(palette.control).stroke(egui::Stroke::new(1., palette.control_edge))
                .rounding(4.).inner_margin(8.).outer_margin(egui::Margin {left:11., right:12., top:0., bottom:5.}).show(ui, |ui| {
                ui.label(RichText::new(format!("{} this file?", intent.action.label())).strong().color(palette.sidebar_fg));
                ui.label(intent.path.display().to_string());
                ui.small(format!("Repository: {}", intent.root.display()));
                ui.small(match intent.action {
                    Action::Stage => {
                        "Stage the saved file on disk, not unsaved editor text. No commit or push."
                    }
                    Action::Unstage => {
                        "Restore this index entry from HEAD. Keep the saved file unchanged."
                    }
                });
                ui.horizontal(|ui| {
                    confirm = ui
                        .button(format!("{} file", intent.action.label()))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        }
        if cancel {
            self.confirmation = None;
        } else if confirm {
            if let Err(e) = verify(dir) {
                self.confirmation = None;
                self.msg = e;
                return;
            }
            self.confirm();
        }
        if self.entries.is_empty() && self.pending.is_none() {
            presentation::notice(ui, "No changes",
                "The last Git status scan found no changed files.", false);
        }
        // The status groups and badges already show counts, so avoid
        // duplicating successful scan text in a second generic label.
        if !self.msg.ends_with(" changed paths") {
            presentation::operation_status(ui, &self.msg, self.pending.is_some());
        }
        let mut req = None;
        let mut intent = None;
        let mut toggle = None;
        let action_enabled = self.pending.is_none() && self.confirmation.is_none() && !self.modal_open();
        egui::ScrollArea::vertical().id_salt("scm-change-tree").show_rows(
            ui, presentation::ROW_HEIGHT, self.rows.len(), |ui, visible| {
                for &row in &self.rows[visible] {
                    match row {
                        StatusRow::Header(side, count) => {
                            if presentation::group_row(ui, side, count, self.collapsed[presentation::side_key(side)]) {
                                toggle = Some(side);
                            }
                        }
                        StatusRow::File(side, i) => {
                            let entry = &self.entries[i];
                            let action = match side {
                                DiffSide::Conflict => None,
                                DiffSide::Staged => Some(Action::Unstage),
                                DiffSide::Unstaged => Some(Action::Stage),
                            }.filter(|&a| can_mutate(entry, a) && unambiguous(dir));
                            let selected = self.selected_row.as_ref().is_some_and(|(path, selected_side)| {
                                path == &entry.path && *selected_side == side
                            });
                            let res = presentation::resource_row(ui, entry, side, action, action_enabled, selected);
                            if res.index {
                                if let Some(action) = action { intent = Some((entry.path.clone(), action)); }
                            } else if res.preview {
                                req = Some((entry.path.clone(), side));
                            }
                        }
                    }
                }
            },
        );
        if let Some(side) = toggle {
            let key = presentation::side_key(side);
            self.collapsed[key] = !self.collapsed[key];
            self.rows = status_rows(&self.entries, self.collapsed);
            ui.ctx().request_repaint();
        }
        if let Some((path, action)) = intent {
            self.ask(dir.to_owned(), path, action);
        } else if let Some(x) = req {
            if let Err(e) = verify(dir) {
                self.msg = e;
                return;
            }
            self.start(dir.to_owned(), Some(x))
        }
        if self.pending.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(60));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(index: Change, worktree: Change) -> StatusEntry {
        StatusEntry {
            path: PathBuf::from("src/one.rs"),
            index,
            worktree,
            original_path: None,
            conflict: None,
        }
    }

    #[test]
    fn merge_rows_are_unique_read_only_and_use_the_three_stage_preview() {
        let mut conflict = entry(Change::Unmerged, Change::Unmerged);
        conflict.conflict = Some(fe_scm::Conflict::DeletedByThem);
        let ordinary = entry(Change::Modified, Change::Modified);
        let rows = status_rows(&[conflict.clone(), ordinary], [false;3]);
        assert_eq!(rows, vec![
            StatusRow::Header(DiffSide::Conflict, 1), StatusRow::File(DiffSide::Conflict, 0),
            StatusRow::Header(DiffSide::Staged, 1), StatusRow::File(DiffSide::Staged, 1),
            StatusRow::Header(DiffSide::Unstaged, 1), StatusRow::File(DiffSide::Unstaged, 1),
        ]);
        assert!(!can_mutate(&conflict, Action::Stage));
        assert!(!can_mutate(&conflict, Action::Unstage));
        assert_eq!(conflict.xy(), ['U', 'D']);
        assert!(!status_rows(&[], [false;3]).iter().any(|r| matches!(r, StatusRow::Header(DiffSide::Conflict, _))));
    }

    #[test]
    fn actions_are_only_for_ordinary_changed_rows() {
        for (index, worktree) in [
            (Change::Modified, Change::Unchanged),
            (Change::Added, Change::Unchanged),
            (Change::Modified, Change::Modified),
        ] {
            assert!(can_mutate(&entry(index, worktree), Action::Unstage));
        }
        assert!(can_mutate(
            &entry(Change::Unchanged, Change::Untracked),
            Action::Stage
        ));
        assert!(can_mutate(
            &entry(Change::Unchanged, Change::Modified),
            Action::Stage
        ));
        for (index, worktree) in [
            (Change::Unmerged, Change::Unmerged),
            (Change::Unchanged, Change::Deleted),
            (Change::Deleted, Change::Unchanged),
            (Change::Modified, Change::TypeChanged),
            (Change::Renamed, Change::Modified),
            (Change::Unchanged, Change::Ignored),
        ] {
            assert!(!can_mutate(&entry(index, worktree), Action::Stage));
            assert!(!can_mutate(&entry(index, worktree), Action::Unstage));
        }
        let mut hidden = entry(Change::Unchanged, Change::Modified);
        hidden.path = PathBuf::from("weird\nname");
        assert!(!can_mutate(&hidden, Action::Stage));
    }

    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
        binding: ScopeBinding,
        repo: RepositoryIdentity,
    }
    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            std::fs::create_dir(root.join(".git")).unwrap();
            std::fs::write(root.join(".git/index"), b"synthetic sentinel").unwrap();
            std::fs::create_dir(root.join("src")).unwrap();
            std::fs::write(root.join("src/one.rs"), b"one").unwrap();
            let identity = RootIdentity::capture(&root).unwrap();
            let binding = ScopeBinding {
                root_id: None,
                identity,
            };
            let repo = RepositoryIdentity::capture(&root, identity).unwrap();
            Self {
                _temp: temp,
                root,
                binding,
                repo,
            }
        }
        fn scm(&self) -> Scm {
            let mut scm = Scm::default();
            scm.select_scope(Some(&self.root), Some(self.binding));
            scm.repo = Some(self.repo);
            scm.entries = vec![entry(Change::Unchanged, Change::Modified)];
            scm
        }
        fn finish(scm: &mut Scm) {
            let result = scm
                .pending
                .take()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            scm.apply_reply(result);
        }
    }
    #[test]
    fn native_panel_paints_the_merge_resource_once_and_skips_offscreen_rows() {
        let f = Fixture::new();
        let mut scm = f.scm();
        let mut conflict = entry(Change::Unmerged, Change::Unmerged);
        conflict.path = "merge.txt".into();
        conflict.conflict = Some(fe_scm::Conflict::BothModified);
        let mut entries = vec![conflict];
        entries.extend((0..2_000).map(|i| {
            let mut row = entry(Change::Unchanged, Change::Modified);
            row.path = format!("change-{i}.txt").into();
            row
        }));
        scm.set_entries(entries);
        let ctx = egui::Context::default();
        workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let out = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420., 420.))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                scm.show(ui, Some(&f.root), Some(f.binding), |_| Ok(()));
            });
        });
        fn labels(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|shape| labels(shape, out)),
                _ => {}
            }
        }
        let mut painted = Vec::new();
        for clipped in out.shapes { labels(&clipped.shape, &mut painted); }
        assert!(painted.iter().any(|t| t == "Merge Changes"), "{painted:?}");
        assert!(painted.iter().any(|t| t == "1"));
        assert_eq!(painted.iter().filter(|t| t.contains("merge.txt")).count(), 1);
        assert!(painted.iter().any(|t| t == "UU"));
        assert!(painted.iter().any(|t| t.contains("change-0.txt")));
        assert!(painted.iter().filter(|t| t.contains("change-")).count() < 24);
        assert!(scm.pending.is_none());
    }

    fn scm_frame(f: &Fixture, scm: &mut Scm, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
        ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420., 460.))),
            events,
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| scm.show(ui, Some(&f.root), Some(f.binding), |_| Ok(())));
        })
    }
    fn painted_center(output: &egui::FullOutput, value: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, value: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == value || (value == "one.rs" && t.galley.job.text.starts_with(value)) => Some(t.pos + t.galley.size() * 0.5),
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, value)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|s| find(&s.shape, value))
    }
    fn scm_click(f: &Fixture, scm: &mut Scm, ctx: &egui::Context, at: egui::Pos2) -> egui::FullOutput {
        for pressed in [true, false] {
            scm_frame(f, scm, ctx, vec![egui::Event::PointerMoved(at), egui::Event::PointerButton {
                pos: at, button: egui::PointerButton::Primary, pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        scm_frame(f, scm, ctx, vec![])
    }
    #[test]
    fn native_group_twistie_and_hover_stage_target_keep_the_exact_disposable_path() {
        let f = Fixture::new();
        let mut scm = f.scm();
        scm.set_entries(vec![entry(Change::Unchanged, Change::Modified)]);
        let ctx = egui::Context::default();
        workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let out = scm_frame(&f, &mut scm, &ctx, vec![]);
        assert!(painted_center(&out, "one.rs").is_some());
        // At rest the inline action is hidden, matching Code OSS.
        let plus = workbench_icons::glyph("add").unwrap().to_string();
        assert!(painted_center(&out, &plus).is_none());
        let header = painted_center(&out, "Changes").unwrap();
        let out = scm_click(&f, &mut scm, &ctx, header);
        assert!(scm.collapsed[presentation::side_key(DiffSide::Unstaged)]);
        assert!(painted_center(&out, "one.rs").is_none());
        assert!(scm.rows.contains(&StatusRow::Header(DiffSide::Unstaged,1)));
        // Reopen exactly the group via the same row position.
        let out = scm_click(&f, &mut scm, &ctx, header);
        let file = painted_center(&out, "one.rs").unwrap();
        let hover = scm_frame(&f, &mut scm, &ctx, vec![egui::Event::PointerMoved(file)]);
        let plus_at = painted_center(&hover, &plus).expect("hover action must be visible");
        scm_frame(&f, &mut scm, &ctx, vec![egui::Event::PointerMoved(plus_at)]);
        scm_click(&f, &mut scm, &ctx, plus_at);
        if scm.pending.is_some() { Fixture::finish(&mut scm); }
        let intent = scm.confirmation.as_ref().expect("stage row must request explicit confirmation");
        assert_eq!(intent.path, PathBuf::from("src/one.rs"));
        assert_eq!(intent.action, Action::Stage);
        assert_eq!(std::fs::read(f.root.join(".git/index")).unwrap(), b"synthetic sentinel");
        assert!(!f.root.join(".git/index.lock").exists());
    }

    struct MergeFixture{
        _temp:tempfile::TempDir,
        root:PathBuf,
        binding:ScopeBinding,
        original:String,
        index:Vec<u8>,
    }
    impl MergeFixture{
        fn new()->Self{
            let temp=tempfile::tempdir().unwrap();
            let root=temp.path().canonicalize().unwrap();
            let repo=git2::Repository::init(&root).unwrap();
            let mut index=repo.index().unwrap();
            let middle="common 1\ncommon 2\ncommon 3\ncommon 4\ncommon 5\ncommon 6\ncommon 7\n";
            let stages=[
                format!("start\nbase A\n{middle}base B\nend\n"),
                format!("start\ncurrent A\n{middle}current B\nend\n"),
                format!("start\nincoming A\n{middle}incoming B\nend\n"),
            ];
            let name="merge.txt";
            for (i,text) in stages.iter().enumerate(){
                index.add(&git2::IndexEntry{
                    ctime:git2::IndexTime::new(0,0),mtime:git2::IndexTime::new(0,0),dev:0,ino:0,
                    mode:0o100644,uid:0,gid:0,file_size:text.len() as u32,
                    id:repo.blob(text.as_bytes()).unwrap(),
                    flags:((i as u16+1)<<12)|name.len() as u16,flags_extended:0,path:name.as_bytes().to_vec(),
                }).unwrap();
            }
            index.write().unwrap();
            let original=format!("start\n<<<<<<< HEAD\ncurrent A\n=======\nincoming A\n>>>>>>> branch\n{middle}<<<<<<< ours\ncurrent B\n||||||| base\nbase B\n=======\nincoming B\n>>>>>>> theirs\nend\n");
            std::fs::write(root.join(name),&original).unwrap();
            let index=std::fs::read(root.join(".git/index")).unwrap();
            let binding=ScopeBinding{root_id:None,identity:RootIdentity::capture(&root).unwrap()};
            Self{_temp:temp,root,binding,original,index}
        }
        fn open(&self)->(Scm,Vec<model::Tab>){
            let tabs=vec![model::Tab::open(41,self.root.join("merge.txt")).unwrap()];
            let mut scm=Scm::default();
            scm.refresh(&self.root,Some(self.binding));
            Fixture::finish(&mut scm);
            scm.start(self.root.clone(),Some(("merge.txt".into(),DiffSide::Conflict)));
            Fixture::finish(&mut scm);
            assert!(scm.editor_open(),"{}",scm.msg);
            assert!(scm.merge.is_some());
            scm.sync_merge_buffer(&tabs);
            (scm,tabs)
        }
        fn unchanged(&self){
            assert_eq!(std::fs::read_to_string(self.root.join("merge.txt")).unwrap(),self.original);
            assert_eq!(std::fs::read(self.root.join(".git/index")).unwrap(),self.index);
            assert!(!self.root.join(".git/index.lock").exists());
        }
    }
    #[test]
    fn native_merge_editor_reviews_one_region_and_applies_one_undoable_buffer_edit(){
        let f=MergeFixture::new();
        let (mut scm,mut tabs)=f.open();
        let ctx=egui::Context::default();
        workbench_icons::install(&ctx,egui::FontDefinitions::default());
        chrome::store_palette(&ctx,theme_ui::ThemePicker::default().palette());
        let frame=|scm:&mut Scm,tabs:&mut Vec<model::Tab>,events|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1200.,900.))),
            events,..Default::default()
        },|ctx|{
            scm.show_patch(ctx,Some(&f.root),Some(f.binding));
            scm.sync_merge_buffer(tabs);
            scm.apply_approved_merge(tabs);
            egui::CentralPanel::default().show(ctx,|ui|{scm.show_editor(ui);});
        });
        let click=|scm:&mut Scm,tabs:&mut Vec<model::Tab>,out:&egui::FullOutput,label:&str|{
            let p=painted_center(out,label).unwrap_or_else(||panic!("missing {label}"));
            for pressed in [true,false]{
                frame(scm,tabs,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                    pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
            }
        };
        frame(&mut scm,&mut tabs,vec![]);
        let out=frame(&mut scm,&mut tabs,vec![]);
        for label in ["merge.txt (Merge Editor)","Current","Incoming","current A","incoming A"]{
            assert!(painted_center(&out,label).is_some(),"missing {label}");
        }
        click(&mut scm,&mut tabs,&out,"Review Both");
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        let intent=scm.merge_confirmation.as_ref().unwrap_or_else(||panic!("{}",scm.msg));
        assert_eq!(intent.selection.edit.replacement,"current A\nincoming A\n");
        assert!(!intent.selection.edit.expected.contains("current B"));
        let revision=tabs[0].model.doc.revision();
        assert_eq!(tabs[0].model.doc.to_string(),f.original);
        f.unchanged();
        frame(&mut scm,&mut tabs,vec![]);
        let out=frame(&mut scm,&mut tabs,vec![]);
        click(&mut scm,&mut tabs,&out,"Apply one conflict edit");
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        frame(&mut scm,&mut tabs,vec![]);
        assert!(tabs[0].model.doc.is_dirty(),"{}",scm.msg);
        assert_ne!(tabs[0].model.doc.revision(),revision);
        assert!(tabs[0].model.doc.to_string().starts_with("start\ncurrent A\nincoming A\n"));
        assert!(tabs[0].model.doc.to_string().contains("<<<<<<< ours\ncurrent B"));
        assert!(tabs[0].model.doc.undo());
        tabs[0].model.sync_small_mirror();
        assert_eq!(tabs[0].model.doc.to_string(),f.original);
        assert_eq!(tabs[0].model.doc.revision(),revision);
        assert!(!tabs[0].model.doc.is_dirty());
        assert!(!tabs[0].model.doc.can_undo());
        f.unchanged();
    }
    #[test]
    fn reviewed_merge_rejects_document_epoch_and_scope_changes_without_writes(){
        let f=MergeFixture::new();
        let (mut scm,mut tabs)=f.open();
        scm.review_merge(0,fe_scm::Choice::Current);
        Fixture::finish(&mut scm);
        assert!(scm.modal_open());
        scm.confirm_merge();
        Fixture::finish(&mut scm);
        assert!(scm.merge_approved.is_some());
        let revision=tabs[0].model.doc.revision();
        tabs[0].model.doc.replace_bytes(0..0,"ephemeral edit").unwrap();
        assert!(tabs[0].model.doc.undo());
        assert_eq!(tabs[0].model.doc.revision(),revision);
        assert_eq!(tabs[0].model.doc.to_string(),f.original);
        assert_eq!(scm.apply_approved_merge(&mut tabs),None);
        scm.sync_merge_buffer(&tabs);
        scm.review_merge(1,fe_scm::Choice::Incoming);
        Fixture::finish(&mut scm);
        assert!(scm.modal_open());
        scm.confirm_merge();
        Fixture::finish(&mut scm);
        assert!(scm.merge_approved.is_some());
        let other=Fixture::new();
        scm.select_scope(Some(&other.root),Some(other.binding));
        assert_eq!(scm.apply_approved_merge(&mut tabs),None);
        assert_eq!(tabs[0].model.doc.to_string(),f.original);
        f.unchanged();
    }

    #[test]
    fn active_read_only_diff_cannot_mutate_or_close_hidden_editable_source() {
        let tmp=tempfile::tempdir().unwrap();
        let root=tmp.path().canonicalize().unwrap();
        let file=root.join("source.txt");
        std::fs::write(&file,"keep this source\n").unwrap();
        let ctx=egui::Context::default();
        let mut app=App::new(&ctx,Some(root.clone()));
        app.open(file.clone());
        let idx=app.current.unwrap();
        let id=app.tabs[idx].id;
        let before=app.tabs[idx].model.doc.to_string();
        app.scm.select_scope(Some(&root),app.selected_root_binding);
        app.scm.patch_caption="source.txt (Working Tree)".into();
        app.scm.patch=Some(Preview::new("@@ -1 +1 @@\n-old\n+new\n".into(),PreviewKind::Unified));
        app.act(crate::Action::DeleteLines);
        assert_eq!(app.tabs[idx].model.doc.to_string(),before);
        assert!(app.status.contains("read-only"),"{}",app.status);
        let _=ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),
            events:vec![egui::Event::Text("hidden target must not receive text".into()),
                egui::Event::Paste("nor paste".into())],..Default::default()
        },|ctx|app.draw(ctx));
        assert!(app.scm.editor_open());
        assert_eq!(app.tabs[idx].model.doc.to_string(),before);
        assert!(!app.tabs[idx].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(),before);
        app.act(crate::Action::Close);
        assert!(!app.scm.editor_open());
        assert_eq!(app.current,Some(idx));
        assert_eq!(app.tabs[idx].id,id);
        assert_eq!(app.tabs[idx].model.doc.to_string(),before);
    }

    #[test]
    fn connected_auxiliary_diff_editor_paints_real_split_rows_and_inline_toggle_and_closes() {
        let mut scm=Scm{
            patch_caption:"file.txt (Working Tree)".into(),
            patch:Some(Preview::new("diff --git a/file b/file\n@@ -9 +20 @@\n-old code\n+new code\n".into(),PreviewKind::Unified)),
            ..Default::default()
        };
        let ctx=egui::Context::default();
        workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let palette=theme_ui::ThemePicker::default().palette();
        chrome::store_palette(&ctx,palette);
        let frame=|scm:&mut Scm,events|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(960.,630.))),
            events,..Default::default()
        },|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{scm.show_editor(ui);});
        });
        let output=frame(&mut scm,vec![]);
        assert!(painted_center(&output,"file.txt (Working Tree)").is_some());
        assert!(painted_center(&output,"Original").is_some());
        assert!(painted_center(&output,"Modified").is_some());
        let old=painted_center(&output,"old code").unwrap();
        let new=painted_center(&output,"new code").unwrap();
        assert!(new.x>old.x+150.);
        assert!((old.y-new.y).abs()<2.);
        assert!(painted_center(&output,"9").is_some());
        assert!(painted_center(&output,"20").is_some());
        fn fills(shape:&egui::Shape,color:egui::Color32)->bool{
            match shape{egui::Shape::Rect(r)=>r.fill==color,egui::Shape::Vec(v)=>v.iter().any(|s|fills(s,color)),_=>false}
        }
        assert!(output.shapes.iter().any(|s|fills(&s.shape,palette.diff_added_line)));
        assert!(output.shapes.iter().any(|s|fills(&s.shape,palette.diff_removed_line)));
        let click=|scm:&mut Scm,at:egui::Pos2|{
            for pressed in [true,false]{
                frame(scm,vec![egui::Event::PointerMoved(at),egui::Event::PointerButton{
                    pos:at,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
            }
            frame(scm,vec![])
        };
        let toggle=painted_center(&output,"Inline").unwrap();
        let inline=click(&mut scm,toggle);
        assert!(scm.editor_open());
        assert!(!scm.patch.as_ref().unwrap().is_split());
        assert!(painted_center(&inline,"Original").is_none());
        assert!(painted_center(&inline,"-old code").is_some());
        assert!(painted_center(&inline,"+new code").is_some());
        let close=painted_center(&inline,&workbench_icons::glyph("close").unwrap().to_string()).unwrap();
        click(&mut scm,close);
        assert!(!scm.editor_open());
    }

    #[test]
    fn native_commit_message_review_cancel_and_confirm_use_exact_disposable_staged_tree(){
        let temp=tempfile::tempdir().unwrap();
        let root=temp.path().canonicalize().unwrap();
        let repo=git2::Repository::init(&root).unwrap();
        let mut cfg=repo.config().unwrap();
        cfg.set_str("user.name","Native Commit Fixture").unwrap();
        cfg.set_str("user.email","fixture@example.invalid").unwrap();
        let path=root.join("file.txt");
        std::fs::write(&path,b"base\n").unwrap();
        let mut index=repo.index().unwrap();
        index.add_path(Path::new("file.txt")).unwrap();index.write().unwrap();
        let tree=repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig=git2::Signature::now("Native Commit Fixture","fixture@example.invalid").unwrap();
        let parent=repo.commit(Some("HEAD"),&sig,&sig,"baseline",&tree,&[]).unwrap();
        std::fs::write(&path,b"staged only\n").unwrap();
        index.add_path(Path::new("file.txt")).unwrap();index.write().unwrap();
        drop(index);
        std::fs::write(&path,b"later working text\n").unwrap();
        let before=std::fs::read(root.join(".git/index")).unwrap();
        let binding=ScopeBinding{root_id:None,identity:RootIdentity::capture(&root).unwrap()};
        let mut scm=Scm::default();
        scm.refresh(&root,Some(binding));Fixture::finish(&mut scm);
        let ctx=egui::Context::default();
        workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let frame=|scm:&mut Scm,events|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1000.,800.))),
            events,..Default::default()
        },|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|scm.show(ui,Some(&root),Some(binding),|_|Ok(())));
            scm.show_patch(ctx,Some(&root),Some(binding));
        });
        let click=|scm:&mut Scm,out:&egui::FullOutput,label:&str|{
            let p=painted_center(out,label).unwrap_or_else(||panic!("missing {label}"));
            for pressed in [true,false]{
                frame(scm,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                    pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
            }
        };
        let out=frame(&mut scm,vec![]);
        click(&mut scm,&out,"Message");
        let out=frame(&mut scm,vec![egui::Event::Text("Native reviewed message".into())]);
        assert_eq!(scm.commit_message,"Native reviewed message");
        click(&mut scm,&out,"Review Commit");
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        let intent=scm.commit_confirmation.as_ref().unwrap_or_else(||panic!("{}",scm.msg));
        assert_eq!(intent.review.message,"Native reviewed message\n");
        assert_eq!(intent.review.files[0].path,"file.txt");
        assert_eq!(intent.review.author_name,"Native Commit Fixture");
        assert_eq!(repo.head().unwrap().target(),Some(parent));
        assert_eq!(std::fs::read(root.join(".git/index")).unwrap(),before);
        frame(&mut scm,vec![]);
        let out=frame(&mut scm,vec![]);
        click(&mut scm,&out,"Cancel");
        assert!(!scm.modal_open());
        assert_eq!(repo.head().unwrap().target(),Some(parent));
        let out=frame(&mut scm,vec![]);
        click(&mut scm,&out,"Review Commit");
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        assert!(scm.modal_open(),"{}",scm.msg);
        frame(&mut scm,vec![]);
        let out=frame(&mut scm,vec![]);
        click(&mut scm,&out,"Create local commit");
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        assert!(scm.msg.starts_with("Committed "),"{}",scm.msg);
        let fresh=git2::Repository::open(&root).unwrap();
        let commit=fresh.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(commit.parent_id(0).unwrap(),parent);
        assert_eq!(commit.message().unwrap(),"Native reviewed message\n");
        let blob=fresh.find_blob(commit.tree().unwrap().get_path(Path::new("file.txt")).unwrap().id()).unwrap();
        assert_eq!(blob.content(),b"staged only\n");
        assert_eq!(std::fs::read(path).unwrap(),b"later working text\n");
        assert_eq!(std::fs::read(root.join(".git/index")).unwrap(),before);
        assert!(scm.commit_message.is_empty());
        assert!(!root.join(".git/index.lock").exists());
        assert!(!root.join(".git/HEAD.lock").exists());
    }

    #[test]
    fn native_review_and_confirm_stages_only_one_hunk_in_an_actual_disposable_repository() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let repo = git2::Repository::init(&root).unwrap();
        let file = root.join("file.txt");
        let base = (0..50).map(|i|format!("line {i}\n")).collect::<String>();
        let first = base.replace("line 4\n","FIRST NATIVE HUNK\n");
        let both = first.replace("line 42\n","SECOND NATIVE HUNK\n");
        std::fs::write(&file,&base).unwrap();
        let mut index=repo.index().unwrap();
        index.add_path(Path::new("file.txt")).unwrap();
        index.write().unwrap();
        let tree=repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig=git2::Signature::now("Fe Native Fixture","fixture@example.invalid").unwrap();
        let head=repo.commit(Some("HEAD"),&sig,&sig,"fixture",&tree,&[]).unwrap();
        drop(index);
        std::fs::write(&file,&both).unwrap();
        let before=std::fs::read(root.join(".git/index")).unwrap();
        let binding=ScopeBinding{root_id:None,identity:RootIdentity::capture(&root).unwrap()};
        let mut scm=Scm::default();
        scm.refresh(&root,Some(binding));
        Fixture::finish(&mut scm);
        scm.start(root.clone(),Some(("file.txt".into(),DiffSide::Unstaged)));
        Fixture::finish(&mut scm);
        assert!(scm.patch_source.as_ref().is_some_and(|s|scm.valid_hunk_source(s)));
        let ctx=egui::Context::default();
        workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let frame=|scm:&mut Scm, events| ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1200.,900.))),
            events,..Default::default()
        },|ctx| {
            scm.show_patch(ctx,Some(&root),Some(binding));
            egui::CentralPanel::default().show(ctx,|ui| {scm.show_editor(ui);});
        });
        frame(&mut scm,vec![]);
        let out=frame(&mut scm,vec![]);
        let p=painted_center(&out,"Review stage hunk 1").expect("review action must be rendered");
        for pressed in [true,false] {
            frame(&mut scm,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
        }
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        let intent=scm.hunk_confirmation.as_ref().unwrap_or_else(||panic!("{}",scm.msg));
        assert!(intent.review.preview.contains("FIRST NATIVE HUNK"));
        assert!(!intent.review.preview.contains("SECOND NATIVE HUNK"));
        assert_eq!(std::fs::read(root.join(".git/index")).unwrap(),before);
        assert!(!root.join(".git/index.lock").exists());
        frame(&mut scm,vec![]);
        let out=frame(&mut scm,vec![]);
        let p=painted_center(&out,"Stage this hunk").expect("final explicit confirmation action");
        for pressed in [true,false] {
            frame(&mut scm,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
        }
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        assert!(scm.msg.starts_with("Staged one hunk"),"{}",scm.msg);
        let fresh_repo=git2::Repository::open(&root).unwrap();
        let index=fresh_repo.index().unwrap();
        let staged=index.get_path(Path::new("file.txt"),0).unwrap();
        assert_eq!(fresh_repo.find_blob(staged.id).unwrap().content(),first.as_bytes());
        assert_eq!(std::fs::read(&file).unwrap(),both.as_bytes());
        assert_eq!(repo.head().unwrap().target(),Some(head));
        assert!(!root.join(".git/index.lock").exists());
        drop(index);
        scm.start(root.clone(),Some(("file.txt".into(),DiffSide::Staged)));
        Fixture::finish(&mut scm);
        assert!(scm.patch_source.as_ref().is_some_and(|s|s.side==fe_scm_write::HunkSide::Staged && scm.valid_hunk_source(s)));
        frame(&mut scm,vec![]);
        let out=frame(&mut scm,vec![]);
        let p=painted_center(&out,"Review unstage hunk 1").expect("staged diff's actual unstage action");
        for pressed in [true,false] {
            frame(&mut scm,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
        }
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        assert_eq!(scm.hunk_confirmation.as_ref().unwrap_or_else(||panic!("{}",scm.msg)).review.side,fe_scm_write::HunkSide::Staged);
        let still_staged=git2::Repository::open(&root).unwrap().index().unwrap().get_path(Path::new("file.txt"),0).unwrap().id;
        assert_eq!(still_staged,staged.id);
        frame(&mut scm,vec![]);
        let out=frame(&mut scm,vec![]);
        let p=painted_center(&out,"Unstage this hunk").expect("final explicit reversal confirmation");
        for pressed in [true,false] {
            frame(&mut scm,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
        }
        if scm.pending.is_some(){Fixture::finish(&mut scm);}
        assert!(scm.msg.starts_with("Unstaged one hunk"),"{}",scm.msg);
        let fresh=git2::Repository::open(&root).unwrap();
        let index=fresh.index().unwrap();
        assert_eq!(fresh.find_blob(index.get_path(Path::new("file.txt"),0).unwrap().id).unwrap().content(),base.as_bytes());
        assert_eq!(std::fs::read(&file).unwrap(),both.as_bytes());
        assert_eq!(fresh.head().unwrap().target(),Some(head));
        assert!(!root.join(".git/index.lock").exists());

    }

    #[test]
    fn patch_window_observes_scope_change_even_without_sidebar_frames() {
        let f = Fixture::new();
        let other = Fixture::new();
        let mut scm = f.scm();
        scm.set_entries(vec![entry(Change::Unchanged, Change::Modified)]);
        let source = HunkSource {
            root:f.root.clone(), path:"src/one.rs".into(),side:fe_scm_write::HunkSide::Unstaged,
            context:ReadContext{binding:f.binding,repo:f.repo},
        };
        scm.patch = Some(Preview::new("@@ -1 +1 @@\n-before\n+after\n".into(),PreviewKind::Unified));
        scm.patch_source = Some(source.clone());
        assert!(scm.valid_hunk_source(&source));
        let ctx = egui::Context::default();
        let out = ctx.run(egui::RawInput::default(),|ctx| {
            scm.show_patch(ctx,Some(&other.root),Some(other.binding));
        });
        assert!(scm.patch.is_none());
        assert!(scm.patch_source.is_none());
        assert!(!scm.valid_hunk_source(&source));
        assert!(painted_center(&out,"Review stage hunk 1").is_none());
        assert_eq!(std::fs::read(f.root.join(".git/index")).unwrap(),b"synthetic sentinel");
    }

    #[test]
    fn status_failure_is_not_painted_as_a_clean_repository() {
        let f = Fixture::new();
        let mut scm = f.scm();
        scm.set_entries(vec![]);
        scm.status_ready = false;
        scm.status_error = true;
        scm.msg = "Git inspection failed".into();
        let ctx = egui::Context::default();
        workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let out = scm_frame(&f, &mut scm, &ctx, vec![]);
        assert!(painted_center(&out, "Unable to inspect Git").is_some());
        assert!(painted_center(&out, "Git inspection failed").is_some());
        assert!(painted_center(&out, "No changes").is_none());
        assert!(painted_center(&out, "Staged Changes").is_none());
    }

    #[test]
    fn history_worker_handles_an_unborn_branch_and_clears_on_scope_change() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let git = root.join(".git");
        std::fs::create_dir_all(git.join("objects")).unwrap();
        std::fs::create_dir_all(git.join("refs/heads")).unwrap();
        std::fs::write(git.join("HEAD"), b"ref: refs/heads/main\n").unwrap();
        let mut scm = Scm::default();
        scm.select_scope(Some(&root), None);
        scm.start_history(&root, Movement::Head);
        Fixture::finish(&mut scm);
        assert!(scm.history.page.as_ref().unwrap().entries.is_empty());
        assert!(scm.repo.is_some());
        scm.start_history(&root, Movement::Older);
        assert!(scm.pending.is_none());
        assert!(!git.join("index").exists());
        assert!(!git.join("index.lock").exists());
        scm.select_scope(None, None);
        assert!(scm.history.page.is_none());
    }

    #[test]
    fn confirmation_is_bound_to_exact_scope_and_selected_status_row() {
        let f = Fixture::new();
        let mut scm = f.scm();
        assert!(!scm.ask(f.root.clone(), PathBuf::from("src/two.rs"), Action::Stage));
        assert!(scm.ask(f.root.clone(), PathBuf::from("src/one.rs"), Action::Stage));
        assert!(scm.confirmation.is_none());
        Fixture::finish(&mut scm);
        let confirm = scm.confirmation.as_ref().unwrap();
        assert_eq!(confirm.path, PathBuf::from("src/one.rs"));
        assert!(confirm.target.is_some());
        assert_eq!(
            std::fs::read(f.root.join(".git/index")).unwrap(),
            b"synthetic sentinel"
        );
        assert!(!f.root.join(".git/index.lock").exists());
        let another = Fixture::new();
        scm.select_scope(Some(&another.root), Some(another.binding));
        assert!(scm.confirmation.is_none());
        assert!(scm.entries.is_empty());
        assert!(!scm.ask(f.root, PathBuf::from("src/one.rs"), Action::Stage));
    }

    #[test]
    fn confirmation_refuses_stale_row_and_surfaces_backend_failure() {
        let f = Fixture::new();
        let mut scm = f.scm();
        assert!(scm.ask(f.root.clone(), PathBuf::from("src/one.rs"), Action::Stage));
        Fixture::finish(&mut scm);
        scm.entries.clear();
        scm.confirm();
        assert!(scm.pending.is_none());
        assert!(scm.msg.contains("changed"));
        scm.entries = vec![entry(Change::Unchanged, Change::Modified)];
        assert!(scm.ask(f.root.clone(), PathBuf::from("src/one.rs"), Action::Stage));
        Fixture::finish(&mut scm);
        // Empty synthetic .git has only sentinel index, not a Git repo;
        // real backend error must surface only after final confirmation.
        scm.confirm();
        Fixture::finish(&mut scm);
        assert!(
            scm.msg.contains("Stage failed for src/one.rs"),
            "{}",
            scm.msg
        );
        assert_eq!(
            std::fs::read(f.root.join(".git/index")).unwrap(),
            b"synthetic sentinel"
        );
        assert!(!f.root.join(".git/index.lock").exists());
    }

    #[test]
    fn confirmed_worker_refuses_replacement_root_without_index_change() {
        let f = Fixture::new();
        let mut scm = f.scm();
        assert!(scm.ask(f.root.clone(), PathBuf::from("src/one.rs"), Action::Stage));
        Fixture::finish(&mut scm);
        let replacement = Fixture::new();
        let parked = tempfile::tempdir().unwrap();
        let old = parked.path().join("old");
        std::fs::rename(&f.root, &old).unwrap();
        std::fs::rename(&replacement.root, &f.root).unwrap();
        scm.confirm();
        Fixture::finish(&mut scm);
        assert!(scm.msg.contains("workspace changed"), "{}", scm.msg);
        assert_eq!(
            std::fs::read(f.root.join(".git/index")).unwrap(),
            b"synthetic sentinel"
        );
        assert_eq!(
            std::fs::read(old.join(".git/index")).unwrap(),
            b"synthetic sentinel"
        );
        assert!(!f.root.join(".git/index.lock").exists());
        assert!(!old.join(".git/index.lock").exists());
    }

    #[test]
    fn selected_file_substitution_before_final_confirmation_is_refused() {
        let f = Fixture::new();
        let mut scm = f.scm();
        assert!(scm.ask(f.root.clone(), PathBuf::from("src/one.rs"), Action::Stage));
        Fixture::finish(&mut scm);
        std::fs::rename(f.root.join("src/one.rs"), f.root.join("src/old.rs")).unwrap();
        std::fs::write(f.root.join("src/one.rs"), b"replacement").unwrap();
        scm.confirm();
        Fixture::finish(&mut scm);
        assert!(scm.msg.contains("changed during the action"), "{}", scm.msg);
        assert_eq!(
            std::fs::read(f.root.join(".git/index")).unwrap(),
            b"synthetic sentinel"
        );
        assert!(!f.root.join(".git/index.lock").exists());
    }

    #[test]
    fn multiroot_binding_disables_all_git_reads_and_mutations() {
        let f = Fixture::new();
        let draft = fe_multiroot::WorkspaceDraft::parse(
            &f.root.join("test.code-workspace"),
            r#"{"folders":[{"path":"."}]}"#,
        )
        .unwrap();
        let approved = draft.activate(&[draft.candidates()[0].id()]).unwrap();
        let chosen = &approved.roots()[0];
        let binding = ScopeBinding {
            root_id: Some(chosen.id()),
            identity: RootIdentity {
                device: chosen.identity().device,
                inode: chosen.identity().inode,
            },
        };
        let mut scm = f.scm();
        scm.refresh(&f.root, Some(binding));
        assert!(scm.pending.is_none());
        assert!(scm.entries.is_empty());
        assert!(scm.msg.contains("temporarily unavailable"));
        assert!(!scm.ask(f.root.clone(), PathBuf::from("src/one.rs"), Action::Stage));
        scm.start(
            f.root.clone(),
            Some((PathBuf::from("src/one.rs"), DiffSide::Unstaged)),
        );
        assert!(scm.pending.is_none());
        let c = egui::Context::default();
        workbench_icons::install(&c, egui::FontDefinitions::default());
        let _ = c.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                scm.show(ui, Some(&f.root), Some(binding), |_| {
                    panic!("disabled SCM must not run path operations")
                })
            });
        });
        assert!(scm.pending.is_none());
        assert_eq!(
            std::fs::read(f.root.join(".git/index")).unwrap(),
            b"synthetic sentinel"
        );
    }
}
