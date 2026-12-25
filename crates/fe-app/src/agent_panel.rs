//! Native independent Ask and Agent tasks, styled as chat's request/response transcript
//! and bottom input composer. The explicit review is the only launch path.
use fe_agent::{Kind,ReviewedAsk,Run,Snapshot,Status,TaskMode,MAX_PROMPT_BYTES,verify_workspace};
use fe_workspace::Workspace;
use std::sync::{Arc,Weak};
use crate::theme_ui::{self,ButtonKind,PaintPalette};
use eframe::egui::{self,Color32,RichText,Vec2};
use std::path::{Path,PathBuf};

#[derive(Default)]
pub struct AgentPanel{
    pub open:bool,
    mode:TaskMode,
    program:Option<PathBuf>,
    root_override:Option<PathBuf>,
    prompt:String,
    review:Option<ReviewedAsk>,
    review_source:Option<PathBuf>,
    review_workspace:Option<Weak<Workspace>>,
    sent_workspace:Option<Weak<Workspace>>,
    run:Option<Run>,
    snapshot:Option<Snapshot>,
    sent:Option<(PathBuf,String,TaskMode)>,
    error:Option<String>,
    focus:bool,
    scm_review:bool,
}
fn native_candidate(root:&Path)->Option<PathBuf>{
    #[cfg(target_os="macos")]let os="darwin";
    #[cfg(target_os="linux")]let os="linux";
    #[cfg(not(any(target_os="macos",target_os="linux")))]let os="unsupported";
    let (arch,triplet_arch)=match std::env::consts::ARCH{"aarch64"=>("arm64","aarch64"),"x86_64"=>("x64","x86_64"),_=>return None};
    let target=if os=="darwin"{format!("{triplet_arch}-apple-darwin")}else{format!("{triplet_arch}-unknown-linux-musl")};
    let mut candidates=vec![];
    if let Some(home)=std::env::var_os("HOME"){
        for prefix in [".npm-global",".local"] {
            candidates.push(PathBuf::from(&home).join(prefix).join("lib/node_modules/@openai/codex/node_modules")
                .join(format!("@openai/codex-{os}-{arch}/vendor/{target}/bin/codex")));
        }
    }
    candidates.extend(["/opt/homebrew/bin/codex","/usr/local/bin/codex","/usr/bin/codex"].map(PathBuf::from));
    // Probe only these bounded native executable candidates after the user
    // pressed Detect. No configuration, authentication, PATH or project scan.
    candidates.into_iter().find_map(|p|ReviewedAsk::review(&p,root,"Review only".into()).ok().map(|r|r.executable().to_owned()))
}
fn same_workspace(bound:&Option<Weak<Workspace>>,current:Option<&Arc<Workspace>>)->bool{
    bound.as_ref().and_then(Weak::upgrade).zip(current)
        .is_some_and(|(approved,active)|Arc::ptr_eq(&approved,active))
}
fn live_workspace(bound:&Option<Weak<Workspace>>,current:Option<&Arc<Workspace>>)->bool{
    same_workspace(bound,current)&&current.is_some_and(|workspace|
        workspace.root_identity().is_ok_and(|identity|verify_workspace(workspace.root(),identity).is_ok()))
}
impl AgentPanel{
    #[cfg(target_os="macos")]
    pub(crate) fn menu_blocks_actions(&self)->bool { self.review.is_some() }

    pub fn focus(&mut self){self.open=true;self.focus=true;}
    pub fn take_scm_review(&mut self)->bool{std::mem::take(&mut self.scm_review)}
    pub fn poll(&mut self,ctx:&egui::Context,current:Option<&Arc<Workspace>>,dirty_editor:bool){
        let Some(run)=self.run.as_ref()else{return;};let now=run.snapshot();
        // Provider worker also checks the held physical identity against the
        // pathname every 100 ms. This catches app-scope switches immediately,
        // even when the newly selected workspace has the same spelling.
        if now.status.active()&&self.sent.as_ref().is_some_and(|(_,_,mode)|*mode==TaskMode::Agent&&(dirty_editor||!same_workspace(&self.sent_workspace,current))){
            run.cancel();self.error=Some("Agent stopped because the workspace or unsaved editor content changed. Disk edits already made may remain; review Source Control.".into());
        }
        if self.snapshot.as_ref().is_none_or(|old|old.revision!=now.revision){self.snapshot=Some(now);}
        if self.snapshot.as_ref().is_some_and(|s|s.status.active()){ctx.request_repaint_after(std::time::Duration::from_millis(40));}
        else{self.run=None;}
    }
    fn running(&self)->bool{self.run.is_some()}
    fn workspace(&self,current:Option<&Arc<Workspace>>)->Option<PathBuf>{
        let selected=current.map(|w|w.root().to_owned());
        if self.mode==TaskMode::Agent{selected}else{self.root_override.clone().or(selected)}
    }
    fn invalidate_review(&mut self){self.review=None;self.review_source=None;self.review_workspace=None;self.error=None;}
    fn prepare(&mut self,current:Option<&Arc<Workspace>>,write_blocked:bool){
        self.error=None;
        if self.mode==TaskMode::Agent&&write_blocked{self.error=Some("Agent requires one ordinary open workspace and no dirty or externally conflicted editors.".into());return;}
        let Some(root)=self.workspace(current)else{self.error=Some("Choose a local workspace first.".into());return;};
        let Some(program)=self.program.as_ref()else{self.error=Some("Choose the native Codex binary first.".into());return;};
        let result=if self.mode==TaskMode::Agent{
            let Some(workspace)=current else{return;};
            workspace.root_identity().and_then(|identity|
                ReviewedAsk::review_agent(program,workspace.root(),self.prompt.clone(),identity))
        }else{ReviewedAsk::review(program,&root,self.prompt.clone())};
        match result{Ok(r)=>{
            self.review_workspace=if r.mode()==TaskMode::Agent{current.map(Arc::downgrade)}else{None};
            self.review=Some(r);self.review_source=Some(root);
        },Err(e)=>self.error=Some(e.to_string())}
    }
    fn start(&mut self,current:Option<&Arc<Workspace>>,write_blocked:bool){
        if self.review.as_ref().is_some_and(|r|r.mode()==TaskMode::Agent&&(write_blocked||self.workspace(current)!=self.review_source||!live_workspace(&self.review_workspace,current))){
            self.invalidate_review();self.error=Some("Workspace or file editor state changed; review again before granting write permission.".into());return;
        }
        let Some(review)=self.review.take()else{return;};self.review_source=None;
        let bound=self.review_workspace.take();let sent=(review.root().to_owned(),review.prompt().to_owned(),review.mode());
        match Run::start(review){
            Ok(run)=>{self.snapshot=Some(run.snapshot());self.run=Some(run);self.sent=Some(sent);self.sent_workspace=bound;self.prompt.clear();self.error=None;}
            Err(error)=>self.error=Some(error.to_string()),
        }
    }
    fn clear_task(&mut self){if !self.running(){self.sent=None;self.sent_workspace=None;self.snapshot=None;self.invalidate_review();}}
    pub fn show(&mut self,ui:&mut egui::Ui,current:Option<&Arc<Workspace>>,p:PaintPalette,write_blocked:bool){
        if self.review.is_some(){
            let same_root=self.workspace(current)==self.review_source;
            if !same_root || (self.mode==TaskMode::Agent&&(write_blocked||!live_workspace(&self.review_workspace,current))){
                self.invalidate_review();self.error=Some("Workspace or file editor state changed. Review the exact folder again.".into());
            }
        }
        let running=self.running();
        ui.scope(|ui|{
            ui.spacing_mut().item_spacing=Vec2::new(6.,6.);
            ui.horizontal(|ui|{
                for mode in [TaskMode::Ask,TaskMode::Agent]{
                    let selected=self.mode==mode;
                    let kind=if selected{ButtonKind::Primary}else{ButtonKind::Secondary};
                    if theme_ui::button(ui,p,mode.title(),kind,!running).clicked()&&!selected{
                        self.mode=mode;self.invalidate_review();
                    }
                }
                ui.label(RichText::new("Codex CLI").size(12.).color(p.fg));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if theme_ui::button(ui,p,"New task",ButtonKind::Secondary,!running).clicked(){self.clear_task();}
                });
            });
            ui.horizontal_wrapped(|ui|{
                if theme_ui::button(ui,p,"Detect Codex",ButtonKind::Secondary,!running).clicked(){
                    self.invalidate_review();
                    self.program=self.workspace(current).as_deref().and_then(native_candidate);
                    if self.program.is_none(){self.error=Some("No native Codex found in standard locations. Select its native executable (not the npm launcher).".into());}
                }
                if theme_ui::button(ui,p,"Browse…",ButtonKind::Secondary,!running).clicked(){
                    if let Some(file)=rfd::FileDialog::new().set_title("Select native Codex executable").pick_file(){self.program=Some(file);self.invalidate_review();}
                }
                if theme_ui::button(ui,p,"Folder…",ButtonKind::Secondary,!running&&self.mode==TaskMode::Ask).clicked(){
                    if let Some(folder)=rfd::FileDialog::new().set_title("Select exact coding-agent workspace").pick_folder(){self.root_override=Some(folder);self.invalidate_review();}
                }
                if self.mode==TaskMode::Ask&&self.root_override.is_some()&&theme_ui::button(ui,p,"Use workspace",ButtonKind::Secondary,!running).clicked(){self.root_override=None;self.invalidate_review();}
            });
            if self.mode==TaskMode::Agent&&write_blocked{
                ui.label(RichText::new("Agent blocked · requires one ordinary workspace and clean, current editors.").size(11.).color(p.dim));
            }
            if let Some(root)=self.workspace(current){
                ui.add(egui::Label::new(RichText::new(root.to_string_lossy()).size(11.).color(p.dim)).truncate()).on_hover_text(root.display().to_string());
            }else{ui.label(RichText::new("No workspace selected").color(p.dim));}
            if let Some(path)=&self.program{
                ui.add(egui::Label::new(RichText::new(format!("Provider · {}",path.display())).size(11.).color(p.dim)).truncate()).on_hover_text(path.display().to_string());
            }
            ui.separator();
            let transcript_height=(ui.available_height()-if self.review.is_some(){90.}else{146.}).max(30.);
            egui::ScrollArea::vertical().id_salt(if self.review.is_some(){"agent-review"}else{"agent-transcript"}).max_height(transcript_height).stick_to_bottom(self.review.is_none()).auto_shrink([false,false]).show(ui,|ui|{
                if self.sent.is_none()&&self.review.is_none(){
                    ui.add_space(18.);
                    ui.vertical_centered(|ui|{
                        let (rect,_)=ui.allocate_exact_size(Vec2::new(34.,34.),egui::Sense::hover());crate::workbench_icons::paint(ui,rect.center(),"comment-discussion",28.,p.dim);
                        ui.label(RichText::new(if self.mode==TaskMode::Ask{"Ask about your code"}else{"Work on your code"}).size(18.).strong().color(p.fg));
                        ui.label(RichText::new(if self.mode==TaskMode::Ask{"Choose a trusted native Codex and a workspace. Ask runs in the provider's read-only command sandbox."}
                            else{"Agent can edit the selected open workspace after explicit permission. Review actual changes in Source Control."}).color(p.dim));
                        ui.label(RichText::new("Independent tasks · no automatic file attachments").size(11.).color(p.dim));
                    });
                }
                if let Some((root,ask,mode))=self.sent.as_ref().filter(|_|self.review.is_none()){
                    ui.label(RichText::new(format!("You · {}",mode.title())).strong().size(12.).color(p.fg));
                    egui::Frame::none().fill(p.control).rounding(4.).inner_margin(egui::Margin::same(8.)).stroke(egui::Stroke::new(1.,p.control_edge))
                        .show(ui,|ui|{ui.set_min_width(ui.available_width());ui.add(egui::Label::new(ask).wrap());});
                    ui.add(egui::Label::new(RichText::new(format!("Workspace · {}",root.display())).size(11.).color(p.dim)).wrap());
                    ui.add_space(9.);ui.label(RichText::new("Codex").size(12.).strong().color(p.fg));
                }
                if let Some(snapshot)=self.snapshot.as_ref().filter(|_|self.review.is_none()){
                    for entry in &snapshot.entries {
                        match entry.kind{
                            Kind::Answer=>{ui.add(egui::Label::new(&entry.text).wrap().selectable(true));}
                            Kind::Command=>{ui.add(egui::Label::new(RichText::new(&entry.text).monospace().size(11.).color(p.dim)).wrap());}
                            Kind::Change=>{ui.add(egui::Label::new(RichText::new(&entry.text).size(12.).color(p.fg)).wrap().selectable(true));}
                            Kind::Tool|Kind::Notice=>{ui.add(egui::Label::new(RichText::new(&entry.text).size(11.).color(p.dim)).wrap());}
                            Kind::Error=>{ui.add(egui::Label::new(RichText::new(&entry.text).color(Color32::LIGHT_RED)).wrap());}
                        }
                    }
                    if snapshot.omitted{ui.label(RichText::new("Some verbose, unsupported or oversized events were omitted.").size(11.).color(p.dim));}
                    if self.sent.as_ref().is_some_and(|(_,_,mode)|*mode==TaskMode::Agent) && !snapshot.status.active(){
                        ui.label(RichText::new("Disk edits may remain even if stopped. Review actual changes and reload affected clean tabs explicitly.").size(11.).color(p.dim));
                        if theme_ui::button(ui,p,"Review Source Control",ButtonKind::Secondary,live_workspace(&self.sent_workspace,current)).clicked(){self.scm_review=true;}
                    }
                    ui.horizontal(|ui|{
                        if snapshot.status.active(){ui.spinner();}
                        ui.label(RichText::new(match snapshot.status{Status::Starting=>"Starting Codex…",Status::Running=>"Working…",Status::Completed=>"Completed",Status::Failed=>"Failed",Status::Cancelled=>"Cancelled"}).size(11.).color(p.dim));
                    });
                }
                if let Some(review)=&self.review{
                    ui.separator();ui.label(RichText::new(if review.mode()==TaskMode::Ask{"Review Ask request"}else{"Review Agent write permission"}).strong().color(p.fg));
                    ui.label(if review.mode()==TaskMode::Ask{"This trusted executable uses your existing Codex authentication. The prompt goes to the provider. Read-only command sandbox prevents ordinary writes, not filesystem reads; the agent can read files and may send relevant code to the provider. Do not use an untrusted binary or a sensitive folder."}
                        else{"Authorizing Agent permits Codex commands to change files on disk in this exact workspace. No per-file approval is requested. Code may be sent to the provider, and the agent can read beyond this folder. No additional writable roots or command network access is granted. Files are not edited through the editor's undo stack. Review Source Control and reload clean changed files explicitly. Do not grant permission to an untrusted executable or sensitive folder."});
                    ui.label(RichText::new("Executable").size(11.).color(p.dim));ui.add(egui::Label::new(review.executable().display().to_string()).wrap().selectable(true));
                    ui.label(RichText::new("Working directory").size(11.).color(p.dim));ui.add(egui::Label::new(review.root().display().to_string()).wrap().selectable(true));
                    ui.label(RichText::new("Exact prompt").size(11.).color(p.dim));ui.add(egui::Label::new(review.prompt()).wrap().selectable(true));
                }
                if let Some(error)=&self.error{ui.add(egui::Label::new(RichText::new(error).color(Color32::LIGHT_RED)).wrap());}
            });
            ui.separator();
            if running {
                if theme_ui::button(ui,p,"Stop task",ButtonKind::Secondary,true).clicked(){if let Some(run)=&self.run{run.cancel();}}
                ui.label(RichText::new(if self.sent.as_ref().is_some_and(|(_,_,mode)|*mode==TaskMode::Agent){"Agent · workspace-write; stopping may leave disk changes"}else{"Ask · read-only sandbox"}).size(11.).color(p.dim));
            }else if self.review.is_some(){
                ui.horizontal_wrapped(|ui|{
                    let label=if self.mode==TaskMode::Agent{"Authorize edits & send"}else{"Send reviewed prompt"};
                    if theme_ui::button(ui,p,label,ButtonKind::Primary,true).clicked(){self.start(current,write_blocked);}
                    if theme_ui::button(ui,p,"Back",ButtonKind::Secondary,true).clicked(){self.invalidate_review();self.focus=true;}
                });
                ui.label(RichText::new("Send is the only action that starts a process.").size(11.).color(p.dim));
            }else{
                egui::Frame::none().fill(p.control).stroke(egui::Stroke::new(1.,p.control_edge)).rounding(4.).inner_margin(egui::Margin::same(6.)).show(ui,|ui|{
                    let response=ui.add(egui::TextEdit::multiline(&mut self.prompt).id(egui::Id::new("coding-agent-prompt")).hint_text("Ask a question about this workspace…").desired_rows(3).desired_width(f32::INFINITY).frame(false).char_limit(MAX_PROMPT_BYTES));
                    if std::mem::take(&mut self.focus){response.request_focus();}
                    if response.changed(){self.error=None;}
                    ui.horizontal_wrapped(|ui|{
                        ui.label(RichText::new(if self.mode==TaskMode::Ask{"Ask · read-only"}else{"Agent · workspace-write"}).size(11.).color(p.dim));
                        if theme_ui::button(ui,p,"Review request",ButtonKind::Primary,self.program.is_some()&&self.workspace(current).is_some()&&!self.prompt.trim().is_empty()&&(self.mode==TaskMode::Ask||!write_blocked)).clicked(){self.prepare(current,write_blocked);}
                    });
                });
                ui.label(RichText::new(if self.mode==TaskMode::Ask{"No code is shared until you review and send."}else{"Disk edits require explicit write authorization; review changes with Source Control."}).size(11.).color(p.dim));
            }
        });
    }
}

#[cfg(all(test,unix))]
mod tests{
    use super::*;
    use eframe::egui::{Context,Event,Key,Modifiers,PointerButton,Pos2,Rect};
    use std::time::{Duration,Instant};
    struct Scene{labels:Vec<(String,Pos2)>}
    impl Scene{fn point(&self,name:&str)->Pos2{self.labels.iter().find(|(s,_)|s==name).unwrap_or_else(||panic!("Missing {name}; labels: {:?}",self.labels.iter().map(|(s,_)|s).collect::<Vec<_>>())).1}}
    fn key(k:Key)->Vec<Event>{[true,false].map(|pressed|Event::Key{key:k,physical_key:None,pressed,repeat:false,modifiers:Modifiers::NONE}).into()}
    fn frame(app:&mut crate::App,c:&Context,events:Vec<Event>)->Scene{
        let out=c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1380.,850.))),events,..Default::default()},|ctx|app.draw(ctx));
        let labels=out.shapes.into_iter().filter_map(|s|if let egui::Shape::Text(t)=s.shape{
            let pos=t.pos+t.galley.size()/2.;Some((t.galley.job.text.clone(),pos))
        }else{None}).collect();Scene{labels}
    }
    fn click(app:&mut crate::App,c:&Context,p:Pos2)->Scene{
        let event=|pressed|Event::PointerButton{pos:p,button:PointerButton::Primary,pressed,modifiers:Modifiers::NONE};
        frame(app,c,vec![Event::PointerMoved(p),event(true)]);frame(app,c,vec![event(false)]);frame(app,c,vec![])
    }
    #[test]
    #[ignore="opt-in self-authored native Codex JSONL fixture, not the real provider"]
    fn actual_chat_palette_composer_review_send_and_stop_stream_real_typed_fixture(){
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_AGENT_FIXTURE").expect("fresh self-authored fixture"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-agent-fixture");
        let tmp=tempfile::tempdir().unwrap();let root=tmp.path().join("Workspace space");std::fs::create_dir(&root).unwrap();
        let bin=tmp.path().join("codex");std::fs::copy(fixture,&bin).unwrap();
        let ctx=Context::default();crate::chrome::font_setup(&ctx);let mut app=crate::App::new(&ctx,Some(root.clone()));
        frame(&mut app,&ctx,vec![]);frame(&mut app,&ctx,key(Key::F1));assert!(app.palette.is_some());
        frame(&mut app,&ctx,vec![Event::Text("Chat: Open Chat".into())]);let _=frame(&mut app,&ctx,key(Key::Enter));
        assert!(app.agent.open&&app.title_state.secondary);assert!(app.agent.run.is_none());
        app.agent.program=Some(bin);
        app.agent.focus();frame(&mut app,&ctx,vec![]);
        let typed="Explain 🦀 safely";let scene=frame(&mut app,&ctx,vec![Event::Text(typed.into())]);
        assert_eq!(app.agent.prompt,typed);assert!(app.agent.run.is_none()&&app.agent.review.is_none());
        let scene=click(&mut app,&ctx,scene.point("Review request"));
        assert!(app.agent.run.is_none()&&app.agent.review.is_some());assert_eq!(app.agent.review.as_ref().unwrap().prompt(),typed);
        assert!(scene.labels.iter().any(|(s,_)|s=="Review Ask request"));
        click(&mut app,&ctx,scene.point("Send reviewed prompt"));
        let deadline=Instant::now()+Duration::from_secs(8);let scene=loop{
            let scene=frame(&mut app,&ctx,vec![]);
            if app.agent.snapshot.as_ref().is_some_and(|s|s.status==Status::Completed){break scene;}
            assert!(Instant::now()<deadline,"{:?}",app.agent.snapshot);std::thread::sleep(Duration::from_millis(10));
        };
        assert!(scene.labels.iter().any(|(s,_)|s==&format!("Fixture received: {typed}")));
        assert_eq!(app.agent.sent.as_ref().unwrap().1,typed);assert_eq!(std::fs::read_dir(&root).unwrap().count(),0);
        app.agent.focus();frame(&mut app,&ctx,vec![]);let scene=frame(&mut app,&ctx,vec![Event::Text("hold fixture".into())]);
        let scene=click(&mut app,&ctx,scene.point("Review request"));click(&mut app,&ctx,scene.point("Send reviewed prompt"));
        let deadline=Instant::now()+Duration::from_secs(8);let scene=loop{
            let scene=frame(&mut app,&ctx,vec![]);
            if app.agent.snapshot.as_ref().is_some_and(|s|s.status==Status::Running){break scene;}
            assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(10));
        };
        click(&mut app,&ctx,scene.point("Stop task"));
        let deadline=Instant::now()+Duration::from_secs(8);while app.agent.snapshot.as_ref().is_none_or(|s|s.status!=Status::Cancelled){
            frame(&mut app,&ctx,vec![]);assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.agent.run.is_none());assert_eq!(std::fs::read_dir(root).unwrap().count(),0);
    }
    #[test]
    #[ignore="opt-in disposable native Agent write fixture and real editor watcher/reload"]
    fn actual_agent_write_permission_blocks_dirty_editor_then_reports_and_reloads_real_disk_change(){
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_AGENT_FIXTURE").expect("fresh self-authored fixture"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-agent-fixture");
        let tmp=tempfile::tempdir().unwrap();let root=tmp.path().join("Workspace space");std::fs::create_dir(&root).unwrap();
        let bin=tmp.path().join("codex");std::fs::copy(fixture,&bin).unwrap();
        let file=root.join("fixture-change.rs");let original="// original\n";let written="// written by native fixture\n";
        std::fs::write(&file,original).unwrap();
        let repo=git2::Repository::init(&root).unwrap();let mut index=repo.index().unwrap();
        index.add_path(Path::new("fixture-change.rs")).unwrap();index.write().unwrap();
        let tree=repo.find_tree(index.write_tree().unwrap()).unwrap();let signature=git2::Signature::now("Fe Code fixture","fixture@example.invalid").unwrap();
        repo.commit(Some("HEAD"),&signature,&signature,"disposable test baseline",&tree,&[]).unwrap();drop(tree);
        assert_eq!(repo.status_file(Path::new("fixture-change.rs")).unwrap(),git2::Status::CURRENT);
        let ctx=Context::default();crate::chrome::font_setup(&ctx);let mut app=crate::App::new(&ctx,Some(root.clone()));
        app.open(file.clone());app.act(crate::Action::ChatOpen);app.agent.program=Some(bin);
        let scene=frame(&mut app,&ctx,vec![]);assert_eq!(app.agent.mode,TaskMode::Ask);
        click(&mut app,&ctx,scene.point("Agent"));assert_eq!(app.agent.mode,TaskMode::Agent);
        app.agent.focus();frame(&mut app,&ctx,vec![]);frame(&mut app,&ctx,vec![Event::Text("write fixture".into())]);
        let dirty=|app:&mut crate::App|{
            let model=&mut app.tabs[0].model;model.doc.replace_bytes(0..0,"x").unwrap();model.sync_small_mirror();
        };
        dirty(&mut app);let scene=frame(&mut app,&ctx,vec![]);
        click(&mut app,&ctx,scene.point("Review request"));assert!(app.agent.review.is_none()&&app.agent.run.is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(),original);
        app.tabs[0].model.history(false);assert!(!app.tabs[0].model.doc.is_dirty());
        let scene=frame(&mut app,&ctx,vec![]);let scene=click(&mut app,&ctx,scene.point("Review request"));
        assert!(app.agent.review.is_some()&&app.agent.run.is_none());assert!(scene.labels.iter().any(|(s,_)|s=="Review Agent write permission"));
        dirty(&mut app);let _=frame(&mut app,&ctx,vec![]);assert!(app.agent.review.is_none()&&app.agent.run.is_none());
        app.tabs[0].model.history(false);let scene=frame(&mut app,&ctx,vec![]);
        let scene=click(&mut app,&ctx,scene.point("Review request"));assert_eq!(std::fs::read_to_string(&file).unwrap(),original);
        click(&mut app,&ctx,scene.point("Authorize edits & send"));
        let deadline=Instant::now()+Duration::from_secs(12);let scene=loop{
            let scene=frame(&mut app,&ctx,vec![]);
            if app.agent.snapshot.as_ref().is_some_and(|s|s.status==Status::Completed)&&app.tabs[0].disk_state==Some(crate::disk_changes::DiskState::Changed){break scene;}
            assert!(Instant::now()<deadline,"{:?} / {:?}",app.agent.snapshot,app.tabs[0].disk_state);
            std::thread::sleep(Duration::from_millis(15));
        };
        assert_eq!(std::fs::read_to_string(&file).unwrap(),written);
        assert!(repo.status_file(Path::new("fixture-change.rs")).unwrap().contains(git2::Status::WT_MODIFIED));
        assert_eq!(app.tabs[0].model.doc.to_string(),original,"watcher must not silently reload or edit the canonical working copy");
        assert!(scene.labels.iter().any(|(s,_)|s.contains("Updated · fixture-change.rs")));
        let scene=click(&mut app,&ctx,scene.point("Review Source Control"));assert!(app.side&&app.mode==crate::Mode::Scm);
        click(&mut app,&ctx,scene.point("Reload from disk"));assert_eq!(app.tabs[0].model.doc.to_string(),written);
        assert!(app.tabs[0].disk_state.is_none()&&!app.tabs[0].model.doc.is_dirty());
        app.agent.focus();frame(&mut app,&ctx,vec![]);let scene=frame(&mut app,&ctx,vec![Event::Text("hold fixture".into())]);
        let scene=click(&mut app,&ctx,scene.point("Review request"));click(&mut app,&ctx,scene.point("Authorize edits & send"));
        let deadline=Instant::now()+Duration::from_secs(8);
        while app.agent.snapshot.as_ref().is_none_or(|s|!s.entries.iter().any(|e|e.text.starts_with("pid:"))){
            frame(&mut app,&ctx,vec![]);assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(10));
        }
        dirty(&mut app);
        let deadline=Instant::now()+Duration::from_secs(8);
        while app.agent.snapshot.as_ref().is_none_or(|s|s.status!=Status::Cancelled){
            frame(&mut app,&ctx,vec![]);assert!(Instant::now()<deadline,"{:?}",app.agent.snapshot);std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.agent.run.is_none()&&app.tabs[0].model.doc.is_dirty());assert!(app.agent.error.as_ref().is_some_and(|s|s.contains("unsaved")));
        assert_eq!(std::fs::read_to_string(file).unwrap(),written,"new local dirty edit remains unsaved");
    }

    #[test]
    #[ignore="opt-in installed Codex executable detection only; never launch or inspect authentication"]
    fn actual_installed_codex_detection_and_review_do_not_start_provider(){
        let root=tempfile::tempdir().unwrap();
        let ctx=Context::default();crate::chrome::font_setup(&ctx);let mut app=crate::App::new(&ctx,Some(root.path().to_owned()));
        app.act(crate::Action::ChatOpen);let scene=frame(&mut app,&ctx,vec![]);
        click(&mut app,&ctx,scene.point("Detect Codex"));let program=app.agent.program.clone().expect("native Codex in standard local install path");
        assert_eq!(program.file_name().unwrap(),"codex");assert!(program.is_absolute()&&app.agent.run.is_none());
        app.agent.focus();frame(&mut app,&ctx,vec![]);let scene=frame(&mut app,&ctx,vec![Event::Text("Review only; never sent".into())]);
        click(&mut app,&ctx,scene.point("Review request"));
        let review=app.agent.review.as_ref().unwrap();assert_eq!(review.executable(),program);assert_eq!(review.mode(),TaskMode::Ask);
        assert_eq!(review.prompt(),"Review only; never sent");assert!(app.agent.run.is_none()&&app.agent.snapshot.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn same_name_workspace_replacement_invalidates_bound_write_scope(){
        let temp=tempfile::tempdir().unwrap();
        let path=temp.path().join("root");std::fs::create_dir(&path).unwrap();
        let original=Arc::new(Workspace::open(&path).unwrap());
        let bound=Some(Arc::downgrade(&original));
        assert!(live_workspace(&bound,Some(&original)));
        std::fs::rename(&path,temp.path().join("displaced")).unwrap();
        std::fs::create_dir(&path).unwrap();
        let replacement=Arc::new(Workspace::open(&path).unwrap());
        assert_eq!(original.root(),replacement.root());
        assert_ne!(original.root_identity().unwrap(),replacement.root_identity().unwrap());
        assert!(!live_workspace(&bound,Some(&original)));
        assert!(!same_workspace(&bound,Some(&replacement)));
        assert!(!live_workspace(&bound,Some(&replacement)));
    }

    #[cfg(unix)]
    #[test]
    #[ignore="opt-in exact self-authored fixture identity review, never launches provider"]
    fn agent_review_and_send_refuse_same_name_rebound_open_workspace(){
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_AGENT_FIXTURE").expect("fresh self-authored fixture"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-agent-fixture");
        let tmp=tempfile::tempdir().unwrap();
        let path=tmp.path().join("root");std::fs::create_dir(&path).unwrap();
        let bin=tmp.path().join("codex");std::fs::copy(fixture,&bin).unwrap();
        let original=Arc::new(Workspace::open(&path).unwrap());
        let mut panel=AgentPanel{mode:TaskMode::Agent,program:Some(bin),prompt:"write fixture".into(),..Default::default()};
        panel.prepare(Some(&original),false);assert!(panel.review.is_some());
        std::fs::rename(&path,tmp.path().join("displaced")).unwrap();
        std::fs::create_dir(&path).unwrap();
        let replacement=Arc::new(Workspace::open(&path).unwrap());
        panel.start(Some(&replacement),false);
        assert!(panel.run.is_none()&&panel.review.is_none());
        panel.prepare(Some(&original),false);
        assert!(panel.review.is_none()&&panel.error.is_some());
        assert_eq!(std::fs::read_dir(&path).unwrap().count(),0);
    }

}
