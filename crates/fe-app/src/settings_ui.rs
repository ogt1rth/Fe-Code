//! The native settings editor adapts the pinned Code-OSS settingsEditor2.css:
//! 24px header/body inset, underlined scope tabs, 22px table of contents rows,
//! 12px/14px/18px flat setting rows and modified indicators. Microsoft MIT,
//! docs/parity/CODE-OSS-LICENSE.txt. Session edits never mutate workspace files.

use crate::prefs::Preferences;
use std::ops::{Deref, DerefMut};
use crate::{theme_ui::PaintPalette, workbench_icons};
use eframe::egui;
use fe_settings::{Kind, Layer, SettingSpec, SettingValue, SessionOverrides};
#[path = "settings_profiles.rs"]
mod settings_profiles;
#[path = "settings_query.rs"]
mod settings_query;
use settings_query::SettingsQuery;
#[path = "common_settings.rs"]
mod common_settings;
#[path = "settings_save.rs"]
mod settings_save;
use settings_profiles::ProfileTransfer;
#[path="settings_font_import.rs"]
mod settings_font_import;

const HEADER_INSET: f32 = 24.;
const TOC_HEIGHT: f32 = 22.;
const GROUPS: &[&str] = &["All Settings", "Text Editor", "Workbench", "Explorer", "Search", "Files", "Commonly Used"];
const COMMON: usize = 6;
const TOC: &[usize] = &[0,COMMON,1,2,3,4,5];

#[derive(Default)]
pub(super) struct SettingsPanel {
    open: bool,
    focus: bool,
    search: String,
    group: usize,
    workspace: bool,
    reset_local_theme: bool,
    import_text: String,
    notice: Option<String>,
    import_issues: Vec<String>,
    transfer: ProfileTransfer,
    font_transfer: settings_font_import::FontTransfer,
}

/// UI ownership is separate from the settings service. The headless editor
/// benchmark can compile and test prefs.rs without loading any workbench
/// chrome, font assets, profile chooser, or themed controls.
#[derive(Default)]
pub(crate) struct AppPreferences {
    core: Preferences,
    panel: SettingsPanel,
}
impl Deref for AppPreferences {
    type Target = Preferences;
    fn deref(&self) -> &Preferences { &self.core }
}
impl DerefMut for AppPreferences {
    fn deref_mut(&mut self) -> &mut Preferences { &mut self.core }
}

impl AppPreferences {
    pub(crate) fn open_settings(&mut self) {
        self.panel.open = true;
        self.panel.focus = true;
        self.panel.search.clear();
        self.panel.notice = None;
        self.panel.import_issues.clear();
    }
    pub(crate) fn settings_open(&self) -> bool { self.panel.open }
    pub(crate) fn close_settings(&mut self) {
        self.panel.open = false;
        self.panel.import_text.clear();
        self.panel.transfer.cancel_import();
        self.panel.font_transfer.cancel();
    }

    /// Draw one real editor surface, preserving the caller's text editor
    /// groups/working copies. The close affordance and Escape return to the
    /// same previously active editor.
    pub(crate) fn show_settings_editor(&mut self, ui: &mut egui::Ui, paint: PaintPalette, active_theme: &str, local_request: Option<&str>) {
        if !self.settings_open() { return; }
        let mut panel = std::mem::take(&mut self.panel);
        if let Some(imported) = panel.transfer.poll(self.user_snapshot()) {
            self.set_user(imported);
        }
        panel.font_transfer.poll(self,panel.workspace);
        let mut next = (**self.user_snapshot()).clone();
        let dismiss = editor_tab(ui, paint) || (!ui.ctx().memory(|m| m.any_popup_open())
            && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)));
        if !dismiss {
            settings_body(ui, paint, self, &mut panel, &mut next, ThemeDisplay { active: active_theme, local_request });
        }
        let changed = self.user_snapshot().json() != next.json();
        self.set_user(next);
        if std::mem::take(&mut panel.reset_local_theme) { self.invalidate_theme_choice(); ui.ctx().request_repaint(); }
        if changed { ui.ctx().request_repaint(); }
        self.panel = panel;
        if dismiss { self.close_settings(); }
    }
}

fn editor_tab(ui: &mut egui::Ui, paint: PaintPalette) -> bool {
    let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 35.), egui::Sense::hover());
    ui.painter().rect_filled(bar, 0., paint.tab_bar);
    let tab = egui::Rect::from_min_size(bar.min, egui::vec2(136., 35.));
    ui.painter().rect_filled(tab, 0., paint.active_tab);
    ui.painter().hline(tab.x_range(), tab.top(), egui::Stroke::new(1., paint.accent));
    ui.painter().vline(tab.right(), tab.y_range(), egui::Stroke::new(1., paint.edge));
    workbench_icons::paint(ui, egui::pos2(tab.left() + 17., tab.center().y), "gear", 16., paint.active_tab_fg);
    ui.painter().text(egui::pos2(tab.left() + 30., tab.center().y), egui::Align2::LEFT_CENTER,
        "Settings", egui::FontId::proportional(13.), paint.active_tab_fg);
    let close = egui::Rect::from_center_size(egui::pos2(tab.right() - 14., tab.center().y), egui::vec2(22., 22.));
    let response = ui.interact(close, ui.id().with("settings-tab-close"), egui::Sense::click());
    if response.hovered() { ui.painter().rect_filled(close, 3., paint.hover_over(paint.active_tab)); }
    if response.has_focus() { ui.painter().rect_stroke(close, 3., egui::Stroke::new(1., paint.focus_over(paint.active_tab))); }
    workbench_icons::paint(ui, close.center(), "close", 14., paint.icon);
    response.on_hover_text("Close Settings (Escape)").clicked()
}

#[derive(Clone, Copy)]
struct ThemeDisplay<'a> {
    active: &'a str,
    local_request: Option<&'a str>,
}

fn settings_body(ui: &mut egui::Ui, paint: PaintPalette, prefs: &Preferences, panel: &mut SettingsPanel, next: &mut SessionOverrides, theme: ThemeDisplay<'_>) {
    ui.spacing_mut().item_spacing.y = 6.;
    let available = ui.available_width();
    let max = available.min(1400.);
    let extra = (available - max) * 0.5;
    egui::Frame::none().inner_margin(egui::Margin { top: 14., bottom: 6., left: HEADER_INSET + extra, right: HEADER_INSET + extra }).show(ui, |ui| {
        // Source settings search header; result count reports actual registry.
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 32.;
            let width = ui.available_width();
            let search = crate::theme_ui::field_on(ui, paint, paint.editor, egui::vec2(width, 32.),
                egui::TextEdit::singleline(&mut panel.search)
                    .hint_text(egui::RichText::new("Search settings").color(paint.quick.placeholder)).char_limit(128));
            if panel.focus { search.request_focus(); panel.focus = false; }
            search.on_hover_text("Search by name or description. Use @modified for this scope or @id:editor.fontSize for a setting ID.");
        });
        let query = SettingsQuery::parse(&panel.search);
        ui.horizontal(|ui| {
            if scope_tab(ui, "User", !panel.workspace, paint).clicked() { panel.workspace = false; }
            if scope_tab(ui, "Workspace", panel.workspace, paint).clicked() { panel.workspace = true; }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let count = fe_settings::REGISTRY.iter().filter(|s| query.matches(s, modified(s, panel.workspace, prefs, next))).count();
                ui.label(egui::RichText::new(format!("{count} settings")).size(12.).color(paint.dim));
            });
        });
        divider(ui, paint.edge);
        let explanation = if panel.workspace {
            "Effective values for the active folder and language. Edit the workspace settings file separately; this view does not modify it."
        } else {
            "User settings apply for this session. Workspace and language values take precedence."
        };
        ui.label(egui::RichText::new(explanation).size(12.).color(paint.dim));
        if !panel.workspace {
            transfer_controls(ui, paint, prefs, panel, next);
        }
        if !prefs.issues.is_empty() {
            egui::CollapsingHeader::new(format!("Active settings notices ({})", prefs.issues.len())).show(ui, |ui| {
                for issue in prefs.issues.iter().take(8) { ui.label(issue); }
            });
        }
        if ui.available_width() >= 640. {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(egui::vec2(190., ui.available_height()), egui::Layout::top_down(egui::Align::Min), |ui| {
                    for &group in TOC {
                        let count = matching(group, &query, panel.workspace, prefs, next).count();
                        if toc_item(ui, GROUPS[group], count, group == panel.group, paint).clicked() {
                            panel.group = group;
                        }
                    }
                });
                ui.separator();
                ui.vertical(|ui| render_rows(ui, paint, prefs, panel, next, &query, theme));
            });
        } else {
            egui::ComboBox::from_id_salt("settings-category").selected_text(GROUPS[panel.group])
                .show_ui(ui, |ui| {
                    for &group in TOC {
                        ui.selectable_value(&mut panel.group, group, GROUPS[group]);
                    }
                });
            render_rows(ui, paint, prefs, panel, next, &query, theme);
        }
    });
}

fn scope_tab(ui: &mut egui::Ui, label: &str, active: bool, paint: PaintPalette) -> egui::Response {
    let response = ui.add(egui::Button::new(egui::RichText::new(label).size(13.)
        .color(if active { paint.fg } else { paint.dim })).frame(false).min_size(egui::vec2(64., 29.)));
    if active {
        ui.painter().hline(response.rect.x_range(), response.rect.bottom(), egui::Stroke::new(2., paint.accent));
    }
    response
}
fn divider(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.), egui::Sense::hover());
    ui.painter().hline(rect.x_range(), rect.top(), egui::Stroke::new(1., color));
}
fn toc_item(ui: &mut egui::Ui, title: &str, count: usize, selected: bool, paint: PaintPalette) -> egui::Response {
    let (row, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TOC_HEIGHT), egui::Sense::click());
    if response.clicked() { response.request_focus(); }
    if selected || response.hovered() {
        ui.painter().rect_filled(row, 0., if selected { paint.list_row_over(paint.editor, response.has_focus()) } else { paint.hover_over(paint.editor) });
    }
    if selected && response.has_focus() {
        ui.painter().rect_stroke(row, 0., egui::Stroke::new(1., paint.focus_over(paint.editor)));
    }
    ui.painter().text(egui::pos2(row.left() + 8., row.center().y), egui::Align2::LEFT_CENTER,
        title, egui::FontId::proportional(13.), paint.fg);
    ui.painter().text(egui::pos2(row.right() - 8., row.center().y), egui::Align2::RIGHT_CENTER,
        count, egui::FontId::proportional(11.), paint.dim);
    response
}
fn category(spec: &SettingSpec) -> usize {
    match spec.key.split('.').next() {
        Some("editor") => 1, Some("workbench") => 2, Some("search") => 4, Some("files") => 5, _ => 3,
    }
}
fn modified(spec: &SettingSpec, workspace: bool, prefs: &Preferences, session: &SessionOverrides) -> bool {
    if workspace { matches!(prefs.origin(spec.key), Layer::Workspace | Layer::WorkspaceLanguage) }
    else { session.has_override(spec.key) }
}
fn setting_name(spec: &SettingSpec) -> String {
    let suffix = spec.key.split('.').skip(1).collect::<Vec<_>>().join(" › ");
    let mut title = String::new();
    for (i, ch) in suffix.chars().enumerate() {
        if i == 0 { title.extend(ch.to_uppercase()); }
        else if ch.is_uppercase() && !title.ends_with(' ') { title.push(' '); title.push(ch); }
        else { title.push(ch); }
    }
    title
}

fn matching<'a>(group: usize, query: &'a SettingsQuery, workspace: bool, prefs: &'a Preferences, next: &'a SessionOverrides) -> impl Iterator<Item=&'static SettingSpec> + 'a {
    let common = (group == COMMON).then(common_settings::specs).into_iter().flatten();
    let ordinary = (group != COMMON).then(|| fe_settings::REGISTRY.iter().filter(move |s| group == 0 || category(s) == group)).into_iter().flatten();
    common.chain(ordinary).filter(move |s| query.matches(s, modified(s, workspace, prefs, next)))
}

fn render_rows(ui: &mut egui::Ui, paint: PaintPalette, prefs: &Preferences, panel: &mut SettingsPanel, next: &mut SessionOverrides, query: &SettingsQuery, theme: ThemeDisplay<'_>) {
    egui::ScrollArea::vertical().id_salt("fe-settings-list").auto_shrink([false, false])
        .show(ui, |ui| {
            let mut shown = 0;
            for &group in &TOC[1..] {
                if panel.group != 0 && panel.group != group { continue; }
                if panel.group == 0 && group == COMMON && !query.empty() { continue; }
                let title = GROUPS[group];
                let specs: Vec<_> = matching(group, query, panel.workspace, prefs, next).collect();
                if specs.is_empty() { continue; }
                ui.add_space(8.);
                ui.label(egui::RichText::new(title).size(14.).strong().color(paint.fg));
                for spec in specs {
                    shown += 1;
                    ui.push_id((group, spec.key), |ui| {
                        let customized = modified(spec, panel.workspace, prefs, next);
                        let response = egui::Frame::none().inner_margin(egui::Margin { left: 14., right: 14., top: 12., bottom: 18. }).show(ui, |ui| {
                            ui.label(egui::RichText::new(setting_name(spec)).strong().size(13.).color(paint.fg)).on_hover_text(spec.key);
                            ui.label(egui::RichText::new(spec.description).size(13.).color(paint.dim));
                            ui.add_space(4.);
                            if !panel.workspace {
                                let mut value = next.values().get(spec.key).expect("registered user value");
                                ui.add_enabled_ui(!panel.transfer.busy(), |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        if value_control(ui, spec.kind, &mut value) {
                                            match next.set(spec.key, value) {
                                                Ok(_) => panel.notice = None,
                                                Err(e) => panel.notice = Some(e.into()),
                                            }
                                        }
                                        if customized && ui.add(egui::Button::new(egui::RichText::new("Reset").size(12.).color(paint.link)).frame(false)).clicked() {
                                            next.reset(spec.key);
                                        }
                                    });
                                });
                            }
                            if let Some(effective) = prefs.values.get(spec.key) {
                                let source = source_label(prefs.origin(spec.key));
                                let prefix = if spec.key == "workbench.colorTheme" { "Configured builtin: " } else { "" };
                                ui.label(egui::RichText::new(format!("{prefix}{} · {source}", value_text(&effective))).size(12.).color(paint.dim));
                            }
                            if matches!(spec.kind,Kind::FontFamily|Kind::FontWeight) {
                                let actual=crate::editor_surface::fonts::label(ui.ctx(),&prefs.values);
                                ui.label(egui::RichText::new(format!("Active editor face: {actual}")).size(12.).color(paint.dim));
                            }
                            if matches!(spec.kind,Kind::FontFamily) && !panel.workspace {
                                ui.add_enabled_ui(!panel.transfer.busy(),|ui|panel.font_transfer.controls(ui,prefs,next,paint));
                            }
                            if spec.key == "workbench.colorTheme" {
                                ui.label(egui::RichText::new(format!("Active rendered theme: {}", theme.active)).size(12.).color(paint.dim));
                                if let Some(local) = theme.local_request {
                                    ui.label(egui::RichText::new(format!("Session local request: {local}")).size(12.).color(paint.dim));
                                    if !panel.workspace && ui.add(egui::Button::new(egui::RichText::new("Use configured builtin").size(12.).color(paint.link)).frame(false)).clicked() {
                                        panel.reset_local_theme = true;
                                    }
                                }
                            }
                        }).response;
                        if customized {
                            ui.painter().vline(response.rect.left() + 2., response.rect.y_range(), egui::Stroke::new(2., paint.accent));
                        }
                    });
                }
            }
            if shown == 0 { ui.label(egui::RichText::new("No settings found.").color(paint.dim)); }
        });
}

fn transfer_controls(ui: &mut egui::Ui, paint: PaintPalette, prefs: &Preferences, panel: &mut SettingsPanel, next: &mut SessionOverrides) {
    ui.add_enabled_ui(!panel.transfer.busy(), |ui| {
        ui.horizontal_wrapped(|ui| {
            let button = |s: &str| egui::Button::new(egui::RichText::new(s.to_owned()).size(12.).color(paint.link)).frame(false);
            if ui.add(button("Open User Profile…")).clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Open one local user settings profile").add_filter("Settings JSON", &["json", "jsonc"]).pick_file() {
                    panel.transfer.start(path, prefs.user_snapshot().clone(), true, ui.ctx().clone());
                }
            }
            if ui.add(button("Export New Profile…")).clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Export user settings (new file only)").set_file_name("fe-settings.json").add_filter("Settings JSON", &["json", "jsonc"]).save_file() {
                    panel.transfer.start(path, prefs.user_snapshot().clone(), false, ui.ctx().clone());
                }
            }
            if ui.add(button("Copy JSON")).clicked() {
                ui.ctx().copy_text(next.json().to_owned());
                panel.notice = Some("Copied explicit user overrides.".into());
            }
            if ui.add_enabled(!next.is_empty(), button("Reset All")).clicked() {
                next.clear();
                panel.notice = Some("User defaults restored.".into());
            }
        });
        egui::CollapsingHeader::new("Import pasted JSONC (base settings only)")
            .id_salt("settings-paste-import").show(ui, |ui| {
                ui.weak("Replaces the session user layer. Unknown keys, invalid values and language groups are excluded.");
                let width = ui.available_width();
                crate::theme_ui::field_on(ui, paint, paint.editor, egui::vec2(width, 64.),
                    egui::TextEdit::multiline(&mut panel.import_text)
                        .desired_width(f32::INFINITY).desired_rows(3)
                        .char_limit(fe_settings::MAX_CONFIG_BYTES)
                        .hint_text(egui::RichText::new(r#"{ "editor.fontSize": 18 }"#).color(paint.quick.placeholder)));
                if crate::theme_ui::button_on(ui, paint, paint.editor, "Replace user overrides", crate::theme_ui::ButtonKind::Primary, !panel.import_text.is_empty()).clicked() {
                    match next.import_jsonc(&panel.import_text) {
                        Ok(issues) => {
                            panel.notice = Some(format!("Base settings imported ({} diagnostics reported).", issues.len()));
                            panel.import_issues = issues.into_iter().take(8).map(|d| format!("{}: {}", d.key.as_deref().unwrap_or("Settings"), d.message)).collect();
                            panel.import_text.clear();
                        }
                        Err(err) => { panel.import_issues.clear(); panel.notice = Some(err.into()); }
                    }
                }
            });
    });
    for message in [panel.transfer.message.as_deref(), panel.notice.as_deref()].into_iter().flatten() {
        ui.label(egui::RichText::new(message).size(12.).color(paint.dim));
    }
    if !panel.import_issues.is_empty() || !panel.transfer.diagnostics.is_empty() {
        egui::CollapsingHeader::new("Import diagnostics").show(ui, |ui| {
            for issue in panel.import_issues.iter().chain(panel.transfer.diagnostics.iter()).take(8) {
                ui.label(egui::RichText::new(issue).size(12.).color(paint.dim));
            }
        });
    }
    if panel.transfer.busy() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(70)); }
}

fn value_text(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Float(n) => n.to_string(),
        SettingValue::Integer(n) => n.to_string(),
        SettingValue::Choice(s) | SettingValue::Text(s) => s.clone(),
    }
}
fn source_label(layer: Layer) -> &'static str {
    match layer {
        Layer::Default => "Default",
        Layer::User => "User session",
        Layer::Workspace => "Workspace",
        Layer::UserLanguage => "User language",
        Layer::WorkspaceLanguage => "Workspace language",
    }
}
fn value_control(ui: &mut egui::Ui, kind: Kind, value: &mut SettingValue) -> bool {
    match (kind, value) {
        (Kind::Bool, SettingValue::Bool(v)) => { let label = if *v { "Enabled" } else { "Disabled" }; ui.checkbox(v, label).changed() }
        (Kind::Float { min, max }, SettingValue::Float(v)) => number_input(ui, v, |n: f64| n.is_finite() && (min..=max).contains(&n)),
        (Kind::Integer { min, max }, SettingValue::Integer(v)) => number_input(ui, v, |n: u64| (min..=max).contains(&n)),
        (Kind::FontFamily | Kind::FontWeight, SettingValue::Text(value)) => {
            let id=ui.id().with("font-request");
            let mut text=if ui.memory(|m|m.has_focus(id)){ui.ctx().data(|d|d.get_temp::<String>(id)).unwrap_or_else(||value.clone())}else{value.clone()};
            let paint=crate::chrome::paint_palette(ui.ctx());
            let width=ui.available_width().clamp(140.,420.);
            let r=crate::theme_ui::field_on(ui,paint,paint.editor,egui::vec2(width,24.),
                egui::TextEdit::singleline(&mut text).id(id).char_limit(fe_settings::MAX_FONT_FAMILY_BYTES));
            let valid=match kind{Kind::FontFamily=>fe_settings::FontFamilies::parse(&text).is_some(),_=>fe_settings::FontWeight::parse(&text).is_some()};
            let changed=r.changed()&&valid&&text!=*value;
            if changed {value.clone_from(&text);}
            if r.has_focus(){ui.ctx().data_mut(|d|d.insert_temp(id,text));}
            else{ui.ctx().data_mut(|d|d.remove::<String>(id));}
            changed
        }
        (Kind::Choice(options), SettingValue::Choice(value)) => {
            let mut changed = false;
            egui::ComboBox::from_id_salt("setting-value").width(180.).selected_text(value.as_str()).show_ui(ui, |ui| {
                for &choice in options { changed |= ui.selectable_value(value, choice.to_owned(), choice).changed(); }
            });
            changed
        }
        _ => false,
    }
}

/// Code-OSS numeric settings use a bounded text input. Incomplete values
/// remain local while focused; only schema-valid parsed values enter Settings.
fn number_input<T>(ui: &mut egui::Ui, value: &mut T, valid: impl Fn(T) -> bool) -> bool
where T: Copy + std::fmt::Display + std::str::FromStr + PartialEq {
    let id = ui.id().with("setting-number");
    let has_focus = ui.ctx().memory(|m| m.has_focus(id));
    let mut text = if has_focus {
        ui.ctx().data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| value.to_string())
    } else {
        value.to_string()
    };
    let paint = crate::chrome::paint_palette(ui.ctx());
    let response = crate::theme_ui::field_on(ui, paint, paint.editor, egui::vec2(180., 24.),
        egui::TextEdit::singleline(&mut text).id(id).char_limit(32));
    let mut changed = false;
    if response.changed() {
        if let Some(parsed) = text.parse::<T>().ok().filter(|n| valid(*n)) {
            changed = *value != parsed;
            *value = parsed;
        }
    }
    if response.has_focus() {
        if text.parse::<T>().ok().is_none_or(|n| !valid(n)) {
            let error = ui.visuals().error_fg_color;
            ui.painter().rect_stroke(response.rect, 2., egui::Stroke::new(1., error));
            let _ = response.clone().on_hover_text("Enter a value within the registered range");
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.ctx().data_mut(|d| d.remove::<String>(id));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_control_accepts_valid_native_text_and_retains_old_value_on_invalid_input() {
        let c = egui::Context::default();
        let mut value = 12u64;
        let id = std::cell::Cell::new(egui::Id::NULL);
        let frame = |value: &mut u64, events, selection: Option<usize>| {
            let _ = c.run(egui::RawInput { focused: true, events, ..Default::default() }, |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    let widget = ui.id().with("setting-number");
                    id.set(widget);
                    if let Some(len) = selection {
                        c.memory_mut(|m| m.request_focus(widget));
                        let mut state = egui::TextEdit::load_state(c, widget).unwrap_or_default();
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0), egui::text::CCursor::new(len)
                        )));
                        state.store(c, widget);
                    }
                    number_input(ui, value, |n| (1..=100).contains(&n));
                });
            });
        };
        frame(&mut value, vec![], None);
        frame(&mut value, vec![egui::Event::Text("25".into())], Some(2));
        assert_eq!(value, 25);
        frame(&mut value, vec![egui::Event::Text("999".into())], Some(2));
        assert_eq!(value, 25);
        assert_eq!(c.data(|d| d.get_temp::<String>(id.get())).as_deref(), Some("999"));
    }

    #[test]
    fn settings_editor_tab_close_is_a_real_pointer_action_at_pinned_tab_height() {
        let c = egui::Context::default();
        workbench_icons::install(&c, egui::FontDefinitions::default());
        let paint = crate::theme_ui::ThemePicker::default().palette();
        let mut prefs = AppPreferences::default();
        prefs.open_settings();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100., 750.));
        let draw = |prefs: &mut AppPreferences, events| c.run(egui::RawInput {
            focused: true, screen_rect: Some(screen), events, ..Default::default()
        }, |c| { egui::CentralPanel::default().frame(egui::Frame::none()).show(c, |ui| prefs.show_settings_editor(ui, paint, "Dark 2026", None)); });
        let shapes = draw(&mut prefs, vec![]).shapes;
        assert!(shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Rect(r) if r.fill == paint.active_tab && r.rect.size() == egui::vec2(136., 35.))));
        assert!(shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Rect(r) if r.fill == paint.list_row_over(paint.editor,false) && r.rect.height() == TOC_HEIGHT)));
        let focused=draw(&mut prefs, vec![]).shapes;
        assert!(focused.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Rect(r) if r.stroke.color == paint.focus_over(paint.quick.input) && r.rect.width()>600.)));
        let position = egui::pos2(122., 17.5);
        let pointer = |pressed| egui::Event::PointerButton { pos: position, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let _ = draw(&mut prefs, vec![egui::Event::PointerMoved(position), pointer(true)]);
        assert!(prefs.settings_open());
        let _ = draw(&mut prefs, vec![pointer(false)]);
        assert!(!prefs.settings_open());
    }
    #[test]
    fn local_theme_status_does_not_masquerade_as_a_configured_builtin() {
        let c=egui::Context::default();
        workbench_icons::install(&c,egui::FontDefinitions::default());
        let paint=crate::theme_ui::ThemePicker::default().palette();
        let mut prefs=AppPreferences::default();
        prefs.open_settings();
        prefs.panel.group=2;
        prefs.panel.search="colorTheme".into();
        let screen=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1100.,750.));
        let out=c.run(egui::RawInput{screen_rect:Some(screen),focused:true,..Default::default()},|c| {
            egui::CentralPanel::default().show(c,|ui|prefs.show_settings_editor(ui,paint,"Imported Midnight",Some("Imported Midnight")));
        });
        fn collect(shape:&egui::epaint::Shape, labels:&mut Vec<String>){
            match shape {
                egui::epaint::Shape::Vec(items)=>for item in items{collect(item,labels);},
                egui::epaint::Shape::Text(text)=>labels.push(text.galley.job.text.clone()),
                _=>{}
            }
        }
        let mut labels=Vec::new();
        for item in out.shapes { collect(&item.shape,&mut labels); }
        assert!(labels.iter().any(|s|s.contains("Configured builtin: Dark 2026")));
        assert!(labels.iter().any(|s|s.contains("Active rendered theme: Imported Midnight")));
        assert!(labels.iter().any(|s|s.contains("Session local request: Imported Midnight")));
    }

    #[test]
    fn opening_and_closing_settings_without_an_edit_changes_no_layer() {
        let c = egui::Context::default();
        workbench_icons::install(&c, egui::FontDefinitions::default());
        let paint = crate::theme_ui::ThemePicker::default().palette();
        let mut prefs = AppPreferences::default();
        prefs.open_settings();
        let generation = prefs.invalidation_generation();
        let draw = |c: &egui::Context, prefs: &mut AppPreferences| {
            egui::CentralPanel::default().show(c, |ui| prefs.show_settings_editor(ui, paint, "Dark 2026", None));
        };
        let output = c.run(egui::RawInput::default(), |c| draw(c, &mut prefs));
        assert!(!output.shapes.is_empty());
        assert!(prefs.settings_open());
        assert!(prefs.user_snapshot().is_empty());
        assert_eq!(generation, prefs.invalidation_generation());
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let _ = c.run(egui::RawInput { focused: true, events: vec![escape], ..Default::default() }, |c| draw(c, &mut prefs));
        assert!(!prefs.settings_open());
        assert_eq!(generation, prefs.invalidation_generation());
        let spec = fe_settings::REGISTRY.iter().find(|s| s.key == "editor.fontSize").unwrap();
        assert!(SettingsQuery::parse("font editor").matches(spec, false));
        assert!(!SettingsQuery::parse("randomxyz").matches(spec, false));
        assert_eq!(setting_name(spec), "Font Size");
        assert_eq!(category(spec), 1);
    }
}

#[cfg(test)]
#[path = "settings_visual_tests.rs"]
mod settings_visual_tests;
