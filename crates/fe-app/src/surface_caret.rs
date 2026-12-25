//! Last actual caret painted by the elected view in this egui pass. One
//! slot per context. No estimated coordinates, cursor or document contents.
use eframe::egui;
use fe_buffer::Document;

#[derive(Clone, Copy)]
pub(crate) struct Anchor {
    pub widget: egui::Id,
    pub caret: egui::Rect,
    pub bounds: egui::Rect,
    pub row: f32,
    pub font: f32,
    instance: u64, epoch: u64, scalar: usize, pass: u64,
}
fn slot() -> egui::Id { egui::Id::new("fe-last-active-visual-caret") }

#[allow(clippy::too_many_arguments)]
pub(crate) fn publish(ui: &egui::Ui, widget: egui::Id, doc: &Document, scalar: usize,
    caret: egui::Rect, bounds: egui::Rect, row: f32, font: f32) {
    // Galley caret rectangles may have zero width, but must have a visible
    // row and their actual x must be inside the content viewport.
    if caret.height()<=0. || !caret.is_finite() || !bounds.is_positive()
        || caret.left()<bounds.left() || caret.left()>bounds.right()
        || caret.bottom()<=bounds.top() || caret.top()>=bounds.bottom() {return;}
    let transform=ui.memory(|m|m.layer_transforms.get(&ui.layer_id()).copied()).unwrap_or_default();
    let value=Anchor {widget,instance:doc.instance_id(),epoch:doc.change_epoch(),scalar,
        caret:transform*caret,bounds:transform*bounds,row:row*transform.scaling,font:font*transform.scaling,
        pass:ui.ctx().cumulative_pass_nr()};
    ui.ctx().data_mut(|d|d.insert_temp(slot(),value));
}

pub(crate) fn current(ctx:&egui::Context, widget:egui::Id, doc:&Document, scalar:usize)->Option<Anchor> {
    let pass=ctx.cumulative_pass_nr();
    ctx.data(|d|d.get_temp::<Anchor>(slot())).filter(|a| a.widget==widget && a.instance==doc.instance_id()
        && a.epoch==doc.change_epoch() && a.scalar==scalar && a.pass==pass)
}
