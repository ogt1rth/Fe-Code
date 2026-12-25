//! Bounded editor for larger files. Only visible logical lines and a bounded
//! horizontal slice are laid out. Positions here are Unicode scalar columns.
#[path = "surface_caret.rs"]
pub(crate) mod surface_caret;
#[path = "font_zoom.rs"]
pub(crate) mod font_zoom;
use eframe::egui::{self, Align2, Color32, Event, FontId, Key, Pos2, Sense, Stroke, Vec2};
use fe_buffer::{normalize_insert_bounded, Document};
use fe_viewport::{Align as RowAlign, Viewport};
use std::ops::Range;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}
#[derive(Default)]
pub struct State {
    gutter_drag: Option<usize>,
    breakpoint_gesture: bool,
    pub head: Pos,
    pub anchor: Pos,
    // Preserve the desired logical scalar column over short logical lines
    // when moving vertically. Explicit horizontal moves/edits reset it.
    preferred_col: Option<usize>,
    viewport: Option<Viewport>,
    thumb_grab: Option<f32>,
    pending_scroll: Option<usize>,
    pending_top: Option<usize>,
    pending_within_row: Option<f32>,
    left: usize,
    tab_context: super::tab_geometry::PrefixCache,
    reveal: bool,
    last_caret: Option<(Pos, Pos, u64)>,
    blink_reset: f64,
    ime: Option<Composition>,
    ime_arm: Option<(egui::Id, u64)>,
    // A coordinator binds remapped selection to the exact shared Document.
    selection_stamp: Option<(u64, u64)>,
}
// Source intent: pinned Code-OSS textAreaEditContextInput.ts tracks one
// composition context (start/update/end; blur clears unfinished context).
// Native egui/winit delivers marked text separately from the final commit.
// Keep the marked text out of the document/undo/syntax model until commit.
const MAX_PREEDIT_BYTES: usize = 64 * 1024;
const MAX_VISIBLE_PREEDIT_CHARS: usize = 512;
// fe-buffer's normal Document undo budget is 16 MiB. Never allow an
// oversized input or selected replacement to turn an edit into a history reset.
const MAX_INPUT_UNDO_BYTES: usize = 16 * 1024 * 1024;
#[derive(Debug)]
struct Composition {
    widget: egui::Id,
    instance: u64,
    epoch: u64,
    anchor: Pos,
    head: Pos,
    bytes: Range<usize>,
    text: String,
    reveal: bool,
}
impl Composition {
    fn start(&self) -> Pos {
        self.anchor.min(self.head)
    }
    fn valid(&self, widget: egui::Id, state: &State, d: &Document) -> bool {
        self.widget == widget
            && self.instance == d.instance_id()
            && self.epoch == d.change_epoch()
            && self.anchor == state.anchor
            && self.head == state.head
            && self.bytes == state.range(d)
    }
}
#[derive(Clone, Copy)]
struct ImeOwner {
    widget: egui::Id,
    instance: u64,
    pass: u64,
}
fn ime_owner_key(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::new(("fe.virtual.editor.ime.owner", viewport))
}
fn selection_stamp(d: &Document) -> (u64, u64) {
    (d.instance_id(), d.change_epoch())
}
fn frame_input_key(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::new(("fe.virtual.editor.frame.input", viewport))
}
/// Defensive per-pass claim. The group coordinator must also choose a single
/// owner across *both* editor kinds and route command shortcuts before painting.
fn previous_input_owner(ui: &egui::Ui, widget: egui::Id) -> Option<egui::Id> {
    let key = frame_input_key(ui.ctx().viewport_id());
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|data| {
        if let Some((at, owner)) = data.get_temp::<(u64, egui::Id)>(key) {
            if at == pass {
                return Some(owner);
            }
        }
        data.insert_temp(key, (pass, widget));
        None
    })
}
fn editor_event(event: &Event) -> bool {
    matches!(
        event,
        Event::Ime(_)
            | Event::Text(_)
            | Event::Paste(_)
            | Event::Copy
            | Event::Cut
            | Event::Key { .. }
    )
}
/// Limit both the resulting document and the combined undo record. Do so
/// after counting normalized EOLs but before allocating an expanded paste.
fn bounded_input<'a>(
    d: &Document,
    removed: usize,
    input: &'a str,
) -> Option<std::borrow::Cow<'a, str>> {
    let remaining = d.len_bytes().checked_sub(removed)?;
    let max = super::model::MAX.checked_sub(remaining)?
        .min(MAX_INPUT_UNDO_BYTES.checked_sub(removed)?);
    normalize_insert_bounded(input, d.preferred_eol(), max)
}
fn clamp(d: &Document, p: Pos) -> Pos {
    let row = p.row.min(d.line_count() - 1);
    Pos {
        row,
        col: p.col.min(d.line_chars(row).unwrap_or(0)),
    }
}
fn scalar(d: &Document, p: Pos) -> usize {
    let p = clamp(d, p);
    d.line_start_char(p.row).unwrap_or_default() + p.col
}
fn pos(d: &Document, i: usize) -> Pos {
    pos_with_affinity(d, i, false)
}

/// A scalar endpoint can lie in the CRLF gap. A collapsed caret snaps
/// before it; a nonempty selection expands either edge to include the
/// whole physical separator. Never manufacture a partial CRLF edit.
fn pos_with_affinity(d: &Document, i: usize, trailing: bool) -> Pos {
    let i = i.min(d.len_chars());
    let row = d.line_of_char(i).unwrap_or(d.line_count() - 1);
    let col = i.saturating_sub(d.line_start_char(row).unwrap_or(0));
    let max = d.line_chars(row).unwrap_or(0);
    if trailing && col > max && row + 1 < d.line_count() {
        Pos { row: row + 1, col: 0 }
    } else {
        Pos { row, col: col.min(max) }
    }
}

fn selection_positions(d: &Document, a: usize, b: usize) -> (Pos, Pos) {
    let (a, b) = (a.min(d.len_chars()), b.min(d.len_chars()));
    (
        pos_with_affinity(d, a, a > b),
        pos_with_affinity(d, b, b > a),
    )
}
impl State {
    /// True while this virtual view owns an unfinished IME transaction.
    /// Main command routing must not interpret its companion keyboard events.
    pub fn ime_active(&self) -> bool {
        self.ime.is_some()
    }
    /// Cancel marked text without mutating Document, undo, or selection.
    pub fn cancel_ime(&mut self) {
        self.ime = None;
        self.ime_arm = None;
    }
    fn cancel_if_composing(&mut self) {
        // Native IME Enabled can precede marked text by many frames. Ordinary
        // typing/navigation while merely armed must remain usable; anchor the
        // actual composition when its first marked text arrives.
        if self.ime.is_some() {
            self.cancel_ime();
        }
    }
    fn begin_mark(&self, d: &Document, widget: egui::Id) -> Composition {
        Composition {
            widget,
            instance: d.instance_id(),
            epoch: d.change_epoch(),
            anchor: self.anchor,
            head: self.head,
            bytes: self.range(d),
            text: String::new(),
            reveal: true,
        }
    }
    /// An IME frame owns native composition and companion text/key events.
    /// Return true if they must not be processed as ordinary editor input.
    fn ime_frame(
        &mut self,
        d: &mut Document,
        widget: egui::Id,
        events: &[Event],
        focused: bool,
        continuous: bool,
        pointer_cancel: bool,
    ) -> bool {
        use egui::ImeEvent;
        let owns_frame =
            self.ime.is_some() || events.iter().any(|event| matches!(event, Event::Ime(_)));
        let stale = self
            .ime
            .as_ref()
            .is_some_and(|ime| !ime.valid(widget, self, d))
            || self
                .ime_arm
                .is_some_and(|arm| arm != (widget, d.instance_id()));
        if !focused || !continuous || stale || (pointer_cancel && owns_frame) {
            self.cancel_ime();
            return owns_frame;
        }
        if !owns_frame {
            return false;
        }
        if events.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                }
            )
        }) {
            self.cancel_ime();
            return true;
        }
        let mut enabled_here = false;
        for (index, event) in events.iter().enumerate() {
            let Event::Ime(event) = event else {
                continue;
            };
            match event {
                ImeEvent::Enabled => {
                    self.ime = None;
                    self.ime_arm = Some((widget, d.instance_id()));
                    enabled_here = true;
                }
                ImeEvent::Preedit(text) => {
                    if text.len() > MAX_PREEDIT_BYTES || text.contains('\0') {
                        self.cancel_ime();
                        enabled_here = false;
                    } else if self.ime_arm == Some((widget, d.instance_id())) {
                        // Enabled is an arm, not an edit. On macOS it can
                        // precede the first marked text; ordinary keys remain
                        // usable until there is actual composition.
                        if self.ime.is_none() && !text.is_empty() {
                            self.ime = Some(self.begin_mark(d, widget));
                        }
                        if let Some(ime) = &mut self.ime {
                            ime.text.clone_from(text);
                            ime.reveal = true;
                        }
                    }
                }
                ImeEvent::Commit(text) => {
                    let marked = self.ime.take().or_else(|| {
                        (enabled_here && self.ime_arm == Some((widget, d.instance_id())))
                            .then(|| self.begin_mark(d, widget))
                    });
                    // No commit can be reused by a companion or delayed
                    // native event; a fresh Enabled/marked anchor is needed.
                    self.ime_arm = None;
                    enabled_here = false;
                    let Some(ime) = marked else {
                        continue;
                    };
                    if !ime.valid(widget, self, d)
                        || text.is_empty()
                        || matches!(text.as_str(), "\r" | "\n")
                        || text.contains('\0')
                    {
                        continue;
                    }
                    let Some(text) = bounded_input(d, ime.bytes.len(), text) else {
                        continue;
                    };
                    let start = ime.bytes.start;
                    if d.replace_bytes(ime.bytes, &text).is_ok() {
                        let caret = d
                            .byte_to_char(start + text.len())
                            .expect("committed UTF-8 boundary");
                        self.select(d, caret, caret);
                    }
                }
                ImeEvent::Disabled => {
                    // Winit 0.30/macOS insertText queues Preedit("",None)
                    // immediately before Commit. egui-winit 0.29 translates
                    // that empty preedit to Disabled and also appends
                    // Disabled after Commit. Only this exact contiguous
                    // native bridge sequence retains a valid marked anchor.
                    let native_precommit =
                        matches!(events.get(index + 1), Some(Event::Ime(ImeEvent::Commit(_))))
                            && matches!(
                                events.get(index + 2),
                                Some(Event::Ime(ImeEvent::Disabled))
                            );
                    if !native_precommit {
                        self.cancel_ime();
                        enabled_here = false;
                    }
                }
            }
        }
        true
    }
    pub fn first_visible_row(&self) -> usize {
        self.viewport
            .as_ref()
            .map_or(0, |v| v.visible_rows(0).start)
    }
    /// The minimap/navigation UI requests a centered logical row without
    /// modifying either endpoint of the document selection.
    pub fn scroll_to_row(&mut self, row: usize) {
        self.pending_top = None;
        self.pending_within_row = None;
        self.pending_scroll = Some(row);
    }
    /// Explicit saved-view restoration. Does not recenter the caret, unlike
    /// minimap navigation. Existing viewport State retains its fractional offset
    /// if its first visible row has not changed.
    #[allow(dead_code)] // consumed by separately verified editor-group view state
    pub fn restore_first_row(&mut self, row: usize) {
        if self.pending_top != Some(row)
            && (self.viewport.is_none() || self.first_visible_row() != row)
        {
            self.pending_top = Some(row);
            self.pending_within_row = None;
            self.pending_scroll = None;
        }
    }

    /// Actual independent virtual viewport coordinates for explicit session
    /// persistence. Horizontal position is a scalar-column origin, not UI
    /// pixels. A pending session restoration is returned even before paint.
    pub fn session_scroll(&self) -> (usize, f32, usize) {
        if let Some(row) = self.pending_top {
            return (row, self.pending_within_row.unwrap_or_default(), self.left);
        }
        let (row, within) = self.viewport.as_ref().map_or((0, 0.), Viewport::top);
        (row, within as f32, self.left)
    }

    /// Restore exact saved logical top, fractional row displacement and
    /// horizontal origin only after the real viewport has been synchronized
    /// to the current pane geometry. No text or caret reveal is performed.
    pub fn restore_session_scroll(&mut self, row: usize, within: f32, left: usize) {
        self.pending_top = Some(row);
        self.pending_within_row = Some(if within.is_finite() {
            within.max(0.)
        } else {
            0.
        });
        self.pending_scroll = None;
        self.left = left;
        self.reveal = false;
    }

    fn apply_pending_scroll(&mut self) {
        if let (Some(row), Some(view)) = (self.pending_top.take(), &mut self.viewport) {
            if view.line_count() > 0 {
                let _ = view.scroll_to_line(row.min(view.line_count() - 1), RowAlign::Top);
                if let Some(within) = self.pending_within_row.take() {
                    let delta = f64::from(within).min((view.line_height() - 0.001).max(0.));
                    let _ = view.scroll_by(delta);
                }
            }
        }
        if let (Some(row), Some(view)) = (self.pending_scroll.take(), &mut self.viewport) {
            if view.line_count() > 0 {
                let _ = view.scroll_to_line(row.min(view.line_count() - 1), RowAlign::Center);
            }
        }
    }
    fn sync_viewport(&mut self, line_count: usize, height: f32, row_h: f32) {
        let height = height.clamp(0., 1e6) as f64;
        if let Some(view) = &mut self.viewport {
            view.set_line_count(line_count);
            // The actual row height is constant in the virtual editor.
            let _ = view.set_line_height(row_h as f64);
            let _ = view.set_height(height);
        } else {
            self.viewport = Viewport::new(line_count, row_h as f64, height).ok();
        }
    }
    fn reveal_row(&mut self) {
        if let Some(view) = &mut self.viewport {
            let _ = view.scroll_to_line(self.head.row, RowAlign::Nearest);
        }
    }
    pub fn select(&mut self, d: &Document, a: usize, b: usize) {
        self.cancel_if_composing();
        (self.anchor, self.head) = selection_positions(d, a, b);
        self.preferred_col = None;
        self.selection_stamp = Some(selection_stamp(d));
        self.reveal = true
    }
    /// Coordinator-provided selection after canonical cross-view edits.
    /// Preserve independent scroll and an unchanged valid IME transaction.
    pub fn remap_selection(&mut self, d: &Document, a: usize, b: usize) {
        let (a, b) = selection_positions(d, a, b);
        if self.selection_stamp != Some(selection_stamp(d)) || self.anchor != a || self.head != b {
            self.cancel_ime();
            self.preferred_col = None;
            self.anchor = a;
            self.head = b;
            self.selection_stamp = Some(selection_stamp(d));
            self.reveal = false;
        }
    }
    pub fn endpoints(&self, d: &Document) -> (usize, usize) {
        (scalar(d, self.anchor), scalar(d, self.head))
    }
    #[allow(
        dead_code,
        reason = "used by the separate headless engine contract and embedded editor tests"
    )]
    pub fn index(&self, d: &Document) -> usize {
        scalar(d, self.head)
    }
    fn range(&self, d: &Document) -> Range<usize> {
        let a = d.char_to_byte(scalar(d, self.anchor)).unwrap();
        let b = d.char_to_byte(scalar(d, self.head)).unwrap();
        a.min(b)..a.max(b)
    }
    pub fn selected(&self, d: &Document) -> String {
        // The rope indexes both endpoints; selecting near EOF must not walk
        // every preceding leaf merely to copy a short selection.
        d.text_in_bytes(self.range(d)).expect("clamped selection")
    }
    fn caret(&mut self, d: &Document, p: Pos, extend: bool) {
        self.cancel_if_composing();
        self.preferred_col = None;
        self.head = clamp(d, p);
        if !extend {
            self.anchor = self.head;
        }
        self.selection_stamp = Some(selection_stamp(d));
        self.reveal = true
    }
    fn vertical_caret(&mut self, d: &Document, row: usize, extend: bool) {
        let goal = self.preferred_col.unwrap_or_else(|| clamp(d, self.head).col);
        self.caret(d, Pos { row, col: goal }, extend);
        self.preferred_col = Some(goal);
    }

    pub fn edit(&mut self, d: &mut Document, s: &str) -> bool {
        self.cancel_if_composing();
        let r = self.range(d);
        let Some(s) = bounded_input(d, r.len(), s) else {
            return false;
        };
        let start = r.start;
        if d.replace_bytes(r, &s).is_err() {
            return false;
        }
        let i = d.byte_to_char(start + s.len()).unwrap();
        self.select(d, i, i);
        true
    }
    fn left(&self, d: &Document) -> Pos {
        let at = scalar(d, self.head);
        pos(d, d.previous_grapheme(at).expect("clamped caret"))
    }
    fn right(&self, d: &Document) -> Pos {
        let at = scalar(d, self.head);
        pos(d, d.next_grapheme(at).expect("clamped caret"))
    }
    fn key(&mut self, d: &mut Document, k: Key, m: egui::Modifiers, rows: usize) {
        let p = clamp(d, self.head);
        let extend = m.shift;
        if m.command && k == Key::A {
            self.select(d, 0, d.len_chars());
            return;
        }
        if m.command
            && !matches!(
                k,
                Key::ArrowUp
                    | Key::ArrowDown
                    | Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::Home
                    | Key::End
            )
        {
            return;
        }
        match k {
            Key::ArrowLeft => self.caret(
                d,
                if m.command {
                    Pos { row: p.row, col: 0 }
                } else if !extend && self.anchor != p {
                    self.anchor.min(p)
                } else {
                    self.left(d)
                },
                extend,
            ),
            Key::ArrowRight => self.caret(
                d,
                if m.command {
                    Pos {
                        row: p.row,
                        col: usize::MAX,
                    }
                } else if !extend && self.anchor != p {
                    self.anchor.max(p)
                } else {
                    self.right(d)
                },
                extend,
            ),
            Key::ArrowUp | Key::PageUp => {
                if m.command {
                    self.caret(d, Pos::default(), extend);
                } else {
                    let row = p.row.saturating_sub(if k == Key::PageUp { rows } else { 1 });
                    self.vertical_caret(d, row, extend);
                }
            }
            Key::ArrowDown | Key::PageDown => {
                if m.command {
                    self.caret(d, Pos { row: usize::MAX, col: usize::MAX }, extend);
                } else {
                    let row = p.row.saturating_add(if k == Key::PageDown { rows } else { 1 });
                    self.vertical_caret(d, row, extend);
                }
            }
            Key::Home => self.caret(
                d,
                Pos {
                    row: if m.command { 0 } else { p.row },
                    col: 0,
                },
                extend,
            ),
            Key::End => self.caret(
                d,
                Pos {
                    row: if m.command { usize::MAX } else { p.row },
                    col: usize::MAX,
                },
                extend,
            ),
            Key::Backspace | Key::Delete => {
                if self.anchor == self.head {
                    // Vertical movement, pointer placement, and external
                    // selection APIs can leave a caret inside a cluster. Both
                    // edges of a one-character deletion must be boundaries.
                    let at = scalar(d, p);
                    let (start, end) = if k == Key::Backspace && at != 0 {
                        let start = d.previous_grapheme(at).expect("clamped caret");
                        (start, d.next_grapheme(start).expect("valid boundary"))
                    } else if k == Key::Delete && at < d.len_chars() {
                        let end = d.next_grapheme(at).expect("clamped caret");
                        (d.previous_grapheme(end).expect("valid boundary"), end)
                    } else {
                        return;
                    };
                    self.anchor = pos(d, start);
                    self.head = pos(d, end);
                }
                self.edit(d, "");
            }
            Key::Enter => {
                let eol = d.preferred_eol();
                self.edit(d, eol);
            }
            Key::Tab => {
                self.edit(d, "\t");
            }
            _ => {}
        }
    }
}
// Geometry of the native draggable editor scrollbar. The pinned Code-OSS
// viewport uses 14px default scrollbar width and a 20px minimum slider height.
// See editorOptions.ts and scrollbarState.ts; upstream MIT reference notice
// is preserved alongside the fe-viewport geometry port.
const SCROLLBAR_WIDTH: f32 = 14.;
const MIN_THUMB: f32 = 20.;
#[derive(Clone, Copy, Debug)]
struct Thumb {
    top: f32,
    height: f32,
    travel: f32,
}
impl Thumb {
    fn from_view(view: &Viewport, track_height: f32) -> Option<Self> {
        let total = view.line_count() as f64 * view.line_height();
        if track_height <= 0. || total <= view.height() {
            return None;
        }
        let height = ((view.height() / total * track_height as f64) as f32)
            .max(MIN_THUMB)
            .min(track_height);
        let travel = (track_height - height).max(0.);
        Some(Self {
            top: (view.scrollbar_fraction() * travel as f64) as f32,
            height,
            travel,
        })
    }
    fn fraction(self, pointer_y: f32, grab: f32) -> Option<f64> {
        if self.travel <= 0. {
            return None;
        }
        let f = (pointer_y - grab) as f64 / self.travel as f64;
        f.is_finite().then_some(f.clamp(0., 1.))
    }
    fn grab(self, pointer_y: f32) -> f32 {
        if pointer_y >= self.top && pointer_y <= self.top + self.height {
            pointer_y - self.top
        } else {
            self.height / 2.
        }
    }
}
// Code-OSS viewCursor.ts paints a 2px line cursor at the logical text
// position. Use a solid pixel-aligned box instead of a stroked line (whose
// center shifts left by 1px and has antialiased endpoint caps).
fn caret_box(x: f32, y: f32, height: f32, pixels_per_point: f32) -> egui::Rect {
    let scale = pixels_per_point.max(0.01);
    let snap = |v: f32| (v * scale).round() / scale;
    egui::Rect::from_min_max(
        Pos2::new(snap(x), snap(y)),
        Pos2::new(snap(x + 2.), snap(y + height)),
    )
}

/// Metadata for just one visible line fragment after current input events.
pub struct RowText {
    pub start_byte: usize,
    pub epoch: u64,
    pub text: String,
    /// Original fragment-local UTF-8 tab byte offsets and exact cells,
    /// computed from the full logical line before any style/layout path.
    pub tab_width_overrides: Vec<(usize, u8)>,
}
pub type RowPainter<'a> =
    dyn FnMut(&egui::Ui, RowText, &FontId, Color32) -> std::sync::Arc<egui::Galley> + 'a;
#[allow(
    dead_code,
    reason = "windowless standalone measurement entrypoint using the actual virtual editor"
)]
pub fn show(
    ui: &mut egui::Ui,
    id: egui::Id,
    state: &mut State,
    d: &mut Document,
    focus: bool,
    prefs: &fe_settings::Settings,
) {
    show_styled(ui, id, state, d, focus, prefs, None);
}
#[allow(
    dead_code,
    reason = "used by the standalone headless renderer and single-view contract tests"
)]
pub fn show_styled(
    ui: &mut egui::Ui,
    id: egui::Id,
    state: &mut State,
    d: &mut Document,
    focus: bool,
    prefs: &fe_settings::Settings,
    style: Option<&mut RowPainter<'_>>,
) {
    // Legacy single-surface caller already owns the only view and its
    // selection. Preserve its existing external command routing.
    state.selection_stamp = Some(selection_stamp(d));
    let _ = show_styled_impl(ui, id, state, d, focus, prefs, style, None, None);
}

/// View-local interaction intent; the caller applies pointer selection only
/// after choosing the next input owner. A passive view never mutates its
/// selection or the shared Document in the activation frame.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OwnedResponse {
    pub activation_requested: bool,
    pub pointer_selection: Option<(usize, usize)>,
    /// Exact canonical instance and epoch at the pointer hit. Revalidate
    /// after all panes have painted, since an active pane may edit later.
    pub pointer_stamp: Option<(u64, u64)>,
    /// The coordinator has not remapped/explicitly bound this selection to
    /// the current document instance and epoch. No input or stale reveal ran.
    pub stale_selection: bool,
    /// A second purported virtual input owner in the same pass was refused.
    pub input_claim_denied: bool,
}

/// Render one independent view of a canonical Document. The caller must
/// call State::select or State::remap_selection with the exact remapped
/// scalar endpoints when binding a new view or following an external edit.
/// remap_selection preserves independent scroll and an unchanged valid IME. Undo/redo is the canonical
/// command handler's responsibility, never a per-view widget history.
/// Exactly one owner across small/large surfaces per pass; ownership must
/// remain fixed until all panes have been painted.
#[allow(clippy::too_many_arguments)]
pub fn show_styled_owned(
    ui: &mut egui::Ui,
    id: egui::Id,
    state: &mut State,
    d: &mut Document,
    focus: bool,
    prefs: &fe_settings::Settings,
    style: Option<&mut RowPainter<'_>>,
    allow_input: bool,
) -> OwnedResponse {
    show_styled_impl(ui, id, state, d, focus, prefs, style, Some(allow_input), None)
}

#[allow(clippy::too_many_arguments)]
pub fn show_styled_owned_font(
    ui: &mut egui::Ui, id: egui::Id, state: &mut State, d: &mut Document,
    focus: bool, prefs: &fe_settings::Settings, font: &FontId, style: Option<&mut RowPainter<'_>>,
    allow_input: bool,
) -> OwnedResponse {
    if font.family == egui::FontFamily::Monospace {
        return show_styled_owned(ui,id,state,d,focus,prefs,style,allow_input);
    }
    show_styled_impl(ui, id, state, d, focus, prefs, style, Some(allow_input), Some(font))
}

#[allow(clippy::too_many_arguments)]
fn show_styled_impl(
    ui: &mut egui::Ui,
    id: egui::Id,
    state: &mut State,
    d: &mut Document,
    focus: bool,
    prefs: &fe_settings::Settings,
    mut style: Option<&mut RowPainter<'_>>,
    owned_input: Option<bool>,
    selected_font: Option<&FontId>,
) -> OwnedResponse {
    let stale = owned_input.is_some() && state.selection_stamp != Some(selection_stamp(d));
    let requested_owner = owned_input.unwrap_or(true) && !stale && ui.is_enabled();
    let previous_owner = (owned_input.is_some() && requested_owner)
        .then(|| previous_input_owner(ui, id))
        .flatten();
    let denied = previous_owner.is_some();
    let allow_input = requested_owner && !denied;
    let mut intent = OwnedResponse {
        stale_selection: stale,
        input_claim_denied: denied,
        ..Default::default()
    };
    // A duplicated active widget ID would also overwrite Egui's real focus
    // sense. Refuse before painting it or touching its local interaction.
    if previous_owner == Some(id) {
        return intent;
    }
    // Do not rebase a parked selection by clamping old coordinates to a new
    // epoch: that could select a different range and replace the wrong text.
    // Paint with temporary safe positions, restore untouched parked state.
    let parked_selection = if stale {
        let ends = (state.anchor, state.head);
        state.anchor = Pos::default();
        state.head = Pos::default();
        Some(ends)
    } else {
        None
    };
    if !allow_input {
        state.cancel_ime();
        state.gutter_drag = None;
        state.breakpoint_gesture=false;
    }
    let visual = ui.visuals();
    let ime_bg = visual.extreme_bg_color;
    let (text_col, selection_col, gutter_col, caret_col, scroll_col, hover_col, active_col) = ui
        .ctx()
        .data(|d| d.get_temp::<[Color32; 7]>(egui::Id::new("fe.editor.paint")))
        .map(|a| (a[0], a[1], a[2], a[3], a[4], a[5], a[6]))
        .unwrap_or((
            visual.text_color(),
            visual.selection.bg_fill,
            visual.weak_text_color(),
            visual.text_color(),
            visual.widgets.inactive.bg_fill,
            visual.widgets.hovered.bg_fill,
            visual.widgets.active.bg_fill,
        ));

    let size = ui.available_size().max(Vec2::new(1., 1.));
    let (full_rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let bar_w = SCROLLBAR_WIDTH.min(full_rect.width() * 0.25);
    let rect = egui::Rect::from_min_max(
        full_rect.min,
        Pos2::new(full_rect.right() - bar_w, full_rect.bottom()),
    );
    let track = egui::Rect::from_min_max(Pos2::new(rect.right(), full_rect.top()), full_rect.max);
    // Non-focusable interactive senses permit actual pointer activation and
    // scrollbar drag in passive panes without Egui assigning keyboard focus.
    let mut content_sense = Sense::click_and_drag();
    content_sense.focusable = allow_input;
    let mut scrollbar_sense = Sense::click_and_drag();
    scrollbar_sense.focusable = false;
    let response = ui.interact(rect, id, content_sense);
    let scrollbar = ui.interact(track, id.with("scrollbar"), scrollbar_sense);
    if allow_input
        && (focus
            || response.clicked()
            || response.drag_started()
            || scrollbar.clicked()
            || scrollbar.drag_started())
    {
        response.request_focus();
    }
    if !allow_input && !denied {
        // Sense already surrenders its own focus. Clear a matching prior
        // owner only; never take focus from a different view.
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    let (font_size, row_h) = font_zoom::metrics(ui.ctx(), prefs);
    let font = selected_font.cloned().unwrap_or_else(|| FontId::monospace(font_size));
    state.sync_viewport(d.line_count(), rect.height(), row_h);
    let rows = (rect.height() / row_h).ceil().clamp(1., 400.) as usize;
    let cell = ui.fonts(|f| f.glyph_width(&font, 'm')).max(1.);
    let glyph_y = (row_h - ui.fonts(|f| f.row_height(&font))).max(0.) * 0.5;
    let digit_width = ui.fonts(|f| {
        ('0'..='9')
            .map(|ch| f.glyph_width(&font, ch))
            .fold(0., f32::max)
    });
    let gx = rect.min.x
        + super::prefs::content_left(d.line_count(), prefs.line_numbers, row_h, digit_width);
    let active_line = ui
        .ctx()
        .data(|d| d.get_temp::<[Color32; 4]>(egui::Id::new("fe.active.line.paint")));
    let cols = ((rect.max.x - gx) / cell).ceil().clamp(1., 800.) as usize;
    if response.hovered() || scrollbar.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta);
        if let Some(view) = &mut state.viewport {
            let _ = view.scroll_by(-scroll.y as f64);
        }
        let dh = (-scroll.x / cell).round() as isize;
        if dh != 0 {
            state.left = state.left.saturating_add_signed(dh).min(d.len_chars())
        }
    }
    let window_focused = ui.input(|i| i.focused && i.viewport().focused.unwrap_or(true));
    let focused = allow_input && response.has_focus() && window_focused;
    let pass = ui.ctx().cumulative_pass_nr();
    let owner_key = ime_owner_key(ui.ctx().viewport_id());
    let owner = ui.ctx().data(|data| data.get_temp::<ImeOwner>(owner_key));
    let continuous = focused
        && !response.gained_focus()
        && owner.is_some_and(|old| {
            old.widget == id
                && old.instance == d.instance_id()
                && pass.saturating_sub(old.pass) <= 1
        });
    if focused {
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                owner_key,
                ImeOwner {
                    widget: id,
                    instance: d.instance_id(),
                    pass,
                },
            )
        });
        if !continuous {
            // One native output pass with no IME area on a focus/model handoff
            // lets the backend finish the former composition. A stale commit
            // arriving before the new input surface is ready is ignored.
            ui.ctx().request_repaint();
        }
    } else if owner.is_some_and(|old| old.widget == id) {
        ui.ctx().data_mut(|data| data.remove::<ImeOwner>(owner_key));
    }
    state.head = clamp(d, state.head);
    state.anchor = clamp(d, state.anchor);
    if focused {
        let events = ui.input(|i| i.events.clone());
        let pointer_cancel = ui.input(|i| i.pointer.any_pressed())
            || response.dragged_by(egui::PointerButton::Primary)
            || scrollbar.dragged();
        let ime_owned = state.ime_frame(d, id, &events, true, continuous, pointer_cancel);
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: ime_owned || state.ime_active(),
                },
            )
        });
        if ime_owned {
            // Egui/winit may report a physical key or a normal Text event
            // alongside the marked-text commit. In this owned frame, only
            // IME events drive the document. Consume companions exactly once.
            ui.input_mut(|i| i.events.retain(|event| !editor_event(event)));
        } else {
            for e in events {
                match e {
                    Event::Text(x) | Event::Paste(x) => {
                        state.edit(d, &x);
                    }
                    Event::Cut => {
                        if state.anchor != state.head {
                            ui.ctx().copy_text(state.selected(d));
                            state.edit(d, "");
                        }
                    }
                    Event::Copy => {
                        if state.anchor != state.head {
                            ui.ctx().copy_text(state.selected(d));
                        }
                    }
                    Event::Key {
                        pressed: true,
                        key,
                        modifiers,
                        ..
                    } => state.key(d, key, modifiers, rows),
                    _ => {}
                }
            }
            if owned_input.is_some() {
                // Keyboard, clipboard and selection changes belong to the
                // single designated focused owner. App commands run before
                // this painter. No later surface may replay this batch.
                ui.input_mut(|i| i.events.retain(|event| !editor_event(event)));
            }
        }
    } else {
        // Passive panes and true focus loss clear only local native state;
        // do not inspect or consume the current owner's input events.
        state.cancel_ime();
    }
    state.head = clamp(d, state.head);
    state.anchor = clamp(d, state.anchor);
    // The document can gain or lose rows during this frame's key processing.
    state.sync_viewport(d.line_count(), rect.height(), row_h);
    if state.reveal && !stale {
        state.reveal_row();
        if state.head.col < state.left {
            state.left = state.head.col
        } else if state.head.col >= state.left + cols.saturating_sub(1) {
            state.left = (state.head.col + 2).saturating_sub(cols)
        }
        state.reveal = false;
    }
    if let Some(anchor) = state.ime.as_mut().and_then(|ime| {
        if std::mem::take(&mut ime.reveal) {
            Some(ime.start())
        } else {
            None
        }
    }) {
        if let Some(view) = &mut state.viewport {
            let _ = view.scroll_to_line(anchor.row, RowAlign::Nearest);
        }
        if anchor.col < state.left
            || anchor.col >= state.left.saturating_add(cols.saturating_sub(1))
        {
            state.left = anchor.col;
        }
    }
    state.apply_pending_scroll();
    // Keep the grab offset on a thumb drag; clicking the track moves the
    // thumb center to that location. Dragging beyond an edge clamps exactly.
    let primary_down = ui.input(|i| i.pointer.primary_down());
    let press = ui.input(|i| i.pointer.primary_pressed());
    if !primary_down {
        state.thumb_grab = None;
    }
    if let Some(view) = &mut state.viewport {
        if let Some(thumb) = Thumb::from_view(view, track.height()) {
            let pointer = scrollbar.interact_pointer_pos().or_else(|| {
                if state.thumb_grab.is_some() {
                    ui.input(|i| i.pointer.interact_pos())
                } else {
                    None
                }
            });
            if let Some(pt) = pointer {
                let y = pt.y - track.min.y;
                if press && track.contains(pt) {
                    state.thumb_grab = Some(thumb.grab(y));
                }
                if let Some(grab) = state.thumb_grab {
                    if let Some(f) = thumb.fraction(y, grab) {
                        let _ = view.set_scrollbar_fraction(f);
                    }
                }
                // Fast click/release in one frame still jumps to the point.
                if scrollbar.clicked()
                    && state.thumb_grab.is_none()
                    && !(thumb.top..=thumb.top + thumb.height).contains(&y)
                {
                    if let Some(f) = thumb.fraction(y, thumb.height / 2.) {
                        let _ = view.set_scrollbar_fraction(f);
                    }
                }
            }
        } else {
            state.thumb_grab = None;
        }
    }
    let paint = ui.painter().with_clip_rect(rect);
    let pointer = response.interact_pointer_pos();
    let dragging = response.dragged_by(egui::PointerButton::Primary);
    let shift = ui.input(|i| i.modifiers.shift);
    let now = ui.input(|i| i.time);
    let at = (state.head, state.anchor, d.change_epoch());
    let visible_caret = if focused && !state.ime_active() {
        if state.last_caret != Some(at) {
            state.last_caret = Some(at);
            state.blink_reset = now;
        }
        let phase = (now - state.blink_reset).max(0.).rem_euclid(1.);
        let delay = if phase < 0.5 { 0.5 - phase } else { 1. - phase };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(delay.clamp(0.004, 0.5)));
        phase < 0.5
    } else {
        state.last_caret = None;
        false
    };
    let Some(view) = state.viewport.as_ref() else {
        if let Some((anchor, head)) = parked_selection {
            state.anchor = anchor;
            state.head = head;
        }
        return intent;
    };
    let explicit_pointer = pointer.is_some_and(|pt| {
        (press && rect.contains(pt))
            || response.clicked_by(egui::PointerButton::Primary)
            || response.drag_started_by(egui::PointerButton::Primary)
    });
    intent.activation_requested =
        owned_input.is_some() && !allow_input && !denied && explicit_pointer && ui.is_enabled();
    let hit_row = pointer
        .filter(|pt| (press && rect.contains(*pt)) || dragging || intent.activation_requested)
        .and_then(|pt| view.hit_test((pt.y - rect.min.y) as f64));
    let breakpoint_markers=super::breakpoint_gutter::for_document(ui.ctx(),None,d.instance_id(),d.change_epoch());
    let breakpoint_hover=if allow_input {breakpoint_markers.as_ref().and_then(|markers|markers.hover(ui,rect,ui.clip_rect(),row_h))}else{None};
    if !primary_down {state.breakpoint_gesture=false;}
    if allow_input&&press {
        state.breakpoint_gesture=breakpoint_markers.as_ref().zip(pointer).zip(hit_row).is_some_and(|((markers,point),row)|{
            markers.click(ui,point,rect,ui.clip_rect(),row_h,row)
        });
        if state.breakpoint_gesture {response.request_focus();}
    }
    // A glyph gesture belongs only to the local breakpoint draft; suppress
    // caret/selection changes even if the pointer drags into the text lane.
    let hit_row=if state.breakpoint_gesture{None}else{hit_row};
    if allow_input && press {
        state.gutter_drag = pointer
            .filter(|p| {
                p.x >= rect.left() + row_h
                    && p.x < gx - super::prefs::DECORATIONS + 4.
                    && prefs.line_numbers != fe_settings::LineNumbers::Off
            })
            .and(hit_row);
    } else if !primary_down {
        state.gutter_drag = None;
    }
    let selection_a = scalar(d, state.anchor);
    let selection_b = scalar(d, state.head);
    let selected = selection_a.min(selection_b)..selection_a.max(selection_b);
    let mut ime_cursor_rect = None;
    let mut unresolved_ime_geometry = false;
    let visible = view.visible_rows(0);
    let mut tab_budget = state
        .tab_context
        .begin_frame(d, prefs.tab_size, visible.len().min(400));
    for row in visible.take(400) {
        tab_budget.begin_row();
        let y = rect.min.y + view.row_y(row).unwrap_or_default() as f32;
        if !stale && row == state.head.row {
            let (margin, content) = prefs.current_line_regions(focused, state.head == state.anchor);
            if let Some([active, inactive, border, _]) = active_line.filter(|_| margin || content) {
                let r = egui::Rect::from_min_max(
                    Pos2::new(if margin { rect.left() } else { gx }, y),
                    Pos2::new(if content { rect.right() } else { gx }, y + row_h),
                );
                if r.is_positive() {
                    paint.rect_filled(r, 0., if focused { active } else { inactive });
                    if border != Color32::TRANSPARENT {
                        paint.rect_stroke(r.shrink(1.), 0., Stroke::new(2., border));
                    }
                }
            }
        }
        if let Some(markers)=&breakpoint_markers {markers.paint(&paint,row,rect.left(),y+row_h*0.5,row_h,breakpoint_hover.is_some_and(|point|point.y>=y&&point.y<y+row_h));}
        if let Some(label) =
            super::prefs::line_label(prefs.line_numbers, row + 1, state.head.row + 1)
        {
            let (number_x, left_align) = super::prefs::line_number_anchor(
                prefs.line_numbers, row + 1, state.head.row + 1, rect.left(), gx, row_h,
            );
            paint.text(
                Pos2::new(number_x, y + row_h / 2. + super::prefs::line_number_y_offset(row_h)),
                if left_align { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER },
                label,
                font.clone(),
                if !stale && row == state.head.row {
                    active_line.map_or(gutter_col, |c| c[3])
                } else {
                    gutter_col
                },
            );
        }
        let line_len = d.line_chars(row).unwrap_or(0);
        let col = state.left.min(line_len);
        let line = d.line_segment(row, col, cols + 8).unwrap_or_default();
        let overrides =
            match state
                .tab_context
                .overrides(ui.ctx(), d, row, col, &line, &mut tab_budget)
            {
                super::tab_geometry::Alignment::Ready(widths) => widths,
                unresolved => {
                    // A distant, pathological prefix must never silently fall
                    // back to egui's constant tab advance. While indexing, show
                    // the explicit row-local state and no fake glyph hit/caret
                    // or selected range geometry. Ordinary/tabless rows paint.
                    let pending = unresolved == super::tab_geometry::Alignment::Pending;
                    if pending {
                        state.tab_context.repaint_pending(ui.ctx(), row);
                    }
                    let label = if pending {
                        "Calculating exact tab alignment…"
                    } else {
                        "Exact tab alignment unavailable"
                    };
                    paint.text(
                        Pos2::new(gx, y + glyph_y),
                        Align2::LEFT_TOP,
                        label,
                        font.clone(),
                        gutter_col,
                    );
                    let input_pos = state.ime.as_ref().map_or(state.head, Composition::start);
                    if input_pos.row == row && input_pos.col >= state.left {
                        unresolved_ime_geometry = true;
                    }
                    continue;
                }
            };
        let galley = if let Some(p) = &mut style {
            let start_byte = d
                .char_to_byte(d.line_start_char(row).unwrap_or(0) + col)
                .unwrap_or(d.len_bytes());
            p(
                ui,
                RowText {
                    start_byte,
                    epoch: d.change_epoch(),
                    text: line,
                    tab_width_overrides: overrides,
                },
                &font,
                text_col,
            )
        } else {
            super::tab_geometry::row_galley(ui, line, &font, text_col, overrides)
        };
        let origin = Pos2::new(gx, y + glyph_y);
        if let Some(pt) = pointer {
            if hit_row == Some(row) {
                let cp = galley.cursor_from_pos(pt - origin).ccursor.index;
                let p = clamp(
                    d,
                    Pos {
                        row,
                        col: state.left + cp,
                    },
                );
                if allow_input {
                    state.preferred_col = None;
                    if let Some(anchor) = state.gutter_drag {
                        let (a, h) = super::line_select::rows(d, anchor, row);
                        state.anchor = pos(d, a);
                        state.head = pos(d, h);
                    } else {
                        if press && !shift {
                            state.anchor = p;
                        }
                        state.head = p;
                    }
                    response.request_focus();
                } else if intent.activation_requested {
                    // Intent describes the current canonical text hit, never
                    // the stale parked selection. Applying it belongs to the
                    // coordinator after the old owner finished its frame.
                    let gutter = pt.x >= rect.left() + row_h
                        && pt.x < gx - super::prefs::DECORATIONS + 4.
                        && prefs.line_numbers != fe_settings::LineNumbers::Off;
                    intent.pointer_stamp = Some(selection_stamp(d));
                    intent.pointer_selection = Some(if gutter {
                        super::line_select::rows(d, row, row)
                    } else {
                        let h = scalar(d, p);
                        let a = if shift && !stale {
                            scalar(d, state.anchor)
                        } else {
                            h
                        };
                        (a, h)
                    });
                }
            }
        }
        let min = state.head.min(state.anchor);
        let max = state.head.max(state.anchor);
        let px = |col: usize| {
            let i = col
                .saturating_sub(state.left)
                .min(galley.job.text.chars().count());
            gx + galley.pos_from_ccursor(egui::text::CCursor::new(i)).left()
        };
        if min != max && row >= min.row && row <= max.row {
            let x1 = if min.row == row { px(min.col) } else { gx };
            let x2 = if max.row == row {
                px(max.col)
            } else {
                rect.max.x
            };
            paint.rect_filled(
                egui::Rect::from_min_max(Pos2::new(x1, y), Pos2::new(x2, y + row_h)),
                0.,
                selection_col,
            );
        }
        paint.galley(origin, galley.clone(), text_col);
        if let (Some(g), Some([color, guide])) = (
            galley.rows.first(),
            ui.ctx()
                .data(|m| m.get_temp::<[Color32; 2]>(egui::Id::new("fe.editor.decor"))),
        ) {
            let start = d.line_start_char(row).unwrap_or(0)
                + state.left.min(d.line_chars(row).unwrap_or(0));
            super::row_decor::paint(
                &paint,
                super::row_decor::Decoration {
                    mode: prefs.render_whitespace,
                    selection: selected.clone(),
                    base: start,
                    prefix: state.left == 0,
                    suffix: state.left + g.glyphs.len() >= d.line_chars(row).unwrap_or(0),
                    tab: prefs.tab_size as usize,
                    guides: prefs.guides_indentation,
                    color,
                    guide,
                    glyphs: &g.glyphs,
                    origin,
                    y: y..y + row_h,
                },
            );
        }

        let input_pos = state.ime.as_ref().map_or(state.head, Composition::start);
        if row == input_pos.row {
            let x = px(input_pos.col);
            let left = gx.min(rect.right());
            let mut caret_x = x.clamp(left, (rect.right() - 2.).max(left));
            if let Some(ime) = &state.ime {
                // Actual marked text, not injected buffer content or a fake
                // syntax row. Bound layout to the visible first segment;
                // full UTF-8 composition is retained for final commit.
                if input_pos.col >= state.left && x < rect.right() && x >= gx {
                    let segment = ime.text.split(['\r', '\n']).next().unwrap_or("");
                    let end = segment
                        .char_indices()
                        .nth(MAX_VISIBLE_PREEDIT_CHARS)
                        .map_or(segment.len(), |(byte, _)| byte);
                    if end > 0 {
                        let marked_text = &segment[..end];
                        let widths = match state.tab_context.overrides(
                            ui.ctx(),
                            d,
                            row,
                            input_pos.col,
                            marked_text,
                            &mut tab_budget,
                        ) {
                            super::tab_geometry::Alignment::Ready(widths) => widths,
                            unresolved => {
                                let pending = unresolved == super::tab_geometry::Alignment::Pending;
                                if pending {
                                    state.tab_context.repaint_pending(ui.ctx(), row);
                                }
                                paint.text(
                                    Pos2::new(x, y + glyph_y),
                                    Align2::LEFT_TOP,
                                    if pending {
                                        "Calculating marked tab alignment…"
                                    } else {
                                        "Exact marked tab alignment unavailable"
                                    },
                                    font.clone(),
                                    gutter_col,
                                );
                                unresolved_ime_geometry = true;
                                continue;
                            }
                        };
                        let marked = super::tab_geometry::row_galley(
                            ui,
                            marked_text.to_owned(),
                            &font,
                            text_col,
                            widths,
                        );
                        let right = (x + marked.size().x).min(rect.right());
                        if right > x {
                            let mark_rect = egui::Rect::from_min_max(
                                Pos2::new(x, y),
                                Pos2::new(right, y + row_h),
                            );
                            paint.rect_filled(mark_rect, 0., ime_bg);
                            paint.galley(Pos2::new(x, y + glyph_y), marked, text_col);
                            paint.line_segment(
                                [
                                    Pos2::new(x, y + row_h - 2.),
                                    Pos2::new(right, y + row_h - 2.),
                                ],
                                Stroke::new(1.5, caret_col),
                            );
                            caret_x = right.min((rect.right() - 2.).max(left));
                        }
                    }
                    paint.rect_filled(caret_box(caret_x, y, row_h, ui.ctx().pixels_per_point()), 0., caret_col);
                }
            } else if visible_caret && input_pos.col >= state.left {
                paint.rect_filled(caret_box(x, y, row_h, ui.ctx().pixels_per_point()), 0., caret_col);
            }
            if allow_input && state.ime.is_none() && input_pos.col >= state.left && x >= gx && x < rect.right() {
                let caret = caret_box(x, y, row_h, ui.ctx().pixels_per_point());
                surface_caret::publish(ui,id,d,scalar(d,state.head),caret,rect.intersect(ui.clip_rect()),row_h,font.size);
            }
            ime_cursor_rect = Some(caret_box(caret_x, y, row_h, ui.ctx().pixels_per_point()));
        }
    }
    // Publish native IME only from the currently focused, editable view.
    // egui-winit 0.29 positions the native candidate window from ime.rect;
    // for this canvas editor the actual caret is the small editing area.
    // An offscreen caret gets a clamped in-editor anchor, never stale coords.
    if focused && continuous && !unresolved_ime_geometry && rect.width() > 2. && rect.height() > 1.
    {
        let height = row_h.min(rect.height()).max(1.);
        let input_pos = state.ime.as_ref().map_or(state.head, Composition::start);
        let fallback_y = rect.top() + view.row_y(input_pos.row).unwrap_or_default() as f32;
        let fallback_x = gx.min(rect.right() - 2.);
        let cursor = ime_cursor_rect.unwrap_or_else(|| {
            egui::Rect::from_min_size(Pos2::new(fallback_x, fallback_y), Vec2::new(2., height))
        });
        let min = Pos2::new(
            cursor.left().clamp(rect.left(), rect.right() - 2.),
            cursor.top().clamp(rect.top(), rect.bottom() - height),
        );
        let cursor = egui::Rect::from_min_size(min, Vec2::new(2., height));
        let transform = ui
            .memory(|m| m.layer_transforms.get(&ui.layer_id()).copied())
            .unwrap_or_default();
        ui.ctx().output_mut(|output| {
            let cursor_rect = transform * cursor;
            output.ime = Some(egui::output::IMEOutput {
                rect: cursor_rect,
                cursor_rect,
            });
        });
    }
    if let Some(thumb) = Thumb::from_view(view, track.height()) {
        let painter = ui.painter().with_clip_rect(track);
        let r = egui::Rect::from_min_size(
            Pos2::new(track.min.x, track.min.y + thumb.top),
            Vec2::new(track.width(), thumb.height),
        );
        let pointer_over_thumb = scrollbar.hovered()
            && ui.input(|i| i.pointer.hover_pos().is_some_and(|pt| r.contains(pt)));
        let color = if state.thumb_grab.is_some() {
            active_col
        } else if pointer_over_thumb {
            hover_col
        } else {
            scroll_col
        };
        // Modern UI roundedCorners.css: a 4px slider corner, full source
        // 14px vertical width; scrollbarSlider pixels already composited.
        painter.rect_filled(r, 4., color);
    }
    if let Some((anchor, head)) = parked_selection {
        state.anchor = anchor;
        state.head = head;
    } else if allow_input {
        state.selection_stamp = Some(selection_stamp(d));
    }
    intent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_virtual_scroll_applies_to_actual_viewport_without_revealing_caret() {
        let doc = Document::from("alpha 🦀\n".repeat(1000));
        let before = (doc.instance_id(), doc.revision(), doc.change_epoch());
        let mut state = State::default();
        state.remap_selection(&doc, 8, 2);
        let selection = state.endpoints(&doc);
        state.restore_session_scroll(42, 7.25, 13);
        // Coordinator rebinding to the same logical row must not discard the
        // not-yet-applied fractional restore from the actual saved session.
        state.restore_first_row(42);
        assert_eq!(state.session_scroll(), (42, 7.25, 13));
        state.sync_viewport(doc.line_count(), 180., 18.);
        state.apply_pending_scroll();
        let (row, within) = state.viewport.as_ref().unwrap().top();
        assert_eq!(row, 42);
        assert!((within - 7.25).abs() < 1e-6);
        assert_eq!(state.first_visible_row(), 42);
        assert_eq!(state.session_scroll(), (42, 7.25, 13));
        assert!(!state.reveal);
        assert_eq!(state.endpoints(&doc), selection);
        // A later real logical-row restoration intentionally resets the
        // fractional component, not the independent horizontal origin.
        state.restore_first_row(43);
        state.apply_pending_scroll();
        assert_eq!(state.session_scroll(), (43, 0., 13));
        assert_eq!(state.endpoints(&doc), selection);
        assert_eq!(
            (doc.instance_id(), doc.revision(), doc.change_epoch()),
            before
        );
        assert!(!doc.is_dirty());
    }
    #[test]
    fn fractional_scroll_and_reveal_survive_document_reflow() {
        let mut state = State::default();
        state.sync_viewport(10000, 54., 18.);
        let view = state.viewport.as_mut().unwrap();
        view.scroll_by(4.).unwrap();
        view.scroll_by(5.).unwrap();
        assert!((view.top().1 - 9.).abs() < 1e-10);
        assert_eq!(view.visible_rows(0), 0..4);
        assert_eq!(view.hit_test(9.), Some(1));
        state.sync_viewport(10001, 54., 18.);
        assert!((state.viewport.as_ref().unwrap().top().1 - 9.).abs() < 1e-10);
        state.head = Pos { row: 9999, col: 0 };
        state.reveal_row();
        assert!(state
            .viewport
            .as_ref()
            .unwrap()
            .fully_visible_rows()
            .contains(&9999));
        state.sync_viewport(1, 54., 18.);
        assert_eq!(state.viewport.as_ref().unwrap().top(), (0, 0.));
    }
    #[test]
    fn minimap_scroll_centers_without_moving_selection() {
        let d = Document::from("a\n".repeat(1000));
        let mut state = State::default();
        state.select(&d, 4, 10);
        let (anchor, head) = (state.anchor, state.head);
        state.scroll_to_row(50);
        state.sync_viewport(d.line_count(), 90., 18.);
        state.apply_pending_scroll();
        assert_eq!(state.first_visible_row(), 48);
        assert_eq!((state.anchor, state.head), (anchor, head));
        state.scroll_to_row(usize::MAX);
        state.apply_pending_scroll();
        assert_eq!(state.first_visible_row(), d.line_count() - 5);
    }
    #[test]
    fn thumb_drag_preserves_grab_offset_and_clamps_to_ends() {
        let mut view = Viewport::new(10000, 18., 360.).unwrap();
        let thumb = Thumb::from_view(&view, 360.).unwrap();
        assert_eq!(thumb.height, 20.);
        let grab = thumb.grab(5.);
        assert_eq!(grab, 5.);
        assert_eq!(thumb.fraction(5., grab), Some(0.));
        view.set_scrollbar_fraction(thumb.fraction(345., grab).unwrap())
            .unwrap();
        assert_eq!(view.visible_rows(0).end, 10000);
        let end = Thumb::from_view(&view, 360.).unwrap();
        assert!((end.top + end.height - 360.).abs() < 1e-6);
        assert_eq!(end.fraction(-1., grab), Some(0.));
        assert_eq!(end.fraction(99999., grab), Some(1.));
        assert!(Thumb::from_view(&Viewport::new(1, 18., 360.).unwrap(), 360.).is_none());
    }
    #[test]
    fn reverse_selection_copy_edit_and_undo_across_lines() {
        let mut d = Document::from("A𐌁\r\nβγ\r\n尾");
        let mut s = State::default();
        s.select(&d, 6, 1);
        assert_eq!(s.selected(&d), "𐌁\r\nβγ");
        assert!(s.edit(&mut d, "✓"));
        assert_eq!(d.to_string(), "A✓\r\n尾");
        assert!(d.undo());
        assert_eq!(d.to_string(), "A𐌁\r\nβγ\r\n尾");
    }
    #[test]
    fn delete_crlf_as_single_gap() {
        let mut d = Document::from("a\r\nb");
        let mut s = State::default();
        s.select(&d, 3, 3);
        s.key(&mut d, Key::Backspace, egui::Modifiers::NONE, 40);
        assert_eq!(d.to_string(), "ab");
        assert_eq!(s.head, Pos { row: 0, col: 1 });
    }
    #[test]
    fn directed_external_selection_never_discards_partial_crlf() {
        let mut d = Document::from("a\r\nb\rc\r\nd");
        let mut s = State::default();
        for (raw, expected) in [
            ((2, 2), (1, 1)),
            ((2, 3), (1, 3)),
            ((1, 2), (1, 3)),
            ((0, 2), (0, 3)),
            ((2, 0), (3, 0)),
            ((8, 2), (8, 1)),
            ((2, 8), (1, 8)),
        ] {
            s.select(&d, raw.0, raw.1);
            assert_eq!(s.endpoints(&d), expected);
            let mut passive = State::default();
            passive.remap_selection(&d, raw.0, raw.1);
            assert_eq!(passive.endpoints(&d), expected);
        }
        s.select(&d, 1, 2);
        assert_eq!(s.selected(&d), "\r\n");
        assert!(s.edit(&mut d, ""));
        assert_eq!(d.to_string(), "ab\rc\r\nd");
        assert!(d.undo());
        assert_eq!(d.to_string(), "a\r\nb\rc\r\nd");
    }

    #[test]
    fn native_vertical_keys_preserve_individual_goal_through_short_rows_and_remap() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("vertical-column");
        let mut d = Document::from("abcdefghij\r\nx\r\nABCDEFGHIJ\r\n\r\n0123456789");
        let mut s = State::default();
        s.select(&d, 7, 7);
        headless_frame(&ctx, &mut s, &mut d, id, true, true, vec![]);
        headless_frame(&ctx, &mut s, &mut d, id, false, true, vec![key_event(Key::ArrowDown)]);
        assert_eq!(s.head, Pos { row: 1, col: 1 });
        let ends = s.endpoints(&d);
        // Rebinding an unchanged selection on a repaint must not erase the
        // intended column. The coordinator does this in split editors.
        s.remap_selection(&d, ends.0, ends.1);
        headless_frame(&ctx, &mut s, &mut d, id, false, true, vec![key_event(Key::ArrowDown)]);
        assert_eq!(s.head, Pos { row: 2, col: 7 });
        s.key(&mut d, Key::PageDown, egui::Modifiers::SHIFT, 1);
        assert_eq!(s.head, Pos { row: 3, col: 0 });
        assert_eq!(s.anchor, Pos { row: 2, col: 7 });
        s.key(&mut d, Key::ArrowDown, egui::Modifiers::SHIFT, 1);
        assert_eq!(s.head, Pos { row: 4, col: 7 });
        s.key(&mut d, Key::ArrowUp, egui::Modifiers::NONE, 1);
        assert_eq!(s.head, Pos { row: 3, col: 0 });
        assert_eq!(s.anchor, s.head);
        // An explicit click-equivalent selection at the empty line resets
        // the goal even though the endpoints happen to be unchanged.
        let ends = s.endpoints(&d);
        s.select(&d, ends.0, ends.1);
        s.key(&mut d, Key::ArrowUp, egui::Modifiers::NONE, 1);
        assert_eq!(s.head, Pos { row: 2, col: 0 });
        s.key(&mut d, Key::End, egui::Modifiers::NONE, 1);
        s.key(&mut d, Key::ArrowUp, egui::Modifiers::NONE, 1);
        assert_eq!(s.head, Pos { row: 1, col: 1 });
        s.key(&mut d, Key::ArrowLeft, egui::Modifiers::NONE, 1);
        s.key(&mut d, Key::ArrowUp, egui::Modifiers::NONE, 1);
        assert_eq!(s.head, Pos { row: 0, col: 0 });
        assert!(!d.can_undo());
    }

    #[test]
    fn page_then_shift_end_selection() {
        let mut d = Document::from("a\n".repeat(10000));
        let mut s = State::default();
        s.key(&mut d, Key::PageDown, egui::Modifiers::NONE, 50);
        assert_eq!(s.head.row, 50);
        s.key(&mut d, Key::End, egui::Modifiers::SHIFT, 50);
        assert_eq!(s.selected(&d), "a");
    }
    #[test]
    fn actual_virtual_thumb_uses_full_source_width_and_modern_corner() {
        let mut d = Document::from("line\n".repeat(10_000));
        let ctx = egui::Context::default();
        let mut s = State::default();
        let id = egui::Id::new("full-source-slider");
        let idle = Color32::from_rgb(96, 97, 98);
        ctx.data_mut(|data| data.insert_temp(
            egui::Id::new("fe.editor.paint"),
            [Color32::WHITE, Color32::BLUE, Color32::GRAY, Color32::WHITE,
             idle, Color32::from_rgb(103, 104, 105), Color32::from_rgb(110,111,112)],
        ));
        let out = headless_frame(&ctx, &mut s, &mut d, id, false, true, vec![]);
        fn thumb(shape: &egui::Shape, idle: Color32) -> bool {
            match shape {
                egui::Shape::Rect(r) => r.fill == idle && (r.rect.width() - 14.).abs() < 1.
                    && (r.rect.height() - 20.).abs() < 1. && r.rounding.nw == 4.,
                egui::Shape::Vec(v) => v.iter().any(|s| thumb(s, idle)),
                _ => false,
            }
        }
        assert!(out.shapes.iter().any(|s| thumb(&s.shape, idle)), "missing full-width virtual slider");
    }

    #[test]
    fn virtual_caret_paints_a_solid_pixel_aligned_source_box() {
        let mut d = Document::from("hello");
        let ctx = egui::Context::default();
        let id = egui::Id::new("source-line-caret");
        let mut state = State::default();
        state.select(&d, 2, 2);
        let tint = Color32::from_rgb(231, 27, 96);
        ctx.data_mut(|data| data.insert_temp(
            egui::Id::new("fe.editor.paint"),
            [Color32::WHITE, Color32::BLUE, Color32::GRAY, tint, Color32::GRAY, Color32::GRAY, Color32::GRAY],
        ));
        let output = headless_frame(&ctx, &mut state, &mut d, id, true, true, vec![]);
        fn caret(shape: &egui::Shape, tint: Color32) -> bool {
            match shape {
                egui::Shape::Rect(r) => r.fill == tint && r.rect.width() == 2. && r.rect.height() >= 10.,
                egui::Shape::Vec(v) => v.iter().any(|s| caret(s, tint)),
                _ => false,
            }
        }
        assert!(output.shapes.iter().any(|s| caret(&s.shape, tint)));
        let rect = caret_box(17.24, 8.31, 18., 2.);
        assert_eq!(rect.left(), 17.);
        assert_eq!(rect.top(), 8.5);
        assert_eq!(rect.size(), Vec2::new(2., 18.));
    }

    #[test]
    fn virtual_relative_current_number_aligns_left_with_real_glyph_geometry() {
        let mut d = Document::from("alpha\nbeta\ngamma");
        let ctx = egui::Context::default();
        let mut state = State::default();
        state.select(&d, 6, 6);
        let prefs = fe_settings::Settings {
            line_numbers: fe_settings::LineNumbers::Relative,
            ..Default::default()
        };
        let output = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640., 300.))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, egui::Id::new("relative-number"), &mut state, &mut d, false, &prefs);
            });
        });
        fn positions(shape: &egui::Shape, current: &mut Option<f32>, neighbor: &mut Option<f32>) {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == "2" => *current = Some(t.pos.x),
                egui::Shape::Text(t) if t.galley.job.text == "1" => *neighbor = Some(t.pos.x),
                egui::Shape::Vec(v) => for s in v { positions(s, current, neighbor); },
                _ => {}
            }
        }
        let (mut current, mut neighbor) = (None, None);
        for clip in &output.shapes {
            positions(&clip.shape, &mut current, &mut neighbor);
        }
        assert!(neighbor.unwrap() - current.unwrap() >= 20., "relative current line must align in the left of its number lane");
    }

    fn ime(event: egui::ImeEvent) -> Event {
        Event::Ime(event)
    }
    fn key_event(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }
    #[test]
    fn ime_japanese_and_indic_selected_replacement_commits_once_with_undo() {
        use egui::ImeEvent::*;
        let mut d = Document::from("A𐌁\r\nβγ\r\n尾");
        let mut s = State::default();
        let id = egui::Id::new("ime-selection");
        s.select(&d, 6, 1);
        let original = d.to_string();
        let epoch = d.change_epoch();
        let endpoints = s.endpoints(&d);
        assert!(s.ime_frame(
            &mut d,
            id,
            &[ime(Enabled), ime(Preedit("に".into()))],
            true,
            true,
            false
        ));
        assert!(s.ime_active());
        assert_eq!(s.ime.as_ref().unwrap().text, "に");
        assert_eq!(d.to_string(), original);
        assert_eq!(d.change_epoch(), epoch);
        assert_eq!(s.endpoints(&d), endpoints);
        assert!(s.ime_frame(
            &mut d,
            id,
            &[
                ime(Preedit("日本".into())),
                Event::Text("日本".into()),
                key_event(Key::Enter)
            ],
            true,
            true,
            false
        ));
        assert_eq!(s.ime.as_ref().unwrap().text, "日本");
        assert_eq!(d.to_string(), original);
        // Typical egui-winit/macOS Preedit(None) => Disabled, Commit,
        // Disabled. Companion Text and Enter must not duplicate the commit.
        assert!(s.ime_frame(
            &mut d,
            id,
            &[
                ime(Disabled),
                ime(Commit("日本".into())),
                ime(Disabled),
                ime(Commit("日本".into())),
                Event::Text("日本".into()),
                key_event(Key::Enter)
            ],
            true,
            true,
            false
        ));
        assert!(!s.ime_active());
        assert_eq!(d.to_string(), "A日本\r\n尾");
        assert_eq!(s.endpoints(&d), (3, 3));
        assert_eq!(d.change_epoch(), epoch + 1);
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
        assert!(
            !d.undo(),
            "one successful commit has exactly one undo record"
        );
        s.select(&d, 6, 1);
        assert!(s.ime_frame(
            &mut d,
            id,
            &[
                ime(Enabled),
                ime(Preedit("क्".into())),
                ime(Preedit("क्षि".into())),
                ime(Commit("क्षि".into())),
                ime(Disabled)
            ],
            true,
            true,
            false
        ));
        assert_eq!(d.to_string(), "Aक्षि\r\n尾");
        assert_eq!(
            s.endpoints(&d),
            (1 + "क्षि".chars().count(), 1 + "क्षि".chars().count())
        );
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
        assert!(!d.undo());
    }

    #[test]
    fn ime_cancel_disabled_escape_empty_commit_and_orphans_preserve_selection() {
        use egui::ImeEvent::*;
        let mut d = Document::from("hello");
        let mut s = State::default();
        let id = egui::Id::new("ime-cancel");
        s.select(&d, 4, 1);
        let ends = s.endpoints(&d);
        for cancel in [
            vec![ime(Disabled)],
            vec![ime(Commit(String::new()))],
            vec![
                key_event(Key::Escape),
                ime(Commit("wrong".into())),
                ime(Disabled),
            ],
        ] {
            s.ime_frame(
                &mut d,
                id,
                &[
                    ime(Enabled),
                    ime(Preedit("取消".into())),
                    ime(Preedit(String::new())),
                ],
                true,
                true,
                false,
            );
            assert!(s.ime_active());
            assert_eq!(d.to_string(), "hello");
            s.ime_frame(&mut d, id, &cancel, true, true, false);
            assert!(!s.ime_active());
            s.ime_frame(
                &mut d,
                id,
                &[ime(Preedit("stale".into())), ime(Commit("stale".into()))],
                true,
                true,
                false,
            );
            assert_eq!(d.to_string(), "hello");
            assert_eq!(s.endpoints(&d), ends);
            assert!(!d.is_dirty());
            assert!(!d.undo());
        }
        // Disabled followed by a non-native delayed or noncontiguous commit
        // must not be treated as a completed native marked-text sequence.
        s.ime_frame(
            &mut d,
            id,
            &[ime(Enabled), ime(Preedit("x".into()))],
            true,
            true,
            false,
        );
        s.ime_frame(
            &mut d,
            id,
            &[
                ime(Disabled),
                Event::Copy,
                ime(Commit("wrong".into())),
                ime(Disabled),
            ],
            true,
            true,
            false,
        );
        assert_eq!(d.to_string(), "hello");
        assert!(!d.undo());
    }

    #[test]
    fn ime_refuses_stale_document_instance_epoch_focus_and_selection() {
        use egui::ImeEvent::*;
        let id = egui::Id::new("ime-stale");
        let mut s = State::default();
        let mut d = Document::from("original");
        s.ime_frame(
            &mut d,
            id,
            &[ime(Enabled), ime(Preedit("仮".into()))],
            true,
            true,
            false,
        );
        d = Document::from("original");
        s.ime_frame(
            &mut d,
            id,
            &[ime(Commit("wrong".into()))],
            true,
            true,
            false,
        );
        assert_eq!(d.to_string(), "original");
        assert!(!s.ime_active());
        s.ime_frame(
            &mut d,
            id,
            &[ime(Enabled), ime(Preedit("仮".into()))],
            true,
            true,
            false,
        );
        d.replace_bytes(0..1, "O").unwrap();
        let epoch = d.change_epoch();
        s.ime_frame(
            &mut d,
            id,
            &[ime(Commit("wrong".into()))],
            true,
            true,
            false,
        );
        assert_eq!(d.to_string(), "Original");
        assert_eq!(d.change_epoch(), epoch);
        s.ime_frame(
            &mut d,
            id,
            &[ime(Enabled), ime(Preedit("仮".into()))],
            true,
            true,
            false,
        );
        s.select(&d, 1, 2);
        s.ime_frame(
            &mut d,
            id,
            &[ime(Commit("wrong".into()))],
            true,
            true,
            false,
        );
        assert_eq!(d.to_string(), "Original");
        for (focused, continuous, pointer) in [
            (false, true, false),
            (true, false, false),
            (true, true, true),
        ] {
            s.ime_frame(
                &mut d,
                id,
                &[ime(Enabled), ime(Preedit("仮".into()))],
                true,
                true,
                false,
            );
            assert!(s.ime_active());
            s.ime_frame(
                &mut d,
                id,
                &[ime(Commit("wrong".into()))],
                focused,
                continuous,
                pointer,
            );
            assert!(!s.ime_active());
            assert_eq!(d.to_string(), "Original");
        }
        assert!(d.undo());
        assert_eq!(d.to_string(), "original");
        assert!(!d.undo());
    }

    #[test]
    fn oversized_preedit_is_rejected_without_partial_candidate_or_undo() {
        use egui::ImeEvent::*;
        let mut d = Document::from("safe");
        let mut s = State::default();
        let id = egui::Id::new("ime-bound");
        s.ime_frame(
            &mut d,
            id,
            &[
                ime(Enabled),
                ime(Preedit("字".repeat(MAX_PREEDIT_BYTES / 2))),
            ],
            true,
            true,
            false,
        );
        assert!(!s.ime_active());
        s.ime_frame(
            &mut d,
            id,
            &[ime(Commit("wrong".into()))],
            true,
            true,
            false,
        );
        assert_eq!(d.to_string(), "safe");
        assert!(!d.undo());
    }
    fn headless_frame(
        ctx: &egui::Context,
        state: &mut State,
        doc: &mut Document,
        id: egui::Id,
        request_focus: bool,
        window_focus: bool,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640., 300.))),
            events,
            focused: window_focus,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(
                    ui,
                    id,
                    state,
                    doc,
                    request_focus,
                    &fe_settings::Settings::default(),
                )
            });
        })
    }
    #[test]
    fn headless_actual_focused_widget_publishes_ime_area_and_commits_native_sequence() {
        use egui::ImeEvent::*;
        let ctx = egui::Context::default();
        let id = egui::Id::new("native-ime-render");
        let mut d = Document::from("prefix tail");
        let mut s = State::default();
        s.select(&d, 7, 11);
        let first = headless_frame(&ctx, &mut s, &mut d, id, true, true, vec![]);
        assert!(
            first.platform_output.ime.is_none(),
            "first-focus handoff flushes former native area"
        );
        let second = headless_frame(&ctx, &mut s, &mut d, id, false, true, vec![]);
        assert!(
            second.platform_output.ime.is_some(),
            "focused virtual editor must enable native IME"
        );
        let mark = headless_frame(
            &ctx,
            &mut s,
            &mut d,
            id,
            false,
            true,
            vec![ime(Enabled), ime(Preedit("テス".into()))],
        );
        assert!(s.ime_active());
        assert_eq!(s.ime.as_ref().unwrap().text, "テス");
        assert_eq!(d.to_string(), "prefix tail");
        assert!(mark.platform_output.ime.is_some());
        let commit = headless_frame(
            &ctx,
            &mut s,
            &mut d,
            id,
            false,
            true,
            vec![
                ime(Disabled),
                ime(Commit("テスト".into())),
                ime(Disabled),
                Event::Text("テスト".into()),
                key_event(Key::Enter),
            ],
        );
        assert_eq!(d.to_string(), "prefix テスト");
        assert!(!s.ime_active());
        assert!(commit.platform_output.ime.is_some());
        assert!(d.undo());
        assert_eq!(d.to_string(), "prefix tail");
        assert!(!d.undo());
    }
    #[test]
    fn headless_focus_loss_and_other_widget_cannot_consume_stale_commit() {
        use egui::ImeEvent::*;
        let ctx = egui::Context::default();
        let aid = egui::Id::new("ime-a");
        let bid = egui::Id::new("ime-b");
        let mut a = Document::from("a");
        let mut av = State::default();
        let mut b = Document::from("b");
        let mut bv = State::default();
        headless_frame(&ctx, &mut av, &mut a, aid, true, true, vec![]);
        headless_frame(&ctx, &mut av, &mut a, aid, false, true, vec![]);
        headless_frame(
            &ctx,
            &mut av,
            &mut a,
            aid,
            false,
            true,
            vec![ime(Enabled), ime(Preedit("あ".into()))],
        );
        assert!(av.ime_active());
        let handoff = headless_frame(
            &ctx,
            &mut bv,
            &mut b,
            bid,
            true,
            true,
            vec![ime(Commit("stale".into())), Event::Text("stale".into())],
        );
        assert!(handoff.platform_output.ime.is_none());
        assert_eq!(b.to_string(), "b");
        assert_eq!(a.to_string(), "a");
        let return_a = headless_frame(
            &ctx,
            &mut av,
            &mut a,
            aid,
            true,
            true,
            vec![ime(Commit("wrong".into()))],
        );
        assert!(return_a.platform_output.ime.is_none());
        assert!(!av.ime_active());
        assert_eq!(a.to_string(), "a");
        headless_frame(&ctx, &mut av, &mut a, aid, false, true, vec![]);
        headless_frame(
            &ctx,
            &mut av,
            &mut a,
            aid,
            false,
            true,
            vec![ime(Enabled), ime(Preedit("再".into()))],
        );
        assert!(av.ime_active());
        let blur = headless_frame(
            &ctx,
            &mut av,
            &mut a,
            aid,
            false,
            false,
            vec![ime(Commit("wrong".into()))],
        );
        assert!(!av.ime_active());
        assert!(blur.platform_output.ime.is_none());
        assert_eq!(a.to_string(), "a");
        assert!(!a.undo());
    }

    #[test]
    fn native_virtual_arrows_and_delete_keep_user_perceived_characters_whole() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("grapheme-native-input");
        let prefix = "x".repeat(80 * 1024);
        let original = format!("{prefix}\r\ne\u{301}👩🏽‍💻🇮🇳q");
        let mut d = Document::from(original.as_str());
        let mut state = State::default();
        state.select(&d, prefix.len() + 2, prefix.len() + 2);
        headless_frame(&ctx, &mut state, &mut d, id, true, true, vec![]);
        headless_frame(
            &ctx, &mut state, &mut d, id, false, true,
            vec![key_event(Key::ArrowRight), key_event(Key::ArrowRight)],
        );
        assert_eq!(state.head, Pos { row: 1, col: 6 });
        headless_frame(
            &ctx, &mut state, &mut d, id, false, true,
            vec![key_event(Key::ArrowLeft), key_event(Key::Delete)],
        );
        assert_eq!(d.to_string(), format!("{prefix}\r\ne\u{301}🇮🇳q"));
        assert_eq!(state.head, Pos { row: 1, col: 2 });
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
        assert!(!d.undo());
        // A pointer or a programmatic scalar position can land inside a
        // cluster; Backspace there removes the whole visible character.
        state.select(&d, prefix.len() + 3, prefix.len() + 3);
        headless_frame(
            &ctx, &mut state, &mut d, id, false, true,
            vec![key_event(Key::Backspace)],
        );
        assert_eq!(d.to_string(), format!("{prefix}\r\n👩🏽‍💻🇮🇳q"));
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
    }

    #[test]
    fn native_virtual_paste_and_ime_share_eol_without_rewriting_original_separators() {
        use egui::ImeEvent::*;
        let ctx = egui::Context::default();
        let id = egui::Id::new("virtual-normalized-eol");
        let prefix = "x".repeat(70 * 1024);
        let original = format!("{prefix}\na\r\nb\r\nc");
        let mut d = Document::from(original.as_str());
        let mut s = State::default();
        s.select(&d, 0, 0);
        headless_frame(&ctx, &mut s, &mut d, id, true, true, vec![]);
        headless_frame(
            &ctx, &mut s, &mut d, id, false, true,
            vec![Event::Paste("é\n🦀\r尾\r\n".into())],
        );
        let pasted = format!("é\r\n🦀\r\n尾\r\n{original}");
        assert_eq!(d.to_string(), pasted);
        assert_eq!(s.head, Pos { row: 3, col: 0 });
        headless_frame(
            &ctx, &mut s, &mut d, id, false, true,
            vec![ime(Enabled), ime(Preedit("仮".into()))],
        );
        assert_eq!(d.to_string(), pasted);
        headless_frame(
            &ctx, &mut s, &mut d, id, false, true,
            vec![ime(Commit("日\n本".into())), ime(Disabled)],
        );
        assert_eq!(d.to_string(), format!("é\r\n🦀\r\n尾\r\n日\r\n本{original}"));
        assert_eq!(s.head, Pos { row: 4, col: 1 });
        assert!(d.undo());
        assert_eq!(d.to_string(), pasted);
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
        assert!(!d.undo());
    }

    #[test]
    fn normalized_growth_and_oversized_replacement_preserve_existing_undo() {
        let max = super::super::model::MAX;
        let original = format!("a\r\n{}", "x".repeat(max - 4));
        let mut d = Document::from(original.as_str());
        assert_eq!(d.len_bytes(), max - 1);
        d.replace_bytes(0..1, "A").unwrap();
        let epoch = d.change_epoch();
        let mut s = State::default();
        s.select(&d, 1, 1);
        // A raw one-byte paste would fit, but expanded CRLF does not.
        assert!(!s.edit(&mut d, "\n"));
        assert_eq!(d.change_epoch(), epoch);
        assert_eq!(s.endpoints(&d), (1, 1));
        // Raw and normalized replacement both fit the result-size cap,
        // but not the combined old+new undo record.
        s.select(&d, 0, d.len_chars());
        let old_selection = s.endpoints(&d);
        assert!(!s.edit(&mut d, "yy"));
        assert_eq!(d.change_epoch(), epoch);
        assert_eq!(s.endpoints(&d), old_selection);
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
        assert!(!d.undo());
    }

    #[test]
    fn enter_uses_original_majority_eol_not_first_line() {
        let mut d = Document::from("a\nb\r\nc\r\n");
        let mut s = State::default();
        s.select(&d, 1, 1);
        s.key(&mut d, Key::Enter, egui::Modifiers::NONE, 10);
        assert_eq!(d.to_string(), "a\r\n\nb\r\nc\r\n");
        assert!(d.undo());
        assert_eq!(d.to_string(), "a\nb\r\nc\r\n");
    }
    #[test]
    fn native_enabled_without_marked_text_does_not_swallow_ordinary_typing() {
        use egui::ImeEvent::*;
        let id = egui::Id::new("ime-arm");
        let mut d = Document::from("a");
        let mut s = State::default();
        s.select(&d, 1, 1);
        assert!(s.ime_frame(&mut d, id, &[ime(Enabled)], true, true, false));
        assert!(!s.ime_active());
        assert!(!s.ime_frame(&mut d, id, &[Event::Text("b".into())], true, true, false));
        // Ordinary input path while IME is merely enabled, not composing.
        s.edit(&mut d, "b");
        assert_eq!(d.to_string(), "ab");
        assert!(s.ime_frame(
            &mut d,
            id,
            &[
                ime(Preedit("に".into())),
                ime(Commit("日".into())),
                ime(Disabled)
            ],
            true,
            true,
            false
        ));
        assert_eq!(d.to_string(), "ab日");
        assert!(d.undo());
        assert_eq!(d.to_string(), "ab");
        assert!(d.undo());
        assert_eq!(d.to_string(), "a");
        assert!(!d.undo());
    }

    const A: &str = "shared-left";
    const B: &str = "shared-right";
    fn dual_frame(
        ctx: &egui::Context,
        views: &mut [State; 2],
        d: &mut Document,
        owners: [bool; 2],
        focus: [bool; 2],
        passive_first: bool,
        events: Vec<Event>,
    ) -> ([OwnedResponse; 2], egui::FullOutput, usize) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640., 300.))),
            events,
            focused: true,
            ..Default::default()
        };
        let mut intents = [OwnedResponse::default(); 2];
        let mut remaining = 0;
        let output = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.available_rect_before_wrap();
                let center = r.center().x;
                let rects = [
                    egui::Rect::from_min_max(r.min, Pos2::new(center, r.bottom())),
                    egui::Rect::from_min_max(Pos2::new(center, r.top()), r.max),
                ];
                let order = if passive_first { [1, 0] } else { [0, 1] };
                for i in order {
                    let id = egui::Id::new([A, B][i]);
                    let mut view = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(id.with("pane"))
                            .max_rect(rects[i]),
                    );
                    view.set_clip_rect(rects[i]);
                    intents[i] = show_styled_owned(
                        &mut view,
                        id,
                        &mut views[i],
                        d,
                        focus[i],
                        &fe_settings::Settings::default(),
                        None,
                        owners[i],
                    );
                }
                remaining =
                    ctx.input(|input| input.events.iter().filter(|e| editor_event(e)).count());
            });
        });
        (intents, output, remaining)
    }
    #[test]
    fn shared_views_have_independent_selections_scroll_and_single_input_owner() {
        let ctx = egui::Context::default();
        let mut d = Document::from(
            "alpha beta
"
            .repeat(1000),
        );
        let original = d.to_string();
        let mut views = [State::default(), State::default()];
        views[0].select(&d, 0, 5);
        views[1].select(&d, 6, 10);
        views[1].restore_first_row(200);
        let left = egui::Id::new(A);
        let right = egui::Id::new(B);
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [true, true],
            true,
            vec![],
        );
        let (intents, output, _) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            true,
            vec![],
        );
        assert!(!intents[0].stale_selection && !intents[1].stale_selection);
        assert_eq!(ctx.memory(|m| m.focused()), Some(left));
        assert_ne!(ctx.memory(|m| m.focused()), Some(right));
        assert!(output.platform_output.ime.is_some());
        assert_eq!(views[0].endpoints(&d), (0, 5));
        assert_eq!(views[1].endpoints(&d), (6, 10));
        assert_eq!(views[1].first_visible_row(), 200);
        // Actual wheel event over the parked right view; it still neither
        // gains ownership nor changes selection.
        let pt = Pos2::new(450., 100.);
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            true,
            vec![Event::PointerMoved(pt)],
        );
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            true,
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0., -120.),
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(views[1].first_visible_row() > 200);
        assert_eq!(views[0].first_visible_row(), 0);
        let parked_top = views[1].first_visible_row();
        // Passive paints BEFORE the owner; it cannot swallow owner input.
        let (intents, _, remaining) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            true,
            vec![Event::Text("OMEGA".into())],
        );
        assert_eq!(remaining, 0);
        assert_eq!(d.line_text(0).unwrap(), "OMEGA beta");
        assert_eq!(views[0].endpoints(&d), (5, 5));
        assert_eq!(views[1].endpoints(&d), (6, 10));
        assert!(!intents[1].activation_requested);
        // Passive paints AFTER owner next frame, sees an obsolete epoch and
        // cannot claim it or write a stale parked selection.
        let (_, _, remaining) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            false,
            vec![Event::Paste("!".into())],
        );
        assert_eq!(remaining, 0);
        assert_eq!(d.line_text(0).unwrap(), "OMEGA! beta");
        // Canonical coordinator remaps parked view against changed text.
        views[1].remap_selection(&d, 7, 11);
        assert!(views[1].first_visible_row() >= parked_top);
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            false,
            vec![],
        );
        assert_eq!(views[1].endpoints(&d), (7, 11));
        // Undo is a document-level command, never handled by a parked
        // painter (the app dispatches it once before both views paint).
        assert!(d.undo());
        views[0].remap_selection(&d, 5, 5);
        views[1].remap_selection(&d, 6, 10);
        let command = Event::Key {
            key: Key::Z,
            physical_key: Some(Key::Z),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            true,
            vec![command],
        );
        assert_eq!(
            d.line_text(0).unwrap(),
            "OMEGA beta",
            "no second widget undo"
        );
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
        assert!(!d.undo());
    }

    #[test]
    fn passive_pointer_reports_current_hit_but_never_takes_focus_or_selection() {
        let ctx = egui::Context::default();
        let mut d = Document::from(
            "alpha beta
"
            .repeat(100),
        );
        let mut views = [State::default(), State::default()];
        views[0].select(&d, 0, 0);
        views[1].select(&d, 6, 10);
        let pt = Pos2::new(465., 32.);
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [true, false],
            false,
            vec![],
        );
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, false],
            false,
            vec![Event::PointerMoved(pt)],
        );
        let original = d.to_string();
        let (intent, _, _) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            true,
            vec![Event::PointerButton {
                pos: pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(intent[1].activation_requested);
        let hit = intent[1]
            .pointer_selection
            .expect("actual right-pane row hit");
        assert_eq!(intent[1].pointer_stamp, Some(selection_stamp(&d)));
        assert_eq!(hit.0, hit.1);
        assert_eq!(views[1].endpoints(&d), (6, 10));
        assert_ne!(ctx.memory(|m| m.focused()), Some(egui::Id::new(B)));
        assert_eq!(d.to_string(), original);
        // Explicit caller activation on next frame, after validating the
        // returned document identity & epoch; no edit took place on the click.
        views[1].select(&d, hit.0, hit.1);
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, true],
            false,
            vec![Event::PointerButton {
                pos: pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let (_, _, remaining) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, false],
            false,
            vec![Event::Text("X".into())],
        );
        assert_eq!(remaining, 0);
        assert_eq!(d.len_bytes(), original.len() + 1);
        assert!(d.undo());
        assert_eq!(d.to_string(), original);
        assert!(!d.undo());
    }

    #[test]
    fn owned_surface_rejects_stale_parked_selection_and_second_owner() {
        let ctx = egui::Context::default();
        let mut d = Document::from("alpha beta");
        let mut views = [State::default(), State::default()];
        views[0].select(&d, 0, 5);
        views[1].select(&d, 6, 10);
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [true, false],
            false,
            vec![],
        );
        // If integration accidentally offers two owners, only the first
        // can request focus. Second is explicitly reported as denied.
        let (intent, _, _) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, true],
            [true, true],
            false,
            vec![],
        );
        assert!(intent[1].input_claim_denied);
        assert_eq!(ctx.memory(|m| m.focused()), Some(egui::Id::new(A)));
        let original_ends = (views[1].anchor, views[1].head);
        d.replace_bytes(0..5, "Ω").unwrap();
        views[0].remap_selection(&d, 1, 1);
        let epoch = d.change_epoch();
        let (intent, output, remaining) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, true],
            false,
            vec![Event::Paste("WRONG".into()), Event::Cut],
        );
        assert!(intent[1].stale_selection);
        assert_eq!((views[1].anchor, views[1].head), original_ends);
        assert_eq!(d.to_string(), "Ω beta");
        assert_eq!(d.change_epoch(), epoch);
        assert!(output.platform_output.ime.is_none());
        assert_eq!(
            remaining, 2,
            "passive and stale owners don't consume the batch"
        );
        views[1].remap_selection(&d, 2, 6);
        // Corrected epoch allows an explicit single-owner focus/input.
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, true],
            false,
            vec![],
        );
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, false],
            false,
            vec![Event::Cut],
        );
        assert_eq!(d.to_string(), "Ω ");
        assert!(d.undo());
        assert_eq!(d.to_string(), "Ω beta");
        assert!(d.undo());
        assert_eq!(d.to_string(), "alpha beta");
        assert!(!d.undo());
    }

    #[test]
    fn shared_ime_handoff_drops_old_mark_without_consuming_new_view_input() {
        use egui::ImeEvent::*;
        let ctx = egui::Context::default();
        let mut d = Document::from("alpha beta");
        let mut views = [State::default(), State::default()];
        views[0].select(&d, 0, 5);
        views[1].select(&d, 6, 10);
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [true, false],
            true,
            vec![],
        );
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, false],
            true,
            vec![],
        );
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [true, false],
            [false, true],
            true,
            vec![ime(Enabled), ime(Preedit("旧".into()))],
        );
        assert!(views[0].ime_active());
        assert!(!views[1].ime_active());
        // A passive render of the former owner cannot consume the arriving
        // commit; the new owner rejects it because owner continuity changed.
        let (_, output, remaining) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, true],
            false,
            vec![ime(Commit("wrong".into())), Event::Text("wrong".into())],
        );
        assert!(!views[0].ime_active() && !views[1].ime_active());
        assert!(output.platform_output.ime.is_none());
        assert_eq!(remaining, 0);
        assert_eq!(d.to_string(), "alpha beta");
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, false],
            false,
            vec![],
        );
        dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, false],
            false,
            vec![ime(Enabled), ime(Preedit("新".into()))],
        );
        assert!(views[1].ime_active());
        // Rebinding unchanged canonical endpoints must preserve active mark.
        views[1].remap_selection(&d, 6, 10);
        assert!(views[1].ime_active());
        let (_, output, remaining) = dual_frame(
            &ctx,
            &mut views,
            &mut d,
            [false, true],
            [false, false],
            false,
            vec![
                ime(Disabled),
                ime(Commit("新".into())),
                ime(Disabled),
                Event::Text("新".into()),
            ],
        );
        assert!(output.platform_output.ime.is_some());
        assert_eq!(remaining, 0);
        assert_eq!(d.to_string(), "alpha 新");
        assert_eq!(views[0].endpoints(&d), (0, 5));
        assert_eq!(views[1].endpoints(&d), (7, 7));
        assert!(d.undo());
        assert_eq!(d.to_string(), "alpha beta");
        assert!(!d.undo());
    }
}

#[cfg(test)]
mod clipped_tab_native_tests {
    use super::*;
    fn find_text(
        shape: &egui::Shape,
        prefix: &str,
    ) -> Option<(Pos2, std::sync::Arc<egui::Galley>)> {
        match shape {
            egui::Shape::Text(t) if t.galley.text().starts_with(prefix) => {
                Some((t.pos, t.galley.clone()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find_text(s, prefix)),
            _ => None,
        }
    }
    fn frame(
        c: &egui::Context,
        state: &mut State,
        d: &mut Document,
        settings: &fe_settings::Settings,
        events: Vec<Event>,
        focus: bool,
    ) -> egui::FullOutput {
        c.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(900., 420.))),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    show(
                        ui,
                        egui::Id::new("clipped-tab-native"),
                        state,
                        d,
                        focus,
                        settings,
                    );
                });
            },
        )
    }
    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
    #[test]
    fn actual_virtual_tab_galley_and_pointer_use_exact_clipped_unicode_origin() {
        let ctx = egui::Context::default();
        let settings = fe_settings::Settings {
            tab_size: 8,
            ..Default::default()
        };
        let mut d = Document::from("A界😀\tZ\tQ\nrest");
        let original = d.to_string();
        let mut s = State::default();
        s.remap_selection(&d, 3, 3);
        s.restore_session_scroll(0, 0., 3);
        let output = frame(&ctx, &mut s, &mut d, &settings, vec![], true);
        let (origin, galley) = output
            .shapes
            .iter()
            .find_map(|shape| find_text(&shape.shape, "\tZ\tQ"))
            .expect("actual clipped virtual text shape");
        assert_eq!(galley.text(), "\tZ\tQ");
        // Original full row starts with 1 + 2 + 2 UTF16/fullwidth cells.
        // First tab therefore advances 3 cells to column 8, not egui's
        // ordinary constant tab advance. Next Z advances one; then 7 cells.
        assert_eq!(galley.job.tab_width_overrides, vec![(0, 3), (2, 7)]);
        let row = &galley.rows[0];
        let glyph = &row.glyphs[0];
        assert_eq!(glyph.chr, '\t');
        let cell =
            ctx.fonts(|fonts| fonts.glyph_width(&FontId::monospace(settings.font_size), ' '));
        let rounded = (cell * galley.pixels_per_point).round() / galley.pixels_per_point;
        assert!((glyph.advance_width - 3. * rounded).abs() < 0.01);
        let before = origin
            + Vec2::new(
                glyph.pos.x + glyph.advance_width * 0.25,
                row.rect.center().y,
            );
        let after = origin
            + Vec2::new(
                glyph.pos.x + glyph.advance_width * 0.75,
                row.rect.center().y,
            );
        frame(
            &ctx,
            &mut s,
            &mut d,
            &settings,
            vec![Event::PointerMoved(before)],
            false,
        );
        frame(
            &ctx,
            &mut s,
            &mut d,
            &settings,
            vec![button(before, true)],
            false,
        );
        assert_eq!(s.endpoints(&d), (3, 3));
        frame(
            &ctx,
            &mut s,
            &mut d,
            &settings,
            vec![button(before, false)],
            false,
        );
        frame(
            &ctx,
            &mut s,
            &mut d,
            &settings,
            vec![Event::PointerMoved(after)],
            false,
        );
        frame(
            &ctx,
            &mut s,
            &mut d,
            &settings,
            vec![button(after, true)],
            false,
        );
        assert_eq!(s.endpoints(&d), (4, 4));
        assert_eq!(d.to_string(), original);
        assert!(!d.is_dirty());
    }
}
