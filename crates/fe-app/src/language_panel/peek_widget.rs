//! Peek Definition and References: an in-flow zone of the invoking small editor (or a
//! clipped editor overlay for the uniform-row large-file viewport), never a
//! workbench panel. Pinned referencesWidget.ts uses 18 rows and a 70/30
//! source/results split; peekView.ts scales its header to 1.2 line heights.
use super::*;
use crate::{chrome,editor_ops,editor_surface::marker_zone_geometry as zone,theme_ui,virtual_editor::surface_caret,workbench_icons,App};
use egui::{Align2,Color32,FontId,Pos2,Rect,Stroke,Vec2};
use fe_lsp::{DefinitionDisplay,DefinitionLocation,PeekExcerpt,PeekLine};

fn tree_id(w:egui::Id)->egui::Id{w.with("peek-definition-result-list")}
#[derive(Clone,Copy)]enum Intent{Select(usize),Move(bool),Open,Close}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Mode{Definition,References,GoReferences,GoDefinition,GoNavigation(fe_lsp::NavigationProvider)}
impl Mode{
    fn kind(self)->QueryKind{match self{Self::Definition|Self::GoDefinition=>QueryKind::Definition,Self::References|Self::GoReferences=>QueryKind::References,Self::GoNavigation(p)=>QueryKind::Navigation(p)}}
    fn go(self)->bool{matches!(self,Self::GoReferences|Self::GoDefinition|Self::GoNavigation(_))}
    fn title(self)->&'static str{match self{
        Self::Definition|Self::GoDefinition=>"Peek Definition",Self::References|Self::GoReferences=>"Peek References",
        Self::GoNavigation(fe_lsp::NavigationProvider::Declaration)=>"Peek Declaration",
        Self::GoNavigation(fe_lsp::NavigationProvider::TypeDefinition)=>"Peek Type Definition",
        Self::GoNavigation(fe_lsp::NavigationProvider::Implementation)=>"Peek Implementations",
    }}
    fn noun(self)->&'static str{match self{
        Self::Definition|Self::GoDefinition=>"definition",Self::References|Self::GoReferences=>"reference",
        Self::GoNavigation(fe_lsp::NavigationProvider::Declaration)=>"declaration",
        Self::GoNavigation(fe_lsp::NavigationProvider::TypeDefinition)=>"type definition",
        Self::GoNavigation(fe_lsp::NavigationProvider::Implementation)=>"implementation",
    }}
}
struct Results{origin:ReplyOrigin,list:DefinitionDisplay,selected:usize,excerpt:PeekExcerpt,scroll_y:f32,rows:std::collections::BTreeMap<usize,Option<PeekLine>>}
pub(super) struct Peek{
    req:zone::Request,path:PathBuf,origin_byte:usize,uri:String,version:i32,virtualized:bool,
    mode:Mode,pair:Option<(ReplyOrigin,DefinitionDisplay)>,results:Option<Results>,focus:bool,scroll:bool,rect:Option<Rect>,intent:Option<Intent>,
}
#[derive(Clone,Copy)]
struct Colors{frame:Color32,title:Color32,title_fg:Color32,desc:Color32,source:Color32,source_fg:Color32,match_bg:Color32,gutter:Color32,
    tree:Color32,tree_fg:Color32,tree_match:Color32,sel:Color32,sel_fg:Color32}
impl Colors{
    fn new(theme:&fe_theme::ThemeSnapshot,p:theme_ui::PaintPalette)->Self{
        let t=theme.resolved();let get=|s:&str,f|t.color(s).map(theme_ui::color).unwrap_or(f);
        Self{frame:get("peekView.border",p.quick.focus_border),title:get("peekViewTitle.background",p.widget),
            title_fg:get("peekViewTitleLabel.foreground",p.fg),desc:get("peekViewTitleDescription.foreground",p.dim),
            source:get("peekViewEditor.background",p.editor),source_fg:p.editor_fg,gutter:get("peekViewEditorGutter.background",p.editor),
            match_bg:get("peekViewEditor.matchHighlightBackground",p.list_selection),tree:get("peekViewResult.background",p.sidebar),
            tree_fg:get("peekViewResult.lineForeground",p.fg),tree_match:get("peekViewResult.matchHighlightBackground",p.list_selection),sel:get("peekViewResult.selectionBackground",p.list_selection),
            sel_fg:get("peekViewResult.selectionForeground",p.fg)}
    }
}
impl App{
    pub(crate) fn begin_editor_peek_definition(&mut self){self.begin_location_peek(Mode::Definition);}
    pub(crate) fn begin_editor_references(&mut self,always_peek:bool){
        self.begin_location_peek(if always_peek{Mode::References}else{Mode::GoReferences});
    }
    pub(super) fn begin_go_location(&mut self,kind:QueryKind){
        match kind{QueryKind::Definition=>self.begin_location_peek(Mode::GoDefinition),QueryKind::References=>self.begin_location_peek(Mode::GoReferences),
            QueryKind::Navigation(p)=>self.begin_location_peek(Mode::GoNavigation(p)),_=>{}}
    }
    fn begin_location_peek(&mut self,mode:Mode){
        let c=&self.ui_ctx;
        let Some((idx,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget())else{return;};
        let head=self.active_input_selection(c,false).1;
        let Some((path,doc,byte))=editor_ops::language_input_at(&self.tabs[idx],head)else{return;};
        if self.language.request_query(mode.kind(),Some((path,doc,byte))).is_none(){self.status.clone_from(&self.language.status);return;}
        let Some(sh)=self.language.shared.as_ref()else{return;};let Ok(position)=Position::from_byte(doc,byte)else{return;};
        self.language.marker=None;zone::clear(c);
        self.language.peek=Some(Peek{req:zone::Request{widget,instance:doc.instance_id(),epoch:doc.change_epoch(),line:position.line as usize,lines:18},
            path:path.into(),origin_byte:byte,uri:sh.uri.clone(),version:sh.version,virtualized:self.tabs[idx].model.is_virtualized(),
            mode,pair:None,results:None,focus:true,scroll:true,rect:None,intent:None});
        self.focus_editor=false;c.memory_mut(|m|m.request_focus(widget));self.status=format!("Looking up {} in the shared document…",mode.noun());c.request_repaint();
    }
    fn end_peek(&mut self,c:&egui::Context,w:egui::Id,restore:bool){
        self.language.peek=None;self.language.abandon_hover_query();
        if self.language.marker.is_none(){zone::clear(c);}
        let id=tree_id(w);let restore=restore&&c.input(|i|i.focused)&&self.focused_editor_widget()==Some(w)
            &&c.memory(|m|[id,w].iter().any(|&k|m.has_focus(k)||(m.focused().is_none()&&m.had_focus_last_frame(k))));
        c.memory_mut(|m|{m.surrender_focus(id);if restore{m.request_focus(w);}});if restore{self.focus_editor=true;}c.request_repaint();
    }
    fn peek_target(&self,c:&egui::Context,f:&Peek)->Option<(usize,usize)>{
        if hover_widget::modal(self)||self.scm.editor_open()||self.scm.modal_open()||self.key_sheet||!c.input(|i|i.focused)||self.focused_editor_widget()!=Some(f.req.widget){return None;}
        let idx=self.checked_focused_copy().ok().flatten()?;let t=&self.tabs[idx];let head=self.active_input_selection(c,false).1;
        let (path,doc,byte)=editor_ops::language_input_at(t,head)?;let sh=self.language.shared.as_ref()?;
        if path!=f.path||doc.instance_id()!=f.req.instance||doc.change_epoch()!=f.req.epoch||byte!=f.origin_byte||sh.uri!=f.uri||sh.version!=f.version||!sh.matches(Some((path,doc))){return None;}
        Some((idx,head))
    }
    pub(super) fn route_peek_input(&mut self,c:&egui::Context){
        let Some(f)=self.language.peek.as_ref()else{
            if self.language.marker.is_none(){zone::clear_orphan(c);}
            return;
        };let w=f.req.widget;let id=tree_id(w);
        if self.peek_target(c,f).is_none()||c.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|p|f.rect.is_none_or(|r|!r.contains(p)))){
            self.end_peek(c,w,false);return;
        }
        let owned=c.memory(|m|[id,w].iter().any(|&k|m.has_focus(k)||(m.focused().is_none()&&m.had_focus_last_frame(k))));
        if owned&&c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){self.end_peek(c,w,true);return;}
        if f.results.is_none()||!c.memory(|m|m.has_focus(id)){return;}
        let mut intent=None;
        c.input_mut(|i|i.events.retain(|e|{
            let egui::Event::Key{key,modifiers,pressed,repeat,..}=e else{return true;};
            if !modifiers.is_none()||!matches!(key,egui::Key::ArrowUp|egui::Key::ArrowDown|egui::Key::Enter){return true;}
            if *pressed{
                match key{
                    egui::Key::ArrowUp=>intent=Some(Intent::Move(false)),
                    egui::Key::ArrowDown=>intent=Some(Intent::Move(true)),
                    egui::Key::Enter if !*repeat=>intent=Some(Intent::Open),
                    _=>{}
                }
            }
            false
        }));self.language.peek.as_mut().unwrap().intent=intent;
    }
    pub(super) fn show_peek(&mut self,c:&egui::Context){
        let Some(mut f)=self.language.peek.take()else{return;};let w=f.req.widget;
        let Some((idx,head))=self.peek_target(c,&f)else{self.end_peek(c,w,false);return;};
        let doc=&self.tabs[idx].model.doc;let Some(server)=self.language.session.as_mut()else{self.end_peek(c,w,false);return;};
        let mut received=None;
        let was_compacting=f.pair.is_some();
        if let Some((origin,reply))=self.language.query_reply.take(){
            if origin.kind!=f.mode.kind() || !query_origin_current(self.language.shared.as_ref(),server,&origin,Some((&f.path,doc,f.origin_byte))){
                self.end_peek(c,w,false);return;
            }
            let list=match reply{
                QueryReply::Definition(l) if f.mode.kind()!=QueryKind::References=>l,
                QueryReply::References(l) if f.mode.kind()==QueryKind::References=>l,
                _=>{self.end_peek(c,w,false);return;}
            };
            // Consult the follow-up only when it is a sole current use belonging to
            // the original pair. Never jump to a new, partial or external result.
            received=if let Some((first,pair))=f.pair.take(){
                if first==origin && list.unambiguous_location().is_some_and(|u|pair.locations.iter().any(|p|p.selection()==u.selection())){
                    Some((origin,list))
                }else{Some((first,pair))}
            }else{Some((origin,list))};
        }else if self.language.pending_query.is_none(){
            // Optional compact follow-up was rejected/timed out, but the original
            // actionable pair is still usable after all of the same live checks.
            received=f.pair.take();
        }
        if let Some((origin,list))=received{
            if f.mode.go(){
                if let Some(only)=list.unambiguous_location(){
                    let Ok(target)=server.definition_target(&origin,only,doc)else{self.end_peek(c,w,false);return;};
                    let action=PanelAction{path:f.path,instance:f.req.instance,epoch:f.req.epoch,caret:f.origin_byte,kind:PanelActionKind::Navigate{range:target}};
                    self.end_peek(c,w,true);self.apply_language(c,action);return;
                }
                if f.mode==Mode::GoReferences&&!was_compacting && list.locations.len()==2 {
                    if let Ok(id)=server.request_reference_uses(&origin,&list,doc){
                        self.language.pending_query=Some(id);f.pair=Some((origin,list));self.language.peek=Some(f);c.request_repaint();return;
                    }
                }
            }
            let Some(first)=list.locations.first()else{
                self.status=if list.blocked_external>0{format!("No shared-document {} to preview; external targets were not opened.",f.mode.noun())}
                    else if list.invalid_count>0||list.truncated{format!("No usable {} in this incomplete response.",f.mode.noun())}
                    else{format!("No {} to preview at this position.",f.mode.noun())};
                self.end_peek(c,w,true);return;
            };
            let Ok(excerpt)=server.definition_excerpt(&origin,first,doc)else{self.end_peek(c,w,false);return;};
            f.results=Some(Results{origin,list,selected:0,excerpt,scroll_y:0.,rows:Default::default()});
            if !f.virtualized{zone::set(c,f.req);}
            self.status=format!("{} in this {}.",f.mode.title(),if f.virtualized{"large-file editor (overlay)"}else{"editor"});
            c.request_repaint();
        }
        let Some(results)=f.results.as_ref()else{
            if self.language.pending_query.is_none(){self.status.clone_from(&self.language.status);self.end_peek(c,w,true);}
            else{self.language.peek=Some(f);}
            return;
        };
        if server.definition_target(&results.origin,&results.list.locations[results.selected],doc).is_err(){self.end_peek(c,w,false);return;}
        let origin=results.origin.clone();
        let preview=|loc:&DefinitionLocation|server.definition_excerpt(&origin,loc,doc).ok()?.rows.into_iter().find(|l|l.line==loc.selection().start.line as usize);
        let p=self.theme.palette();let colors=Colors::new(self.theme.snapshot(),p);
        let name=f.path.file_name().and_then(|n|n.to_str()).unwrap_or("Document").to_owned();
        let intent=f.intent.take();let mut picked=None;
        if f.virtualized{
            let Some(a)=surface_caret::current(c,w,doc,head)else{self.end_peek(c,w,false);return;};
            let bounds=a.bounds.intersect(c.screen_rect());let above=(a.caret.top()-bounds.top()).max(0.);let below=(bounds.bottom()-a.caret.bottom()).max(0.);
            let down=below>=18.*a.row||below>=above;let height=(18.*a.row).min(if down{below}else{above});
            if height<3.*a.row||bounds.width()<80.{self.status=format!("Not enough room in this editor to preview the {}.",f.mode.noun());self.end_peek(c,w,true);return;}
            let rect=Rect::from_min_size(Pos2::new(bounds.left(),if down{a.caret.bottom()}else{a.caret.top()-height}),Vec2::new(bounds.width(),height));
            f.rect=Some(rect);egui::Area::new(w.with("peek-virtual-overlay")).order(egui::Order::Foreground).fixed_pos(rect.min).constrain(false).movable(false)
                .fade_in(false).default_size(rect.size()).show(c,|ui|{ui.set_min_size(rect.size());ui.set_max_size(rect.size());if !ui.is_sizing_pass(){
                    picked=paint(ui,&mut f,&name,Surface{rect,clip:rect,col:colors,p,row:a.row,font:a.font},preview);
                }});
        }else if let Some(b)=zone::current(c,f.req){
            f.rect=Some(b.clip);let mut ui=egui::Ui::new(c.clone(),b.layer,w.with("peek-in-editor-band"),egui::UiBuilder::new().max_rect(b.clip));
            ui.set_clip_rect(b.clip);let row=(b.rect.height()/f32::from(f.req.lines)).max(10.);
            let font=surface_caret::current(c,w,doc,head).map_or(13.,|a|a.font);
            picked=paint(&mut ui,&mut f,&name,Surface{rect:b.rect,clip:b.clip,col:colors,p,row,font},preview);
        }else{f.rect=None;}
        match picked.or(intent){
            None=>self.language.peek=Some(f),
            Some(Intent::Close)=>{c.memory_mut(|m|m.request_focus(tree_id(w)));self.end_peek(c,w,true);}
            Some(Intent::Open)=>{
                let r=f.results.as_ref().unwrap();let Ok(target)=server.definition_target(&r.origin,&r.list.locations[r.selected],doc)else{self.end_peek(c,w,false);return;};
                let action=PanelAction{path:f.path,instance:f.req.instance,epoch:f.req.epoch,caret:f.origin_byte,kind:PanelActionKind::Navigate{range:target}};
                self.end_peek(c,w,true);self.apply_language(c,action);
            }
            Some(action)=>{
                let r=f.results.as_mut().unwrap();let n=r.list.locations.len();let i=match action{
                    Intent::Select(i) if i<n=>i,Intent::Move(true)=>(r.selected+1)%n,Intent::Move(false)=>(r.selected+n-1)%n,_=>r.selected,
                };
                let Ok(excerpt)=server.definition_excerpt(&r.origin,&r.list.locations[i],doc)else{self.end_peek(c,w,false);return;};
                r.selected=i;r.excerpt=excerpt;f.focus=true;f.scroll=true;c.memory_mut(|m|m.request_focus(tree_id(w)));self.language.peek=Some(f);c.request_repaint();
            }
        }
    }
}

struct Surface{rect:Rect,clip:Rect,col:Colors,p:theme_ui::PaintPalette,row:f32,font:f32}
fn paint(ui:&mut egui::Ui,f:&mut Peek,name:&str,surface:Surface,preview:impl Fn(&DefinitionLocation)->Option<PeekLine>)->Option<Intent>{
    let Surface{rect,clip,col,p,row,font}=surface;
    ui.set_clip_rect(ui.clip_rect().intersect(clip));
    let results=f.results.as_mut()?;let n=results.list.locations.len();let mut action=None;
    let tree=tree_id(f.req.widget);let mut shield=egui::Sense::click_and_drag();shield.focusable=false;
    let hit=ui.interact(clip,ui.id().with("peek-shield"),shield);
    let _=ui.interact(clip,tree,egui::Sense::focusable_noninteractive());
    if f.focus||hit.clicked(){f.focus=false;ui.memory_mut(|m|m.request_focus(tree));}
    let head=Rect::from_min_max(rect.min,Pos2::new(rect.right(),(rect.top()+(row*1.2).ceil()+2.).min(rect.bottom())));
    let body=Rect::from_min_max(head.left_bottom(),rect.max);ui.painter().rect_filled(rect,0.,col.source);ui.painter().rect_filled(head,0.,col.title);
    ui.painter().line_segment([rect.left_top(),rect.right_top()],Stroke::new(1.,col.frame));ui.painter().line_segment([rect.left_bottom(),rect.right_bottom()],Stroke::new(1.,col.frame));
    let controls=if n>1{4}else{2};let rail=18.*controls as f32;
    let title=Rect::from_min_max(head.min,Pos2::new((head.right()-rail-5.).max(head.left()),head.bottom()));
    let hidden=results.list.blocked_external+results.list.invalid_count;
    let kind=match f.mode.kind(){QueryKind::References=>"References ",QueryKind::Navigation(fe_lsp::NavigationProvider::Declaration)=>"Declaration ",QueryKind::Navigation(fe_lsp::NavigationProvider::TypeDefinition)=>"Type definition ",QueryKind::Navigation(fe_lsp::NavigationProvider::Implementation)=>"Implementations ",_=>""};
    let label=if hidden>0||results.list.truncated{format!("{name}  ·  {kind}{}/{}  ·  incomplete",results.selected+1,n)}else{format!("{name}  ·  {kind}{}/{}",results.selected+1,n)};
    ui.painter().with_clip_rect(title.intersect(clip)).text(title.left_center()+Vec2::new(18.,0.),Align2::LEFT_CENTER,label,FontId::proportional(13.),col.title_fg);
    if title.intersects(clip) && (hidden>0||results.list.truncated){
        ui.interact(title.intersect(clip),ui.id().with("peek-scope"),egui::Sense::hover()).on_hover_text(format!(
            "{} shared-document targets. {} unshared targets were not opened; {} invalid targets omitted.{}",
            n,results.list.blocked_external,results.list.invalid_count,if results.list.truncated{" The response was limited."}else{""}));
    }
    let buttons=[("chevron-up","Previous result",Intent::Move(false)),("chevron-down","Next result",Intent::Move(true)),
        ("go-to-file","Open selected location",Intent::Open),("close","Close Peek",Intent::Close)];
    for (j,(glyph,help,op)) in buttons.iter().enumerate().skip(4-controls){
        let r=Rect::from_center_size(Pos2::new(head.right()-4.-(3-j) as f32*18.-8.,head.center().y),Vec2::splat(17.));
        if r.intersects(clip){workbench_icons::paint(ui,r.center(),glyph,15.,col.title_fg);
            if ui.interact(r.intersect(clip),ui.id().with(glyph),egui::Sense::click()).on_hover_text(*help).clicked(){action=Some(*op);}}
    }
    let side=if body.width()>=265.{(body.width()*0.3).max(98.)}else{0.};
    let source=Rect::from_min_max(body.min,Pos2::new(body.right()-side,body.bottom()));
    let gutter=(font*3.4).max(35.);ui.painter().rect_filled(Rect::from_min_max(source.min,Pos2::new(source.left()+gutter,source.bottom())),0.,col.gutter);
    let paint=ui.painter().with_clip_rect(source.intersect(clip));
    for (i,line) in results.excerpt.rows.iter().enumerate(){
        let y=source.top()+4.+row*i as f32;if y>=source.bottom(){break;}
        paint.text(Pos2::new(source.left()+gutter-6.,y),Align2::RIGHT_TOP,(line.line+1).to_string(),FontId::monospace(font),col.desc);
        let ordinary=egui::TextFormat::simple(FontId::monospace(font),col.source_fg);
        let mut job=egui::text::LayoutJob::default();job.wrap.max_rows=1;job.wrap.max_width=(source.width()-gutter-8.).max(3.);
        if line.truncated_left{job.append("…",0.,ordinary.clone());}
        if let Some(h)=&line.highlight{
            job.append(&line.text[..h.start],0.,ordinary.clone());
            let mut matched=ordinary.clone();matched.background=col.match_bg;
            job.append(if h.is_empty(){"▏"}else{&line.text[h.clone()]},0.,matched);
            job.append(&line.text[h.end..],0.,ordinary.clone());
        }else{job.append(&line.text,0.,ordinary.clone());}
        if line.truncated_right{job.append("…",0.,ordinary);}
        let galley=ui.fonts(|fonts|fonts.layout_job(job));
        paint.galley(Pos2::new(source.left()+gutter+2.,y),galley,col.source_fg);
    }
    if results.excerpt.target_continues{
        let y=source.top()+4.+row*results.excerpt.rows.len() as f32;
        if y<source.bottom(){paint.text(Pos2::new(source.left()+gutter+2.,y),Align2::LEFT_TOP,"… target continues below the excerpt",FontId::proportional(11.),col.desc);}
    }
    if side>0.{
        let list=Rect::from_min_max(source.right_top(),body.max);ui.painter().rect_filled(list,0.,col.tree);
        let top=Rect::from_min_size(list.min,Vec2::new(side,22.));let painter=ui.painter().with_clip_rect(list.intersect(clip));
        chrome::seti::paint(ui,top.left_center()+Vec2::new(12.,0.),name,p);
        painter.text(top.left_center()+Vec2::new(25.,0.),Align2::LEFT_CENTER,name,FontId::proportional(13.),col.tree_fg);
        let list_rows=Rect::from_min_max(top.left_bottom(),list.max);
        if list_rows.height()>0. && list_rows.intersects(clip){
            let visible=list_rows.intersect(clip);
            let mut child=ui.new_child(egui::UiBuilder::new().max_rect(visible).layout(egui::Layout::top_down(egui::Align::Min)));
            child.set_clip_rect(list_rows.intersect(clip));child.spacing_mut().item_spacing=Vec2::ZERO;
            let mut area=egui::ScrollArea::vertical().id_salt("peek-targets").max_height(visible.height());
            if f.scroll{
                // show_rows does not construct offscreen rows, so a response's
                // scroll_to_me cannot reveal a keyboard selection outside it.
                let top=22.*results.selected as f32;let offset=results.scroll_y.min(top).max(top+22.-visible.height()).max(0.);
                area=area.vertical_scroll_offset(offset);
            }
            let output=area.show_rows(&mut child,22.,n,|ui,range|{
                for i in range{
                    let pos=results.list.locations[i].selection().start;let (r,resp)=ui.allocate_exact_size(Vec2::new(side,22.),egui::Sense::click());
                    let sel=i==results.selected;if sel{ui.painter().rect_filled(r,0.,col.sel);}else if resp.hovered(){ui.painter().rect_filled(r,0.,p.quick.hover);}
                    let fg=if sel{col.sel_fg}else{col.tree_fg};let xy=r.left_center()+Vec2::new(15.,0.);
                    let location=&results.list.locations[i];
                    let cached=results.rows.entry(i).or_insert_with(||preview(location));let fallback=format!("{name}:{}:{}",pos.line+1,pos.character+1);
                    if let Some(line)=cached.as_ref().filter(|l|!l.text.is_empty()&&l.highlight.is_some()){
                        let h=line.highlight.as_ref().unwrap();
                        let fmt=egui::TextFormat::simple(FontId::proportional(13.),fg);let mut match_fmt=fmt.clone();match_fmt.background=col.tree_match;
                        let mut job=egui::text::LayoutJob::default();job.wrap.max_rows=1;job.wrap.max_width=(r.width()-18.).max(2.);
                        if line.truncated_left{job.append("…",0.,fmt.clone());}
                        job.append(line.text[..h.start].trim_start(),0.,fmt.clone());
                        job.append(if h.is_empty(){"▏"}else{&line.text[h.clone()]},0.,match_fmt);
                        job.append(line.text[h.end..].trim_end(),0.,fmt.clone());if line.truncated_right{job.append("…",0.,fmt);}
                        let g=ui.fonts(|fonts|fonts.layout_job(job));let y=xy.y-g.size().y/2.;
                        ui.painter().galley(Pos2::new(xy.x,y),g,fg);
                    }else{ui.painter().text(xy,Align2::LEFT_CENTER,&fallback,FontId::proportional(13.),fg);}
                    if resp.double_clicked()&&sel{action=Some(Intent::Open);}else if resp.clicked(){action=Some(Intent::Select(i));}
                    resp.on_hover_text(fallback);
                }
            });results.scroll_y=output.state.offset.y;f.scroll=false;
        }
    }
    ui.painter().line_segment([body.left_top(),body.right_top()],Stroke::new(1.,col.frame));
    action
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::time::{Duration,Instant};
    const SOURCE:&str="peek-point\nalpha\nlet value = 1;\nlet 🦀 = 2;\nomega\nextra\nlast\n";
    fn key(k:egui::Key,m:egui::Modifiers)->Vec<egui::Event>{
        [true,false].map(|pressed|egui::Event::Key{key:k,physical_key:None,pressed,repeat:false,modifiers:m}).into()
    }
    fn chord()->Vec<egui::Event>{
        if cfg!(target_os="linux"){key(egui::Key::F10,egui::Modifiers{shift:true,..egui::Modifiers::COMMAND})}
        else{key(egui::Key::F12,egui::Modifiers::ALT)}
    }
    struct Scene{labels:Vec<String>,tree:Vec<String>,matches:Vec<String>,band:Option<Rect>,second:Option<Pos2>,close:Option<Pos2>}
    fn frame(app:&mut App,c:&egui::Context,events:Vec<egui::Event>)->Scene{
        let mut band=None;let mut scope=None;
        let out=c.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1380.,790.))),..Default::default()},|ctx|{
            app.draw(ctx);scope=app.language.peek.as_ref().and_then(|f|f.rect);band=app.language.peek.as_ref().and_then(|f|zone::current(ctx,f.req)).map(|b|b.clip);
        });
        let mut scene=Scene{labels:vec![],tree:vec![],matches:vec![],band,second:None,close:None};
        let close_glyph=workbench_icons::glyph("close").unwrap().to_string();
        for s in out.shapes{
            if let egui::Shape::Text(t)=s.shape{
                let job=&t.galley.job;scene.labels.push(job.text.clone());
                let middle=t.pos+t.galley.size()/2.;
                let in_tree=scope.is_some_and(|r|r.contains(middle)&&t.pos.x>r.left()+r.width()*0.65);
                if in_tree{scene.tree.push(job.text.clone());}
                if in_tree&&job.text=="let 🦀 = 2;"{scene.second=Some(middle);}
                if job.text==close_glyph&&band.is_some_and(|r|r.contains(middle)){scene.close=Some(middle);}
                for section in &job.sections{
                    if !in_tree&&section.format.background!=Color32::TRANSPARENT{scene.matches.push(job.text[section.byte_range.clone()].to_owned());}
                }
            }
        }
        scene
    }
    fn prepare(text:&str)->(tempfile::TempDir,PathBuf,egui::Context,App){
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fresh synthetic provider required"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let tmp=tempfile::tempdir().unwrap();let path=tmp.path().join("peek.rs");std::fs::write(&path,text).unwrap();
        let c=egui::Context::default();chrome::font_setup(&c);let mut app=App::new(&c,Some(path.clone()));
        app.select=Some((0,0));app.focus_editor=true;app.language.session=Some(LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap());
        let until=Instant::now()+Duration::from_secs(20);
        while app.language.session.as_ref().unwrap().state()!=SessionState::Ready{frame(&mut app,&c,vec![]);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));}
        (tmp,path,c,app)
    }
    fn share(app:&mut App){let t=&app.tabs[0];app.language.share(t.path.as_deref().unwrap(),&t.model.doc,Some("rust"));}
    fn wait(app:&mut App,c:&egui::Context)->Scene{wait_title(app,c,"peek.rs  ·  1/2")}
    fn wait_title(app:&mut App,c:&egui::Context,title:&str)->Scene{
        let until=Instant::now()+Duration::from_secs(6);
        loop{
            let scene=frame(app,c,vec![]);
            if scene.labels.iter().any(|s|s.starts_with(title))&&app.language.peek.as_ref().is_some_and(|f|c.memory(|m|m.has_focus(tree_id(f.req.widget)))){return scene;}
            assert!(Instant::now()<until,"No painted, focused Peek: {} / {} / selection {:?}",app.status,app.language.status,app.active_input_selection(c,false));std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    #[ignore="opt-in synthetic native language server and full two-group workbench"]
    fn actual_peek_definition_uses_one_split_band_previews_clicks_without_moving_and_commits_only_explicit_open(){
        let (_tmp,path,c,mut app)=prepare(SOURCE);let original=app.tabs[0].model.doc.revision();let initial_panel=app.panel;
        frame(&mut app,&c,chord());assert!(app.language.shared.is_none()&&app.language.peek.is_none());assert_eq!(app.panel,initial_panel);
        share(&mut app);app.act(crate::Action::SplitEditor);frame(&mut app,&c,vec![]);
        let right=app.focused_editor_widget().unwrap();app.act(crate::Action::FocusFirst);frame(&mut app,&c,vec![]);
        let left=app.focused_editor_widget().unwrap();assert_ne!(left,right);app.act(crate::Action::FocusSecond);frame(&mut app,&c,vec![]);
        frame(&mut app,&c,chord());let scene=wait(&mut app,&c);let band=scene.band.expect("real editor band, not an overlaid window");
        let f=app.language.peek.as_ref().unwrap();assert_eq!(f.req.widget,right);assert!(band.is_positive());
        assert!(zone::active(&c,left,f.req.instance,f.req.epoch).is_none());assert!(scene.matches.iter().any(|s|s=="value"));
        assert!(scene.labels.iter().any(|s|s.contains("incomplete")));assert_eq!(app.active_input_selection(&c,false),(0,0));assert_eq!(app.tabs.len(),1);
        let p=scene.second.expect("clickable second occurrence in source-sized results list");assert!(band.contains(p));
        let click=|pressed|egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        frame(&mut app,&c,vec![egui::Event::PointerMoved(p),click(true)]);frame(&mut app,&c,vec![click(false)]);let scene=frame(&mut app,&c,vec![]);
        assert_eq!(app.language.peek.as_ref().unwrap().results.as_ref().unwrap().selected,1,"click selects a preview, not editor text");
        assert!(scene.matches.iter().any(|s|s=="🦀"));assert_eq!(app.active_input_selection(&c,false),(0,0));
        frame(&mut app,&c,key(egui::Key::Enter,egui::Modifiers::NONE));frame(&mut app,&c,vec![]);
        let expected=SOURCE[..SOURCE.find('🦀').unwrap()].chars().count();assert!(app.language.peek.is_none());assert_eq!(app.active_input_selection(&c,false),(expected,expected+1));
        app.act(crate::Action::FocusFirst);frame(&mut app,&c,vec![]);assert_eq!(app.active_input_selection(&c,false),(0,0));
        frame(&mut app,&c,chord());let scene=wait(&mut app,&c);let before=app.language.peek.as_ref().unwrap().req;
        assert_eq!(before.widget,left);let left_band=scene.band.unwrap();assert!(left_band.right()<=band.left()+1.,"Peek must not bleed across the sash: left {left_band:?}, right {band:?}");
        let x=scene.close.expect("painted close control in left zone");
        let close=|pressed|egui::Event::PointerButton{pos:x,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        frame(&mut app,&c,vec![egui::Event::PointerMoved(x),close(true)]);frame(&mut app,&c,vec![close(false)]);
        frame(&mut app,&c,vec![]);assert!(app.language.peek.is_none()&&c.memory(|m|m.has_focus(left)));
        assert_eq!(app.active_input_selection(&c,false),(0,0));
        frame(&mut app,&c,chord());let _=wait(&mut app,&c);
        app.act(crate::Action::FocusSecond);frame(&mut app,&c,vec![]);assert!(app.language.peek.is_none());
        assert!(zone::active(&c,left,before.instance,before.epoch).is_none());assert_eq!(app.active_input_selection(&c,false),(expected,expected+1));
        assert_eq!(app.tabs[0].model.doc.revision(),original);assert_eq!(std::fs::read_to_string(path).unwrap(),SOURCE);app.language.stop();
    }
    #[test]
    #[ignore="opt-in synthetic native language server and real large-file viewport"]
    fn actual_virtual_peek_uses_clipped_overlay_without_moving_the_caret_or_mutating_the_file(){
        let text=format!("{SOURCE}{}","other row\n".repeat(8000));let (_tmp,path,c,mut app)=prepare(&text);
        assert!(app.tabs[0].model.is_virtualized());share(&mut app);frame(&mut app,&c,chord());let scene=wait(&mut app,&c);
        assert!(scene.band.is_none());let f=app.language.peek.as_ref().unwrap();assert!(f.virtualized&&f.rect.is_some());
        assert!(scene.matches.iter().any(|s|s=="value"));assert_eq!(app.active_input_selection(&c,false),(0,0));
        frame(&mut app,&c,key(egui::Key::ArrowDown,egui::Modifiers::NONE));let scene=frame(&mut app,&c,vec![]);
        assert!(scene.matches.iter().any(|s|s=="🦀"));frame(&mut app,&c,key(egui::Key::Escape,egui::Modifiers::NONE));
        assert!(app.language.peek.is_none());assert_eq!(app.active_input_selection(&c,false),(0,0));
        assert_eq!(std::fs::read_to_string(path).unwrap(),text);app.language.stop();
    }
    fn references_key()->Vec<egui::Event>{key(egui::Key::F12,egui::Modifiers::SHIFT)}
    fn explicit_references(app:&mut App,c:&egui::Context){
        frame(app,c,key(egui::Key::F1,egui::Modifiers::NONE));assert!(app.palette.is_some());
        frame(app,c,vec![egui::Event::Text("Peek References".into())]);assert!(app.query.contains("Peek References"));
        frame(app,c,key(egui::Key::Enter,egui::Modifiers::NONE));assert!(app.palette.is_none());
    }
    #[test]
    #[ignore="real native references query, grouped editor, palette and compact follow-up"]
    fn actual_peek_references_palette_preserves_pair_and_shift_f12_jumps_only_to_verified_sole_use(){
        let text=SOURCE.replace("peek-point","refs-pair");let (_tmp,path,c,mut app)=prepare(&text);app.panel=false;
        frame(&mut app,&c,references_key());assert!(!app.panel&&app.language.pending_query.is_none()&&app.language.peek.is_none());
        share(&mut app);app.act(crate::Action::SplitEditor);frame(&mut app,&c,vec![]);let right=app.focused_editor_widget().unwrap();
        // Switch between views of the *same* document and identical caret
        // after a compact request was sent but before its next poll/paint.
        frame(&mut app,&c,references_key());let until=Instant::now()+Duration::from_secs(6);
        while app.language.peek.as_ref().is_none_or(|f|f.pair.is_none()){
            frame(&mut app,&c,vec![]);assert!(Instant::now()<until,"no scoped compaction pending: {}",app.status);
            std::thread::sleep(Duration::from_millis(2));
        }
        app.act(crate::Action::FocusFirst);frame(&mut app,&c,vec![]);
        assert!(app.language.peek.is_none()&&app.language.pending_query.is_none());
        assert_eq!(app.active_input_selection(&c,false),(0,0));app.act(crate::Action::FocusSecond);frame(&mut app,&c,vec![]);
        assert_eq!(app.active_input_selection(&c,false),(0,0));
        explicit_references(&mut app,&c);let scene=wait_title(&mut app,&c,"peek.rs  ·  References 1/2");
        assert!(scene.band.is_some()&&!app.panel);assert_eq!(app.language.peek.as_ref().unwrap().req.widget,right);assert!(scene.matches.iter().any(|s|s=="value"));
        assert_eq!(app.active_input_selection(&c,false),(0,0));frame(&mut app,&c,key(egui::Key::Escape,egui::Modifiers::NONE));
        frame(&mut app,&c,vec![]);assert_eq!(app.active_input_selection(&c,false),(0,0));assert!(app.language.peek.is_none());
        frame(&mut app,&c,references_key());let end=Instant::now()+Duration::from_secs(6);let n=text[..text.find('🦀').unwrap()].chars().count();
        loop{
            let scene=frame(&mut app,&c,vec![]);assert!(scene.band.is_none(),"a compact pair should jump directly without flashing the chooser");
            if app.active_input_selection(&c,false)==(n,n+1){break;}
            assert!(Instant::now()<end,"no compact direct match: {} / {}",app.status,app.language.status);std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!app.panel&&app.language.peek.is_none());app.act(crate::Action::FocusFirst);frame(&mut app,&c,vec![]);
        assert_eq!(app.active_input_selection(&c,false),(0,0));assert_eq!(std::fs::read_to_string(path).unwrap(),text);app.language.stop();
    }
    #[test]
    #[ignore="real incomplete, altered and external reference replies never navigate silently"]
    fn actual_shift_f12_falls_back_to_original_pair_or_reports_empty_without_opening_panel(){
        for (prefix,hidden) in [("refs-fallback",false),("refs-mixed",true)]{
            let text=SOURCE.replace("peek-point",prefix);let (_tmp,path,c,mut app)=prepare(&text);share(&mut app);app.panel=false;
            frame(&mut app,&c,references_key());let scene=wait_title(&mut app,&c,"peek.rs  ·  References 1/2");
            assert_eq!(scene.labels.iter().any(|s|s.contains("incomplete")),hidden);assert!(scene.band.is_some()&&!app.panel);
            assert!(scene.matches.iter().any(|s|s=="value"));assert_eq!(app.active_input_selection(&c,false),(0,0));
            frame(&mut app,&c,key(egui::Key::ArrowDown,egui::Modifiers::NONE));assert!(frame(&mut app,&c,vec![]).matches.iter().any(|s|s=="🦀"));
            frame(&mut app,&c,key(egui::Key::Escape,egui::Modifiers::NONE));frame(&mut app,&c,vec![]);
            assert_eq!(app.active_input_selection(&c,false),(0,0));assert_eq!(std::fs::read_to_string(path).unwrap(),text);app.language.stop();
        }
        for (prefix,status) in [("refs-external","external targets were not opened"),("refs-empty","No reference to preview")]{
            let text=SOURCE.replace("peek-point",prefix);let (_tmp,path,c,mut app)=prepare(&text);share(&mut app);app.panel=false;
            frame(&mut app,&c,references_key());let end=Instant::now()+Duration::from_secs(6);
            while !app.status.contains(status){frame(&mut app,&c,vec![]);assert!(Instant::now()<end,"{} / {}",app.status,app.language.status);std::thread::sleep(Duration::from_millis(2));}
            assert_eq!(app.tabs.len(),1);assert!(app.language.peek.is_none()&&!app.panel);assert_eq!(app.active_input_selection(&c,false),(0,0));
            assert_eq!(std::fs::read_to_string(path).unwrap(),text);app.language.stop();
        }
    }

    #[test]
    #[ignore="real large references list with virtualized row reveal and wrapping"]
    fn actual_reference_arrow_wrap_reveals_previously_unmaterialized_last_row(){
        let mut text=String::from("refs-many\n");for i in 0..40{text.push_str(&format!("use item{i:02};\n"));}
        let (_tmp,path,c,mut app)=prepare(&text);share(&mut app);app.panel=false;
        frame(&mut app,&c,references_key());let scene=wait_title(&mut app,&c,"peek.rs  ·  References 1/40");
        assert!(scene.tree.iter().any(|x|x=="use item00;"));assert!(!scene.tree.iter().any(|x|x=="use item39;"));
        frame(&mut app,&c,key(egui::Key::ArrowUp,egui::Modifiers::NONE));let scene=frame(&mut app,&c,vec![]);
        assert!(scene.tree.iter().any(|x|x=="use item39;"));assert!(scene.matches.iter().any(|x|x=="item39"));
        frame(&mut app,&c,key(egui::Key::ArrowDown,egui::Modifiers::NONE));let scene=frame(&mut app,&c,vec![]);
        assert!(scene.tree.iter().any(|x|x=="use item00;"));assert!(scene.matches.iter().any(|x|x=="item00"));
        assert_eq!(app.active_input_selection(&c,false),(0,0));assert!(!app.panel);assert_eq!(std::fs::read_to_string(path).unwrap(),text);app.language.stop();
    }

    #[test]
    #[ignore="real full-window F12 and same-document approved location receipt"]
    fn actual_go_to_definition_never_opens_bottom_panel_and_selects_only_the_verified_target(){
        let (_tmp,path,c,mut app)=prepare("a😀b");app.panel=false;
        frame(&mut app,&c,key(egui::Key::F12,egui::Modifiers::NONE));
        assert!(app.language.shared.is_none()&&app.language.peek.is_none()&&!app.panel);
        share(&mut app);frame(&mut app,&c,key(egui::Key::F12,egui::Modifiers::NONE));
        let until=Instant::now()+Duration::from_secs(6);
        loop{let scene=frame(&mut app,&c,vec![]);assert!(scene.band.is_none());
            if app.active_input_selection(&c,false)==(1,2){break;}
            assert!(Instant::now()<until,"{}",app.status);std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.language.peek.is_none()&&!app.panel);assert_eq!(std::fs::read_to_string(path).unwrap(),"a😀b");app.language.stop();
    }

}
