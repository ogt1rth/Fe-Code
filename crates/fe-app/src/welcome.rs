//! Native adaptation of Code OSS Getting Started.
//!
//! Layout, Start/Recent sections, typography, constrained-width behavior and
//! link styling come from the pinned MIT Code OSS sources listed in
//! docs/parity/welcome.md. Only Fe Code's implemented commands are exposed;
//! no fake agent, sign-in, walkthrough, clone, or remote controls.

use super::{workbench_icons, Action, App};
use eframe::egui::{
    self, Color32, Context, FontId, Id, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2,
};
use std::path::{Path, PathBuf};

const ROW_HEIGHT: f32 = 24.0;
const MAX_RECENT: usize = 10;

#[derive(Clone, Copy)]
struct Layout {
    inset: f32,
    width: f32,
    column: f32,
    gap: f32,
    top: f32,
    header: bool,
    stacked: bool,
}

fn metrics(size: Vec2) -> Layout {
    let w = size.x.max(0.0);
    let h = size.y.max(0.0);
    let grid = (w.min(1200.0) - 48.0).max(0.0);
    let stacked = w <= 400.0;
    let header = !stacked && h > 600.0;
    // CSS grid tracks: 1fr 6fr 1fr 6fr 1fr, with 24px side padding.
    let unit = grid / 15.0;
    let (width, column, gap) = if stacked {
        (grid, grid, 0.0)
    } else {
        (13.0 * unit, 6.0 * unit, unit)
    };
    // Source header aligns to the bottom of the first 25%-height track.
    // The logo/title row is adapted to the Fe Code brand.
    let top = if header {
        (h * 0.25 - 84.0).max(12.0)
    } else {
        12.0
    };
    Layout {
        inset: ((w - width) * 0.5).max(0.0),
        width,
        column,
        gap,
        top,
        header,
        stacked,
    }
}

#[derive(Clone, Copy)]
struct Start {
    action: Action,
    label: &'static str,
    icon: &'static str,
    help: &'static str,
    needs_folder: bool,
}

const START: &[Start] = &[
    Start {
        action: Action::New,
        label: "New Text File…",
        icon: "new-file",
        help: "Create a new untitled text file",
        needs_folder: false,
    },
    Start {
        action: Action::Open,
        label: "Open File…",
        icon: "go-to-file",
        help: "Open a local file",
        needs_folder: false,
    },
    Start {
        action: Action::Folder,
        label: "Open Folder…",
        icon: "folder-opened",
        help: "Choose a local workspace folder",
        needs_folder: false,
    },
    Start {
        action: Action::QuickOpen,
        label: "Go to File…",
        icon: "search",
        help: "Search filenames in the open workspace",
        needs_folder: true,
    },
    Start {
        action: Action::Commands,
        label: "Show All Commands",
        icon: "menu",
        help: "Open the command palette",
        needs_folder: false,
    },
    Start {
        action: Action::ShowKeys,
        label: "Keyboard Shortcuts",
        icon: "keyboard",
        help: "View available keyboard shortcuts",
        needs_folder: false,
    },
];

enum Intent {
    Command(Action),
    Folder(PathBuf),
    Forget(PathBuf),
}

/// Render the empty editor's actual welcome actions and session-only recent
/// folders. Command routing happens after rendering so UI cannot borrow or
/// mutate workspace state while composing the columns.
pub fn show(app: &mut App, ui: &mut Ui) {
    let layout = metrics(ui.available_size());
    let recent: Vec<_> = app
        .recent_folders
        .iter()
        .take(MAX_RECENT)
        .cloned()
        .collect();
    let has_folder = app.root.is_some();
    let mut intent = None;
    egui::ScrollArea::vertical()
        .id_salt("welcome-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(layout.top);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(layout.inset);
                ui.allocate_ui_with_layout(
                    egui::vec2(layout.width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(layout.width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if layout.header {
                            header(ui);
                            ui.add_space(20.0);
                        }
                        if layout.stacked {
                            start_section(ui, has_folder, &mut intent);
                            ui.add_space(28.0);
                            recent_section(ui, &recent, &mut intent);
                        } else {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.allocate_ui_with_layout(
                                    egui::vec2(layout.column, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(layout.column);
                                        start_section(ui, has_folder, &mut intent);
                                    },
                                );
                                ui.add_space(layout.gap);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(layout.column, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(layout.column);
                                        recent_section(ui, &recent, &mut intent);
                                    },
                                );
                            });
                        }
                        ui.add_space(24.0);
                    },
                );
            });
        });
    match intent {
        Some(Intent::Command(action)) => app.act(action),
        Some(Intent::Folder(folder)) => app.folder(folder),
        Some(Intent::Forget(folder)) => app.recent_folders.retain(|p| p != &folder),
        None => {}
    }
}

fn logo(ctx: &Context) -> Option<egui::TextureHandle> {
    let id = Id::new("fe-code-welcome-logo");
    if let Some(handle) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(handle);
    }
    let decoded =
        eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/fe-code-256.png"))
            .ok()?;
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [decoded.width as usize, decoded.height as usize],
        &decoded.rgba,
    );
    let handle = ctx.load_texture("fe-code-welcome-brand", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
    Some(handle)
}

fn header(ui: &mut Ui) {
    let paint = super::chrome::paint_palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if let Some(logo) = logo(ui.ctx()) {
            ui.add(egui::Image::new((logo.id(), egui::vec2(52.0, 52.0))));
        }
        ui.vertical(|ui| {
            ui.add(
                egui::Label::new(RichText::new("Fe Code").size(35.1).color(paint.fg)).truncate(),
            );
            ui.add(
                egui::Label::new(RichText::new("Editing evolved").size(26.0).color(paint.dim))
                    .truncate(),
            );
        });
    });
}

fn heading(ui: &mut Ui, text: &str) {
    let paint = super::chrome::paint_palette(ui.ctx());
    ui.label(RichText::new(text).size(19.5).color(paint.fg));
    ui.add_space(5.0);
}

fn start_section(ui: &mut Ui, has_folder: bool, intent: &mut Option<Intent>) {
    heading(ui, "Start");
    for item in START {
        let enabled = !item.needs_folder || has_folder;
        let (area, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(1.0), ROW_HEIGHT),
            Sense::hover(),
        );
        let response = ui
            .interact(
                area,
                ui.make_persistent_id(item.action.id()),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            )
            .on_hover_text(if enabled {
                item.help
            } else {
                "Open a folder first"
            });
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, enabled, item.label));
        let color = link_color(ui, &response, enabled);
        // Code OSS renders the Codicon and label within a single link button.
        workbench_icons::paint(
            ui,
            Pos2::new(area.left() + 9.0, area.center().y),
            item.icon,
            16.0,
            color,
        );
        let left = area.left() + 23.0;
        let text_area = Rect::from_min_max(
            Pos2::new(left, area.top()),
            Pos2::new(area.right().max(left), area.bottom()),
        );
        draw_text(
            ui,
            text_area,
            item.label,
            color,
            response.hovered() && enabled,
        );
        if enabled && response.clicked() {
            *intent = Some(Intent::Command(item.action));
        }
    }
}

fn recent_section(ui: &mut Ui, recent: &[PathBuf], intent: &mut Option<Intent>) {
    let paint = super::chrome::paint_palette(ui.ctx());
    heading(ui, "Recent");
    if recent.is_empty() {
        ui.label(
            RichText::new("You have no recent folders,")
                .size(13.0)
                .color(paint.dim),
        );
        ui.horizontal_wrapped(|ui| {
            ui.visuals_mut().hyperlink_color = paint.link;
            if ui.link("open a folder").clicked() {
                *intent = Some(Intent::Command(Action::Folder));
            }
            ui.label(RichText::new("to start.").size(13.0).color(paint.dim));
        });
        return;
    }

    for path in recent {
        let (name, parent) = recent_label(path);
        let tooltip = clean(&path.display().to_string());
        let (area, row) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(1.0), ROW_HEIGHT),
            Sense::hover(),
        );
        let remove_width = area.width().min(24.0);
        let link_area = Rect::from_min_max(
            area.min,
            Pos2::new(area.right() - remove_width, area.bottom()),
        );
        let delete_area = Rect::from_min_max(Pos2::new(link_area.right(), area.top()), area.max);
        let open = ui
            .interact(
                link_area,
                ui.make_persistent_id(("welcome-open", path)),
                Sense::click(),
            )
            .on_hover_text(tooltip);
        open.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Link, true, format!("Open folder {name}"))
        });
        let color = link_color(ui, &open, true);
        // The filename takes precedence while the parent path elides.
        let name_width = ui.fonts(|f| {
            f.layout_no_wrap(name.clone(), FontId::proportional(13.0), color)
                .size()
                .x
        });
        let name_width = name_width.min((link_area.width() * 0.7).max(0.0));
        let name_area = Rect::from_min_max(
            link_area.min,
            Pos2::new(link_area.left() + name_width, link_area.bottom()),
        );
        draw_text(ui, name_area, &name, color, open.hovered());
        let details_left = (name_area.right() + 13.0).min(link_area.right());
        let details_area = Rect::from_min_max(
            Pos2::new(details_left, area.top()),
            Pos2::new(link_area.right(), area.bottom()),
        );
        draw_text(ui, details_area, &parent, paint.dim, false);

        let remove = ui
            .interact(
                delete_area,
                ui.make_persistent_id(("welcome-remove", path)),
                Sense::click(),
            )
            .on_hover_text("Remove from Recently Opened (this session only)");
        remove.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                format!("Remove {name} from Recently Opened"),
            )
        });
        if row.hovered()
            || open.hovered()
            || open.has_focus()
            || remove.hovered()
            || remove.has_focus()
        {
            workbench_icons::paint(
                ui,
                delete_area.center(),
                "close",
                13.0,
                link_color(ui, &remove, true),
            );
        }
        if remove.clicked() {
            *intent = Some(Intent::Forget(path.clone()));
        } else if open.clicked() {
            *intent = Some(Intent::Folder(path.clone()));
        }
    }
    ui.add_space(8.0);
    ui.label(RichText::new("This session").size(11.0).color(paint.dim));
}

fn recent_label(path: &Path) -> (String, String) {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|| path.to_string_lossy());
    let parent = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    (clean(&name), clean(&parent))
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn link_color(ui: &Ui, response: &egui::Response, enabled: bool) -> Color32 {
    let paint = super::chrome::paint_palette(ui.ctx());
    if !enabled {
        return paint.dim;
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.shrink(1.0),
            0.0,
            Stroke::new(1.0, paint.link_active),
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        paint.link_active
    } else {
        paint.link
    }
}

fn draw_text(ui: &Ui, area: Rect, text: &str, color: Color32, underline: bool) {
    if area.width() < 1.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(13.0),
        color,
    );
    job.wrap.max_width = area.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    let size = galley.size();
    let origin = Pos2::new(area.left(), area.center().y - size.y * 0.5);
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    painter.galley(origin, galley, color);
    if underline {
        let y = origin.y + size.y - 1.0;
        painter.line_segment(
            [Pos2::new(origin.x, y), Pos2::new(origin.x + size.x, y)],
            Stroke::new(1.0, color),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_grid_follows_upstream_constraints() {
        let wide = metrics(egui::vec2(1600.0, 800.0));
        assert!(wide.header && !wide.stacked);
        assert!((wide.width - (13.0 * (1200.0 - 48.0) / 15.0)).abs() < 0.001);
        assert!((wide.column * 2.0 + wide.gap - wide.width).abs() < 0.001);
        assert_eq!(wide.top, 116.0);
        let narrow = metrics(egui::vec2(390.0, 800.0));
        assert!(narrow.stacked && !narrow.header);
        assert_eq!(narrow.width, narrow.column);
        assert_eq!(narrow.gap, 0.0);
        assert!(!metrics(egui::vec2(1400.0, 600.0)).header);
    }

    #[test]
    fn recent_paths_use_original_path_but_clean_display_only() {
        let path = Path::new("/synthetic/folder name\nwith newline");
        let (name, parent) = recent_label(path);
        assert_eq!(name, "folder name with newline");
        assert_eq!(parent, "/synthetic");
        assert_eq!(path.file_name().unwrap(), "folder name\nwith newline");
    }

    #[test]
    fn welcome_commands_are_real_implemented_actions() {
        let ids: Vec<_> = START.iter().map(|item| item.action.id()).collect();
        assert!(ids.contains(&Action::New.id()));
        assert!(ids.contains(&Action::Open.id()));
        assert!(ids.contains(&Action::Folder.id()));
        assert!(ids.contains(&Action::QuickOpen.id()));
        assert!(ids.contains(&Action::ShowKeys.id()));
        assert!(
            START
                .iter()
                .find(|s| s.action.id() == Action::QuickOpen.id())
                .unwrap()
                .needs_folder
        );
        assert!(!ids
            .iter()
            .any(|id| id.contains("clone") || id.contains("remote") || id.contains("chat")));
    }
}
