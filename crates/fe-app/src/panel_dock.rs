//! Real native panel docking and horizontal alignment, adapted from the pinned Code OSS
//! workbench layout.ts and browser/media/floatingPanels.css (MIT, 37fc5ba5).
//! Egui owns the actual draggable sash. Normal and maximized geometry use
//! independent IDs, preserving the prior height/width on Restore.
use super::theme_ui::PaintPalette;
use eframe::egui::{self, Align, Context, Frame, Id, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
pub(super) use fe_ui_layout::{PanelAlignment,PanelPosition};

const GAP:f32=4.;
const RADIUS:f32=8.;
const BORDER:f32=1.;

#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub(super) struct PanelDock {
    position:PanelPosition,
    alignment:PanelAlignment,
    maximized:bool,
}
impl PanelDock {
    pub fn position(&self)->PanelPosition{self.position}
    pub fn set_position(&mut self,position:PanelPosition){
        self.position=position;
        if !self.can_maximize(){self.maximized=false;}
    }
    pub fn alignment(&self)->PanelAlignment{self.alignment}
    pub fn set_alignment(&mut self,alignment:PanelAlignment){
        // The source moves a vertical panel down before applying horizontal
        // alignment, and restores a panel that can no longer be maximized.
        self.alignment=alignment;
        if !self.position.horizontal(){self.position=PanelPosition::Bottom;}
        if !self.can_maximize(){self.maximized=false;}
    }
    pub fn spans_side(&self,right:bool)->bool{
        self.position.horizontal()&&match self.alignment{
            PanelAlignment::Center=>false,
            PanelAlignment::Left=>!right,
            PanelAlignment::Right=>right,
            PanelAlignment::Justify=>true,
        }
    }
    pub fn can_maximize(&self)->bool{!self.position.horizontal()||self.alignment==PanelAlignment::Center}
    pub fn maximized(&self)->bool{self.maximized}
    pub fn set_maximized(&mut self,maximized:bool){self.maximized=maximized&&self.can_maximize();}
    pub fn toggle_maximized(&mut self){self.set_maximized(!self.maximized);}

    /// The floating side owns exactly one editor/panel gap. Remove the
    /// editor's existing perimeter padding only on that facing edge.
    pub fn editor_margins(&self,visible:bool)->Margin{
        let mut margin=Margin{left:GAP,right:GAP,top:0.,bottom:GAP};
        if visible&&!self.maximized{
            match self.position{
                PanelPosition::Bottom=>margin.bottom=0.,
                PanelPosition::Top=>margin.top=0.,
                PanelPosition::Left=>margin.left=0.,
                PanelPosition::Right=>margin.right=0.,
            }
        }
        margin
    }

    /// Show after title, status and activity rail plus any sidebar columns
    /// that are not spanned. The caller renders the spanned sidebars after
    /// this panel, before CentralPanel. Egui's native layout then extends a
    /// horizontal panel under/over exactly the selected physical sides.
    pub fn show<R>(&mut self,ctx:&Context,paint:PaintPalette,body:impl FnOnce(&mut Ui,&mut Self)->R)->R{
        let available=ctx.available_rect();
        let horizontal=self.position.horizontal();
        let maximized=self.maximized;
        let position=self.position;
        // One remembered height shared by Top/Bottom, one width by Left/Right.
        // The maximized panel has its own state, so it cannot destroy either.
        let id=Id::new(("fe-native-tool-panel",horizontal,maximized));
        let margins=card_margins(position,maximized);
        let show=|ui:&mut Ui|paint_card(ui,paint,margins,|ui|body(ui,self));
        if horizontal{
            let mut panel=if position==PanelPosition::Top{egui::TopBottomPanel::top(id)}else{egui::TopBottomPanel::bottom(id)};
            panel=panel.frame(Frame::none()).show_separator_line(false).resizable(!maximized);
            if maximized{
                panel=panel.exact_height(available.height().max(0.));
            }else{
                let (min,max)=resize_range(available.height(),fe_ui_layout::PANEL_MIN_HEIGHT,fe_ui_layout::EDITOR_MIN_HEIGHT);
                let preferred=(ctx.screen_rect().height()/3.).clamp(min,max);
                panel=panel.default_height(preferred).height_range(min..=max);
            }
            panel.show(ctx,show).inner
        }else{
            let mut panel=if position==PanelPosition::Left{egui::SidePanel::left(id)}else{egui::SidePanel::right(id)};
            panel=panel.frame(Frame::none()).show_separator_line(false).resizable(!maximized);
            if maximized{
                panel=panel.exact_width(available.width().max(0.));
            }else{
                let (min,max)=resize_range(available.width(),fe_ui_layout::PANEL_MIN_WIDTH,fe_ui_layout::EDITOR_MIN_WIDTH);
                let preferred=(ctx.screen_rect().width()/4.).clamp(min,max);
                panel=panel.default_width(preferred).width_range(min..=max);
            }
            panel.show(ctx,show).inner
        }
    }
}

fn resize_range(space:f32,panel_min:f32,editor_min:f32)->(f32,f32){
    let space=space.max(0.);
    // Preserve the editor minimum when feasible. A very small window still
    // retains a reachable panel header rather than trapping it at zero size.
    let max=if space>=panel_min+editor_min{space-editor_min}else{(space*0.65).max(44.).min(space)};
    (panel_min.min(max),max)
}
fn card_margins(position:PanelPosition,maximized:bool)->Margin{
    Margin{left:GAP,right:GAP,bottom:GAP,top:if !maximized&&position==PanelPosition::Bottom{GAP}else{0.}}
}
fn inset_rect(rect:Rect,margin:Margin)->Rect{
    let left=margin.left.min(rect.width().max(0.)/2.);
    let right=margin.right.min((rect.width()-left).max(0.));
    let top=margin.top.min(rect.height().max(0.)/2.);
    let bottom=margin.bottom.min((rect.height()-top).max(0.));
    Rect::from_min_max(rect.min+Vec2::new(left,top),rect.max-Vec2::new(right,bottom))
}
fn paint_card<R>(ui:&mut Ui,p:PaintPalette,margins:Margin,body:impl FnOnce(&mut Ui)->R)->R{
    // Do not let short Output/Problems content shrink the sash reservation.
    // The allocated outer panel is exact; the inner child has a hard clip
    // and cannot enlarge the parent even if a tool draws oversized content.
    ui.spacing_mut().item_spacing.y=0.;
    let size=ui.available_size().max(Vec2::ZERO);
    let (reserved,_)=ui.allocate_exact_size(size,Sense::hover());
    let card=inset_rect(reserved,margins);
    let painter=ui.painter_at(card);
    painter.rect(card,RADIUS,p.panel,Stroke::new(BORDER,p.edge));
    let content=inset_rect(card,Margin::same(BORDER));
    let mut child=ui.new_child(UiBuilder::new().id_salt("panel-card-content").max_rect(content).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(content.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing.y=0.;
    body(&mut child)
}

#[cfg(test)]
mod tests{
    use super::*;
    use egui::Pos2;
    fn frame(ctx:&Context,dock:&mut PanelDock,events:Vec<egui::Event>)->(Rect,Rect,egui::FullOutput){
        let mut card=Rect::NOTHING;
        let mut editor=Rect::NOTHING;
        let output=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1000.,700.))),events,..Default::default()},|ctx|{
            let p=crate::theme_ui::ThemePicker::default().palette();
            egui::TopBottomPanel::top("dock-test-title").exact_height(35.).frame(Frame::none()).show(ctx,|ui|{ui.set_min_height(35.);});
            egui::TopBottomPanel::bottom("dock-test-status").exact_height(22.).frame(Frame::none()).show(ctx,|ui|{ui.set_min_height(22.);});
            egui::SidePanel::left("dock-test-sidebar").exact_width(200.).frame(Frame::none()).show(ctx,|ui|{ui.set_min_width(200.);});
            dock.show(ctx,p,|ui,_|{card=ui.max_rect();ui.label("short tool content");});
            editor=ctx.available_rect();
        });
        (card,editor,output)
    }
    fn near(a:f32,b:f32){assert!((a-b).abs()<1.1,"{a} != {b}");}
    #[test]
    fn native_dock_geometry_keeps_center_alignment_and_single_floating_seam(){
        let ctx=Context::default();
        let mut dock=PanelDock::default();
        for position in [PanelPosition::Bottom,PanelPosition::Top,PanelPosition::Left,PanelPosition::Right]{
            dock.set_position(position);
            let (card,editor,_)=frame(&ctx,&mut dock,vec![]);
            let margin=dock.editor_margins(true);
            match position{
                PanelPosition::Bottom=>{
                    near(card.left(),205.);near(card.right(),995.);near(card.bottom(),673.);
                    near(card.top()-1.-(editor.bottom()-margin.bottom),4.);
                    assert!(editor.height()>=fe_ui_layout::EDITOR_MIN_HEIGHT);
                },
                PanelPosition::Top=>{
                    near(card.left(),205.);near(card.top(),36.);
                    near(editor.top()+margin.top-(card.bottom()+1.),4.);
                },
                PanelPosition::Left=>{
                    near(card.left(),205.);near(card.top(),36.);near(card.bottom(),673.);
                    near(editor.left()+margin.left-(card.right()+1.),4.);
                    assert!(editor.width()>=fe_ui_layout::EDITOR_MIN_WIDTH);
                },
                PanelPosition::Right=>{
                    near(card.right(),995.);near(card.bottom(),673.);
                    near(card.left()-1.-(editor.right()-margin.right),4.);
                },
            }
        }
    }
    #[test]
    fn native_vertical_sash_drag_maximize_restore_and_opposite_side_keep_actual_width(){
        let ctx=Context::default();
        let mut dock=PanelDock::default();
        dock.set_position(PanelPosition::Right);
        frame(&ctx,&mut dock,vec![]);
        let (initial,editor,_)=frame(&ctx,&mut dock,vec![]);
        let start=Pos2::new(editor.right(),editor.center().y);
        let target=start-Vec2::new(95.,0.);
        frame(&ctx,&mut dock,vec![egui::Event::PointerMoved(start),egui::Event::PointerButton{pos:start,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE}]);
        frame(&ctx,&mut dock,vec![egui::Event::PointerMoved(target)]);
        frame(&ctx,&mut dock,vec![egui::Event::PointerMoved(target),egui::Event::PointerButton{pos:target,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE}]);
        let (grown,editor,_)=frame(&ctx,&mut dock,vec![]);
        assert!(grown.width()>initial.width()+60.,"{initial:?} -> {grown:?}");
        assert!(editor.width()>=fe_ui_layout::EDITOR_MIN_WIDTH);
        dock.toggle_maximized();
        let (full,remaining,_)=frame(&ctx,&mut dock,vec![]);
        near(full.left(),205.);near(full.right(),995.);
        assert!(remaining.width()<=1.);
        dock.toggle_maximized();
        let (restored,_,_)=frame(&ctx,&mut dock,vec![]);
        near(restored.width(),grown.width());
        dock.set_position(PanelPosition::Left);
        let (left,editor,_)=frame(&ctx,&mut dock,vec![]);
        near(left.width(),grown.width());
        near(editor.left(),left.right()+5.);
    }
    fn aligned_frame(ctx:&Context,dock:&mut PanelDock)->(Rect,Rect,Rect,Rect){
        let mut panel=Rect::NOTHING;
        let mut left=Rect::NOTHING;
        let mut right=Rect::NOTHING;
        let mut editor=Rect::NOTHING;
        let _=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1000.,700.))),..Default::default()},|ctx|{
            let p=crate::theme_ui::ThemePicker::default().palette();
            egui::TopBottomPanel::top("alignment-title").exact_height(35.).frame(Frame::none()).show(ctx,|ui|{ui.set_min_height(35.);});
            egui::TopBottomPanel::bottom("alignment-status").exact_height(22.).frame(Frame::none()).show(ctx,|ui|{ui.set_min_height(22.);});
            let left_after=dock.spans_side(false);
            let right_after=dock.spans_side(true);
            let mut left_side=||{
                egui::SidePanel::left("alignment-left").exact_width(200.).frame(Frame::none()).show(ctx,|ui|{left=ui.max_rect();ui.set_min_width(200.);});
            };
            let mut right_side=||{
                egui::SidePanel::right("alignment-right").exact_width(160.).frame(Frame::none()).show(ctx,|ui|{right=ui.max_rect();ui.set_min_width(160.);});
            };
            if !left_after{left_side();}
            if !right_after{right_side();}
            dock.show(ctx,p,|ui,_|{panel=ui.max_rect();ui.label("actual panel content");});
            if left_after{left_side();}
            if right_after{right_side();}
            editor=ctx.available_rect();
        });
        (panel,left,right,editor)
    }
    #[test]
    fn native_alignment_spans_exact_physical_sidebar_projection_top_and_bottom(){
        let ctx=Context::default();
        let mut dock=PanelDock::default();
        for position in [PanelPosition::Bottom,PanelPosition::Top]{
            dock.set_position(position);
            for alignment in [PanelAlignment::Center,PanelAlignment::Left,PanelAlignment::Right,PanelAlignment::Justify]{
                dock.set_alignment(alignment);
                let (panel,left,right,editor)=aligned_frame(&ctx,&mut dock);
                near(panel.left(),if dock.spans_side(false){5.}else{205.});
                near(panel.right(),if dock.spans_side(true){995.}else{835.});
                near(editor.left(),200.);
                near(editor.right(),840.);
                for (side,spanned) in [(left,dock.spans_side(false)),(right,dock.spans_side(true))]{
                    if spanned{
                        near(side.height(),editor.height());
                        match position{
                            PanelPosition::Bottom=>near(side.bottom(),editor.bottom()),
                            PanelPosition::Top=>near(side.top(),editor.top()),
                            _=>unreachable!(),
                        }
                    }else{
                        near(side.top(),35.);near(side.bottom(),678.);
                    }
                }
            }
        }
    }
    #[test]
    fn source_alignment_restores_unsupported_horizontal_maximize_and_vertical_alignment_moves_bottom(){
        let mut dock=PanelDock::default();
        dock.toggle_maximized();
        assert!(dock.maximized());
        dock.set_alignment(PanelAlignment::Left);
        assert!(!dock.maximized()&&!dock.can_maximize());
        dock.toggle_maximized();
        assert!(!dock.maximized());
        dock.set_position(PanelPosition::Right);
        assert!(dock.can_maximize()&&!dock.spans_side(true)&&!dock.spans_side(false));
        dock.toggle_maximized();
        assert!(dock.maximized());
        dock.set_position(PanelPosition::Top);
        assert!(!dock.maximized());
        dock.set_position(PanelPosition::Left);
        dock.set_alignment(PanelAlignment::Center);
        assert_eq!(dock.position(),PanelPosition::Bottom);
        assert!(dock.can_maximize());
    }
    #[test]
    fn native_sash_drag_and_maximize_restore_preserve_actual_user_height(){
        let ctx=Context::default();
        let mut dock=PanelDock::default();
        frame(&ctx,&mut dock,vec![]);
        let (initial,editor,_)=frame(&ctx,&mut dock,vec![]);
        let start=Pos2::new(editor.center().x,editor.bottom());
        let target=start-Vec2::new(0.,90.);
        frame(&ctx,&mut dock,vec![egui::Event::PointerMoved(start),egui::Event::PointerButton{pos:start,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE}]);
        frame(&ctx,&mut dock,vec![egui::Event::PointerMoved(target)]);
        frame(&ctx,&mut dock,vec![egui::Event::PointerMoved(target),egui::Event::PointerButton{pos:target,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE}]);
        let (grown,grown_editor,_)=frame(&ctx,&mut dock,vec![]);
        assert!(grown.height()>initial.height()+50.,"{initial:?} -> {grown:?}");
        dock.toggle_maximized();
        let (full,remaining,_)=frame(&ctx,&mut dock,vec![]);
        near(full.top(),36.);near(full.bottom(),673.);
        assert!(remaining.height()<=1.);
        dock.toggle_maximized();
        let (restored,restored_editor,_)=frame(&ctx,&mut dock,vec![]);
        near(restored.height(),grown.height());
        near(restored_editor.bottom(),grown_editor.bottom());
        dock.set_position(PanelPosition::Top);
        let (top,_,_)=frame(&ctx,&mut dock,vec![]);
        near(top.height(),grown.height()+4.); // top card omits window-facing top seam
    }
}
