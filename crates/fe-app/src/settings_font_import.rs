//! Read the exact chooser file off the paint thread. Review never changes
//! settings and never installs fonts in the OS. Close/scope edits cancel it.
use crate::{editor_surface::fonts::imported, prefs::Preferences, theme_ui::PaintPalette};
use eframe::egui;
use fe_settings::{SessionOverrides, SettingValue};
use std::{path::PathBuf, sync::{Arc, Weak, mpsc::{self,Receiver,TryRecvError}}};
use fe_workspace::Workspace;

struct Target { user:Arc<SessionOverrides>, owner:Option<Weak<Workspace>> }
impl Target {
    fn capture(p:&Preferences)->Self{Self{user:p.user_snapshot().clone(),owner:p.settings_owner()}}
    fn current(&self,p:&Preferences)->bool {
        Arc::ptr_eq(&self.user,p.user_snapshot()) && match (&self.owner,p.settings_owner()){
            (Some(a),Some(b))=>Weak::ptr_eq(a,&b) && a.strong_count()>0,(None,None)=>true,_=>false
        }
    }
}
enum Stage {
    Idle, Reading(Target, Receiver<Result<imported::Review,String>>),
    Reviewing(Target, imported::Review, usize),
}
pub(super) struct FontTransfer { stage:Stage, notice:Option<String> }
impl Default for FontTransfer {fn default()->Self{Self{stage:Stage::Idle,notice:None}}}
impl FontTransfer {
    pub(super) fn cancel(&mut self) {self.stage=Stage::Idle;self.notice=None;}
    pub(super) fn start(&mut self,path:PathBuf,p:&Preferences,c:&egui::Context){
        if !matches!(self.stage,Stage::Idle) {return}
        let target=Target::capture(p);let (tx,rx)=mpsc::sync_channel(1);let c=c.clone();
        match std::thread::Builder::new().name("fe-selected-typeface".into()).spawn(move||{
            let _=tx.send(imported::Review::read(&path));c.request_repaint();
        }){
            Ok(_)=>{self.stage=Stage::Reading(target,rx);self.notice=None;}
            Err(e)=>self.notice=Some(format!("Could not read selected font: {e}")),
        }
    }
    pub(super) fn poll(&mut self,p:&Preferences,workspace:bool){
        if workspace {self.cancel();return}
        match &self.stage{
            Stage::Reading(t,_)|Stage::Reviewing(t,_,_) if !t.current(p)=>{
                self.stage=Stage::Idle;self.notice=Some("Settings or workspace changed. Choose the font again.".into());return
            }
            _=>{}
        }
        if let Stage::Reading(_,rx)=&self.stage{
            let result=match rx.try_recv(){Ok(r)=>r,Err(TryRecvError::Empty)=>return,
                Err(TryRecvError::Disconnected)=>Err("Font reader stopped".into())};
            let Stage::Reading(t,_)=std::mem::replace(&mut self.stage,Stage::Idle)else{return};
            match result{Ok(r)=>self.stage=Stage::Reviewing(t,r,0),Err(e)=>self.notice=Some(format!("Font not added: {e}"))}
        }
    }
    pub(super) fn controls(&mut self,ui:&mut egui::Ui,p:&Preferences,next:&mut SessionOverrides,paint:PaintPalette){
        let button=|ui:&mut egui::Ui,title:&str|ui.add(egui::Button::new(egui::RichText::new(title).size(12.).color(paint.link)).frame(false)).clicked();
        match &mut self.stage {
            Stage::Idle=>{
                #[cfg(unix)]
                if button(ui,"Choose Local Font File…"){
                    if let Some(path)=rfd::FileDialog::new().add_filter("Local typefaces",&["ttf","otf","ttc"]).pick_file(){self.start(path,p,ui.ctx());}
                }
                #[cfg(not(unix))]
                ui.label("Local font file selection is unavailable on this platform.");
            }
            Stage::Reading(_,_)=>{ui.label("Reading selected font…");if button(ui,"Cancel font review"){self.cancel();}}
            Stage::Reviewing(target,review,selected)=>{
                ui.label("Review this font for this window. Nothing is installed on your computer.");
                if review.faces.len()>1 {
                    egui::ComboBox::from_id_salt("font-face").selected_text(format!("{} · {}",review.faces[*selected].family,review.faces[*selected].weight)).show_ui(ui,|ui|{
                        for (n,face) in review.faces.iter().enumerate(){ui.selectable_value(selected,n,format!("{} · {}",face.family,face.weight));}
                    });
                }else{let choice=&review.faces[*selected];ui.label(format!("{} · {}",choice.family,choice.weight));}
                if button(ui,"Add and Use for This Session"){
                    let chosen=&review.faces[*selected];
                    let mut proposed=next.clone();
                    let result=if !target.current(p) || next.json()!=target.user.json(){Err("Settings changed. Choose the font again.".into())}else{
                        proposed.set("editor.fontFamily",SettingValue::Text(format!("'{}', monospace",chosen.family))).map_err(str::to_owned)
                        .and_then(|_|proposed.set("editor.fontWeight",SettingValue::Text(chosen.weight.to_string())).map_err(str::to_owned))
                        .and_then(|_|imported::install(ui.ctx(),review,*selected))
                    };
                    match result{Ok(())=>{*next=proposed;self.notice=Some("Font added for this window. Workspace and language settings retain precedence.".into());}
                        Err(e)=>self.notice=Some(format!("Font not added: {e}"))}
                    self.stage=Stage::Idle;
                }else if button(ui,"Cancel font review"){self.cancel();}
            }
        }
        if let Some(s)=&self.notice{ui.label(egui::RichText::new(s).size(12.).color(paint.dim));}
    }
}
