//! Explicit Format Document command. Its complete before/after preview
//! virtualizes rows; a full-file replacement need not paint a whole file.
use super::*;
use crate::{editor_ops,virtual_editor::surface_caret,App};
use egui::{Align2,FontId,Pos2,Rect,Vec2};
use fe_lsp::{FormatOptions,FormatPlan,FormatSide};
fn id()->egui::Id{egui::Id::new("native-format-document-review")}
pub(super) struct Format{
    widget:egui::Id,path:PathBuf,instance:u64,epoch:u64,byte:usize,version:i32,options:FormatOptions,
    plan:Option<Box<FormatPlan>>,focus:bool,rect:Option<Rect>,accepted:bool,
}
pub(super) fn options(app:&App)->FormatOptions{
    FormatOptions{tab_size:app.prefs.values.tab_size.clamp(1,32),insert_spaces:app.prefs.values.insert_spaces}
}
impl App{
    pub(crate) fn begin_editor_format(&mut self){
        let c=&self.ui_ctx;let opts=options(self);
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget())else{return;};
        let head=self.active_input_selection(c,false).1;let Some((path,doc,byte))=editor_ops::language_input_at(&self.tabs[idx],head)else{return;};
        if self.language.request_query_options(QueryKind::Format,Some((path,doc,byte)),Some(opts)).is_none(){self.status.clone_from(&self.language.status);return;}
        let version=self.language.shared.as_ref().unwrap().version;
        self.language.format=Some(Format{widget,path:path.into(),instance:doc.instance_id(),epoch:doc.change_epoch(),byte,version,options:opts,
            plan:None,focus:true,rect:None,accepted:false});
        c.memory_mut(|m|m.request_focus(widget));self.focus_editor=false;c.request_repaint();
    }
    fn stop_format(&mut self,c:&egui::Context,widget:egui::Id,restore:bool){
        self.language.format=None;self.language.abandon_hover_query();
        let restore=restore&&c.input(|i|i.focused)&&self.focused_editor_widget()==Some(widget)&&c.memory(|m|[id(),widget].iter().any(|&i|m.has_focus(i)||(m.focused().is_none()&&m.had_focus_last_frame(i))));
        c.memory_mut(|m|{m.surrender_focus(id());if restore{m.request_focus(widget);}});
        if restore{self.focus_editor=true;}
        c.request_repaint();
    }
    fn format_target(&self,c:&egui::Context,f:&Format)->Option<(usize,usize)>{
        if hover_widget::modal(self)||!c.input(|i|i.focused)||self.focused_editor_widget()!=Some(f.widget)||f.options!=options(self){return None;}
        let idx=self.checked_focused_copy().ok().flatten()?;let t=&self.tabs[idx];let head=self.active_input_selection(c,false).1;
        let (path,doc,byte)=editor_ops::language_input_at(t,head)?;let shared=self.language.shared.as_ref()?;let server=self.language.session.as_ref()?;
        if path!=f.path||doc.instance_id()!=f.instance||doc.change_epoch()!=f.epoch||byte!=f.byte||shared.version!=f.version||!shared.matches(Some((path,doc))){return None;}
        if f.plan.as_ref().is_some_and(|p|server.checked_format(p,doc,f.options).is_err()){return None;}
        Some((idx,head))
    }
    pub(super) fn route_format_input(&mut self,c:&egui::Context){
        let Some(f)=self.language.format.as_ref()else{return;};let w=f.widget;
        if self.format_target(c,f).is_none()||c.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|p|f.rect.is_none_or(|r|!r.contains(p)))){
            self.stop_format(c,w,false);return;
        }
        let own=c.memory(|m|[id(),w].iter().any(|&i|m.has_focus(i)||(m.focused().is_none()&&m.had_focus_last_frame(i))));
        if own&&c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){self.stop_format(c,w,true);return;}
        if f.plan.is_none()||!c.memory(|m|m.has_focus(id())){return;}
        let mut accept=false;
        c.input_mut(|i|i.events.retain(|e|if let egui::Event::Key{key:egui::Key::Enter,pressed,repeat,modifiers,..}=e{
            if *pressed&&!*repeat&&modifiers.matches_exact(egui::Modifiers::COMMAND){accept=true;}false
        }else{true}));
        self.language.format.as_mut().unwrap().accepted=accept;
    }
    pub(super) fn show_format(&mut self,c:&egui::Context){
        let Some(mut f)=self.language.format.take()else{return;};let Some((idx,head))=self.format_target(c,&f)else{self.stop_format(c,f.widget,false);return;};
        let doc=&self.tabs[idx].model.doc;let Some(anchor)=surface_caret::current(c,f.widget,doc,head)else{self.stop_format(c,f.widget,false);return;};
        let server=self.language.session.as_ref().unwrap();
        if let Some((origin,reply))=self.language.query_reply.take(){
            if !query_origin_current(self.language.shared.as_ref(),server,&origin,Some((&f.path,doc,f.byte))){self.stop_format(c,f.widget,false);return;}
            match reply{
                QueryReply::Format(Some(plan)) if server.checked_format(&plan,doc,f.options).is_ok()=>{f.plan=Some(plan);f.focus=true;}
                QueryReply::Format(None)=>{self.status="Document is already formatted.".into();self.stop_format(c,f.widget,true);return;}
                _=>{self.stop_format(c,f.widget,false);return;}
            }
        }
        if f.plan.is_none()&&self.language.pending_query.is_none(){self.status.clone_from(&self.language.status);self.stop_format(c,f.widget,true);return;}
        let owned=c.memory(|m|[id(),f.widget].iter().any(|&i|m.has_focus(i)||(m.focused().is_none()&&m.had_focus_last_frame(i))));
        let pointer=f.rect.is_some_and(|r|c.input(|i|i.pointer.interact_pos().is_some_and(|p|r.contains(p))&&(i.pointer.any_down()||i.pointer.any_released())));
        if !owned&&!pointer{self.stop_format(c,f.widget,false);return;}
        let p=self.theme.palette();let t=self.theme.snapshot().resolved();let token=|k:&str|t.color(k).map(crate::theme_ui::color);
        let wanted=f.plan.as_ref().map_or(Vec2::new(220.,28.),|plan|Vec2::new(590.,(70.+19.*plan.line_count().min(13) as f32).min(318.)));
        let bounds=anchor.bounds.intersect(c.screen_rect());let above=(anchor.caret.top()-bounds.top()).max(0.);let below=(bounds.bottom()-anchor.caret.bottom()).max(0.);
        let down=below>=wanted.y||below>=above;let size=Vec2::new(wanted.x.min(bounds.width()),wanted.y.min(if down{below}else{above}));
        if size.x<120.||size.y<24.{self.stop_format(c,f.widget,true);return;}
        let x=anchor.caret.left().clamp(bounds.left(),(bounds.right()-size.x).max(bounds.left()));
        let rect=Rect::from_min_size(Pos2::new(x,if down{anchor.caret.bottom()}else{anchor.caret.top()-size.y}),size);f.rect=Some(rect);
        let mut cancel=false;let mut apply=std::mem::take(&mut f.accepted);
        egui::Area::new(egui::Id::new("native-document-formatting-widget")).order(egui::Order::Foreground).fixed_pos(rect.min)
            .movable(false).constrain(false).fade_in(false).default_size(rect.size()).show(c,|ui|{
            ui.set_min_size(rect.size());ui.set_max_size(rect.size());if ui.is_sizing_pass(){return;}
            if let Some(color)=token("widget.shadow"){ui.painter().add(egui::epaint::Shadow{offset:Vec2::new(0.,2.),blur:8.,spread:0.,color}.as_shape(rect,5.));}
            ui.painter().rect(rect,5.,token("editorWidget.background").unwrap_or(p.widget),egui::Stroke::new(1.,token("editorWidget.border").unwrap_or(p.edge)));
            let inner=rect.shrink(5.);let mut body=ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            body.set_clip_rect(inner);body.spacing_mut().item_spacing=Vec2::new(2.,2.);
            let Some(plan)=f.plan.as_ref()else{body.weak("Checking document formatting…");return;};
            let _=body.interact(inner,id(),egui::Sense::focusable_noninteractive());if f.focus{f.focus=false;body.memory_mut(|m|m.request_focus(id()));}
            body.label(egui::RichText::new(format!("Format Document  ·  {} {}",plan.changes().len(),if plan.changes().len()==1{"change"}else{"changes"})).strong());
            let font=FontId::monospace(13.);let cell=body.fonts(|f|f.glyph_width(&font,' '));
            let width=(cell*(plan.max_line_bytes()*2+8) as f32).max(inner.width()-12.);
            let h=(inner.height()-51.).max(17.);
            egui::ScrollArea::both().id_salt("format-diff-scroll").max_height(h).auto_shrink([false,false]).show_rows(&mut body,17.,plan.line_count(),|ui,rows|{
                ui.set_min_width(width);
                for row in rows{
                    let Some((side,change,line))=plan.line(row)else{continue;};
                    let (r,_)=ui.allocate_exact_size(Vec2::new(width,17.),egui::Sense::hover());
                    let (label,color)=match side{
                        FormatSide::Header=>{let q=change.range;(format!("Ln {}, Col {} to Ln {}, Col {}",q.start.line+1,q.start.character+1,q.end.line+1,q.end.character+1),p.dim)}
                        FormatSide::Before=>(format!("− {}",super::quick_fix_widget::shown(line)),p.deleted),
                        FormatSide::After=>(format!("+ {}",super::quick_fix_widget::shown(line)),p.added),
                    };
                    ui.painter().text(r.left_center()+Vec2::new(3.,0.),Align2::LEFT_CENTER,label,font.clone(),color);
                }
            });
            body.horizontal(|ui|{
                if ui.button("Apply formatting").clicked(){apply=true;}
                if ui.button("Cancel").clicked(){cancel=true;}
                ui.weak(format!("{} · Tab size {}",if f.options.insert_spaces{"Spaces"}else{"Tabs"},f.options.tab_size));
            });
        });
        if cancel{self.stop_format(c,f.widget,true);return;}
        if !apply{self.language.format=Some(f);return;}
        let Some(plan)=f.plan.as_ref()else{self.stop_format(c,f.widget,false);return;};
        let Ok(op)=server.checked_format(plan,doc,f.options)else{self.stop_format(c,f.widget,false);return;};
        let action=PanelAction{path:f.path,instance:f.instance,epoch:f.epoch,caret:f.byte,kind:PanelActionKind::ReviewedEdit{
            range:op.range.clone(),text:op.replacement.clone(),caret_after:op.caret_after}};
        self.stop_format(c,f.widget,true);self.apply_language(c,action);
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
    #[ignore="opt-in synthetic server stdio, real platform chord, editor surface and preview"]
    fn actual_format_document_reviews_full_provider_edit_and_preserves_caret_options_and_undo(){
        const OLD:&str="let t=1;\r\nnext();\n";
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fresh synthetic server required"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let dir=tempfile::tempdir().unwrap();let file=dir.path().join("format.rs");std::fs::write(&file,OLD).unwrap();
        let ctx=egui::Context::default();crate::chrome::font_setup(&ctx);let mut app=App::new(&ctx,Some(file.clone()));
        app.prefs.values.tab_size=3;app.prefs.values.insert_spaces=false;app.focus_editor=true;app.select=Some((14,14));
        app.language.session=Some(LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap());
        let mut keys=crate::commands::Keys::default();
        let mut frame=|app:&mut App,events:Vec<egui::Event>|{
            let output=ctx.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,600.))),..Default::default()},|c|{
                let i=app.current.unwrap();let widget=app.focused_editor_widget().unwrap();let head=app.active_input_selection(c,false).1;
                app.language.poll(c,editor_ops::language_input_at(&app.tabs[i],head));app.route_language_overlay_typing(c);
                for a in keys.read(c,c.memory(|m|m.has_focus(widget)),true,false){app.act(a);}
                egui::CentralPanel::default().show(c,|ui|{let mut input=crate::group_surface::FrameInput::new(Some(widget));
                    app.editor_surface(ui,c,i,app.theme.palette(),&mut input);});app.show_language_overlay(c);
            });output.shapes.into_iter().filter_map(|s|if let egui::Shape::Text(t)=s.shape{Some(t.galley.job.text.clone())}else{None}).collect::<Vec<_>>()
        };
        let until=Instant::now()+Duration::from_secs(20);
        while app.language.session.as_ref().unwrap().state()!=SessionState::Ready{frame(&mut app,vec![]);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));}
        let (k,mods)=if cfg!(target_os="linux"){(egui::Key::I,egui::Modifiers{shift:true,..egui::Modifiers::COMMAND})}
            else{(egui::Key::F,egui::Modifiers{shift:true,alt:true,..Default::default()})};
        frame(&mut app,key(k,mods));assert!(app.language.format.is_none()&&app.language.shared.is_none());
        let t=&app.tabs[0];app.language.share(t.path.as_deref().unwrap(),&t.model.doc,Some("rust"));
        for attempt in 0..3{
            frame(&mut app,key(k,mods));let until=Instant::now()+Duration::from_secs(6);
            loop{
                let labels=frame(&mut app,vec![]);
                if labels.iter().any(|s|s=="Format Document  ·  1 change")&&ctx.memory(|m|m.has_focus(id())){
                    for text in ["Ln 1, Col 6 to Ln 1, Col 7","− “=”","+ “ = ”","Apply formatting","Tabs · Tab size 3"]{
                        assert!(labels.iter().any(|s|s==text),"missing review row: {text}");
                    }
                    break;
                }
                assert!(Instant::now()<until,"no formatting review: {} / {}",app.status,app.language.status);std::thread::sleep(Duration::from_millis(2));
            }
            if attempt==0{
                frame(&mut app,key(egui::Key::Escape,egui::Modifiers::NONE));assert!(app.language.format.is_none());
            }else if attempt==1{
                app.prefs.values.tab_size=8;frame(&mut app,vec![]);assert!(app.language.format.is_none());
                app.prefs.values.tab_size=3;app.focus_editor=true;frame(&mut app,vec![]);
            }
            assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
        }
        frame(&mut app,key(egui::Key::Enter,egui::Modifiers::NONE));assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
        frame(&mut app,key(egui::Key::Enter,egui::Modifiers::COMMAND));assert!(app.language.format.is_none());
        assert_eq!(app.tabs[0].model.doc.to_string(),"let t = 1;\r\nnext();\n");frame(&mut app,vec![]);
        assert_eq!(app.active_input_selection(&ctx,false),(16,16));assert_eq!(std::fs::read_to_string(file).unwrap(),OLD);
        app.act(crate::Action::Undo);assert_eq!(app.tabs[0].model.doc.to_string(),OLD);app.language.stop();
    }
}
