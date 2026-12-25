use super::*;
use fe_scm::{HistoryCursor, HistoryPage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Movement { Head, Older, Newer }

#[derive(Default)]
pub(super) struct Pane {
    pub(super) page: Option<HistoryPage>,
    back: Vec<HistoryCursor>,
    selected: Option<usize>,
}

pub(super) enum Request { Close, Load(Movement), Patch(String) }

impl Pane {
    pub(super) fn is_selected(&self, id: &str) -> bool {
        self.page.as_ref().and_then(|page| {
            self.selected.and_then(|idx| page.entries.get(idx))
        }).is_some_and(|entry| entry.id == id)
    }

    pub(super) fn cursor(&self, movement: Movement) -> Option<Option<HistoryCursor>> {
        match movement {
            Movement::Head => Some(None),
            Movement::Older => Some(Some(self.page.as_ref()?.older.clone()?)),
            Movement::Newer => Some(Some(self.back.last()?.clone())),
        }
    }

    pub(super) fn accept(&mut self, movement: Movement, page: HistoryPage) {
        match movement {
            Movement::Head => self.back.clear(),
            Movement::Newer => { self.back.pop(); }
            Movement::Older => {
                if let Some(start) = self.page.as_ref().and_then(|p| p.start.clone()) {
                    // Browsing can continue arbitrarily far into history; cap
                    // retained backwards navigation, rather than all rows.
                    if self.back.len() == 64 { self.back.remove(0); }
                    self.back.push(start);
                }
            }
        }
        self.page = Some(page);
        self.selected = None;
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, enabled: bool) -> Option<Request> {
        let page = self.page.as_ref()?;
        let mut request = None;
        use super::presentation as view;
        let palette = chrome::paint_palette(ui.ctx());
        let (toolbar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 25.), egui::Sense::hover());
        view::text(ui, egui::pos2(toolbar.left()+11., toolbar.center().y), "COMMITS", 11., palette.sidebar_fg);
        for (i, (glyph, title, action, available)) in [
            ("arrow-left", "Return to changes", Request::Close, true),
            ("refresh", "Refresh HEAD", Request::Load(Movement::Head), true),
            ("chevron-up", "Newer commits", Request::Load(Movement::Newer), !self.back.is_empty()),
            ("chevron-down", "Older commits", Request::Load(Movement::Older), page.older.is_some()),
        ].into_iter().enumerate() {
            let rect = egui::Rect::from_min_size(egui::pos2(
                toolbar.right()-12.-22.*(4-i) as f32, toolbar.top()+1.), egui::vec2(22.,22.));
            if view::button(ui, rect, ui.id().with(("scm-history-nav", i)), glyph, title, enabled && available, palette).clicked() {
                request = Some(action);
            }
        }
        ui.painter().hline(toolbar.x_range(),toolbar.bottom(), egui::Stroke::new(1.,palette.edge));
        view::operation_status(ui, "Local HEAD · first-parent history", false);
        if page.entries.is_empty() {
            view::notice(ui, "No commits", "No commits yet on this branch.", false);
            return request;
        }
        if let Some(entry) = self.selected.and_then(|i| page.entries.get(i)) {
            egui::Frame::none().fill(palette.control).stroke(egui::Stroke::new(1., palette.control_edge))
                .rounding(4.).inner_margin(8.).outer_margin(egui::Margin {left:11.,right:12.,top:3.,bottom:5.})
                .show(ui, |ui| {
                    ui.label(RichText::new(&entry.subject).strong().color(palette.sidebar_fg));
                    ui.small(format!("{} · {} parent(s)", entry.author, entry.parent_count));
                    ui.monospace(&entry.id);
                    egui::ScrollArea::vertical().id_salt("scm-commit-body").max_height(100.).show(ui, |ui| {
                        ui.label(&entry.message);
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(enabled, egui::Button::new("View commit diff").small().fill(palette.control))
                            .on_hover_text("Read the committed tree against its first parent; ignore local edits.")
                            .clicked()
                        {
                            request = Some(Request::Patch(entry.id.clone()));
                        }
                        if ui.add_enabled(enabled, egui::Button::new("Close details").small().frame(false)).clicked() {
                            self.selected = None;
                        }
                    });
                });
        }
        // A compact first-parent list, not a fabricated all-branch graph.
        // As in the source SCM history item, draw a real node at each commit
        // and connect only the first-parent relationships this page contains.
        egui::ScrollArea::vertical().id_salt("scm-history-page").show_rows(
            ui, view::ROW_HEIGHT, page.entries.len(), |ui, visible| {
                for i in visible {
                    let entry = &page.entries[i];
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(),view::ROW_HEIGHT), egui::Sense::hover());
                    let response = ui.interact(rect, ui.id().with(("scm-commit", &entry.id)),
                        if enabled {egui::Sense::click()} else {egui::Sense::hover()});
                    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,
                        enabled, self.selected == Some(i), &entry.subject));
                    let focused = response.has_focus() || self.selected == Some(i);
                    if focused || response.hovered() {
                        ui.painter().rect_filled(rect,0., if focused {palette.list_row_over(palette.sidebar,response.has_focus())} else {palette.hover_over(palette.sidebar)});
                    }
                    let node = egui::pos2(rect.left()+20.,rect.center().y);
                    let top = if i==0 {node.y} else {rect.top()};
                    let bottom = if i+1==page.entries.len() && page.older.is_none() {node.y} else {rect.bottom()};
                    ui.painter().line_segment([egui::pos2(node.x,top),egui::pos2(node.x,bottom)],egui::Stroke::new(1.5,palette.accent));
                    ui.painter().circle_filled(node,4.5,palette.accent);
                    ui.painter().circle_filled(node,2.5,if focused {palette.list_row_over(palette.sidebar,response.has_focus())} else {palette.sidebar});
                    let id = entry.id.chars().take(8).collect::<String>();
                    let label = egui::Rect::from_min_max(egui::pos2(rect.left()+34.,rect.top()),
                        egui::pos2((rect.right()-12.).max(rect.left()+34.),rect.bottom()));
                    view::paint_label(ui,label,&entry.subject,Some(&id),palette.sidebar_fg,palette.dim);
                    if response.on_hover_text(format!("{}\n{}", entry.author, entry.id)).clicked() {
                        self.selected = Some(i);
                        ui.ctx().request_repaint();
                    }
                }
            });
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_on_native_history_row_opens_only_the_selected_commit_details() {
        let mut pane = Pane::default();
        pane.accept(Movement::Head, HistoryPage {
            start: None, older: None,
            entries: vec![fe_scm::CommitSummary {
                id: "0123456789abcdef0123456789abcdef01234567".into(),
                subject: "Fixture change".into(), author: "Fixture".into(),
                message: "Fixture change\n\nNative details preview".into(), parent_count: 1,
            }],
        });
        let ctx = egui::Context::default();
        workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let patch_requests = std::cell::RefCell::new(Vec::new());
        let frame = |pane: &mut Pane, events| ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 420.))),
            events,
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(Request::Patch(id)) = pane.show(ui, true) {
                    patch_requests.borrow_mut().push(id);
                }
            });
        });
        fn find(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text.contains(needle) => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, needle)),
                _ => None,
            }
        }
        let rects = frame(&mut pane, vec![]);
        let p = rects.shapes.iter().find_map(|c| find(&c.shape, "Fixture change01234567")).unwrap();
        for pressed in [true, false] {
            frame(&mut pane, vec![egui::Event::PointerMoved(p), egui::Event::PointerButton {
                pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert_eq!(pane.selected, Some(0));
        let out = frame(&mut pane, vec![]);
        assert!(out.shapes.iter().any(|c| find(&c.shape, "Native details preview").is_some()));
        let p = out.shapes.iter().find_map(|c| find(&c.shape, "View commit diff")).unwrap();
        for pressed in [true, false] {
            frame(&mut pane, vec![egui::Event::PointerMoved(p), egui::Event::PointerButton {
                pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(pane.is_selected("0123456789abcdef0123456789abcdef01234567"));
        assert_eq!(*patch_requests.borrow(), vec!["0123456789abcdef0123456789abcdef01234567"]);
    }
}
