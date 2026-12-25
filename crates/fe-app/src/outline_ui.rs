//! Native, selected-buffer Outline view. Contract adapted from Code-OSS
//! outlinePane/outlineViewState and symbolIcons (Copyright (c) Microsoft
//! Corporation, MIT; docs/parity/CODE-OSS-LICENSE.txt). No filesystem access.
use eframe::egui;
use fe_buffer::Document;
use fe_outline::{Input, Limit, Outline, Status, SymbolId, SymbolKind};
use fe_syntax::Language;
use std::{
    collections::HashSet,
    ops::Range,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
};

struct Request {
    ticket: u64,
    input: Input,
    cancel: Arc<AtomicBool>,
}
struct Reply {
    ticket: u64,
    outline: Outline,
}
#[derive(Default)]
struct Queue {
    pending: Option<Request>,
    active: Option<Arc<AtomicBool>>,
    result: Option<Reply>,
    stopped: bool,
}
impl Queue {
    fn cancel(&mut self) {
        if let Some(active) = &self.active {
            active.store(true, Ordering::Relaxed);
        }
        self.pending = None;
        self.result = None;
    }
}
/// A single lazy worker, one bounded pending input and one bounded result.
/// Replacing a request cancels the in-flight parse and drops the old reply.
struct Worker {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}
impl Worker {
    fn spawn(ctx: egui::Context) -> std::io::Result<Self> {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let state = shared.clone();
        thread::Builder::new()
            .name("fe-outline".into())
            .spawn(move || loop {
                let task = {
                    let (lock, wake) = &*state;
                    let Ok(q) = lock.lock() else { return };
                    let Ok(mut q) = wake.wait_while(q, |q| !q.stopped && q.pending.is_none())
                    else {
                        return;
                    };
                    if q.stopped {
                        return;
                    }
                    let Some(task) = q.pending.take() else {
                        continue;
                    };
                    q.active = Some(task.cancel.clone());
                    task
                };
                let outline = Outline::parse_with_cancel(task.input, &task.cancel);
                let (lock, _) = &*state;
                let Ok(mut q) = lock.lock() else { return };
                q.active = None;
                if q.stopped {
                    return;
                }
                if !task.cancel.load(Ordering::Relaxed) && q.pending.is_none() {
                    q.result = Some(Reply {
                        ticket: task.ticket,
                        outline,
                    });
                    drop(q);
                    ctx.request_repaint();
                }
            })?;
        Ok(Self { shared })
    }
    fn submit(&self, input: Input, ticket: u64) -> bool {
        let (lock, wake) = &*self.shared;
        let Ok(mut q) = lock.lock() else { return false };
        if q.stopped {
            return false;
        }
        q.cancel();
        q.pending = Some(Request {
            ticket,
            input,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        wake.notify_one();
        true
    }
    fn take(&self) -> Option<Reply> {
        self.shared.0.lock().ok()?.result.take()
    }
    fn clear(&self) {
        if let Ok(mut q) = self.shared.0.lock() {
            q.cancel();
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut q) = lock.lock() {
            q.cancel();
            q.stopped = true;
            wake.notify_one();
        }
        // No join on the UI thread. Parse is cooperatively cancelled and
        // fully bounded, then the worker drops its only retained snapshot.
    }
}
#[derive(Default)]
pub struct OutlinePanel {
    worker: Option<Worker>,
    worker_failed: bool,
    ticket: u64,
    request: Option<(u64, Input)>,
    outline: Option<Outline>,
    collapsed: HashSet<SymbolId>,
    selected: Option<SymbolId>,
    follow_cursor: bool,
}
impl OutlinePanel {
    /// On a hidden pane, closed tab, or workspace switch, cancel pending work
    /// and release the previous snapshot and tree immediately.
    pub fn clear(&mut self) {
        if let Some(worker) = &self.worker {
            worker.clear();
        }
        self.request = None;
        self.outline = None;
        self.collapsed.clear();
        self.selected = None;
    }
    /// The Outline sidebar and Quick Access use the same selected-document
    /// worker and immutable parse. Query/selection changes do not reparse.
    pub fn refresh(&mut self, ctx: &egui::Context, path: &Path, doc: &Document) {
        let language = Language::from_path(path);
        if !self
            .request
            .as_ref()
            .is_some_and(|(_, req)| req.is_current(path, language, doc))
        {
            self.clear();
            if self.worker.is_none() && !self.worker_failed {
                match Worker::spawn(ctx.clone()) {
                    Ok(worker) => self.worker = Some(worker),
                    Err(_) => self.worker_failed = true,
                }
            }
            if let Some(worker) = &self.worker {
                let input = Input::capture(path, language, doc);
                self.ticket = self.ticket.wrapping_add(1);
                if worker.submit(input.clone(), self.ticket) {
                    self.request = Some((self.ticket, input));
                } else {
                    self.worker_failed = true;
                    self.worker = None;
                }
            }
        }
        if let Some(reply) = self.worker.as_ref().and_then(Worker::take) {
            if self
                .request
                .as_ref()
                .is_some_and(|(ticket, _)| *ticket == reply.ticket)
                && reply.outline.is_current(path, language, doc)
            {
                self.outline = Some(reply.outline);
            }
        }
    }
    /// Borrow the actual current parsed tree and its request ticket. No
    /// source capture, allocation, parser, or file access here.
    pub fn current_outline(&self, path: &Path, doc: &Document) -> Option<(u64, &Outline)> {
        let language = Language::from_path(path);
        let (ticket, request) = self.request.as_ref()?;
        let outline = self.outline.as_ref()?;
        (request.is_current(path, language, doc) && outline.is_current(path, language, doc))
            .then_some((*ticket, outline))
    }
    pub fn waiting_message(&self) -> &'static str {
        if self.worker_failed {
            "Outline worker unavailable"
        } else {
            "Loading document symbols…"
        }
    }

    /// Paint a bounded Explorer pane. The selected caret is UTF-8 byte offset.
    /// Returning a range never changes an editor asynchronously: the
    /// coordinator applies it to the *same* currently selected document only.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        current: Option<(&Path, &Document, usize)>,
    ) -> Option<Range<usize>> {
        let Some((path, doc, caret)) = current else {
            self.clear();
            ui.weak("No document open");
            return None;
        };
        self.refresh(ui.ctx(), path, doc);
        let Some(outline) = self.outline.as_ref() else {
            ui.weak(self.waiting_message());
            return None;
        };
        match outline.status() {
            Status::Complete if outline.symbols().is_empty() => {
                ui.weak("No symbols found in this document");
                return None;
            }
            Status::Complete => {}
            Status::RecoveredSyntax => {
                ui.weak("Syntax recovery: some symbols may be missing.");
            }
            Status::Unsupported => {
                ui.weak("No local symbol provider for this language");
                return None;
            }
            Status::Limited(limit) => {
                ui.weak(limit_label(limit));
            }
            Status::Cancelled | Status::Unavailable => {
                ui.weak("Document symbols unavailable");
                return None;
            }
        }
        let rows = outline.symbols();
        if rows.is_empty() {
            return None;
        }
        // Default upstream Outline follows source order with expanded items.
        // Follow cursor is opt-in, and never changes editor selection by itself.
        let mut reveal = false;
        if self.follow_cursor {
            let active = outline.enclosing(caret);
            if active != self.selected {
                self.selected = active;
                reveal = active.is_some();
                let mut ancestor = active
                    .and_then(|id| outline.symbol(id))
                    .and_then(|r| r.parent);
                while let Some(id) = ancestor {
                    self.collapsed.remove(&id);
                    ancestor = outline.symbol(id).and_then(|r| r.parent);
                }
            }
        }
        let visible = visible_rows(outline, &self.collapsed);
        let mut click = None;
        let mut expand_all = false;
        let mut collapse_all = false;
        let palette = super::chrome::paint_palette(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("outline-symbols")
            .max_height(ui.available_height().max(1.));
        if reveal {
            if let Some(at) = visible
                .iter()
                .position(|i| Some(rows[*i].id) == self.selected)
            {
                scroll = scroll.vertical_scroll_offset(
                    (at as f32 * 22.0 - ui.available_height() / 2.0).max(0.),
                );
            }
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            scroll.show_rows(ui, 22., visible.len(), |ui, range| {
                for i in range {
                    let index = visible[i];
                    let row = &rows[index];
                    let has_children = rows
                        .get(index + 1)
                        .is_some_and(|next| next.parent == Some(row.id));
                    let expanded = !self.collapsed.contains(&row.id);
                    let (r, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 22.),
                        egui::Sense::hover(),
                    );
                    let base = r.left()
                        + (row.depth.min(20) as f32 * 8.0).min((r.width() - 55.0).max(0.0));
                    let fold_rect = egui::Rect::from_min_max(
                        egui::pos2(base, r.top()),
                        egui::pos2(base + 16., r.bottom()),
                    );
                    let body =
                        egui::Rect::from_min_max(egui::pos2(base + 16., r.top()), r.right_bottom());
                    let item = ui.interact(body, ui.id().with(row.id), egui::Sense::click());
                    if self.selected == Some(row.id) || item.hovered() {
                        ui.painter().rect_filled(
                            r,
                            0.,
                            if self.selected == Some(row.id) {
                                palette.list_row_over(palette.sidebar, item.has_focus())
                            } else {
                                palette.hover_over(palette.sidebar)
                            },
                        );
                    }
                    if has_children {
                        let fold = ui.interact(
                            fold_rect,
                            ui.id().with((row.id, "fold")),
                            egui::Sense::click(),
                        );
                        super::workbench_icons::paint(
                            ui,
                            fold_rect.center(),
                            if expanded {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            14.,
                            palette.dim,
                        );
                        if fold.clicked() {
                            if expanded {
                                self.collapsed.insert(row.id);
                            } else {
                                self.collapsed.remove(&row.id);
                            }
                            ui.ctx().request_repaint();
                        }
                    }
                    let icon = icon_name(row.kind);
                    super::workbench_icons::paint(
                        ui,
                        egui::pos2(base + 24., r.center().y),
                        icon,
                        16.,
                        icon_color(row.kind, dark, palette.fg),
                    );
                    let clip =
                        egui::Rect::from_min_max(egui::pos2(base + 35., r.top()), r.right_bottom());
                    if clip.is_positive() {
                        ui.painter().with_clip_rect(clip).text(
                            egui::pos2(clip.left(), r.center().y),
                            egui::Align2::LEFT_CENTER,
                            &row.name,
                            egui::FontId::proportional(13.),
                            palette.sidebar_fg,
                        );
                    }
                    let item = item.on_hover_text(format!(
                        "{} • Ln {}, Col {}\n{}",
                        row.kind.name(),
                        row.position.line + 1,
                        row.position.utf16_column + 1,
                        row.name
                    ));
                    if item.clicked() {
                        click = Some(row.id);
                        self.selected = Some(row.id);
                    }
                    item.context_menu(|ui| {
                        ui.checkbox(&mut self.follow_cursor, "Follow Cursor");
                        if ui.button("Collapse All").clicked() {
                            collapse_all = true;
                            ui.close_menu();
                        }
                        if ui.button("Expand All").clicked() {
                            expand_all = true;
                            ui.close_menu();
                        }
                    });
                }
            });
        });
        if collapse_all {
            self.collapsed = rows.iter().filter_map(|r| r.parent).collect();
        }
        if expand_all {
            self.collapsed.clear();
        }
        click.and_then(|id| outline.navigation(id, path, Language::from_path(path), doc))
    }
}
fn visible_rows(outline: &Outline, collapsed: &HashSet<SymbolId>) -> Vec<usize> {
    let mut hidden_below = None;
    let mut result = Vec::with_capacity(outline.symbols().len());
    for (i, row) in outline.symbols().iter().enumerate() {
        if hidden_below.is_some_and(|depth| row.depth > depth) {
            continue;
        }
        hidden_below = collapsed.contains(&row.id).then_some(row.depth);
        result.push(i);
    }
    result
}
pub(crate) fn limit_label(limit: Limit) -> &'static str {
    match limit {
        Limit::DocumentBytes => "Outline unavailable above 64 KiB",
        Limit::ParseTime => "Outline limited by parse time",
        Limit::Nodes => "Outline limited by syntax tree size",
        Limit::Depth => "Outline limited by nesting depth",
        Limit::Symbols => "Outline limited to 1,024 symbols",
        Limit::NameBytes => "Overlong source labels omitted",
    }
}
pub(crate) fn icon_name(kind: SymbolKind) -> &'static str {
    use SymbolKind::*;
    match kind {
        Module => "symbol-module",
        Namespace => "symbol-namespace",
        Class => "symbol-class",
        Struct => "symbol-struct",
        Enum => "symbol-enum",
        Interface => "symbol-interface",
        Implementation => "symbol-struct",
        Method => "symbol-method",
        Constructor => "symbol-constructor",
        Function | Macro => "symbol-function",
        Field => "symbol-field",
        Property => "symbol-property",
        Constant => "symbol-constant",
        Variable => "symbol-variable",
        EnumMember => "symbol-enum-member",
        TypeAlias => "symbol-type-parameter",
        Object => "symbol-object",
        Key => "symbol-key",
    }
}
// Source-derived default dark/light colors from
// src/vs/editor/contrib/symbolIcons/browser/symbolIcons.ts. Custom
// symbolIcon theme overrides are not yet plumbed through PaintPalette.
pub(crate) fn icon_color(kind: SymbolKind, dark: bool, fg: egui::Color32) -> egui::Color32 {
    use SymbolKind::*;
    let rgb = match kind {
        Class | Enum => {
            if dark {
                [238, 157, 40]
            } else {
                [214, 126, 0]
            }
        }
        Method | Constructor | Function => {
            if dark {
                [177, 128, 215]
            } else {
                [101, 45, 144]
            }
        }
        EnumMember | Field | Interface | Variable => {
            if dark {
                [117, 190, 255]
            } else {
                [0, 122, 204]
            }
        }
        _ => return fg,
    };
    egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_for(panel: &mut OutlinePanel, ctx: &egui::Context, path: &Path, doc: &Document) {
        let until = Instant::now() + Duration::from_secs(5);
        while panel.outline.is_none() {
            panel.refresh(ctx, path, doc);
            assert!(Instant::now() < until, "background outline did not return");
            thread::sleep(Duration::from_millis(3));
        }
    }
    #[test]
    fn latest_selected_tab_and_revision_only() {
        let ctx = egui::Context::default();
        let mut panel = OutlinePanel::default();
        let a = Document::from("fn old() {}");
        let mut b = Document::from("fn new() {}");
        let old = Path::new("old.rs");
        let new = Path::new("new.rs");
        panel.refresh(&ctx, old, &a);
        panel.refresh(&ctx, new, &b);
        wait_for(&mut panel, &ctx, new, &b);
        let result = panel.outline.as_ref().unwrap();
        assert_eq!(result.symbols()[0].name, "new");
        let id = result.symbols()[0].id;
        assert!(result.navigation(id, old, Language::Rust, &a).is_none());
        b.replace_bytes(3..6, "changed").unwrap();
        panel.refresh(&ctx, new, &b);
        wait_for(&mut panel, &ctx, new, &b);
        let result = panel.outline.as_ref().unwrap();
        assert_eq!(result.symbols()[0].name, "changed");
        assert!(result.navigation(id, new, Language::Rust, &b).is_none());
        panel.clear();
        assert!(panel.outline.is_none() && panel.request.is_none());
    }

    #[test]
    fn nested_collapse_hides_only_descendants_and_keeps_later_siblings() {
        let doc = Document::from("mod a { fn f() {} mod m { fn g() {} } } fn h() {}");
        let o = Outline::parse(Input::capture(Path::new("a.rs"), Language::Rust, &doc));
        let collapsed = [o.symbols()[0].id].into_iter().collect();
        let names: Vec<_> = visible_rows(&o, &collapsed)
            .iter()
            .map(|i| o.symbols()[*i].name.as_str())
            .collect();
        assert_eq!(names, ["a", "h"]);
    }

    #[test]
    fn quick_and_sidebar_share_ticket_but_reload_with_same_text_replaces_it() {
        let ctx = egui::Context::default();
        let mut panel = OutlinePanel::default();
        let a = Document::from("fn same() {}");
        let path = Path::new("same.rs");
        panel.refresh(&ctx, path, &a);
        wait_for(&mut panel, &ctx, path, &a);
        let (ticket, outline) = panel.current_outline(path, &a).unwrap();
        let id = outline.symbols()[0].id;
        for _ in 0..10 {
            panel.refresh(&ctx, path, &a);
            let (again, outline) = panel.current_outline(path, &a).unwrap();
            assert_eq!(again, ticket);
            assert_eq!(outline.symbols()[0].id, id);
        }
        let replacement = Document::from("fn same() {}");
        assert!(panel.current_outline(path, &replacement).is_none());
        panel.refresh(&ctx, path, &replacement);
        wait_for(&mut panel, &ctx, path, &replacement);
        let (new_ticket, new_outline) = panel.current_outline(path, &replacement).unwrap();
        assert_ne!(ticket, new_ticket);
        assert_ne!(new_outline.symbols()[0].id, id);
    }
}
