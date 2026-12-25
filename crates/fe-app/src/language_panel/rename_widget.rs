//! Explicit F2 rename. The first Enter only requests a preview.
//! Name-field dimensions, corner radius, font and tokens follow pinned Code-OSS
//! editor/contrib/rename/browser/renameWidget.{ts,css}. Our review step is
//! deliberately stricter than the upstream direct rename path. Only a
//! subsequent confirm click or Cmd/Ctrl+Enter applies the whole current
//! one-document change. This UI does not grant protocol-side write access;
//! an already approved local binary still runs with its ordinary OS access.
use super::*;
use crate::{editor_ops,virtual_editor::surface_caret,App};
use egui::{FontId,Pos2,Rect,Vec2};
use fe_lsp::{PreparedName,RenameEdits};

fn input_id()->egui::Id{egui::Id::new("fe-editor-rename-name")}
fn review_id()->egui::Id{egui::Id::new("fe-editor-rename-review")}
enum Phase{
    Prepare,
    Input{prepared:Box<PreparedName>,name:String,focus:bool},
    Waiting{prepared:Box<PreparedName>,name:String},
    Review{prepared:Box<PreparedName>,name:String,edits:Box<RenameEdits>,focus:bool},
}
pub(super) struct Rename{
    widget:egui::Id,instance:u64,epoch:u64,byte:usize,path:PathBuf,uri:String,version:i32,
    rect:Option<Rect>,phase:Phase,keyboard:Option<Intent>,
}
enum Intent{Cancel,Preview,Apply}
impl App{
    pub(crate) fn begin_editor_rename(&mut self){
        let c=&self.ui_ctx;
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget())else{return;};
        let head=self.active_input_selection(c,false).1;
        let Some((path,doc,byte))=editor_ops::language_input_at(&self.tabs[idx],head)else{return;};
        if self.language.request_query(QueryKind::PrepareRename,Some((path,doc,byte))).is_none(){
            self.status.clone_from(&self.language.status);return;
        }
        let shared=self.language.shared.as_ref().unwrap();
        self.language.rename=Some(Rename{widget,instance:doc.instance_id(),epoch:doc.change_epoch(),byte,path:path.into(),uri:shared.uri.clone(),
            version:shared.version,rect:None,phase:Phase::Prepare,keyboard:None});
        self.focus_editor=false;c.memory_mut(|m|m.request_focus(widget));c.request_repaint();
    }
    fn end_rename(&mut self,c:&egui::Context,widget:egui::Id,restore:bool){
        let restore=restore && self.focused_editor_widget()==Some(widget) && c.input(|i|i.focused)
            && c.memory(|m|[widget,input_id(),review_id()].iter().any(|&id|m.has_focus(id)||(m.focused().is_none()&&m.had_focus_last_frame(id))));
        self.language.rename=None;self.language.abandon_hover_query();
        c.memory_mut(|m|{m.surrender_focus(input_id());m.surrender_focus(review_id());if restore{m.request_focus(widget);}});
        if restore {self.focus_editor=true;}
        c.request_repaint();
    }
    fn rename_target(&self,c:&egui::Context,r:&Rename)->Option<(usize,usize)>{
        if hover_widget::modal(self)||!c.input(|i|i.focused)||self.focused_editor_widget()!=Some(r.widget){return None;}
        let idx=self.checked_focused_copy().ok().flatten()?;let tab=&self.tabs[idx];
        let head=self.active_input_selection(c,false).1;
        let (path,doc,byte)=editor_ops::language_input_at(tab,head)?;let shared=self.language.shared.as_ref()?;
        if path!=r.path||doc.instance_id()!=r.instance||doc.change_epoch()!=r.epoch||byte!=r.byte||
            shared.uri!=r.uri||shared.version!=r.version||!shared.matches(Some((path,doc))){return None;}
        Some((idx,head))
    }
    pub(super) fn route_rename_input(&mut self,c:&egui::Context){
        let Some(r)=self.language.rename.as_ref()else{return;};let widget=r.widget;
        if self.rename_target(c,r).is_none(){self.end_rename(c,widget,false);return;}
        let outside=c.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|pt|r.rect.is_none_or(|b|!b.contains(pt))));
        if outside{self.end_rename(c,widget,false);return;}
        let owns=c.memory(|m|[r.widget,input_id(),review_id()].iter().any(|&id|m.has_focus(id)||
            (m.focused().is_none()&&m.had_focus_last_frame(id))));
        if owns&&c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){
            self.end_rename(c,widget,true);return;
        }
        let local_id=match r.phase{Phase::Input{..}=>input_id(),Phase::Review{..}=>review_id(),_=>return};
        if !c.memory(|m|m.has_focus(local_id)){return;}
        let review=matches!(r.phase,Phase::Review{..});
        let mut intent=None;
        // Own Enter before the focused TextEdit can surrender focus or the
        // editor can insert a line. Key repeats never confirm an edit.
        c.input_mut(|i|i.events.retain(|e|{
            if let egui::Event::Key{key:egui::Key::Enter,pressed,repeat,modifiers,..}=e{
                if *pressed && !*repeat && modifiers.is_none() && !review{intent=Some(Intent::Preview);}
                if *pressed && !*repeat && review && modifiers.matches_exact(egui::Modifiers::COMMAND){intent=Some(Intent::Apply);}
                false
            }else{true}
        }));
        self.language.rename.as_mut().unwrap().keyboard=intent;
    }
    pub(super) fn show_editor_rename(&mut self,c:&egui::Context){
        let Some(mut r)=self.language.rename.take()else{return;};
        let Some((idx,head))=self.rename_target(c,&r)else{self.end_rename(c,r.widget,false);return;};
        let tab=&self.tabs[idx];let doc=&tab.model.doc;
        let Some(anchor)=surface_caret::current(c,r.widget,doc,head)else{self.end_rename(c,r.widget,false);return;};
        let Some(server)=self.language.session.as_ref()else{self.end_rename(c,r.widget,false);return;};
        if let Some((origin,reply))=self.language.query_reply.take(){
            if !query_origin_current(self.language.shared.as_ref(),server,&origin,Some((&r.path,doc,r.byte))){self.end_rename(c,r.widget,false);return;}
            let prev=std::mem::replace(&mut r.phase,Phase::Prepare);
            r.phase=match (prev,reply){
                (Phase::Prepare,QueryReply::PreparedRename(Some(prepared))) if server.prepared_rename_current(&prepared,doc)=>{
                    let name=prepared.placeholder().to_owned();
                    Phase::Input{prepared,name,focus:true}
                }
                (Phase::Waiting{prepared,name},QueryReply::Rename(Some(edits))) if server.checked_rename(&edits,doc).is_ok()=>{
                    Phase::Review{prepared,name,edits,focus:true}
                }
                _=>{self.status="No complete, current single-document rename was proposed.".into();self.end_rename(c,r.widget,true);return;}
            };
        }
        if matches!(r.phase,Phase::Prepare|Phase::Waiting{..}) && self.language.pending_query.is_none(){
            self.status.clone_from(&self.language.status);self.end_rename(c,r.widget,true);return;
        }
        let owned=c.memory(|m|[r.widget,input_id(),review_id()].iter().any(|&id|m.has_focus(id)||(m.focused().is_none()&&m.had_focus_last_frame(id))));
        let pointer=r.rect.is_some_and(|rect|c.input(|i|i.pointer.interact_pos().is_some_and(|pt|rect.contains(pt))&&(i.pointer.any_down()||i.pointer.any_released())));
        if !owned&&!pointer{self.end_rename(c,r.widget,false);return;}
        let p=self.theme.palette();
        let theme=self.theme.snapshot().resolved();
        let token=|key:&str|theme.color(key).map(crate::theme_ui::color);
        let background=token("editorWidget.background").unwrap_or(p.widget);
        let border=token("editorWidget.border").or_else(||token("contrastBorder")).map_or(egui::Stroke::NONE,|col|egui::Stroke::new(1.,col));
        let shadow=token("widget.shadow");
        let bounds=anchor.bounds.intersect(c.screen_rect());
        let (want_w,want_h)=match &r.phase{
            Phase::Prepare|Phase::Waiting{..}=>(235.,27.),
            Phase::Input{name,..}=>(((name.chars().count() as f32*anchor.font*0.65+25.).clamp(200.,400.)),58.),
            Phase::Review{edits,..}=>(465.,66.+22.*edits.locations().len().min(8) as f32),
        };
        let width=want_w.min(bounds.width());let above=(anchor.caret.top()-bounds.top()).max(0.);
        let below=(bounds.bottom()-anchor.caret.bottom()).max(0.);let down=below>=want_h||below>=above;
        let height=want_h.min(if down{below}else{above});if width<90.||height<24.{self.end_rename(c,r.widget,true);return;}
        let x=anchor.caret.left().clamp(bounds.left(),(bounds.right()-width).max(bounds.left()));
        let box_=Rect::from_min_size(Pos2::new(x,if down{anchor.caret.bottom()}else{anchor.caret.top()-height}),Vec2::new(width,height));r.rect=Some(box_);
        let mut intent=None;let keyboard=r.keyboard.take();
        egui::Area::new(egui::Id::new("fe-editor-rename-widget")).order(egui::Order::Foreground).fixed_pos(box_.min)
            .movable(false).constrain(false).fade_in(false).default_size(box_.size()).show(c,|ui|{
            ui.set_min_size(box_.size());ui.set_max_size(box_.size());if ui.is_sizing_pass(){return;}
            if let Some(color)=shadow{ui.painter().add(egui::epaint::Shadow{offset:Vec2::ZERO,blur:8.,spread:2.,color}.as_shape(box_,4.));}
            ui.painter().rect(box_,4.,background,border);
            let inner=box_.shrink(4.);let mut body=ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            body.set_clip_rect(inner);body.spacing_mut().item_spacing=Vec2::new(3.,2.);
            match &mut r.phase{
                Phase::Prepare=>{body.label("Preparing rename…");}
                Phase::Waiting{..}=>{body.label("Checking all rename edits…");}
                Phase::Input{prepared,name,focus}=>{
                    body.visuals_mut().extreme_bg_color=p.quick.input;
                    let out=egui::TextEdit::singleline(name).id(input_id()).font(FontId::monospace(anchor.font)).char_limit(256)
                        .text_color(p.quick.input_fg).desired_width(inner.width()).show(&mut body);
                    if *focus{
                        *focus=false;out.response.request_focus();let mut state=out.state;
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0),egui::text::CCursor::new(name.chars().count()))));
                        state.store(c,input_id());
                    }
                    let valid=fe_lsp::valid_rename_name(name)&&name!=prepared.original();
                    if valid && matches!(keyboard,Some(Intent::Preview)){intent=Some(Intent::Preview);}
                    body.label(egui::RichText::new("Enter to preview  •  Esc to cancel").size(0.8*anchor.font).color(p.quick.input_fg.gamma_multiply(0.8)));
                }
                Phase::Review{prepared,name,edits,focus}=>{
                    let _=body.interact(inner,review_id(),egui::Sense::focusable_noninteractive());
                    if *focus{*focus=false;body.memory_mut(|m|m.request_focus(review_id()));}
                    let n=edits.locations().len();let filename=r.path.file_name().and_then(|s|s.to_str()).unwrap_or("File");
                    body.label(egui::RichText::new(format!("{filename}  ·  {n} {}",if n==1{"replacement"}else{"replacements"})).strong());
                    let row=22.;let available=(inner.height()-48.).max(16.);
                    egui::ScrollArea::vertical().id_salt("fe-rename-preview-edits").max_height(available).auto_shrink([false,true]).show_rows(&mut body,row,n,|ui,rows|{
                        for i in rows{
                            let target=edits.locations()[i].range().start;
                            let mut job=egui::text::LayoutJob::default();job.wrap.max_rows=1;job.wrap.max_width=inner.width();
                            job.append(&format!("Ln {}, Col {}",target.line+1,target.character+1),0.,egui::TextFormat::simple(FontId::proportional(11.),p.dim));
                            job.append(prepared.original(),9.,egui::TextFormat::simple(FontId::monospace(13.),p.deleted));
                            job.append(" → ",0.,egui::TextFormat::simple(FontId::proportional(12.),p.fg));
                            job.append(name,0.,egui::TextFormat::simple(FontId::monospace(13.),p.added));
                            ui.label(job);
                        }
                    });
                    body.horizontal(|ui|{
                        if ui.button(format!("Apply {n} {}",if n==1{"edit"}else{"edits"})).clicked(){intent=Some(Intent::Apply);}
                        if ui.button("Cancel").clicked(){intent=Some(Intent::Cancel);}
                        ui.weak(if cfg!(target_os="macos"){"⌘↵ to apply"}else{"Ctrl+Enter to apply"});
                    });
                    if matches!(keyboard,Some(Intent::Apply)){
                        intent=Some(Intent::Apply);
                    }
                }
            }
        });
        match intent{
            None=>{self.language.rename=Some(r);}
            Some(Intent::Cancel)=>self.end_rename(c,r.widget,true),
            Some(Intent::Preview)=>{
                let Phase::Input{prepared,name,..}=r.phase else{return;};
                let Some(server)=self.language.session.as_mut()else{self.end_rename(c,r.widget,true);return;};
                match server.request_rename(&prepared,&name,doc){
                    Ok(req)=>{self.language.pending_query=Some(req);r.phase=Phase::Waiting{prepared,name};self.language.rename=Some(r);
                        c.memory_mut(|m|m.request_focus(anchor.widget));self.language.status="Reviewing proposed rename; no edit has been applied.".into();}
                    Err(e)=>{self.status=e.to_string();self.end_rename(c,r.widget,true);}
                }
            }
            Some(Intent::Apply)=>{
                let Phase::Review{edits,..}=r.phase else{return;};
                let Ok(op)=server.checked_rename(&edits,doc)else{self.end_rename(c,r.widget,true);return;};
                let action=PanelAction{path:r.path,instance:r.instance,epoch:r.epoch,caret:r.byte,
                    kind:PanelActionKind::ReviewedEdit{range:op.range.clone(),text:op.replacement.clone(),caret_after:op.caret_after}};
                self.end_rename(c,r.widget,true);self.apply_language(c,action);
            }
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::time::{Duration,Instant};
    fn key(k:egui::Key,mods:egui::Modifiers)->Vec<egui::Event>{
        [true,false].map(|pressed|egui::Event::Key{key:k,physical_key:None,pressed,repeat:false,modifiers:mods}).into()
    }
    #[test]
    #[ignore="opt-in synthetic stdio, real F2 key and editor focus"]
    fn actual_f2_review_owns_text_input_and_requires_explicit_one_undo_confirmation(){
        const OLD:&str="let old=1;\r\nold();\n";
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fresh synthetic server required"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let dir=tempfile::tempdir().unwrap();let file=dir.path().join("test.rs");std::fs::write(&file,OLD).unwrap();
        let ctx=egui::Context::default();crate::chrome::font_setup(&ctx);
        let mut app=App::new(&ctx,Some(file.clone()));app.focus_editor=true;app.select=Some((4,4));
        app.language.session=Some(LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap());
        let mut keys=crate::commands::Keys::default();
        let mut paint=|app:&mut App,events:Vec<egui::Event>|{
            let output=ctx.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,600.))),..Default::default()},|c|{
                let i=app.current.unwrap();let widget=app.focused_editor_widget().unwrap();
                let head=app.active_input_selection(c,false).1;app.language.poll(c,editor_ops::language_input_at(&app.tabs[i],head));
                app.route_language_overlay_typing(c);
                for a in keys.read(c,c.memory(|m|m.has_focus(widget)),true,false){app.act(a);}
                egui::CentralPanel::default().show(c,|ui|{
                    let mut input=crate::group_surface::FrameInput::new(Some(widget));
                    app.editor_surface(ui,c,i,app.theme.palette(),&mut input);
                });
                app.show_language_overlay(c);
            });
            output.shapes.into_iter().filter_map(|s|if let egui::Shape::Text(t)=s.shape{Some(t.galley.job.text.clone())}else{None}).collect::<Vec<_>>()
        };
        let until=Instant::now()+Duration::from_secs(20);
        while app.language.session.as_ref().unwrap().state()!=SessionState::Ready{
            paint(&mut app,vec![]);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));
        }
        let none=egui::Modifiers::NONE;
        paint(&mut app,key(egui::Key::F2,none));
        assert!(app.language.shared.is_none()&&app.language.rename.is_none()&&app.language.pending_query.is_none());
        let t=&app.tabs[0];app.language.share(t.path.as_deref().unwrap(),&t.model.doc,Some("rust"));
        for name in ["cancel","external","fresh"]{
            paint(&mut app,key(egui::Key::F2,none));let until=Instant::now()+Duration::from_secs(5);
            while !ctx.memory(|m|m.has_focus(input_id())){
                let _=paint(&mut app,vec![]);assert!(Instant::now()<until,"rename absent: {:?}, {} / {}",app.active_input_selection(&ctx,false),app.language.status,app.status);
                std::thread::sleep(Duration::from_millis(2));
            }
            paint(&mut app,vec![egui::Event::Text(name.into())]);
            assert!(matches!(app.language.rename.as_ref().map(|r|&r.phase),Some(Phase::Input{name:s,..}) if s==name));
            assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
            if name=="cancel"{paint(&mut app,key(egui::Key::Escape,none));assert!(app.language.rename.is_none());continue;}
            paint(&mut app,key(egui::Key::Enter,none));
            loop{
                let labels=paint(&mut app,vec![]);
                if name=="external"&&app.language.rename.is_none(){assert!(app.status.contains("another document"),"{} / {}",app.status,app.language.status);break;}
                if ctx.memory(|m|m.has_focus(review_id())) && labels.iter().any(|s|s.contains("2 replacements")){
                    assert_eq!(name,"fresh");assert!(labels.iter().any(|s|s=="Ln 1, Col 5old → fresh"));assert!(labels.iter().any(|s|s=="Ln 2, Col 1old → fresh"));
                    assert!(labels.iter().any(|s|s=="Apply 2 edits"));break;
                }
                assert!(Instant::now()<until,"no review: {} / {}",app.status,app.language.status);std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
        }
        paint(&mut app,key(egui::Key::Enter,none));
        assert!(ctx.memory(|m|m.has_focus(review_id())));assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
        paint(&mut app,key(egui::Key::Enter,egui::Modifiers::COMMAND));
        assert!(app.language.rename.is_none());assert_eq!(app.tabs[0].model.doc.to_string(),"let fresh=1;\r\nfresh();\n");
        paint(&mut app,vec![]);assert_eq!(app.active_input_selection(&ctx,false),(9,9));assert_eq!(std::fs::read_to_string(file).unwrap(),OLD);
        app.act(crate::Action::Undo);assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
        app.language.stop();
    }
}
