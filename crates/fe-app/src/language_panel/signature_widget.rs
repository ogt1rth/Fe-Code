//! Keyboard-invoked, local-only parameter-hint rendering. Follows pinned
//! Code-OSS parameterHintsWidget.ts and parameterHints.css. No trigger-char
//! observer, server launch, automatic reshare, injected HTML, commands or edits.
use super::*;
use crate::{editor_ops,virtual_editor::surface_caret,workbench_icons,App};
use egui::{Align2,FontId,Pos2,Rect,Vec2};

const BOLD:&str="fe-signature-active-parameter";
pub(crate) fn install_parameter_fonts(defs:&mut egui::FontDefinitions){
    let mut names=defs.families.get(&egui::FontFamily::Monospace).cloned().unwrap_or_default();
    // chrome's system-editor is the macOS Menlo.ttc: regular face 0, bold
    // face 1. No system font is fetched, redistributed or assumed elsewhere.
    #[cfg(target_os="macos")]
    if let Some(mut font)=defs.font_data.get("system-editor").cloned(){
        font.index=1;defs.font_data.insert(BOLD.into(),font);names.insert(0,BOLD.into());
    }
    defs.families.insert(egui::FontFamily::Name(BOLD.into()),names);
}
pub(super) struct Hints{
    widget:egui::Id,instance:u64,epoch:u64,byte:usize,version:i32,
    selected:Option<usize>,visible:bool,buttons:Option<[Rect;2]>,pressed:Option<usize>,
}
impl Hints{
    fn matches(&self,widget:egui::Id,doc:&Document,byte:usize,version:i32)->bool{
        self.widget==widget && self.instance==doc.instance_id() && self.epoch==doc.change_epoch()
            && self.byte==byte && self.version==version
    }
}
impl App{
    pub(crate) fn trigger_signature_help(&mut self){
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget()) else{return;};
        let head=self.active_input_selection(&self.ui_ctx,false).1;
        let Some((path,doc,byte))=editor_ops::language_input_at(&self.tabs[idx],head)else{return;};
        let Some(req)=self.language.request_query(QueryKind::SignatureHelp,Some((path,doc,byte)))else{
            self.status.clone_from(&self.language.status);return;
        };
        // request_query verifies approved server + provider + shared revision.
        let Some(shared)=self.language.shared.as_ref()else{return;};
        debug_assert_eq!(self.language.pending_query,Some(req));
        self.language.signature=Some(Hints{widget,instance:doc.instance_id(),epoch:doc.change_epoch(),byte,version:shared.version,selected:None,visible:false,buttons:None,pressed:None});
        self.focus_editor=false;self.ui_ctx.memory_mut(|m|m.request_focus(widget));self.ui_ctx.request_repaint();
    }
    fn signature_target(&self,c:&egui::Context)->Option<(usize,egui::Id,usize,usize)>{
        let h=self.language.signature.as_ref()?;
        let idx=self.checked_focused_copy().ok().flatten()?;let widget=self.focused_editor_widget()?;
        let pointer_control=h.visible && c.input(|i|i.pointer.interact_pos().is_some_and(|pt|h.buttons.is_some_and(|rs|rs.iter().any(|r|r.contains(pt))))
            && (i.pointer.primary_down()||i.pointer.primary_released()));
        if hover_widget::modal(self)||!c.input(|i|i.focused)||(!c.memory(|m|m.has_focus(widget))&&!pointer_control){return None;}
        let head=self.active_input_selection(c,false).1;
        let (path,doc,byte)=editor_ops::language_input_at(&self.tabs[idx],head)?;
        let shared=self.language.shared.as_ref()?;
        if !shared.matches(Some((path,doc)))||!h.matches(widget,doc,byte,shared.version){return None;}
        Some((idx,widget,head,byte))
    }
    // Runs ahead of the editor so selecting an overload never moves its caret.
    pub(super) fn route_signature_input(&mut self,c:&egui::Context){
        let Some(widget)=self.language.signature.as_ref().map(|h|h.widget) else{return;};
        // egui may surrender the editor focus before delivering Escape.
        // Restore only the same active view, never a different modal/control.
        let owns_escape=!hover_widget::modal(self) && c.input(|i|i.focused)
            && self.focused_editor_widget()==Some(widget)
            && c.memory(|m|m.has_focus(widget)||(m.focused().is_none()&&m.had_focus_last_frame(widget)));
        if owns_escape && c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){
            self.language.dismiss_signature();c.memory_mut(|m|m.request_focus(widget));self.focus_editor=true;return;
        }
        if self.signature_target(c).is_none(){self.language.dismiss_signature();return;}
        let h=self.language.signature.as_mut().unwrap();
        let Some((_,QueryReply::SignatureHelp(Some(list))))=self.language.query_reply.as_ref()else{return;};
        let len=list.signatures.len();if !h.visible||len<2{return;}
        let (down,up,point)=c.input(|i|(i.pointer.primary_pressed(),i.pointer.primary_released(),i.pointer.interact_pos()));
        let hit=point.and_then(|pt|h.buttons.and_then(|r|r.iter().position(|b|b.contains(pt))));
        if down{
            h.pressed=hit;
            if hit.is_some(){c.memory_mut(|m|m.request_focus(widget));}
        }
        if up{
            if let Some(button)=h.pressed.take().filter(|b|Some(*b)==hit){
                let from=h.selected.unwrap_or(list.active_signature);
                h.selected=Some((from+if button==0{len-1}else{1})%len);c.memory_mut(|m|m.request_focus(widget));
            }
        }
        c.input_mut(|i|i.events.retain(|e|{
            let egui::Event::Key{key,pressed:true,modifiers,..}=e else{return true;};
            let prev=(*key==egui::Key::ArrowUp && (modifiers.is_none()||*modifiers==egui::Modifiers::ALT))
                || (cfg!(target_os="macos")&&*key==egui::Key::P&&*modifiers==egui::Modifiers::CTRL);
            let next=(*key==egui::Key::ArrowDown && (modifiers.is_none()||*modifiers==egui::Modifiers::ALT))
                || (cfg!(target_os="macos")&&*key==egui::Key::N&&*modifiers==egui::Modifiers::CTRL);
            if !prev&&!next{return true;}
            let i=h.selected.unwrap_or(list.active_signature);h.selected=Some((i+if prev{len-1}else{1})%len);false
        }));
    }
    pub(super) fn show_signature_overlay(&mut self,c:&egui::Context){
        let Some((idx,widget,head,byte))=self.signature_target(c) else{self.language.dismiss_signature();return;};
        let tab=&self.tabs[idx];let doc=&tab.model.doc;
        let Some(anchor)=surface_caret::current(c,widget,doc,head)else{self.language.dismiss_signature();return;};
        let Some(path)=tab.path.as_deref()else{self.language.dismiss_signature();return;};
        if !self.language.draw_signature(c,anchor,(path,doc,byte),self.theme.snapshot(),self.theme.palette()){
            self.language.dismiss_signature();
        }
    }
}
impl LanguagePanel{
    fn dismiss_signature(&mut self){
        if self.signature.take().is_some(){self.abandon_hover_query();}
    }
    fn draw_signature(&mut self,c:&egui::Context,anchor:surface_caret::Anchor,at:(&Path,&Document,usize),theme:&fe_theme::ThemeSnapshot,p:crate::theme_ui::PaintPalette)->bool{
        let Some((o,QueryReply::SignatureHelp(Some(list))))=self.query_reply.as_ref()else{return self.pending_query.is_some();};
        if !self.session.as_ref().is_some_and(|s|query_origin_current(self.shared.as_ref(),s,o,Some(at))){return false;}
        let h=self.signature.as_mut().unwrap();let n=list.signatures.len();
        let index=h.selected.unwrap_or(list.active_signature);let Some(sig)=list.signatures.get(index) else{return false;};
        let active=sig.active_parameter.and_then(|i|sig.parameters.get(i));
        let bounds=anchor.bounds.intersect(c.screen_rect());
        let width_limit=bounds.width().min(440.);let controls=if n>1{26.}else{0.};
        let hc=matches!(theme.kind(),fe_theme::Kind::HighContrastDark|fe_theme::Kind::HighContrastLight);
        let border=if hc{2.}else{1.};let text_w=width_limit-controls-10.-2.*border;
        if text_w<20.{return false;}
        if self.hover_theme.is_none_or(|t|t.theme!=theme.key()){self.hover_theme=Some(hover_widget::Colors::resolve(theme,p));}
        let colors=self.hover_theme.unwrap();
        let mono=FontId::monospace(anchor.font);
        let bold=FontId::new(anchor.font,egui::FontFamily::Name(BOLD.into()));
        let mut signature=egui::text::LayoutJob::default();signature.wrap.max_width=text_w;
        let normal=egui::TextFormat::simple(mono.clone(),colors.fg);
        if let Some(r)=active.and_then(|a|a.span.as_ref()){
            signature.append(&sig.label[..r.start],0.,normal.clone());
            signature.append(&sig.label[r.clone()],0.,egui::TextFormat::simple(bold,colors.highlight));
            signature.append(&sig.label[r.end..],0.,normal);
        }else{signature.append(&sig.label,0.,normal);}
        let signature=c.fonts(|f|f.layout_job(signature));
        let mut docs=egui::text::LayoutJob::default();docs.wrap.max_width=text_w-3.;
        if let Some(arg)=active{
            if let Some(s)=arg.documentation.as_deref().filter(|s|!s.is_empty()){
                docs.append(&arg.label,0.,egui::TextFormat::simple(mono,colors.highlight));
                docs.append(s,6.,egui::TextFormat::simple(FontId::proportional(13.),colors.fg));
            }
        }
        if let Some(text)=sig.documentation.as_deref().filter(|s|!s.is_empty()){
            if !docs.text.is_empty(){docs.append("\n",0.,egui::TextFormat::default());}
            docs.append(text,0.,egui::TextFormat::simple(FontId::proportional(13.),colors.fg));
        }
        let docs=(!docs.text.is_empty()).then(||c.fonts(|f|f.layout_job(docs)));
        let content_width=signature.size().x.max(docs.as_ref().map_or(0.,|g|g.size().x));
        let w=(controls+10.+2.*border+content_width+1.).min(width_limit);
        let full=(signature.size().y+8.+docs.as_ref().map_or(0.,|g|g.size().y+9.)+2.*border).max(if n>1{48.}else{0.});
        let desired=full.min((bounds.height()/4.).max(250.));let above=(anchor.caret.top()-bounds.top()).max(0.);
        let below=(bounds.bottom()-anchor.caret.bottom()).max(0.);let up=above>=desired||above>=below;
        let height=desired.min(if up{above}else{below});
        if height<16.{return false;}
        let x=anchor.caret.left().clamp(bounds.left(),(bounds.right()-w).max(bounds.left()));
        let rect=Rect::from_min_size(Pos2::new(x,if up{anchor.caret.top()-height}else{anchor.caret.bottom()}),Vec2::new(w,height));
        if c.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|pt|!rect.contains(pt))){return false;}
        egui::Area::new(egui::Id::new("fe-native-signature-help")).order(egui::Order::Foreground)
            .fixed_pos(rect.min).movable(false).constrain(false).sense(egui::Sense::hover()).fade_in(false).default_size(rect.size()).show(c,|ui|{
            ui.set_min_size(rect.size());ui.set_max_size(rect.size());if ui.is_sizing_pass(){return;}h.visible=true;
            if !hc{ui.painter().add(egui::epaint::Shadow{offset:Vec2::new(0.,2.),blur:8.,spread:0.,color:colors.shadow}.as_shape(rect,8.));}
            ui.painter().rect(rect,8.,colors.bg,egui::Stroke::new(border,colors.border));
            let inner=rect.shrink(border);let body=Rect::from_min_max(inner.min+Vec2::new(controls,0.),inner.max);
            if n>1{
                let mid=inner.left()+controls/2.;let y=inner.center().y;
                ui.painter().line_segment([body.left_top(),body.left_bottom()],egui::Stroke::new(1.,colors.border));
                let buttons=[y-13.,y+13.].map(|cy|Rect::from_center_size(Pos2::new(mid,cy),Vec2::splat(16.)).intersect(inner));
                h.buttons=Some(buttons);
                for (j,r) in buttons.into_iter().enumerate(){
                    let (name,help)=if j==0{("chevron-up","Previous signature")}else{("chevron-down","Next signature")};
                    workbench_icons::paint(ui,r.center(),name,16.,colors.fg);
                    ui.interact(r,ui.id().with(name),egui::Sense::hover()).on_hover_text(help);
                }
                ui.painter().text(Pos2::new(mid,y),Align2::CENTER_CENTER,format!("{}/{}",index+1,n),FontId::monospace(10.),colors.fg);
            }
            let mut child=ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
            child.set_clip_rect(body);child.spacing_mut().item_spacing=Vec2::ZERO;
            egui::ScrollArea::vertical().id_salt(("parameter-hint",at.2,index)).auto_shrink([false,false]).max_height(body.height()).show(&mut child,|ui|{
                let (r,_)=ui.allocate_exact_size(Vec2::new(body.width(),signature.size().y+8.),egui::Sense::hover());
                ui.painter().galley(r.min+Vec2::new(5.,4.),signature,colors.fg);
                if let Some(doc)=docs{
                    let (r,_)=ui.allocate_exact_size(Vec2::new(body.width(),doc.size().y+9.),egui::Sense::hover());
                    ui.painter().line_segment([r.left_top(),r.right_top()],egui::Stroke::new(1.,colors.border));
                    ui.painter().galley(r.min+Vec2::new(5.,5.),doc,colors.fg);
                }
            });
        });
        true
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
    #[ignore="opt-in synthetic native stdio and real editor/chord rendering"]
    fn actual_parameter_hint_chord_draws_utf16_active_argument_and_cycles_without_requests(){
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fresh synthetic server required"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let dir=tempfile::tempdir().unwrap();let file=dir.path().join("test.rs");std::fs::write(&file,"draw()").unwrap();
        let ctx=egui::Context::default();crate::chrome::font_setup(&ctx);
        let mut app=App::new(&ctx,Some(file.clone()));app.focus_editor=true;
        app.language.session=Some(LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap());
        let mut keys=crate::commands::Keys::default();
        let counter=std::cell::Cell::new(None::<Pos2>);
        let mut paint=|app:&mut App,events:Vec<egui::Event>|{
            let output=ctx.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,600.))),..Default::default()},|c|{
                let i=app.current.unwrap();let widget=app.focused_editor_widget().unwrap();
                let head=app.active_input_selection(c,false).1;
                app.language.poll(c,editor_ops::language_input_at(&app.tabs[i],head));
                app.route_language_overlay_typing(c);
                for a in keys.read(c,c.memory(|m|m.has_focus(widget)),true,false){app.act(a);}
                egui::CentralPanel::default().show(c,|ui|{let mut input=crate::group_surface::FrameInput::new(Some(widget));
                    app.editor_surface(ui,c,i,app.theme.palette(),&mut input);});
                app.show_language_overlay(c);
            });
            let mut labels=Vec::new();let mut strong=Vec::new();
            for sh in output.shapes{
                if let egui::Shape::Text(t)=sh.shape{
                    let job=&t.galley.job;labels.push(job.text.clone());
                    if matches!(job.text.as_str(),"1/2"|"2/2"){counter.set(Some(t.pos+t.galley.size()/2.));}
                    for s in &job.sections{
                        if s.format.font_id.family==egui::FontFamily::Name(BOLD.into()){
                            strong.push(job.text[s.byte_range.clone()].to_owned());
                        }
                    }
                }
            } (labels,strong)
        };
        let until=Instant::now()+Duration::from_secs(10);
        while app.language.session.as_ref().is_none_or(|s|s.state()!=SessionState::Ready){
            paint(&mut app,vec![]);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));
        }
        let chord=egui::Modifiers{shift:true,..egui::Modifiers::COMMAND};
        paint(&mut app,key(egui::Key::Space,chord));
        assert!(app.language.shared.is_none() && app.language.signature.is_none() && app.language.pending_query.is_none());
        let tab=&app.tabs[0];app.language.share(tab.path.as_deref().unwrap(),&tab.model.doc,Some("rust"));
        assert!(app.language.shared.as_ref().unwrap().matches(Some((tab.path.as_deref().unwrap(),&tab.model.doc))));
        paint(&mut app,key(egui::Key::Space,chord));
        let until=Instant::now()+Duration::from_secs(10);
        loop{
            let (labels,bold)=paint(&mut app,vec![]);
            if labels.iter().any(|s|s=="draw(😀, size)"){
                assert!(labels.iter().any(|s|s.contains("literal size <value>")));assert!(bold.iter().any(|s|s=="size"));break;
            }
            assert!(Instant::now()<until,"no signature: {} / {}",app.language.status,app.status);
            std::thread::sleep(Duration::from_millis(2));
        }
        let head=app.active_input_selection(&ctx,false).1;
        let (labels,bold)=paint(&mut app,key(egui::Key::ArrowDown,egui::Modifiers::NONE));
        assert!(labels.iter().any(|s|s=="draw(radius)"));assert!(bold.iter().any(|s|s=="radius"));
        assert_eq!(app.active_input_selection(&ctx,false).1,head);assert!(app.language.pending_query.is_none());
        let point=counter.get().unwrap()-Vec2::new(0.,13.);
        let click=|pressed|egui::Event::PointerButton{pos:point,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        assert!(app.language.signature.as_ref().and_then(|h|h.buttons).unwrap()[0].contains(point), "counter and screen-space click regions must agree");
        paint(&mut app,vec![egui::Event::PointerMoved(point),click(true)]);
        assert_eq!(app.language.signature.as_ref().and_then(|h|h.pressed),Some(0),"press must capture the rendered previous-overload button");
        paint(&mut app,vec![click(false)]);
        let (labels,_)=paint(&mut app,vec![]);
        assert!(labels.iter().any(|s|s=="draw(😀, size)"), "native previous-overload click must keep editor focus");
        let (labels,_)=paint(&mut app,key(egui::Key::Escape,egui::Modifiers::NONE));
        assert!(app.language.signature.is_none()&&!labels.iter().any(|s|s=="draw(radius)"));
        assert!(ctx.memory(|m|m.has_focus(app.focused_editor_widget().unwrap())), "Escape must keep the invoking editor focused");
        paint(&mut app,key(egui::Key::Space,chord));assert!(app.language.signature.is_some());
        paint(&mut app,vec![egui::Event::Text("x".into())]);
        assert!(app.language.signature.is_none());
        let tab=&app.tabs[0];assert!(!app.language.shared.as_ref().unwrap().matches(Some((tab.path.as_deref().unwrap(),&tab.model.doc))));
        assert_ne!(tab.model.doc.to_string(),"draw()");assert_eq!(std::fs::read_to_string(file).unwrap(),"draw()");
        app.language.stop();
    }
}
