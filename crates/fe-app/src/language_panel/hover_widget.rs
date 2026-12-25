//! Explicit, read-only native editor hover. Layout follows pinned Code-OSS
//! contentHoverWidget.ts, hover.css and base/browser/ui/hover/hoverWidget.css.
//! The only server request is an explicit action against an approved revision.
use super::*;
use crate::{editor_ops, theme_ui, virtual_editor::surface_caret, workbench_icons, App};
use egui::{Color32 as C, FontId, Pos2, Rect, Vec2};
use fe_lsp::{Diagnostic,DiagnosticCode};
use std::sync::Arc;

fn id()->egui::Id {egui::Id::new("fe-native-language-hover-focus")}
pub(super) struct Hover {
    widget:egui::Id, instance:u64, epoch:u64, byte:usize, version:i32,
    shown:bool, wants_focus:bool, offset:f32,
}
impl Hover {
    fn matches(&self,widget:egui::Id,doc:&Document,byte:usize,version:i32)->bool{
        self.widget==widget && self.instance==doc.instance_id() && self.epoch==doc.change_epoch()
            && self.byte==byte && self.version==version
    }
}
#[derive(Clone,Copy)]
pub(super) struct Colors{
    pub(super) theme:fe_theme::ThemeKey,pub(super) bg:C,pub(super) fg:C,pub(super) border:C,focus:C,muted:C,pub(super) shadow:C,pub(super) highlight:C,severities:[C;3],
}
impl Colors {
    pub(super) fn resolve(theme:&fe_theme::ThemeSnapshot,p:theme_ui::PaintPalette)->Self{
        let loaded=theme.resolved();
        let color=|keys:&[&str],fallback:C| keys.iter().find_map(|k|loaded.color(k))
            .map(theme_ui::color).unwrap_or(fallback);
        Self{theme:theme.key(),bg:color(&["editorHoverWidget.background","editorWidget.background"],p.widget),
            fg:color(&["editorHoverWidget.foreground","editorWidget.foreground","editor.foreground"],p.editor_fg),
            border:color(&["editorHoverWidget.border","editorWidget.border","contrastBorder"],p.edge),
            highlight:color(&["editorHoverWidget.highlightForeground","list.highlightForeground"],p.fg),
            focus:color(&["focusBorder"],p.edge), muted:color(&["descriptionForeground"],p.dim),
            shadow:color(&["widget.shadow"],C::from_black_alpha(80)),
            severities:[color(&["problemsErrorIcon.foreground","editorError.foreground"],p.error),
                color(&["problemsWarningIcon.foreground","editorWarning.foreground"],p.warning),
                color(&["problemsInfoIcon.foreground","editorInfo.foreground"],p.fg)],
        }
    }
}
fn marker_at(d:&Diagnostic,pos:Position,doc:&Document)->bool{
    let r=d.range;
    ((r.start==r.end && r.start==pos) || (r.start<=pos && pos<r.end)) && r.to_bytes(doc).is_ok()
}
// Clamp only the compact hover projection; the Problems view retains its
// complete validated record. Avoid shaping a server's entire 256 KiB marker
// and allocating it again on every repaint.
fn compact(s:&str,limit:usize)->std::borrow::Cow<'_,str>{
    if s.len()<=limit{return s.into();}
    let mut end=limit;while !s.is_char_boundary(end){end-=1;}
    format!("{}…",&s[..end]).into()
}
pub(super) fn modal(app:&App)->bool{
    app.prefs.settings_open()||app.language.tools_open()||app.palette.is_some()||app.theme.is_open()||app.snippets.is_open()
        ||app.pending.is_some()||app.fs_prompt.is_some()||app.find.is_open()
}
impl App {
    pub(crate) fn show_or_focus_language_hover(&mut self) {
        if self.language.tools_open(){return;}
        let c=&self.ui_ctx;
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget()) else{return;};
        let head=self.active_input_selection(c,false).1;
        let Some((path,doc,byte))=editor_ops::language_input_at(&self.tabs[idx],head) else{return;};
        let (Some(s),Some(server))=(self.language.shared.as_ref().filter(|s|s.matches(Some((path,doc)))),self.language.session.as_ref()) else{
            self.status="Show Hover requires an explicitly shared, current document and approved server.".into();return;
        };
        let version=s.version;
        if let Some(h)=self.language.inline_hover.as_mut().filter(|h|h.matches(widget,doc,byte,version)){
            // Second invocation focuses an already visible hover without
            // transmitting a second request, even while the first is in flight.
            if h.shown {h.wants_focus=true;c.memory_mut(|m|m.request_focus(id()));}
            return;
        }
        let position=Position::from_byte(doc,byte).ok();
        let marker=position.is_some_and(|pos|server.diagnostics(&s.uri).is_some_and(|ds|ds.iter().any(|d|marker_at(d,pos,doc))));
        let can_hover=server.capabilities().is_some_and(|caps|caps.hover);
        if !can_hover && !marker {self.status="No hover provider or current diagnostic at this position.".into();return;}
        if can_hover {
            if self.language.request_query(QueryKind::Hover,Some((path,doc,byte))).is_none(){
                self.status.clone_from(&self.language.status);return;
            }
        }else{
            self.language.abandon_hover_query();
            self.language.cancel_view_query();
        }
        self.language.inline_hover=Some(Hover{widget,instance:doc.instance_id(),epoch:doc.change_epoch(),byte,version,
            shown:false,wants_focus:false,offset:0.});
        self.focus_editor=false;
        c.memory_mut(|m|m.request_focus(widget));
        c.request_repaint();
    }
    pub(super) fn route_hover_input(&mut self,c:&egui::Context){
        if self.language.inline_hover.is_some() && modal(self){self.language.dismiss_hover(c);}
        // While keyboard focus belongs to the editor, edits/navigation are
        // never swallowed. The paint guard rejects the resulting changed anchor.
    }
    pub(super) fn show_hover_overlay(&mut self,c:&egui::Context){
        if modal(self)||!c.input(|i|i.focused){self.language.dismiss_hover(c);return;}
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget()) else{self.language.dismiss_hover(c);return;};
        let head=self.active_input_selection(c,false).1;
        let tab=&self.tabs[idx];
        let Some(at)=editor_ops::language_input_at(tab,head) else{self.language.dismiss_hover(c);return;};
        let Some(anchor)=surface_caret::current(c,widget,&tab.model.doc,head) else{self.language.dismiss_hover(c);return;};
        if !self.language.draw_hover(c,anchor,at,self.theme.snapshot(),self.theme.palette()){
            self.language.dismiss_hover(c);
        }
    }
}
impl LanguagePanel{
    pub(super) fn abandon_hover_query(&mut self){
        if let (Some(q),Some(s))=(self.pending_query.take(),self.session.as_mut()){let _=s.cancel_request(q);}
        self.query_reply=None;
    }
    fn dismiss_hover(&mut self,c:&egui::Context){
        if self.inline_hover.take().is_none(){return;}
        c.memory_mut(|m|m.surrender_focus(id()));
        self.abandon_hover_query();
    }
    pub(super) fn dismiss_hover_on_escape(&mut self,c:&egui::Context)->bool{
        let Some(h)=self.inline_hover.as_ref()else{return false;};
        if !c.input(|i|i.focused){return false;}
        let owner=c.memory(|m|matches!(m.focused(),Some(f) if f==id()||f==h.widget)
            || (m.focused().is_none() && (m.had_focus_last_frame(id())||m.had_focus_last_frame(h.widget))));
        if !owner || !c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){return false;}
        self.dismiss_hover(c);true
    }
    fn draw_hover(&mut self,c:&egui::Context,anchor:surface_caret::Anchor,at:(&Path,&Document,usize),theme:&fe_theme::ThemeSnapshot,p:theme_ui::PaintPalette)->bool{
        let (path,doc,byte)=at;
        let (Some(shared),Some(server),Some(h))=(self.shared.as_ref(),self.session.as_ref(),self.inline_hover.as_mut())else{return false;};
        if !h.matches(anchor.widget,doc,byte,shared.version)||!shared.matches(Some((path,doc))){return false;}
        let focused=c.memory(|m|m.has_focus(id()));
        if !focused && !c.memory(|m|m.has_focus(anchor.widget)){return false;}
        let Ok(position)=Position::from_byte(doc,byte) else{return false;};
        let hover=self.query_reply.as_ref().and_then(|(origin,res)|{
            if !query_origin_current(Some(shared),server,origin,Some(at)){return None;}
            if let QueryReply::Hover(Some(data))=res{Some(data.contents.as_str()).filter(|t|!t.is_empty())}else{None}
        });
        let markers=server.diagnostics(&shared.uri).unwrap_or(&[]);
        if self.hover_theme.is_none_or(|t|t.theme!=theme.key()){self.hover_theme=Some(Colors::resolve(theme,p));}
        let colors=self.hover_theme.unwrap();
        let bounds=anchor.bounds.intersect(c.screen_rect());
        let max_width=(bounds.width()*0.66).max(750.).min(bounds.width());
        if max_width<48.{return false;}
        struct Row{icon:Option<(char,C)>, text:Arc<egui::Galley>}
        let text_font=FontId::proportional(13.);
        let mut rows=Vec::new();
        let mut count=0;
        for d in markers.iter().filter(|d|marker_at(d,position,doc)).take(5){
            count+=1;
            if count>4{continue;}
            let (symbol,index)=match d.severity{Some(1)=>("error",0),Some(2)=>("warning",1),_=>("info",2)};
            let mut job=egui::text::LayoutJob::default();
            job.wrap.max_width=(max_width-44.).max(10.);
            job.append(&compact(&d.message,4096),0.,egui::TextFormat::simple(text_font.clone(),colors.fg));
            let code=d.code.as_ref().map(|s|match s{DiagnosticCode::String(s)=>compact(s,256).into_owned(),DiagnosticCode::Integer(i)=>i.to_string()});
            let source=compact(d.source.as_deref().unwrap_or(""),256);
            if !source.is_empty()||code.is_some(){
                let mut detail=format!("  {source}");if let Some(code)=code{detail.push_str(&format!("({code})"));}
                job.append(&detail,0.,egui::TextFormat::simple(text_font.clone(),colors.muted));
            }
            rows.push(Row{icon:Some((workbench_icons::glyph(symbol).unwrap_or('!'),colors.severities[index])),
                text:c.fonts(|f|f.layout_job(job))});
        }
        if count>4 {
            rows.push(Row{icon:None,text:c.fonts(|f|f.layout("More diagnostics in Problems".into(),text_font.clone(),colors.muted,max_width-18.))});
        }
        if let Some(text)=hover{
            rows.push(Row{icon:None,text:c.fonts(|f|f.layout(text.to_owned(),text_font,colors.fg,max_width-18.))});
        }
        if rows.is_empty(){return self.pending_query.is_some();}
        // Each hover-contents row has 4px/8px padding and a 1px separator.
        let w=(rows.iter().map(|r|r.text.size().x+if r.icon.is_some(){24.}else{0.}).fold(0.,f32::max)+18.)
            .clamp(150f32.min(max_width),max_width);
        let full_height=rows.iter().map(|r|r.text.size().y.max(16.)+8.).sum::<f32>()+rows.len().saturating_sub(1) as f32+2.;
        let above=(anchor.caret.top()-bounds.top()).max(0.);let below=(bounds.bottom()-anchor.caret.bottom()).max(0.);
        let desired=full_height.min((bounds.height()/4.).max(250.));
        let up=above>=desired || above>=below;
        let height=desired.min(if up{above}else{below});
        if height<16.{return false;}
        let x=anchor.caret.left().clamp(bounds.left(),(bounds.right()-w).max(bounds.left()));
        let y=if up{anchor.caret.top()-height}else{anchor.caret.bottom()};
        let rect=Rect::from_min_size(Pos2::new(x,y),Vec2::new(w,height));
        if c.input(|i|i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|pt|!rect.contains(pt))){return false;}
        egui::Area::new(egui::Id::new("fe-language-inline-hover")).order(egui::Order::Foreground)
            .fixed_pos(rect.min).movable(false).constrain(false).fade_in(false).default_size(rect.size()).show(c,|ui|{
            ui.set_min_size(rect.size());ui.set_max_size(rect.size());if ui.is_sizing_pass(){return;}
            h.shown=true;
            let _=ui.interact(rect,id(),egui::Sense::focusable_noninteractive());
            let focused=ui.memory(|m|m.has_focus(id()));
            if h.wants_focus && focused{ui.memory_mut(|m|m.set_focus_lock_filter(id(),egui::EventFilter{vertical_arrows:true,escape:true,..Default::default()}));}
            ui.painter().add(egui::epaint::Shadow{offset:Vec2::new(0.,2.),blur:8.,spread:0.,color:colors.shadow}.as_shape(rect,8.));
            ui.painter().rect(rect,8.,colors.bg,egui::Stroke::new(1.,if focused{colors.focus}else{colors.border}));
            let inner=rect.shrink(1.);
            let mut child=ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            child.set_clip_rect(inner);child.spacing_mut().item_spacing=Vec2::ZERO;
            let mut scroll=egui::ScrollArea::vertical().id_salt("hover-document").auto_shrink([false,false]).max_height(inner.height());
            if focused{
                let step=anchor.row.max(16.);let page=inner.height().max(step);
                let keys=[(egui::Key::ArrowDown,step),(egui::Key::ArrowUp,-step),(egui::Key::PageDown,page),(egui::Key::PageUp,-page),(egui::Key::Home,-full_height),(egui::Key::End,full_height)];
                for (key,delta) in keys{if c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,key)){
                    h.offset=(h.offset+delta).clamp(0.,(full_height-height).max(0.));scroll=scroll.vertical_scroll_offset(h.offset);
                }}
            }
            let scroll=scroll.show(&mut child,|ui|{
                for (i,r) in rows.iter().enumerate(){
                    if i>0{let (line,_)=ui.allocate_exact_size(Vec2::new(inner.width(),1.),egui::Sense::hover());
                        ui.painter().rect_filled(line,0.,colors.border.gamma_multiply(0.55));}
                    let (rrect,_)=ui.allocate_exact_size(Vec2::new(inner.width(),r.text.size().y.max(16.)+8.),egui::Sense::hover());
                    let mut pt=rrect.min+Vec2::new(8.,4.);
                    if let Some((ch,tint))=r.icon{
                        ui.painter().text(pt,egui::Align2::LEFT_TOP,ch,FontId::new(16.,workbench_icons::family()),tint);pt.x+=24.;
                    }
                    ui.painter().galley(pt,r.text.clone(),colors.fg);
                }
            });
            h.offset=scroll.state.offset.y;
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_text_is_not_another_view_or_reopened_document_and_undo_is_a_new_epoch(){
        let mut doc=Document::from("a😀z");let widget=egui::Id::new("view-1");
        let h=Hover{widget,instance:doc.instance_id(),epoch:doc.change_epoch(),byte:1,version:2,shown:true,wants_focus:false,offset:0.};
        assert!(h.matches(widget,&doc,1,2));
        assert!(!h.matches(egui::Id::new("view-2"),&doc,1,2));
        assert!(!h.matches(widget,&Document::from("a😀z"),1,2));
        assert!(!h.matches(widget,&doc,5,2));assert!(!h.matches(widget,&doc,1,3));
        doc.replace_bytes(0..1,"b").unwrap();assert!(doc.undo());
        assert!(!h.matches(widget,&doc,1,2));
        assert_eq!(compact("a😀z",2),"a…");assert_eq!(compact("abc",3),"abc");
    }
    #[test]
    fn marker_ranges_are_half_open_unicode_valid_and_zero_width_exact(){
        let doc=Document::from("a😀z");
        let p=|character|Position{line:0,character};
        let mut d=Diagnostic{range:fe_lsp::Range{start:p(1),end:p(3)},code:None,source:None,severity:None,message:"x".into()};
        assert!(marker_at(&d,p(1),&doc));assert!(!marker_at(&d,p(3),&doc));
        d.range.end=p(2);assert!(!marker_at(&d,p(1),&doc));
        d.range.start=p(3);d.range.end=p(3);assert!(marker_at(&d,p(3),&doc));assert!(!marker_at(&d,p(2),&doc));
    }
    #[test]
    fn invoking_hover_never_grants_server_or_document_approval(){
        let dir=tempfile::tempdir().unwrap();
        let file=dir.path().join("demo.rs");std::fs::write(&file,"fn main(){}").unwrap();
        let c=egui::Context::default();let mut app=App::new(&c,Some(file));
        app.show_or_focus_language_hover();
        assert!(app.language.session.is_none()&&app.language.shared.is_none()&&app.language.inline_hover.is_none());
        assert!(app.status.contains("explicitly shared"));
    }
    #[test]
    #[ignore="opt-in: synthetic stdio fixture, native editor paint and chord events"]
    fn actual_hover_chord_paints_literal_provider_and_current_marker_then_focuses_and_dismisses(){
        use std::time::{Duration,Instant};
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("set fixture path"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let session=LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap();
        let dir=tempfile::tempdir().unwrap();let file=dir.path().join("doc.rs");
        let literal="<i>literal, not HTML</i>";std::fs::write(&file,literal).unwrap();
        let c=egui::Context::default();workbench_icons::install(&c,egui::FontDefinitions::default());
        let mut app=App::new(&c,Some(file.clone()));app.focus_editor=true;app.language.session=Some(session);
        let mut keys=crate::commands::Keys::default();
        let mut paint=|app:&mut App,key:Option<(egui::Key,egui::Modifiers)>|{
            let events=key.into_iter().flat_map(|(key,modifiers)|[true,false].map(|pressed|
                egui::Event::Key{key,physical_key:None,pressed,repeat:false,modifiers})).collect();
            let output=c.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,600.))),..Default::default()},|ctx|{
                let i=app.current.unwrap();let widget=app.focused_editor_widget().unwrap();
                let head=app.active_input_selection(ctx,false).1;
                app.language.poll(ctx,editor_ops::language_input_at(&app.tabs[i],head));
                app.route_language_overlay_typing(ctx);
                for a in keys.read(ctx,ctx.memory(|m|m.has_focus(widget)),true,false){app.act(a);}
                if app.language.dismiss_suggestions_on_escape(ctx){app.focus_editor=true;}
                egui::CentralPanel::default().show(ctx,|ui|{
                    let mut input=crate::group_surface::FrameInput::new(Some(widget));app.editor_surface(ui,ctx,i,app.theme.palette(),&mut input);
                });
                app.show_language_overlay(ctx);
            });
            let has=|label:&str|output.shapes.iter().any(|sh|matches!(&sh.shape,egui::Shape::Text(t) if t.galley.job.text==label
                    && t.galley.job.sections.first().is_some_and(|s|s.format.font_id.family==egui::FontFamily::Proportional)));
            (has(literal),has("opened"))
        };
        let until=Instant::now()+Duration::from_secs(10);
        while app.language.session.as_ref().is_none_or(|s|s.state()!=SessionState::Ready){
            paint(&mut app,None);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));
        }
        let tab=&app.tabs[0];app.language.share(tab.path.as_deref().unwrap(),&tab.model.doc,Some("rust"));
        let first=Some((egui::Key::K,egui::Modifiers::COMMAND));let second=Some((egui::Key::I,egui::Modifiers::COMMAND));
        paint(&mut app,first);paint(&mut app,second);
        let until=Instant::now()+Duration::from_secs(10);
        while paint(&mut app,None)!=(true,true){
            assert!(Instant::now()<until,"hover={} language={} status={}",app.language.inline_hover.is_some(),app.language.status,app.status);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(c.memory(|m|m.has_focus(app.focused_editor_widget().unwrap())));
        paint(&mut app,first);paint(&mut app,second);
        assert!(c.memory(|m|m.has_focus(id())));assert!(app.language.pending_query.is_none());
        paint(&mut app,Some((egui::Key::Escape,egui::Modifiers::NONE)));
        assert!(app.language.inline_hover.is_none() && app.language.query_reply.is_none());
        assert_eq!(app.tabs[0].model.doc.to_string(),literal);
        assert_eq!(std::fs::read_to_string(file).unwrap(),literal);
        app.language.stop();
    }
}
