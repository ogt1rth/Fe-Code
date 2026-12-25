//! Native terminal panel. This module never opens a shell on construction,
//! workspace changes, timers, or output events. An explicit ordinary default
//! terminal action starts a validated native login shell; alternate profiles
//! and untrusted directory hints require their separate review.
mod task_picker;
mod input;
mod split_layout;
mod render;
mod mouse;
mod contrast;
#[cfg(all(test,unix))]
mod history_copy_tests;
use input::Input;
#[cfg(test)]
use input::{keyboard, shell_editing_key};
use eframe::egui::{
    self, Align2, FontId, Id, Sense, Vec2,
};
use fe_terminal::{
    LaunchConsent, PastePlan, SessionStatus, TerminalId, TerminalSession, TerminalSize, TerminalTabs,
    MAX_COLS, MAX_ROWS, MAX_TERMINAL_TABS, ShellLaunch, ShellMode, ShellKind, ShellProfiles, TerminalGroupId,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const REPAINT: Duration = Duration::from_millis(34);
const BACKGROUND_REPAINT: Duration = Duration::from_millis(150);
#[cfg(test)]
use eframe::egui::{Key, Modifiers};
#[cfg(test)]
use fe_terminal::TerminalKey;
fn input_id(id:TerminalId) -> Id { Id::new(("fe-code-native-terminal-input",id.number())) }

/// Independent test panels share the production-wide eight-child PTY budget.
/// Match fe-terminal's own fixture-scenario serialization at this binary's
/// process boundary. Hold the guard through all launches, assertions and reaps
/// in one scenario (not each session); split tests must still run real
/// concurrent shells against the unchanged production limit.
#[cfg(test)]
pub(crate) fn pty_fixture_guard() -> std::sync::MutexGuard<'static, ()> {
    static SCENARIO: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SCENARIO.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[derive(Default)]
pub struct TerminalPanel {
    tabs: TerminalTabs,
    pending: Option<PathBuf>,
    pending_split: Option<TerminalId>,
    pending_cwd_hint: Option<PathBuf>,
    pending_cwd_reported: bool,
    use_cwd_hint: bool,
    stopping: Option<TerminalId>,
    message: String,
    focus_requested: bool,
    toggle_requested: bool,
    last_poll: Option<Instant>,
    tasks: task_picker::TaskPicker,
    profile_scope: Option<std::sync::Arc<fe_workspace::Workspace>>,
    standalone_scope: Option<std::sync::Arc<fe_workspace::Workspace>>,
    profiles: Option<ShellProfiles>,
    profile_choice: Option<usize>,
    profile_mode: ShellMode,
    profile_integration: bool,
    profile_review: Option<ShellLaunch>,
    profile_attempted: bool,
    selection: input::SelectionState,
    select_all_requested: Option<TerminalId>,
    mouse: mouse::MouseState,
    contrast: contrast::ContrastCache,
    paste_review: Option<input::PendingPaste>,
    split_layouts: std::collections::BTreeMap<TerminalGroupId, split_layout::SplitLayout>,
    last_rendered_active: Option<TerminalId>,
    #[cfg(test)]
    disposable_default_home: Option<PathBuf>,
}
impl TerminalPanel {
    pub fn sync_task_scope(&mut self, root: Option<&std::sync::Arc<fe_workspace::Workspace>>) {
        self.tasks.sync_scope(root);
        let same = match (&self.profile_scope,root) {
            (None,None)=>true,
            (Some(a),Some(b))=>std::sync::Arc::ptr_eq(a,b),
            _=>false,
        };
        if !same {
            self.cancel_pending_start();
            self.standalone_scope=None;
            self.profile_scope=root.cloned();
        }
    }
    pub fn request_tasks(&mut self) {
        self.cancel_pending_start();
        self.stopping = None;
        self.tasks.open();
    }

    pub fn request_rerun_task(&mut self) {
        self.cancel_pending_start();
        self.stopping = None;
        self.tasks.request_rerun();
    }

    /// Workbench Terminal: Select All command. Bound to the exact active
    /// instance; the next paint selects its live retained buffer and focuses
    /// the pane without letting the command palette's key batch reach a PTY.
    /// Exact focused-shell Ctrl+backquote intent. Workbench consumes this
    /// once after the Terminal panel draw; the PTY is never stopped/changed.
    pub fn take_toggle_request(&mut self)->bool{std::mem::take(&mut self.toggle_requested)}
    #[cfg(target_os="macos")]
    pub(crate) fn has_active_for_menu(&self)->bool{self.tabs.active_id().is_some()&&self.pending.is_none()&&self.stopping.is_none()&&!self.tasks.is_open()}
    #[cfg(target_os="macos")]
    pub(crate) fn can_split_for_menu(&self)->bool{
        self.has_active_for_menu()&&!self.tasks.starting()&&self.tabs.active_id().is_some_and(|id|self.tabs.can_split(id)&&self.tabs.by_id(id).is_some_and(|tab|self.launch_scope().is_some_and(|root|root.root()==tab.workspace_directory())))
    }
    #[cfg(target_os="macos")]
    pub(crate) fn can_rerun_for_menu(&self)->bool{self.tasks.can_rerun()}

    pub fn request_select_all(&mut self) {
        self.select_all_requested=self.tabs.active_id();
        if self.select_all_requested.is_some(){self.focus_requested=true;}
    }

    /// Native frame/command fixtures never launch the real account login
    /// profile. They use a separately selected disposable clean Bash HOME.
    #[cfg(test)]
    pub(crate) fn set_disposable_default_home(&mut self,home:&Path){self.disposable_default_home=Some(home.to_owned());}

    /// Reap every real disposable child before releasing its scenario guard.
    /// Production never waits here; it continues to use background PTY workers.
    #[cfg(test)]
    pub(crate) fn finish_fixture_sessions(&mut self) {
        let ids: Vec<_> = self.tabs.all().iter().map(|tab| tab.id()).collect();
        for id in ids {
            let session = self.tabs.session_mut(id).expect("owned fixture session");
            if session.status().is_running() { session.close(); }
        }
        let deadline = Instant::now() + Duration::from_secs(12);
        while self.tabs.live_count() != 0 {
            self.tabs.poll();
            assert!(Instant::now() < deadline, "fixture PTY child did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(test)]
    pub(crate) fn has_session(&self) -> bool {
        !self.tabs.all().is_empty()
    }
    #[cfg(target_os="macos")]
    pub(crate) fn menu_blocks_actions(&self)->bool {
        self.pending.is_some() || self.stopping.is_some() || self.tasks.is_open() ||
            self.tasks.starting() || self.paste_review.is_some()
    }
    pub fn focused(&self, ctx: &egui::Context) -> bool {
        self.pending.is_none()
            && self.stopping.is_none()
            && !self.tasks.is_open()
            && self.paste_review.is_none()
            && self.tabs.active_id().is_some_and(|id|ctx.memory(|m|m.has_focus(input_id(id))))
    }
    pub fn blur(&mut self, ctx: &egui::Context) {
        ctx.memory_mut(|m|for tab in self.tabs.all(){m.surrender_focus(input_id(tab.id()));});
        self.focus_requested = false;
        self.toggle_requested=false;
        self.cancel_pending_start();
        self.stopping = None;
        self.selection.clear();
        self.select_all_requested=None;
        self.mouse.clear();
        self.paste_review = None;
    }
    pub fn cancel_pending_start(&mut self) {
        self.pending = None;
        self.pending_split=None;
        self.pending_cwd_hint=None;
        self.pending_cwd_reported=false;
        self.use_cwd_hint=false;
        self.profile_review=None;
        self.profile_attempted=false;
    }
    fn launch_scope(&self)->Option<&std::sync::Arc<fe_workspace::Workspace>>{
        self.profile_scope.as_ref().or(self.standalone_scope.as_ref())
    }
    /// A deliberate no-folder terminal action uses validated HOME solely as
    /// the terminal's own scope. It does not open an editor workspace or
    /// grant task/debug/project discovery, and this is never called on render.
    fn no_folder_scope(&mut self)->Result<PathBuf,fe_terminal::Error>{
        if self.profile_scope.is_some(){return Err(fe_terminal::Error::InvalidDirectory);}
        #[cfg(test)]
        let home=self.disposable_default_home.clone().ok_or(fe_terminal::Error::InvalidDirectory)?;
        #[cfg(not(test))]
        let home=ShellLaunch::account_home_directory()?;
        let opened=std::sync::Arc::new(fe_workspace::Workspace::open(&home).map_err(|e|fe_terminal::Error::System(e.to_string()))?);
        if let Some(previous)=self.standalone_scope.as_ref().filter(|previous|previous.root()==opened.root()&&previous.root_identity().ok()==opened.root_identity().ok()) {
            return Ok(previous.root().to_owned());
        }
        let path=opened.root().to_owned();self.standalone_scope=Some(opened);Ok(path)
    }
    pub fn request_profile(&mut self, workspace: Option<&Path>) {
        if self.tasks.starting() { self.message = "Wait for the reviewed task start.".into(); return; }
        if self.tasks.is_open() { self.tasks.close(); }
        self.stopping = None;
        if !self.tabs.has_room() {
            self.cancel_pending_start();
            self.message = format!("At most {MAX_TERMINAL_TABS} tabs. Dismiss a finished terminal first.");
            return;
        }
        self.cancel_pending_start();
        self.pending = if let Some(workspace)=workspace {Some(workspace.to_owned())}else{
            match self.no_folder_scope(){Ok(home)=>Some(home),Err(e)=>{self.message=format!("Cannot start terminal in account HOME: {e}");None}}
        };
        if self.pending.is_some() {
            let profiles=ShellProfiles::discover();
            self.profile_choice=profiles.default_index();
            self.profiles=Some(profiles);
            self.profile_mode=ShellMode::Login;
            self.profile_integration=false;
            self.message.clear();
        }
    }
    /// The ordinary New Terminal action itself is explicit user permission
    /// for the fixed validated default login shell, not a second modal.
    pub fn request_start(&mut self,workspace:Option<&Path>){
        self.request_profile(workspace);
        self.try_default_start();
    }
    /// Called only by a deliberate Terminal tab/open action, never from
    /// panel rendering, startup, or workspace synchronization.
    pub fn ensure_default_started(&mut self,workspace:Option<&Path>){
        if self.pending.is_some()||self.stopping.is_some()||self.tasks.is_open()||self.tasks.starting()||self.paste_review.is_some(){return;}
        if self.tabs.active_id().is_some(){self.focus_requested=true;}
        else if self.tabs.all().is_empty(){self.request_start(workspace);}
    }
    fn default_plan(&self,root:std::sync::Arc<fe_workspace::Workspace>,cwd:Option<&Path>)->Option<Result<ShellLaunch,fe_terminal::Error>> {
        let catalog=self.profiles.as_ref()?;
        #[cfg(test)]
        {
            // No real account shell/profile starts during tests, even if a
            // fixture accidentally requests an ordinary terminal action.
            let home=self.disposable_default_home.as_ref()?;
            let bash=catalog.all().iter().find(|p|p.kind()==ShellKind::Bash&&p.conventional_default())?;
            if cwd.is_some_and(|path|path!=root.root()){return Some(Err(fe_terminal::Error::InvalidDirectory));}
            Some(ShellLaunch::review_disposable_home(bash,root,home))
        }
        #[cfg(not(test))]
        {Some(ShellLaunch::review_default(catalog.direct_default()?,root,cwd))}
    }
    fn try_default_start(&mut self){
        if self.tasks.starting()||!self.tabs.has_room(){return;}
        // Scope is synchronized by the explicit workbench action. The plan
        // and PTY spawn independently recheck the held root/executable/HOME.
        let (Some(path),Some(root))=(self.pending.as_deref(),self.launch_scope().cloned())else{return;};
        if path!=root.root(){return;}
        let anchor=self.pending_split;
        // A terminal's OSC-reported cwd is not authority, and an explicitly
        // selected alternate profile never becomes the automatic default.
        if anchor.is_some()&&self.pending_cwd_reported{return;}
        let cwd=if anchor.is_some()&&self.use_cwd_hint{self.pending_cwd_hint.as_deref()}else{None};
        let Some(plan)=self.default_plan(root,cwd)else{return;};
        let plan=match plan {
            Ok(plan)=>plan,
            Err(e)=>{self.profile_attempted=true;self.message=e.to_string();return;}
        };
        if let Some(anchor)=anchor {
            if self.tabs.by_id(anchor).is_none_or(|tab|tab.session().integration().is_some()||tab.profile().is_some_and(|(kind,mode,executable)|
                kind!=plan.profile().kind()||mode!=plan.mode()||executable!=plan.profile().executable())) {return;}
        }
        // Exact explicit default click/shortcut or split action; there is
        // no route here from constructing, polling or showing the workbench.
        let result=if let Some(anchor)=anchor{
            self.tabs.split_profile(anchor,plan,TerminalSize::default(),LaunchConsent::Confirmed)
        }else{self.tabs.start_profile(plan,TerminalSize::default(),LaunchConsent::Confirmed)};
        self.cancel_pending_start();
        match result {
            Ok(_)=>{self.message.clear();self.focus_requested=true;self.last_poll=None;}
            Err(e)=>self.message=e.to_string(),
        }
    }
    pub fn request_split(&mut self,workspace:Option<&Path>){
        if self.tasks.starting(){self.message="Wait for the reviewed task start.".into();return;}
        let Some(anchor)=self.tabs.active_id() else { self.message="Open a terminal before splitting.".into();return; };
        self.request_profile(workspace);
        let Some(path)=self.pending.as_deref()else{return;};
        if !self.tabs.can_split(anchor) || self.tabs.by_id(anchor).is_none_or(|t|t.workspace_directory()!=path) {
            self.cancel_pending_start();self.message="Split requires the selected terminal's original approved folder and a free pane.".into();return;
        }
        let tab=self.tabs.by_id(anchor).expect("selected terminal");
        let inherited=tab.profile().map(|(kind,mode,path)|(kind,mode,path.to_owned()));
        let integration=tab.session().integration();
        let reported=integration.and_then(fe_terminal::ShellIntegration::reported_cwd);
        let (cwd,reported)=(reported.unwrap_or(tab.directory()).to_owned(),reported.is_some());
        let integrated=integration.is_some();
        self.pending_split=Some(anchor);
        self.use_cwd_hint=cwd.starts_with(path);
        self.pending_cwd_hint=Some(cwd);
        self.pending_cwd_reported=reported;
        if let Some((kind,mode,path))=inherited {
            if let Some(index)=self.profiles.as_ref().and_then(|catalog|catalog.all().iter().position(|p|p.executable()==path)) {
                self.profile_choice=Some(index);self.profile_mode=mode;
                self.profile_integration=integrated&&kind==ShellKind::Fish;
            }
        }
        self.try_default_start();
    }
    fn review_profile(&mut self) {
        self.profile_review=None;
        self.profile_attempted=true;
        let Some(root)=self.launch_scope().cloned() else {
            self.message="An approved single folder or account HOME is required.".into();
            return;
        };
        if self.pending.as_deref()!=Some(root.root()) {
            self.message="Terminal folder changed. Review again.".into();
            return;
        }
        let Some(profile)=self.profile_choice.and_then(|index|self.profiles.as_ref()?.all().get(index)) else {
            self.message="No supported native Fish, Zsh or Bash profile found.".into();
            return;
        };
        let cwd=if self.use_cwd_hint{self.pending_cwd_hint.as_deref()}else{None};
        match ShellLaunch::review_options(profile,self.profile_mode,root,cwd,self.profile_integration) {
            Ok(plan)=>{self.profile_review=Some(plan);self.message.clear();}
            Err(e)=>self.message=e.to_string(),
        }
    }
    /// Keep polling when hidden so a bounded output queue does not stall the PTY.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if self.tasks.poll(&mut self.tabs, ctx) {
            self.focus_requested = true;
            self.message.clear();
            self.last_poll = None;
        }
        let live = self.tabs.live_count();
        if live == 0 {
            return;
        }
        // Keep the global byte budget fixed while servicing all backgrounds
        // often enough for their bounded queues to drain after process exit.
        let interval = if self.focused(ctx) || live > 1 {
            REPAINT
        } else {
            BACKGROUND_REPAINT
        };
        if let Some(last) = self.last_poll {
            let elapsed = last.elapsed();
            if elapsed < interval {
                ctx.request_repaint_after(interval - elapsed);
                return;
            }
        }
        self.last_poll = Some(Instant::now());
        if self.tabs.poll() {
            ctx.request_repaint();
        }
        if self.tabs.live_count() > 0 {
            ctx.request_repaint_after(interval);
        }
        if !self.focused(ctx) {
            if let Some(id)=self.tabs.active_id() { ctx.memory_mut(|m|m.surrender_focus(input_id(id))); }
        }
    }
    fn show_paste_review(&mut self, ctx: &egui::Context, paint: crate::theme_ui::PaintPalette) {
        let Some(pending) = self.paste_review.as_ref() else { return; };
        if self.tabs.active().is_none_or(|tab| {
            tab.id() != pending.id
                || !tab.session().status().is_running()
                || tab.session().model().bracketed_paste() != pending.review.bracketed()
        }) {
            self.paste_review = None;
            self.message = "Terminal or paste mode changed; paste again to review.".into();
            return;
        }
        let mut open = true;
        let mut accept = None;
        let mut dismiss = false;
        egui::Window::new("Paste into Terminal")
            .id(egui::Id::new("fe-terminal-reviewed-paste"))
            .open(&mut open).resizable(true).default_width(480.).collapsible(false)
            .show(ctx, |ui| {
                ui.label(format!("Review {} line(s) before pasting.", pending.review.lines()));
                if pending.review.bracketed() {
                    ui.weak("The active shell reports bracketed paste mode. No extra Enter is sent.");
                } else {
                    ui.colored_label(paint.warning, "Multiline paste without bracketed mode may execute commands. Review the exact text before accepting.");
                }
                egui::ScrollArea::vertical().max_height(160.).show(ui, |ui| {
                    ui.monospace(pending.review.text());
                });
                if crate::theme_ui::button_on(ui, paint, paint.widget,
                    if pending.review.bracketed() { "Paste reviewed text" } else { "Paste multiline (may execute)" },
                    crate::theme_ui::ButtonKind::Primary, true).clicked() {
                    accept = Some(false);
                }
                if crate::theme_ui::button_on(ui, paint, paint.widget, "Paste as one line",
                    crate::theme_ui::ButtonKind::Secondary, true).clicked() {
                    accept = Some(true);
                }
                if crate::theme_ui::button_on(ui, paint, paint.widget, "Cancel",
                    crate::theme_ui::ButtonKind::Secondary, true).clicked() {
                    dismiss = true;
                }
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                    dismiss = true;
                }
            });
        if accept.is_some() || !open || dismiss {
            let pending = self.paste_review.take().expect("review exists");
            if let Some(one_line) = accept {
                if let Some(session) = self.tabs.active_session_mut() {
                    if let Err(err) = session.paste_reviewed(&pending.review, one_line) {
                        self.message = format!("Reviewed paste not sent: {err}");
                    }
                }
            }
            self.focus_requested = true;
            ctx.request_repaint();
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        workspace: Option<&Path>,
        can_start: bool,
        verify: impl Fn(&Path) -> Result<(), String>,
    ) {
        if !can_start {
            self.cancel_pending_start();
            ui.weak("Open a single folder to start a new terminal. Existing terminals stay in their original folder.");
        }
        // Confirmation applies to the displayed path and lapses on workspace change.
        let expected_scope=workspace.or_else(||self.standalone_scope.as_ref().map(|root|root.root()));
        if self
            .pending
            .as_deref()
            .is_some_and(|p| Some(p) != expected_scope)
        {
            self.cancel_pending_start();
            self.message = "Workspace changed. Choose the terminal folder again.".into();
        }
        let approval_was_open=self.pending.is_some()||self.stopping.is_some()||self.tasks.is_open();
        let palette = crate::chrome::paint_palette(ui.ctx());
        let previous = self.tabs.active_id();
        let previous_rendered=self.last_rendered_active;
        let ctx = ui.ctx().clone();
        // The upstream terminal panel places the terminal instance list and
        // actions at the right, separate from the emulator grid. Compact
        // Codicons and 22-point flat rows replace generic framed buttons.
        let side_width = if ui.available_width() > 340. { 152. } else { 100. };
        egui::SidePanel::right("fe-terminal-instance-list")
            .resizable(false)
            .exact_width(side_width)
            .frame(egui::Frame::none().fill(palette.panel).inner_margin(egui::Margin::same(3.)))
            .show_inside(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0., 0.);
                let mut action = None;
                ui.horizontal(|ui| {
                    if crate::debug_panel::ui::icon_action_on(ui, "add", "Create New Terminal", self.tabs.has_room() && !self.tasks.starting() && can_start, palette.panel) {
                        self.request_start(workspace);
                    }
                    if crate::debug_panel::ui::icon_action_on(ui,"chevron-down","Choose native shell profile",self.tabs.has_room()&&!self.tasks.starting()&&can_start,palette.panel) {
                        self.request_profile(workspace);
                    }
                    if crate::debug_panel::ui::icon_action_on(ui,"split-horizontal","Split Terminal (review profile and working directory)",
                        can_start&&!self.tasks.starting()&&self.tabs.active_id().is_some_and(|id|self.tabs.can_split(id)&&self.tabs.by_id(id).is_some_and(|t|workspace.is_none_or(|root|t.workspace_directory()==root))),palette.panel) {
                        self.request_split(workspace);
                    }
                    if crate::debug_panel::ui::icon_action_on(ui, "trash", "Stop or dismiss selected terminal", self.tabs.active().is_some_and(|t| t.session().status().is_running() || t.session().status().is_finished()), palette.panel) {
                        if let Some(tab) = self.tabs.active() {
                            let id = tab.id();
                            if tab.session().status().is_finished() {
                                self.tabs.dismiss_finished(id);
                                self.stopping = None;
                                self.focus_requested = true;
                                self.message.clear();
                            } else {
                                self.stopping = Some(id);
                                self.cancel_pending_start();
                            }
                        }
                    }
                });
                for group in self.tabs.groups() {
                    let split=group.members().len()>1;
                    for (position,id) in group.members().iter().copied().enumerate() {
                        let Some(tab)=self.tabs.by_id(id) else{continue};
                        let running=tab.session().status().is_running();
                        let title=tab.task_label().map(str::to_owned).unwrap_or_else(||{
                            let kind=tab.profile().map(|p|p.0.name()).unwrap_or("terminal");
                            format!("{} {}",kind,id.number())
                        });
                        let label=if running{title}else{format!("{} · {}",title,status_text(tab.session().status()))};
                        let selected=Some(id)==previous;
                        let icon=if split&&position==0{"split-horizontal"}else{"terminal"};
                        let clicked=ui.push_id(id.number(),|ui|{
                            let response=crate::debug_panel::ui::row_on(ui,Some(icon),&label,selected,true,palette.panel);
                            if let Some(exit)=tab.session().integration().and_then(fe_terminal::ShellIntegration::last_exit) {
                                crate::workbench_icons::paint(ui,egui::pos2(response.rect.right()-10.,response.rect.center().y),
                                    if exit==0{"check"}else{"error"},13.,if exit==0{palette.fg}else{palette.error});
                            }
                            response.on_hover_text({
                                let profile=tab.profile().map(|(kind,mode,path)|format!("{} · {}\n{}\n",kind.title(),mode.label(),path.display())).unwrap_or_default();
                                let mut detail=format!("{}{}\nStarted in {}\nGroup {} · {} pane(s)",profile,status_text(tab.session().status()),tab.directory().display(),group.id().number(),group.members().len());
                                if let Some(integration)=tab.session().integration() {
                                    if let Some(cwd)=integration.reported_cwd(){detail.push_str(&format!("\nShell-reported cwd (unverified): {}",cwd.display()));}
                                    if let Some(exit)=integration.last_exit(){detail.push_str(&format!("\nShell-reported last command exit: {exit}"));}
                                }
                                detail
                            }).clicked()
                        }).inner;
                        if clicked{action=Some(id);}
                    }
                }
                if let Some(id) = action {
                    self.tabs.select(id);
                    self.cancel_pending_start();
                    self.stopping = None;
                    self.message.clear();
                    self.focus_requested = true;
                }
            });

        // Security/retention decisions stay explicit, but no longer consume
        // the terminal output surface. Escape/close cancels the exact prompt.
        if let Some(path) = self.pending.clone() {
            if !self.profile_attempted { self.review_profile(); }
            let mut open=true;
            egui::Window::new(if self.pending_split.is_some(){"Split Terminal"}else{"Create New Terminal"}).collapsible(false).resizable(false).default_width(460.)
                .open(&mut open).show(&ctx,|ui| {
                    use crate::theme_ui::{button,ButtonKind};
                    if let Some(anchor)=self.pending_split {
                        ui.label(format!("Add a new independently approved pane beside Terminal {}.",anchor.number()));
                    }
                    let before=(self.profile_choice,self.profile_mode,self.profile_integration,self.use_cwd_hint);
                    if let Some(cwd)=&self.pending_cwd_hint {
                        if cwd!=&path {
                            ui.label(if self.pending_cwd_reported{"Shell-reported working directory (unverified)"}else{"Original pane working directory"});
                            ui.monospace(cwd.display().to_string());
                            let inside=cwd.starts_with(&path);
                            ui.add_enabled(inside,egui::Checkbox::new(&mut self.use_cwd_hint,"Use this folder for the reviewed split"));
                            if !inside {ui.colored_label(palette.warning,"Outside the approved workspace; split uses the workspace root instead.");}
                            else if self.pending_cwd_reported {ui.weak("Terminal output is only a hint. Fe Code separately validates this exact folder and rechecks it before launch.");}
                        }
                    }
                    ui.label("Native shell profile");
                    if let Some(profiles)=&self.profiles {
                        let selected=self.profile_choice.and_then(|i|profiles.all().get(i)).map(|p|p.kind().title()).unwrap_or("No supported shell");
                        egui::ComboBox::from_id_salt("fe-terminal-native-profile").selected_text(selected).show_ui(ui,|ui| {
                            for (index,profile) in profiles.all().iter().enumerate() {
                                let text=format!("{}{} · {} · {}",profile.kind().title(),if profiles.default_index()==Some(index){" (default)"}else{""},profile.source().label(),profile.executable().display());
                                ui.selectable_value(&mut self.profile_choice,Some(index),text);
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.profile_mode,ShellMode::Login,"Login shell");
                        ui.radio_value(&mut self.profile_mode,ShellMode::Clean,"Clean shell");
                    });
                    let fish=self.profile_choice.and_then(|index|self.profiles.as_ref()?.all().get(index)).is_some_and(|profile|profile.kind()==ShellKind::Fish);
                    if !fish {self.profile_integration=false;}
                    ui.add_enabled(fish,egui::Checkbox::new(&mut self.profile_integration,"Enable Fish shell integration"));
                    if self.profile_integration {ui.weak("Adds fixed Fe Code Fish event hooks to report prompt, working folder and exit status. Does not modify shell startup files or capture command/env values.");}
                    if before!=(self.profile_choice,self.profile_mode,self.profile_integration,self.use_cwd_hint) { self.review_profile(); }
                    ui.label("Working directory");
                    ui.monospace(self.profile_review.as_ref().map(ShellLaunch::directory).unwrap_or_else(||if self.use_cwd_hint{self.pending_cwd_hint.as_deref().unwrap_or(path.as_path())}else{path.as_path()}).display().to_string());
                    if let Some(plan)=&self.profile_review {
                        ui.label("Reviewed executable and arguments");
                        ui.monospace(plan.profile().executable().display().to_string());
                        if plan.integration_enabled() {
                            ui.monospace(format!("{:?} + --init-command (fixed hook)",&plan.args()[..plan.args().len()-2]));
                            egui::CollapsingHeader::new("Review exact Fish hook").id_salt("fe-terminal-fish-hook").show(ui,|ui| {
                                egui::ScrollArea::vertical().max_height(110.).show(ui,|ui|{ui.monospace(plan.args().last().copied().unwrap_or_default());});
                            });
                        } else {ui.monospace(format!("{:?}",plan.args()));}
                        ui.label("Home directory");
                        ui.monospace(plan.home().display().to_string());
                        if plan.mode()==ShellMode::Login {
                            ui.colored_label(palette.warning,"Login/interactive shell startup scripts run as your local user. This can execute your shell configuration and write normal history.");
                        } else {
                            ui.weak("Clean profile requests its native no-user-config flags and disables history where supported. System shell startup code may still run (not a sandbox).");
                        }
                        ui.weak("The shell has normal OS permissions. Only reviewed environment fields are supplied; ambient application/auth tokens are not inherited.");
                        egui::CollapsingHeader::new("Review shell environment").id_salt("fe-terminal-profile-env").show(ui,|ui| {
                            egui::ScrollArea::vertical().max_height(120.).show(ui,|ui| {
                                for (key,value) in plan.environment(){ui.monospace(format!("{}={:?}",key.to_string_lossy(),value));}
                            });
                        });
                    } else if !self.message.is_empty() {
                        ui.colored_label(palette.warning,&self.message);
                        if button(ui,palette,"Review profile again",ButtonKind::Secondary,true).clicked(){self.review_profile();}
                    }
                    ui.horizontal_wrapped(|ui| {
                        if button(ui,palette,"Cancel",ButtonKind::Secondary,true).clicked(){self.cancel_pending_start();}
                        if button(ui,palette,"Start reviewed shell",ButtonKind::Primary,self.profile_review.is_some()).clicked() {
                            let Some(plan)=self.profile_review.take() else{return;};
                            self.pending=None;
                            self.profile_attempted=false;
                            let split=self.pending_split.take();
                            if self.launch_scope().is_none_or(|r|r.root()!=path||!plan.belongs_to(r)) || workspace.is_some_and(|root|root!=path) {
                                self.message="Terminal folder changed. Review the profile again.".into();return;
                            }
                            // The workbench root callback is for actual opened
                            // workspaces. Standalone HOME is separately held
                            // and rechecked by ShellLaunch before native spawn.
                            if workspace.is_some(){if let Err(e)=verify(&path){self.message=e;return;}}
                            let result=if let Some(anchor)=split {
                                self.tabs.split_profile(anchor,plan,TerminalSize::default(),LaunchConsent::Confirmed)
                            }else{self.tabs.start_profile(plan,TerminalSize::default(),LaunchConsent::Confirmed)};
                            match result {
                                Ok(_)=>{self.message.clear();self.focus_requested=true;self.last_poll=None;ctx.request_repaint();}
                                Err(e)=>self.message=e.to_string(),
                            }
                        }
                    });
                });
            if !open {self.cancel_pending_start();}
        }
        if let Some(id) = self.stopping {
            if !self.tabs.active().is_some_and(|t| t.id() == id && t.session().status().is_running()) {
                self.stopping = None;
            } else {
                let mut open = true;
                egui::Window::new("Terminate Terminal").collapsible(false).resizable(false)
                    .default_width(340.).open(&mut open)
                    .show(&ctx, |ui| {
                        ui.label(format!("End Terminal {}?", id.number()));
                        ui.weak("Other terminal tabs keep running. Separately detached jobs may continue.");
                        if crate::debug_panel::ui::primary(ui, "Stop terminal", true) {
                            self.stopping = None;
                            self.tabs.stop_selected(id);
                        }
                        if ui.button("Cancel").clicked() { self.stopping = None; }
                    });
                if !open { self.stopping = None; }
            }
        }
        if !self.message.is_empty() {
            ui.label(egui::RichText::new(&self.message).color(palette.warning).size(12.));
        }
        self.tasks.show(&ctx, self.tabs.has_room());
        let switched = self.tabs.active_id()!=previous || self.tabs.active_id()!=previous_rendered;
        if switched {
            self.selection.clear();
            self.mouse.clear();
            self.paste_review = None;
        }
        let review_was_open = self.paste_review.is_some();
        self.show_paste_review(&ctx, palette);
        // Suppress the terminal's original event batch for the entire review
        // acceptance frame. Enter/space from the dialog cannot reach a PTY.
        let approval_open=approval_was_open||review_was_open||self.paste_review.is_some()||self.pending.is_some()||self.stopping.is_some()||self.tasks.is_open()||self.tasks.starting();
        let ids=self.tabs.visible_ids().to_vec();
        if ids.is_empty(){
            self.last_rendered_active=None;
            self.select_all_requested=None;
            self.selection.clear();
            self.mouse.clear();
            ui.horizontal(|ui|{
                ui.label(egui::RichText::new("No active terminal.").color(palette.dim).size(13.));
                if can_start&&ui.link("Create New Terminal").clicked(){self.request_start(workspace);}
            });
            return;
        }
        let group=self.tabs.group_of(ids[0]).expect("visible terminal group").id();
        self.split_layouts.retain(|key,_|self.tabs.groups().iter().any(|g|g.id()==*key));
        let layout=self.split_layouts.entry(group).or_default();
        layout.reconcile(&ids.iter().map(|id|id.number()).collect::<Vec<_>>());
        let (_,area)=ui.allocate_space(ui.available_size().max(Vec2::ZERO));
        layout.show_sashes(ui,area,group.number());
        let (panes,_)=layout.rects(area);
        // Preselect exact pointer-owned pane BEFORE consuming keyboard
        // events. Never deliver the old pane's batch to a replacement.
        if !approval_open {
            let clicked=ui.input(|i|i.pointer.button_pressed(egui::PointerButton::Primary).then(||i.pointer.interact_pos()).flatten());
            if let Some(point)=clicked {
                if let Some(index)=panes.iter().position(|pane|pane.contains(point)) {
                    let id=ids[index];
                    if self.tabs.active_id()!=Some(id) {
                        if let Some(old)=self.tabs.active_id(){ctx.memory_mut(|m|m.surrender_focus(input_id(old)));}
                        self.tabs.select(id);
                        self.selection.clear();
                        self.mouse.clear();
                        self.paste_review=None;
                        self.focus_requested=true;
                    }
                }
            }
        }
        let active_id=self.tabs.active_id();
        let switched=switched||active_id!=previous||active_id!=previous_rendered;
        self.last_rendered_active=active_id;
        let mut request = None;
        let select_all=self.select_all_requested.take();
        for (id,pane) in ids.into_iter().zip(panes) {
            let Some(session)=self.tabs.session_mut(id) else {continue};
            let mut child=ui.new_child(egui::UiBuilder::new().max_rect(pane).layout(egui::Layout::top_down(egui::Align::LEFT)));
            child.set_clip_rect(pane.intersect(ui.clip_rect()));
            let frame=PaneFrame{id,active:active_id==Some(id),switched,approval_open,palette,
                select_all:!approval_open&&select_all==Some(id)};
            let mut interaction=PaneInteraction{selection:&mut self.selection,paste_review:&mut self.paste_review,
                mouse:&mut self.mouse,request:&mut request,contrast:&mut self.contrast,
                focus_requested:&mut self.focus_requested,message:&mut self.message};
            draw_pane(&mut child,session,frame,&mut interaction);
        }
        if let Some(request) = request {
            match request {
                PaneRequest::Toggle=>self.toggle_requested=true,
                PaneRequest::New if can_start=>self.request_start(workspace),
                PaneRequest::Split if can_start=>self.request_split(workspace),
                _=>self.message="Open an approved folder before launching a new terminal.".into(),
            }
            ctx.request_repaint();
        }

    }
}
#[derive(Clone,Copy)]
struct PaneFrame {
    id:TerminalId,
    active:bool,
    switched:bool,
    approval_open:bool,
    select_all:bool,
    palette:crate::theme_ui::PaintPalette,
}
struct PaneInteraction<'a> {
    selection:&'a mut input::SelectionState,
    paste_review:&'a mut Option<input::PendingPaste>,
    mouse:&'a mut mouse::MouseState,
    request:&'a mut Option<PaneRequest>,
    contrast:&'a mut contrast::ContrastCache,
    focus_requested:&'a mut bool,
    message:&'a mut String,
}
#[derive(Clone,Copy)]
enum PaneRequest { New, Split, Toggle }
// terminalConfiguration.ts defaultTerminalFontSize.
fn terminal_font_size(macos: bool) -> f32 { if macos { 12. } else { 14. } }
fn draw_pane(ui:&mut egui::Ui,session:&mut TerminalSession,frame:PaneFrame,interaction:&mut PaneInteraction<'_>) {
    let PaneFrame{id,active,switched,approval_open,palette,select_all}=frame;
        let font = FontId::monospace(terminal_font_size(cfg!(target_os = "macos")));
        let glyph = ui.painter().layout_no_wrap("M".into(), font.clone(), palette.terminal_fg);
        let cell = Vec2::new(glyph.size().x.max(5.), glyph.size().y.max(15.) + 1.);
        let area = ui.available_size();
        let cols = ((area.x / cell.x).floor() as u16).clamp(1, MAX_COLS);
        let rows = ((area.y / cell.y).floor() as u16).clamp(1, MAX_ROWS);
        let (_, rect) = ui.allocate_space(Vec2::new(cols as f32 * cell.x, rows as f32 * cell.y));
        let response = ui.interact(rect, input_id(id), Sense::click_and_drag());
        let press = response.contains_pointer() && ui.input(|i| i.pointer.any_pressed());
        if active && !approval_open && (press || response.clicked() || response.drag_started() || *interaction.focus_requested) {
            response.request_focus();
        }
        if active && !approval_open { *interaction.focus_requested = false; }
        let running = session.status().is_running();
        if running {
            let size = TerminalSize::new(rows, cols).expect("clamped dimensions");
            if let Err(err) = session.resize(size) {
                *interaction.message = err.to_string();
            }
        }
        let focused = active && !approval_open && response.has_focus() && ui.input(|i| i.focused);
        if focused {
            ui.memory_mut(|m| m.set_focus_lock_filter(input_id(id), egui::EventFilter {
                tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true,
            }));
        }
        let mut viewport = session.model().viewport();
        let mut suppress_selection = false;
        let mut consume_wheel = false;
        if active {
            interaction.selection.sync(id.number(), &viewport);
            if select_all {interaction.selection.all_history(id.number(),&viewport);}
            let batch = ui.input(|i| interaction.mouse.collect(mouse::MouseFrame {
                id: id.number(), rows: viewport.rows.min(rows), cols: viewport.cols.min(cols),
                mode: session.model().mouse_mode(), encoding: session.model().mouse_encoding(),
                active: focused && !switched && !select_all && running && viewport.scrollback_offset == 0,
                hit: response.contains_pointer(), rect, clip: ui.clip_rect(), cell,
                pointer: i.pointer.interact_pos(), modifiers: i.modifiers,
            }, &i.events));
            suppress_selection = batch.suppress_selection;
            consume_wheel = batch.consume_wheel;
            // Hover-only application motion must not destroy a completed
            // Shift selection before the user can copy it.
            if suppress_selection || batch.reports.iter().any(|e| matches!(e.action,fe_terminal::MouseAction::Press(_))) {
                interaction.selection.clear();
            }
            for event in batch.reports {
                if let Err(err) = session.send_mouse(event) {
                    *interaction.message = err.to_string();
                }
            }
        }
        if consume_wheel {
            ui.input_mut(|i| {
                i.smooth_scroll_delta = Vec2::ZERO;
                i.raw_scroll_delta = Vec2::ZERO;
            });
        } else if response.hovered() && !approval_open {
            let wheel = ui.input_mut(|i| {
                let y = i.smooth_scroll_delta.y;
                if y != 0. { i.smooth_scroll_delta.y = 0.; }
                y
            });
            if wheel != 0. {
                let shift = (wheel / cell.y).round();
                let shift = if shift == 0. { wheel.signum() } else { shift };
                scroll(session, shift as isize);
            }
        }
        if session.model().scrollback_offset() != viewport.scrollback_offset {
            viewport = session.model().viewport();
        }
        if active { interaction.selection.sync(id.number(), &viewport); }
        if active && !approval_open && !suppress_selection && !select_all {
            input::handle_pointer(ui, &response, id.number(), &viewport, rect, cell, interaction.selection);
        }
        if focused && !switched && !select_all {
            // Exact focus/terminal binding. Consume only recognized events;
            // the previous terminal's input never enters its replacement.
            let actions = ui.input_mut(|i| {
                let modifiers = i.modifiers;
                input::collect(&mut i.events, modifiers, interaction.selection.selected(), running)
            });
            for action in actions {
                let result = match action {
                    request @ (Input::RequestNew | Input::RequestSplit | Input::RequestToggle) => {
                        *interaction.request = Some(match request {
                            Input::RequestNew=>PaneRequest::New,
                            Input::RequestSplit=>PaneRequest::Split,
                            Input::RequestToggle=>PaneRequest::Toggle,
                            _=>unreachable!(),
                        });
                        // Any later event in this batch belongs to the
                        // upcoming review/workbench action, never the PTY.
                        break;
                    }
                    Input::Copy { clear } => {
                        interaction.selection.copy_from(ui.ctx(),clear,id.number(),&viewport,session.model());
                        Ok(())
                    }
                    Input::SelectAll => {
                        interaction.selection.all_history(id.number(), &viewport);
                        Ok(())
                    }
                    Input::Scroll(sign) => {
                        scroll(session, sign * rows as isize);
                        interaction.selection.clear_visible();
                        Ok(())
                    }
                    Input::Key(k) if running => {
                        interaction.selection.clear();
                        session.send_key(k)
                    }
                    Input::Text(s) if running => {
                        interaction.selection.clear();
                        session.send_text(&s)
                    }
                    Input::Paste(s) if running => {
                        interaction.selection.clear();
                        match session.model().plan_paste(&s) {
                            Ok(PastePlan::Ready(text)) => session.paste_text(&text),
                            Ok(PastePlan::Review(review)) => {
                                *interaction.paste_review = Some(input::PendingPaste { id, review });
                                ui.ctx().request_repaint();
                                // Later events in the paste frame cannot
                                // bypass the explicit review.
                                break;
                            }
                            Err(err) => Err(err),
                        }
                    }
                    _ => Ok(()),
                };
                if let Err(err) = result { *interaction.message = err.to_string(); }
            }
        }
        if session.model().scrollback_offset() != viewport.scrollback_offset {
            viewport = session.model().viewport();
            if active {interaction.selection.sync(id.number(), &viewport);}
        }
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        painter.rect_filled(rect, 0., palette.terminal_bg);
        let mut grid=render::GridPainter::new(&painter,rect.min,cell,&font,palette,interaction.contrast);
        for row in 0..viewport.rows.min(rows) {
            if let Some(line)=viewport.row(row) {
                grid.row(row,line,cols,if active {interaction.selection.row_span(row)}else{None},focused);
            }
        }
        if running && interaction.paste_review.is_none() {
            grid.cursor(&viewport,rows,cols,focused);
        }
        if viewport.scrollback_offset > 0 {
            let text = format!("Scrollback +{}", viewport.scrollback_offset);
            painter.text(
                rect.right_top() - Vec2::new(4., 0.),
                Align2::RIGHT_TOP,
                text,
                font.clone(),
                palette.dim,
            );
        }
}

fn status_text(status: &SessionStatus) -> String {
    match status {
        SessionStatus::Running => "Running".into(),
        SessionStatus::Draining => "Draining output".into(),
        SessionStatus::Closing => "Stopping…".into(),
        SessionStatus::Exited { code, signal } => format!(
            "Exited ({})",
            signal.clone().unwrap_or_else(|| code.to_string())
        ),
        SessionStatus::Closed { .. } => "Closed".into(),
        SessionStatus::Failed(err) => format!("Terminal error: {err}"),
    }
}
fn scroll(session: &mut TerminalSession, delta: isize) {
    let offset = session
        .model()
        .scrollback_offset()
        .saturating_add_signed(delta);
    session.set_scrollback(offset);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_starts_inert_and_profile_request_only_prepares_confirmation() {
        let mut panel = TerminalPanel::default();
        assert!(!panel.has_session());
        panel.request_profile(Some(Path::new("/tmp")));
        assert_eq!(panel.pending.as_deref(), Some(Path::new("/tmp")));
        assert!(!panel.has_session());
        panel.request_profile(None);
        assert!(panel.pending.is_none());
        assert!(!panel.has_session());
    }
    #[test]
    fn changing_or_disabling_the_workspace_cancels_terminal_confirmation_in_real_frames() {
        let mut panel = TerminalPanel::default();
        let ctx = egui::Context::default();
        crate::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let a = Path::new("/selected/a");
        let b = Path::new("/selected/b");
        for (next, can_start) in [(b, true), (a, false)] {
            panel.request_profile(Some(a));
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui, Some(next), can_start, |_| {
                        panic!("changing workspace or trust must not approve a launch")
                    });
                });
            });
            assert!(!panel.has_session());
            assert!(panel.pending.is_none());
        }
    }

    #[test]
    fn terminal_empty_workbench_uses_right_icon_toolbar_and_remains_inert() {
        let mut panel = TerminalPanel::default();
        let ctx = egui::Context::default();
        crate::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let output = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 300.))),
            ..Default::default()
        }, |c| {
            egui::CentralPanel::default().show(c, |ui| {
                panel.show(ui, Some(Path::new("/selected")), true, |_| panic!("render started a shell"));
            });
        });
        let add = crate::workbench_icons::glyph("add").unwrap().to_string();
        let icon = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == add => Some(t.pos),
            _ => None,
        }).expect("create terminal toolbar icon");
        assert!(icon.x > 600., "terminal action not in right-hand instance lane");
        assert!(!panel.has_session() && panel.pending.is_none());
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn native_default_profile_review_is_inert_and_root_scoped() {
        let dir=tempfile::tempdir().unwrap();
        let root=std::sync::Arc::new(fe_workspace::Workspace::open(dir.path()).unwrap());
        let context=egui::Context::default();
        crate::workbench_icons::install(&context,egui::FontDefinitions::default());
        let mut panel=TerminalPanel::default();
        panel.sync_task_scope(Some(&root));
        panel.request_profile(Some(root.root()));
        assert!(!panel.has_session());
        let _=context.run(egui::RawInput::default(),|c|{
            egui::CentralPanel::default().show(c,|ui|
                panel.show(ui,Some(root.root()),true,|_|panic!("review must not launch shell")));
        });
        if let Some(plan)=&panel.profile_review {
            assert_eq!(plan.mode(),ShellMode::Login);
            let catalog=panel.profiles.as_ref().unwrap();
            assert_eq!(panel.profile_choice,catalog.default_index());
            assert_eq!(plan.directory(),root.root());
            assert_eq!(plan.profile().executable(),catalog.all()[catalog.default_index().unwrap()].executable());
            panel.profile_mode=ShellMode::Clean;
            panel.review_profile();
            assert_eq!(panel.profile_review.as_ref().unwrap().mode(),ShellMode::Clean);
        }
        assert!(!panel.has_session());
        let replacement=std::sync::Arc::new(fe_workspace::Workspace::open(root.root()).unwrap());
        panel.sync_task_scope(Some(&replacement));
        assert!(panel.pending.is_none()&&panel.profile_review.is_none()&&!panel.has_session());
    }

    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    fn fish_integration_review_stays_inert_and_rejects_unverified_cwd() {
        let folder=tempfile::tempdir().unwrap();
        let outside=tempfile::tempdir().unwrap();
        let root=std::sync::Arc::new(fe_workspace::Workspace::open(folder.path()).unwrap());
        let nested=root.root().join("split-cwd");std::fs::create_dir(&nested).unwrap();
        let mut panel=TerminalPanel::default();panel.sync_task_scope(Some(&root));panel.request_profile(Some(root.root()));
        let Some(index)=panel.profiles.as_ref().and_then(|p|p.all().iter().position(|p|p.kind()==ShellKind::Fish))else{return;};
        panel.profile_choice=Some(index);panel.review_profile();
        assert!(!panel.profile_review.as_ref().unwrap().integration_enabled());
        panel.profile_integration=true;panel.review_profile();
        assert!(panel.profile_review.as_ref().unwrap().integration_enabled());
        assert!(!panel.has_session());
        // Simulate an inert OSC hint. Only the separately checked selected
        // workspace directory may be reviewed, even after opt-in.
        panel.pending_cwd_hint=Some(outside.path().to_owned());panel.use_cwd_hint=true;panel.review_profile();
        assert!(panel.profile_review.is_none());
        panel.pending_cwd_hint=Some(nested.clone());panel.review_profile();
        assert_eq!(panel.profile_review.as_ref().unwrap().directory(),nested);
        panel.use_cwd_hint=false;panel.review_profile();
        assert_eq!(panel.profile_review.as_ref().unwrap().directory(),root.root());
        assert!(!panel.has_session());
    }

    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    fn actual_workbench_ctrl_backquote_toggles_focused_terminal_without_new_shell() {
        let _scenario = pty_fixture_guard();
        let home=tempfile::tempdir().unwrap();let folder=tempfile::tempdir().unwrap();
        let ctx=egui::Context::default();let mut app=crate::App::new(&ctx,Some(folder.path().to_owned()));
        app.terminal.set_disposable_default_home(home.path());
        let frame=|app:&mut crate::App,events:Vec<egui::Event>| {
            let _=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),events,..Default::default()},|c|app.draw(c));
        };
        let event=|pressed|egui::Event::Key{key:egui::Key::Backtick,physical_key:Some(egui::Key::Backtick),pressed,repeat:false,modifiers:egui::Modifiers::CTRL};
        frame(&mut app,vec![]);assert!(!app.panel&&!app.terminal.has_session());
        frame(&mut app,vec![event(true)]);frame(&mut app,vec![event(false)]);
        assert!(app.panel&&app.panel_mode==crate::PanelMode::Terminal);
        let id=app.terminal.tabs.active_id().expect("global Ctrl+backquote must start default shell");
        assert_eq!(app.terminal.tabs.all().len(),1);
        assert!(app.terminal.focused(&ctx),"explicit opening should focus the shell");
        frame(&mut app,vec![event(true),egui::Event::Text("`".into())]);frame(&mut app,vec![event(false)]);
        assert!(!app.panel,"focused terminal Ctrl+backquote must route to workbench toggle");
        assert_eq!(app.terminal.tabs.active_id(),Some(id));assert!(app.terminal.tabs.active().unwrap().session().status().is_running());
        frame(&mut app,vec![event(true)]);frame(&mut app,vec![event(false)]);
        assert!(app.panel&&app.panel_mode==crate::PanelMode::Terminal);
        assert_eq!(app.terminal.tabs.active_id(),Some(id));assert_eq!(app.terminal.tabs.all().len(),1);
        assert!(app.terminal.focused(&ctx),"reopening must focus the same owned shell");
        assert!(app.terminal.tabs.stop_selected(id));
        app.terminal.finish_fixture_sessions();
    }
    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    fn explicit_no_folder_terminal_uses_only_disposable_home_and_never_opens_workspace() {
        let _scenario = pty_fixture_guard();
        let home=tempfile::tempdir().unwrap();let folder=tempfile::tempdir().unwrap();
        let root=std::sync::Arc::new(fe_workspace::Workspace::open(folder.path()).unwrap());
        let canonical=home.path().canonicalize().unwrap();
        let mut panel=TerminalPanel::default();panel.set_disposable_default_home(home.path());
        let ctx=egui::Context::default();crate::workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let _=ctx.run(egui::RawInput::default(),|c|egui::CentralPanel::default().show(c,|ui|
            panel.show(ui,None,true,|_|panic!("passive no-folder panel must not start a shell"))).inner);
        assert!(panel.tabs.all().is_empty()&&panel.standalone_scope.is_none()&&panel.profile_scope.is_none());
        panel.ensure_default_started(None);
        let first=panel.tabs.active_id().expect("explicit no-folder Terminal tab starts default shell");
        assert_eq!(panel.tabs.active().unwrap().directory(),canonical);
        assert!(panel.profile_scope.is_none()&&panel.pending.is_none());
        assert_eq!(panel.standalone_scope.as_ref().unwrap().root(),canonical);
        panel.request_split(None);let second=panel.tabs.active_id().unwrap();assert_ne!(first,second);
        assert_eq!(panel.tabs.visible_ids(),&[first,second]);assert!(panel.pending.is_none());
        panel.sync_task_scope(Some(&root));assert!(panel.standalone_scope.is_none());
        panel.request_split(Some(root.root()));assert_eq!(panel.tabs.all().len(),2,"old home terminal cannot split into a new workspace by guessing scope");
        assert!(panel.pending.is_none());assert!(panel.tabs.stop_selected(second));assert!(panel.tabs.select(first));assert!(panel.tabs.stop_selected(first));
        panel.finish_fixture_sessions();
    }
    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    fn explicit_default_terminal_and_split_start_real_disposable_shells_without_modal() {
        let _scenario = pty_fixture_guard();
        let folder=tempfile::tempdir().unwrap();let home=tempfile::tempdir().unwrap();
        let root=std::sync::Arc::new(fe_workspace::Workspace::open(folder.path()).unwrap());
        let mut panel=TerminalPanel::default();panel.set_disposable_default_home(home.path());
        panel.sync_task_scope(Some(&root));
        assert!(panel.tabs.all().is_empty(),"opening a workspace must stay inert");
        let ctx=egui::Context::default();crate::workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let frame=|panel:&mut TerminalPanel,events:Vec<egui::Event>| {
            let _=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(820.,320.))),events,..Default::default()},|c|egui::CentralPanel::default().show(c,|ui|
                panel.show(ui,Some(root.root()),true,|_|panic!("render must not ask for another launch approval"))).inner);
        };
        frame(&mut panel,vec![]);assert!(panel.tabs.all().is_empty(),"render alone must stay inert");
        panel.ensure_default_started(Some(root.root()));
        let first=panel.tabs.active_id().expect("explicit Terminal tab action starts fixed default");
        assert!(panel.pending.is_none()&&panel.profile_review.is_none());
        panel.ensure_default_started(Some(root.root()));assert_eq!(panel.tabs.all().len(),1);
        frame(&mut panel,vec![]);assert!(ctx.memory(|m|m.has_focus(input_id(first))));
        let shortcut=|key|egui::Event::Key{key,physical_key:Some(key),pressed:true,repeat:false,modifiers:egui::Modifiers::CTRL|egui::Modifiers::SHIFT};
        frame(&mut panel,vec![shortcut(egui::Key::Num5)]);
        let second=panel.tabs.active_id().unwrap();assert_ne!(first,second);
        assert_eq!(panel.tabs.visible_ids(),&[first,second]);assert!(panel.pending.is_none());
        let deadline=Instant::now()+Duration::from_secs(12);
        assert!(panel.tabs.stop_selected(second));
        while !panel.tabs.by_id(second).unwrap().session().status().is_finished(){panel.tabs.poll();assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(10));}
        assert!(panel.tabs.dismiss_finished(second));
        panel.focus_requested=true;frame(&mut panel,vec![]);
        frame(&mut panel,vec![shortcut(egui::Key::Backtick)]);
        let fresh=panel.tabs.active_id().unwrap();assert_ne!(fresh,first);
        assert_eq!(panel.tabs.visible_ids(),&[fresh]);assert!(panel.pending.is_none());
        // Physical New Terminal shortcut was just pressed. Release it so
        // egui cannot classify a second backquote press as key repeat.
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::Backtick,physical_key:Some(egui::Key::Backtick),pressed:false,repeat:false,modifiers:egui::Modifiers::CTRL|egui::Modifiers::SHIFT}]);
        assert!(ctx.memory(|m|m.has_focus(input_id(fresh))),"new pane must own focus before toggle");
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::Backtick,physical_key:Some(egui::Key::Backtick),pressed:true,repeat:false,modifiers:egui::Modifiers::CTRL},egui::Event::Text("`".into())]);
        assert!(panel.take_toggle_request());assert!(!panel.take_toggle_request());
        assert_eq!(panel.tabs.active_id(),Some(fresh));assert!(panel.tabs.active().unwrap().session().status().is_running());
        // Explicit profile selector still reviews, without silently starting
        // even when the ordinary default action is available.
        panel.request_profile(Some(root.root()));assert!(panel.pending.is_some());assert_eq!(panel.tabs.all().len(),2);
        panel.cancel_pending_start();assert!(panel.tabs.stop_selected(fresh));assert!(panel.tabs.select(first));assert!(panel.tabs.stop_selected(first));
        panel.finish_fixture_sessions();
    }
    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    fn real_split_terminal_pointer_activates_only_exact_pane_and_suppresses_old_input_batch() {
        let _scenario = pty_fixture_guard();
        let folder=tempfile::tempdir().unwrap();
        let home=tempfile::tempdir().unwrap();
        let root=std::sync::Arc::new(fe_workspace::Workspace::open(folder.path()).unwrap());
        let profiles=ShellProfiles::discover();
        let bash=profiles.all().iter().find(|p|p.kind()==fe_terminal::ShellKind::Bash).expect("fixed Bash profile fixture");
        let clean=||ShellLaunch::review_disposable_home(bash,root.clone(),home.path()).unwrap();
        let mut panel=TerminalPanel::default();
        panel.sync_task_scope(Some(&root));
        let first=panel.tabs.start_profile(clean(),TerminalSize::default(),LaunchConsent::Confirmed).unwrap();
        let second=panel.tabs.split_profile(first,clean(),TerminalSize::default(),LaunchConsent::Confirmed).unwrap();
        assert_eq!(panel.tabs.visible_ids(),&[first,second]);
        let ctx=egui::Context::default();
        crate::workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let frame=|panel:&mut TerminalPanel,events:Vec<egui::Event>| {
            let _=ctx.run(egui::RawInput {
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(820.,320.))),
                events,..Default::default()
            },|c|egui::CentralPanel::default().show(c,|ui|
                panel.show(ui,Some(root.root()),true,|_|panic!("render must not start another shell"))).inner);
        };
        frame(&mut panel,vec![]);
        let p=egui::pos2(60.,60.);
        frame(&mut panel,vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE},
            egui::Event::Text("STALE_BATCH_MUST_NOT_SEND".into()),
        ]);
        assert_eq!(panel.tabs.active_id(),Some(first));
        assert!(ctx.memory(|m|m.has_focus(input_id(first))));
        frame(&mut panel,vec![egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE}]);
        frame(&mut panel,vec![
            egui::Event::Text("printf 'FIRST_SPLIT_ONLY\\n'; exit".into()),
            egui::Event::Key{key:egui::Key::Enter,physical_key:Some(egui::Key::Enter),pressed:true,repeat:false,modifiers:egui::Modifiers::NONE},
        ]);
        let deadline=Instant::now()+Duration::from_secs(12);
        while !panel.tabs.by_id(first).unwrap().session().status().is_finished(){
            panel.tabs.poll();
            assert!(Instant::now()<deadline,"selected split did not receive explicit input: {:?}",panel.tabs.by_id(first).unwrap().session().model().contents());
            std::thread::sleep(Duration::from_millis(10));
        }
        let first_text=panel.tabs.by_id(first).unwrap().session().model().contents();
        assert!(first_text.contains("FIRST_SPLIT_ONLY"),"{first_text:?}");
        assert!(!first_text.contains("STALE_BATCH_MUST_NOT_SEND"),"{first_text:?}");
        let sibling=panel.tabs.by_id(second).unwrap();
        assert!(sibling.session().status().is_running());
        assert!(!sibling.session().model().contents().contains("FIRST_SPLIT_ONLY"));
        let group=panel.tabs.group_of(first).unwrap().id();
        assert!(panel.tabs.dismiss_finished(first));
        assert_eq!(panel.tabs.active_id(),Some(second));
        assert_eq!(panel.tabs.group_of(second).unwrap().id(),group);
        // The pinned focused-terminal bindings prepare the exact reviewed
        // launch, never send a Control-Digit5 byte or start another shell.
        panel.focus_requested=true;
        frame(&mut panel,vec![]);
        let modifiers=egui::Modifiers::CTRL|egui::Modifiers::SHIFT;
        let shortcut=|key|egui::Event::Key{key,physical_key:Some(key),pressed:true,repeat:false,modifiers};
        frame(&mut panel,vec![shortcut(egui::Key::Num5)]);
        assert_eq!(panel.pending_split,Some(second));
        assert_eq!(panel.pending.as_deref(),Some(root.root()));
        assert_eq!(panel.tabs.all().len(),1);
        panel.cancel_pending_start();
        panel.focus_requested=true;
        frame(&mut panel,vec![]);
        frame(&mut panel,vec![shortcut(egui::Key::Backtick)]);
        assert!(panel.pending_split.is_none());
        assert_eq!(panel.pending.as_deref(),Some(root.root()));
        assert_eq!(panel.tabs.all().len(),1);
        panel.cancel_pending_start();
        assert!(panel.tabs.stop_selected(second));
        panel.finish_fixture_sessions();
    }
    #[test]
    fn pinned_terminal_font_size_is_platform_specific() {
        assert_eq!(terminal_font_size(true),12.);
        assert_eq!(terminal_font_size(false),14.);
    }
    #[test]
    fn terminal_editing_keys_are_distinct_from_workbench_meta_shortcuts() {
        assert!(matches!(
            keyboard(
                Key::C,
                Modifiers {
                    ctrl: true,
                    ..Modifiers::NONE
                }
            ),
            Some(Input::Key(TerminalKey::Control(_)))
        ));
        assert!(matches!(keyboard(
            Key::C,
            Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE }
        ), Some(Input::Copy { .. })));
        assert!(keyboard(Key::A, Modifiers::NONE).is_none());
        assert!(matches!(
            keyboard(Key::Enter, Modifiers::NONE),
            Some(Input::Key(TerminalKey::Enter))
        ));
    }
    #[test]
    fn code_oss_shell_editing_shortcuts_emit_the_expected_bytes() {
        let mut model = fe_terminal::TerminalModel::default();
        let alt = Modifiers::ALT;
        let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let cmd = Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
        let cases: &[(bool, Key, Modifiers, &[u8])] = &[
            (true, Key::ArrowLeft, alt, b"\x1bb"),
            (true, Key::ArrowRight, alt, b"\x1bf"),
            (false, Key::ArrowLeft, alt, b"\x1b[1;5D"),
            (false, Key::ArrowRight, alt, b"\x1b[1;5C"),
            (true, Key::ArrowUp, alt, b"\x1b[1;5A"),
            (false, Key::ArrowDown, alt, b"\x1b[1;5B"),
            (true, Key::Backspace, alt, b"\x17"),
            (false, Key::Backspace, ctrl, b"\x17"),
            (true, Key::Delete, alt, b"\x1bd"),
            (false, Key::Delete, ctrl, b"\x1bd"),
            (true, Key::Backspace, cmd, b"\x15"),
            (true, Key::ArrowLeft, cmd, b"\x01"),
            (true, Key::ArrowRight, cmd, b"\x05"),
        ];
        for mode in [b"\x1b[?1l", b"\x1b[?1h"] {
            model.process(mode).unwrap();
            for &(mac, key, modifiers, bytes) in cases {
                let terminal_key = shell_editing_key(key, modifiers, mac).unwrap();
                assert_eq!(model.key_bytes(terminal_key).unwrap(), bytes);
                if mac == cfg!(target_os = "macos") {
                    assert!(matches!(keyboard(key, modifiers), Some(Input::Key(k)) if k == terminal_key));
                }
            }
        }
        assert!(shell_editing_key(Key::Delete, Modifiers::CTRL | alt, false).is_none());
        assert!(shell_editing_key(Key::ArrowLeft, Modifiers::SHIFT | alt, true).is_none());
        assert!(shell_editing_key(Key::C, cmd, true).is_none());
    }
}
