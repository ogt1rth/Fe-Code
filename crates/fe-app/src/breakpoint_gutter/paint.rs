//! Exact active-copy glyph-margin breakpoint intents. The renderer paints
//! local draft state only; a frame-stamped plain glyph click is revalidated
//! against the active saved document after all editor panes have painted.
//! No adapter, filesystem read, path disclosure or caret mutation here.
use eframe::egui::{self, Color32, Id, Pos2, Rect};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Source {
    pub copy: u64,
    pub instance: u64,
    pub epoch: u64,
    pub line_count: usize,
    pub lines: Arc<[u32]>,
    pub enabled: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Click { pub(super) copy:u64, pub(super) instance:u64, pub(super) epoch:u64, pub(super) line:usize }
#[derive(Clone)]
struct Frame { pass:u64, source:Source, color:Color32, click:Option<Click> }
#[derive(Clone)]
pub(crate) struct Markers { pass:u64, source:Source, color:Color32 }
fn frame_id()->Id {Id::new("fe-debug-local-breakpoint-gutter-frame")}
pub(super) fn publish(ctx:&egui::Context,source:Option<Source>,color:Color32){
    let pass=ctx.cumulative_pass_nr();
    ctx.data_mut(|data|{
        if let Some(source)=source{data.insert_temp(frame_id(),Frame{pass,source,color,click:None});}
        else{data.remove::<Frame>(frame_id());}
    });
}
/// Load once per surface, not once per rendered row. A virtual document
/// already has a unique instance stamp and can omit the copy ID; application
/// of any resulting intent still checks the exact owning copy.
pub(crate) fn for_document(ctx:&egui::Context,copy:Option<u64>,instance:u64,epoch:u64)->Option<Markers>{
    let pass=ctx.cumulative_pass_nr();
    ctx.data(|data|data.get_temp::<Frame>(frame_id())).filter(|frame|
        frame.pass==pass && copy.is_none_or(|copy|copy==frame.source.copy)
            && frame.source.instance==instance && frame.source.epoch==epoch)
        .map(|frame|Markers{pass,source:frame.source,color:frame.color})
}
pub(super) fn in_lane(point:Pos2,editor:Rect,visible:Rect,line_height:f32)->bool{
    visible.contains(point)&&editor.contains(point)&&point.x>=editor.left()&&point.x<editor.left()+line_height
}
impl Markers {
    pub(crate) fn paint(&self,painter:&egui::Painter,logical_row:usize,left:f32,center_y:f32,line_height:f32,hovered:bool){
        let line=logical_row.saturating_add(1);
        let center=Pos2::new(left+line_height*0.5,center_y);
        let radius=(line_height*0.30).clamp(3.,5.5);
        if u32::try_from(line).is_ok_and(|line|self.source.lines.binary_search(&line).is_ok()) {
            // Code-OSS glyph margin is one line-height wide. The default
            // debugIcon.breakpointForeground (#E51400) is the solid local
            // enabled breakpoint; adapter verification remains separate.
            painter.circle_filled(center,radius,self.color);
        }else if hovered&&self.source.enabled&&logical_row<self.source.line_count{
            // Pinned debugBreakpointHint glyph is a red outlined hint for
            // adding a breakpoint. No extra focusable/interactive widget.
            painter.circle_stroke(center,radius,egui::Stroke::new(1.4,self.color));
        }
    }
    pub(crate) fn hover(&self,ui:&egui::Ui,editor:Rect,visible:Rect,line_height:f32)->Option<Pos2>{
        if !self.source.enabled||!ui.is_enabled(){return None;}
        ui.input(|input|input.pointer.hover_pos()).filter(|point|in_lane(*point,editor,visible,line_height)
            &&ui.ctx().layer_id_at(*point).is_none_or(|layer|layer==ui.layer_id()))
    }
    /// Exact plain press in the visible glyph lane. Caller must be current
    /// native input owner and provide a geometric hit on an actual row.
    /// Return true only if a local intent was captured (suppress caret drag).
    pub(crate) fn click(&self,ui:&egui::Ui,point:Pos2,editor:Rect,visible:Rect,line_height:f32,logical_row:usize)->bool{
        if !self.source.enabled||logical_row>=self.source.line_count||!in_lane(point,editor,visible,line_height)
            || !ui.is_enabled()||ui.ctx().layer_id_at(point).is_some_and(|layer|layer!=ui.layer_id()) {return false;}
        if !ui.input(|input|input.pointer.primary_pressed()&&!input.modifiers.shift&&!input.modifiers.ctrl
            &&!input.modifiers.alt&&!input.modifiers.command&&!input.modifiers.mac_cmd){return false;}
        let click=Click{copy:self.source.copy,instance:self.source.instance,epoch:self.source.epoch,line:logical_row+1};
        ui.ctx().data_mut(|data|{
            let Some(mut frame)=data.get_temp::<Frame>(frame_id())else{return false;};
            if frame.pass!=self.pass||frame.source.copy!=click.copy||frame.source.instance!=click.instance||frame.source.epoch!=click.epoch||frame.click.is_some(){return false;}
            frame.click=Some(click);data.insert_temp(frame_id(),frame);true
        })
    }
}
pub(super) fn take_click(ctx:&egui::Context)->Option<Click>{
    let pass=ctx.cumulative_pass_nr();
    ctx.data_mut(|data|{
        let mut frame=data.get_temp::<Frame>(frame_id())?;
        if frame.pass!=pass{return None;}
        let click=frame.click.take();data.insert_temp(frame_id(),frame);click
    })
}
