//! Native read-only Keyboard Shortcuts editor. Table metrics and styling adapt
//! the pinned Code-OSS keybindingsEditor.ts and media/keybindingsEditor.css:
//! 30px header, 24px rows, 40px actions gutter, weighted 30/20/35/15 columns.
//! Microsoft Corporation, MIT (docs/parity/CODE-OSS-LICENSE.txt). All rows
//! reflect the actual native resolver; no unrealized commands or fake edits.
use super::*;
use crate::theme_ui::PaintPalette;

const HEADER_HEIGHT: f32 = 30.;
const ROW_HEIGHT: f32 = 24.;
const GUTTER_WIDTH: f32 = 40.;

#[derive(Clone, Default)]
struct KeyboardEditor {
    query: String,
    selected: Option<usize>,
}

#[derive(Debug)]
pub(super) struct ShortcutRow {
    command: &'static str,
    title: &'static str,
    key: String,
    sequence: String,
    when: String,
    source: String,
}

impl ShortcutRow {
    fn matches(&self, query: &str) -> bool {
        let fields = [self.command, self.title, self.key.as_str(), self.sequence.as_str(), self.when.as_str(), self.source.as_str()];
        query.split_whitespace().all(|term| fields.iter().any(|field| field.to_ascii_lowercase().contains(term)))
    }
}

impl Keys {
    fn shortcut_rows(&self) -> &[ShortcutRow] {
        self.shortcut_rows.get_or_init(|| self.build_shortcut_rows())
    }

    fn build_shortcut_rows(&self) -> Vec<ShortcutRow> {
        let defaults = default_bindings();
        let mut rows = Vec::new();
        for (action, title) in ACTIONS {
            let id = action.id();
            let bindings = self.resolver.lookup_keybindings(id);
            if bindings.is_empty() {
                rows.push(ShortcutRow { command: id, title, key: String::new(), sequence: String::new(), when: String::new(), source: "Unassigned".into() });
                continue;
            }
            for binding in bindings {
                let condition = binding.when().to_string();
                let key = binding_label(binding, cfg!(target_os = "macos"), cfg!(target_os = "windows"));
                let sequence = binding.chords().iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
                let source = if defaults.contains(binding) { "System".into() } else {
                    self.navigation_origin.as_deref().map_or_else(|| "User session".into(), |package| format!("Extension: {package}"))
                };
                rows.push(ShortcutRow { command: id, title, key, sequence, when: if condition == "true" { String::new() } else { condition }, source });
            }
        }
        rows.sort_by(|a, b| a.title.cmp(b.title).then_with(|| a.command.cmp(b.command)).then_with(|| a.key.cmp(&b.key)));
        rows
    }

    pub(crate) fn focus_keyboard_editor(&self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.remove::<KeyboardEditor>(egui::Id::new("fe-keybindings-editor-state")));
    }

    /// Returns true only when the user chooses Close/Escape. The caller keeps
    /// actual document/group state intact and restores the editor focus.
    pub(crate) fn show_keyboard_editor(&self, ui: &mut egui::Ui, paint: PaintPalette) -> bool {
        let state_id = egui::Id::new("fe-keybindings-editor-state");
        let existing = ui.ctx().data(|d| d.get_temp::<KeyboardEditor>(state_id));
        let focus = existing.is_none();
        let mut state = existing.unwrap_or_default();
        let close = keyboard_tab(ui, paint) || (!ui.ctx().memory(|m| m.any_popup_open()) && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)));
        if close {
            ui.ctx().data_mut(|d| d.remove::<KeyboardEditor>(state_id));
            return true;
        }
        egui::Frame::none().inner_margin(egui::Margin { left: 14., right: 10., top: 8., bottom: 11. }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            let width = ui.available_width();
            let search = crate::theme_ui::field_on(ui, paint, paint.editor, egui::vec2(width, 32.),
                egui::TextEdit::singleline(&mut state.query)
                    .hint_text(egui::RichText::new("Search keybindings").color(paint.quick.placeholder)).char_limit(192));
            if focus { search.request_focus(); }
            if search.changed() { state.selected = None; }
            let query = state.query.trim().to_ascii_lowercase();
            let rows: Vec<_> = self.shortcut_rows().iter().filter(|row| row.matches(&query)).collect();
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Actual native bindings and commands · read-only").size(12.).color(paint.dim));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(format!("{} results", rows.len())).size(12.).color(paint.dim));
                });
            });
            if let Some(imported) = self.installed_navigation() {
                ui.label(egui::RichText::new(format!("Local extension shortcut: {imported}")).size(12.).color(paint.dim));
            }
            table(ui, paint, &rows, &mut state.selected);
        });
        ui.ctx().data_mut(|d| d.insert_temp(state_id, state));
        false
    }
}

fn keyboard_tab(ui: &mut egui::Ui, paint: PaintPalette) -> bool {
    let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 35.), egui::Sense::hover());
    ui.painter().rect_filled(bar, 0., paint.tab_bar);
    let tab = egui::Rect::from_min_size(bar.min, egui::vec2(184., 35.));
    ui.painter().rect_filled(tab, 0., paint.active_tab);
    ui.painter().hline(tab.x_range(), tab.top(), egui::Stroke::new(1., paint.accent));
    ui.painter().vline(tab.right(), tab.y_range(), egui::Stroke::new(1., paint.edge));
    workbench_icons::paint(ui, egui::pos2(tab.left() + 18., tab.center().y), "keyboard", 16., paint.active_tab_fg);
    ui.painter().text(egui::pos2(tab.left() + 31., tab.center().y), egui::Align2::LEFT_CENTER,
        "Keyboard Shortcuts", egui::FontId::proportional(13.), paint.active_tab_fg);
    let close = egui::Rect::from_center_size(egui::pos2(tab.right() - 14., tab.center().y), egui::vec2(22., 22.));
    let response = ui.interact(close, ui.id().with("keyboard-tab-close"), egui::Sense::click());
    if response.hovered() { ui.painter().rect_filled(close, 3., paint.hover_over(paint.active_tab)); }
    if response.has_focus() { ui.painter().rect_stroke(close, 3., egui::Stroke::new(1., paint.focus_over(paint.active_tab))); }
    workbench_icons::paint(ui, close.center(), "close", 14., paint.icon);
    response.on_hover_text("Close Keyboard Shortcuts (Escape)").clicked()
}

fn columns(width: f32) -> [f32; 6] {
    let gutter = GUTTER_WIDTH.min(width.max(0.) * 0.15);
    let available = (width - gutter).max(0.);
    [0., gutter, gutter + available * 0.30, gutter + available * 0.50,
        gutter + available * 0.85, width]
}

fn cell(ui: &egui::Ui, row: egui::Rect, cuts: &[f32; 6], column: usize, text: &str, size: f32, color: egui::Color32) {
    if text.is_empty() { return; }
    let rect = egui::Rect::from_min_max(
        egui::pos2(row.left() + cuts[column], row.top()),
        egui::pos2(row.left() + cuts[column + 1], row.bottom()),
    ).shrink2(egui::vec2(5., 0.));
    if rect.width() <= 0. { return; }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(size), color);
    job.wrap.max_width = rect.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    ui.painter().with_clip_rect(rect).galley(egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.), galley, color);
}

/// Label every actual chord separately, styled like the Code-OSS
/// monaco-keybinding-key caps, without inferring a different dispatch mapping.
fn keycaps(ui: &egui::Ui, row: egui::Rect, cuts: &[f32; 6], label: &str, paint: PaintPalette) {
    let rect = egui::Rect::from_min_max(
        egui::pos2(row.left() + cuts[2] + 10., row.top()),
        egui::pos2(row.left() + cuts[3] - 4., row.bottom()),
    );
    if rect.width() <= 0. { return; }
    let painter = ui.painter().with_clip_rect(rect);
    let mut x = rect.left();
    for chord in label.split_whitespace() {
        let galley = painter.layout_no_wrap(chord.to_owned(), egui::FontId::proportional(11.), paint.fg);
        let width = galley.size().x + 8.;
        let cap = egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 8.), egui::vec2(width, 16.));
        painter.rect(cap, 3., paint.control, egui::Stroke::new(1., paint.control_edge));
        painter.galley(egui::pos2(cap.left() + 4., cap.center().y - galley.size().y / 2.), galley, paint.fg);
        x += width + 4.;
    }
}

fn table(ui: &mut egui::Ui, paint: PaintPalette, rows: &[&ShortcutRow], selected: &mut Option<usize>) {
    ui.spacing_mut().item_spacing.y = 0.;
    let width = ui.available_width();
    let cuts = columns(width);
    let (header, _) = ui.allocate_exact_size(egui::vec2(width, HEADER_HEIGHT), egui::Sense::hover());
    ui.painter().rect_filled(header, 0., paint.tab_bar);
    for (i, title) in ["Command", "Keybinding", "When", "Source"].into_iter().enumerate() {
        cell(ui, header, &cuts, i + 1, title, 12., paint.fg);
        if i != 3 {
            ui.painter().vline(header.left() + cuts[i+2], header.y_range(), egui::Stroke::new(1., paint.edge));
        }
    }
    ui.painter().hline(header.x_range(), header.bottom(), egui::Stroke::new(1., paint.edge));
    if rows.is_empty() { ui.add_space(8.); ui.weak("No keybindings match the search."); return; }
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("fe-keybindings-table").show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
        for index in range {
            let item = &rows[index];
            let (row, response) = ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), egui::Sense::click());
            if response.clicked() { *selected = Some(index); response.request_focus(); }
            if *selected == Some(index) || response.hovered() {
                ui.painter().rect_filled(row, 0., if *selected == Some(index) { paint.list_row_over(paint.editor, response.has_focus()) } else { paint.hover_over(paint.editor) });
            }
            if *selected == Some(index) && response.has_focus() {
                ui.painter().rect_stroke(row, 0., egui::Stroke::new(1., paint.focus_over(paint.editor)));
            }
            cell(ui, row, &cuts, 1, item.title, 13., paint.fg);
            keycaps(ui, row, &cuts, &item.key, paint);
            cell(ui, row, &cuts, 3, &item.when, 12., paint.dim);
            cell(ui, row, &cuts, 4, &item.source, 12., paint.fg);
            response.context_menu(|ui| {
                if ui.button("Copy Command ID").clicked() {
                    ui.ctx().copy_text(item.command.to_owned());
                    ui.close_menu();
                }
                if !item.sequence.is_empty() && ui.button("Copy Keybinding").clicked() {
                    ui.ctx().copy_text(item.sequence.clone());
                    ui.close_menu();
                }
            });
            response.on_hover_text(format!("{}\n{}\nWhen: {}\nSource: {}", item.title, item.command,
                if item.when.is_empty() { "Always" } else { &item.when }, item.source));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_derive_from_actual_native_resolver_and_surface_unassigned_commands() {
        let keys = Keys::default();
        let rows = keys.shortcut_rows();
        assert!(std::ptr::eq(rows, keys.shortcut_rows()));
        let save = rows.iter().find(|r| r.command == Action::Save.id()).unwrap();
        assert_eq!(save.key, keys.label(Action::Save));
        assert!(save.when.contains("inQuickOpen"));
        assert_eq!(save.source, "System");
        assert!(save.matches("save"));
        let split = rows.iter().find(|r| r.command == Action::SplitBelow.id()).unwrap();
        assert!(split.key.is_empty());
        assert_eq!(split.source, "Unassigned");
        let unknown_action = rows.iter().any(|r| r.command == "ext.unregistered");
        assert!(!unknown_action);
        assert!(rows.iter().filter(|r| r.command == Action::Commands.id()).count() > 1);
    }
    #[test]
    fn imported_binding_has_exact_source_and_guard_in_table() {
        let mut keys = Keys::default();
        let decl = fe_extensions::Keybinding { command: Action::QuickOpen.id().into(),
            key: Some("ctrl+shift+9".into()), mac: Some("cmd+shift+9".into()), win: None,
            linux: None, when: Some("editorTextFocus".into()), has_args: false };
        let os = if cfg!(target_os = "macos") { fe_extensions::Platform::Mac }
            else if cfg!(target_os = "windows") { fe_extensions::Platform::Windows }
            else { fe_extensions::Platform::Linux };
        keys.install_navigation("fixture.keymap", &decl, os).unwrap();
        let rows = keys.shortcut_rows();
        let imported = rows.iter().find(|row| row.source == "Extension: fixture.keymap").unwrap();
        assert_eq!(imported.command, Action::QuickOpen.id());
        assert!(imported.when.contains("editorTextFocus"));
        assert!(imported.when.contains("!inQuickOpen"));
        assert!(imported.matches("fixture.keymap quick"));
        keys.clear_navigation();
        assert!(!keys.shortcut_rows().iter().any(|r| r.source.contains("fixture.keymap")));
    }
    #[test]
    fn pinned_table_metrics_render_and_close_without_changing_bindings() {
        let keys = Keys::default();
        let c = egui::Context::default();
        workbench_icons::install(&c, egui::FontDefinitions::default());
        let paint = crate::theme_ui::ThemePicker::default().palette();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100., 750.));
        let draw = |events| c.run(egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() }, |c| {
            egui::CentralPanel::default().frame(egui::Frame::none()).show(c, |ui| {
                keys.show_keyboard_editor(ui, paint);
            });
        });
        let output = draw(vec![]);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Rect(r) if r.fill == paint.active_tab && r.rect.size() == egui::vec2(184., 35.))));
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Rect(r) if r.fill == paint.tab_bar && r.rect.height() == HEADER_HEIGHT)));
        let cuts = columns(1040.);
        assert_eq!(cuts, [0., 40., 340., 540., 890., 1040.]);
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let _ = draw(vec![escape]);
        assert!(c.data(|d| d.get_temp::<KeyboardEditor>(egui::Id::new("fe-keybindings-editor-state"))).is_none());
    }
}
