//! Explicit inert workspace Tasks picker, followed by exact direct-process
//! approval. No task discovery on workspace open and no shell/provider run.
use crate::{chrome::paint_palette, debug_panel::ui::row_on, theme_ui::{button, ButtonKind}};
use eframe::egui;
use fe_terminal::{LaunchConsent, StartedTask, TaskCatalog, TaskPlan, TaskRepeat, TerminalSize, TerminalTabs};
use fe_workspace::Workspace;
use std::{
    sync::{atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, TryRecvError}, Arc},
    thread,
    time::Duration,
};

type TaskResult<T> = Result<T, String>;
struct Job<T> {
    epoch: u64,
    rx: Receiver<TaskResult<T>>,
}
impl<T> Job<T> {
    fn poll(&self) -> Option<TaskResult<T>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Task worker stopped.".into())),
        }
    }
}
struct LaunchJob {
    job: Job<StartedTask>,
    cancel: Arc<AtomicBool>,
}
#[derive(Default)]
pub(super) struct TaskPicker {
    root: Option<Arc<Workspace>>,
    epoch: u64,
    open: bool,
    query: String,
    catalog: Option<Arc<TaskCatalog>>,
    plan: Option<TaskPlan>,
    last_started: Option<TaskRepeat>,
    loading: Option<Job<Arc<TaskCatalog>>>,
    reviewing: Option<Job<TaskPlan>>,
    launching: Option<LaunchJob>,
    status: String,
}
impl Drop for TaskPicker {
    fn drop(&mut self) {
        if let Some(launch) = &self.launching { launch.cancel.store(true, Ordering::Release); }
    }
}
impl TaskPicker {
    fn busy(&self) -> bool {
        self.loading.is_some() || self.reviewing.is_some() || self.launching.is_some()
    }
    pub(super) fn is_open(&self) -> bool { self.open }
    pub(super) fn starting(&self) -> bool { self.launching.is_some() }
    #[cfg(target_os="macos")]
    pub(super) fn can_rerun(&self)->bool{!self.busy()&&self.root.as_ref().zip(self.last_started.as_ref()).is_some_and(|(root,last)|last.belongs_to(root))}
    fn invalidate(&mut self) {
        self.epoch = self.epoch.saturating_add(1);
        self.catalog = None;
        self.plan = None;
        self.query.clear();
        if let Some(launch) = &self.launching { launch.cancel.store(true, Ordering::Release); }
    }
    pub(super) fn sync_scope(&mut self, root: Option<&Arc<Workspace>>) {
        let same = match (&self.root, root) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a,b),
            _ => false,
        };
        if same { return; }
        self.invalidate();
        self.root = root.cloned();
        self.last_started = None;
        self.status = "Selected folder changed; load its tasks explicitly.".into();
    }
    pub(super) fn open(&mut self) {
        self.open = true;
        // Starting this picker never reads the config automatically.
    }
    /// Explicit rerun opens a fresh review of the exact previously adopted
    /// row. It never reuses launch consent or looks up a duplicate label.
    pub(super) fn request_rerun(&mut self) {
        self.open = true;
        if self.busy() {
            self.status = "Wait for the current task operation.".into();
            return;
        }
        self.invalidate();
        let Some(root)=self.root.clone() else {self.status="Open an approved folder first.".into();return;};
        let Some(repeat)=self.last_started.as_ref().filter(|repeat|repeat.belongs_to(&root)).cloned() else {
            self.status="No task has run in this selected folder. Load and review a task first.".into();return;
        };
        let label=repeat.label().to_owned();
        let (tx,rx)=mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-task-rerun-review".into()).spawn(move||{
            let _=tx.send(repeat.review(&root).map_err(|e|e.to_string()));
        }) {
            Ok(_)=>{
                self.reviewing=Some(Job{epoch:self.epoch,rx});
                self.status=format!("Reviewing last task: {label}…");
            }
            Err(e)=>self.status=e.to_string(),
        }
    }
    pub(super) fn close(&mut self) {
        self.open = false;
        self.invalidate();
    }
    fn load(&mut self) {
        let Some(root) = self.root.clone() else { return };
        if self.busy() { return; }
        self.invalidate();
        let (tx, rx) = mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-task-catalog".into()).spawn(move || {
            let result = TaskCatalog::load(root).map(Arc::new).map_err(|e| e.to_string());
            let _ = tx.send(result);
        }) {
            Ok(_) => {
                self.loading = Some(Job { epoch: self.epoch, rx });
                self.status = "Reading only .vscode/tasks.json…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn review(&mut self, index: usize) {
        if self.busy() { return; }
        let Some(catalog) = self.catalog.clone() else { return };
        self.plan = None;
        let (tx,rx) = mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-task-review".into()).spawn(move || {
            let _ = tx.send(catalog.review(index).map_err(|e| e.to_string()));
        }) {
            Ok(_) => {
                self.reviewing = Some(Job { epoch: self.epoch, rx });
                self.status = "Checking exact native executable…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn start(&mut self, has_room: bool) {
        if self.busy() || !has_room { return; }
        let Some(plan) = self.plan.take() else { return };
        if !self.root.as_ref().is_some_and(|r| plan.belongs_to(r)) { return; }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx,rx) = mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-task-start".into()).spawn(move || {
            let result = plan.start(TerminalSize::default(), LaunchConsent::Confirmed, &flag)
                .map_err(|e| e.to_string());
            // If cancelled or the receiver is gone, StartedTask's owned
            // session is dropped and the PTY worker stops/reaps its child.
            let _ = tx.send(result);
        }) {
            Ok(_) => {
                self.launching = Some(LaunchJob { job: Job { epoch: self.epoch, rx }, cancel });
                self.status = "Rechecking approval and starting exact process…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub(super) fn poll(&mut self, tabs: &mut TerminalTabs, ctx: &egui::Context) -> bool {
        let mut changed = false;
        let mut started = false;
        if let Some(result) = self.loading.as_ref().and_then(Job::poll) {
            let job = self.loading.take().unwrap();
            changed = true;
            if job.epoch == self.epoch && self.open {
                match result {
                    Ok(catalog) if self.root.as_ref().is_some_and(|r| catalog.belongs_to(r)) => {
                        self.status = format!("{} task records. Review one to enable explicit run.", catalog.entries().len());
                        self.catalog = Some(catalog);
                    }
                    Ok(_) => {}
                    Err(e) => self.status = e,
                }
            }
        }
        if let Some(result) = self.reviewing.as_ref().and_then(Job::poll) {
            let job = self.reviewing.take().unwrap();
            changed = true;
            if job.epoch == self.epoch && self.open {
                match result {
                    Ok(plan) if self.root.as_ref().is_some_and(|r| plan.belongs_to(r)) => {
                        self.plan = Some(plan);
                        self.status = "Review exact executable, arguments and folder before running.".into();
                    }
                    Ok(_) => {}
                    Err(e) => self.status = e,
                }
            }
        }
        if let Some(result) = self.launching.as_ref().and_then(|job| job.job.poll()) {
            let launch = self.launching.take().unwrap();
            changed = true;
            if launch.job.epoch == self.epoch && !launch.cancel.load(Ordering::Acquire) {
                match result {
                    Ok(task) => {
                        let repeat=task.repeat();
                        match tabs.adopt_task(task) {
                            Ok(_) => { self.last_started=Some(repeat);started = true; self.open = false; self.status.clear(); }
                            Err(e) => self.status = e.to_string(),
                        }
                    }
                    Err(e) => self.status = e,
                }
            }
            // On stale/cancelled result, drop any child returned by worker.
        }
        if changed { ctx.request_repaint(); }
        if self.busy() { ctx.request_repaint_after(Duration::from_millis(25)); }
        started
    }
    pub(super) fn show(&mut self, ctx: &egui::Context, has_room: bool) {
        if !self.open { return; }
        let paint = paint_palette(ctx);
        let mut visible = true;
        let screen = ctx.screen_rect();
        egui::Window::new("Tasks: Review Workspace Tasks")
            .id(egui::Id::new("fe-task-review-picker"))
            .title_bar(false).collapsible(false).resizable(false).default_width(500.)
            .default_pos(egui::pos2(screen.center().x - 250., screen.top() + 42.))
            .frame(egui::Frame::none().fill(paint.widget).stroke(egui::Stroke::new(1.,paint.control_edge))
                .rounding(6.).inner_margin(egui::Margin::same(8.)))
            .open(&mut visible).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Review Workspace Tasks").strong().size(13.));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::debug_panel::ui::icon_action_on(ui, "close", "Close task picker", true, paint.widget) {
                            self.close();
                        }
                    });
                });
                let Some(root) = &self.root else {
                    ui.label("Open one approved folder to review its workspace tasks.");
                    return;
                };
                ui.monospace(root.root().display().to_string());
                if self.plan.is_some() {
                    self.approval_ui(ui, has_room);
                } else {
                    let can_load = !self.busy();
                    if button(ui, paint, "Load .vscode/tasks.json", ButtonKind::Secondary, can_load).clicked() {
                        self.load();
                    }
                    if let Some(label)=self.last_started.as_ref().map(|task|task.label().to_owned()) {
                        if button(ui,paint,"Rerun Last Task",ButtonKind::Secondary,!self.busy()).on_hover_text(label).clicked() {
                            self.request_rerun();
                        }
                    }
                    ui.weak("No task runs on folder open. Shell tasks, dependencies, providers, variables and auto-run are unavailable.");
                    ui.add(egui::TextEdit::singleline(&mut self.query).desired_width(f32::INFINITY)
                        .hint_text("Select task to review").char_limit(256));
                    if let Some(catalog) = &self.catalog {
                        let needle = self.query.to_lowercase();
                        let mut selected = None;
                        egui::ScrollArea::vertical().id_salt("fe-task-records").max_height(260.).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.;
                            for (index, task) in catalog.entries().iter().enumerate() {
                                let supported = task.unsupported_reason().is_none();
                                let label = format!("{}  ·  {}{}", task.label(), task.kind(), if supported { "" } else { " · unsupported" });
                                if !label.to_lowercase().contains(&needle) { continue; }
                                let r = ui.push_id(index, |ui| row_on(ui, Some(if supported { "terminal" } else { "warning" }),
                                    &label, false, supported && !self.busy(), paint.widget)).inner;
                                let r = if let Some(reason) = task.unsupported_reason() { r.on_hover_text(reason) } else { r };
                                if r.clicked() { selected = Some(index); }
                            }
                        });
                        if let Some(index) = selected { self.review(index); }
                    }
                }
                if !self.status.is_empty() { ui.weak(&self.status); }
                if self.launching.is_some()
                    && button(ui, paint, "Cancel task start", ButtonKind::Secondary, true).clicked()
                { self.close(); }
            });
        if !visible { self.close(); }
    }
    fn approval_ui(&mut self, ui: &mut egui::Ui, has_room: bool) {
        let paint = paint_palette(ui.ctx());
        let plan = self.plan.as_ref().unwrap();
        ui.label(egui::RichText::new(format!("Run task: {}", plan.label())).strong());
        ui.label("Exact canonical executable:");
        ui.monospace(plan.executable().display().to_string());
        ui.label("Literal arguments (no shell expansion):");
        egui::ScrollArea::vertical().max_height(150.).show(ui, |ui| {
            if plan.args().is_empty() { ui.monospace("(none)"); }
            for (index, arg) in plan.args().iter().enumerate() { ui.monospace(format!("{}: {:?}", index+1, arg)); }
        });
        ui.label("Working directory and restricted HOME:");
        ui.monospace(plan.directory().display().to_string());
        ui.weak("Runs this native process with your account permissions, not a sandbox. Fixed system PATH, TERM=xterm-256color, workspace-root HOME, no inherited tokens or shell profile. The program itself can execute code or modify files.");
        ui.horizontal_wrapped(|ui| {
            if button(ui, paint, "Cancel review", ButtonKind::Secondary, true).clicked() { self.plan = None; }
            if button(ui, paint, "Run reviewed process", ButtonKind::Primary, has_room && !self.busy()).clicked() {
                self.start(has_room);
            }
        });
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::{fs, io::{IsTerminal, Write}, time::Instant};
    fn fixture_root() -> (tempfile::TempDir, Arc<Workspace>) {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join(".vscode")).unwrap();
        // JSON string escaping for the test executable path without a direct
        // serde dependency in the app. Path is required UTF-8 and literal.
        let exe = std::env::current_exe().unwrap().to_str().unwrap().replace('\\', "\\\\").replace('"', "\\\"");
        let config = format!(r#"{{"version":"2.0.0","tasks":[{{"label":"native fixture","type":"process","command":"{exe}","args":["--exact","terminal_panel::task_picker::tests::fixed_ui_task_child","--nocapture"]}},{{"label":"blocked shell","type":"shell","command":"not-executed"}}]}}"#);
        fs::write(temp.path().join(".vscode/tasks.json"), config).unwrap();
        fs::write(temp.path().join(".fe-app-task-fixture"), b"fixed app task").unwrap();
        let root = Arc::new(Workspace::open(temp.path()).unwrap());
        (temp, root)
    }
    fn wait(picker: &mut TaskPicker, tabs: &mut TerminalTabs, ctx: &egui::Context, predicate: impl Fn(&TaskPicker, &TerminalTabs) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !predicate(picker,tabs) {
            picker.poll(tabs,ctx);
            tabs.poll();
            assert!(Instant::now() < deadline, "task picker timed out: {}", picker.status);
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn fixed_ui_task_child() {
        let cwd = std::env::current_dir().unwrap();
        if !std::io::stdin().is_terminal()
            || std::env::var_os("HOME").as_deref() != Some(cwd.as_os_str())
            || fs::read(cwd.join(".fe-app-task-fixture")).ok().as_deref() != Some(b"fixed app task")
        { return; }
        fs::write(cwd.join("executed"), b"fixed app task").unwrap();
        println!("NATIVE_TASK_OK");
        std::io::stdout().flush().unwrap();
    }
    #[test]
    fn picker_is_inert_until_load_review_and_explicit_start() {
        let _scenario = crate::terminal_panel::pty_fixture_guard();
        let (_temp, root) = fixture_root();
        let ctx = egui::Context::default();
        crate::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let mut picker = TaskPicker::default();
        let mut tabs = TerminalTabs::default();
        picker.sync_scope(Some(&root));
        picker.open();
        let _ = ctx.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |_| {});
            picker.show(c, tabs.has_room());
        });
        assert!(picker.catalog.is_none() && !picker.busy() && tabs.all().is_empty());
        picker.load();
        wait(&mut picker,&mut tabs,&ctx, |p,_| p.loading.is_none());
        assert_eq!(picker.catalog.as_ref().unwrap().entries().len(), 2);
        picker.review(0);
        wait(&mut picker,&mut tabs,&ctx, |p,_| p.reviewing.is_none());
        assert!(picker.plan.is_some(), "{}", picker.status);
        assert!(!root.root().join("executed").exists() && tabs.all().is_empty());
        picker.start(tabs.has_room()); // Explicit Run reviewed process action.
        wait(&mut picker,&mut tabs,&ctx, |_,t| t.active().is_some_and(|tab| tab.session().status().is_finished()));
        let tab = tabs.active().unwrap();
        assert_eq!(tab.task_label(), Some("native fixture"));
        assert!(tab.session().model().contents().contains("NATIVE_TASK_OK"));
        assert_eq!(fs::read(root.root().join("executed")).unwrap(), b"fixed app task");
    }
    #[test]
    fn rerun_last_task_requires_fresh_native_review_and_invalidates_changed_root() {
        let _scenario = crate::terminal_panel::pty_fixture_guard();
        let (_temp,root)=fixture_root();
        let (_other,replacement)=fixture_root();
        let ctx=egui::Context::default();
        let mut picker=TaskPicker::default();let mut tabs=TerminalTabs::default();
        picker.sync_scope(Some(&root));picker.request_rerun();
        assert!(picker.open&&!picker.busy()&&picker.plan.is_none()&&tabs.all().is_empty());
        picker.load();wait(&mut picker,&mut tabs,&ctx,|p,_|p.loading.is_none());
        picker.review(0);wait(&mut picker,&mut tabs,&ctx,|p,_|p.reviewing.is_none());
        picker.start(true);wait(&mut picker,&mut tabs,&ctx,|_,t|t.active().is_some_and(|tab|tab.session().status().is_finished()));
        assert_eq!(picker.last_started.as_ref().unwrap().label(),"native fixture");
        let id=tabs.active_id().unwrap();assert!(tabs.dismiss_finished(id));
        fs::remove_file(root.root().join("executed")).unwrap();
        picker.request_rerun();wait(&mut picker,&mut tabs,&ctx,|p,_|p.reviewing.is_none());
        assert!(picker.open&&picker.plan.is_some()&&tabs.all().is_empty());
        assert!(!root.root().join("executed").exists());
        picker.close();assert!(picker.last_started.is_some());
        picker.request_rerun();wait(&mut picker,&mut tabs,&ctx,|p,_|p.reviewing.is_none());
        picker.start(true);wait(&mut picker,&mut tabs,&ctx,|_,t|t.active().is_some_and(|tab|tab.session().status().is_finished()));
        assert!(root.root().join("executed").exists());
        let id=tabs.active_id().unwrap();assert!(tabs.dismiss_finished(id));
        fs::remove_file(root.root().join("executed")).unwrap();
        fs::write(root.root().join(".vscode/tasks.json"),b"{\"version\":\"2.0.0\",\"tasks\":[]}").unwrap();
        picker.request_rerun();wait(&mut picker,&mut tabs,&ctx,|p,_|p.reviewing.is_none());
        assert!(picker.plan.is_none()&&picker.status.contains("changed")&&tabs.all().is_empty());
        picker.sync_scope(Some(&replacement));picker.request_rerun();
        assert!(picker.last_started.is_none()&&picker.plan.is_none()&&!picker.busy());
        assert!(!root.root().join("executed").exists()&&!replacement.root().join("executed").exists());
    }
    #[test]
    fn real_command_palette_rerun_opens_review_of_last_adopted_native_task() {
        let _scenario = crate::terminal_panel::pty_fixture_guard();
        let (_temp,root)=fixture_root();
        let ctx=egui::Context::default();
        let mut app=crate::App::new(&ctx,Some(root.root().to_owned()));
        app.act(crate::Action::Tasks);
        {
            let panel=&mut app.terminal;
            panel.tasks.load();wait(&mut panel.tasks,&mut panel.tabs,&ctx,|p,_|p.loading.is_none());
            panel.tasks.review(0);wait(&mut panel.tasks,&mut panel.tabs,&ctx,|p,_|p.reviewing.is_none());
            panel.tasks.start(true);wait(&mut panel.tasks,&mut panel.tabs,&ctx,|_,t|t.active().is_some_and(|tab|tab.session().status().is_finished()));
            let id=panel.tabs.active_id().unwrap();assert!(panel.tabs.dismiss_finished(id));
        }
        fs::remove_file(root.root().join("executed")).unwrap();
        app.act(crate::Action::Panel);assert!(!app.panel);
        let frame=|app:&mut crate::App,events:Vec<egui::Event>| {
            let _=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),events,..Default::default()},|c|app.draw(c));
        };
        app.act(crate::Action::Commands);frame(&mut app,vec![]);
        frame(&mut app,vec![egui::Event::Text("Tasks: Rerun Last Task".into())]);
        assert!(app.query.contains("Rerun Last Task"));
        frame(&mut app,vec![egui::Event::Key{key:egui::Key::Enter,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE}]);
        assert!(app.palette.is_none()&&app.panel&&app.panel_mode==crate::PanelMode::Terminal);
        let panel=&mut app.terminal;
        wait(&mut panel.tasks,&mut panel.tabs,&ctx,|p,_|p.reviewing.is_none());
        assert!(panel.tasks.open&&panel.tasks.plan.is_some()&&panel.tabs.all().is_empty());
        assert!(!root.root().join("executed").exists(),"palette dispatch must only review, not run");
    }
    #[test]
    fn changing_root_discards_pending_or_completed_task_review() {
        let _scenario = crate::terminal_panel::pty_fixture_guard();
        let (_temp, root) = fixture_root();
        let (_other, replacement) = fixture_root();
        let ctx = egui::Context::default();
        let mut picker = TaskPicker::default();
        let mut tabs = TerminalTabs::default();
        picker.sync_scope(Some(&root));
        picker.open();
        picker.load();
        wait(&mut picker,&mut tabs,&ctx, |p,_| p.loading.is_none());
        picker.review(0);
        picker.sync_scope(Some(&replacement));
        wait(&mut picker,&mut tabs,&ctx, |p,_| p.reviewing.is_none());
        assert!(picker.plan.is_none() && picker.catalog.is_none() && tabs.all().is_empty());
        picker.start(true);
        assert!(!picker.starting() && !root.root().join("executed").exists());
    }
}
