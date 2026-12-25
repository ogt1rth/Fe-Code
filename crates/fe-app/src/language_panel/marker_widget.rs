//! Explicit, current-file Alt+F8 navigation. Reads the already published
//! diagnostics only; this path never sends LSP requests or opens another URI.
use super::*;
use crate::{editor_ops,editor_surface::marker_zone_geometry as zone,workbench_icons as icons,App};
use egui::{Color32 as C,FontId,Pos2,Vec2};
use fe_lsp::{Diagnostic,DiagnosticCode};

pub(super) struct Marker{
    request:zone::Request,path:PathBuf,uri:String,version:i32,generation:u64,raw:usize,
    index:usize,total:usize,anchor:usize,virtualized:bool,
}
fn eligible(d:&Diagnostic)->bool{matches!(d.severity,Some(1..=3))}
/// Start on a containing marker; otherwise the next/previous marker from
/// the caret, wrapping in document order. Subsequent invocations cycle the
/// addressable result set even when two markers share the same range.
fn choose(ds:&[Diagnostic],position:Position,forward:bool,previous:Option<usize>)->Option<(usize,usize,usize)>{
    let mut ids:Vec<_>=ds.iter().enumerate().filter(|(_,d)|eligible(d)).map(|(i,_)|i).collect();
    ids.sort_by_key(|&i|(ds[i].range.start,ds[i].range.end,ds[i].severity,i));
    let n=ids.len();if n==0{return None;}
    let chosen=if let Some(old)=previous.and_then(|p|ids.iter().position(|&i|i==p)){
        (old+if forward{1}else{n-1})%n
    }else if let Some((i,&id))=ids.iter().enumerate().find(|(_,id)|{
        let r=ds[**id].range;(r.start<=position&&position<=r.end)||position<=r.start
    }){
        if !forward&&position<ds[id].range.start{(i+n-1)%n}else{i}
    }else if forward{0}else{n-1};
    Some((ids[chosen],chosen,n))
}
impl App{
    pub(crate) fn navigate_current_marker(&mut self,forward:bool){
        let c=self.ui_ctx.clone();
        if self.language.peek.take().is_some(){self.language.abandon_hover_query();zone::clear(&c);}
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget())else{return;};
        let tab=&self.tabs[idx];let head=self.active_input_selection(&c,false).1;
        let Some((path,doc,byte))=editor_ops::language_input_at(tab,head)else{return;};
        let Some(shared)=self.language.shared.as_ref().filter(|s|s.matches(Some((path,doc))))else{
            self.clear_marker(&c);self.status="No current verified problems for this document.".into();return;
        };
        let Some(server)=self.language.session.as_ref()else{self.clear_marker(&c);return;};
        let Some((generation,ds))=server.diagnostic_generation(&shared.uri).zip(server.diagnostics(&shared.uri))else{self.clear_marker(&c);return;};
        let Ok(position)=Position::from_byte(doc,byte)else{return;};
        let previous=self.language.marker.as_ref().filter(|m|m.path==path&&m.uri==shared.uri&&m.version==shared.version
            &&m.generation==generation&&m.request.widget==widget&&m.request.instance==doc.instance_id()
            &&m.request.epoch==doc.change_epoch()&&m.anchor==byte).map(|m|m.raw);
        let Some((raw,index,total))=choose(ds,position,forward,previous)else{
            self.clear_marker(&c);self.status="No errors, warnings or information markers in this shared file.".into();return;
        };
        let d=&ds[raw];let Ok(r)=d.range.to_bytes(doc)else{self.clear_marker(&c);return;};
        let anchor=if r.start<=byte && byte<=r.end{byte}else{r.start};
        let Ok(point)=Position::from_byte(doc,anchor)else{return;};
        let req=zone::Request{widget,instance:doc.instance_id(),epoch:doc.change_epoch(),line:point.line as usize,
            lines:(3+d.message.lines().count().clamp(1,10)) as u8};
        let virt=tab.model.is_virtualized();
        let action=PanelAction{path:path.into(),kind:PanelActionKind::Navigate{range:anchor..anchor},
            instance:doc.instance_id(),epoch:doc.change_epoch(),caret:byte};
        let marker=Marker{request:req,path:path.into(),uri:shared.uri.clone(),version:shared.version,
            generation,raw,index,total,anchor,virtualized:virt};
        let status=if virt{format!("Problem {} of {} at {}:{}: {} (virtual editor; details in Problems)",index+1,total,point.line+1,point.character+1,short(&d.message,180))}
            else{format!("Problem {} of {}",index+1,total)};
        self.apply_language(&c,action);
        self.language.marker=Some(marker);
        if virt{zone::clear(&c);}else{zone::set(&c,req);}
        self.status=status;c.request_repaint();
    }
    fn marker_is_current(&self,c:&egui::Context,check_head:bool)->bool{
        let Some(m)=&self.language.marker else{return false;};let Ok(Some(idx))=self.checked_focused_copy()else{return false;};
        if self.focused_editor_widget()!=Some(m.request.widget){return false;}
        let t=&self.tabs[idx];let doc=&t.model.doc;
        let Some(s)=self.language.shared.as_ref()else{return false;};
        if t.path.as_deref()!=Some(m.path.as_path())||doc.instance_id()!=m.request.instance||doc.change_epoch()!=m.request.epoch||
            s.uri!=m.uri||s.version!=m.version||!s.matches(Some((&m.path,doc))){return false;}
        if self.language.session.as_ref().is_none_or(|server|server.diagnostic_generation(&m.uri)!=Some(m.generation)){return false;}
        !check_head||doc.char_to_byte(self.active_input_selection(c,false).1).ok()==Some(m.anchor)
    }
    fn clear_marker(&mut self,c:&egui::Context){self.language.marker=None;zone::clear(c);}
    pub(super) fn route_marker_input(&mut self,c:&egui::Context){
        let Some(m)=self.language.marker.as_ref() else{return;};
        // A command palette invocation runs after the central editor has
        // painted. Permit its exact pending collapsed selection for one pass.
        let pending=self.checked_focused_copy().ok().flatten().zip(self.select).is_some_and(|(idx,(a,b))|
            a==b && self.tabs[idx].model.doc.char_to_byte(b).ok()==Some(m.anchor));
        if !self.marker_is_current(c,!pending)||hover_widget::modal(self){self.clear_marker(c);return;}
        if self.language.inline_hover.is_some() || self.language.inline_suggest || self.language.signature.is_some() || self.language.rename.is_some() || self.language.fix.is_some() || self.language.format.is_some() || self.language.peek.is_some(){return;}
        let owns=c.input(|i|i.focused)&&c.memory(|mem|mem.has_focus(m.request.widget)||
            (mem.focused().is_none()&&mem.had_focus_last_frame(m.request.widget)));
        if owns&&c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){
            c.memory_mut(|mem|mem.request_focus(m.request.widget));self.clear_marker(c);self.focus_editor=true;
        }
    }
    pub(super) fn show_marker_zone(&mut self,c:&egui::Context){
        if !self.marker_is_current(c,true)||hover_widget::modal(self){self.clear_marker(c);return;}
        let m=self.language.marker.as_ref().unwrap();if m.virtualized{return;}
        let Some(band)=zone::current(c,m.request)else{return;}; // scrolled out of the pane
        let Some(d)=self.language.session.as_ref().and_then(|s|s.diagnostics(&m.uri)).and_then(|ds|ds.get(m.raw))else{self.clear_marker(c);return;};
        let p=self.theme.palette();let resolved=self.theme.snapshot().resolved();
        let color=|keys:&[&str],fallback:C|keys.iter().find_map(|k|resolved.color(k)).map(crate::theme_ui::color).unwrap_or(fallback);
        let (symbol,key,tint)=match d.severity{Some(1)=>("error","Error",p.error),Some(2)=>("warning","Warning",p.warning),_=>("info","Info",p.link)};
        let frame=color(&[&format!("editorMarkerNavigation{key}.background"),&format!("editor{key}.foreground")],tint);
        let header=color(&[&format!("editorMarkerNavigation{key}.headerBackground")],crate::theme_ui::css_over(frame.gamma_multiply(0.12),p.editor));
        let bg=color(&["editorMarkerNavigation.background","editor.background"],p.editor);
        let name=m.path.file_name().and_then(|s|s.to_str()).unwrap_or("File");
        let rect=band.rect;let row=(rect.height()/f32::from(m.request.lines)).max(1.);
        let mut clicked=None;let mut close=false;
        // This widget belongs to the actual editor layer and its reserved
        // band. It is not a floating foreground Area covering text or dialogs.
        {
            let mut ui=egui::Ui::new(c.clone(),band.layer,egui::Id::new(("fe-native-inline-marker-zone",m.request.widget)),egui::UiBuilder::new().max_rect(band.clip));
            ui.set_clip_rect(band.clip);
            // A click in the reserved gap is not a click on the nearest
            // text row. Let toolbar children supersede this body shield.
            let mut shield=egui::Sense::click_and_drag();shield.focusable=false;
            let body_hit=ui.interact(band.clip,ui.id().with("marker-body"),shield);
            if body_hit.clicked()||body_hit.dragged(){ui.memory_mut(|mem|mem.request_focus(m.request.widget));}
            ui.painter().rect_filled(rect,0.,bg);let title=egui::Rect::from_min_size(rect.min,Vec2::new(rect.width(),1.5*row));
            ui.painter().rect_filled(title,0.,header);ui.painter().line_segment([rect.left_top(),rect.right_top()],egui::Stroke::new(1.,frame));
            ui.painter().line_segment([rect.left_bottom(),rect.right_bottom()],egui::Stroke::new(1.,frame));
            icons::paint(&ui,Pos2::new(title.left()+15.,title.center().y),symbol,16.,frame);
            let mut job=egui::text::LayoutJob::default();job.wrap.max_width=(title.width()-111.).max(1.);job.wrap.max_rows=1;
            job.append(name,0.,egui::TextFormat::simple(FontId::proportional(13.),p.fg));
            job.append(&format!("{} of {} {}",m.index+1,m.total,if m.total==1{"problem"}else{"problems"}),8.,egui::TextFormat::simple(FontId::proportional(12.),p.dim));
            let g=ui.fonts(|f|f.layout_job(job));ui.painter().galley(Pos2::new(title.left()+28.,title.center().y-g.size().y/2.),g,p.fg);
            for (i,(glyph,help)) in [("arrow-up","Previous problem"),("arrow-down","Next problem"),("close","Close")].into_iter().enumerate(){
                let r=egui::Rect::from_center_size(Pos2::new(title.right()-57.+i as f32*21.,title.center().y),Vec2::splat(18.));
                icons::paint(&ui,r.center(),glyph,16.,p.icon);
                if ui.interact(r.intersect(band.clip),ui.id().with(glyph),egui::Sense::click()).on_hover_text(help).clicked(){
                    if i==2{close=true;}else{clicked=Some(i==1);}
                }
            }
            let mut body=egui::text::LayoutJob::default();body.wrap.max_width=(rect.width()-32.).max(1.);
            body.append(&short(&d.message,4096),0.,egui::TextFormat::simple(FontId::proportional(13.),p.fg));
            let mut detail=d.source.as_deref().map(|s|short(s,256)).unwrap_or_default();
            if let Some(code)=&d.code{detail.push('(');match code{DiagnosticCode::String(s)=>detail.push_str(&short(s,256)),DiagnosticCode::Integer(i)=>detail.push_str(&i.to_string())}detail.push(')');}
            if !detail.is_empty(){body.append(&detail,6.,egui::TextFormat::simple(FontId::proportional(12.),p.dim));}
            let g=ui.fonts(|f|f.layout_job(body));ui.painter().galley(Pos2::new(rect.left()+20.,title.bottom()+8.),g,p.fg);
        }
        if close{let widget=m.request.widget;self.clear_marker(c);c.memory_mut(|m|m.request_focus(widget));}
        else if let Some(next)=clicked{self.navigate_current_marker(next);}
    }
}
fn short(s:&str,limit:usize)->String{
    let mut stop=s.len().min(limit);while !s.is_char_boundary(stop){stop-=1;}
    let mut text:String=s[..stop].chars().filter(|&ch|(!ch.is_control()||matches!(ch,'\t'|'\r'|'\n'))&&
        !matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).collect();
    if stop<s.len(){text.push('…');}text
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::time::{Duration,Instant};
    #[test]
    #[ignore="synthetic stdio, native Alt+F8/Shift+Alt+F8 and real editor view-zone paint"]
    fn current_file_markers_cycle_without_server_request_and_same_version_republish_closes_true_zone(){
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fixture path"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let dir=tempfile::tempdir().unwrap();let file=dir.path().join("markers.rs");
        let content="prefix\none😀\ntrailing\n";std::fs::write(&file,content).unwrap();
        let c=egui::Context::default();crate::chrome::font_setup(&c);let mut app=App::new(&c,Some(file.clone()));app.focus_editor=true;
        app.language.session=Some(LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap());
        let mut keys=crate::commands::Keys::default();let extra=std::cell::RefCell::new(Vec::<egui::Event>::new());
        let mut paint=|app:&mut App,key:Option<(egui::Key,egui::Modifiers)>|{
            let mut events:Vec<_>=key.into_iter().flat_map(|(key,modifiers)|[true,false].map(|pressed|egui::Event::Key{key,physical_key:None,pressed,repeat:false,modifiers})).collect();events.append(&mut extra.borrow_mut());
            let mut band=None;
            let out=c.run(egui::RawInput{events,screen_rect:Some(egui::Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,600.))),..Default::default()},|ctx|{
                let i=app.current.unwrap();let widget=app.focused_editor_widget().unwrap();
                let head=app.active_input_selection(ctx,false).1;
                app.language.poll(ctx,editor_ops::language_input_at(&app.tabs[i],head));
                app.route_language_overlay_typing(ctx);
                for a in keys.read(ctx,ctx.memory(|m|m.has_focus(widget)),true,false){app.act(a);}
                egui::CentralPanel::default().show(ctx,|ui|{let mut input=crate::group_surface::FrameInput::new(Some(widget));
                    app.editor_surface(ui,ctx,i,app.theme.palette(),&mut input);});
                app.show_language_overlay(ctx);
                band=app.language.marker.as_ref().and_then(|m|zone::current(ctx,m.request)).map(|b|b.rect);
            });
            let mut has_emoji=false;let mut has_second=false;let mut gap=0.;
            for sh in out.shapes{if let egui::Shape::Text(t)=sh.shape{
                let text=&t.galley.job.text;
                has_emoji|=text.starts_with("Emoji marker");has_second|=text.starts_with("Second marker");
                if text==content && t.galley.rows.len()>=3{gap=t.galley.rows[2].rect.top()-t.galley.rows[1].rect.bottom();}
            }}
            (has_emoji,has_second,band,gap)
        };
        let until=Instant::now()+Duration::from_secs(10);
        while app.language.session.as_ref().is_none_or(|s|s.state()!=SessionState::Ready){paint(&mut app,None);
            assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));}
        let next=Some((egui::Key::F8,egui::Modifiers::ALT));let prev=Some((egui::Key::F8,egui::Modifiers{shift:true,..egui::Modifiers::ALT}));
        paint(&mut app,next);assert!(app.language.marker.is_none()&&app.language.shared.is_none());
        let t=&app.tabs[0];app.language.share(t.path.as_deref().unwrap(),&t.model.doc,Some("rust"));
        let until=Instant::now()+Duration::from_secs(10);
        while app.language.shared.as_ref().zip(app.language.session.as_ref()).is_none_or(|(s,srv)|srv.diagnostics(&s.uri).is_none_or(|ds|ds.len()!=3)){
            paint(&mut app,None);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));}
        paint(&mut app,next);let (has,_,band,gap)=paint(&mut app,None);
        assert!(has,"marker message must paint inside the inserted band: {}",app.status);
        let r=band.unwrap();assert!(r.is_positive());assert!((gap-r.height()).abs()<1.,"actual glyph row gap {gap} vs band {r:?}");
        assert_eq!(app.active_input_selection(&c,false),(10,10)); // prefix newline + three scalars
        let body=r.left_bottom()+Vec2::new(33.,-10.);
        for down in [true,false]{
            extra.borrow_mut().extend([egui::Event::PointerMoved(body),egui::Event::PointerButton{pos:body,button:egui::PointerButton::Primary,pressed:down,modifiers:egui::Modifiers::NONE}]);
            paint(&mut app,None);
        }
        assert_eq!(app.active_input_selection(&c,false),(10,10),"click inside the reserved zone must not select the text below it");
        assert!(app.language.marker.is_some());
        paint(&mut app,next);assert!(paint(&mut app,None).1);assert_eq!(app.language.marker.as_ref().unwrap().index,1);
        paint(&mut app,prev);assert!(paint(&mut app,None).0);assert_eq!(app.language.marker.as_ref().unwrap().total,2);
        assert!(app.language.pending_query.is_none());
        // Accept another publication *at the same LSP version*, without an
        // edit, close or caret movement. Old marker/geometry must disappear.
        let shared=app.language.shared.as_ref().unwrap();
        app.language.session.as_mut().unwrap().apply_diagnostics(fe_lsp::PublishDiagnostics{uri:shared.uri.clone(),version:Some(shared.version),diagnostics:vec![]},&app.tabs[0].model.doc).unwrap();
        let (has,_,band,gap)=paint(&mut app,None);assert!(!has&&band.is_none()&&gap.abs()<1.);
        assert!(app.language.marker.is_none());assert_eq!(std::fs::read_to_string(file).unwrap(),content);
        app.language.stop();
    }
}
