//! Flat VS Code-style workbench rows and toolbar actions. Theme colors come
//! from the existing native Code-OSS palette; no generic framed card widgets.
use crate::{chrome::paint_palette, workbench_icons};
use eframe::egui::{self, vec2, Align2, FontId, Response, Sense, Stroke};

pub(crate) const ROW_HEIGHT: f32 = 22.0;

pub(crate) fn icon_action(ui: &mut egui::Ui, icon: &str, tip: &str, enabled: bool) -> bool {
    let surface = paint_palette(ui.ctx()).sidebar;
    icon_action_on(ui, icon, tip, enabled, surface)
}
pub(crate) fn icon_action_on(ui: &mut egui::Ui, icon: &str, tip: &str, enabled: bool, surface: egui::Color32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(22., 22.), if enabled { Sense::click() } else { Sense::hover() });
    let p = paint_palette(ui.ctx());
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, 2., p.hover_over(surface));
    }
    workbench_icons::paint(ui, rect.center(), icon, 16., if enabled { p.icon } else { p.disabled });
    response.on_hover_text(tip).clicked() && enabled
}

pub(crate) fn row(ui: &mut egui::Ui, icon: Option<&str>, text: &str, selected: bool, enabled: bool) -> Response {
    let surface = paint_palette(ui.ctx()).sidebar;
    row_on(ui, icon, text, selected, enabled, surface)
}
pub(crate) fn row_on(ui: &mut egui::Ui, icon: Option<&str>, text: &str, selected: bool, enabled: bool, surface: egui::Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().max(1.), ROW_HEIGHT), if enabled { Sense::click() } else { Sense::hover() });
    let p = paint_palette(ui.ctx());
    if selected || (enabled && response.hovered()) {
        ui.painter().rect_filled(rect, 0., if selected { p.list_row_over(surface, response.has_focus()) } else { p.hover_over(surface) });
    }
    let color = if enabled { if surface == p.sidebar { p.sidebar_fg } else { p.fg } } else { p.dim };
    let mut x = rect.left() + 8.;
    if let Some(icon) = icon {
        workbench_icons::paint(ui, egui::pos2(x + 8., rect.center().y), icon, 14., color);
        x += 24.;
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, text, FontId::proportional(13.), color);
    response
}

pub(crate) fn section(ui: &mut egui::Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(1.), 22.), Sense::hover());
    let p = paint_palette(ui.ctx());
    ui.painter().line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.,p.edge));
    workbench_icons::paint(ui, egui::pos2(rect.left()+10., rect.center().y), "chevron-down", 12., p.icon);
    ui.painter().text(egui::pos2(rect.left()+22., rect.center().y), Align2::LEFT_CENTER,
        title, FontId::proportional(11.5), p.sidebar_fg);
}

pub(crate) fn primary(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    let paint = paint_palette(ui.ctx());
    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Center), |ui| {
        crate::theme_ui::button(ui, paint, label, crate::theme_ui::ButtonKind::Primary, enabled).clicked()
    }).inner
}
