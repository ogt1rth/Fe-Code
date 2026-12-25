//! Source-derived terminal split widths and sash bounds. Code-OSS
//! terminalGroup.ts uses SplitPaneMinSize=80, Sizing.Distribute when panes
//! are added/removed, and equalizes sizes on reset. Independent groups keep
//! their relative widths while the outer panel is resized.
use eframe::egui::{self,Rect,pos2};
const MIN_PANE:f32=80.;
const SASH:f32=4.;

#[derive(Default)]
pub(super) struct SplitLayout {
    ids:Vec<u64>,
    shares:Vec<f32>,
}
impl SplitLayout {
    pub fn reconcile(&mut self,ids:&[u64]){
        if self.ids!=ids {
            self.ids=ids.to_vec();
            self.equalize();
        }
    }
    pub fn equalize(&mut self){
        if self.ids.is_empty(){self.shares.clear();return;}
        self.shares=vec![1./self.ids.len() as f32;self.ids.len()];
    }
    fn content_width(&self,rect:Rect)->f32{
        (rect.width()-SASH*(self.ids.len().saturating_sub(1) as f32)).max(0.)
    }
    fn widths(&self,rect:Rect)->Vec<f32>{
        if self.ids.is_empty(){return Vec::new();}
        let total=self.content_width(rect);
        let min=MIN_PANE.min(total/self.ids.len() as f32);
        let slack=(total-min*self.ids.len() as f32).max(0.);
        // Keep minimum size while distributing remaining width by the saved
        // group weights. In narrow panels the minimum contracts uniformly.
        self.shares.iter().map(|s|min+slack*s).collect()
    }
    pub fn rects(&self,rect:Rect)->(Vec<Rect>,Vec<Rect>){
        let mut panes=Vec::new();let mut sashes=Vec::new();
        let mut x=rect.left();
        let widths=self.widths(rect);
        for (n,width) in widths.into_iter().enumerate(){
            let right=if n+1==self.ids.len(){rect.right()}else{(x+width).min(rect.right())};
            panes.push(Rect::from_min_max(pos2(x,rect.top()),pos2(right.max(x),rect.bottom())));
            x=right;
            if n+1<self.ids.len(){
                let end=(x+SASH).min(rect.right());
                sashes.push(Rect::from_min_max(pos2(x,rect.top()),pos2(end,rect.bottom())));
                x=end;
            }
        }
        (panes,sashes)
    }
    pub fn drag(&mut self,rect:Rect,index:usize,delta:f32)->bool{
        if index+1>=self.shares.len() || !delta.is_finite() {return false;}
        let total=self.content_width(rect);
        let min=MIN_PANE.min(total/self.ids.len() as f32);
        let slack=total-min*self.ids.len() as f32;
        if slack<=0. {return false;}
        let max_left=self.shares[index+1]*slack;
        let max_right=self.shares[index]*slack;
        let amount=delta.clamp(-max_right,max_left)/slack;
        if amount.abs()<f32::EPSILON{return false;}
        self.shares[index]+=amount;
        self.shares[index+1]-=amount;
        true
    }
    pub fn show_sashes(&mut self,ui:&mut egui::Ui,rect:Rect,group:u64){
        let (_,sashes)=self.rects(rect);
        let paint=crate::chrome::paint_palette(ui.ctx());
        for (index,sash) in sashes.into_iter().enumerate(){
            let response=ui.interact(sash,ui.id().with(("terminal-sash",group,index)),egui::Sense::click_and_drag());
            if response.hovered()||response.dragged(){
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if response.double_clicked(){self.equalize();ui.ctx().request_repaint();}
            if response.dragged() {
                let moved=ui.input(|i|i.pointer.delta().x);
                if self.drag(rect,index,moved){ui.ctx().request_repaint();}
            }
            ui.painter().rect_filled(sash,0.,if response.dragged()||response.hovered(){paint.focus_over(paint.panel)}else{paint.edge});
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equalizes_on_membership_and_respects_adjacent_minima_and_resize(){
        let mut layout=SplitLayout::default();
        let rect=Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(500.,200.));
        layout.reconcile(&[1,2,3]);
        let (panes,sashes)=layout.rects(rect);
        assert_eq!(panes.len(),3);assert_eq!(sashes.len(),2);
        assert!((panes[0].width()-panes[1].width()).abs()<0.01);
        assert!(layout.drag(rect,0,1000.));
        let (panes,_)=layout.rects(rect);
        assert!((panes[1].width()-MIN_PANE).abs()<0.01);
        assert!((panes[2].width()-(492./3.)).abs()<0.02);
        assert_eq!(panes[2].right(),rect.right());
        let small=Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(90.,100.));
        let (panes,_)=layout.rects(small);
        assert!(panes.iter().all(|p|p.width()>0.));
        assert!(!layout.drag(small,0,20.));
        layout.reconcile(&[1,3]);
        let (panes,_)=layout.rects(rect);
        assert!((panes[0].width()-panes[1].width()).abs()<0.01);
    }
}
