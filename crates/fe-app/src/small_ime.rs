//! Composition transaction adapter for the native small editor. Unlike egui
//! 0.29.1's TextEdit::events (which writes marked text into TextBuffer on
//! Preedit), the marked string here is a bounded, paint-only preview. Only
//! an actual Commit may change the canonical rope, in one checked splice.
//! Code-OSS textAreaEditContextInput.ts distinguishes composition lifecycle
//! from typing; the immutable draft/commit transaction is Fe's implementation
//! specific to the native host (pinned Code-OSS MIT notice in docs/parity).
use super::{
    model::{Model, Tab, MAX, VIRTUAL_THRESHOLD},
    small_input,
};
use eframe::egui::{self, Event, ImeEvent, Key};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

const MAX_PREEDIT_BYTES: usize = 16 * 1024;
const MAX_COMMIT_BYTES: usize = 1024 * 1024;
const MAX_COMMITS_PER_FRAME: usize = 32;

/// The actual focused view, not merely its shared working-copy identity.
#[derive(Clone, Copy, Debug)]
pub struct View<'a> {
    pub widget: egui::Id,
    pub copy: u64,
    pub path: Option<&'a Path>,
}
impl<'a> View<'a> {
    fn legacy(copy: u64, path: Option<&'a Path>) -> Self {
        Self {
            widget: egui::Id::new(("editor", copy)),
            copy,
            path,
        }
    }
}

#[derive(Clone, Debug)]
struct Origin {
    copy: u64,
    path: Option<PathBuf>,
    instance: u64,
    epoch: u64,
    widget: egui::Id,
    selection: (usize, usize),
    range: Range<usize>,
}
impl Origin {
    fn capture(view: View<'_>, model: &Model, selection: (usize, usize)) -> Option<Self> {
        let doc = &model.doc;
        if selection.0 > doc.len_chars() || selection.1 > doc.len_chars() {
            return None;
        }
        let selection = small_input::snap_selection(doc, selection);
        let start = doc.char_to_byte(selection.0.min(selection.1)).ok()?;
        let end = doc.char_to_byte(selection.0.max(selection.1)).ok()?;
        // char_to_byte accepts scalar boundaries, including CRLF interiors;
        // logical positions must also be checked before canonical mutation.
        doc.byte_to_position(start).ok()?;
        doc.byte_to_position(end).ok()?;
        Some(Self {
            copy: view.copy,
            path: view.path.map(Path::to_path_buf),
            instance: doc.instance_id(),
            epoch: doc.change_epoch(),
            widget: view.widget,
            selection,
            range: start..end,
        })
    }
    fn matches(&self, view: View<'_>, model: &Model, selection: (usize, usize)) -> bool {
        self.copy == view.copy
            && self.widget == view.widget
            && self.path.as_deref() == view.path
            && self.instance == model.doc.instance_id()
            && self.epoch == model.doc.change_epoch()
            && selection.0 <= model.doc.len_chars()
            && selection.1 <= model.doc.len_chars()
            && self.selection == small_input::snap_selection(&model.doc, selection)
    }
}

#[cfg(test)]
fn widget_id(tab: &Tab) -> egui::Id {
    egui::Id::new(("editor", tab.id))
}

struct Composition {
    origin: Origin,
    marked: String,
}

#[derive(Default)]
pub struct SmallIme {
    composition: Option<Composition>,
    // Winit/egui-winit can deliver Disabled before Commit, even in separate
    // frames. Keep a non-active identity/range only, with no marked bytes.
    // Same-origin late Commit is valid; normal typing/caret motion is not
    // blocked. A new Enabled replaces this origin.
    recently_disabled: Option<Origin>,
    // Explicit focus/selection/version cancellation cannot let an unowned
    // late Commit acquire the selection of a new editor. Require a fresh
    // Enabled (which egui-winit emits before a new nonempty Preedit).
    fenced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Commit {
    pub copy: u64,
    pub before_revision: u64,
    pub after_revision: u64,
    pub before: (usize, usize),
    pub after: (usize, usize),
}

#[derive(Default, Debug)]
pub struct Route {
    /// The editor's composing frame owns competing key/text/paste actions.
    /// Merely toggling IME availability does not own normal typing.
    pub owned: bool,
    pub commits: Vec<Commit>,
    pub notice: Option<&'static str>,
    /// Canonical bytes crossed the bounded small-editor threshold during a
    /// committed transaction. The caller must promote the shared copy and
    /// active view immediately, using the last Commit.after selection.
    /// The oversized small mirror is intentionally not materialized.
    pub promote: bool,
}

fn commit(
    view: View<'_>,
    model: &mut Model,
    origin: Origin,
    value: &str,
    selection: (usize, usize),
    remaining: usize,
) -> Result<(Commit, usize), &'static str> {
    if !origin.matches(view, model, selection) {
        return Err("IME composition canceled because the editor changed");
    }
    let doc = &mut model.doc;
    if value.len() > remaining || value.len() > MAX_COMMIT_BYTES {
        return Err("IME commit exceeds the undoable input limit");
    }
    let text = small_input::normalize_insert(value, doc.preferred_eol());
    let edit_bytes = origin
        .range
        .len()
        .checked_add(text.len())
        .filter(|n| *n <= remaining && *n <= MAX_COMMIT_BYTES)
        .ok_or("IME commit exceeds the undoable input limit")?;
    if doc
        .len_bytes()
        .checked_sub(origin.range.len())
        .and_then(|n| n.checked_add(text.len()))
        .is_none_or(|n| n > MAX)
    {
        return Err("IME commit exceeds the document limit");
    }
    let before_revision = doc.revision();
    let end = origin.selection.0.min(origin.selection.1) + text.chars().count();
    doc.replace_bytes(origin.range, &text)
        .map_err(|_| "IME commit did not map to a valid original range")?;
    // The original selected endpoints were logical positions; the inserted
    // normalized text can still join a neighboring CR/LF at an edge.
    let after = small_input::snap_selection(doc, (end, end));
    Ok((
        Commit {
            copy: view.copy,
            before_revision,
            after_revision: doc.revision(),
            before: origin.selection,
            after,
        },
        edit_bytes,
    ))
}

fn is_ime(e: &Event) -> bool {
    matches!(e, Event::Ime(_))
}
fn competing(e: &Event) -> bool {
    matches!(
        e,
        Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Key { .. }
    )
}

// Losing editor ownership must not steal a new widget's normal Text, paste,
// copy or key action. Discard only stale IME packets and their exact Text
// echoes; keep the pressed pointer so the new control can claim focus.
fn discard_stale(c: &egui::Context, same_composition: bool) {
    c.input_mut(|input| {
        let echoes = input
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Ime(ImeEvent::Commit(s)) if !s.is_empty() => Some(s.as_str()),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        let keep = input
            .events
            .iter()
            .map(|e| {
                !(is_ime(e)
                    || same_composition && competing(e)
                    || matches!(e, Event::Text(s) if echoes.contains(s.as_str())))
            })
            .collect::<Vec<_>>();
        let mut keep = keep.into_iter();
        input.events.retain(|_| keep.next().unwrap_or(false));
    });
}

impl SmallIme {
    pub fn active(&self) -> bool {
        self.composition.is_some()
    }

    pub fn cancel(&mut self) {
        if self.composition.take().is_some() || self.recently_disabled.take().is_some() {
            self.fenced = true;
        }
        self.recently_disabled = None;
    }

    /// Legacy single-pane wrapper. Grouped coordinators use route_model and
    /// perform one copy-wide promotion after receiving the final transaction.
    pub fn route(
        &mut self,
        c: &egui::Context,
        mut tab: Option<&mut Tab>,
        focused: bool,
        selection: (usize, usize),
        read_only: bool,
    ) -> Route {
        let target = tab
            .as_mut()
            .filter(|t| t.viewport.is_none())
            .map(|t| (View::legacy(t.id, t.path.as_deref()), &mut t.model));
        let result = self.route_model(c, target, focused, selection, read_only);
        if result.promote {
            if let (Some(tab), Some(last)) = (tab, result.commits.last()) {
                let mut state = super::virtual_editor::State::default();
                state.select(&tab.model.doc, last.after.0, last.after.1);
                tab.promote(state);
            }
        }
        result
    }

    /// Call exactly once before editor commands and TextEdit::show, even when
    /// the editor is no longer eligible due to focus change/modal/selection.
    /// The caller's focused bit gates pending user selection and other
    /// workbench input owners; native widget/window focus is checked again.
    /// No input is routed to virtual editors, except suppression of an
    /// explicitly canceled small composition's stale unowned events.
    pub fn route_model(
        &mut self,
        c: &egui::Context,
        target: Option<(View<'_>, &mut Model)>,
        focused: bool,
        selection: (usize, usize),
        read_only: bool,
    ) -> Route {
        let small_widget_focused = target.as_ref().is_some_and(|(view, model)| {
            !model.is_virtualized() && c.memory(|m| m.has_focus(view.widget))
        });
        let eligible = focused && !read_only && c.input(|i| i.focused) && small_widget_focused;
        let origin = self
            .composition
            .as_ref()
            .map(|s| &s.origin)
            .or(self.recently_disabled.as_ref());
        let invalid = origin.is_some_and(|o| {
            !eligible
                || !target
                    .as_ref()
                    .is_some_and(|(view, model)| o.matches(*view, model, selection))
        });
        let pointer_or_escape = origin.is_some()
            && c.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::PointerButton { pressed: true, .. }
                            | Event::Key {
                                key: Key::Escape,
                                pressed: true,
                                ..
                            }
                    )
                })
            });
        if invalid || pointer_or_escape {
            let same_owner = eligible
                && self.active()
                && origin.is_some_and(|o| {
                    target.as_ref().is_some_and(|(view, model)| {
                        o.copy == view.copy
                            && o.instance == model.doc.instance_id()
                            && o.widget == view.widget
                    })
                });
            self.cancel();
            let has_ime = c.input(|i| i.events.iter().any(is_ime));
            if has_ime || (same_owner && pointer_or_escape) {
                discard_stale(c, same_owner);
            }
            return Route {
                owned: same_owner && (has_ime || pointer_or_escape),
                ..Route::default()
            };
        }
        if !eligible {
            // A gated frame may still have the previous editor's focus in
            // egui memory (pending programmatic selection/modal opening).
            // Never let the fallback mutable TextEdit consume those IME
            // packets. Leave unrelated normal input for the new control.
            if small_widget_focused && c.input(|i| i.events.iter().any(is_ime)) {
                discard_stale(c, false);
                return Route::default();
            }
            // Active owner already canceled above. A new Enabled belongs to
            // the genuinely focused other widget and must not be swallowed.
            // Only unowned stale composition events are fenced off.
            if self.fenced {
                let fresh = c.input(|i| {
                    i.events
                        .iter()
                        .any(|e| matches!(e, Event::Ime(ImeEvent::Enabled)))
                });
                if fresh {
                    self.fenced = false;
                } else if c.input(|i| i.events.iter().any(is_ime)) {
                    discard_stale(c, false);
                }
            }
            return Route::default();
        }
        if self.fenced
            && !c.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::Ime(ImeEvent::Enabled)))
            })
        {
            if c.input(|i| i.events.iter().any(is_ime)) {
                discard_stale(c, false);
            }
            return Route::default();
        }
        if !self.active() && !c.input(|i| i.events.iter().any(is_ime)) {
            return Route::default();
        }
        let (view, model) = target.unwrap();
        let mut selection = selection;
        let mut result = Route {
            owned: self.active(),
            ..Route::default()
        };
        // No copying of possibly large raw text. Move events from the current
        // frame, process in native ordering, then return all non-owned events.
        let mut events = c.input_mut(|i| std::mem::take(&mut i.events));
        let mut retained = Vec::with_capacity(events.len());
        let mut spent = 0;
        for event in events.drain(..) {
            match event {
                Event::Ime(ImeEvent::Enabled) => {
                    self.fenced = false;
                    self.recently_disabled = None;
                    // Enabled is availability, not necessarily marked text.
                    // A repeated Enabled during an actual preedit is harmless.
                }
                Event::Ime(ImeEvent::Disabled) => {
                    if let Some(s) = self.composition.take() {
                        result.owned = true;
                        self.recently_disabled = Some(s.origin);
                    }
                }
                Event::Ime(ImeEvent::Preedit(marked)) => {
                    if self.fenced {
                        result.owned = true;
                        continue;
                    }
                    if marked.is_empty() && self.composition.is_none() {
                        continue;
                    }
                    result.owned = true;
                    if marked.len() > MAX_PREEDIT_BYTES {
                        self.composition = None;
                        self.recently_disabled = None;
                        self.fenced = true;
                        result.notice = Some("IME marked text exceeds the preview limit");
                        continue;
                    }
                    let source = self
                        .composition
                        .take()
                        .map(|s| s.origin)
                        .or(self.recently_disabled.take())
                        .or_else(|| Origin::capture(view, model, selection));
                    if let Some(origin) = source {
                        self.composition = Some(Composition { origin, marked });
                    } else {
                        self.fenced = true;
                        result.notice = Some("IME selection is not a valid logical range");
                    }
                }
                Event::Ime(ImeEvent::Commit(value)) => {
                    result.owned = true;
                    if self.fenced {
                        continue;
                    }
                    let source = self
                        .composition
                        .take()
                        .map(|s| s.origin)
                        .or(self.recently_disabled.take());
                    if value.is_empty() {
                        // Empty commit is cancellation, not deletion of a
                        // selected range. Fence late packets until new Enabled.
                        self.fenced = source.is_some();
                        continue;
                    }
                    if result.commits.len() >= MAX_COMMITS_PER_FRAME {
                        self.fenced = true;
                        result.notice = Some("Too many IME commits in one input frame");
                        continue;
                    }
                    let Some(origin) = source.or_else(|| Origin::capture(view, model, selection))
                    else {
                        self.fenced = true;
                        result.notice = Some("IME selection is not a valid logical range");
                        continue;
                    };
                    match commit(
                        view,
                        model,
                        origin,
                        &value,
                        selection,
                        MAX_COMMIT_BYTES - spent,
                    ) {
                        Ok((change, bytes)) => {
                            selection = change.after;
                            spent += bytes;
                            result.commits.push(change);
                        }
                        Err(reason) => {
                            self.fenced = true;
                            result.notice = Some(reason);
                        }
                    }
                }
                ordinary => retained.push(ordinary),
            }
        }
        // During an actual composition, the platform's Key::Enter/Text echo
        // and editing/navigation keys belong to IME, not document commands.
        // Copy is harmless; the native widget can copy the canonical selection.
        if result.owned {
            retained.retain(|e| !competing(e));
        }
        c.input_mut(|i| i.events = retained);

        if !result.commits.is_empty() {
            if model.doc.len_bytes() >= VIRTUAL_THRESHOLD {
                // Migrate this copy only after the committed frame. The
                // grouped coordinator owns its shared model + every viewport.
                self.cancel();
                result.promote = true;
            } else {
                model.sync_small_mirror();
            }
        }
        result
    }

    /// Draw real marked text at the actual TextEdit layout cursor, clipped to
    /// the text surface. No reflow or syntax request for uncommitted content.
    /// egui-winit 0.29.1 forwards IMEOutput.rect (not cursor_rect) to
    /// set_ime_cursor_area, so both must describe the transformed caret, not
    /// the entire editor widget. The host discards the native marked selection
    /// offsets; the candidate rectangle uses the end of the marked text.
    #[cfg(test)]
    pub fn paint(
        &mut self,
        ui: &egui::Ui,
        tab: &Tab,
        out: &egui::text_edit::TextEditOutput,
        font: &egui::FontId,
    ) {
        self.paint_model(
            ui,
            View::legacy(tab.id, tab.path.as_deref()),
            &tab.model,
            out,
            font,
        );
    }

    pub fn paint_model(
        &mut self,
        ui: &egui::Ui,
        view: View<'_>,
        model: &Model,
        out: &egui::text_edit::TextEditOutput,
        font: &egui::FontId,
    ) {
        if out.response.id != view.widget {
            return;
        }
        // Unfocused siblings may render the same working copy in one frame.
        // They must not cancel or paint the marked text owned by another view.
        let origin = self
            .composition
            .as_ref()
            .map(|s| &s.origin)
            .or(self.recently_disabled.as_ref());
        if origin.is_some_and(|o| o.widget != view.widget) {
            return;
        }
        if !out.response.has_focus() || !ui.input(|i| i.focused) {
            self.cancel();
            return;
        }
        let Some(range) = out.cursor_range else {
            self.cancel();
            return;
        };
        let directed = (range.secondary.ccursor.index, range.primary.ccursor.index);
        if self
            .composition
            .as_ref()
            .is_some_and(|s| !s.origin.matches(view, model, directed))
        {
            self.cancel();
        }
        let mut caret = out
            .galley
            .pos_from_cursor(&range.primary)
            .translate(out.galley_pos.to_vec2());
        let clip = out.text_clip_rect.intersect(ui.clip_rect());
        if let Some(s) = self.composition.as_ref() {
            let start = s.origin.selection.0.min(s.origin.selection.1);
            let at = out
                .galley
                .pos_from_ccursor(egui::text::CCursor::new(start))
                .translate(out.galley_pos.to_vec2());
            caret = at;
            if !s.marked.is_empty() && clip.intersects(at.expand(1.)) {
                let displayed = small_input::normalize_insert(&s.marked, "\n");
                let color = ui.visuals().text_color();
                let marked = ui.fonts(|f| {
                    // Use the actual source galley's already-quantized row
                    // height, including editor.lineHeight overrides. Marked
                    // text, its underline and candidate caret must share the
                    // real editor row geometry rather than default font rows.
                    let mut format = egui::TextFormat::simple(font.clone(), color);
                    format.line_height = Some(at.height().max(1.));
                    let mut job =
                        egui::text::LayoutJob::single_section(displayed.to_string(), format);
                    job.wrap.max_width = (clip.right() - at.left()).max(font.size * 2.);
                    f.layout_job(job)
                });
                let painter = ui.painter().with_clip_rect(clip);
                let pos = at.left_top();
                let bounds = egui::Rect::from_min_size(pos, marked.size());
                painter.rect_filled(bounds.expand(1.), 0., ui.visuals().extreme_bg_color);
                for row in &marked.rows {
                    let r = row.rect.translate(pos.to_vec2());
                    painter.line_segment(
                        [r.left_bottom(), r.right_bottom()],
                        egui::Stroke::new(1., color),
                    );
                }
                painter.galley(pos, marked.clone(), color);
                caret = marked
                    .pos_from_ccursor(egui::text::CCursor::new(displayed.chars().count()))
                    .translate(pos.to_vec2());
                painter.line_segment(
                    [caret.left_top(), caret.left_bottom()],
                    egui::Stroke::new(1., color),
                );
            }
        }
        if !clip.is_positive() {
            return;
        }
        // Clamp off-screen candidate coordinates to the visible text view.
        let x = caret.left().clamp(clip.left(), clip.right());
        let y = caret.top().clamp(clip.top(), clip.bottom());
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, y),
            egui::vec2(1., caret.height().max(1.).min((clip.bottom() - y).max(1.))),
        );
        let transform = ui
            .memory(|m| m.layer_transforms.get(&ui.layer_id()).copied())
            .unwrap_or_default();
        ui.ctx().output_mut(|o| {
            // Don't enable an IME for a widget the host considered read-only.
            if let Some(ime) = o.ime.as_mut() {
                ime.rect = transform * rect;
                ime.cursor_rect = transform * rect;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Model, widget_edit::WidgetEdit};
    use egui::{pos2, vec2, Modifiers, RawInput, Rect};

    fn tab(id: u64, source: &str) -> Tab {
        let mut t = Tab::new(id);
        t.model = Model::new(source.into());
        t
    }
    fn ime(event: ImeEvent) -> Event {
        Event::Ime(event)
    }
    fn mark(value: &str) -> Event {
        ime(ImeEvent::Preedit(value.into()))
    }
    fn done(value: &str) -> Event {
        ime(ImeEvent::Commit(value.into()))
    }
    fn key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }
    fn set_selection(c: &egui::Context, id: egui::Id, s: (usize, usize)) {
        let mut state = egui::TextEdit::load_state(c, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(s.0),
                egui::text::CCursor::new(s.1),
            )));
        egui::TextEdit::store_state(c, id, state);
    }
    fn selection(c: &egui::Context, id: egui::Id) -> (usize, usize) {
        egui::TextEdit::load_state(c, id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| (r.secondary.index, r.primary.index))
            .unwrap_or((0, 0))
    }
    struct Painted {
        route: Route,
        output: egui::FullOutput,
    }
    // Real native TextEdit and WidgetEdit on an offscreen egui frame. Feed
    // synthetic IME events through the same route/commit/paint order the app
    // uses, without a window, external input, clipboard or project execution.
    fn frame(
        c: &egui::Context,
        driver: &mut SmallIme,
        t: &mut Tab,
        events: Vec<Event>,
        at: Option<(usize, usize)>,
    ) -> Painted {
        let id = widget_id(t);
        let mut routed = None;
        let output = c.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(800., 600.))),
                focused: true,
                events,
                ..RawInput::default()
            },
            |c| {
                c.memory_mut(|m| m.request_focus(id));
                if let Some(s) = at {
                    set_selection(c, id, s);
                }
                let s = selection(c, id);
                let route = driver.route(c, Some(t), true, s, false);
                if let Some(last) = route.commits.last() {
                    set_selection(c, id, last.after);
                }
                if t.viewport.is_none() {
                    egui::CentralPanel::default().show(c, |ui| {
                        let mut tx = WidgetEdit::new(&mut t.model);
                        let mut out =
                            egui::TextEdit::multiline(&mut tx as &mut dyn egui::TextBuffer)
                                .id(id)
                                .code_editor()
                                .desired_width(700.)
                                .show(ui);
                        tx.finish().unwrap();
                        out.state.clear_undoer();
                        egui::TextEdit::store_state(c, id, out.state.clone());
                        driver.paint(ui, t, &out, &egui::FontId::monospace(14.));
                    });
                }
                routed = Some(route);
            },
        );
        Painted {
            route: routed.unwrap(),
            output,
        }
    }
    fn has_label(shape: &egui::Shape, value: &str) -> bool {
        match shape {
            egui::Shape::Text(t) => t.galley.text() == value,
            egui::Shape::Vec(items) => items.iter().any(|s| has_label(s, value)),
            _ => false,
        }
    }

    #[test]
    fn offscreen_marked_unicode_is_painted_but_never_mutates_saved_model_until_commit() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut t = tab(7, "prefix 🦀 tail\r\n");
        let id = widget_id(&t);
        frame(&c, &mut driver, &mut t, vec![], Some((8, 7)));
        let origin = selection(&c, id);
        assert_eq!(origin, (8, 7));
        let initial = t.model.doc.revision();
        let painted = frame(
            &c,
            &mut driver,
            &mut t,
            vec![ime(ImeEvent::Enabled), mark("候補")],
            None,
        );
        assert!(painted.route.owned);
        assert!(driver.active());
        assert!(painted.route.commits.is_empty());
        assert!(painted
            .output
            .shapes
            .iter()
            .any(|s| has_label(&s.shape, "候補")));
        let native = painted
            .output
            .platform_output
            .ime
            .expect("native candidate output");
        assert_eq!(native.rect, native.cursor_rect);
        assert!(native.rect.width() <= 2.);
        assert!(native.rect.left() > 20.);
        assert_eq!(t.model.doc.revision(), initial);
        assert_eq!(t.model.text, "prefix 🦀 tail\r\n");
        assert!(!t.model.doc.is_dirty());
        assert!(!t.model.doc.can_undo());
        let painted = frame(
            &c,
            &mut driver,
            &mut t,
            vec![mark("確定"), Event::Text("確定".into()), key(Key::Enter)],
            None,
        );
        assert!(painted.route.owned);
        assert_eq!(t.model.doc.revision(), initial);
        let committed = frame(
            &c,
            &mut driver,
            &mut t,
            vec![
                ime(ImeEvent::Disabled),
                done("漢字🙂"),
                ime(ImeEvent::Disabled),
                Event::Text("漢字🙂".into()),
                key(Key::Enter),
            ],
            None,
        );
        assert_eq!(committed.route.commits.len(), 1);
        assert_eq!(committed.route.commits[0].before, origin);
        assert_eq!(committed.route.commits[0].after, (10, 10));
        assert_eq!(t.model.doc.to_string(), "prefix 漢字🙂 tail\r\n");
        assert_eq!(t.model.text, t.model.doc.to_string());
        assert!(t.model.doc.is_dirty());
        assert!(!driver.active());
        t.model.history(false);
        assert_eq!(t.model.text, "prefix 🦀 tail\r\n");
        assert!(!t.model.doc.is_dirty());
        assert!(!t.model.doc.can_undo());
        t.model.history(true);
        assert_eq!(t.model.text, "prefix 漢字🙂 tail\r\n");
    }

    #[test]
    fn enabled_only_keeps_ordinary_input_and_empty_commit_never_deletes_selected_text() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut t = tab(1, "ab");
        frame(&c, &mut driver, &mut t, vec![], Some((1, 1)));
        let availability = frame(
            &c,
            &mut driver,
            &mut t,
            vec![ime(ImeEvent::Enabled), Event::Text("x".into())],
            None,
        );
        assert!(!availability.route.owned);
        assert!(!driver.active());
        assert_eq!(t.model.text, "axb");
        t.model.history(false);
        frame(
            &c,
            &mut driver,
            &mut t,
            vec![ime(ImeEvent::Enabled), mark("仮")],
            Some((2, 0)),
        );
        let canceled = frame(
            &c,
            &mut driver,
            &mut t,
            vec![mark(""), done(""), ime(ImeEvent::Disabled)],
            None,
        );
        assert!(canceled.route.owned);
        assert!(!driver.active());
        assert!(canceled.route.commits.is_empty());
        assert_eq!(t.model.text, "ab");
        assert!(!t.model.doc.is_dirty());
        assert!(!t.model.doc.can_undo());
    }

    #[test]
    fn disabled_without_commit_cancels_preview_and_separate_frame_commit_keeps_origin() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut t = tab(2, "αβγ");
        frame(
            &c,
            &mut driver,
            &mut t,
            vec![ime(ImeEvent::Enabled), mark("候")],
            Some((2, 1)),
        );
        frame(&c, &mut driver, &mut t, vec![ime(ImeEvent::Disabled)], None);
        assert!(!driver.active());
        assert!(!t.model.doc.is_dirty());
        assert_eq!(t.model.text, "αβγ");
        let next = frame(
            &c,
            &mut driver,
            &mut t,
            vec![done("字"), ime(ImeEvent::Disabled)],
            None,
        );
        assert_eq!(next.route.commits[0].before, (2, 1));
        assert_eq!(t.model.text, "α字γ");
    }

    #[test]
    fn stale_origin_cannot_edit_replaced_document_or_new_caret_or_renamed_path() {
        for case in 0..4 {
            let c = egui::Context::default();
            let mut driver = SmallIme::default();
            let mut t = tab(3, "abcd");
            frame(
                &c,
                &mut driver,
                &mut t,
                vec![ime(ImeEvent::Enabled), mark("妄")],
                Some((3, 1)),
            );
            let at = match case {
                0 => {
                    t.model = Model::new("wxyz".into());
                    (3, 1)
                }
                1 => {
                    t.model.doc.replace_bytes(0..1, "q").unwrap();
                    t.model.sync_small_mirror();
                    (3, 1)
                }
                2 => {
                    t.path = Some(PathBuf::from("/synthetic/rename"));
                    (3, 1)
                }
                _ => (0, 0),
            };
            let before = t.model.doc.to_string();
            let revision = t.model.doc.revision();
            let rejected = frame(
                &c,
                &mut driver,
                &mut t,
                vec![done("BAD"), Event::Text("BAD".into())],
                Some(at),
            );
            assert!(rejected.route.commits.is_empty());
            assert!(!driver.active());
            assert_eq!(t.model.doc.revision(), revision);
            assert_eq!(t.model.text, before);
            let accepted = frame(
                &c,
                &mut driver,
                &mut t,
                vec![ime(ImeEvent::Enabled), mark("新"), done("新")],
                Some(at),
            );
            assert_eq!(accepted.route.commits.len(), 1);
        }
    }

    #[test]
    fn focus_switch_drops_only_old_ime_and_exact_echo_not_new_widgets_input() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut t = tab(3, "abc");
        frame(
            &c,
            &mut driver,
            &mut t,
            vec![ime(ImeEvent::Enabled), mark("候")],
            Some((2, 1)),
        );
        let fresh_tab = tab(4, "xyz");
        let _ = c.run(
            RawInput {
                focused: true,
                events: vec![
                    done("stale"),
                    Event::Text("stale".into()),
                    Event::Text("search".into()),
                    Event::Copy,
                    key(Key::ArrowRight),
                ],
                ..Default::default()
            },
            |c| {
                c.memory_mut(|m| m.request_focus(widget_id(&fresh_tab)));
                let route = driver.route(c, None, false, (0, 0), false);
                assert!(!route.owned);
                assert!(route.commits.is_empty());
                assert_eq!(
                    c.input(|i| i.events.clone()),
                    vec![
                        Event::Text("search".into()),
                        Event::Copy,
                        key(Key::ArrowRight)
                    ]
                );
            },
        );
        assert_eq!(t.model.text, "abc");
        assert!(!t.model.doc.is_dirty());
        assert!(!driver.active());
        // New unrelated IME belongs to the new owner's widget.
        let _ = c.run(
            RawInput {
                focused: true,
                events: vec![ime(ImeEvent::Enabled), mark("新的")],
                ..Default::default()
            },
            |c| {
                driver.route(c, None, false, (0, 0), false);
                assert_eq!(c.input(|i| i.events.len()), 2);
            },
        );
    }

    #[test]
    fn normalized_crlf_and_multiple_native_commits_keep_one_edit_each() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut t = tab(5, "a\r\nb\r\n");
        let first = frame(
            &c,
            &mut driver,
            &mut t,
            vec![
                ime(ImeEvent::Enabled),
                done("甲\n"),
                ime(ImeEvent::Disabled),
                ime(ImeEvent::Enabled),
                done("乙"),
            ],
            Some((2, 2)),
        );
        assert_eq!(first.route.commits.len(), 2);
        // Original interior CRLF caret is normalized before CR.
        assert_eq!(t.model.text, "a甲\r\n乙\r\nb\r\n");
        assert_eq!(first.route.commits[0].before, (1, 1));
        assert_eq!(first.route.commits[1].before, first.route.commits[0].after);
        t.model.history(false);
        assert_eq!(t.model.text, "a甲\r\n\r\nb\r\n");
        t.model.history(false);
        assert_eq!(t.model.text, "a\r\nb\r\n");
    }

    #[test]
    fn readonly_and_pending_selection_gate_never_forward_ime_to_the_small_widget() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut t = tab(11, "abc");
        for (focused, read_only) in [(true, true), (false, false)] {
            let _ = c.run(
                RawInput {
                    focused: true,
                    events: vec![
                        ime(ImeEvent::Enabled),
                        mark("候"),
                        done("x"),
                        Event::Text("x".into()),
                    ],
                    ..Default::default()
                },
                |c| {
                    c.memory_mut(|m| m.request_focus(widget_id(&t)));
                    let route = driver.route(c, Some(&mut t), focused, (1, 2), read_only);
                    assert!(route.commits.is_empty());
                    assert!(!driver.active());
                    assert!(c.input(|i| i.events.is_empty()));
                },
            );
        }
        assert_eq!(t.model.text, "abc");
        assert!(!t.model.doc.is_dirty());
    }

    #[test]
    fn grouped_shared_copy_preedit_is_owned_by_one_view_and_sibling_paint_is_inert() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut model = Model::new("hello".into());
        let first = View {
            widget: egui::Id::new(("group-editor", 1_u64)),
            copy: 73,
            path: None,
        };
        let second = View {
            widget: egui::Id::new(("group-editor", 2_u64)),
            copy: 73,
            path: None,
        };
        let output = c.run(
            RawInput {
                focused: true,
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(800., 600.))),
                events: vec![ime(ImeEvent::Enabled), mark("文")],
                ..Default::default()
            },
            |c| {
                c.memory_mut(|m| m.request_focus(first.widget));
                set_selection(c, first.widget, (1, 3));
                set_selection(c, second.widget, (1, 3));
                let route = driver.route_model(c, Some((first, &mut model)), true, (1, 3), false);
                assert!(route.owned && route.commits.is_empty() && !route.promote);
                egui::CentralPanel::default().show(c, |ui| {
                    for v in [first, second] {
                        let mut tx = WidgetEdit::new(&mut model);
                        let out = egui::TextEdit::multiline(&mut tx as &mut dyn egui::TextBuffer)
                            .id(v.widget)
                            .desired_width(400.)
                            .show(ui);
                        tx.finish().unwrap();
                        driver.paint_model(ui, v, &model, &out, &egui::FontId::monospace(14.));
                        assert!(driver.active(), "sibling paint must never cancel the owner");
                    }
                });
            },
        );
        assert_eq!(
            output
                .shapes
                .iter()
                .filter(|s| has_label(&s.shape, "文"))
                .count(),
            1
        );
        assert_eq!(model.text, "hello");
        assert!(!model.doc.is_dirty());
        // Same working copy, path, revision and exact selected scalars: only
        // the view's widget ID changed. A delayed commit cannot cross panes.
        let _ = c.run(
            RawInput {
                focused: true,
                events: vec![done("BAD"), Event::Text("BAD".into())],
                ..Default::default()
            },
            |c| {
                c.memory_mut(|m| m.request_focus(second.widget));
                let route = driver.route_model(c, Some((second, &mut model)), true, (1, 3), false);
                assert!(route.commits.is_empty());
                assert!(!driver.active());
                assert!(c.input(|i| i.events.is_empty()));
            },
        );
        assert_eq!(model.text, "hello");
        let _ = c.run(
            RawInput {
                focused: true,
                events: vec![ime(ImeEvent::Enabled), mark("新"), done("新")],
                ..Default::default()
            },
            |c| {
                c.memory_mut(|m| m.request_focus(second.widget));
                let route = driver.route_model(c, Some((second, &mut model)), true, (1, 3), false);
                assert_eq!(route.commits.len(), 1);
                assert_eq!(route.commits[0].copy, 73);
            },
        );
        assert_eq!(model.text, "h新lo");
    }

    #[test]
    fn grouped_route_returns_one_promotion_request_without_flattening_large_mirror() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let original = "a".repeat(VIRTUAL_THRESHOLD - 1);
        let mut model = Model::new(original.clone());
        let view = View {
            widget: egui::Id::new(("group-editor", 9_u64)),
            copy: 42,
            path: None,
        };
        let at = model.doc.len_chars();
        let _ = c.run(
            RawInput {
                focused: true,
                events: vec![ime(ImeEvent::Enabled), mark("文")],
                ..Default::default()
            },
            |c| {
                c.memory_mut(|m| m.request_focus(view.widget));
                let route = driver.route_model(c, Some((view, &mut model)), true, (at, at), false);
                assert!(!route.promote);
                assert!(!model.doc.is_dirty());
            },
        );
        let _ = c.run(
            RawInput {
                focused: true,
                events: vec![done("文")],
                ..Default::default()
            },
            |c| {
                c.memory_mut(|m| m.request_focus(view.widget));
                let route = driver.route_model(c, Some((view, &mut model)), true, (at, at), false);
                assert!(route.promote);
                assert_eq!(route.commits.len(), 1);
                assert_eq!(route.commits[0].after, (at + 1, at + 1));
            },
        );
        // Coordinator is responsible for immediate copy-wide promotion.
        assert_eq!(model.doc.len_bytes(), original.len() + "文".len());
        assert_eq!(model.text, original);
        assert!(model.doc.undo());
        assert_eq!(model.doc.to_string(), original);
    }

    #[test]
    fn oversize_cancel_before_mutation_and_large_commit_promotes_only_after() {
        let c = egui::Context::default();
        let mut driver = SmallIme::default();
        let mut t = tab(6, "a");
        let oversized = frame(
            &c,
            &mut driver,
            &mut t,
            vec![
                ime(ImeEvent::Enabled),
                mark(&"x".repeat(MAX_PREEDIT_BYTES + 1)),
                done("bad"),
            ],
            Some((0, 1)),
        );
        assert!(oversized.route.notice.is_some());
        assert_eq!(t.model.text, "a");
        assert!(!t.model.doc.can_undo());
        let oversized = frame(
            &c,
            &mut driver,
            &mut t,
            vec![
                ime(ImeEvent::Enabled),
                done(&"x".repeat(MAX_COMMIT_BYTES + 1)),
            ],
            Some((0, 1)),
        );
        assert!(oversized.route.notice.is_some());
        assert!(!t.model.doc.is_dirty());
        let mut t = tab(9, &"a".repeat(VIRTUAL_THRESHOLD - 1));
        let initial = t.model.doc.to_string();
        let at = t.model.doc.len_chars();
        frame(
            &c,
            &mut driver,
            &mut t,
            vec![ime(ImeEvent::Enabled), mark("中文")],
            Some((at, at)),
        );
        assert!(t.viewport.is_none());
        assert_eq!(t.model.doc.to_string(), initial);
        let final_frame = frame(&c, &mut driver, &mut t, vec![done("中文")], None);
        assert_eq!(final_frame.route.commits.len(), 1);
        assert!(t.model.is_virtualized());
        assert!(t.model.text.is_empty());
        assert_eq!(
            t.viewport.as_ref().unwrap().endpoints(&t.model.doc),
            (at + 2, at + 2)
        );
        assert!(t.model.doc.undo());
        assert_eq!(t.model.doc.to_string(), initial);
    }
}
