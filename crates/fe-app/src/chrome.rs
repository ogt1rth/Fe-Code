//! Native workbench chrome. Metrics, colors, and active-surface semantics ported
//! from Microsoft's Code-OSS titlebar, activitybar, floatingPanels, editor tabs,
//! sidebar, statusbar and 2026-dark.json; see docs/parity/native-workbench.md.
//! Titlebar and connected editor-tab portions additionally adapt RSCode (Artur Rok),
//! dafea1fcdf7d9282d90fbd74d361bcbfd6827402, native/crates/app/src/workbench.rs
//! and workbench/editor_view.rs + editor_view/tab_scroll.rs. Apache-2.0 and
//! upstream Code-OSS MIT notices: docs/parity/rscode-reference/{LICENSE,NOTICE}.txt.
//! Fe changes: GPUI flex/strip geometry translated to bounded egui layout
//! and native copy/view IDs, commands and local interaction state.
use super::*;
use egui::{pos2, vec2, Align2, FontId, Pos2, Rect, Response, Sense};
#[path = "chrome/title_geometry.rs"]
mod title_geometry;
#[path = "chrome/tab_geometry.rs"]
mod tab_geometry;
pub fn store_palette(c: &egui::Context, p: theme_ui::PaintPalette) {
    let [scrollbar, scrollbar_hover, scrollbar_active] = p.scrollbars_over(p.editor);
    c.data_mut(|d| {
        d.insert_temp(egui::Id::new("fe.paint.palette"), p);
        d.insert_temp(egui::Id::new("fe.editor.decor"), [p.whitespace, p.guide]);
        d.insert_temp(
            egui::Id::new("fe.active.line.paint"),
            [
                p.line_highlight,
                p.inactive_line,
                p.line_border,
                p.active_gutter,
            ],
        );
        d.insert_temp(
            egui::Id::new("fe.editor.paint"),
            [
                p.editor_fg,
                p.selection,
                p.gutter,
                p.caret,
                scrollbar,
                scrollbar_hover,
                scrollbar_active,
            ],
        );
    });
}
pub fn paint_palette(c: &egui::Context) -> theme_ui::PaintPalette {
    c.data(|d| d.get_temp(egui::Id::new("fe.paint.palette")))
        .unwrap_or_else(|| {
            static DEFAULT: std::sync::OnceLock<theme_ui::PaintPalette> =
                std::sync::OnceLock::new();
            *DEFAULT.get_or_init(|| theme_ui::ThemePicker::default().palette())
        })
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TreeSelection {
    None,
    Active,
    Focused,
}
pub fn font_setup(c: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    super::editor_surface::fonts::base(&mut defs);
    super::workbench_icons::install(c, defs);
    let mut s = (*c.style()).clone();
    s.text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(13.));
    s.text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(13.));
    s.text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.));
    s.text_styles
        .insert(egui::TextStyle::Monospace, FontId::monospace(12.));
    s.spacing.item_spacing = vec2(3., 3.);
    s.spacing.button_padding = vec2(5., 2.);
    c.set_style(s);
}
fn text(ui: &egui::Ui, p: Pos2, s: impl ToString, size: f32, col: C) {
    ui.painter()
        .text(p, Align2::LEFT_CENTER, s, FontId::proportional(size), col);
}
fn icon(ui: &egui::Ui, p: Pos2, name: &str, size: f32, col: C) {
    super::workbench_icons::paint(ui, p, name, size, col)
}
// Ported action strip needs separate active/enabled states and glyph sizing.
#[allow(clippy::too_many_arguments)]
fn chip(
    ui: &mut egui::Ui,
    r: Rect,
    id: impl std::hash::Hash,
    name: &str,
    tip: &str,
    active: bool,
    enabled: bool,
    size: f32,
) -> Response {
    let palette = paint_palette(ui.ctx());
    let resp = ui
        .interact(
            r,
            ui.make_persistent_id(id),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        )
        .on_hover_text(tip);
    if active || (enabled && resp.hovered()) {
        ui.painter().rect_filled(r, 4., palette.chip_selected);
    }
    icon(
        ui,
        r.center(),
        name,
        size,
        if !enabled {
            palette.disabled
        } else if active {
            palette.fg
        } else {
            palette.dim
        },
    );
    resp
}
fn boxat(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn frame(bg: C) -> egui::Frame {
    egui::Frame::none().fill(bg)
}
fn side_part(id: &'static str, right: bool) -> egui::SidePanel {
    if right {
        egui::SidePanel::right(id)
    } else {
        egui::SidePanel::left(id)
    }
}
fn cluster_edges(round_left: bool) -> egui::Rounding {
    let (a, b) = if round_left { (8., 0.) } else { (0., 8.) };
    egui::Rounding {
        nw: a,
        sw: a,
        ne: b,
        se: b,
    }
}
impl App {
    pub fn title_ui(&mut self, c: &egui::Context) {
        let palette = self.theme.palette();
        egui::TopBottomPanel::top("wb-title")
            .exact_height(fe_ui_layout::TITLEBAR_HEIGHT)
            .frame(frame(palette.title))
            .show(c, |ui| {
                // RSCode titlebar flex contract, retaining Fe's commands,
                // native frame controls, independent engine and identity.
                let geometry=title_geometry::TitleGeometry::new(ui.max_rect(),cfg!(target_os="macos"));
                #[cfg(test)]
                c.data_mut(|d|d.insert_temp(egui::Id::new("fe.title.actual_geometry"),geometry.clone()));
                for (index,drag_rect) in geometry.drag.into_iter().enumerate() {
                    if let Some(drag_rect)=drag_rect {
                        let drag=ui.interact(drag_rect,ui.id().with(("drag-window",index)),Sense::click_and_drag());
                        if drag.drag_started(){c.send_viewport_cmd(egui::ViewportCommand::StartDrag);}
                        if drag.double_clicked(){c.send_viewport_cmd(egui::ViewportCommand::Maximized(!c.input(|i|i.viewport().maximized.unwrap_or(false))));}
                    }
                }
                for (j,(glyph,direction,action,title)) in [
                    ("arrow-left",-1isize,Action::NavigateBack,"Go Back"),
                    ("arrow-right",1,Action::NavigateForward,"Go Forward"),
                ].into_iter().enumerate(){
                    let Some(rect)=geometry.navigation[j]else{continue;};
                    let enabled=self.can_navigate_title(direction);
                    let response=chip(ui,rect,("navigation-history",j),glyph,&self.keys.tooltip(title,action),false,enabled,16.);
                    response.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,enabled,title));
                    if response.has_focus()&&enabled{ui.painter().rect_stroke(rect,4.,Stroke::new(1.,palette.focus_over(palette.title)));}
                    if response.clicked(){self.navigate_title(direction);}
                }
                if let Some(search)=geometry.search {
                    let label=self.root.as_ref().and_then(|w|w.root().file_name()).and_then(|n|n.to_str()).unwrap_or("Search")
                        .replace("\r\n","⏎").replace(['\r','\n'],"⏎");
                    let search_r=ui.interact(search,ui.id().with("command-center"),Sense::click())
                        .on_hover_text(format!("{} · {} · {}",label,self.keys.tooltip("Quick Open",Action::QuickOpen),self.keys.tooltip("Command Palette",Action::Commands)));
                    search_r.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,true,format!("Quick Open: {label}")));
                    let border=if search_r.has_focus(){palette.focus_over(palette.title)}else if search_r.hovered(){palette.command_center.hover_border}else{palette.command_center.border};
                    ui.painter().rect(search,title_geometry::COMMAND_RADIUS,if search_r.hovered(){palette.command_center.hover}else{palette.command_center.background},Stroke::new(1.,border));
                    // RSCode reserves 8px in the command center. Preserve
                    // the Fe search affordance within that padding; the
                    // label truncates by clip rather than spilling onto the
                    // navigation or layout controls.
                    let fg=if search_r.hovered(){palette.command_center.hover_foreground}else{palette.command_center.foreground};
                    let content=search.shrink2(vec2(8.,1.)).intersect(geometry.bar);
                    if content.width()>0. && content.height()>0. {
                        let paint=ui.painter().with_clip_rect(content);
                        let icon_size=14.;
                        let gal=paint.layout_no_wrap(label,FontId::proportional(12.),fg);
                        let spacing=5.;
                        let combined=(icon_size+spacing+gal.size().x).min(content.width());
                        let x=content.center().x-combined/2.;
                        if content.width()>=icon_size {icon(ui,pos2(x+icon_size/2.,search.center().y),"search",icon_size,fg.gamma_multiply(0.8));}
                        let label_clip=Rect::from_min_max(pos2((x+icon_size+spacing).min(content.right()),content.top()),content.max);
                        if label_clip.width()>0. {
                            paint.with_clip_rect(label_clip).galley(pos2(label_clip.left(),search.center().y-gal.size().y/2.),gal,fg);
                        }
                    }
                    if search_r.clicked(){self.palette(Overlay::Files)}
                }
                let primary_right=self.prefs.values.side_bar_location==fe_settings::SideBarLocation::Right;
                let controls=[
                    ("comment-discussion",Action::ChatOpen,"Open Chat",self.title_state.secondary&&self.agent.open),
                    ("layout",Action::CustomizeLayout,"Customize Layout",self.title_state.customize),
                    (if primary_right{"layout-sidebar-right"}else{"layout-sidebar-left"},Action::Side,"Toggle Primary Side Bar",self.side),
                    ("layout-panel",Action::Panel,"Toggle Panel",self.panel),
                    (if primary_right{"layout-sidebar-left"}else{"layout-sidebar-right"},Action::ToggleSecondary,"Toggle Secondary Side Bar",self.title_state.secondary),
                ];
                for (j,(glyph,action,label,state)) in controls.into_iter().enumerate(){
                    let Some(rect)=geometry.actions[j]else{continue;};
                    let response=chip(ui,rect,("title-layout",j),glyph,&self.keys.tooltip(label,action),state,true,16.);
                    response.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::Button,true,state,label));
                    if response.has_focus(){ui.painter().rect_stroke(rect,4.,Stroke::new(1.,palette.focus_over(palette.title)));}
                    if response.clicked(){self.act(action);}
                }
            });
    }
    /// Real built-in secondary pane. The Outline is moved rather than drawn
    /// twice; proprietary chat/service views are not fabricated.
    pub fn secondary_ui(&mut self,c:&egui::Context){
        if !self.title_state.secondary{return;}
        let p=self.theme.palette();let right=self.prefs.values.side_bar_location==fe_settings::SideBarLocation::Left;
        let bottom_gap=if self.panel&&self.panel_dock.position()==panel_dock::PanelPosition::Bottom&&self.panel_dock.spans_side(right){0.}else{4.};
        let (pane_id,preferred,min,max)=if self.agent.open{("wb-agent-chat",(c.screen_rect().width()*0.34).min(400.),220.,560.)}else{("wb-secondary",(c.screen_rect().width()*0.22).min(260.),140.,420.)};
        side_part(pane_id,right).default_width(preferred).width_range(min..=max).resizable(true)
            .frame(egui::Frame::none().fill(p.sidebar).rounding(8.).stroke(Stroke::new(1.,p.edge)).outer_margin(egui::Margin{left:if right{0.}else{4.},right:if right{4.}else{0.},top:0.,bottom:bottom_gap}))
            .show(c,|ui|{
                let hdr=ui.allocate_exact_size(vec2(ui.available_width(),32.),Sense::hover()).0;
                let outline=boxat(hdr.left()+6.,hdr.top()+3.,58.,26.);
                let chat=boxat(hdr.left()+66.,hdr.top()+3.,50.,26.);
                for (rect,label,active,id) in [(outline,"Outline",!self.agent.open,"secondary-outline"),(chat,"Chat",self.agent.open,"secondary-chat")]{
                    let r=ui.interact(rect,ui.id().with(id),Sense::click());
                    r.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,true,active,label));
                    if r.hovered()||active{ui.painter().rect_filled(rect,4.,p.hover_over(p.sidebar));}
                    ui.painter().text(rect.center(),Align2::CENTER_CENTER,label,FontId::proportional(12.),p.fg);
                    if active{ui.painter().hline(rect.x_range(),rect.bottom(),Stroke::new(1.,p.focus_over(p.sidebar)));}
                    if r.clicked(){if label=="Chat"{self.agent.focus();self.focus_editor=false;}else{self.agent.open=false;}}
                }
                if chip(ui,boxat(hdr.right()-29.,hdr.center().y-11.,24.,22.),"secondary-close","close","Close Secondary Side Bar",false,true,16.).clicked(){self.title_state.secondary=false;}
                if self.agent.open {
                    let write_blocked=self.multi_root.is_active() || self.tree_scope_lost || self.tabs.iter().any(|t|t.model.doc.is_dirty()||t.disk_state.is_some()) || self.small_ime.active() || self.active_virtual_composing();
                    self.agent.show(ui,self.root.as_ref(),p,write_blocked);
                    if self.agent.take_scm_review(){self.mode=Mode::Scm;self.side=true;}
                }
                else {
                    let current=self.current.and_then(|i|self.tabs.get(i)).and_then(|t|editor_ops::language_input_at(t,self.active_input_selection(ui.ctx(),false).1));
                    if let Some(range)=self.outline.show(ui,current){if let Some((_,doc,_))=current{if let (Ok(a),Ok(b))=(doc.byte_to_char(range.start),doc.byte_to_char(range.end)){self.select=Some((a,b));self.focus_editor=true;}}}
                }
            });
    }
    pub fn show_layout_customization(&mut self,c:&egui::Context){
        if !self.title_state.customize{return;}
        let p=self.theme.palette();let mut opened=true;
        egui::Window::new("Customize Layout").id(egui::Id::new("fe-layout-customize")).open(&mut opened).collapsible(false).resizable(false).anchor(Align2::RIGHT_TOP,vec2(-12.,40.))
            .frame(egui::Frame::window(&c.style()).fill(p.widget).rounding(6.).stroke(Stroke::new(1.,p.edge)))
            .show(c,|ui|{
                ui.set_min_width(230.);
                ui.label(egui::RichText::new("Visibility").strong());
                ui.checkbox(&mut self.title_state.activity,"Activity Bar");
                ui.checkbox(&mut self.side,"Primary Side Bar");
                ui.checkbox(&mut self.title_state.secondary,"Secondary Side Bar (Outline)");
                ui.checkbox(&mut self.panel,"Panel");
                let mut bar=self.prefs.values.status_bar_visible;
                if ui.checkbox(&mut bar,"Status Bar").changed(){self.prefs.set_session_status_bar_visible(bar);}
                ui.separator();ui.label(egui::RichText::new("Primary Side Bar Position").strong());
                let right=self.prefs.values.side_bar_location==fe_settings::SideBarLocation::Right;
                ui.horizontal(|ui|{
                    if ui.selectable_label(!right,"Left").clicked(){self.set_primary_sidebar_location(false);}
                    if ui.selectable_label(right,"Right").clicked(){self.set_primary_sidebar_location(true);}
                });
                ui.separator();ui.label(egui::RichText::new("Panel Position").strong());
                ui.horizontal_wrapped(|ui|{
                    use panel_dock::PanelPosition::*;
                    for (position,action,label) in [(Left,Action::PanelLeft,"Left"),(Right,Action::PanelRight,"Right"),(Top,Action::PanelTop,"Top"),(Bottom,Action::PanelBottom,"Bottom")]{if ui.selectable_label(self.panel_dock.position()==position,label).clicked(){self.act(action);}}
                });
                ui.label(egui::RichText::new("Panel Alignment").strong());
                ui.horizontal_wrapped(|ui|{
                    use panel_dock::PanelAlignment::*;
                    for (alignment,action,label) in [(Left,Action::AlignPanelLeft,"Left"),(Right,Action::AlignPanelRight,"Right"),(Center,Action::AlignPanelCenter,"Center"),(Justify,Action::AlignPanelJustify,"Justify")]{if ui.selectable_label(self.panel_dock.alignment()==alignment,label).clicked(){self.act(action);}}
                });
            });
        if !opened || c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)){self.title_state.customize=false;}
    }
    pub fn status_ui(&mut self, c: &egui::Context) {
        let palette = self.theme.palette();
        egui::TopBottomPanel::bottom("wb-status")
            .exact_height(fe_ui_layout::STATUS_HEIGHT + 6.)
            .frame(frame(palette.status))
            .show(c, |ui| {
                let r = ui.max_rect();
                let y = r.top() + 11.;
                let rr = boxat(r.left() + 4., r.top(), 28., 22.);
                if chip(
                    ui,
                    rr,
                    "workspace-info",
                    "remote",
                    "Local workspace · no remote connection",
                    false,
                    true,
                    15.,
                )
                .clicked()
                {
                    self.status = "Local filesystem · no remote connection".into();
                    self.panel = true
                }
                let s = boxat(rr.right() + 2., r.top(), 70., 22.);
                if ui
                    .interact(s, ui.id().with("status-output"), Sense::click())
                    .on_hover_text("Show workbench output")
                    .clicked()
                {
                    self.panel = true
                }
                icon(ui, pos2(s.left() + 8., y), "window", 13., palette.dim);
                text(ui, pos2(s.left() + 20., y), "Local", 12., palette.fg);
                let counts = self.language.problem_counts();
                let indicator = boxat(r.left() + 106., r.top(), 82., 22.);
                if ui
                    .interact(indicator, ui.id().with("status.problems"), Sense::click())
                    .on_hover_text(self.keys.tooltip("Problems", Action::Problems))
                    .clicked()
                {
                    self.act(Action::Problems);
                }
                icon(
                    ui,
                    pos2(indicator.left() + 7., y),
                    "error",
                    13.,
                    palette.status_fg,
                );
                text(
                    ui,
                    pos2(indicator.left() + 17., y),
                    counts.errors,
                    12.,
                    palette.status_fg,
                );
                icon(
                    ui,
                    pos2(indicator.left() + 42., y),
                    "warning",
                    13.,
                    palette.status_fg,
                );
                text(
                    ui,
                    pos2(indicator.left() + 52., y),
                    counts.warnings,
                    12.,
                    palette.status_fg,
                );
                let grammar = self.current.and_then(|i| self.tabs.get(i)).and_then(|t| {
                    self.textmate.for_revision(
                        t.id,
                        t.model.doc.instance_id(),
                        t.model.doc.change_epoch(),
                        t.path.as_deref()?,
                        self.theme.theme_key(),
                    )
                });
                let lang = grammar.map(|h| h.label.as_str()).unwrap_or_else(|| {
                    self.current.map_or("Plain Text", |i| {
                        fe_syntax::Language::from_path(
                            self.tabs[i].path.as_deref().unwrap_or(Path::new("")),
                        )
                        .name()
                    })
                });
                let labels = [
                    format!("Ln {}, Col {}", self.line, self.col),
                    if self.prefs.values.insert_spaces {
                        format!("Spaces: {}", self.prefs.values.tab_size)
                    } else {
                        format!("Tab Size: {}", self.prefs.values.tab_size)
                    },
                    "UTF-8".into(),
                    self.current
                        .and_then(|i| self.tabs.get(i))
                        .map_or("", |t| {
                            if t.model.doc.preferred_eol() == "\r\n" {
                                "CRLF"
                            } else {
                                "LF"
                            }
                        })
                        .into(),
                    lang.into(),
                ];
                // Do not identify a recognized grammar as a running language server.
                let grammar_status = grammar.map(|h| {
                    let mut details = format!(
                        "{} syntax · {} · {} bytes highlighted",
                        h.label, h.backend, h.covered_bytes
                    );
                    if let Some(limit) = &h.limited {
                        details.push_str(&format!("\nLimited: {limit}"));
                    }
                    if !h.issues.is_empty() {
                        details.push_str(&format!(
                            "\n{} grammar diagnostic(s): {}",
                            h.issues.len(),
                            h.issues[0]
                        ));
                    }
                    details
                });
                let mut x = r.right() - 32.;
                let has_editor = self.current.is_some();
                for (index, s) in labels.iter().enumerate().rev().filter(|_| has_editor) {
                    let g = ui.painter().layout_no_wrap(
                        s.clone(),
                        FontId::proportional(12.),
                        palette.fg,
                    );
                    x -= g.size().x + 15.;
                    if index == 4 {
                        if let Some(note) = &grammar_status {
                            let bounds = Rect::from_center_size(
                                pos2(x + g.size().x * 0.5, y),
                                vec2(g.size().x + 8., 21.),
                            );
                            ui.interact(
                                bounds,
                                ui.id().with("status.language.syntax"),
                                Sense::hover(),
                            )
                            .on_hover_text(note.as_str());
                        }
                    }
                    if index == 0 && self.current.is_some() {
                        let bounds = Rect::from_center_size(
                            pos2(x + g.size().x * 0.5, y),
                            vec2(g.size().x + 8., 21.),
                        );
                        let response = ui
                            .interact(bounds, ui.id().with("status.gotoLine"), Sense::click())
                            .on_hover_text(self.keys.tooltip("Go to Line/Column", Action::GoTo));
                        if response.hovered() {
                            ui.painter().rect_filled(bounds, 3., palette.hover);
                        }
                        if response.clicked() {
                            self.act(Action::GoTo);
                        }
                    }
                    ui.painter()
                        .galley(pos2(x, y - g.size().y * 0.5), g, palette.fg);
                }
                if chip(
                    ui,
                    boxat(r.right() - 27., r.top(), 23., 22.),
                    "show-notices",
                    "bell",
                    "Latest workbench message",
                    false,
                    true,
                    15.,
                )
                .clicked()
                {
                    self.panel = !self.panel
                }
            });
    }
    pub fn rail_ui(&mut self, c: &egui::Context) {
        let palette = self.theme.palette();
        let right = self.prefs.values.side_bar_location == fe_settings::SideBarLocation::Right;
        side_part("wb-rail", right)
            .exact_width(fe_ui_layout::ACTIVITY_WIDTH)
            .resizable(false)
            .frame(frame(palette.rail))
            .show(c, |ui| {
                let r = ui.max_rect();
                let card = Rect::from_min_max(
                    r.min + vec2(if right { 0. } else { 4. }, 0.),
                    r.max - vec2(if right { 4. } else { 0. }, 4.),
                );
                ui.painter().rect(
                    card,
                    cluster_edges(!right),
                    palette.rail,
                    Stroke::new(1., palette.edge),
                );
                for (j, (sym, tip, mode)) in [
                    ("files", self.keys.tooltip("Explorer",Action::Explore), Some(Mode::Explorer)),
                    ("search", self.keys.tooltip("Search",Action::Search), Some(Mode::Search)),
                    ("source-control", "Source Control".into(), Some(Mode::Scm)),
                    (
                        "debug-alt",
                        "Run and Debug".into(),
                        Some(Mode::Debug),
                    ),
                    (
                        "extensions",
                        self.keys.tooltip("Extensions",Action::Extensions),
                        Some(Mode::Extensions),
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let rr = Rect::from_center_size(
                        pos2(card.center().x, card.top() + 24. + 44. * j as f32),
                        vec2(36., 36.),
                    );
                    if chip(
                        ui,
                        rr,
                        ("rail", j),
                        sym,
                        &tip,
                        self.side && mode == Some(self.mode),
                        mode.is_some(),
                        24.,
                    )
                    .clicked()
                    {
                        if let Some(m) = mode {
                            let prev = self.mode;
                            self.mode = m;
                            self.side = !(self.side && prev == m);
                            if self.side && m == Mode::Explorer && !self.multi_root.is_active() {
                                self.focus_explorer=true;
                                self.focus_editor=false;
                            }
                            if self.side && m == Mode::Search {
                                self.focus = true
                            }
                            if self.side && m == Mode::Scm {
                                if let Some(w) = &self.root {
                                    match multiroot_guard::verify(&self.multi_root, w.root()) {
                                        Ok(()) => {
                                            if let Some(binding)=self.selected_root_binding {self.scm.refresh(w.root(),Some(binding));}else{self.status="Workspace identity unavailable, reopen the folder before using Git.".into();}
                                        },
                                        Err(e) => self.status = e,
                                    }
                                }
                            }
                        }
                    }
                }
                let b = Rect::from_center_size(
                    pos2(card.center().x, card.bottom() - 24.),
                    vec2(36., 36.),
                );
                if chip(
                    ui,
                    b,
                    "manage",
                    "settings-gear",
                    "Manage: Command Palette",
                    false,
                    true,
                    24.,
                )
                .clicked()
                {
                    self.palette(Overlay::Commands)
                }
            });
    }
    pub fn tree_row(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        depth: usize,
        dir: bool,
        visible: bool,
        selection: TreeSelection,
    ) -> bool {
        let palette = self.theme.palette();
        let (w, r) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::click());
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        explorer_view::paint_entry(ui, w, &name, depth, dir.then_some(visible), selection, r.hovered(), palette);
        r.context_menu(|ui| {
            if ui.button("Rename / move…").clicked() {
                ui.close_menu();
                self.file_prompt(file_actions::Operation::Rename, path)
            }
            if dir {
                if ui.button("Find in Folder...").clicked() {
                    ui.close_menu();
                    if let Some(owner)=self.root.clone(){self.find_in_explorer_folder(owner,path);}
                }
                if ui.button("New File…").clicked() {
                    ui.close_menu();
                    self.file_prompt(file_actions::Operation::File, path)
                }
                if ui.button("New Folder…").clicked() {
                    ui.close_menu();
                    self.file_prompt(file_actions::Operation::Folder, path)
                }
            }
        });
        r.clicked()
    }
    pub fn side_ui(&mut self, c: &egui::Context) {
        let palette = self.theme.palette();
        if !self.side {
            return;
        }
        let right = self.prefs.values.side_bar_location == fe_settings::SideBarLocation::Right;
        side_part("wb-sidebar", right)
            .default_width((c.screen_rect().width() * 0.25).min(300.))
            .width_range(170.0..=560.)
            .resizable(true)
            .frame(frame(palette.sidebar))
            .show(c, |ui| {
                let r = ui.max_rect();
                let gap=if self.panel&&self.panel_dock.position()==panel_dock::PanelPosition::Bottom&&self.panel_dock.spans_side(right){0.}else{4.};
                let card = Rect::from_min_max(r.min, r.max - vec2(0., gap));
                ui.painter().rect(
                    card,
                    cluster_edges(right),
                    palette.sidebar,
                    Stroke::new(1., palette.edge),
                );
                ui.spacing_mut().item_spacing.y = 0.;
                let hdr = ui
                    .allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover())
                    .0;
                text(
                    ui,
                    pos2(hdr.left() + 12., hdr.center().y),
                    match self.mode {
                        Mode::Extensions => "Extensions",
                        Mode::Explorer => "Explorer",
                        Mode::Search => "Search",
                        Mode::Scm => "Source Control",
                        Mode::Debug => "Run and Debug",
                    },
                    12.,
                    palette.fg,
                );
                if self.mode==Mode::Search {self.search_header_actions(ui,hdr);}
                if self.mode == Mode::Extensions {
                    self.extensions.show_header_actions(ui, hdr, palette);
                } else if chip(
                    ui,
                    boxat(hdr.right() - 31., hdr.center().y - 11., 24., 22.),
                    "sidebar-actions",
                    "ellipsis",
                    "Show Commands",
                    false,
                    true,
                    16.,
                )
                .clicked()
                {
                    self.palette(Overlay::Commands)
                }
                if let Some(scope) = self.multi_root.scope_label() {
                    if self.mode == Mode::Search {
                        if let Some(roots) = self.multi_root.search_roots() {
                            ui.small(format!("Search in {} approved folders", roots.roots().len()))
                                .on_hover_text("Each match is labeled with its workspace folder.");
                        }
                    } else if self.mode == Mode::Scm {
                        ui.small(scope).on_hover_text("Source Control uses the active approved folder.");
                    }
                } else if !self.multi_root.message().is_empty() {
                    ui.small(self.multi_root.message());
                }
                ui.spacing_mut().item_spacing.y = 0.;
                match self.mode {
                    Mode::Explorer => {
                        self.explorer_header(ui, palette);
                        // Code-OSS outline.contribution: collapsed by default, order
                        // after folders, relative weight 30. Opening the pane reads
                        // symbols from the selected document; it never opens a file.
                        let height = ui.available_height().max(0.);
                        let outline_height = if self.outline_open && !self.title_state.secondary {
                            (height * 0.3).clamp(60., 280.).min((height - 28.).max(0.))
                        } else {
                            0.
                        };
                        let tree_height = if self.tree_open {
                            (height - if self.title_state.secondary { 0. } else { 28. } - outline_height - 6.).max(0.)
                        } else {
                            0.
                        };
                        if tree_height > 0. {
                            let (bounds, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), tree_height),
                                Sense::hover(),
                            );
                            let mut tree = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
                            tree.set_clip_rect(bounds.intersect(ui.clip_rect()));
                            if self.multi_root.is_active() {
                                let file = self.current.and_then(|i| self.tabs[i].path.as_deref());
                                self.multi_root.show_explorer(&mut tree, file);
                                if let Some((owner,relative))=self.multi_root.take_folder_search(){self.find_in_explorer_folder(owner,&relative);}
                                if let Some((op, rel)) = self.multi_root.take_file_action() {
                                    self.file_prompt(op, &rel);
                                }
                            } else if self.root.is_some() {
                                self.draw_tree(&mut tree);
                            } else {
                                if explorer_view::empty_folder(&mut tree, palette) {
                                    self.act(Action::Folder);
                                }
                            }
                        }
                        if self.title_state.secondary { return; }
                        let (header, r) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
                        let inset = header.shrink2(vec2(4.,0.));
                        if r.hovered() { ui.painter().rect_filled(inset,4.,palette.hover_over(palette.sidebar)); }
                        ui.painter().hline(
                            inset.x_range(),
                            header.top(),
                            Stroke::new(1., palette.edge),
                        );
                        icon(
                            ui,
                            pos2(header.left() + 12., header.center().y),
                            if self.outline_open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            14.,
                            palette.dim,
                        );
                        text(
                            ui,
                            pos2(header.left() + 23., header.center().y),
                            "Outline",
                            12.,
                            palette.fg,
                        );
                        if r.clicked() {
                            self.outline_open = !self.outline_open;
                            if !self.outline_open && self.palette != Some(Overlay::Symbols) {
                                self.outline.clear();
                            }
                        }
                        if self.outline_open {
                            let current =
                                self.current.and_then(|i| self.tabs.get(i)).and_then(|t| {
                                    editor_ops::language_input_at(
                                        t,
                                        self.active_input_selection(ui.ctx(), false).1,
                                    )
                                });
                            if let Some(range) = self.outline.show(ui, current) {
                                if let Some((_, doc, _)) = current {
                                    if let (Ok(a), Ok(b)) =
                                        (doc.byte_to_char(range.start), doc.byte_to_char(range.end))
                                    {
                                        self.select = Some((a, b));
                                        self.focus_editor = true;
                                    }
                                }
                            }
                        }
                    }
                    Mode::Search => self.draw_search_sidebar(ui),
                    Mode::Extensions => self.extensions.show(ui, &mut self.snippets, &mut self.keys),
                    Mode::Debug => self.debug.show_sidebar(ui),
                    Mode::Scm => self.scm.show(
                        ui,
                        self.root
                            .as_ref()
                            .filter(|_| self.selected_root_binding.is_some())
                            .map(|x| x.root()),
                        self.selected_root_binding,
                        |p| multiroot_guard::verify(&self.multi_root, p),
                    ),
                }
            });
    }
    pub fn tab_strip(&mut self, ui: &mut egui::Ui) {
        let special_active=self.extensions.editor_visible();
        let preferred_split=self.preferred_group_direction();
        let special_title=self.extensions.editor_title().map(str::to_owned);
        let rows = self.tabs.iter().enumerate().map(|(i, copy)| TabStripRow {
            view: copy.id,
            copy_index: i,
            copy,
            active: self.current == Some(i) && !special_active,
        });
        let special=special_title.as_deref().map(|title|SpecialTab{title,active:special_active});
        let result = render_tab_strip_with_special(ui,self.theme.palette(),0,rows,&mut self.last_tab,special,preferred_split);
        if result.special_closed {self.extensions.close_editor();self.focus_editor=self.current.is_some();return;}
        if result.special_activated {self.extensions.focus_editor();self.focus_editor=false;return;}
        #[cfg(test)]
        {
            self.active_tab_visible = result.active_visible;
        }
        // The legacy group has one view per working copy. Never act on an
        // index captured by the strip alone: resolve the exact stable ID.
        let resolve = |tabs: &[model::Tab], target: TabStripTarget| {
            if target.group != 0 || target.view != target.copy_id {
                return None;
            }
            tabs.get(target.copy_index)
                .filter(|t| t.id == target.copy_id)
                .map(|_| target.copy_index)
                .or_else(|| tabs.iter().position(|t| t.id == target.copy_id))
        };
        self.remember_legacy_tab_hits(result.drag_hits);
        if let Some(i)=result.drag_started.and_then(|t|resolve(&self.tabs,t)){
            let id=self.tabs[i].id;
            if let Err(e)=self.begin_legacy_tab_drag(id){self.status=e;}
            return;
        }
        if result.pressed.is_some(){
            // A tab-body press is not text editing; an ensuing real drag
            // can adopt the exact view before any editor consumes input.
            self.focus_editor=false;
            self.small_ime.cancel();
            if let Some(widget)=self.focused_editor_widget(){
                ui.ctx().memory_mut(|m|m.surrender_focus(widget));
            }
        }
        if result
            .split
            .and_then(|t| resolve(&self.tabs, t))
            .is_some_and(|i| Some(i) == self.current)
        {
            self.act(Action::SplitEditor);
            return;
        }
        if let Some(i) = result.activated.and_then(|t| resolve(&self.tabs, t)) {
            self.focus_copy(i);
        }
        if let Some(i) = result.close.and_then(|t| resolve(&self.tabs, t)) {
            self.request_close_tab(i);
        }
    }
}

/// Display one actual group view. The canonical working copy is borrowed; the
/// same copy may appear in more than one group's strip with distinct view IDs.
/// Group IDs and view IDs are stable model identities, not Vec positions.
pub(crate) struct TabStripRow<'a> {
    pub view: u64,
    pub copy_index: usize,
    pub copy: &'a model::Tab,
    pub active: bool,
}

/// A UI intent, never an authorization to discard a copy. Resolve the exact
/// current group/view/copy before applying it; `copy_index` is only a hint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabStripTarget {
    pub group: u64,
    pub view: u64,
    pub copy_id: u64,
    pub copy_index: usize,
}

#[derive(Clone,Copy,Debug)]
pub(crate) struct DragTabHit {
    pub target:TabStripTarget,
    pub index:usize,
    pub rect:Rect,
    pub close:Rect,
}

#[derive(Default)]
pub(crate) struct TabStripResult {
    pub special_activated:bool,
    pub special_closed:bool,
    pub activated: Option<TabStripTarget>,
    pub close: Option<TabStripTarget>,
    pub split: Option<TabStripTarget>,
    pub pressed:Option<TabStripTarget>,
    pub drag_started:Option<TabStripTarget>,
    pub drag_hits:Vec<DragTabHit>,
    pub tab_client:Option<Rect>,
    #[cfg(test)]
    pub(crate) split_rect: Option<Rect>,
    #[cfg(test)]
    pub active_visible: bool,
    #[cfg(test)]
    pub(crate) rendered_tabs: Vec<(TabStripTarget, Rect, Rect)>,
}

#[derive(Clone,Copy)]
pub(crate) struct SpecialTab<'a>{pub title:&'a str,pub active:bool}

/// Actual connected tab-strip painter for a single group. `group` must be an
/// exact stable ID (0 belongs only to the legacy single-group route). Scroll
/// memory and both hit targets are isolated by group and view. The caller owns
/// the last-selected view token for active reveal, not a global tab index.
#[cfg(test)]
pub(crate) fn render_tab_strip<'a>(
    ui: &mut egui::Ui,
    palette: theme_ui::PaintPalette,
    group: u64,
    rows: impl IntoIterator<Item = TabStripRow<'a>>,
    last_selected: &mut Option<u64>,
) -> TabStripResult {
    render_tab_strip_with_special(ui,palette,group,rows,last_selected,None,fe_editor_groups::Direction::Right)
}
pub(crate) fn render_tab_strip_with_special<'a>(ui:&mut egui::Ui,palette:theme_ui::PaintPalette,group:u64,rows:impl IntoIterator<Item=TabStripRow<'a>>,last_selected:&mut Option<u64>,special:Option<SpecialTab<'_>>,preferred:fe_editor_groups::Direction)->TabStripResult{
    let w = ui.available_width();
    // RSCode's actual ordinary connected strip. SCM's separate tab header
    // keeps its existing layout contract until its own source-derived gate.
    let (strip, _) =
        ui.allocate_exact_size(vec2(w, tab_geometry::STRIP_HEIGHT), Sense::hover());
    ui.painter().rect_filled(strip, 0., palette.tab_bar);
    ui.painter().hline(strip.x_range(),strip.bottom(),Stroke::new(1.,palette.edge));
    let mut result = TabStripResult::default();
    let mut selected_rect = None;
    let mut selected_target = None;
    // The actual preferred split action keeps its outside-scroll toolbar,
    // preserving every group/view/working-copy action and clipped hit.
    let tools_width = if strip.width() >= 96. { 29. } else { 0. };
    let tab_client = Rect::from_min_max(strip.min,pos2(strip.max.x-tools_width,strip.max.y));
    let visible_client=tab_client.intersect(ui.clip_rect());
    result.tab_client=Some(visible_client);
    #[cfg(test)]
    let mut observed=vec![];
    let mut child=ui.new_child(egui::UiBuilder::new().id_salt(("connected-tabs-child",group)).max_rect(tab_client));
    child.set_clip_rect(child.clip_rect().intersect(tab_client));
    child.spacing_mut().item_spacing=vec2(0.,0.);
    let rounding=egui::Rounding{nw:5.,ne:5.,sw:0.,se:0.};
    let mut preceding=0.;
    egui::ScrollArea::horizontal()
        .id_salt(("connected-tabs",group))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut child,|ui|{
            ui.horizontal(|ui|{
                for (index,row) in rows.into_iter().enumerate(){
                    let copy=row.copy;
                    let target=TabStripTarget{group,view:row.view,copy_id:copy.id,copy_index:row.copy_index};
                    let name=copy.name();
                    let painted_name=tab_geometry::display_name(&name);
                    let sel=row.active;
                    let fg=if sel{palette.active_tab_fg}else{palette.inactive_tab_fg};
                    let gal=ui.painter().layout_no_wrap(painted_name.clone(),FontId::proportional(13.),fg);
                    let measured=gal.size().x;
                    let width=tab_geometry::fit_width(measured,visible_client.width());
                    if width<=0. {
                        if sel{selected_target=Some(target);}
                        continue;
                    }
                    let (r,_)=ui.allocate_exact_size(vec2(width,tab_geometry::STRIP_HEIGHT),Sense::hover());
                    let rects=tab_geometry::tab_rects(r);
                    let resp=ui.interact(rects.body,ui.make_persistent_id(("tab-body",group,row.view)),Sense::click_and_drag());
                    resp.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,ui.is_enabled(),sel,&name));
                    if sel{
                        tab_geometry::reveal(ui,group,row.view,visible_client,r,preceding,last_selected);
                        selected_rect=Some(r);
                        selected_target=Some(target);
                    }
                    preceding+=width;
                    let hit=r.intersect(ui.clip_rect()).intersect(visible_client);
                    let hovered=resp.hovered()||(hit.is_positive()&&ui.rect_contains_pointer(hit));
                    if (sel&&tab_geometry::show_connected_fill(r,visible_client))||(!sel&&hovered){
                        ui.painter().rect_filled(r.shrink2(vec2(1.,0.)),rounding,if sel{palette.active_tab}else{palette.tab});
                    }
                    ui.painter().vline(r.right(),r.y_range(),Stroke::new(1.,palette.edge));
                    if let Some(center)=rects.icon{
                        seti::paint(ui,center,&name,palette);
                    }
                    if let Some(label)=rects.label{
                        tab_geometry::paint_label(ui,label,&painted_name,gal,fg);
                    }
                    if resp.has_focus(){
                        ui.painter().rect_stroke(rects.body,4.,Stroke::new(1.,palette.focus_over(palette.tab_bar)));
                    }
                    // The actual stable close action has its own hit and
                    // keyboard stop, even if an inactive glyph is hidden.
                    // Clip input to the real client; no stale/offscreen hit.
                    let close_hit=rects.close.map(|close|close.intersect(hit)).filter(|r|r.is_positive());
                    if let (Some(close_rect),Some(clipped))=(rects.close,close_hit){
                        let close=ui.interact(clipped,ui.make_persistent_id(("close-tab",group,row.view)),Sense::click());
                        close.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,ui.is_enabled(),format!("Close {name}")));
                        tab_geometry::paint_close(ui,close_rect,&close,palette,sel,hovered,copy.model.doc.is_dirty());
                        tab_geometry::paint_tooltip(ui,&close,clipped,None,"Close editor",palette);
                        if (close.clicked()||close.middle_clicked())&&tab_geometry::accepts_close_click(&close,clipped){result.close=Some(target);}
                    }
                    if tab_geometry::label_clipped(rects,hit,measured){
                        tab_geometry::paint_tooltip(ui,&resp,hit,close_hit,&name,palette);
                    }
                    let right=close_hit.unwrap_or(Rect::NOTHING);
                    if hit.is_positive(){
                        result.drag_hits.push(DragTabHit{target,index,rect:hit,close:right});
                        let started_in_body=ui.input(|i|i.pointer.press_origin().is_some_and(|p|tab_geometry::body_contains(hit,close_hit,p)));
                        if started_in_body&&ui.input(|i|i.pointer.primary_pressed()){result.pressed=Some(target);}
                        if started_in_body&&resp.drag_started_by(egui::PointerButton::Primary){result.drag_started=Some(target);}
                    }
                    if tab_geometry::accepts_body_click(&resp,hit,close_hit){
                        if resp.middle_clicked(){result.close=Some(target);}
                        if resp.clicked(){result.activated=Some(target);}
                    }
                    #[cfg(test)]
                    {
                        result.rendered_tabs.push((target,r,right));
                        observed.push(tab_geometry::ObservedTab{target:Some(target),slot:r,rects,measured});
                    }
                }
                if let Some(SpecialTab{title,active})=special{
                    let display=tab_geometry::display_name(title);
                    let fg=if active{palette.active_tab_fg}else{palette.inactive_tab_fg};
                    let gal=ui.painter().layout_no_wrap(display.clone(),FontId::proportional(13.),fg);
                    let measured=gal.size().x;
                    let width=tab_geometry::fit_width(measured,visible_client.width());
                    if width>0. {
                        let (rect,_)=ui.allocate_exact_size(vec2(width,tab_geometry::STRIP_HEIGHT),Sense::hover());
                        let rects=tab_geometry::tab_rects(rect);
                        let body=ui.interact(rects.body,ui.make_persistent_id(("extension-editor-tab",group)),Sense::click());
                        body.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,ui.is_enabled(),active,title));
                        let hit=rect.intersect(ui.clip_rect()).intersect(visible_client);
                        let hovered=body.hovered()||(hit.is_positive()&&ui.rect_contains_pointer(hit));
                        if (active&&tab_geometry::show_connected_fill(rect,visible_client))||(!active&&hovered){
                            ui.painter().rect_filled(rect.shrink2(vec2(1.,0.)),rounding,if active{palette.active_tab}else{palette.tab});
                        }
                        ui.painter().vline(rect.right(),rect.y_range(),Stroke::new(1.,palette.edge));
                        if let Some(center)=rects.icon{icon(ui,center,"extensions",16.,palette.icon);}
                        if let Some(label)=rects.label{tab_geometry::paint_label(ui,label,&display,gal,fg);}
                        if body.has_focus(){ui.painter().rect_stroke(rects.body,4.,Stroke::new(1.,palette.focus_over(palette.tab_bar)));}
                        let close_hit=rects.close.map(|close|close.intersect(hit)).filter(|r|r.is_positive());
                        if let (Some(close_rect),Some(clipped))=(rects.close,close_hit){
                            let close=ui.interact(clipped,ui.make_persistent_id(("close-extension-editor",group)),Sense::click());
                            close.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,ui.is_enabled(),"Close Extension Editor"));
                            tab_geometry::paint_close(ui,close_rect,&close,palette,active,hovered,false);
                            tab_geometry::paint_tooltip(ui,&close,clipped,None,"Close Extension Editor",palette);
                            if (close.clicked()||close.middle_clicked())&&tab_geometry::accepts_close_click(&close,clipped){result.special_closed=true;}
                        }
                        if tab_geometry::label_clipped(rects,hit,measured){
                            tab_geometry::paint_tooltip(ui,&body,hit,close_hit,title,palette);
                        }
                        if tab_geometry::accepts_body_click(&body,hit,close_hit){
                            if body.clicked(){result.special_activated=true;}
                            if body.middle_clicked(){result.special_closed=true;}
                        }
                        if active{
                            tab_geometry::reveal(ui,group,u64::MAX,visible_client,rect,preceding,last_selected);
                            selected_rect=Some(rect);selected_target=None;
                        }
                        preceding+=width;
                        #[cfg(test)]
                        observed.push(tab_geometry::ObservedTab{target:None,slot:rect,rects,measured});
                    }
                }
                // Give the final revealed tab's connected shoulder room
                // before the independent split toolbar, not over its hits.
                if preceding>0.{ui.add_space(tab_geometry::SHOULDER_RADIUS);}
            });
        });
    #[cfg(test)]
    {
        result.active_visible=selected_rect.is_some_and(|r|{
            let rects=tab_geometry::tab_rects(r);
            visible_client.contains(r.center())&&rects.close.is_none_or(|close|visible_client.contains(close.center()))
        });
    }
    if let Some(rect)=selected_rect {
        if tab_geometry::show_connected_fill(rect,visible_client){
            let p=ui.painter().with_clip_rect(visible_client);
            // Preserve Fe's connected editor-surface join, now using the
            // reference shoulder radius and clipping tiny or hidden fills.
            for side in [-1.0_f32,1.0]{
                let origin=pos2(if side<0.{rect.left()}else{rect.right()},rect.bottom());
                let radius=tab_geometry::SHOULDER_RADIUS;
                let point=|t:f32|origin+vec2(side*radius*(1.-t.cos()),-radius*(1.-t.sin()));
                for i in 0..12{
                    let a=point(i as f32*std::f32::consts::FRAC_PI_2/12.);
                    let b=point((i+1) as f32*std::f32::consts::FRAC_PI_2/12.);
                    p.add(egui::Shape::convex_polygon(vec![origin,a,b],palette.editor,Stroke::NONE));
                    p.line_segment([a,b],Stroke::new(1.,palette.edge));
                }
            }
            p.hline((rect.left()+1.)..=(rect.right()-1.),rect.bottom()-0.5,Stroke::new(1.,palette.editor));
        }
    }else{
        *last_selected=None;
        tab_geometry::clear_reveal(ui,group);
    }
    if let Some(target)=selected_target.filter(|_|tools_width>0.){
        let box_rect=Rect::from_center_size(pos2(strip.right()-14.5,strip.center().y),vec2(22.,22.));
        #[cfg(test)]
        {result.split_rect=Some(box_rect);}
        let (glyph,label)=if preferred==fe_editor_groups::Direction::Down{("split-vertical","Split Editor Down")}else{("split-horizontal","Split Editor Right")};
        if chip(ui,box_rect,("split-editor-title",group),glyph,label,false,true,16.).clicked(){
            result.split=Some(target);result.activated=None;result.close=None;
        }
    }
    // Closing a view is not a selection or authorization to discard. The
    // existing group/legacy caller resolves exact identity and dirty state.
    if result.close.is_some(){result.activated=None;}
    if result.special_closed{result.special_activated=false;}
    #[cfg(test)]
    tab_geometry::observe(ui.ctx(),group,tab_geometry::ObservedStrip{strip,client:visible_client,tabs:observed,split:result.split_rect});
    result
}

#[cfg(test)]
mod group_tab_tests {
    use super::*;

    const GROUPS: [u64; 2] = [301, 302];

    fn view(group: usize, copy: u64) -> u64 {
        (group as u64 + 1) * 1000 + copy
    }

    fn frame(
        ctx: &egui::Context,
        copies: &[model::Tab],
        active: [usize; 2],
        last: &mut [Option<u64>; 2],
        events: Vec<egui::Event>,
    ) -> [TabStripResult; 2] {
        let mut results = [TabStripResult::default(), TabStripResult::default()];
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(720., 220.))),
                events,
                ..Default::default()
            },
            |ctx| {
                let palette = theme_ui::ThemePicker::default().palette();
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.columns(2, |cols| {
                        for i in 0..2 {
                            let rows = copies.iter().enumerate().map(|(n, copy)| TabStripRow {
                                view: view(i, copy.id),
                                copy_index: n,
                                copy,
                                active: n == active[i],
                            });
                            results[i] = render_tab_strip(
                                &mut cols[i],
                                palette,
                                GROUPS[i],
                                rows,
                                &mut last[i],
                            );
                        }
                    });
                });
            },
        );
        results
    }

    fn click(
        ctx: &egui::Context,
        copies: &[model::Tab],
        active: [usize; 2],
        last: &mut [Option<u64>; 2],
        pos: Pos2,
        button: egui::PointerButton,
    ) -> [TabStripResult; 2] {
        let _ = frame(
            ctx,
            copies,
            active,
            last,
            vec![egui::Event::PointerMoved(pos)],
        );
        let _ = frame(
            ctx,
            copies,
            active,
            last,
            vec![egui::Event::PointerButton {
                pos,
                button,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(
            ctx,
            copies,
            active,
            last,
            vec![egui::Event::PointerButton {
                pos,
                button,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        )
    }

    #[test]
    fn split_title_action_targets_exact_group_active_view_not_neighbor_or_close() {
        let ctx = egui::Context::default();
        super::super::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let copies = [model::Tab::new(11), model::Tab::new(12)];
        let mut last = [None, None];
        let active = [0, 1];
        let [_, right] = frame(&ctx, &copies, active, &mut last, vec![]);
        let rect = right.split_rect.unwrap();
        let expected = right.rendered_tabs[1].0;
        assert_ne!(rect.center(), right.rendered_tabs[1].2.center());
        let [left, right] = click(
            &ctx,
            &copies,
            active,
            &mut last,
            rect.center(),
            egui::PointerButton::Primary,
        );
        assert!(left.split.is_none());
        assert_eq!(right.split, Some(expected));
        assert!(right.activated.is_none() && right.close.is_none());
    }
    #[test]
    fn group_tab_targets_are_views_not_shared_working_copy_indexes() {
        let ctx = egui::Context::default();
        super::super::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let mut copies = [model::Tab::new(41), model::Tab::new(42)];
        copies[0].model.doc.replace_bytes(0..0, "dirty").unwrap();
        copies[0].model.sync_small_mirror();
        let mut last = [None, None];
        let active = [0, 0];
        let _ = frame(&ctx, &copies, active, &mut last, vec![]);
        let [left, right] = frame(&ctx, &copies, active, &mut last, vec![]);
        assert!(left.active_visible && right.active_visible);
        let (right_target, right_body, right_close) = right.rendered_tabs[0];
        assert_eq!(
            right_target,
            TabStripTarget {
                group: GROUPS[1],
                view: view(1, 41),
                copy_id: 41,
                copy_index: 0
            }
        );
        assert_eq!(left.rendered_tabs[0].0.copy_id, right_target.copy_id);
        assert_ne!(left.rendered_tabs[0].0.view, right_target.view);
        let body_click = pos2(right_body.left() + 24., right_body.center().y);
        let [l, r] = click(
            &ctx,
            &copies,
            active,
            &mut last,
            body_click,
            egui::PointerButton::Primary,
        );
        assert!(l.activated.is_none() && l.close.is_none());
        assert_eq!(r.activated, Some(right_target));
        assert!(r.close.is_none());
        // The dirty dot is still an explicit close affordance. It returns
        // the exact right-hand view without activating or releasing a copy.
        let [l, r] = click(
            &ctx,
            &copies,
            active,
            &mut last,
            right_close.center(),
            egui::PointerButton::Primary,
        );
        assert!(l.activated.is_none() && l.close.is_none());
        assert_eq!(r.close, Some(right_target));
        assert!(r.activated.is_none());
        let left_target = left.rendered_tabs[0].0;
        let p = pos2(
            left.rendered_tabs[0].1.left() + 24.,
            left.rendered_tabs[0].1.center().y,
        );
        let [l, r] = click(
            &ctx,
            &copies,
            active,
            &mut last,
            p,
            egui::PointerButton::Middle,
        );
        assert_eq!(l.close, Some(left_target));
        assert!(l.activated.is_none() && r.close.is_none() && r.activated.is_none());
        assert!(copies[0].model.doc.is_dirty());
        assert_eq!(copies[0].model.doc.to_string(), "dirty");
        assert_eq!(copies.len(), 2);
    }

    #[test]
    fn group_tab_scroll_and_active_reveal_are_group_local() {
        let ctx = egui::Context::default();
        super::super::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let copies = (0..20).map(|n| model::Tab::new(n + 41)).collect::<Vec<_>>();
        let mut last = [None, None];
        let settle = |active, last: &mut [Option<u64>; 2]| {
            for _ in 0..48 {
                let _ = frame(&ctx, &copies, active, last, vec![]);
            }
            frame(&ctx, &copies, active, last, vec![])
        };
        let n = copies.len() - 1;
        let [a, b] = settle([n, 0], &mut last);
        assert!(a.active_visible && b.active_visible);
        assert_eq!(
            last,
            [Some(view(0, copies[n].id)), Some(view(1, copies[0].id))]
        );
        let left_offset = a.rendered_tabs[0].1.left();
        let right_start = b.rendered_tabs[0].1.left();
        let [a, b] = settle([n, n], &mut last);
        assert!(a.active_visible && b.active_visible);
        assert!((a.rendered_tabs[0].1.left() - left_offset).abs() < 1.);
        let right_offset = b.rendered_tabs[0].1.left();
        assert!(right_start - right_offset > 500.);
        let [a, b] = settle([0, n], &mut last);
        assert!(a.active_visible && b.active_visible);
        assert!(a.rendered_tabs[0].1.left() - left_offset > 500.);
        assert!((b.rendered_tabs[0].1.left() - right_offset).abs() < 1.);
        assert_eq!(
            last,
            [Some(view(0, copies[0].id)), Some(view(1, copies[n].id))]
        );
    }
}

pub(in crate) mod seti;
mod search_view;
pub(super) use search_view::SearchView;
#[cfg(test)]
mod search_controls_tests;

pub(crate) mod explorer_view;
