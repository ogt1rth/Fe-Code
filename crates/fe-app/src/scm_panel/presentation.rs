//! Native SCM pane presentation adapted from pinned Code OSS 37fc5ba5256:
//! src/vs/workbench/contrib/scm/browser/{scmViewPane.ts,media/scm.css}.
//! Tree resource rows are 22px, icon + basename/description, inline actions
//! on hover/focus, trailing Git letters and resource-group count badges.
//! See fe-scm/UPSTREAM-LICENSE.txt for Microsoft MIT provenance.
use super::*;
use crate::{chrome::paint_palette, theme_ui::PaintPalette, workbench_icons};
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Response, Sense, Stroke};

pub(super) const ROW_HEIGHT: f32 = 22.;
const LEFT: f32 = 11.;
const RIGHT: f32 = 12.;

pub(super) fn text(ui: &egui::Ui, at: egui::Pos2, value: impl ToString, size: f32, color: Color32) {
    ui.painter().text(at, Align2::LEFT_CENTER, value, FontId::proportional(size), color);
}

pub(super) fn icon(ui: &egui::Ui, at: egui::Pos2, name: &str, color: Color32) {
    workbench_icons::paint(ui, at, name, 16., color);
}

pub(super) fn button(
    ui: &egui::Ui, rect: Rect, key: egui::Id, glyph: &str, title: &str,
    enabled: bool, palette: PaintPalette,
) -> Response {
    let response = ui.interact(rect, key, if enabled { Sense::click() } else { Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, title));
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, 3., palette.hover_over(palette.sidebar));
        if response.has_focus() {
            ui.painter().rect_stroke(rect, 3., Stroke::new(1.,palette.focus_over(palette.sidebar)));
        }
    }
    icon(ui, rect.center(), glyph, if enabled { palette.icon } else { palette.disabled });
    response.on_hover_text(title)
}

#[derive(Default)]
pub(super) struct Toolbar {
    pub(super) refresh: bool,
    pub(super) history: bool,
}

/// Source Control already has an outer view title in the sidebar. Do not
/// repeat it inside. This is the inner Changes section/action toolbar.
pub(super) fn toolbar(ui: &mut egui::Ui, enabled: bool) -> Toolbar {
    let palette = paint_palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.), Sense::hover());
    let right = rect.right() - RIGHT;
    let history_rect = Rect::from_min_size(pos2(right - 22., rect.top() + 1.), vec2(22., 22.));
    let refresh_rect = history_rect.translate(vec2(-22., 0.));
    let refresh = button(ui, refresh_rect, ui.id().with("scm-refresh"),
        "refresh", "Refresh changes", enabled, palette).clicked();
    let history = button(ui, history_rect, ui.id().with("scm-history"),
        "history", "Commit history", enabled, palette).clicked();
    text(ui, pos2(rect.left() + LEFT, rect.center().y), "CHANGES", 11., palette.sidebar_fg);
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1., palette.edge));
    Toolbar { refresh, history }
}

pub(super) fn repository(ui: &mut egui::Ui, root: &Path) {
    let palette = paint_palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
    icon(ui, pos2(rect.left() + LEFT + 8., rect.center().y), "source-control", palette.icon);
    let title = root.file_name().unwrap_or(root.as_os_str()).to_string_lossy();
    let label = Rect::from_min_max(pos2(rect.left() + LEFT + 22., rect.top()),
        pos2((rect.right() - RIGHT - 24.).max(rect.left() + LEFT + 22.), rect.bottom()));
    paint_label(ui, label, &title, None, palette.sidebar_fg, palette.dim);
    text(ui, pos2(rect.right() - RIGHT - 16., rect.center().y), "Git", 11., palette.dim);
    response.on_hover_text(root.display().to_string());
}

pub(super) fn notice(ui: &mut egui::Ui, heading: &str, detail: &str, problem: bool) {
    let p = paint_palette(ui.ctx());
    ui.add_space(6.);
    egui::Frame::none().inner_margin(egui::Margin { left: LEFT, right: RIGHT, top: 5., bottom: 7. })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(16., 18.), Sense::hover());
                icon(ui, rect.center(), if problem { "warning" } else { "info" },
                    if problem { p.warning } else { p.dim });
                ui.label(RichText::new(heading).strong().color(p.sidebar_fg));
            });
            ui.add_space(3.);
            ui.label(RichText::new(detail).color(p.dim).size(12.));
        });
}

pub(super) fn operation_status(ui: &mut egui::Ui, message: &str, pending: bool) {
    if message.is_empty() { return; }
    let palette = paint_palette(ui.ctx());
    egui::Frame::none().inner_margin(egui::Margin {left: LEFT, right: RIGHT, top: 3., bottom: 4.})
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if pending { ui.add(egui::Spinner::new().size(13.)); }
                ui.label(RichText::new(message).small().color(palette.dim));
            });
        });
}

pub(super) fn paint_label(
    ui: &egui::Ui, rect: Rect, name: &str, parent: Option<&str>, fg: Color32, dim: Color32,
) {
    if rect.width() <= 1. { return; }
    let mut job = egui::text::LayoutJob {
        break_on_newline: false,
        wrap: egui::text::TextWrapping {
            max_width: rect.width(), max_rows: 1, break_anywhere: true,
            ..Default::default()
        },
        ..Default::default()
    };
    job.append(name, 0., egui::TextFormat::simple(FontId::proportional(13.), fg));
    if let Some(parent) = parent {
        job.append(parent, 6., egui::TextFormat::simple(FontId::proportional(11.), dim));
    }
    let painter = ui.painter().with_clip_rect(rect);
    let galley = painter.layout_job(job);
    let at = pos2(rect.left(), rect.center().y - galley.size().y * 0.5);
    painter.galley(at, galley, fg);
}

pub(super) fn side_key(side: DiffSide) -> usize {
    match side { DiffSide::Conflict => 0, DiffSide::Staged => 1, DiffSide::Unstaged => 2 }
}

pub(super) fn group_row(ui: &mut egui::Ui, side: DiffSide, count: usize, collapsed: bool) -> bool {
    let palette = paint_palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let response = ui.interact(rect, ui.id().with(("scm-group", side_key(side))), Sense::click());
    let label = match side {
        DiffSide::Conflict => "Merge Changes", DiffSide::Staged => "Staged Changes", DiffSide::Unstaged => "Changes",
    };
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader,
        true, !collapsed, label));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 0., palette.hover_over(palette.sidebar));
        if response.has_focus() {
            ui.painter().rect_stroke(rect, 0., Stroke::new(1.,palette.focus_over(palette.sidebar)));
        }
    }
    icon(ui, pos2(rect.left() + LEFT, rect.center().y),
        if collapsed { "chevron-right" } else { "chevron-down" }, palette.icon);
    let count = count.to_string();
    let galley = ui.painter().layout_no_wrap(count, FontId::proportional(11.), palette.scm_badge_fg);
    let width = (galley.size().x + 8.).max(16.);
    let badge = Rect::from_center_size(pos2(rect.right() - RIGHT - width / 2., rect.center().y), vec2(width, 16.));
    ui.painter().rect_filled(badge, 8., palette.scm_badge_bg);
    ui.painter().galley(badge.center() - galley.size() * 0.5, galley, palette.scm_badge_fg);
    let label_rect = Rect::from_min_max(pos2(rect.left()+LEFT+13., rect.top()),
        pos2((badge.left()-6.).max(rect.left()+LEFT+13.), rect.bottom()));
    paint_label(ui, label_rect, label, None, palette.sidebar_fg, palette.dim);
    response.clicked()
}

#[derive(Default)]
pub(super) struct RowAction {
    pub(super) preview: bool,
    pub(super) index: bool,
}

pub(super) fn resource_row(
    ui: &mut egui::Ui, entry: &StatusEntry, side: DiffSide, action: Option<Action>,
    enabled: bool, selected: bool,
) -> RowAction {
    let palette = paint_palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let id = ui.id().with(("scm-resource", side_key(side), &entry.path));
    let letter = match side {
        DiffSide::Conflict => entry.xy().iter().collect::<String>(),
        DiffSide::Staged => entry.index.code().to_string(),
        DiffSide::Unstaged => entry.worktree.code().to_string(),
    };
    let change = match side {
        DiffSide::Conflict => Change::Unmerged,
        DiffSide::Staged => entry.index,
        DiffSide::Unstaged => entry.worktree,
    };
    let letter_color = match change {
        Change::Added | Change::Untracked => palette.scm_added,
        Change::Modified | Change::TypeChanged | Change::Renamed | Change::Copied => palette.scm_modified,
        Change::Deleted => palette.scm_deleted,
        Change::Unmerged => palette.scm_conflicting,
        _ => palette.dim,
    };
    let letter_width = if side == DiffSide::Conflict { 24. } else { 16. };
    let status_rect = Rect::from_center_size(
        pos2(rect.right() - RIGHT - letter_width/2., rect.center().y), vec2(letter_width, 16.));
    let action_rect = Rect::from_center_size(
        pos2(status_rect.left() - 12., rect.center().y), vec2(20., 20.));
    let body = Rect::from_min_max(rect.min, pos2(
        if action.is_some() { action_rect.left().max(rect.left()) } else { rect.right() },
        rect.bottom()));
    let response = ui.interact(body, id, if enabled { Sense::click() } else { Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,
        enabled, selected, entry.path.display().to_string()));
    let hover = ui.rect_contains_pointer(rect);
    if selected || response.has_focus() {
        let fill=palette.list_row_over(palette.sidebar,response.has_focus());
        ui.painter().rect_filled(rect, 0., fill);
        if response.has_focus(){ui.painter().rect_stroke(rect,0.,Stroke::new(1.,palette.focus_over(fill)));}
    } else if hover {
        ui.painter().rect_filled(rect, 0., palette.hover_over(palette.sidebar));
    }
    let action_response = action.filter(|_| hover || selected || response.has_focus()).map(|action|
        button(ui, action_rect, id.with("index"), if action == Action::Stage { "add" } else { "remove" },
            if action == Action::Stage { "Stage Changes" } else { "Unstage Changes" },
            enabled, palette));
    let filename = entry.path.file_name().unwrap_or(entry.path.as_os_str()).to_string_lossy();
    let parent = entry.path.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_string_lossy());
    let (glyph, file_color) = match entry.path.extension().and_then(|e| e.to_str()) {
        Some("rs" | "toml" | "json") => ("file-code", palette.syntax.ty),
        Some("js" | "ts" | "tsx" | "jsx") => ("file-code", palette.syntax.constant),
        Some("md") => ("markdown", palette.link),
        _ => ("file", palette.icon),
    };
    icon(ui, pos2(rect.left()+LEFT+16., rect.center().y), glyph, file_color);
    let label_right = if action.is_some() { action_rect.left() } else { status_rect.left() };
    let label_rect = Rect::from_min_max(pos2(rect.left()+LEFT+29., rect.top()), pos2(
        (label_right-2.).max(rect.left()+LEFT+29.), rect.bottom()));
    let fg = if response.has_focus() { palette.list_active_fg }
        else if selected { palette.list_inactive_fg } else { letter_color };
    paint_label(ui, label_rect, &filename, parent.as_deref(), fg, palette.dim);
    ui.painter().text(status_rect.center(), Align2::CENTER_CENTER, letter, FontId::proportional(12.), fg);
    let hover_text = match entry.conflict {
        Some(kind) => format!("{} · {}. Inspect base, current, incoming versions.", entry.path.display(), kind.label()),
        None => entry.path.display().to_string(),
    };
    RowAction { preview: response.on_hover_text(hover_text).clicked(),
        index: action_response.is_some_and(|r| r.clicked()) }
}

/// Connected auxiliary diff editor tab, using the same tab/bar metrics
/// as the pinned workbench. Unlike a file tab, this never owns a text buffer.
pub(super) fn diff_tab(ui: &mut egui::Ui, title: &str, toggle: Option<bool>) -> (bool,bool) {
    let p=paint_palette(ui.ctx());
    let (r,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),fe_ui_layout::TAB_CONNECTED_HEIGHT),Sense::hover());
    ui.painter().rect_filled(r,0.,p.tab_bar);
    ui.painter().hline(r.x_range(),r.bottom(),Stroke::new(1.,p.edge));
    let available=(r.width()-if toggle.is_some(){118.}else{8.}).max(45.);
    let galley=ui.painter().layout_no_wrap(title.to_owned(),FontId::proportional(13.),p.active_tab_fg);
    let width=(galley.size().x+66.).clamp(45.,available.clamp(45.,330.));
    let tab=Rect::from_min_size(r.min,vec2(width,r.height()));
    ui.painter().rect_filled(tab,4.,p.active_tab);
    ui.painter().hline(tab.x_range(),tab.top()+1.,Stroke::new(2.,p.accent));
    ui.painter().vline(tab.right(),tab.y_range(),Stroke::new(1.,p.edge));
    ui.painter().hline(tab.x_range(),tab.bottom()-0.5,Stroke::new(1.,p.editor));
    icon(ui,pos2(tab.left()+17.,tab.center().y),"diff",p.icon);
    let close_rect=Rect::from_center_size(pos2(tab.right()-13.,tab.center().y),vec2(21.,21.));
    let label=Rect::from_min_max(pos2(tab.left()+30.,tab.top()),
        pos2((close_rect.left()-2.).max(tab.left()+30.),tab.bottom()));
    paint_label(ui,label,title,None,p.active_tab_fg,p.dim);
    let close=button(ui,close_rect,ui.id().with("scm-diff-close"),"close","Close diff editor",true,p).clicked();
    let mut switch=false;
    if let Some(split)=toggle{
        let label=if split{"Inline"}else{"Side by Side"};
        let action=Rect::from_center_size(pos2(r.right()-57.,r.center().y),vec2(102.,24.));
        if action.left()>tab.right(){
            let res=ui.interact(action,ui.id().with("scm-diff-layout"),Sense::click());
            if res.hovered() || res.has_focus(){ui.painter().rect_filled(action,4.,p.hover_over(p.tab_bar));}
            icon(ui,pos2(action.left()+13.,action.center().y),if split{"diff"}else{"split-horizontal"},p.icon);
            text(ui,pos2(action.left()+26.,action.center().y),label,12.,p.fg);
            res.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,true,label));
            switch=res.on_hover_text(if split{"Switch to inline diff"}else{"Switch to side-by-side diff"}).clicked();
        }
    }
    (close,switch)
}
