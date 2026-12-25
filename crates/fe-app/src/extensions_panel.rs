//! Explicit Open VSX catalog, inert VSIX review/install, local manifest
//! inventory and opt-in reviewed CommonJS host.
//! Viewlet header, 28px search field, flat 62px item and disclosure sections
//! adapt pinned src/vs/workbench/contrib/extensions/browser/media/extensionsViewlet.css.
//! Microsoft Corporation, MIT (docs/parity/CODE-OSS-LICENSE.txt).
//! No startup network, user-profile scan, automatic activation or implicit asset loads.
use eframe::egui;
use fe_extensions::{Platform, Registry, ThemeSource};
use fe_theme::ThemeSnapshot;
#[path = "extension_runtime_ui.rs"]
mod runtime_ui;
pub use runtime_ui::RuntimeCommandRow;
#[path = "extension_marketplace_ui.rs"]
mod marketplace_ui;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

#[derive(Default)]
pub struct ExtensionsPanel {
    pending: Option<Receiver<Result<Registry, String>>>,
    runtime: runtime_ui::RuntimePanel,
    marketplace: marketplace_ui::MarketplacePanel,
    pending_theme: Option<Receiver<Result<ThemeSnapshot, String>>>,
    completed_theme: Option<ThemeSnapshot>,
    theme_status: Option<String>,
    current: Option<Registry>,
    status: String,
    shortcut_status: Option<String>,
    query: String,
}

impl ExtensionsPanel {
    #[cfg(target_os="macos")]
    pub(crate) fn menu_blocks_actions(&self)->bool {
        self.pending.is_some() || self.pending_theme.is_some() ||
            self.runtime.menu_blocks_actions() || self.marketplace.menu_blocks_actions()
    }

    fn review_selected(&mut self, path: PathBuf) {
        self.review_selected_identity(path,None);
    }
    fn review_selected_identity(&mut self,path:PathBuf,expected:Option<(String,String)>){
        // Refuse concurrent requests. Source data is inert and no file other than
        // the explicitly chosen manifest will be read by the worker.
        if self.pending.is_some() || self.pending_theme.is_some() || self.runtime.holds_inventory() || self.marketplace.blocks_manifest_actions() {
            return;
        }
        self.current = None;
        self.query.clear();
        let (tx, rx) = mpsc::channel();
        match thread::Builder::new()
            .name("fe-extension-inspect".into())
            .spawn(move || {
                let result=Registry::load(&[path]).map_err(|e|e.to_string()).and_then(|registry|{
                    if let Some((id,version))=&expected{
                        if registry.get(id).is_none_or(|pkg|&pkg.manifest.version!=version){
                            return Err("Installed package identity/version changed since selection. Refresh or re-inspect explicitly.".into());
                        }
                    }
                    Ok(registry)
                });
                let _ = tx.send(result);
            }) {
            Ok(_) => {
                self.pending = Some(rx);
                self.status = "Reading chosen package.json…".into();
            }
            Err(e) => self.status = format!("Could not start inventory: {e}"),
        }
    }
    fn begin_theme_import(&mut self, source: ThemeSource, ctx: egui::Context) {
        if self.pending_theme.is_some() || self.pending.is_some() { return; }
        let (tx, rx) = mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-extension-theme".into()).spawn(move || {
            let result = source.resolve().map(ThemeSnapshot::imported).map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        }) {
            Ok(_) => {
                self.pending_theme = Some(rx);
                self.theme_status = Some("Reading selected declarative theme…".into());
            }
            Err(e) => self.theme_status = Some(format!("Could not start theme import: {e}")),
        }
    }

    fn poll_theme(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending_theme else { return; };
        match rx.try_recv() {
            Ok(Ok(snapshot)) => {
                self.theme_status = Some(format!("{} imported · {} unsupported selectors. Select it in Color Theme to apply.", snapshot.label(),
                    snapshot.resolved().unsupported_selectors.len() + snapshot.resolved().unsupported_semantic.len()));
                self.completed_theme = Some(snapshot);
                self.pending_theme = None;
                ctx.request_repaint();
            }
            Ok(Err(e)) => {
                self.theme_status = Some(format!("Theme not imported: {e}"));
                self.pending_theme = None;
                ctx.request_repaint();
            }
            Err(TryRecvError::Disconnected) => {
                self.theme_status = Some("Theme importer stopped unexpectedly".into());
                self.pending_theme = None;
                ctx.request_repaint();
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
        }
    }

    /// Dynamic Command Palette provider: only currently registered, idle
    /// commands from an explicitly activated host. Never native Actions.
    pub fn runtime_command_rows(&self) -> Vec<RuntimeCommandRow> { self.runtime.command_rows() }
    pub fn execute_runtime_command(&mut self, row: &RuntimeCommandRow) -> bool { self.runtime.execute_row(row) }
    pub fn take_runtime_notice(&mut self) -> Option<String> { self.runtime.take_notice() }

    /// Disposable renderer capture only, deliberately disconnected from
    /// the live Open VSX catalog even though the real view auto-loads it.
    pub fn prepare_capture_catalog(&mut self,populated:bool){
        self.marketplace.prepare_capture(populated);
    }
    pub fn prepare_capture_detail(&mut self){self.marketplace.prepare_capture_detail();}

    /// Separate central extension editor. The outer workbench keeps normal
    /// document/group state intact and owns routing and input focus.
    pub fn editor_open(&self)->bool{self.marketplace.editor_open()}
    pub fn editor_visible(&self)->bool{self.marketplace.editor_visible()}
    pub fn editor_title(&self)->Option<&str>{self.marketplace.editor_title()}
    pub fn focus_editor(&mut self){self.marketplace.focus_editor();}
    pub fn hide_editor(&mut self){self.marketplace.hide_editor();}
    pub fn close_editor(&mut self){self.marketplace.close_editor();}
    pub fn show_editor_body(&mut self,ui:&mut egui::Ui,paint:super::theme_ui::PaintPalette,snippet_import_pending:bool){
        let local_idle=self.pending.is_none()&&self.pending_theme.is_none()&&!self.runtime.holds_inventory();
        let can_inspect=local_idle&&!self.marketplace.blocks_manifest_actions();
        let can_remove=local_idle&&self.current.is_none()&&!snippet_import_pending;
        self.marketplace.show_editor_body(ui,paint,can_inspect,can_remove);
        if let Some(selection)=self.marketplace.take_inspect(){
            self.review_selected_identity(selection.path,Some((selection.id,selection.version)));
            ui.ctx().request_repaint();
        }
    }

    /// A completed import only registers a picker option. No extension
    /// activation or implicit change of the active theme.
    pub fn take_theme(&mut self) -> Option<ThemeSnapshot> {
        self.completed_theme.take()
    }

    /// Call from the existing per-frame workbench poll, including while hidden.
    pub fn tick(&mut self, ctx: &egui::Context) {
        self.runtime.tick(ctx);
        self.marketplace.tick(ctx);
        self.poll_theme(ctx);
        let Some(rx) = self.pending.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(registry)) => {
                self.current = Some(registry);
                self.status = "Manifest inspected · metadata only".into();
                self.pending = None;
                ctx.request_repaint();
            }
            Ok(Err(e)) => {
                self.current = None;
                self.status = format!("Manifest not loaded: {e}");
                self.pending = None;
                ctx.request_repaint();
            }
            Err(TryRecvError::Disconnected) => {
                self.status = "Manifest inspector stopped unexpectedly".into();
                self.current = None;
                self.pending = None;
                ctx.request_repaint();
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
        }
    }
    fn can_choose_manifest(&self)->bool{
        self.pending.is_none()&&self.pending_theme.is_none()&&!self.runtime.holds_inventory()&&!self.marketplace.blocks_manifest_actions()
    }
    fn choose_manifest_dialog(&mut self,ctx:&egui::Context){
        if !self.can_choose_manifest(){return;}
        // The title menu or local-section folder action is the only caller.
        if let Some(path)=rfd::FileDialog::new().set_title("Inspect extension package.json (read-only)")
            .add_filter("JSON manifest",&["json"]).pick_file(){
            self.review_selected(path);ctx.request_repaint();
        }
    }

    /// Extensions-specific view-title ellipsis, rather than the unrelated
    /// generic command catalog action. Call only from the Extensions sidebar.
    pub fn show_header_actions(&mut self,ui:&mut egui::Ui,header:egui::Rect,paint:super::theme_ui::PaintPalette){
        enum Intent { Refresh, Vsix, Manifest }
        let rect=egui::Rect::from_min_size(egui::pos2(header.right()-31.,header.center().y-11.),egui::vec2(24.,22.));
        let response=toolbar_icon_at(ui,rect,"fe-extensions-title-ellipsis","ellipsis","Extensions actions",paint,true);
        let popup=ui.make_persistent_id("fe-extensions-title-menu");
        if response.clicked(){ui.memory_mut(|memory|memory.toggle_popup(popup));}
        let mut intent=None;
        ui.scope(|ui|{
            ui.visuals_mut().window_fill=paint.menu;
            ui.visuals_mut().window_stroke=egui::Stroke::new(1.,paint.edge);
            egui::popup_below_widget(ui,popup,&response,egui::PopupCloseBehavior::CloseOnClickOutside,|ui|{
                ui.set_min_width(205.);
                ui.spacing_mut().item_spacing.y=0.;
                if menu_row(ui,paint,"Refresh Installed",self.marketplace.can_request()).clicked()&&self.marketplace.can_request(){intent=Some(Intent::Refresh);}
                if menu_row(ui,paint,"Install from VSIX…",self.marketplace.can_request()).clicked()&&self.marketplace.can_request(){intent=Some(Intent::Vsix);}
                if menu_row(ui,paint,"Inspect package.json…",self.can_choose_manifest()).clicked()&&self.can_choose_manifest(){intent=Some(Intent::Manifest);}
            });
        });
        if let Some(intent)=intent{
            ui.memory_mut(|memory|memory.close_popup());
            match intent{
                Intent::Refresh=>self.marketplace.refresh(ui.ctx()),
                Intent::Vsix=>self.marketplace.choose_vsix(ui.ctx()),
                Intent::Manifest=>self.choose_manifest_dialog(ui.ctx()),
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, snippets: &mut super::snippets_panel::SnippetsPanel, keys: &mut super::commands::Keys) {
        snippets.poll_catalog_import(ui.ctx());
        self.tick(ui.ctx());
        let paint = super::chrome::paint_palette(ui.ctx());
        // Fixed marketplace search at the top; the actual list and local
        // contribution details scroll inside the Extensions viewlet.
        self.marketplace.show_search(ui,paint);
        egui::ScrollArea::vertical().id_salt("fe-extensions-viewlet").auto_shrink([false,false]).show(ui,|ui|{
            let local_idle=self.pending.is_none()&&self.pending_theme.is_none()&&!self.runtime.holds_inventory();
            let can_inspect=local_idle&&!self.marketplace.blocks_manifest_actions();
            // A removal review intentionally locks new manifest actions.
            // Check actual local ownership independently at confirmation.
            let can_remove=local_idle&&self.current.is_none()&&!snippets.import_is_pending();
            // Never bury an active host's Stop/Abort or the pending review
            // controls below a potentially long remote result page.
            if self.runtime.holds_inventory(){
                self.show_local(ui,snippets,keys,paint);
                self.marketplace.show_body(ui,paint,can_inspect,can_remove);
            }else{
                self.marketplace.show_body(ui,paint,can_inspect,can_remove);
                self.show_local(ui,snippets,keys,paint);
            }
        });
        if let Some(selection)=self.marketplace.take_inspect(){
            self.review_selected_identity(selection.path,Some((selection.id,selection.version)));
            ui.ctx().request_repaint();
        }
    }
    fn show_local(&mut self, ui:&mut egui::Ui, snippets:&mut super::snippets_panel::SnippetsPanel,
        keys:&mut super::commands::Keys,paint:super::theme_ui::PaintPalette){
        let can_choose=self.can_choose_manifest();
        let (open,choose)=compact_section_header(ui,"local-manifest","LOCAL MANIFEST",usize::from(self.current.is_some()),paint,
            Some(("folder-opened","Inspect package.json…",can_choose)),self.runtime.holds_inventory()||self.pending.is_some());
        if choose{self.choose_manifest_dialog(ui.ctx());}
        if !open{return;}
        if self.current.is_some()&&!self.runtime.holds_inventory(){
            egui::Frame::none().inner_margin(egui::Margin { left:12.,right:12.,top:5.,bottom:6. }).show(ui,|ui|{
                let width=ui.available_width();
                super::theme_ui::field_on(ui,paint,paint.sidebar,egui::vec2(width,28.),
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text(egui::RichText::new("Filter selected local manifest").color(paint.quick.placeholder))
                        .char_limit(160));
                if super::theme_ui::button(ui,paint,"Clear",super::theme_ui::ButtonKind::Secondary,can_choose).clicked(){
                    self.current=None;self.status.clear();self.query.clear();
                }
            });
        }
        if !self.status.is_empty() {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(12., 4.)).show(ui, |ui| {
                ui.label(egui::RichText::new(&self.status).size(12.).color(paint.dim));
            });
        }
        if let Some(current) = keys.installed_navigation() {
            ui.label(format!("Editor shortcut: {current}"));
            if super::theme_ui::button(ui, paint, "Restore default shortcuts", super::theme_ui::ButtonKind::Secondary, true).clicked() {
                keys.clear_navigation();
                self.shortcut_status = None;
            }
        }
        if let Some(msg) = &self.shortcut_status { ui.label(msg); }
        if let Some(message) = &self.theme_status {
            ui.label(egui::RichText::new(message).size(12.).color(paint.dim));
        }
        let Some(registry) = self.current.as_ref() else {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,4.)).show(ui,|ui|{
                ui.add(egui::Label::new(egui::RichText::new("Inspect a package.json…").size(12.).color(paint.dim)).truncate())
                    .on_hover_text("Use the folder action or Extensions menu. Inspection is inert; activation requires separate explicit review.");
            });
            return;
        };
        let query = self.query.trim().to_ascii_lowercase();
        let mut matched = false;
        let mut chosen_theme = None;
        for pkg in registry.packages() {
            let m = &pkg.manifest;
            let title = m.display_name.as_deref().unwrap_or(&m.name);
            if !matches_manifest(m, &query) && !self.runtime.holds_inventory() { continue; }
            matched = true;
            // Same three-column visual hierarchy as the pinned extension list:
            // inert generic icon, name, two single-line metadata rows.
            egui::Frame::none().inner_margin(egui::Margin::symmetric(12., 4.)).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let (icon, _) = ui.allocate_exact_size(egui::vec2(48., 54.), egui::Sense::hover());
                    super::workbench_icons::paint(ui, icon.center(), "extensions", 40., paint.dim);
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(egui::RichText::new(short(title)).size(14.).strong().color(paint.fg)).truncate());
                        ui.add(egui::Label::new(egui::RichText::new(short(m.description.as_deref().unwrap_or(&m.id))).size(12.).color(paint.dim)).truncate());
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(egui::RichText::new(short(&m.publisher)).size(12.).color(paint.dim)).truncate());
                            ui.label(egui::RichText::new(short(&m.version)).size(11.).color(paint.dim));
                        });
                    });
                });
            });
            ui.label(egui::RichText::new(format!("VS Code engine: {}", short(&m.vscode_engine))).size(12.).color(paint.dim))
                .on_hover_text("Engine requirement is metadata, not a compatibility result.");
            if m.declares_executable_extension() || m.declares_scripts {
                ui.colored_label(
                    egui::Color32::from_rgb(214, 170, 89),
                    "Executable declarations present · explicit runtime review required",
                );
            }
            ui.label(format!(
                "{} recognized metadata entries",
                m.themes.len() + m.languages.len() + m.keybindings.len() + m.snippets.len()
            ));
            // Runtime review is a separate opt-in section. Once a review or
            // host exists, keep its controls visible independently of the
            // metadata search so the user can always cancel or stop it.
            if self.runtime.holds_inventory() {
                self.runtime.show(ui, registry, &m.id, m.has_main, paint);
            } else {
                let runtime_count = usize::from(m.has_main);
                detail_section(ui, ("extension-runtime", &m.id), "EXTENSION HOST", runtime_count, paint, |ui| {
                    self.runtime.show(ui, registry, &m.id, m.has_main, paint);
                });
            }
            detail_section(ui, ("extension-themes", &m.id), "COLOR THEMES", m.themes.len(), paint, |ui| {
                if m.themes.is_empty() {
                    ui.weak("None declared");
                    return;
                }
                ui.weak("Import a declared JSON theme for this session. It becomes a Color Theme picker option; importing does not apply it.");
                egui::ScrollArea::vertical().max_height(200.).show_rows(ui, 28., m.themes.len(), |ui, rows| {
                    for i in rows {
                        let decl = &m.themes[i];
                        let Some(source) = registry.theme_source(&m.id, i) else { continue; };
                        ui.push_id(i, |ui| ui.horizontal(|ui| {
                            let path = source.display_path();
                            if super::theme_ui::button(ui, paint, "Import",
                                super::theme_ui::ButtonKind::Primary, self.pending_theme.is_none() && chosen_theme.is_none())
                                .on_hover_text(format!("Import {}", path.display())).clicked() {
                                chosen_theme = Some(source);
                            }
                            ui.add(egui::Label::new(format!("{} · {:?}", short(decl.label.as_deref().or(decl.id.as_deref()).unwrap_or("Theme")), decl.base)).truncate())
                                .on_hover_text(path.display().to_string());
                        }));
                    }
                });
            });
            show_items(ui, "Languages", m.languages.len(), |i| {
                let l = &m.languages[i];
                format!(
                    "{} · {} extensions · {} filenames",
                    short(&l.id),
                    l.extensions.len(),
                    l.filenames.len()
                )
            });
            detail_section(ui, ("extension-navigation-bindings", &m.id), "KEYBINDINGS", m.keybindings.len(), paint, |ui| {
                    ui.weak("Use one native navigation shortcut while an editor is focused. This replaces any imported shortcut for this session; no commands run on import.");
                    let os = if cfg!(target_os = "macos") { Platform::Mac } else if cfg!(target_os = "windows") { Platform::Windows } else { Platform::Linux };
                    egui::ScrollArea::vertical().max_height(200.).show_rows(
                        ui, 28., m.keybindings.len(), |ui, rows| {
                            for i in rows {
                                let decl = &m.keybindings[i];
                                let key = decl.key_for(os);
                                ui.push_id(i, |ui| ui.horizontal(|ui| {
                                    let eligible = key.is_some() && super::commands::Keys::is_navigation_declaration(decl);
                                    if super::theme_ui::button(ui, paint, "Use shortcut", super::theme_ui::ButtonKind::Primary, eligible).clicked() {
                                        self.shortcut_status = keys.install_navigation(&m.id, decl, os).err();
                                    }
                                    let label = format!("{} · {}", short(key.unwrap_or("No binding")), short(&decl.command));
                                    ui.add(egui::Label::new(label).truncate())
                                        .on_hover_text(format!("When: {} · {}", decl.when.as_deref().unwrap_or("always"), if eligible { "Native editor focus guard also applies" } else { "Metadata only" }));
                                }));
                            }
                        },
                    );
                });
            detail_section(ui, ("extension-snippet-catalogs", &m.id), "SNIPPET CATALOGS", m.snippets.len(), paint, |ui| {
                    if m.snippets.is_empty() {
                        ui.weak("None declared");
                        return;
                    }
                    ui.weak("Import one catalog into Insert Snippet for this session. This replaces the previous imported catalog, not bundled snippets. No snippet is inserted automatically.");
                    egui::ScrollArea::vertical().max_height(200.).show_rows(
                        ui, 28., m.snippets.len(), |ui, rows| {
                            for i in rows {
                                let decl = &m.snippets[i];
                                let Some(source) = registry.snippet_source(&m.id, i) else { continue; };
                                ui.push_id(i, |ui| ui.horizontal(|ui| {
                                    let path = source.display_path();
                                    if super::theme_ui::button(ui, paint, "Import", super::theme_ui::ButtonKind::Primary, !snippets.import_is_pending())
                                        .on_hover_text(format!("Import {}", path.display())).clicked() {
                                        snippets.import_catalog(source, ui.ctx().clone());
                                    }
                                    ui.add(egui::Label::new(format!("{} · {}", short(decl.language.as_deref().unwrap_or("Global")), short(&decl.path))).truncate())
                                        .on_hover_text(path.display().to_string());
                                }));
                            }
                        },
                    );
                });
            if let Some(message) = snippets.catalog_import_status() {
                ui.label(message);
            }
            ui.weak("Languages and other unsupported declarations remain metadata. Inspection never activates extension code.");
            show_items(ui, "Not supported", m.unsupported_points.len(), |i| {
                short(&m.unsupported_points[i])
            });
            show_items(ui, "Rejected records / notices", m.issues.len(), |i| {
                let issue = &m.issues[i];
                format!("{}: {}", short(&issue.field), issue.reason)
            });
        }
        if let Some(theme) = chosen_theme {
            self.begin_theme_import(theme, ui.ctx().clone());
        }
        if !matched {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(12., 8.)).show(ui, |ui| {
                ui.label(egui::RichText::new("No matching local extension").size(12.).color(paint.dim));
            });
        }
    }
}
fn matches_manifest(m: &fe_extensions::Manifest, query: &str) -> bool {
    query.is_empty() || [m.display_name.as_deref().unwrap_or(&m.name), &m.id, m.description.as_deref().unwrap_or("")]
        .iter().any(|value| value.to_ascii_lowercase().contains(query))
}
/// Compact native toolbar action, with a real clickable/focusable response
/// and literal accessible name. Geometry is supplied by the host header.
fn toolbar_icon_at(ui:&mut egui::Ui,rect:egui::Rect,id:impl std::hash::Hash,icon:&str,tip:&str,
    paint:super::theme_ui::PaintPalette,enabled:bool)->egui::Response{
    let response=ui.interact(rect,ui.make_persistent_id(id),if enabled{egui::Sense::click()}else{egui::Sense::hover()});
    response.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,enabled,tip));
    if enabled&&response.hovered(){ui.painter().rect_filled(rect,4.,paint.hover_over(paint.sidebar));}
    if enabled&&response.has_focus(){ui.painter().rect_stroke(rect,4.,egui::Stroke::new(1.,paint.focus_over(paint.sidebar)));}
    super::workbench_icons::paint(ui,rect.center(),icon,16.,if enabled{paint.icon}else{paint.disabled});
    response.on_hover_text(tip)
}
fn menu_row(ui:&mut egui::Ui,paint:super::theme_ui::PaintPalette,label:&str,enabled:bool)->egui::Response{
    let (rect,response)=ui.allocate_exact_size(egui::vec2(ui.available_width(),22.),if enabled{egui::Sense::click()}else{egui::Sense::hover()});
    response.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,enabled,label));
    if enabled&&response.hovered(){ui.painter().rect_filled(rect,4.,paint.hover_over(paint.menu));}
    if enabled&&response.has_focus(){ui.painter().rect_stroke(rect,4.,egui::Stroke::new(1.,paint.focus_over(paint.menu)));}
    ui.painter().text(egui::pos2(rect.left()+8.,rect.center().y),egui::Align2::LEFT_CENTER,label,
        egui::FontId::proportional(12.),if enabled{paint.fg}else{paint.disabled});
    response
}

/// Source extension list headers are 22px, with an actionable chevron,
/// count and optional right-aligned action. A live review/host may force
/// its section open so cancellation/Stop is never hidden.
fn compact_section_header(ui:&mut egui::Ui,id:&str,title:&str,count:usize,paint:super::theme_ui::PaintPalette,
    action:Option<(&str,&str,bool)>,force_open:bool)->(bool,bool){
    let state=ui.make_persistent_id(("fe-extension-section",id));
    let mut open=ui.ctx().data(|data|data.get_temp::<bool>(state)).unwrap_or(true);
    let (row,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),22.),egui::Sense::hover());
    let action_rect=egui::Rect::from_min_size(egui::pos2(row.right()-30.,row.top()+1.),egui::vec2(24.,20.));
    let toggle=egui::Rect::from_min_max(row.min,egui::pos2(if action.is_some(){action_rect.left()}else{row.right()},row.bottom()));
    let response=ui.interact(toggle,state.with("toggle"),if force_open{egui::Sense::hover()}else{egui::Sense::click()});
    response.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,!force_open,open||force_open,title));
    if response.clicked()&&!force_open{open = !open;ui.ctx().data_mut(|data|data.insert_temp(state,open));}
    if response.hovered()&&!force_open{ui.painter().rect_filled(toggle,0.,paint.hover_over(paint.sidebar));}
    if response.has_focus(){ui.painter().rect_stroke(toggle,0.,egui::Stroke::new(1.,paint.focus_over(paint.sidebar)));}
    ui.painter().hline(row.x_range(),row.top(),egui::Stroke::new(1.,paint.edge));
    super::workbench_icons::paint(ui,egui::pos2(row.left()+10.,row.center().y),if open||force_open{"chevron-down"}else{"chevron-right"},13.,paint.fg);
    ui.painter().text(egui::pos2(row.left()+21.,row.center().y),egui::Align2::LEFT_CENTER,title,egui::FontId::proportional(11.),paint.fg);
    ui.painter().text(egui::pos2(if action.is_some(){action_rect.left()-5.}else{row.right()-12.},row.center().y),
        egui::Align2::RIGHT_CENTER,count,egui::FontId::proportional(11.),paint.dim);
    let clicked=action.is_some_and(|(icon,tip,enabled)|toolbar_icon_at(ui,action_rect,state.with("action"),icon,tip,paint,enabled).clicked()&&enabled);
    if (clicked||force_open)&&!open{open=true;ui.ctx().data_mut(|data|data.insert_temp(state,true));}
    (open||force_open,clicked)
}
fn disclosure_header(ui: &mut egui::Ui, title: &str, count: usize, expanded: bool, paint: super::theme_ui::PaintPalette, interactive: bool) -> egui::Response {
    let sense = if interactive { egui::Sense::click() } else { egui::Sense::hover() };
    let (row, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.), sense);
    if interactive && response.hovered() { ui.painter().rect_filled(row, 0., paint.hover_over(paint.sidebar)); }
    if interactive && response.has_focus() { ui.painter().rect_stroke(row, 0., egui::Stroke::new(1., paint.focus_over(paint.sidebar))); }
    ui.painter().hline(row.x_range(), row.top(), egui::Stroke::new(1., paint.edge));
    super::workbench_icons::paint(ui, egui::pos2(row.left() + 10., row.center().y), if expanded { "chevron-down" } else { "chevron-right" }, 13., paint.fg);
    ui.painter().text(egui::pos2(row.left() + 21., row.center().y),
        egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(11.), paint.fg);
    ui.painter().text(egui::pos2(row.right() - 12., row.center().y), egui::Align2::RIGHT_CENTER,
        count, egui::FontId::proportional(11.), paint.dim);
    response
}
fn detail_section(ui: &mut egui::Ui, id: impl std::hash::Hash, title: &str, count: usize,
    paint: super::theme_ui::PaintPalette, body: impl FnOnce(&mut egui::Ui)) {
    let id = ui.id().with(id);
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if disclosure_header(ui, title, count, open, paint, true).clicked() {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_temp(id, open));
    }
    if open {
        egui::Frame::none().inner_margin(egui::Margin::symmetric(12., 4.)).show(ui, body);
    }
}

// Display at most 160 Unicode scalar values per individual retained field;
// full metadata remains in the bounded registry, never sent to action APIs.
fn short(s: &str) -> String {
    let mut chars = s.chars();
    let mut result: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

fn show_items(ui: &mut egui::Ui, name: &str, len: usize, mut text: impl FnMut(usize) -> String) {
    let paint = super::chrome::paint_palette(ui.ctx());
    detail_section(ui, ("extension-inventory", name), &name.to_ascii_uppercase(), len, paint, |ui| {
        if len == 0 {
            ui.weak("None declared");
            return;
        }
        // Keep layout work bounded even when an extension declares 1,024 records.
        let row_height = 22.;
        egui::ScrollArea::vertical()
            .id_salt(name)
            .max_height(200.)
            .show_rows(ui, row_height, len, |ui, rows| {
                for i in rows {
                    ui.add_sized(
                        [ui.available_width(), row_height],
                        egui::Label::new(egui::RichText::new(text(i)).size(12.)).truncate(),
                    );
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait(p: &mut ExtensionsPanel, ctx: &egui::Context) {
        for _ in 0..100 {
            p.tick(ctx);
            if p.pending.is_none() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("manifest worker did not complete")
    }
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    #[test]
    fn selected_file_is_metadata_only_without_assets_or_dialog() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().canonicalize().unwrap().join("package.json");
        std::fs::write(&path, br#"{"name":"only-selected","version":"0.1.0","engines":{"vscode":"*"},"main":"absent.js","contributes":{"themes":[{"label":"Unloaded","uiTheme":"vs","path":"absent-theme.json"}],"commands":[{"command":"unsafe","title":"Do not run"}]}}"#).unwrap();
        let mut panel = ExtensionsPanel::default();
        assert!(panel.current.is_none() && panel.pending.is_none());
        let ctx = egui::Context::default();
        super::super::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        panel.review_selected(path);
        wait(&mut panel, &ctx);
        let r = panel.current.as_ref().unwrap();
        assert_eq!(r.themes().count(), 1);
        assert_eq!(
            r.packages().next().unwrap().manifest.unsupported_points,
            ["commands"]
        );
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| panel.show(ui, &mut Default::default(), &mut Default::default()));
        });
        assert!(panel.pending.is_none()); // show did not initiate any file chooser
    }
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    #[test]
    fn installed_manifest_intent_rejects_replacement_identity_or_version(){
        let d=tempfile::tempdir().unwrap();
        let path=d.path().canonicalize().unwrap().join("package.json");
        let write=|publisher:&str,version:&str|std::fs::write(&path,format!(r#"{{"publisher":"{publisher}","name":"fixture","version":"{version}","engines":{{"vscode":"*"}}}}"#)).unwrap();
        let ctx=egui::Context::default();let mut panel=ExtensionsPanel::default();
        write("replacement","1.0.0");
        panel.review_selected_identity(path.clone(),Some(("fixture.fixture".into(),"1.0.0".into())));
        wait(&mut panel,&ctx);
        assert!(panel.current.is_none()&&panel.status.contains("identity/version changed"));
        write("fixture","2.0.0");
        panel.review_selected_identity(path.clone(),Some(("fixture.fixture".into(),"1.0.0".into())));
        wait(&mut panel,&ctx);
        assert!(panel.current.is_none()&&panel.status.contains("identity/version changed"));
        panel.review_selected_identity(path,Some(("fixture.fixture".into(),"2.0.0".into())));
        wait(&mut panel,&ctx);
        assert_eq!(panel.current.as_ref().unwrap().get("fixture.fixture").unwrap().manifest.version,"2.0.0");
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    #[test]
    fn explicit_theme_import_worker_registers_exact_snapshot_and_failed_import_preserves_choice() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let manifest = root.join("package.json");
        std::fs::write(&manifest, br#"{"name":"test-theme","version":"1.0.0","engines":{"vscode":"*"},"contributes":{"themes":[{"label":"Local","path":"theme.json","uiTheme":"vs"},{"label":"Missing","path":"absent.json","uiTheme":"vs-dark"}]}}"#).unwrap();
        std::fs::write(root.join("theme.json"), r##"{"colors":{"editor.background":"#123456"}}"##).unwrap();
        let ctx = egui::Context::default();
        let mut panel = ExtensionsPanel::default();
        panel.review_selected(manifest);
        wait(&mut panel, &ctx);
        assert!(panel.completed_theme.is_none());
        let wait_theme = |panel: &mut ExtensionsPanel| {
            let deadline = std::time::Instant::now()+Duration::from_secs(3);
            while panel.pending_theme.is_some() {
                panel.tick(&ctx);
                assert!(std::time::Instant::now() < deadline);
                thread::sleep(Duration::from_millis(2));
            }
        };
        let source = panel.current.as_ref().unwrap().theme_source("undefined_publisher.test-theme",0).unwrap();
        panel.begin_theme_import(source, ctx.clone());
        wait_theme(&mut panel);
        let imported = panel.take_theme().unwrap();
        assert_eq!(imported.label(),"Local");
        assert_eq!(imported.resolved().editor_background(),fe_theme::Color::from_hex("#123456").unwrap());
        let mut picker=super::super::theme_ui::ThemePicker::default();
        let before=picker.theme_key();
        picker.register_imported(imported);
        assert_eq!(picker.theme_key(),before);
        let absent=panel.current.as_ref().unwrap().theme_source("undefined_publisher.test-theme",1).unwrap();
        panel.begin_theme_import(absent,ctx.clone());
        wait_theme(&mut panel);
        assert!(panel.take_theme().is_none());
        assert!(panel.theme_status.as_ref().unwrap().contains("not imported"));
        assert_eq!(picker.theme_key(),before);
    }

    #[test]
    fn local_search_filters_only_manifest_metadata_and_section_header_is_22px() {
        let manifest = fe_extensions::parse_manifest(br#"{"publisher":"Example","name":"Fixture","displayName":"Example Tools","version":"1.0.0","engines":{"vscode":"*"},"description":"A local package"}"#).unwrap();
        assert!(matches_manifest(&manifest, "example.fixture"));
        assert!(matches_manifest(&manifest, "tools"));
        assert!(matches_manifest(&manifest, "local package"));
        assert!(!matches_manifest(&manifest, "marketplace"));
        let ctx = egui::Context::default();
        super::super::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let paint = super::super::chrome::paint_palette(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                let result = disclosure_header(ui, "KEYBINDINGS", 2, false, paint, true);
                assert_eq!(result.rect.height(), 22.);
            });
        });
    }

    #[test]
    fn truncation_preserves_utf8() {
        let value = "🦀".repeat(161);
        let shown = short(&value);
        assert_eq!(shown.chars().count(), 161);
        assert!(shown.ends_with('…'));
    }
}
