//! Native merge preview for exact Git stages and reviewed result-buffer
//! choices. Adapted layout from pinned Code OSS merge editor interfaces:
//! Current/Incoming above, optional Base, and Result below.
use super::*;
use std::sync::Arc;
use fe_scm::{Choice,ConflictSnapshot,MergeEdit,StageSnapshot};

pub(super) const MAX_BUFFER_BYTES:usize=2*1024*1024;
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) struct BufferKey{
    pub tab_id:u64,
    pub file_identity:(u64,u64),
    pub instance:u64,
    pub revision:u64,
    pub epoch:u64,
}
impl BufferKey{
    pub fn of(tab:&model::Tab)->Option<Self>{
        if tab.disk_state.is_some(){return None;}
        Some(Self{tab_id:tab.id,file_identity:tab.file_identity?,instance:tab.model.doc.instance_id(),
            revision:tab.model.doc.revision(),epoch:tab.model.doc.change_epoch()})
    }
}
struct Buffer{
    key:BufferKey,
    text:String,
    view:Preview,
}
pub(super) struct MergePane{
    pub snapshot:Arc<ConflictSnapshot>,
    index:usize,
    full:bool,
    base:bool,
    views:Vec<Preview>,
    buffer:Option<Buffer>,
}
fn stage_text(stage:&Option<StageSnapshot>)->String{
    stage.as_ref().map_or_else(||"[Absent]".into(),|s|{
        s.text.clone().unwrap_or_else(||format!("[{}]",s.unavailable.as_deref().unwrap_or("Unavailable")))
    })
}
impl MergePane{
    pub(super) fn new(snapshot:Arc<ConflictSnapshot>)->Self{
        let mut this=Self{snapshot,index:0,full:false,base:false,views:Vec::new(),buffer:None};
        this.rebuild();
        this
    }
    fn rebuild(&mut self){
        let region=if self.full{None}else{self.snapshot.plan.as_ref().and_then(|p|p.regions().get(self.index))};
        let stages=match region{
            Some(r)=>vec![r.current.clone(),r.base.clone().unwrap_or_default(),r.incoming.clone()],
            None=>vec![stage_text(&self.snapshot.current),stage_text(&self.snapshot.base),stage_text(&self.snapshot.incoming)],
        };
        self.views=stages.into_iter().map(|text|Preview::new(text,PreviewKind::Merge)).collect();
    }
    pub(super) fn key(&self)->Option<BufferKey>{self.buffer.as_ref().map(|b|b.key)}
    pub(super) fn result_snapshot(&self)->Option<(BufferKey,String)>{
        self.buffer.as_ref().map(|b|(b.key,b.text.clone()))
    }
    pub(super) fn sync(&mut self,tab:Option<&model::Tab>){
        let key=tab.and_then(BufferKey::of);
        if key==self.key(){return;}
        self.buffer=tab.and_then(|tab|{
            let key=BufferKey::of(tab)?;
            if tab.model.doc.len_bytes()>MAX_BUFFER_BYTES{return None;}
            let text=tab.model.doc.to_string();
            let view=Preview::new(text.clone(),PreviewKind::Merge);
            Some(Buffer{key,text,view})
        });
    }
    pub(super) fn show(&mut self,ui:&mut egui::Ui,enabled:bool)->Option<(usize,Choice)>{
        let palette=chrome::paint_palette(ui.ctx());
        let regions=self.snapshot.plan.as_ref().map_or(0,|p|p.regions().len());
        let mut rebuild=false;
        let mut choice=None;
        ui.horizontal_wrapped(|ui|{
            if regions>0{
                if ui.add_enabled(self.index>0,egui::Button::new("Previous conflict").small()).clicked(){
                    self.index-=1;rebuild=true;
                }
                if ui.add_enabled(self.index+1<regions,egui::Button::new("Next conflict").small()).clicked(){
                    self.index+=1;rebuild=true;
                }
                ui.small(format!("Conflict {}/{}",self.index+1,regions));
            }else{ui.small(self.snapshot.kind.label());}
            if ui.checkbox(&mut self.base,"Show base").changed(){ui.ctx().request_repaint();}
            if ui.checkbox(&mut self.full,"Full stages").changed(){rebuild=true;}
        });
        if rebuild{self.rebuild();}
        if regions>0 {
            let available=enabled && self.buffer.is_some();
            ui.horizontal_wrapped(|ui|{
                for (label,selected) in [
                    ("Review Current",Choice::Current),("Review Incoming",Choice::Incoming),("Review Both",Choice::Both),
                ]{
                    if theme_ui::button(ui,palette,label,theme_ui::ButtonKind::Secondary,available).clicked(){
                        choice=Some((self.index,selected));
                    }
                }
            });
            ui.small("Resolve one uniquely verified conflict region only; never replace or combine whole files.");
        }else{
            ui.label("Read-only stage preview. This conflict cannot be resolved by the ordinary text-region workflow.");
        }
        let stage_height=(ui.available_height()*0.33).clamp(100.,230.);
        let indices=if self.base{vec![0,1,2]}else{vec![0,2]};
        ui.columns(indices.len(),|cols|{
            for (ui,idx) in cols.iter_mut().zip(indices){
                let (label,stage)=match idx{0=>("Current",&self.snapshot.current),1=>("Base",&self.snapshot.base),_=>("Incoming",&self.snapshot.incoming)};
                let (rect,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),24.),egui::Sense::hover());
                ui.painter().rect_filled(rect,0.,palette.tab_bar);
                ui.painter().text(rect.left_center()+egui::vec2(8.,0.),egui::Align2::LEFT_CENTER,label,
                    egui::FontId::proportional(13.),palette.editor_fg);
                if let Some(stage)=stage{
                    ui.small(format!("{} · {:06o}",stage.oid.chars().take(8).collect::<String>(),stage.mode));
                }
                ui.push_id(("merge-stage",idx),|ui| self.views[idx].draw_compact(ui,stage_height));
            }
        });
        ui.separator();
        ui.label(RichText::new("Result · open working copy").strong().color(palette.editor_fg));
        if let Some(buffer)=self.buffer.as_mut(){
            ui.small("Accepted choices change this buffer as one undoable edit. Close merge editor to edit, undo or save. Nothing is staged automatically.");
            ui.push_id("merge-result",|ui|{
                let h=ui.available_height().max(100.);
                buffer.view.draw_compact(ui,h);
            });
        }else{
            ui.label("Open the conflicted file in Explorer, then reopen Merge Changes. A bounded existing working copy with an unchanged physical file identity is required.");
        }
        choice
    }
}

pub(super) struct ReviewPane{
    old:Preview,
    new:Preview,
}
impl ReviewPane{
    pub(super) fn new(edit:&MergeEdit)->Self{
        Self{old:Preview::new(edit.expected.clone(),PreviewKind::Merge),
            new:Preview::new(edit.replacement.clone(),PreviewKind::Merge)}
    }
    pub(super) fn show(&mut self,ui:&mut egui::Ui){
        ui.columns(2,|cols|{
            cols[0].label("Exactly matched marker region");
            cols[0].push_id("merge-confirm-old",|ui|self.old.draw_compact(ui,240.));
            cols[1].label("Reviewed replacement");
            cols[1].push_id("merge-confirm-new",|ui|self.new.draw_compact(ui,240.));
        });
    }
}
