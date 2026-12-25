//! Fixed 22px resource/marker tree from Code-OSS markersTreeViewer.ts and
//! media/markers.css. Visible data is already bounded, validated and cached;
//! only on-screen rows get a label, galley, tooltip or interactive response.
use super::*;
use crate::{chrome,theme_ui::PaintPalette,workbench_icons as icons};
use egui::{Align2,Color32 as C,FontId,Pos2,Rect,Vec2};
use std::collections::BTreeSet;

const ROW:f32=22.;
fn focus_id()->egui::Id{egui::Id::new("fe-problems-native-tree-focus")}
#[derive(Clone,PartialEq,Eq)]
enum Key{Resource(PathBuf),Marker(PathBuf,i32,fe_problems::ProblemId)}
#[derive(Default)]
pub(super) struct State{
    collapsed:BTreeSet<PathBuf>,
    selected:Option<Key>,
}
#[derive(Clone,Copy)]
struct Span{group:usize,start:usize,end:usize}
fn spans(groups:&[FileGroup],collapsed:&BTreeSet<PathBuf>)->Vec<Span>{
    let mut off=0;groups.iter().enumerate().map(|(group,g)|{
        let start=off;off+=1+if collapsed.contains(&g.relative){0}else{g.problems.len()};Span{group,start,end:off}
    }).collect()
}
fn row_at(map:&[Span],at:usize)->Option<(usize,Option<usize>)>{
    let s=map.get(map.partition_point(|s|s.end<=at))?;
    Some((s.group,at.checked_sub(s.start+1)))
}
fn key(groups:&[FileGroup],g:usize,m:Option<usize>)->Key{
    let group=&groups[g];match m{
        Some(i)=>Key::Marker(group.relative.clone(),group.scope.version(),group.problems[i].id),
        None=>Key::Resource(group.relative.clone()),
    }
}
fn selected_at(selected:&Key,groups:&[FileGroup],map:&[Span])->Option<usize>{
    // Only consulted on a key event, not when painting steady-state frames.
    for s in map{let g=&groups[s.group];match selected{
        Key::Resource(path) if path==&g.relative=>return Some(s.start),
        Key::Marker(path,v,id) if path==&g.relative && *v==g.scope.version() && s.end>s.start+1=>{
            return g.problems.iter().position(|r|r.id==*id).map(|i|s.start+1+i);
        },_=>{}
    }}None
}
fn tone(s:Severity,p:PaintPalette)->(&'static str,C){
    match s{Severity::Error=>("error",p.error),Severity::Warning=>("warning",p.warning),
        Severity::Info=>("info",p.link),Severity::Hint|Severity::Unknown=>("info",p.dim)}
}
fn rich_icon(name:&str,p:PaintPalette)->egui::RichText{
    egui::RichText::new(icons::glyph(name).unwrap_or('?').to_string()).font(FontId::new(16.,icons::family())).color(p.icon)
}
impl State{
    pub(super) fn controls(&mut self,ui:&mut egui::Ui,p:PaintPalette,filter:&mut String,severities:&mut SeverityMask,sort:&mut SortOrder){
        ui.horizontal(|ui|{
            let w=(ui.available_width()-66.).clamp(26.,360.);
            ui.scope(|ui|{
                ui.visuals_mut().extreme_bg_color=p.quick.input;
                ui.add_sized([w,23.],egui::TextEdit::singleline(filter).hint_text("Filter (e.g. text, @source:rustc)").desired_width(w).text_color(p.quick.input_fg)
                    .font(FontId::proportional(13.)));
            });
            ui.menu_button(rich_icon("filter",p),|ui|{
                ui.label("Show");ui.checkbox(&mut severities.errors,"Errors");ui.checkbox(&mut severities.warnings,"Warnings");
                ui.checkbox(&mut severities.infos,"Information");ui.checkbox(&mut severities.hints,"Hints");ui.checkbox(&mut severities.unknown,"Unknown");
                ui.separator();ui.label("Sort By");ui.radio_value(sort,SortOrder::Severity,"Severity");ui.radio_value(sort,SortOrder::Position,"Position");
            }).response.on_hover_text("Filter Problems and choose sort order");
            if ui.add(egui::Button::new(rich_icon("collapse-all",p)).frame(false)).on_hover_text("Collapse All").clicked(){
                // Filled after applying the user's filter, once the visible
                // group paths are known; never infer or open any filesystem path.
                ui.ctx().data_mut(|d|d.insert_temp(focus_id().with("collapse"),true));
            }
        });
        if filter.len()>1024{let mut end=1024;while !filter.is_char_boundary(end){end-=1;}filter.truncate(end);}
    }
    fn toggle(&mut self,path:&Path){if !self.collapsed.remove(path){self.collapsed.insert(path.to_owned());}}
    pub(super) fn show(&mut self,ui:&mut egui::Ui,p:PaintPalette,groups:&[FileGroup])->Option<(usize,usize)>{
        let id=focus_id();
        if ui.ctx().data_mut(|d|d.remove_temp::<bool>(id.with("collapse")))==Some(true){
            self.collapsed.extend(groups.iter().map(|g|g.relative.clone()));
            self.selected=None;
        }
        let tree=ui.available_rect_before_wrap();
        ui.interact(tree,id,egui::Sense::focusable_noninteractive());
        let focused=ui.memory(|m|m.has_focus(id));
        if focused{ui.memory_mut(|m|m.set_focus_lock_filter(id,egui::EventFilter{vertical_arrows:true,horizontal_arrows:true,..Default::default()}));}
        let mut map=spans(groups,&self.collapsed);let mut action=None;let mut reveal=None;
        if focused{
            let keys=[egui::Key::ArrowDown,egui::Key::ArrowUp,egui::Key::Home,egui::Key::End,egui::Key::ArrowLeft,egui::Key::ArrowRight,egui::Key::Enter,egui::Key::Space];
            for k in keys{
                if !ui.input_mut(|i|i.consume_key(egui::Modifiers::NONE,k)){continue;}
                let n=map.last().map_or(0,|s|s.end);if n==0{break;}
                let pos=self.selected.as_ref().and_then(|s|selected_at(s,groups,&map));let mut at=pos.unwrap_or(0);
                let Some((g,m))=row_at(&map,at)else{continue;};
                match k{
                    egui::Key::ArrowDown if pos.is_some()=>at=(at+1).min(n-1),
                    egui::Key::ArrowUp=>at=at.saturating_sub(1),
                    egui::Key::Home=>at=0,egui::Key::End=>at=n-1,
                    egui::Key::ArrowLeft if m.is_some()=>at=map[g].start,
                    egui::Key::ArrowLeft=>{self.collapsed.insert(groups[g].relative.clone());},
                    egui::Key::ArrowRight if m.is_none()=>{if !self.collapsed.remove(&groups[g].relative)&&!groups[g].problems.is_empty(){at+=1;}},
                    egui::Key::Enter|egui::Key::Space if m.is_none()=>self.toggle(&groups[g].relative),
                    egui::Key::Enter=>action=m.map(|i|(g,i)),_=>{}
                }
                map=spans(groups,&self.collapsed);
                if let Some((g,m))=row_at(&map,at){self.selected=Some(key(groups,g,m));reveal=Some(at);}
            }
        }
        let count=map.last().map_or(0,|s|s.end);
        ui.scope(|ui|{
            ui.spacing_mut().item_spacing=Vec2::ZERO;
            let mut scroll=egui::ScrollArea::vertical().id_salt("fe-native-problems-rows").auto_shrink([false,false]);
            if let Some(at)=reveal{
                let fit=(tree.height()/ROW).floor().max(1.) as usize;
                scroll=scroll.vertical_scroll_offset(at.saturating_sub(fit-1) as f32*ROW);
            }
            scroll.show_rows(ui,ROW,count,|ui,range|{
                for at in range{
                    let Some((g,m))=row_at(&map,at)else{continue;};
                    let group=&groups[g];let (r,response)=ui.allocate_exact_size(Vec2::new(ui.available_width(),ROW),egui::Sense::click());
                    let is_selected=match (self.selected.as_ref(),m){
                        (Some(Key::Resource(path)),None)=>path==&group.relative,
                        (Some(Key::Marker(path,v,id)),Some(i))=>path==&group.relative&&*v==group.scope.version()&&*id==group.problems[i].id,
                        _=>false,
                    };
                    if is_selected{ui.painter().rect_filled(r,0.,p.list_row_over(p.panel,focused));}
                    else if response.hovered(){ui.painter().rect_filled(r,0.,p.hover_over(p.panel));}
                    if is_selected && focused{ui.painter().rect_stroke(r,0.,egui::Stroke::new(1.,p.focus_over(p.panel)));}
                    let fg=if is_selected&&focused{p.list_active_fg}else{p.fg};
                    let text=if let Some(i)=m{
                        let item=&group.problems[i];let (symbol,color)=tone(item.severity,p);
                        icons::paint(ui,Pos2::new(r.left()+37.,r.center().y),symbol,16.,color);
                        let mut detail=String::new();if let Some(source)=&item.source{detail.push_str(source);}
                        if let Some(code)=&item.code{detail.push('(');detail.push_str(code);detail.push(')');}
                        if !detail.is_empty(){detail.push(' ');}
                        detail.push_str(&format!("[Ln {}, Col {}]",item.line,item.column));
                        let first=item.message.lines().next().unwrap_or("");
                        text_row(ui,r,49.,first,&detail,fg,p.dim);
                        &item.message
                    }else{
                        let name=group.relative.file_name().and_then(|s|s.to_str()).unwrap_or("File");
                        icons::paint(ui,Pos2::new(r.left()+9.,r.center().y),if self.collapsed.contains(&group.relative){"chevron-right"}else{"chevron-down"},16.,p.icon);
                        chrome::seti::paint(ui,Pos2::new(r.left()+27.,r.center().y),name,p);
                        let count=group.problems.len().to_string();let font=FontId::proportional(11.);
                        let size=ui.fonts(|f|f.layout_no_wrap(count.clone(),font.clone(),p.badge_fg).size().x)+9.;
                        let badge=Rect::from_center_size(Pos2::new(r.right()-size/2.-6.,r.center().y),Vec2::new(size.max(16.),16.));
                        ui.painter().rect_filled(badge,8.,p.badge_bg);ui.painter().text(badge.center(),Align2::CENTER_CENTER,count,font,p.badge_fg);
                        let short=Rect::from_min_max(r.min,Pos2::new((badge.left()-5.).max(r.left()),r.bottom()));
                        text_row(ui,short,40.,name,group.relative.parent().and_then(|p|p.to_str()).unwrap_or(""),fg,p.dim);
                        ""
                    };
                    let click=response.clicked();
                    if !text.is_empty(){response.on_hover_text(text);}
                    if click{
                        ui.memory_mut(|mem|mem.request_focus(id));self.selected=Some(key(groups,g,m));
                        if let Some(i)=m{action=Some((g,i));}else{self.toggle(&group.relative);}
                    }
                }
            });
        });
        action
    }
}
fn text_row(ui:&egui::Ui,r:Rect,indent:f32,label:&str,detail:&str,fg:C,dim:C){
    let start=r.left()+indent;if start>=r.right(){return;}
    let font=FontId::proportional(13.);
    let mut job=egui::text::LayoutJob::default();job.wrap.max_width=(r.right()-start-3.).max(1.);
    job.wrap.max_rows=1;job.wrap.break_anywhere=true;job.wrap.overflow_character=Some('…');
    job.append(label,0.,egui::TextFormat::simple(font.clone(),fg));
    if !detail.is_empty(){job.append(detail,8.,egui::TextFormat::simple(FontId::proportional(12.),dim));}
    let galley=ui.fonts(|f|f.layout_job(job));let y=r.center().y-galley.size().y/2.;
    ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).galley(Pos2::new(start,y),galley,fg);
}

#[cfg(test)]
mod tests{
    use super::*;
    use fe_lsp::{DiagnosticCode,Position,Range};
    #[test]
    fn native_resource_marker_rows_pointer_keyboard_collapse_filter_and_unicode_navigation(){
        let path=Path::new("/workspace/src/demo.rs");let uri="file:///workspace/src/demo.rs";
        let doc=Document::from("a😀b");let mut panel=ProblemsPanel::default();
        panel.set_workspace(Some(Path::new("/workspace")));panel.track_shared(path,uri,1,&doc);
        let pos=|character|Position{line:0,character};
        let mut diagnostic=Diagnostic{range:Range{start:pos(1),end:pos(3)},severity:Some(1),message:"Unexpected emoji".into(),source:Some("rustc".into()),code:Some(DiagnosticCode::String("E1".into()))};
        let mut records=vec![diagnostic.clone()];diagnostic.severity=Some(2);diagnostic.message="Later warning".into();records.push(diagnostic);
        panel.accepted_diagnostics(path,uri,Some(1),&records,&doc);
        let ctx=egui::Context::default();chrome::font_setup(&ctx);
        let paint=|panel:&mut ProblemsPanel,events:Vec<egui::Event>,active:&Path|{
            let mut change=None;
            let output=ctx.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(550.,230.))),..Default::default()},|c|{
                egui::CentralPanel::default().show(c,|ui|{change=panel.show(ui,Some((active,&doc)));});
            });
            let mut labels=Vec::new();
            for s in output.shapes{
                if let egui::Shape::Text(t)=s.shape{labels.push((t.galley.job.text.clone(),t.pos));}
            } (change,labels)
        };
        let press=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let key=|key|[true,false].map(|pressed|egui::Event::Key{key,physical_key:None,pressed,repeat:false,modifiers:egui::Modifiers::NONE}).to_vec();
        let (_,labels)=paint(&mut panel,vec![],path);
        let at=|prefix:&str|labels.iter().find(|(s,_)|s.starts_with(prefix)).unwrap().1+Vec2::new(2.,3.);
        let file=at("demo.rs");let err=at("Unexpected emoji");let warn=at("Later warning");
        assert!((warn.y-err.y-ROW).abs()<1.);
        assert!(labels.iter().any(|(s,_)|s.contains("rustc(E1) [Ln 1, Col 2]")));
        paint(&mut panel,vec![egui::Event::PointerMoved(err),press(err,true)],path);
        let (nav,_)=paint(&mut panel,vec![press(err,false)],path);assert_eq!(nav,Some(1..5));
        let (nav,_)=paint(&mut panel,key(egui::Key::Enter),Path::new("/workspace/sibling.rs"));
        assert!(nav.is_none());
        // Clear the explicit refusal status for the remainder of the geometry
        // check; a status row otherwise legitimately moves the tree downward.
        panel.status.clear();paint(&mut panel,vec![],path);
        paint(&mut panel,vec![egui::Event::PointerMoved(file),press(file,true)],path);
        paint(&mut panel,vec![press(file,false)],path);
        let (_,labels)=paint(&mut panel,vec![],path);
        assert!(!labels.iter().any(|(s,_)|s.starts_with("Unexpected emoji")));
        paint(&mut panel,key(egui::Key::ArrowRight),path);
        paint(&mut panel,key(egui::Key::ArrowDown),path);
        assert_eq!(paint(&mut panel,key(egui::Key::Enter),path).0,Some(1..5));
        panel.severities.errors=false;panel.filter="@source:rustc".into();
        let (_,labels)=paint(&mut panel,vec![],path);
        assert!(labels.iter().any(|(s,_)|s.starts_with("Later warning")));assert!(!labels.iter().any(|(s,_)|s.starts_with("Unexpected emoji")));
    }
}
