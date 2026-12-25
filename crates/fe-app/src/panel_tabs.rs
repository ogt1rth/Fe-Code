//! Native panel-composite tabs following the pinned Code-OSS workbench.
//! Source: src/vs/workbench/contrib/modernUI/browser/media/{tabs,connectedPaneTabs}.css
//! and src/vs/workbench/browser/parts/{media/paneCompositePart.css,panel/panelActions.ts}
//! at 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d.
//! Connected caps, native panel position/maximize/restore and close actions.
use super::{panel_dock::{PanelAlignment,PanelDock,PanelPosition},theme_ui::PaintPalette,workbench_icons,PanelMode};
use eframe::egui::{self, Align2, FontId, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2};

const HEIGHT:f32=32.;
const TEXT_SIZE:f32=13.;
const HORIZONTAL_INSET:f32=16.;
const ACTION_WIDTH:f32=28.;
const OVERFLOW_WIDTH:f32=26.;
const TABS:[(PanelMode,&str);4]=[
    (PanelMode::Problems,"Problems"),
    (PanelMode::Output,"Output"),
    (PanelMode::Terminal,"Terminal"),
    (PanelMode::Debug,"Debug Console"),
];

#[cfg(test)]
fn show(ui:&mut Ui,current:&mut PanelMode,opened:&mut bool,p:PaintPalette)->Option<PanelMode>{
    draw(ui,current,opened,p,None)
}

/// Returns an explicit user activation even when the already selected tab
/// is clicked, or when selected from overflow. Merely drawing never returns it.
pub(super) fn show_with_dock(ui:&mut Ui,current:&mut PanelMode,opened:&mut bool,p:PaintPalette,dock:&mut PanelDock)->Option<PanelMode>{
    draw(ui,current,opened,p,Some(dock))
}

fn icon_action(ui:&mut Ui,rect:Rect,id:&str,icon:&str,tip:&str,p:PaintPalette)->egui::Response{
    let response=ui.interact(rect,ui.id().with(id),Sense::click()).on_hover_text(tip);
    response.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,true,tip));
    if response.hovered(){ui.painter().rect_filled(rect,4.,p.hover_over(p.tab_bar));}
    if response.has_focus(){ui.painter().rect_stroke(rect.shrink(1.),4.,Stroke::new(1.,p.focus_over(p.tab_bar)));}
    workbench_icons::paint(ui,rect.center(),icon,16.,p.icon);
    response
}
fn menu_item(ui:&mut Ui,p:PaintPalette,label:&str,selected:bool)->egui::Response{
    let (rect,response)=ui.allocate_exact_size(Vec2::new(ui.available_width(),22.),Sense::click());
    response.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,true,selected,label));
    if response.hovered()||response.has_focus(){ui.painter().rect_filled(rect,3.,p.hover_over(p.menu));}
    if selected{workbench_icons::paint(ui,Pos2::new(rect.left()+10.,rect.center().y),"check",14.,p.icon);}
    ui.painter().text(Pos2::new(rect.left()+23.,rect.center().y),Align2::LEFT_CENTER,label,FontId::proportional(13.),p.fg);
    response
}
fn popup<R>(ui:&mut Ui,id:egui::Id,anchor:&egui::Response,p:PaintPalette,needed_height:f32,body:impl FnOnce(&mut Ui)->R)->Option<R>{
    if anchor.clicked(){ui.memory_mut(|m|m.toggle_popup(id));}
    let above_or_below=if ui.ctx().screen_rect().bottom()-anchor.rect.bottom()<needed_height{
        egui::AboveOrBelow::Above
    }else{egui::AboveOrBelow::Below};
    ui.scope(|ui|{
        ui.visuals_mut().window_fill=p.menu;
        ui.visuals_mut().window_stroke=Stroke::new(1.,p.edge);
        egui::popup::popup_above_or_below_widget(ui,id,anchor,above_or_below,egui::PopupCloseBehavior::CloseOnClickOutside,|ui|{
            ui.set_min_width(155.);
            ui.spacing_mut().item_spacing.y=0.;
            body(ui)
        })
    }).inner
}
fn draw(ui:&mut Ui,current:&mut PanelMode,opened:&mut bool,p:PaintPalette,dock:Option<&mut PanelDock>)->Option<PanelMode>{
    let (bar,_)=ui.allocate_exact_size(Vec2::new(ui.available_width(),HEIGHT),Sense::hover());
    let painter=ui.painter_at(bar);
    painter.rect_filled(bar,Rounding{nw:7.,ne:7.,sw:0.,se:0.},p.tab_bar);
    let baseline=bar.bottom()-0.5;
    painter.line_segment([Pos2::new(bar.left(),baseline),Pos2::new(bar.right(),baseline)],Stroke::new(1.,p.edge));
    let action_count=match dock.as_ref(){Some(d) if d.can_maximize()=>3.,Some(_)=>2.,None=>1.};
    let slot=ACTION_WIDTH.min(bar.width().max(0.)/action_count);
    let right=(bar.right()-slot*action_count).max(bar.left());
    let width=right-bar.left();
    let font=FontId::proportional(TEXT_SIZE);
    let widths=TABS.map(|(_,title)|painter.layout_no_wrap(title.into(),font.clone(),p.fg).size().x.ceil()+HORIZONTAL_INSET*2.);
    let mut visible=[0.;TABS.len()];
    if widths.iter().sum::<f32>()<=width{
        visible=widths;
    }else{
        // Keep the active view visible ahead of other tabs. Unavailable
        // inactive tabs remain reachable from the actual overflow menu.
        let mut free=(width-OVERFLOW_WIDTH).max(0.);
        if let Some(i)=TABS.iter().position(|(mode,_)|*mode==*current){
            visible[i]=widths[i].min(free);
            free-=visible[i];
        }
        for (i,&w) in widths.iter().enumerate(){
            if TABS[i].0!=*current&&w<=free{visible[i]=w;free-=w;}
        }
    }
    let mut x=bar.left();
    let mut previous_inactive=false;
    let mut activation=None;
    let mut overflow=Vec::new();
    for (index,(mode,title)) in TABS.into_iter().enumerate(){
        let w=visible[index];
        if w<1.{overflow.push((mode,title));continue;}
        let rect=Rect::from_min_size(Pos2::new(x,bar.top()),Vec2::new(w,HEIGHT));
        let response=ui.interact(rect,ui.id().with(("panel-tab",index)),Sense::click()).on_hover_text(title);
        response.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,true,*current==mode,title));
        if response.clicked(){*current=mode;activation=Some(mode);}
        let selected=*current==mode;
        if selected{
            let round=Rounding{nw:if x==bar.left(){7.}else{6.},ne:6.,sw:0.,se:0.};
            painter.rect(rect,round,p.panel,Stroke::new(1.,p.edge));
            painter.rect_filled(Rect::from_min_max(Pos2::new(rect.left()+1.,baseline-0.5),rect.right_bottom()),0.,p.panel);
        }else if response.hovered(){
            painter.rect_filled(rect.shrink2(Vec2::new(2.,4.)),4.,p.hover_over(p.tab_bar));
        }
        if previous_inactive&&!selected{
            painter.line_segment([Pos2::new(x,bar.center().y-8.),Pos2::new(x,bar.center().y+8.)],Stroke::new(1.,p.edge));
        }
        let color=if selected||response.hovered(){p.fg}else{p.dim};
        painter.with_clip_rect(rect.shrink2(Vec2::new(2.,0.))).text(rect.center(),Align2::CENTER_CENTER,title,font.clone(),color);
        if response.has_focus()&&!response.hovered(){
            painter.rect_stroke(rect.shrink(1.),4.,Stroke::new(1.,p.focus_over(if selected{p.panel}else{p.tab_bar})));
        }
        previous_inactive = !selected;
        x+=w;
    }
    if !overflow.is_empty()&&right>x{
        let overflow_rect=Rect::from_center_size(Pos2::new(x+(right-x).min(OVERFLOW_WIDTH)/2.,bar.center().y),Vec2::new((right-x).min(24.),24.));
        let anchor=icon_action(ui,overflow_rect,"panel-overflow","ellipsis","More panel views",p);
        let id=ui.id().with("panel-overflow-menu");
        if let Some(Some(mode))=popup(ui,id,&anchor,p,145.,|ui|{
            let mut selected=None;
            for (mode,title) in overflow{
                if menu_item(ui,p,title,*current==mode).clicked(){selected=Some(mode);}
            }
            selected
        }){
            *current=mode;activation=Some(mode);ui.memory_mut(|m|m.close_popup());ui.ctx().request_repaint();
        }
    }
    let action_rect=|from_right:f32|Rect::from_center_size(
        Pos2::new(bar.right()-slot*(from_right+0.5),bar.center().y),Vec2::new(slot.min(24.),24.));
    let close=icon_action(ui,action_rect(0.),"panel-close","close","Hide Panel",p);
    if close.clicked(){*opened=false;ui.ctx().request_repaint();}
    if let Some(dock)=dock{
        // Source hides the maximize action for non-center horizontal panels.
        // Left/Right vertical docks can still maximize.
        let can_maximize=dock.can_maximize();
        if can_maximize{
            let (glyph,label)=if dock.maximized(){("screen-normal","Restore Panel")}else{("screen-full","Maximize Panel")};
            if icon_action(ui,action_rect(1.),"panel-maximize",glyph,label,p).clicked(){
                dock.toggle_maximized();
                ui.ctx().request_repaint();
            }
        }
        let anchor=icon_action(ui,action_rect(if can_maximize{2.}else{1.}),"panel-position","layout-panel-dock","Panel Position and Alignment",p);
        let id=ui.id().with("panel-position-menu");
        enum Choice{Position(PanelPosition),Alignment(PanelAlignment)}
        if let Some(Some(choice))=popup(ui,id,&anchor,p,245.,|ui|{
            ui.label(egui::RichText::new("Panel Position").small().color(p.dim));
            let mut selected=None;
            for (position,label) in [(PanelPosition::Top,"Top"),(PanelPosition::Left,"Left"),(PanelPosition::Right,"Right"),(PanelPosition::Bottom,"Bottom")]{
                if menu_item(ui,p,label,dock.position()==position).clicked(){selected=Some(Choice::Position(position));}
            }
            ui.separator();
            ui.label(egui::RichText::new("Panel Alignment").small().color(p.dim));
            for (alignment,label) in [(PanelAlignment::Left,"Align Left"),(PanelAlignment::Right,"Align Right"),(PanelAlignment::Center,"Center"),(PanelAlignment::Justify,"Justify")]{
                if menu_item(ui,p,label,dock.alignment()==alignment).clicked(){selected=Some(Choice::Alignment(alignment));}
            }
            selected
        }){
            match choice{Choice::Position(position)=>dock.set_position(position),Choice::Alignment(alignment)=>dock.set_alignment(alignment)}
            ui.memory_mut(|m|m.close_popup());ui.ctx().request_repaint();
        }
    }
    activation
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn native_header_has_connected_surface_and_not_blue_selection(){
        let c=egui::Context::default();
        crate::chrome::font_setup(&c);
        let palette=crate::theme_ui::ThemePicker::default().palette();
        let mut mode=PanelMode::Terminal;
        let mut open=true;
        let output=c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,180.))),..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{assert!(show(ui,&mut mode,&mut open,palette).is_none());});
        });
        let mut strip=false;
        let mut cap=false;
        for shape in output.shapes{
            if let egui::Shape::Rect(r)=shape.shape{
                if (r.rect.height()-HEIGHT).abs()<1.&&r.fill==palette.tab_bar{strip=true;}
                if (r.rect.height()-HEIGHT).abs()<1.&&r.fill==palette.panel{cap=true;}
                assert_ne!(r.fill,egui::Color32::from_rgb(0,120,212));
            }
        }
        assert!(strip&&cap);
        assert!(open&&mode==PanelMode::Terminal);
    }
    fn painted_center(out:&egui::FullOutput,value:&str)->Option<Pos2>{
        fn find(shape:&egui::Shape,value:&str)->Option<Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.job.text==value=>Some(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(v)=>v.iter().find_map(|s|find(s,value)),
                _=>None,
            }
        }
        out.shapes.iter().find_map(|s|find(&s.shape,value))
    }
    #[test]
    fn native_header_position_menu_maximize_restore_close_and_active_click_signal(){
        let ctx=egui::Context::default();
        crate::chrome::font_setup(&ctx);
        let p=crate::theme_ui::ThemePicker::default().palette();
        let mut dock=PanelDock::default();
        let mut mode=PanelMode::Terminal;
        let mut visible=true;
        let mut activation=None;
        let mut frame=|dock:&mut PanelDock,mode:&mut PanelMode,visible:&mut bool,events|{
            activation=None;
            let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(900.,400.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{activation=show_with_dock(ui,mode,visible,p,dock);});
            });
            (out,activation)
        };
        let (out,a)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        assert!(a.is_none());
        let (out,a)=click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,"Terminal");
        assert!(a==Some(PanelMode::Terminal));
        let max=workbench_icons::glyph("screen-full").unwrap().to_string();
        click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,&max);
        assert!(dock.maximized());
        let (out,_)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        let restore=workbench_icons::glyph("screen-normal").unwrap().to_string();
        let (out,_)=click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,&restore);
        assert!(!dock.maximized());
        let position=workbench_icons::glyph("layout-panel-dock").unwrap().to_string();
        click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,&position);
        let (out,_)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,"Left");
        assert_eq!(dock.position(),PanelPosition::Left);
        let (out,_)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,&position);
        let (out,_)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,"Align Left");
        assert_eq!(dock.position(),PanelPosition::Bottom);
        assert_eq!(dock.alignment(),PanelAlignment::Left);
        assert!(!dock.can_maximize());
        let (out,_)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        assert!(painted_center(&out,&max).is_none());
        let close=workbench_icons::glyph("close").unwrap().to_string();
        click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,&close);
        assert!(!visible);
    }
    fn click_header(
        frame:&mut impl FnMut(&mut PanelDock,&mut PanelMode,&mut bool,Vec<egui::Event>)->(egui::FullOutput,Option<PanelMode>),
        dock:&mut PanelDock,mode:&mut PanelMode,visible:&mut bool,out:&egui::FullOutput,label:&str,
    )->(egui::FullOutput,Option<PanelMode>){
        let pos=painted_center(out,label).unwrap_or_else(||panic!("missing native title action {label}"));
        frame(dock,mode,visible,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE}]);
        frame(dock,mode,visible,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE}])
    }
    #[test]
    fn narrow_vertical_header_preserves_active_view_and_overflow_emits_activation(){
        let ctx=egui::Context::default();
        crate::chrome::font_setup(&ctx);
        let p=crate::theme_ui::ThemePicker::default().palette();
        let mut dock=PanelDock::default();dock.set_position(PanelPosition::Right);
        let mut mode=PanelMode::Problems;let mut visible=true;
        let mut frame=|dock:&mut PanelDock,mode:&mut PanelMode,visible:&mut bool,events|{
            let mut activated=None;
            let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(310.,500.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{activated=show_with_dock(ui,mode,visible,p,dock);});
            });
            (out,activated)
        };
        let (out,a)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        assert!(a.is_none());
        assert!(painted_center(&out,"Problems").is_some());
        let more=workbench_icons::glyph("ellipsis").unwrap().to_string();
        click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,&more);
        let (out,_)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        let (_,a)=click_header(&mut frame,&mut dock,&mut mode,&mut visible,&out,"Terminal");
        assert!(a==Some(PanelMode::Terminal)&&mode==PanelMode::Terminal);
        let (out,a)=frame(&mut dock,&mut mode,&mut visible,vec![]);
        assert!(a.is_none());
        assert!(painted_center(&out,"Terminal").is_some());
    }
}
