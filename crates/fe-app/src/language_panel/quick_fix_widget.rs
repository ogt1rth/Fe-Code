//! Explicit native Quick Fix; Code-OSS's editor.action.quickFix command uses
//! Ctrl/Cmd+Period. Action-widget rows and tokens follow the pinned
//! platform/actionWidget CSS. A separate complete preview is required here.
use super::*;
use crate::{editor_ops,virtual_editor::surface_caret,workbench_icons,App};
use egui::{Align2,FontId,Pos2,Rect,Vec2};
use fe_lsp::FixActions;

fn menu()->egui::Id{egui::Id::new("fe-native-quick-fix-menu")}
#[derive(PartialEq,Eq)]enum Phase{Waiting,Pick,Review}
enum Intent{Preview,Apply,Back,Cancel}
pub(super) struct Fix{
    widget:egui::Id,instance:u64,epoch:u64,byte:usize,path:PathBuf,version:i32,generation:u64,
    phase:Phase,actions:Option<Box<FixActions>>,selected:usize,focus:bool,scroll:bool,rect:Option<Rect>,key:Option<Intent>,
}
pub(super) fn shown(s:&str)->String{
    if s.is_empty(){return "(empty)".into();}
    // Distinguish actual controls from a backslash + n/t/r in source.
    let mut out=String::with_capacity(s.len()+2);out.push('“');
    for c in s.chars(){match c{'\\'=>out.push_str("\\\\"),'\r'=>out.push_str("\\r"),'\n'=>out.push_str("\\n"),'\t'=>out.push_str("\\t"),_=>out.push(c)}}
    out.push('”');out
}
impl App{
    pub(crate) fn begin_editor_quick_fix(&mut self){
        let c=&self.ui_ctx;
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget())else{return;};
        let head=self.active_input_selection(c,false).1;
        let Some((path,doc,byte))=editor_ops::language_input_at(&self.tabs[idx],head)else{return;};
        if self.language.request_query(QueryKind::QuickFix,Some((path,doc,byte))).is_none(){self.status.clone_from(&self.language.status);return;}
        let shared=self.language.shared.as_ref().unwrap();let server=self.language.session.as_ref().unwrap();
        let Some(generation)=server.diagnostic_generation(&shared.uri)else{return;};
        self.language.fix=Some(Fix{widget,instance:doc.instance_id(),epoch:doc.change_epoch(),byte,path:path.into(),
            version:shared.version,generation,phase:Phase::Waiting,actions:None,selected:0,focus:true,scroll:false,rect:None,key:None});
        c.memory_mut(|m|m.request_focus(widget));self.focus_editor=false;c.request_repaint();
    }
    fn end_fix(&mut self,c:&egui::Context,widget:egui::Id,restore:bool){
        self.language.fix=None;self.language.abandon_hover_query();
        let restore=restore && c.input(|i|i.focused)&&self.focused_editor_widget()==Some(widget)&&
            c.memory(|m|[menu(),widget].iter().any(|&id|m.has_focus(id)||(m.focused().is_none()&&m.had_focus_last_frame(id))));
        c.memory_mut(|m|{m.surrender_focus(menu());if restore{m.request_focus(widget);}});
        if restore{self.focus_editor=true;}
        c.request_repaint();
    }
    fn fix_target(&self,c:&egui::Context,r:&Fix)->Option<(usize,usize)>{
        if hover_widget::modal(self)||!c.input(|i|i.focused)||self.focused_editor_widget()!=Some(r.widget){return None;}
        let idx=self.checked_focused_copy().ok().flatten()?;let t=&self.tabs[idx];let head=self.active_input_selection(c,false).1;
        let (path,doc,byte)=editor_ops::language_input_at(t,head)?;let shared=self.language.shared.as_ref()?;let server=self.language.session.as_ref()?;
        if path!=r.path||doc.instance_id()!=r.instance||doc.change_epoch()!=r.epoch||byte!=r.byte||shared.version!=r.version
            ||!shared.matches(Some((path,doc)))||server.diagnostic_generation(&shared.uri)!=Some(r.generation){return None;}
        if r.actions.as_ref().is_some_and(|a|!server.quick_fix_current(a,doc)){return None;}
        Some((idx,head))
    }
    pub(super) fn route_fix_input(&mut self,c:&egui::Context){
        let Some(f)=self.language.fix.as_ref()else{return;};let widget=f.widget;
        if self.fix_target(c,f).is_none()||c.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|p|f.rect.is_none_or(|r|!r.contains(p)))){
            self.end_fix(c,widget,false);return;
        }
        let own=c.memory(|m|[widget,menu()].iter().any(|&id|m.has_focus(id)||(m.focused().is_none()&&m.had_focus_last_frame(id))));
        if own&&c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){self.end_fix(c,widget,true);return;}
        if !c.memory(|m|m.has_focus(menu())){return;}
        let f=self.language.fix.as_mut().unwrap();
        let count=f.actions.as_deref().map(|a|a.items().len()).unwrap_or_default();
        c.input_mut(|i|i.events.retain(|e|{
            let egui::Event::Key{key,pressed,repeat,modifiers,..}=e else{return true;};
            if *key==egui::Key::Enter{
                if *pressed&&!*repeat{
                    match f.phase{
                        Phase::Pick if modifiers.is_none()=>f.key=Some(Intent::Preview),
                        Phase::Review if modifiers.matches_exact(egui::Modifiers::COMMAND)=>f.key=Some(Intent::Apply),
                        _=>{}
                    }
                }
                return false;
            }
            if f.phase==Phase::Pick && modifiers.is_none()&&matches!(key,egui::Key::ArrowUp|egui::Key::ArrowDown|egui::Key::Home|egui::Key::End)&&count>0{
                if *pressed{f.selected=match key{
                    egui::Key::ArrowDown=>(f.selected+1)%count,egui::Key::ArrowUp=>(f.selected+count-1)%count,egui::Key::Home=>0,_=>count-1,
                };f.scroll=true;}
                return false;
            }
            true
        }));
    }
    pub(super) fn show_quick_fix(&mut self,c:&egui::Context){
        let Some(mut f)=self.language.fix.take()else{return;};
        let Some((idx,head))=self.fix_target(c,&f)else{self.end_fix(c,f.widget,false);return;};
        let doc=&self.tabs[idx].model.doc;let Some(anchor)=surface_caret::current(c,f.widget,doc,head)else{self.end_fix(c,f.widget,false);return;};
        let server=self.language.session.as_ref().unwrap();
        if let Some((origin,reply))=self.language.query_reply.take(){
            if !query_origin_current(self.language.shared.as_ref(),server,&origin,Some((&f.path,doc,f.byte))){self.end_fix(c,f.widget,false);return;}
            let QueryReply::QuickFix(actions)=reply else{self.end_fix(c,f.widget,false);return;};
            if !server.quick_fix_current(&actions,doc)||actions.items().is_empty(){self.status="No current quick fixes at this diagnostic.".into();self.end_fix(c,f.widget,true);return;}
            f.selected=actions.items().iter().position(|i|i.preferred()&&i.changes().is_ok())
                .or_else(||actions.items().iter().position(|i|i.changes().is_ok())).unwrap_or_default();
            f.actions=Some(actions);f.phase=Phase::Pick;f.scroll=true;f.focus=true;
        }
        if f.phase==Phase::Waiting && self.language.pending_query.is_none(){self.status.clone_from(&self.language.status);self.end_fix(c,f.widget,true);return;}
        let owns=c.memory(|m|[f.widget,menu()].iter().any(|&id|m.has_focus(id)||(m.focused().is_none()&&m.had_focus_last_frame(id))));
        let pointer=f.rect.is_some_and(|r|c.input(|i|i.pointer.interact_pos().is_some_and(|p|r.contains(p))&&(i.pointer.any_down()||i.pointer.any_released())));
        if !owns&&!pointer{self.end_fix(c,f.widget,false);return;}
        let rows=f.actions.as_ref().map_or(1,|a|a.items().len().clamp(1,8));
        let size=match f.phase{Phase::Waiting=>Vec2::new(206.,30.),Phase::Pick=>Vec2::new(390.,52.+24.*rows as f32),Phase::Review=>Vec2::new(495.,230.)};
        let bounds=anchor.bounds.intersect(c.screen_rect());let above=(anchor.caret.top()-bounds.top()).max(0.);
        let below=(bounds.bottom()-anchor.caret.bottom()).max(0.);let down=below>=size.y||below>=above;
        let size=Vec2::new(size.x.min(bounds.width()),size.y.min(if down{below}else{above}));
        if size.x<100.||size.y<25.{self.end_fix(c,f.widget,true);return;}
        let x=anchor.caret.left().clamp(bounds.left(),(bounds.right()-size.x).max(bounds.left()));
        let rect=Rect::from_min_size(Pos2::new(x,if down{anchor.caret.bottom()}else{anchor.caret.top()-size.y}),size);f.rect=Some(rect);
        let p=self.theme.palette();let theme=self.theme.snapshot().resolved();let token=|k:&str|theme.color(k).map(crate::theme_ui::color);
        let bg=token("menu.background").or_else(||token("editorActionList.background")).unwrap_or(p.widget);
        let fg=token("menu.foreground").or_else(||token("editorActionList.foreground")).unwrap_or(p.fg);
        let selected=token("menu.selectionBackground").or_else(||token("editorActionList.focusBackground")).unwrap_or(p.list_selection);let selected_fg=token("menu.selectionForeground").or_else(||token("editorActionList.focusForeground")).unwrap_or(fg);
        let mut intent=f.key.take();
        egui::Area::new(egui::Id::new("native-code-action-widget")).order(egui::Order::Foreground).fixed_pos(rect.min)
            .movable(false).constrain(false).fade_in(false).default_size(rect.size()).show(c,|ui|{
            ui.set_min_size(rect.size());ui.set_max_size(rect.size());if ui.is_sizing_pass(){return;}
            if let Some(shadow)=token("widget.shadow"){ui.painter().add(egui::epaint::Shadow{offset:Vec2::new(0.,2.),blur:8.,spread:0.,color:shadow}.as_shape(rect,5.));}
            ui.painter().rect(rect,8.,bg,egui::Stroke::new(1.,token("editorHoverWidget.border").or_else(||token("editorWidget.border")).unwrap_or(p.edge)));
            let inner=rect.shrink(4.);let mut body=ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            body.set_clip_rect(inner);body.spacing_mut().item_spacing=Vec2::new(2.,1.);
            if f.phase==Phase::Waiting{body.weak("Getting quick fixes…");return;}
            let _=body.interact(inner,menu(),egui::Sense::focusable_noninteractive());
            if f.focus{f.focus=false;body.memory_mut(|m|m.request_focus(menu()));}
            let actions=f.actions.as_ref().unwrap();
            if f.phase==Phase::Pick{
                body.label(egui::RichText::new("Quick Fix").strong().size(11.).color(fg));
                egui::ScrollArea::vertical().id_salt("fix-options").max_height((inner.height()-39.).max(18.)).show(&mut body,|ui|{
                    for (index,item) in actions.items().iter().enumerate(){
                        let (r,response)=ui.allocate_exact_size(Vec2::new(inner.width(),23.),egui::Sense::click());
                        let active=index==f.selected;let color=if item.changes().is_err(){p.disabled}else if active{selected_fg}else{fg};
                        if active||response.hovered(){ui.painter().rect_filled(r.shrink(1.),3.,if active{selected}else{p.quick.hover});}
                        workbench_icons::paint(ui,r.left_center()+Vec2::new(13.,0.),"light-bulb",16.,color);
                        ui.painter().with_clip_rect(r.shrink(2.)).text(r.left_center()+Vec2::new(28.,0.),Align2::LEFT_CENTER,item.title(),FontId::proportional(13.),color);
                        if active&&f.scroll{response.scroll_to_me(None);}
                        if response.clicked(){f.selected=index;f.focus=true;if item.changes().is_ok(){intent=Some(Intent::Preview);}}
                    }
                });f.scroll=false;
                let desc=actions.items()[f.selected].changes().err().unwrap_or("Enter to review changes");
                body.label(egui::RichText::new(desc).size(11.).color(p.dim));
            }else{
                let item=&actions.items()[f.selected];let Ok(edits)=item.changes()else{return;};
                body.label(egui::RichText::new(format!("Review: {}",item.title())).strong().color(fg));
                egui::ScrollArea::vertical().id_salt("fix-preview").max_height((inner.height()-53.).max(16.)).auto_shrink([false,true]).show(&mut body,|ui|{
                    for change in edits{
                        let r=change.range;
                        ui.label(egui::RichText::new(format!("Ln {}, Col {} to Ln {}, Col {}",r.start.line+1,r.start.character+1,r.end.line+1,r.end.character+1)).size(11.).color(p.dim));
                        ui.add(egui::Label::new(egui::RichText::new(format!("Before: {}",shown(change.before()))).monospace().color(p.deleted)).wrap());
                        ui.add(egui::Label::new(egui::RichText::new(format!("After: {}",shown(change.after()))).monospace().color(p.added)).wrap());
                    }
                });
                body.horizontal(|ui|{
                    if ui.button(format!("Apply {} {}",edits.len(),if edits.len()==1{"edit"}else{"edits"})).clicked(){intent=Some(Intent::Apply);}
                    if ui.button("Back").clicked(){intent=Some(Intent::Back);}
                    if ui.button("Cancel").clicked(){intent=Some(Intent::Cancel);}
                });
            }
        });
        match intent{
            None=>{if f.focus&&f.phase!=Phase::Waiting{c.memory_mut(|m|m.request_focus(menu()));}self.language.fix=Some(f);}
            Some(Intent::Back)=>{f.phase=Phase::Pick;f.focus=true;c.memory_mut(|m|m.request_focus(menu()));self.language.fix=Some(f);}
            Some(Intent::Cancel)=>self.end_fix(c,f.widget,true),
            Some(Intent::Preview)=>{
                if f.actions.as_ref().is_some_and(|a|a.items()[f.selected].changes().is_ok()){
                    f.phase=Phase::Review;
                }
                f.focus=true;c.memory_mut(|m|m.request_focus(menu()));self.language.fix=Some(f);c.request_repaint();
            }
            Some(Intent::Apply)=>{
                let Some(actions)=f.actions.as_ref().filter(|_|f.phase==Phase::Review)else{self.end_fix(c,f.widget,false);return;};
                let Ok(op)=server.checked_quick_fix(actions,f.selected,doc)else{self.end_fix(c,f.widget,false);return;};
                let action=PanelAction{path:f.path,instance:f.instance,epoch:f.epoch,caret:f.byte,kind:PanelActionKind::ReviewedEdit{
                    caret_after:op.range.start+actions.items()[f.selected].changes().unwrap()[0].after().len(),range:op.range,text:op.replacement}};
                self.end_fix(c,f.widget,true);self.apply_language(c,action);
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
    #[ignore="opt-in native stdio fixture and actual workbench key/paint path"]
    fn actual_quick_fix_key_shows_disabled_reasons_reviews_every_edit_and_only_then_applies(){
        const OLD:&str="teh\r\nok\n";
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fresh synthetic server required"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let dir=tempfile::tempdir().unwrap();let file=dir.path().join("test.rs");std::fs::write(&file,OLD).unwrap();
        let ctx=egui::Context::default();crate::chrome::font_setup(&ctx);let mut app=App::new(&ctx,Some(file.clone()));
        app.focus_editor=true;app.select=Some((0,0));app.language.session=Some(LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap());
        let mut keys=crate::commands::Keys::default();
        let mut frame=|app:&mut App,events:Vec<egui::Event>|{
            let output=ctx.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,600.))),..Default::default()},|c|{
                let i=app.current.unwrap();let widget=app.focused_editor_widget().unwrap();let head=app.active_input_selection(c,false).1;
                app.language.poll(c,editor_ops::language_input_at(&app.tabs[i],head));app.route_language_overlay_typing(c);
                for a in keys.read(c,c.memory(|m|m.has_focus(widget)),true,false){app.act(a);}
                egui::CentralPanel::default().show(c,|ui|{
                    let mut input=crate::group_surface::FrameInput::new(Some(widget));app.editor_surface(ui,c,i,app.theme.palette(),&mut input);
                });
                app.show_language_overlay(c);
            });
            output.shapes.into_iter().filter_map(|s|if let egui::Shape::Text(t)=s.shape{Some(t.galley.job.text.clone())}else{None}).collect::<Vec<_>>()
        };
        let until=Instant::now()+Duration::from_secs(20);
        while app.language.session.as_ref().unwrap().state()!=SessionState::Ready{frame(&mut app,vec![]);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));}
        let chord=egui::Modifiers::COMMAND;let none=egui::Modifiers::NONE;
        frame(&mut app,key(egui::Key::Period,chord));assert!(app.language.fix.is_none()&&app.language.shared.is_none());
        let t=&app.tabs[0];app.language.share(t.path.as_deref().unwrap(),&t.model.doc,Some("rust"));
        let uri=app.language.shared.as_ref().unwrap().uri.clone();
        while app.language.session.as_ref().and_then(|s|s.diagnostic_generation(&uri)).unwrap_or_default()==0{
            frame(&mut app,vec![]);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));
        }
        frame(&mut app,key(egui::Key::Period,chord));
        loop{
            let labels=frame(&mut app,vec![]);
            if labels.iter().any(|s|s=="Correct spelling and punctuation")&&ctx.memory(|m|m.has_focus(menu())){break;}
            assert!(Instant::now()<until,"no action list: {} / {}",app.status,app.language.status);std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(app.language.fix.as_ref().unwrap().selected,3);
        let xs=frame(&mut app,key(egui::Key::Home,none));assert!(xs.iter().any(|s|s.contains("not executed")));
        frame(&mut app,key(egui::Key::Enter,none));assert!(app.language.fix.as_ref().unwrap().phase==Phase::Pick);
        let xs=frame(&mut app,key(egui::Key::ArrowDown,none));assert!(xs.iter().any(|s|s=="Not available here"));
        let xs=frame(&mut app,key(egui::Key::ArrowDown,none));assert!(xs.iter().any(|s|s.contains("another document")));
        frame(&mut app,key(egui::Key::End,none));frame(&mut app,key(egui::Key::Enter,none));let xs=frame(&mut app,vec![]);
        for text in ["Review: Correct spelling and punctuation","Ln 1, Col 1 to Ln 1, Col 4","Before: “teh”","After: “the”","Ln 2, Col 3 to Ln 2, Col 3","Before: (empty)","After: “;”","Apply 2 edits"]{
            assert!(xs.iter().any(|s|s==text),"missing {text}");
        }
        frame(&mut app,key(egui::Key::Enter,none));assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
        frame(&mut app,key(egui::Key::Enter,chord));assert!(app.language.fix.is_none());
        assert_eq!(app.tabs[0].model.doc.to_string(),"the\r\nok;\n");assert_eq!(std::fs::read_to_string(file).unwrap(),OLD);
        app.act(crate::Action::Undo);assert_eq!(app.tabs[0].model.doc.to_string(),OLD);
        frame(&mut app,vec![]);frame(&mut app,key(egui::Key::Period,chord));
        assert!(app.language.fix.is_none()&&app.language.pending_query.is_none());app.language.stop();
    }
}
