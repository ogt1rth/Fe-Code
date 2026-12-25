//! Native opt-in local CommonJS extension review and command execution.
//! A background worker owns the reviewed HostSession and its child; this
//! workbench panel never runs extension code merely by inspecting a manifest.
use crate::{ACTIONS, theme_ui::{self,ButtonKind,PaintPalette}};
use eframe::egui;
use fe_extensions::{Registry,host::{Completion,HostCancel,HostCommand,HostSession,RuntimeReview,ReviewSummary,Stage}};
use std::{
    collections::{BTreeSet,VecDeque},
    path::PathBuf,
    sync::mpsc::{self,Receiver,SyncSender,TryRecvError,TrySendError},
    thread,
    time::Duration,
};

const POLL:Duration=Duration::from_millis(50);
const MAX_LOG:usize=16;

struct ReviewPending {
    cancel:HostCancel,
    replies:Receiver<Result<RuntimeReview,String>>,
}
enum Command { Execute(String), Stop }
enum Event {
    Activated(Completion,Vec<HostCommand>),
    Executed(Completion,Vec<HostCommand>),
    Stopped(Completion),
    Failed(String),
}
struct Worker {
    cancel:HostCancel,
    commands:Option<SyncSender<Command>>,
    events:Option<Receiver<Event>>,
    thread:Option<thread::JoinHandle<()>>,
    busy:bool,
}
impl Drop for Worker {
    fn drop(&mut self){
        self.cancel.cancel();
        // Release both queues before waiting. A worker publishing to a full
        // event channel must not prevent ordinary app-exit child cleanup.
        self.commands.take();
        self.events.take();
        if let Some(worker)=self.thread.take(){
            let deadline=std::time::Instant::now()+Duration::from_millis(1500);
            while !worker.is_finished() && std::time::Instant::now()<deadline{
                thread::sleep(Duration::from_millis(5));
            }
            if worker.is_finished(){let _=worker.join();}
            // A blocked OS operation must not hang the workbench forever.
        }
    }
}

/// An inert, generation-stamped command palette row. It is not a native
/// Action and cannot activate an extension or dispatch after its host expires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeCommandRow {
    pub generation: u64,
    pub id: String,
    pub title: String,
}

#[derive(Default)]
pub(super) struct RuntimePanel {
    pending_review:Option<ReviewPending>,
    review:Option<RuntimeReview>,
    worker:Option<Worker>,
    registered:Vec<HostCommand>,
    log:VecDeque<String>,
    status:Option<String>,
    generation:u64,
    notice:Option<String>,
}
impl Drop for RuntimePanel {
    fn drop(&mut self){
        if let Some(job)=&self.pending_review{job.cancel.cancel();}
        if let Some(worker)=&self.worker{worker.cancel.cancel();}
    }
}

fn reserved_native()->BTreeSet<String>{ACTIONS.iter().map(|(action,_)|action.id().to_owned()).collect()}
fn directional_control(c:char)->bool{
    matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{206f}')
}
fn literal_display(text:&str)->String{
    text.chars().map(|c|if directional_control(c)||(c.is_control()&&c!='\n'&&c!='\t'){'�'}else{c}).collect()
}
fn safe_title(text:&str)->bool{!text.chars().any(|c|directional_control(c)||c.is_control())}

fn emit(tx:&SyncSender<Event>,ctx:&egui::Context,event:Event)->bool{
    let sent=tx.send(event).is_ok();
    ctx.request_repaint();
    sent
}
fn worker_run(review:RuntimeReview,summary:ReviewSummary,reserved:BTreeSet<String>,cancel:HostCancel,
    commands:Receiver<Command>,events:SyncSender<Event>,ctx:egui::Context){
    let approved=match review.confirm_cancelable(&summary,true,&cancel){
        Ok(approved)=>approved,
        Err(e)=>{emit(&events,&ctx,Event::Failed(e.to_string()));return;}
    };
    let (mut host,activation)=match HostSession::start_cancelable(approved,&reserved,cancel.clone()){
        Ok(result)=>result,
        Err(e)=>{emit(&events,&ctx,Event::Failed(e.to_string()));return;}
    };
    if !emit(&events,&ctx,Event::Activated(activation,host.registered().into_iter().cloned().collect())){host.abort();return;}
    loop {
        if cancel.is_canceled(){host.abort();emit(&events,&ctx,Event::Failed("Extension host aborted.".into()));return;}
        match commands.recv_timeout(POLL) {
            Ok(Command::Execute(id))=>match host.execute(&id){
                Ok(completion)=>{
                    if !emit(&events,&ctx,Event::Executed(completion,host.registered().into_iter().cloned().collect())){
                        host.abort();return;
                    }
                }
                Err(e)=>{
                    if host.stage()==Stage::Active {
                        if !emit(&events,&ctx,Event::Executed(Completion::CommandFailed{error:e.to_string(),messages:vec![]},
                            host.registered().into_iter().cloned().collect())){host.abort();return;}
                    }else{
                        emit(&events,&ctx,Event::Failed(e.to_string()));return;
                    }
                }
            },
            Ok(Command::Stop)=>{
                match host.stop(){
                    Ok(completion)=>{emit(&events,&ctx,Event::Stopped(completion));}
                    Err(e)=>{emit(&events,&ctx,Event::Failed(e.to_string()));}
                }
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout)=>{
                if let Err(e)=host.poll(){emit(&events,&ctx,Event::Failed(e.to_string()));return;}
            }
            Err(mpsc::RecvTimeoutError::Disconnected)=>{host.abort();return;}
        }
    }
}

impl RuntimePanel {
    #[cfg(target_os="macos")]
    pub(super) fn menu_blocks_actions(&self)->bool {
        self.pending_review.is_some() || self.review.is_some()
    }

    pub(super) fn holds_inventory(&self)->bool{
        self.pending_review.is_some()||self.review.is_some()||self.worker.is_some()
    }
    fn begin_review(&mut self,registry:Registry,package:String,path:PathBuf,ctx:egui::Context){
        if self.holds_inventory(){return;}
        let (tx,rx)=mpsc::sync_channel(1);
        let cancel=HostCancel::default();
        let token=cancel.clone();
        match thread::Builder::new().name("fe-extension-review".into()).spawn(move||{
            let result=RuntimeReview::inspect_selected_cancelable(&registry,&package,&path,&reserved_native(),&token).map_err(|e|e.to_string());
            let _=tx.send(result);
            ctx.request_repaint();
        }){
            Ok(_)=>{self.pending_review=Some(ReviewPending{cancel,replies:rx});self.status=Some("Reviewing exact manifest, entry and selected runtime…".into());}
            Err(e)=>self.status=Some(format!("Could not start review: {e}")),
        }
    }
    fn cancel_review(&mut self){
        if let Some(job)=self.pending_review.take(){job.cancel.cancel();}
        self.review=None;
        self.status=Some("Review canceled. No runtime launched.".into());
    }
    fn activate(&mut self,ctx:egui::Context){
        if self.worker.is_some(){return;}
        let Some(generation)=self.generation.checked_add(1) else {
            self.status=Some("Extension session generation exhausted; restart FE Code.".into());
            return;
        };
        let Some(review)=self.review.take() else{return;};
        // Only the separate affirmative UI action calls this method.
        let summary=review.summary().clone();
        let reserved=reserved_native();
        let (command_tx,command_rx)=mpsc::sync_channel(1);
        let (event_tx,event_rx)=mpsc::sync_channel(2);
        let cancel=HostCancel::default();
        let token=cancel.clone();
        match thread::Builder::new().name("fe-extension-runtime".into()).spawn(move||{
            worker_run(review,summary,reserved,token,command_rx,event_tx,ctx);
        }){
            Ok(worker)=>{
                self.worker=Some(Worker{cancel,commands:Some(command_tx),events:Some(event_rx),thread:Some(worker),busy:true});
                self.generation=generation;self.registered.clear();self.log.clear();self.notice=None;
                self.status=Some("Verifying approved executable and activating…".into());
            }
            Err(e)=>self.status=Some(format!("Could not start runtime worker: {e}")),
        }
    }
    fn send(&mut self,command:Command)->bool{
        let Some(worker)=self.worker.as_mut() else{return false;};
        if worker.busy||worker.cancel.is_canceled(){return false;}
        let message=match &command{Command::Execute(id)=>format!("Running {id}…"),Command::Stop=>"Deactivating and disposing…".into()};
        let Some(commands)=worker.commands.as_ref() else{return false;};
        match commands.try_send(command){
            Ok(())=>{worker.busy=true;self.status=Some(message);true}
            Err(TrySendError::Full(_))=>{self.status=Some("Extension worker is busy.".into());false}
            Err(TrySendError::Disconnected(_))=>{self.publish_status("Extension worker stopped.".into());self.worker=None;self.registered.clear();false}
        }
    }
    pub(super) fn command_rows(&self)->Vec<RuntimeCommandRow>{
        if self.worker.as_ref().is_none_or(|w|w.busy||w.cancel.is_canceled()){return vec![];}
        self.registered.iter().filter(|command|safe_title(&command.title)).map(|command|RuntimeCommandRow{
            generation:self.generation,id:command.id.clone(),title:command.title.clone(),
        }).collect()
    }
    pub(super) fn execute_row(&mut self,row:&RuntimeCommandRow)->bool{
        if row.generation!=self.generation||!safe_title(&row.title)||!self.registered.iter().any(|c|c.id==row.id&&c.title==row.title){
            return false;
        }
        self.send(Command::Execute(row.id.clone()))
    }
    pub(super) fn take_notice(&mut self)->Option<String>{self.notice.take()}
    // Extension-controlled messages are literal text, never interpreted as
    // commands, markup or links. Bound the one-line workbench status preview.
    fn publish_notice(&mut self,text:&str){
        let mut chars=text.chars();
        let mut literal:String=chars.by_ref().take(160).map(|c|if directional_control(c){'�'}else if c.is_control(){' '}else{c}).collect();
        if chars.next().is_some(){literal.push('…');}
        self.notice=Some(format!("Extension: {literal}"));
    }
    fn publish_status(&mut self,text:String){
        let literal=literal_display(&text);self.publish_notice(&literal);self.status=Some(literal);
    }
    fn abort(&mut self){
        if let Some(worker)=&mut self.worker{
            worker.cancel.cancel();worker.busy=true;
            self.status=Some("Aborting the owned extension host…".into());
        }
    }
    fn record(&mut self,text:String){
        let text=literal_display(&text);self.publish_notice(&text);
        while self.log.len()>=MAX_LOG{self.log.pop_front();}
        self.log.push_back(text);
    }
    fn finish(&mut self,completion:Completion){
        match completion{
            Completion::Ready=>self.publish_status("Runtime ready.".into()),
            Completion::Activated{messages}=>{
                self.publish_status("Extension active · session only".into());
                for message in messages{self.record(message);}
            }
            Completion::Executed{value,messages}=>{
                self.publish_status("Command completed.".into());
                for message in messages{self.record(message);}
                if !value.is_null(){self.record(format!("Result: {}",value.as_str().map_or_else(||value.to_string(),str::to_owned)));}
            }
            Completion::CommandFailed{error,messages}=>{
                self.publish_status(format!("Command failed: {error}"));
                for message in messages{self.record(message);}
            }
            Completion::Deactivated{disposed,messages}=>{
                self.publish_status(format!("Extension stopped · {disposed} subscriptions disposed."));
                for message in messages{self.record(message);}
            }
        }
    }
    pub(super) fn tick(&mut self,ctx:&egui::Context){
        if let Some(job)=&self.pending_review {
            match job.replies.try_recv(){
                Ok(Ok(review))=>{self.review=Some(review);self.pending_review=None;self.status=Some("Review the exact source and runtime before activation.".into());ctx.request_repaint();}
                Ok(Err(e))=>{self.status=Some(literal_display(&format!("Runtime review failed: {e}")));self.pending_review=None;ctx.request_repaint();}
                Err(TryRecvError::Disconnected)=>{self.status=Some("Runtime review worker stopped.".into());self.pending_review=None;ctx.request_repaint();}
                Err(TryRecvError::Empty)=>ctx.request_repaint_after(POLL),
            }
        }
        loop {
            let Some(worker)=self.worker.as_ref() else{break;};
            let Some(events)=worker.events.as_ref() else{break;};
            match events.try_recv(){
                Ok(Event::Activated(completion,commands))|Ok(Event::Executed(completion,commands))=>{
                    if let Some(worker)=self.worker.as_mut(){
                        // A user abort takes precedence over a reply already
                        // queued in the channel but not yet accepted by UI.
                        if worker.cancel.is_canceled(){continue;}
                        worker.busy=false;
                    }
                    self.registered=commands;self.finish(completion);ctx.request_repaint();
                }
                Ok(Event::Stopped(completion))=>{
                    self.worker=None;self.registered.clear();self.finish(completion);ctx.request_repaint();break;
                }
                Ok(Event::Failed(error))=>{
                    self.worker=None;self.registered.clear();self.publish_status(error);ctx.request_repaint();break;
                }
                Err(TryRecvError::Disconnected)=>{
                    self.worker=None;self.registered.clear();self.publish_status("Extension host worker stopped.".into());ctx.request_repaint();break;
                }
                Err(TryRecvError::Empty)=>{if worker.busy{ctx.request_repaint_after(POLL);}break;}
            }
        }
    }

    pub(super) fn show(&mut self,ui:&mut egui::Ui,registry:&Registry,package:&str,has_main:bool,paint:PaintPalette){
        self.tick(ui.ctx());
        ui.label(egui::RichText::new("Local CommonJS runtime").size(13.).strong().color(paint.fg));
        ui.label(egui::RichText::new("Only explicitly reviewed self-contained CommonJS extensions and declared commands. No auto-activation, installation or native command forwarding.").size(12.).color(paint.dim));
        if let Some(status)=&self.status{ui.label(egui::RichText::new(status).size(12.).color(paint.dim));}
        if self.pending_review.is_some(){
            if theme_ui::button(ui,paint,"Cancel review",ButtonKind::Secondary,true).clicked(){self.cancel_review();}
            return;
        }
        if let Some(review)=&self.review{
            let summary=review.summary();
            ui.colored_label(paint.warning,"Reviewed code runs with your OS account permissions. The separate process is not a security sandbox.");
            egui::ScrollArea::vertical().id_salt("fe-runtime-review").max_height(300.).show(ui,|ui|{
                ui.label(format!("{} · {}",summary.package,summary.version));
                ui.weak("Manifest");ui.label(summary.manifest_path.display().to_string());
                ui.weak("Manifest SHA-256");ui.label(&summary.manifest_sha256);
                ui.weak("Entry");ui.label(summary.entry_path.display().to_string());
                ui.weak("Entry SHA-256");ui.label(&summary.entry_sha256);
                ui.weak("Runtime executable");ui.label(summary.executable.display().to_string());
                ui.weak("Runtime SHA-256");ui.label(&summary.executable_sha256);
                ui.weak("Declared commands");
                for command in &summary.commands{ui.label(format!("{} · {}",command.title,command.id));}
            });
            let mut activate=false;let mut cancel=false;
            ui.horizontal_wrapped(|ui|{
                activate=theme_ui::button(ui,paint,"Activate reviewed code",ButtonKind::Primary,true).clicked();
                cancel=theme_ui::button(ui,paint,"Cancel",ButtonKind::Secondary,true).clicked();
            });
            if activate{self.activate(ui.ctx().clone());}else if cancel{self.cancel_review();}
            return;
        }
        if let Some(worker)=&self.worker{
            let busy=worker.busy;
            let aborting=worker.cancel.is_canceled();
            let mut stop=false;let mut abort=false;
            ui.horizontal_wrapped(|ui|{
                stop=theme_ui::button(ui,paint,"Stop extension",ButtonKind::Secondary,!busy&&!aborting).clicked();
                abort=theme_ui::button(ui,paint,"Abort",ButtonKind::Secondary,!aborting).clicked();
            });
            let mut chosen=None;
            egui::ScrollArea::vertical().id_salt("fe-runtime-commands").max_height(200.).show(ui,|ui|{
                if self.registered.is_empty(){ui.weak("No registered supported commands yet.");}
                for command in &self.registered{
                    ui.push_id(&command.id,|ui|{
                        ui.horizontal(|ui|{
                            if theme_ui::button(ui,paint,"Run",ButtonKind::Primary,!busy&&!aborting).clicked(){chosen=Some(command.id.clone());}
                            ui.add(egui::Label::new(literal_display(&command.title)).truncate()).on_hover_text(&command.id);
                        });
                    });
                }
            });
            if abort{self.abort();}else if stop{self.send(Command::Stop);}else if let Some(id)=chosen{self.send(Command::Execute(id));}
        }else{
            if theme_ui::button(ui,paint,"Review selected Node runtime…",ButtonKind::Primary,has_main).clicked(){
                if let Some(path)=rfd::FileDialog::new().set_title("Choose the exact local native Node executable").pick_file(){
                    self.begin_review(registry.clone(),package.to_owned(),path,ui.ctx().clone());
                }
            }
            if !has_main{ui.weak("No declared CommonJS runtime entry.");}
        }
        if !self.log.is_empty(){
            ui.separator();
            ui.label(egui::RichText::new("Extension output").size(12.).color(paint.dim));
            egui::ScrollArea::vertical().id_salt("fe-runtime-output").max_height(180.).show(ui,|ui|{
                for message in &self.log{ui.label(message);}
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    #[ignore="requires explicitly selected local Node runtime; independently authored fixture only"]
    fn actual_panel_review_activation_run_and_stop_use_native_host_worker(){
        let node=PathBuf::from(std::env::var_os("FE_CODE_TEST_NODE").expect("Set explicitly chosen Node executable"));
        assert!(node.is_absolute());
        let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
        let manifest=root.join("package.json");
        std::fs::write(&manifest,r#"{"publisher":"fixture","name":"runtime-ui","version":"1.0.0","engines":{"vscode":"*"},"main":"entry.cjs","contributes":{"commands":[{"command":"fixture.runtime","title":"Fixture Command"}]}}"#).unwrap();
        std::fs::write(root.join("entry.cjs"),r#"
            const vscode=require('vscode');
            exports.activate=ctx=>ctx.subscriptions.push(vscode.commands.registerCommand('fixture.runtime',async()=>{
                await vscode.window.showInformationMessage('fixture UI notice');return 'fixture result';
            }));
            exports.deactivate=()=>vscode.window.showInformationMessage('fixture UI deactivated');
        "#).unwrap();
        let registry=Registry::load(&[manifest]).unwrap();
        let ctx=egui::Context::default();
        let mut app=crate::App::new(&ctx,None);
        app.extensions.current=Some(registry.clone());
        let frame=|app:&mut crate::App,events:Vec<egui::Event>|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),
            events,..Default::default()
        },|ctx|app.draw(ctx));
        let enter=||[true,false].into_iter().map(|pressed|egui::Event::Key{
            key:egui::Key::Enter,physical_key:Some(egui::Key::Enter),pressed,repeat:false,modifiers:egui::Modifiers::NONE,
        }).collect();
        let wait=|panel:&mut RuntimePanel, ready:&dyn Fn(&RuntimePanel)->bool|{
            let deadline=std::time::Instant::now()+Duration::from_secs(150);
            while !ready(panel){panel.tick(&ctx);assert!(std::time::Instant::now()<deadline,"{:?}",panel.status);thread::sleep(Duration::from_millis(5));}
        };
        let panel=&mut app.extensions.runtime;
        panel.begin_review(registry,"fixture.runtime-ui".into(),node,ctx.clone());
        wait(panel,&|p|p.pending_review.is_none());
        assert!(panel.review.is_some(),"{:?}",panel.status);
        assert!(panel.worker.is_none());assert!(panel.registered.is_empty());
        // Exactly the worker path invoked by the affirmative activation UI.
        panel.activate(ctx.clone());
        wait(panel,&|p|p.worker.as_ref().is_none_or(|w|!w.busy));
        assert_eq!(panel.registered.first().map(|c|c.id.as_str()),Some("fixture.runtime"),"{:?}",panel.status);
        let row=panel.command_rows().pop().expect("actual registered row");
        let mut stale=row.clone();stale.generation=stale.generation.saturating_sub(1);
        assert!(!panel.execute_row(&stale));

        // Native Command Palette keyboard input dispatches the actual
        // extension command even while Extensions itself is not visible.
        app.act(crate::Action::Commands);
        frame(&mut app,vec![]);
        frame(&mut app,vec![egui::Event::Text("Fixture Command".into())]);
        assert_eq!(app.query,">Fixture Command");
        frame(&mut app,enter());
        assert!(app.palette.is_none());
        wait(&mut app.extensions.runtime,&|p|p.worker.as_ref().is_none_or(|w|!w.busy));
        assert!(app.extensions.runtime.log.iter().any(|line|line=="fixture UI notice"));
        assert_eq!(app.extensions.take_runtime_notice().as_deref(),Some("Extension: Result: fixture result"));

        // A real pointer click on the rendered command row reaches the same
        // host; use the actual text shape rather than guessed coordinates.
        fn find(shape:&egui::Shape)->Option<egui::Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.job.text.starts_with("Extension: Fixture Command")=>
                    Some(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(v)=>v.iter().find_map(find),
                _=>None,
            }
        }
        app.act(crate::Action::Commands);
        frame(&mut app,vec![]);
        let rendered=frame(&mut app,vec![egui::Event::Text("Fixture Command".into())]);
        let pos=rendered.shapes.iter().find_map(|shape|find(&shape.shape)).expect("registered command rendered");
        for pressed in [true,false]{
            frame(&mut app,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{
                pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }]);
        }
        assert!(app.palette.is_none());
        wait(&mut app.extensions.runtime,&|p|p.worker.as_ref().is_none_or(|w|!w.busy));
        assert_eq!(app.extensions.runtime.log.iter().filter(|line|line.as_str()=="Result: fixture result").count(),2);

        // A host disappearing between the rendered command list and Enter
        // must not let a shifted native row take the old acceptance event.
        app.act(crate::Action::Commands);
        frame(&mut app,vec![]);
        frame(&mut app,vec![egui::Event::Text("New Text File".into())]);
        let tabs=app.tabs.len();
        assert!(app.extensions.runtime.send(Command::Stop));
        frame(&mut app,enter());
        assert!(app.palette.is_some());
        assert_eq!(app.tabs.len(),tabs,"stale acceptance must not execute native New Text File");
        wait(&mut app.extensions.runtime,&|p|p.worker.is_none());
        let panel=&mut app.extensions.runtime;
        assert!(panel.registered.is_empty());
        assert!(!panel.execute_row(&row));
        assert!(panel.command_rows().is_empty());
        assert!(panel.log.iter().any(|line|line=="fixture UI deactivated"));
        assert!(panel.status.as_deref().is_some_and(|s|s.contains("1 subscriptions disposed")));
    }

    #[test]
    fn palette_rows_require_current_idle_registered_generation_and_never_native_dispatch(){
        let mut panel=RuntimePanel::default();
        assert!(panel.command_rows().is_empty());
        let (commands,receive)=mpsc::sync_channel(1);
        let (_events,events)=mpsc::sync_channel(1);
        panel.worker=Some(Worker{cancel:HostCancel::default(),commands:Some(commands),events:Some(events),thread:None,busy:false});
        panel.generation=7;
        panel.registered=vec![
            HostCommand{id:"fixture.command".into(),title:"Fixture".into()},
            HostCommand{id:"fixture.spoof".into(),title:"Spoof\u{202e}Native".into()},
        ];
        let rows=panel.command_rows();assert_eq!(rows.len(),1);
        let row=rows.into_iter().next().unwrap();
        assert!(!panel.execute_row(&RuntimeCommandRow{generation:7,id:"fixture.spoof".into(),title:"Spoof\u{202e}Native".into()}));
        panel.publish_notice("notice\u{202e}spoof\nmore");
        assert_eq!(panel.take_notice().as_deref(),Some("Extension: notice�spoof more"));
        let mut wrong=row.clone();wrong.generation=6;
        assert!(!panel.execute_row(&wrong));
        wrong=row.clone();wrong.id="workbench.action.files.save".into();
        assert!(!panel.execute_row(&wrong));
        wrong=row.clone();wrong.title="Different".into();
        assert!(!panel.execute_row(&wrong));
        assert!(receive.try_recv().is_err());
        assert!(panel.execute_row(&row));
        assert!(matches!(receive.try_recv(),Ok(Command::Execute(id)) if id=="fixture.command"));
        assert!(panel.command_rows().is_empty());
        assert!(!panel.execute_row(&row));
        panel.worker.as_mut().unwrap().busy=false;
        panel.generation=8;
        assert!(!panel.execute_row(&row));
        panel.worker.as_ref().unwrap().cancel.cancel();
        assert!(panel.command_rows().is_empty());
        assert!(!panel.execute_row(&RuntimeCommandRow{generation:8,..row}));
    }

    #[cfg(unix)]
    #[test]
    fn review_panel_inspects_without_activation_and_cancel_drops_review(){
        use std::os::unix::fs::PermissionsExt;
        let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
        let path=root.join("package.json");
        std::fs::write(&path,r#"{"publisher":"fixture","name":"ui","version":"1.0.0","engines":{"vscode":"*"},"main":"entry.cjs","contributes":{"commands":[{"command":"fixture.ui","title":"Fixture"}]}}"#).unwrap();
        std::fs::write(root.join("entry.cjs"),"throw new Error('must not activate during review')").unwrap();
        let fake=root.join("never-spawn");
        std::fs::write(&fake,[0xcf,0xfa,0xed,0xfe,1,2,3]).unwrap();
        std::fs::set_permissions(&fake,std::fs::Permissions::from_mode(0o700)).unwrap();
        let registry=Registry::load(&[path]).unwrap();
        let mut panel=RuntimePanel::default();let ctx=egui::Context::default();
        assert!(!panel.holds_inventory());
        panel.begin_review(registry,"fixture.ui".into(),fake,ctx.clone());
        let start=std::time::Instant::now();
        while panel.pending_review.is_some(){panel.tick(&ctx);assert!(start.elapsed()<Duration::from_secs(3));thread::sleep(Duration::from_millis(2));}
        assert!(panel.review.is_some());assert!(panel.worker.is_none());assert!(panel.registered.is_empty());
        assert!(panel.holds_inventory());
        panel.cancel_review();
        assert!(panel.review.is_none());assert!(!panel.holds_inventory());assert!(panel.worker.is_none());
    }
}
