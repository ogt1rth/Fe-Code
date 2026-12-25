//! Default connected Fit tabs, translated from the licensed RSCode Rust UI
//! at dafea1fcdf7d9282d90fbd74d361bcbfd6827402:
//! native/crates/app/src/workbench/editor_view.rs:74,722-727,758-792,
//! 805-831,862-883,917-930 and editor_view/tab_scroll.rs:18-65,67-99.
//! Apache-2.0: docs/parity/rscode-reference/{LICENSE,NOTICE}.txt.
//! Codicon glyph IDs from pinned MIT Code-OSS (see assets/codicons/NOTICE.md).
//! Adapted to egui's measured rectangles and actual Fe copy/view identities.
//! No sticky, wrapped-row or preview semantics are implied by this painter.
use crate::theme_ui::PaintPalette;
use eframe::egui::{self, pos2, vec2, Align2, FontId, Pos2, Rect, Response, Ui};
use std::sync::Arc;

pub(super) const STRIP_HEIGHT: f32 = 32.;
pub(super) const SHOULDER_RADIUS: f32 = 7.;
const FIT_MAX: f32 = 400.;
const ICON_LEFT: f32 = 6.;
const ICON_WIDTH: f32 = 16.;
const LABEL_START: f32 = ICON_LEFT + ICON_WIDTH + 6.;
const LABEL_TRAILING: f32 = 30.5;
const CONTENT_TOP: f32 = 3.5;
const CONTENT_HEIGHT: f32 = 24.;
const CLOSE_SIZE: f32 = 20.;
const CLOSE_TOP: f32 = 5.5;
const CLOSE_RIGHT: f32 = 6.5;
const CLOSE_SMALL: char = '\u{ecee}';
const DIRTY_DOT: char = '\u{ea71}';

/// Source modern Fit has no minimum slot width: ordinary measured text plus
/// its real decorations, capped at 400 or the client after connected shoulders.
/// Fe has no fixed sticky reserve in this first unwrapped port.
pub(super) fn fit_width(text_width:f32,client_width:f32)->f32 {
    let cap=(client_width-2.*SHOULDER_RADIUS).clamp(0.,FIT_MAX);
    (LABEL_START+text_width.max(0.)+LABEL_TRAILING).min(cap)
}

#[derive(Clone,Copy,Debug,PartialEq)]
pub(super) struct TabRects {
    pub(super) body: Rect,
    pub(super) icon: Option<Pos2>,
    pub(super) label: Option<Rect>,
    pub(super) close: Option<Rect>,
}
pub(super) fn tab_rects(slot:Rect)->TabRects{
    let close_rect=Rect::from_min_size(pos2(slot.right()-CLOSE_RIGHT-CLOSE_SIZE,slot.top()+CLOSE_TOP),vec2(CLOSE_SIZE,CLOSE_SIZE));
    let close=slot.contains_rect(close_rect).then_some(close_rect);
    // The outer tab is selectable even above/below/beside the close
    // action. Only that precise clipped action rectangle is excluded.
    let body=slot;
    let content_end=(slot.right()-LABEL_TRAILING).min(close.map_or(slot.right(),|r|r.left()));
    let label=Rect::from_min_max(pos2(slot.left()+LABEL_START,slot.top()+CONTENT_TOP),pos2(content_end,slot.top()+CONTENT_TOP+CONTENT_HEIGHT));
    let icon=(slot.left()+ICON_LEFT+ICON_WIDTH<=content_end).then(||pos2(slot.left()+ICON_LEFT+ICON_WIDTH/2.,slot.top()+CONTENT_TOP+CONTENT_HEIGHT/2.));
    TabRects{body,icon,label:label.is_positive().then_some(label),close}
}
/// Rects are half-open, matching the native grouped drop/press routing.
fn exact_contains(rect:Rect,point:Pos2)->bool{
    rect.is_positive()&&point.x>=rect.left()&&point.x<rect.right()&&point.y>=rect.top()&&point.y<rect.bottom()
}
pub(super) fn body_contains(hit:Rect,close:Option<Rect>,point:Pos2)->bool{
    exact_contains(hit,point)&&!close.is_some_and(|r|exact_contains(r,point))
}

/// Egui registers the close as the later, topmost click widget. The
/// body may still have a drag response beneath it; and nearest-widget
/// assistance can report a click just outside a very thin clipped action.
/// Confirm the actual current interaction point against the disjoint hit
/// sets, while preserving focused keyboard/accessibility actions (no point).
pub(super) fn accepts_body_click(action:&Response,hit:Rect,close:Option<Rect>)->bool{
    hit.is_positive()&&action.interact_pointer_pos().is_none_or(|p|body_contains(hit,close,p))
}
pub(super) fn accepts_close_click(action:&Response,hit:Rect)->bool{
    hit.is_positive()&&action.interact_pointer_pos().is_none_or(|p|exact_contains(hit,p))
}
pub(super) fn show_connected_fill(slot:Rect,client:Rect)->bool{
    // connectedTabClipping.ts hides a visible fill narrower than a shoulder.
    slot.left().max(client.left())+SHOULDER_RADIUS<slot.right().min(client.right())
}

/// Exact source active/hovered/dirty action keeps its slot, with close-small
/// replacing the dirty dot only when hovering/focusing the action itself.
/// Existing bundled Codicon font's Unicode cmap contains both IDs.
pub(super) fn paint_close(
    ui:&Ui,rect:Rect,action:&Response,palette:PaintPalette,active:bool,hovered:bool,dirty:bool,
){
    if !(active||hovered||dirty||action.has_focus()){return;}
    let paint=ui.painter().with_clip_rect(rect);
    let over=action.hovered()||action.has_focus();
    if over{paint.rect_filled(rect,4.,palette.hover_over(if active{palette.active_tab}else{palette.tab}));}
    let glyph=if dirty&&!over {DIRTY_DOT}else{CLOSE_SMALL};
    let color=if active{palette.active_tab_fg}else{palette.inactive_tab_fg};
    paint.text(rect.center(),Align2::CENTER_CENTER,glyph,FontId::new(16.,crate::workbench_icons::family()),color);
    if action.has_focus(){paint.rect_stroke(rect,4.,egui::Stroke::new(1.,palette.focus_over(palette.tab)));}
}

/// RSCode keeps the original full filename for accessible name, but paints
/// an ellipsis when a measured label is too wide. Fe similarly uses the
/// same actual font metrics for the unclipped width and truncated paint.
pub(super) fn paint_label(ui:&Ui,rect:Rect,name:&str,gal:Arc<egui::Galley>,foreground:egui::Color32){
    let painter=ui.painter().with_clip_rect(rect);
    let painted=if gal.size().x>rect.width(){
        let mut job=egui::text::LayoutJob::simple_singleline(name.to_owned(),FontId::proportional(13.),foreground);
        job.wrap=egui::text::TextWrapping::truncate_at_width(rect.width());
        painter.layout_job(job)
    }else{gal};
    painter.galley(pos2(rect.left(),rect.center().y-painted.size().y/2.),painted,foreground);
}
/// Tab tooltips are paint-only. Egui 0.29's built-in on_hover_text creates
/// an interactive Tooltip Area even with Sense::hover; its layer can own
/// the next tab press (including after the tooltip has visually moved).
/// A dedicated Painter registers neither an Area nor widgets, so neither
/// native layer ownership nor Egui drag/click hit testing sees an overlay.
pub(super) fn paint_tooltip(ui:&Ui,action:&Response,hit:Rect,excluded:Option<Rect>,text:&str,palette:PaintPalette){
    let ctx=ui.ctx();
    let (pointer,down,idle)=ui.input(|i|(i.pointer.hover_pos(),i.pointer.any_down(),i.pointer.time_since_last_movement()));
    if down||!action.hovered()||!pointer.is_some_and(|p|body_contains(hit,excluded,p)&&ctx.layer_id_at(p)==Some(ui.layer_id())){return;}
    let delay=ctx.style().interaction.tooltip_delay;
    if idle<delay{
        ctx.request_repaint_after_secs(delay-idle);
        return;
    }
    let screen=ctx.screen_rect().shrink(4.);
    if screen.width()<24.||screen.height()<20.{return;}
    let painter=ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip,egui::Id::new("fe.tab.tooltip.paint")));
    let max_width=ctx.style().spacing.tooltip_width.min(screen.width()-12.).max(1.);
    // Filesystem names fit this budget. An imported extension title may be
    // longer: cap only the paint, not the accessible full tab name.
    let mut chars=text.chars();
    let mut label:String=chars.by_ref().take(512).collect();
    if chars.next().is_some(){label.push('…');}
    let galley=painter.layout(display_name(&label),FontId::proportional(12.),palette.fg,max_width);
    let size=galley.size()+vec2(12.,8.);
    let x=hit.left().clamp(screen.left(),(screen.right()-size.x).max(screen.left()));
    let y=if hit.bottom()+4.+size.y<=screen.bottom(){hit.bottom()+4.}else{(hit.top()-4.-size.y).max(screen.top())};
    let rect=Rect::from_min_size(pos2(x,y),size);
    let painter=painter.with_clip_rect(screen);
    painter.rect_filled(rect,4.,palette.widget);
    painter.rect_stroke(rect,4.,egui::Stroke::new(1.,palette.control_edge));
    painter.galley(rect.min+vec2(6.,4.),galley,palette.fg);
}

pub(super) fn label_clipped(rects:TabRects,hit:Rect,measured:f32)->bool{
    measured>0.&&rects.label.is_none_or(|label|measured>label.intersect(hit).width().max(0.)+0.01)
}

pub(super) fn display_name(name:&str)->String{
    name.replace("\r\n","⏎").replace(['\r','\n'],"⏎")
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct RevealStamp {
    view:u64,
    client:u32,
    slot:u32,
    preceding:u32,
}
const REVEAL_KEY:&str="fe.tab.reveal";
pub(super) fn reveal(ui:&Ui,group:u64,view:u64,client:Rect,slot:Rect,preceding:f32,last:&mut Option<u64>){
    let key=egui::Id::new((REVEAL_KEY,group));
    let stamp=RevealStamp{view,client:client.width().to_bits(),slot:slot.width().to_bits(),preceding:preceding.to_bits()};
    let previous=ui.ctx().data(|d|d.get_temp::<RevealStamp>(key));
    if *last!=Some(view)||previous!=Some(stamp){
        // Minimal nearest-edge scrolling; no recurring recentering on
        // ordinary edits, and retain a shoulder where content allows.
        ui.scroll_to_rect_animation(slot.expand2(vec2(SHOULDER_RADIUS,0.)),None,egui::style::ScrollAnimation::none());
        ui.ctx().data_mut(|d|d.insert_temp(key,stamp));
        *last=Some(view);
    }
}
pub(super) fn clear_reveal(ui:&Ui,group:u64){
    ui.ctx().data_mut(|d|d.remove::<RevealStamp>(egui::Id::new((REVEAL_KEY,group))));
}

#[cfg(test)]
#[derive(Clone,Debug)]
pub(super) struct ObservedTab {
    pub(super) target:Option<super::TabStripTarget>,
    pub(super) slot:Rect,
    pub(super) rects:TabRects,
    pub(super) measured:f32,
}
#[cfg(test)]
#[derive(Clone,Debug)]
pub(super) struct ObservedStrip {
    pub(super) strip:Rect,
    pub(super) client:Rect,
    pub(super) tabs:Vec<ObservedTab>,
    pub(super) split:Option<Rect>,
}
#[cfg(test)]
pub(super) fn observe(c:&egui::Context,group:u64,strip:ObservedStrip){
    c.data_mut(|d|d.insert_temp(egui::Id::new(("fe.tabs.actual_geometry",group)),strip));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action,App};
    fn at(c:&egui::Context,group:u64)->ObservedStrip{
        c.data(|d|d.get_temp(egui::Id::new(("fe.tabs.actual_geometry",group)))).expect("actual tab strip")
    }
    fn frame(app:&mut App,c:&egui::Context,width:f32,events:Vec<egui::Event>){
        let _=c.run(egui::RawInput{
            screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(width,710.))),
            events,..Default::default()
        },|ctx|app.draw(ctx));
    }
    fn settle(app:&mut App,c:&egui::Context,width:f32){
        for _ in 0..4{frame(app,c,width,vec![]);}
    }
    fn click(app:&mut App,c:&egui::Context,width:f32,at:Pos2){
        frame(app,c,width,vec![egui::Event::PointerMoved(at)]);
        for pressed in [true,false]{
            frame(app,c,width,vec![egui::Event::PointerButton{pos:at,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
        }
    }
    fn check_metrics(s:&ObservedStrip){
        assert!((s.strip.height()-32.).abs()<0.01);
        let max=(s.client.width()-14.).clamp(0.,400.);
        for tab in &s.tabs{
            let expected=(tab.measured+58.5).min(max);
            assert!((tab.slot.width()-expected).abs()<0.05,"actual tab {:?} vs {expected}",tab.slot);
            assert!((tab.slot.height()-32.).abs()<0.01);
            if let Some(close)=tab.rects.close {
                assert!((close.width()-20.).abs()<0.01 && (close.height()-20.).abs()<0.01);
                assert!((close.top()-tab.slot.top()-5.5).abs()<0.01);
                assert!((tab.slot.right()-close.right()-6.5).abs()<0.01);
                assert!(tab.rects.label.is_none_or(|label|label.right()<=close.left()));
                assert_eq!(tab.rects.body,tab.slot);
                assert!(!body_contains(tab.slot,Some(close),close.center()));
                assert!(body_contains(tab.slot,Some(close),pos2(close.center().x,close.top()-1.)));
                assert!(body_contains(tab.slot,Some(close),pos2(close.right()+1.,close.center().y)));
            }
        }
        if let Some(split)=s.split {assert!(split.left()>=s.client.right());}
    }
    #[test]
    fn measured_connected_metrics_and_bundled_glyphs(){
        assert_eq!(fit_width(12.,1000.),70.5);
        assert_eq!(fit_width(500.,1000.),400.);
        assert_eq!(fit_width(500.,100.),86.);
        assert!(!show_connected_fill(Rect::from_min_size(pos2(-20.,0.),vec2(24.,32.)),Rect::from_min_size(pos2(0.,0.),vec2(100.,32.))));
        let c=egui::Context::default();crate::chrome::font_setup(&c);
        let _=c.run(Default::default(),|ctx|{
            let font=FontId::new(16.,crate::workbench_icons::family());
            assert!(ctx.fonts(|f|f.has_glyph(&font,CLOSE_SMALL)&&f.has_glyph(&font,DIRTY_DOT)));
        });
    }
    #[test]
    fn actual_fit_tabs_reveal_at_resize_and_dirty_close_does_not_discard(){
        let dir=tempfile::tempdir().unwrap();
        let long=format!("{}.rs","long-filename-".repeat(14));
        let names=["a.rs","medium_filename_for_fit.rs",long.as_str()];
        for name in names {std::fs::write(dir.path().join(name),"fn main() {}\n").unwrap();}
        let c=egui::Context::default();
        let mut app=App::new(&c,Some(dir.path().to_owned()));
        app.side=false;
        for name in names {app.open(dir.path().join(name));}
        settle(&mut app,&c,1080.);
        let wide=at(&c,0);check_metrics(&wide);
        assert_eq!(wide.tabs.len(),3);
        assert!(wide.tabs[0].slot.width()<90.,"modern Fit does not force old minimum");
        assert!((wide.tabs[2].slot.width()-400.).abs()<0.05);
        assert_eq!(app.current,Some(2));
        for width in [480.,640.,1080.,1800.]{
            settle(&mut app,&c,width);
            let s=at(&c,0);check_metrics(&s);
            let last=s.tabs.last().unwrap();
            assert!(s.client.contains(last.slot.center()));
            assert!(s.client.contains(last.rects.close.unwrap().center()),"selected close remains visible after resize to {width}");
            assert_eq!(app.current,Some(2));
        }
        let selected=app.tabs[2].id;
        app.tabs[2].model.doc.replace_bytes(0..0,"// fixture edit\n").unwrap();
        app.tabs[2].model.sync_small_mirror();
        settle(&mut app,&c,1080.);
        let s=at(&c,0);check_metrics(&s);
        click(&mut app,&c,1080.,s.tabs[2].rects.close.unwrap().center());
        assert!(app.pending.is_some(),"dirty native close invokes existing exact discard review");
        assert_eq!(app.tabs.len(),3);
        assert_eq!(app.tabs[2].id,selected);
        assert!(app.tabs[2].model.doc.is_dirty());
    }
    #[test]
    fn actual_tab_padding_selects_but_inactive_close_does_not_activate(){
        let c=egui::Context::default();let mut app=App::new(&c,None);app.side=false;
        app.act(Action::New);app.act(Action::New);
        settle(&mut app,&c,1080.);
        let id=app.tabs[0].id;
        for point_kind in 0..3{
            app.focus_copy(1);
            settle(&mut app,&c,1080.);
            let s=at(&c,0);
            let first=&s.tabs[0];
            let close=first.rects.close.unwrap();
            let point=match point_kind{
                0=>pos2(close.right()+3.,close.center().y),
                1=>pos2(close.center().x,close.top()-2.),
                _=>pos2(close.center().x,close.bottom()+2.),
            };
            assert!(body_contains(first.slot.intersect(s.client),Some(close),point));
            click(&mut app,&c,1080.,point);
            assert_eq!(app.current,Some(0),"tab padding click {point_kind}");
            assert_eq!(app.tabs[0].id,id);assert_eq!(app.tabs.len(),2);
        }
        app.focus_copy(1);
        app.tabs[0].model.doc.replace_bytes(0..0,"dirty\n").unwrap();
        app.tabs[0].model.sync_small_mirror();
        settle(&mut app,&c,1080.);
        let close=at(&c,0).tabs[0].rects.close.unwrap().center();
        click(&mut app,&c,1080.,close);
        assert!(app.pending.is_some());
        assert_eq!(app.current,Some(1),"inactive close must not first activate");
        assert_eq!(app.tabs[0].id,id);assert_eq!(app.tabs[0].model.doc.to_string(),"dirty\n");
    }
    #[test]
    fn actual_partially_clipped_close_uses_only_visible_action_and_keeps_exact_target(){
        let c=egui::Context::default();let mut app=App::new(&c,None);app.side=false;
        for _ in 0..10{app.act(Action::New);}
        app.focus_copy(0);settle(&mut app,&c,1800.);
        // Measure the viewport overhead and select a real following tab
        // whose close is cut by the resized right client edge. No guessed
        // string widths or hard-coded tab x coordinates.
        let wide=at(&c,0);
        let overhead=1800.-wide.client.right();
        let (index,width)=wide.tabs.iter().enumerate().skip(1).find_map(|(i,tab)|{
            let width=tab.rects.close?.center().x+overhead;
            (480. ..=1000.).contains(&width).then_some((i,width))
        }).expect("real following tab can be partially clipped at supported width");
        let id=app.tabs[index].id;
        app.tabs[index].model.doc.replace_bytes(0..0,"dirty clipped\n").unwrap();
        app.tabs[index].model.sync_small_mirror();
        settle(&mut app,&c,width);
        let s=at(&c,0);let tab=&s.tabs[index];
        assert_eq!(tab.target.unwrap().copy_id,id);
        let close=tab.rects.close.unwrap();
        let visible=close.intersect(s.client);
        assert!(visible.is_positive()&&visible.width()<close.width(),"close must be partially clipped, not invented: {visible:?}");
        let body_point=pos2(visible.center().x,close.top()-2.);
        assert!(body_contains(tab.slot.intersect(s.client),Some(visible),body_point));
        // A narrow visible part of the action lane above the button still
        // belongs to the tab, not the nearest close affordance.
        click(&mut app,&c,width,body_point);
        assert_eq!(app.current,Some(index));assert!(app.pending.is_none());
        app.focus_copy(0);settle(&mut app,&c,width);
        let s=at(&c,0);
        let visible=s.tabs[index].rects.close.unwrap().intersect(s.client);
        assert!(visible.is_positive());
        click(&mut app,&c,width,visible.center());
        assert!(app.pending.is_some(),"visible part of exact close must open review");
        assert_eq!(app.current,Some(0));
        assert_eq!(app.tabs[index].id,id);assert_eq!(app.tabs[index].model.doc.to_string(),"dirty clipped\n");
    }
    #[test]
    fn actual_hovered_tab_filename_cannot_capture_pointer_or_prevent_native_drag(){
        for clipped in [false,true]{
            let dir=tempfile::tempdir().unwrap();
            let name=if clipped{format!("{}.rs","long-filename-".repeat(14))}else{"b.rs".to_owned()};
            let path=dir.path().join(&name);
            std::fs::write(&path,"fn main() {}\n").unwrap();
            let c=egui::Context::default();let mut app=App::new(&c,Some(dir.path().to_owned()));app.side=false;
            app.act(Action::New);
            app.split_working_view(fe_editor_groups::Direction::Down).unwrap();
            app.open(path);
            settle(&mut app,&c,1080.);
            c.style_mut(|style|style.interaction.tooltip_delay=0.);
            let groups=app.groups.as_ref().unwrap();
            let ids=groups.layout().groups();
            let view=groups.active_view().unwrap();
            let source=groups.handle(&app.tabs,view).unwrap();
            let bottom=at(&c,ids[1].get());
            let tab=bottom.tabs.iter().find(|t|t.target.is_some_and(|target|target.view==view.get())).unwrap();
            let hit=tab.slot.intersect(bottom.client);
            assert_eq!(label_clipped(tab.rects,hit,tab.measured),clipped);
            let from=pos2(hit.left()+12.,hit.center().y);
            frame(&mut app,&c,1080.,vec![egui::Event::PointerMoved(from)]);
            let _=c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1080.,710.))),..Default::default()},|ctx|app.draw(ctx));
            let out=c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1080.,710.))),..Default::default()},|ctx|app.draw(ctx));
            assert_ne!(c.layer_id_at(from).unwrap().order,egui::Order::Tooltip,"tooltip paint must not register an input layer");
            if clipped{
                assert!(out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t)
                    if t.galley.text()==name && (t.pos.x-hit.left()-6.).abs()<1. && (t.pos.y-hit.bottom()-8.).abs()<1.)),
                    "full clipped filename is actually painted in the inert tooltip");
            }
            let top=at(&c,ids[0].get());
            let to=pos2(top.client.center().x,(top.strip.bottom()+bottom.strip.top())/2.);
            frame(&mut app,&c,1080.,vec![egui::Event::PointerButton{pos:from,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE}]);
            frame(&mut app,&c,1080.,vec![egui::Event::PointerMoved(from+vec2(12.,0.))]);
            frame(&mut app,&c,1080.,vec![egui::Event::PointerMoved(to)]);
            frame(&mut app,&c,1080.,vec![egui::Event::PointerButton{pos:to,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE}]);
            settle(&mut app,&c,1080.);
            let groups=app.groups.as_ref().unwrap();
            let moved=groups.handle(&app.tabs,view).unwrap();
            assert_eq!(moved.group,ids[0],"hovered tab retains real native drag capture");
            assert_eq!(moved.document_id,source.document_id);assert_eq!(moved.working_copy,source.working_copy);
            assert!(groups.validate(&app.tabs));
        }
    }
    #[test]
    fn actual_extension_editor_tab_uses_same_fit_and_preserves_document(){
        let c=egui::Context::default();let mut app=App::new(&c,None);
        app.act(Action::New);
        settle(&mut app,&c,1080.);
        let copy=app.tabs[0].id;
        // This exact local fixture sets capture_only; it has no catalog
        // request, install, process or third-party account side effect.
        app.extensions.prepare_capture_detail();
        app.act(Action::Extensions);
        settle(&mut app,&c,1080.);
        assert!(app.extensions.editor_visible());
        let first=at(&c,0);check_metrics(&first);
        assert_eq!(first.tabs.len(),2);
        assert!(first.tabs[1].target.is_none());
        click(&mut app,&c,1080.,first.tabs[0].rects.body.center());
        assert!(!app.extensions.editor_visible()&&app.extensions.editor_open());
        settle(&mut app,&c,1080.);
        let return_tab=at(&c,0).tabs[1].rects.body.center();
        click(&mut app,&c,1080.,return_tab);
        assert!(app.extensions.editor_visible());
        settle(&mut app,&c,1080.);
        let close=at(&c,0).tabs[1].rects.close.unwrap().center();
        click(&mut app,&c,1080.,close);
        assert!(!app.extensions.editor_open());
        assert_eq!(app.tabs.len(),1);assert_eq!(app.tabs[0].id,copy);
        assert!(!app.tabs[0].model.doc.is_dirty());
    }
    #[test]
    fn actual_split_tabs_have_independent_view_targets_and_same_copy(){
        let c=egui::Context::default();let mut app=App::new(&c,None);app.side=false;
        app.act(Action::New);
        settle(&mut app,&c,1080.);
        app.act(Action::SplitEditor);
        settle(&mut app,&c,1080.);
        let group_ids=app.groups.as_ref().unwrap().layout().groups();
        assert_eq!(group_ids.len(),2);
        let left=at(&c,group_ids[0].get());let right=at(&c,group_ids[1].get());
        check_metrics(&left);check_metrics(&right);
        let l=left.tabs[0].target.unwrap();let r=right.tabs[0].target.unwrap();
        assert_ne!(l.view,r.view);assert_eq!(l.copy_id,r.copy_id);assert_eq!(app.tabs.len(),1);
        click(&mut app,&c,1080.,left.tabs[0].rects.body.center());
        assert_eq!(app.groups.as_ref().unwrap().active_group(),group_ids[0]);
        assert_eq!(app.tabs.len(),1);
    }
}
