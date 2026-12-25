//! Independent explicit local launch review. Optional launch.json catalog is
//! inert until a row is reviewed and an exact target separately approved.
//! No target discovery, attach, shell interpolation, tasks or automatic launch.
use crate::{chrome::paint_palette, theme_ui::{button,ButtonKind}};
use eframe::egui;
use fe_dap::{Action, ApprovedTarget, Event, LocalDebugSession, Phase, SessionId, State, TargetSelection, TargetStatus, Update};
use fe_workspace::Workspace;
use super::launch_catalog::{self, Catalog};
use std::{path::PathBuf, sync::{mpsc::{self,Receiver,TryRecvError},Arc},thread};

type Result<T> = std::result::Result<T,String>;
struct Job<T> {
    root: Arc<Workspace>,
    session: SessionId,
    rx: Receiver<Result<T>>,
}
impl<T> Job<T> {
    fn poll(&self) -> Option<Result<T>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(Err("Target review worker stopped.".into())),
            Err(TryRecvError::Empty) => None,
        }
    }
}
struct ConfigOrigin {
    catalog: Arc<Catalog>,
    index: usize,
    adapter_id: String,
}
struct Candidate {
    selection: TargetSelection,
    origin: Option<ConfigOrigin>,
}
struct Review {
    candidate: Candidate,
    root: Arc<Workspace>,
    session: SessionId,
}
#[derive(Default)]
pub(super) struct TargetPanel {
    root: Option<Arc<Workspace>>,
    open: bool,
    program: String,
    argv: String,
    catalog: Option<Arc<Catalog>>,
    loading: Option<Job<Arc<Catalog>>>,
    reviewing: Option<Job<Candidate>>,
    review: Option<Review>,
    confirming: Option<Job<ApprovedTarget>>,
    discard_review: bool,
    submitted: bool,
    configuration_submitted: bool,
    status: String,
}
impl TargetPanel {
    pub(super) fn sync(&mut self, root: Option<&Arc<Workspace>>) {
        let same = match (&self.root, root) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a,b),
            _ => false,
        };
        if same { return; }
        self.cancel_review();
        self.root = root.cloned();
        self.program.clear();
        self.argv.clear();
        self.open = false;
    }
    #[cfg(target_os="macos")]
    pub(super) fn menu_blocks_actions(&self)->bool {
        self.open || self.review.is_some() || self.has_work()
    }
    pub(super) fn has_work(&self) -> bool { self.loading.is_some() || self.reviewing.is_some() || self.confirming.is_some() }
    pub(super) fn reset_session(&mut self) {
        self.cancel_review();
        self.submitted = false;
        self.configuration_submitted = false;
        self.status.clear();
        self.open = false;
    }
    fn cancel_review(&mut self) {
        self.review = None;
        self.catalog = None;
        self.discard_review |= self.has_work();
    }
    pub(super) fn can_review(&self, session: &LocalDebugSession) -> bool {
        let s = session.snapshot();
        self.root.is_some() && !self.has_work() && !self.submitted
            && s.phase == Phase::Active && s.target == TargetStatus::None
            && matches!(s.state, State::AwaitingInitialized | State::Configuring)
    }
    pub(super) fn open_review(&mut self) { self.open = true; }
    fn argv(text: &str) -> Vec<String> {
        if text.is_empty() { Vec::new() }
        else { text.split('\n').map(str::to_owned).collect() }
    }
    fn begin_review(&mut self, session: &LocalDebugSession) {
        if !self.can_review(session) { return; }
        let Some(root) = self.root.clone() else { return };
        self.review = None;
        self.discard_review = false;
        let program = PathBuf::from(&self.program);
        let args = Self::argv(&self.argv);
        let worker_root = root.clone();
        let (tx,rx) = mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-dap-target-review".into()).spawn(move || {
            let result = launch_catalog::inspect_target(&worker_root,&program,args)
                .map(|selection|Candidate {selection,origin:None});
            let _ = tx.send(result);
        }) {
            Ok(_) => {
                self.reviewing = Some(Job { root,session:session.id(),rx });
                self.status = "Inspecting only the selected native target and root…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn load_catalog(&mut self,session:&LocalDebugSession,adapter_id:&str) {
        if !self.can_review(session) {return;}
        let Some(root)=self.root.clone() else{return;};
        let worker_root=root.clone();let adapter_id=adapter_id.to_owned();
        self.catalog=None;self.review=None;self.discard_review=false;
        let (tx,rx)=mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-dap-launch-catalog".into()).spawn(move||{
            let _=tx.send(Catalog::load(worker_root,&adapter_id).map(Arc::new));
        }) {
            Ok(_)=>{self.loading=Some(Job{root,session:session.id(),rx});self.status="Reading only .vscode/launch.json…".into();}
            Err(e)=>self.status=e.to_string(),
        }
    }
    fn begin_catalog_review(&mut self,session:&LocalDebugSession,adapter_id:&str,index:usize) {
        if !self.can_review(session){return;}
        let (Some(root),Some(catalog))=(self.root.clone(),self.catalog.clone())else{return;};
        if !catalog.belongs(&root,adapter_id)||catalog.rows().get(index).is_none_or(|entry|entry.unsupported().is_some()){return;}
        self.review=None;self.discard_review=false;
        let worker_root=root.clone();let adapter_id=adapter_id.to_owned();
        let (tx,rx)=mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-dap-launch-config-review".into()).spawn(move||{
            let result=catalog.review(index,&worker_root,&adapter_id).map(|selection|Candidate {
                selection,origin:Some(ConfigOrigin{catalog,index,adapter_id}),
            });
            let _=tx.send(result);
        }) {
            Ok(_)=>{self.reviewing=Some(Job{root,session:session.id(),rx});self.status="Rechecking launch.json and inspecting exact native target…".into();}
            Err(e)=>self.status=e.to_string(),
        }
    }
    fn confirm(&mut self, session: &LocalDebugSession) {
        if !self.can_review(session) { return; }
        let Some(review) = self.review.take() else { return };
        if review.session != session.id() || !self.root.as_ref().is_some_and(|r| Arc::ptr_eq(r,&review.root)) {
            return;
        }
        let root = review.root;
        let worker_root = root.clone();
        let id = review.session;
        let (tx,rx) = mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-dap-target-approval".into()).spawn(move || {
            let result = (|| {
                launch_catalog::verify_root(&worker_root)?;
                let Candidate{selection,origin}=review.candidate;
                if let Some(origin)=origin {origin.catalog.recheck(&worker_root,&origin.adapter_id)?;}
                let program = selection.executable().to_owned();
                let cwd = selection.directory().to_owned();
                let args = selection.args().to_vec();
                selection.confirm(id,&program,&cwd,&args,true).map_err(|e|e.to_string())
            })();
            let _ = tx.send(result);
        }) {
            Ok(_) => {
                self.confirming = Some(Job { root,session:id,rx });
                self.status = "Rechecking the exact target approval…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub(super) fn poll(&mut self, session: Option<&LocalDebugSession>) -> bool {
        let mut changed = false;
        if let Some(result)=self.loading.as_ref().and_then(Job::poll) {
            let job=self.loading.take().unwrap();changed=true;
            let discarded=std::mem::take(&mut self.discard_review);
            if !discarded&&self.open&&session.is_some_and(|s|s.id()==job.session)
                &&self.root.as_ref().is_some_and(|r|Arc::ptr_eq(r,&job.root)) {
                match result {
                    Ok(catalog)=>{self.status=format!("{} launch configuration(s). Select a supported row to review.",catalog.rows().len());self.catalog=Some(catalog);}
                    Err(e)=>self.status=super::native::message_literal(&e),
                }
            }
        }
        if let Some(result) = self.reviewing.as_ref().and_then(Job::poll) {
            let job = self.reviewing.take().unwrap();
            changed = true;
            let discarded = std::mem::take(&mut self.discard_review);
            if !discarded && self.open && session.is_some_and(|s| s.id() == job.session)
                && self.root.as_ref().is_some_and(|r| Arc::ptr_eq(r,&job.root)) {
                match result {
                    Ok(candidate) => {
                        self.review = Some(Review { candidate, root:job.root,session:job.session });
                        self.status = "Review exact local launch payload before approving.".into();
                    }
                    Err(e) => self.status = super::native::message_literal(&e),
                }
            }
        }
        if let Some(result) = self.confirming.as_ref().and_then(Job::poll) {
            let job = self.confirming.take().unwrap();
            changed = true;
            let discarded = std::mem::take(&mut self.discard_review);
            if !discarded && self.open && self.root.as_ref().is_some_and(|r| Arc::ptr_eq(r,&job.root)) {
                if let Some(session) = session.filter(|s| s.id()==job.session && self.can_review(s)) {
                    match result {
                        Ok(approval) => match session.submit(Action::LaunchTarget(approval)) {
                            Ok(()) => {
                                self.submitted=true;
                                self.open=false;
                                self.status="Reviewed launch request submitted to the trusted adapter.".into();
                            }
                            Err(e) => self.status=e.to_string(),
                        },
                        Err(e) => self.status=super::native::message_literal(&e),
                    }
                }
            }
        }
        changed
    }
    pub(super) fn event(&mut self, event: &Event) {
        match event {
            Event::ActionRejected { command:"launch",reason } => {
                self.submitted=false;
                self.status=super::native::message_literal(reason);
            }
            Event::Update(Update::LaunchAccepted) => {
                self.status="Adapter acknowledged the reviewed target launch.".into();
            }
            Event::ActionRejected { command:"configurationDone",reason } => {
                self.configuration_submitted=false;
                self.status=super::native::message_literal(reason);
            }
            Event::Update(Update::Configured) => self.status="Adapter acknowledged target configuration.".into(),
            _=>{}
        }
    }
    pub(super) fn configure(&mut self,session:&LocalDebugSession) {
        if self.configuration_submitted || !session.snapshot().configuration_ready { return; }
        match session.submit(Action::ConfigurationDone { explicitly_requested:true }) {
            Ok(())=>{ self.configuration_submitted=true; self.status="Finish configuration requested.".into(); }
            Err(e)=>self.status=e.to_string(),
        }
    }
    pub(super) fn show_status(&mut self,ui:&mut egui::Ui,session:&LocalDebugSession,source_ready:bool) {
        let paint=paint_palette(ui.ctx());
        egui::Frame::none().inner_margin(egui::Margin {left:12.,right:12.,top:8.,bottom:8.}).show(ui,|ui| {
            let snapshot=session.snapshot();
            if snapshot.target==TargetStatus::None {
                if super::ui::primary(ui,"Review Launch Target…",self.can_review(session)) { self.open_review(); }
                ui.label(egui::RichText::new("Common local-native launch profile. Review a launch.json configuration or enter a target manually. Attach is unavailable.").size(12.).color(paint.dim));
            } else if snapshot.configuration_ready {
                ui.label(egui::RichText::new("Adapter ready for source breakpoints. Finish configuration explicitly.").size(12.).color(paint.dim));
                if super::ui::primary(ui,"Finish Debug Configuration",source_ready && !self.configuration_submitted) { self.configure(session); }
            } else {
                ui.label(egui::RichText::new(match snapshot.target {
                    TargetStatus::LaunchPending=>"Waiting for reviewed launch acknowledgment…",
                    TargetStatus::AwaitingConfiguration=>"Waiting for adapter configuration…",
                    TargetStatus::Active=>"Reviewed target controls available.",
                    TargetStatus::None=>"No reviewed target.",
                }).size(12.).color(paint.dim));
            }
            if !self.status.is_empty() { ui.label(egui::RichText::new(&self.status).size(12.).color(paint.dim)); }
        });
    }
    pub(super) fn show_overlay(&mut self,ctx:&egui::Context,session:Option<&LocalDebugSession>,adapter_id:Option<&str>) {
        if !self.open { return; }
        let Some(session)=session else { self.open=false; self.cancel_review(); return };
        let mut open=true;
        let paint=paint_palette(ctx);
        egui::Window::new("Review Local Debug Target").collapsible(false).resizable(false).default_width(460.)
            .open(&mut open).show(ctx,|ui| {
                let Some(root)=&self.root else { ui.label("Select one approved workspace folder.");return; };
                ui.label("Common local native launch profile");
                ui.monospace(root.root().display().to_string());
                let enabled=self.can_review(session);
                if let Some(adapter_id)=adapter_id {
                    ui.label(format!("Connected adapter: {adapter_id}"));
                    if button(ui,paint,"Load .vscode/launch.json",ButtonKind::Secondary,enabled).clicked(){self.load_catalog(session,adapter_id);}
                    if let Some(catalog)=&self.catalog {
                        if catalog.unsupported_auxiliary(){ui.weak("Compounds and inputs are not supported; only standalone reviewed launch configurations are listed.");}
                        let mut selected=None;
                        egui::ScrollArea::vertical().id_salt("fe-dap-launch-catalog").max_height(144.).show(ui,|ui| {
                            for (index,entry) in catalog.rows().iter().enumerate() {
                                let supported=entry.unsupported().is_none();
                                let label=format!("{} · {}{}",entry.name(),entry.kind(),if supported{""}else{" · unsupported"});
                                let response=ui.push_id(index,|ui|super::ui::row_on(ui,Some(if supported{"debug-alt"}else{"warning"}),&label,false,enabled&&supported,paint.widget)).inner;
                                let response=if let Some(reason)=entry.unsupported(){response.on_hover_text(reason)}else{response.on_hover_text("Review this exact launch configuration")};
                                if response.clicked(){selected=Some(index);}
                            }
                        });
                        if let Some(index)=selected{self.begin_catalog_review(session,adapter_id,index);}
                    }
                }
                ui.separator();ui.label("Or enter a native target manually");
                let old=(self.program.clone(),self.argv.clone());
                ui.add_enabled(enabled,egui::TextEdit::singleline(&mut self.program).hint_text("/absolute/path/to/compiled/program").char_limit(4096).desired_width(f32::INFINITY));
                ui.label("Literal argv, one argument per line (spaces preserved):");
                ui.add_enabled(enabled,egui::TextEdit::multiline(&mut self.argv).desired_width(f32::INFINITY).desired_rows(3).char_limit(16384));
                if old.0!=self.program || old.1!=self.argv { self.review=None; }
                if button(ui,paint,"Review target executable",ButtonKind::Secondary,enabled && !self.program.is_empty()).clicked() { self.begin_review(session); }
                if let Some(review)=&self.review {
                    ui.separator();
                    ui.label("Approve sending this exact launch payload?");
                    if let Some(origin)=&review.candidate.origin {
                        ui.weak(format!("launch.json · {}",origin.catalog.rows()[origin.index].name()));
                    }
                    let selection=&review.candidate.selection;
                    ui.monospace(selection.executable().display().to_string());
                    ui.monospace(format!("cwd: {}",selection.directory().display()));
                    egui::ScrollArea::vertical().id_salt("fe-dap-review-literal-args").max_height(100.).show(ui,|ui| {
                        if selection.args().is_empty(){ui.weak("No arguments");}
                        for (index,arg) in selection.args().iter().enumerate(){ui.monospace(format!("arg {}: {:?}",index+1,arg));}
                    });
                    ui.label("stopOnEntry: true · noDebug: false");
                    ui.weak("This requests actual execution by your trusted native adapter with your OS permissions. The adapter is not sandboxed and may decline or interpret this common payload differently.");
                    if super::ui::primary(ui,"Run Reviewed Target",enabled) { self.confirm(session); }
                }
                ui.weak("No automatic launch.json execution, preLaunchTask, shell, dynamic variables, environment overrides, restart or attach.");
                if !self.status.is_empty() { ui.weak(&self.status); }
            });
        if !open { self.open=false; self.cancel_review(); }
    }
}

#[cfg(all(test, feature="debug-fixture"))]
mod tests {
    use super::*;
    use fe_dap::{AdapterSelection,Timeouts};
    use std::{env,fs,io::Read,os::unix::fs::PermissionsExt,time::{Duration,Instant}};
    #[test]
    fn launch_json_load_review_and_changed_stamp_refuse_then_exact_fixture_launch() {
        let target=tempfile::tempdir().unwrap();
        let root=Arc::new(Workspace::open(target.path()).unwrap());
        fs::create_dir(root.root().join(".vscode")).unwrap();
        let program=root.root().join("header-only-debug-target");
        let mut magic=[0;4];
        fs::File::open(env::current_exe().unwrap()).unwrap().read_exact(&mut magic).unwrap();
        fs::write(&program,magic).unwrap();
        fs::set_permissions(&program,fs::Permissions::from_mode(0o700)).unwrap();
        let path=root.root().join(".vscode/launch.json");
        let config=r#"{"version":"0.2.0","configurations":[{"name":"fixed launch","type":"launch-target","request":"launch","program":"${workspaceFolder}/header-only-debug-target","args":["literal argument"],"cwd":"${workspaceFolder}"},{"name":"unsupported task","type":"launch-target","request":"launch","program":"${workspaceFolder}/header-only-debug-target","preLaunchTask":"never-run"}]}"#;
        fs::write(&path,config).unwrap();
        let fixture=env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("fe-dap-fixture");
        let adapter_review=AdapterSelection::inspect_selected(&fixture).unwrap();
        let shown=adapter_review.canonical_path().to_owned();
        let adapter=LocalDebugSession::start(adapter_review.confirm(&shown,true).unwrap(),"launch-target",true,Timeouts::default()).unwrap();
        let mut panel=TargetPanel::default();panel.sync(Some(&root));panel.open_review();
        let wait=|panel:&mut TargetPanel,condition:&dyn Fn(&TargetPanel)->bool| {
            let deadline=Instant::now()+Duration::from_secs(20);
            while !condition(panel) {
                panel.poll(Some(&adapter));while let Some(event)=adapter.try_event(){panel.event(&event);}
                assert!(Instant::now()<deadline,"launch catalog timeout: {} {:?}",panel.status,adapter.snapshot());
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut panel,&|_|adapter.snapshot().state==State::AwaitingInitialized);
        assert!(panel.catalog.is_none()&&panel.review.is_none());
        panel.load_catalog(&adapter,"launch-target");wait(&mut panel,&|p|p.loading.is_none());
        assert_eq!(panel.catalog.as_ref().unwrap().rows().len(),2);
        assert!(panel.catalog.as_ref().unwrap().rows()[1].unsupported().is_some());
        assert_eq!(adapter.snapshot().target,TargetStatus::None,"catalog load must not launch");
        panel.begin_catalog_review(&adapter,"wrong-adapter",0);assert!(!panel.has_work());
        panel.begin_catalog_review(&adapter,"launch-target",1);assert!(!panel.has_work());
        panel.begin_catalog_review(&adapter,"launch-target",0);wait(&mut panel,&|p|p.reviewing.is_none());
        assert!(panel.review.as_ref().unwrap().candidate.origin.is_some());
        assert_eq!(panel.review.as_ref().unwrap().candidate.selection.executable(),program);
        assert_eq!(adapter.snapshot().target,TargetStatus::None,"review must not launch");
        fs::write(&path,format!("{config}\n")).unwrap();
        panel.confirm(&adapter);wait(&mut panel,&|p|p.confirming.is_none());
        assert!(panel.status.contains("changed"),"{}",panel.status);
        assert_eq!(adapter.snapshot().target,TargetStatus::None,"config replacement must block launch");
        panel.load_catalog(&adapter,"launch-target");wait(&mut panel,&|p|p.loading.is_none());
        panel.begin_catalog_review(&adapter,"launch-target",0);wait(&mut panel,&|p|p.reviewing.is_none());
        panel.confirm(&adapter);wait(&mut panel,&|_|adapter.snapshot().configuration_ready);
        panel.configure(&adapter);wait(&mut panel,&|_|adapter.snapshot().target==TargetStatus::Active);
        assert_eq!(adapter.snapshot().state,State::Stopped);
        adapter.abort();wait(&mut panel,&|_|adapter.snapshot().phase.terminal());
        assert!(adapter.snapshot().reaped);
    }
    #[test]
    fn target_panel_requires_separate_review_and_launch_then_explicit_finish() {
        let target=tempfile::tempdir().unwrap();
        let root=Arc::new(Workspace::open(target.path()).unwrap());
        let program=root.root().join("header-only-debug-target");
        let mut magic=[0;4];
        fs::File::open(env::current_exe().unwrap()).unwrap().read_exact(&mut magic).unwrap();
        fs::write(&program,magic).unwrap();
        fs::set_permissions(&program,fs::Permissions::from_mode(0o700)).unwrap();
        let fixture=env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("fe-dap-fixture");
        let review=AdapterSelection::inspect_selected(&fixture).unwrap();
        let shown=review.canonical_path().to_owned();
        let adapter=LocalDebugSession::start(review.confirm(&shown,true).unwrap(),"launch-target",true,Timeouts::default()).unwrap();
        let mut panel=TargetPanel::default();
        panel.sync(Some(&root));
        panel.open_review();
        panel.program=program.to_str().unwrap().into();
        panel.argv="literal argument".into();
        let wait=|panel:&mut TargetPanel,condition:&dyn Fn(&TargetPanel)->bool| {
            let until=Instant::now()+Duration::from_secs(20);
            while !condition(panel) {
                panel.poll(Some(&adapter));
                while let Some(event)=adapter.try_event() {panel.event(&event);}
                assert!(Instant::now()<until,"target panel timeout: {} {:?}",panel.status,adapter.snapshot());
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut panel,&|_|adapter.snapshot().state==State::AwaitingInitialized);
        assert_eq!(adapter.snapshot().target,TargetStatus::None);
        panel.confirm(&adapter);
        assert!(!panel.has_work());
        panel.begin_review(&adapter);
        wait(&mut panel,&|p|p.reviewing.is_none());
        assert!(panel.review.is_some(),"{}",panel.status);
        assert_eq!(adapter.snapshot().target,TargetStatus::None);
        let replaced=Arc::new(Workspace::open(root.root()).unwrap());
        panel.sync(Some(&replaced));
        panel.confirm(&adapter);
        assert!(!panel.has_work() && panel.review.is_none());
        assert_eq!(adapter.snapshot().target,TargetStatus::None);
        panel.sync(Some(&root));
        panel.open_review();
        panel.program=program.to_str().unwrap().into();
        panel.argv="literal argument".into();
        panel.begin_review(&adapter);
        wait(&mut panel,&|p|p.reviewing.is_none());
        panel.confirm(&adapter);
        wait(&mut panel,&|_|adapter.snapshot().configuration_ready);
        assert_eq!(adapter.snapshot().target,TargetStatus::LaunchPending);
        panel.configure(&adapter);
        wait(&mut panel,&|_|adapter.snapshot().target==TargetStatus::Active);
        assert_eq!(adapter.snapshot().state,State::Stopped);
        adapter.abort();
        wait(&mut panel,&|_|adapter.snapshot().phase.terminal());
        assert!(adapter.snapshot().reaped);
    }
}
