//! Shared native small-document painter, independent of the workbench and
//! any particular editor-group layout. The caller owns scroll/gutter/layout
//! and routes commands to the canonical document before this frame. A view
//! never owns a second text buffer or an independent undo history.
use super::{model::Model, small_input, widget_edit::WidgetEdit};
use eframe::egui::{self, text_edit::TextEditOutput, Id};
use fe_buffer::Document;
use std::sync::Arc;

// Keep aligned with fe_editor_groups::MAX_GROUPS (checked by unit test).
// Its model is a dev-dependency until production groups are integrated.
const MAX_VISIBLE_SURFACES: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceStamp {
    pub instance: u64,
    pub revision: u64,
    pub epoch: u64,
    pub bytes: usize,
}

impl SurfaceStamp {
    pub fn capture(doc: &Document) -> Self {
        Self {
            instance: doc.instance_id(),
            revision: doc.revision(),
            epoch: doc.change_epoch(),
            bytes: doc.len_bytes(),
        }
    }
}

/// Allocate once after choosing the input owner for this workbench frame,
/// before painting *any* view, and pass the same gate to every surface. A
/// click selecting another pane is resolved by the caller before dispatch;
/// never construct a second gate to render another input owner.
pub struct FrameInput {
    owner: Option<Id>,
    painted: [Option<Id>; MAX_VISIBLE_SURFACES],
    count: usize,
}

impl FrameInput {
    pub fn new(owner: Option<Id>) -> Self {
        Self {
            owner,
            painted: [None; MAX_VISIBLE_SURFACES],
            count: 0,
        }
    }

    pub(crate) fn is_owner(&self, widget: Id) -> bool {
        self.owner == Some(widget)
    }

    /// Preflight before consuming pending view-local state, promoting a
    /// working copy, or constructing child geometry.
    pub(crate) fn preflight(&self, widget: Id) -> Result<bool, Refusal> {
        if self.painted[..self.count].contains(&Some(widget)) {
            return Err(Refusal::DuplicateWidget);
        }
        if self.count == MAX_VISIBLE_SURFACES {
            return Err(Refusal::CapacityExceeded);
        }
        Ok(self.is_owner(widget))
    }

    fn claim(&mut self, widget: Id) -> Result<bool, Refusal> {
        let active = self.preflight(widget)?;
        self.painted[self.count] = Some(widget);
        self.count += 1;
        Ok(active)
    }

    /// Virtual and small widgets participate in the same frame gate.
    pub(crate) fn claim_virtual(&mut self, widget: Id) -> Result<bool, Refusal> {
        self.claim(widget)
    }
}

/// All requests are for the exact captured canonical revision. In grouped
/// mode each passive view must supply its current, coordinator-remapped
/// selection explicitly; the caller must not recycle an earlier stamp.
#[derive(Clone, Copy)]
pub struct SmallSurface {
    pub widget_id: Id,
    pub copy_id: u64,
    pub expected: SurfaceStamp,
    pub pending_selection: Option<(usize, usize)>,
    pub request_focus: bool,
    pub focus_on_pending_selection: bool,
    pub min_size: egui::Vec2,
    pub margin: egui::Margin,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    StaleDocument,
    VirtualDocument,
    MismatchedViewport,
    InvalidMirror,
    DuplicateWidget,
    CapacityExceeded,
    MissingPassiveSelection,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditAudit {
    Passive,
    Unchanged,
    Committed,
    /// WidgetEdit restored the canonical mirror. Its output galley describes
    /// the unsuccessful attempted edit, so don't use it for navigation or
    /// decorations. Repaint from the original selection.
    Rejected(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaintAudit {
    pub copy_id: u64,
    pub widget_id: Id,
    pub before: SurfaceStamp,
    pub after: SurfaceStamp,
    pub before_selection: (usize, usize),
    pub selection: (usize, usize),
    pub edit: EditAudit,
    /// True if this painter explicitly requested focus, not a promise that
    /// the widget currently has focus after Egui's pointer processing.
    pub focus_requested: bool,
}

pub struct SmallPaint {
    pub output: TextEditOutput,
    pub audit: PaintAudit,
}

pub type ExternalEdit = (u64, u64, u64, (usize, usize), (usize, usize));

impl PaintAudit {
    /// For the existing EditDriver.note_external caller. A rejected edit,
    /// passive read, movement-only event, or unchanged batch has no document
    /// history entry. Return precisely the selections bounding one edit.
    pub fn external_edit(self) -> Option<ExternalEdit> {
        (self.edit == EditAudit::Committed).then_some((
            self.copy_id,
            self.before.revision,
            self.after.revision,
            self.before_selection,
            self.selection,
        ))
    }

    pub fn recovery_selection(self) -> Option<(usize, usize)> {
        matches!(self.edit, EditAudit::Rejected(_)).then_some(self.before_selection)
    }
}

type Layouter<'a> = dyn FnMut(&egui::Ui, &str, f32) -> Arc<egui::Galley> + 'a;

fn set_selection(state: &mut egui::text_edit::TextEditState, (a, h): (usize, usize)) {
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(a),
            egui::text::CCursor::new(h),
        )));
}

fn selection(state: &egui::text_edit::TextEditState) -> Option<(usize, usize)> {
    state
        .cursor
        .char_range()
        .map(|r| (r.secondary.index, r.primary.index))
}

fn show(
    ui: &mut egui::Ui,
    spec: SmallSurface,
    buffer: &mut dyn egui::TextBuffer,
    interactive: bool,
    layouter: &mut Layouter<'_>,
) -> TextEditOutput {
    egui::TextEdit::multiline(buffer)
        .id(spec.widget_id)
        .font(egui::TextStyle::Monospace)
        .code_editor()
        .frame(false)
        .interactive(interactive)
        .layouter(layouter)
        .desired_width(f32::INFINITY)
        .min_size(spec.min_size)
        .margin(spec.margin)
        .show(ui)
}

/// Paint the canonical small model via the same native TextEdit/WidgetEdit
/// transaction used by the single-group editor. No additional per-view text
/// clone, disk IO, manual event replay, or synthetic widget output. Egui's
/// own layout/accessibility/undo implementation may still allocate within
/// this bounded small-document path.
///
/// Passive panes use an immutable borrowed mirror and a fresh native widget
/// state containing only their exact remapped selection. A parked IME state
/// is never reused there: Egui's focus-loss cleanup could otherwise remove
/// IME events from the global frame, even with interactive(false).
/// The active widget's native undoer is cleared around the transaction;
/// callers must dispatch all undo/redo shortcuts to the shared document
/// before painting (including Cmd+Y and Cmd+Shift+Z).
pub fn paint_small(
    ui: &mut egui::Ui,
    input: &mut FrameInput,
    model: &mut Model,
    spec: SmallSurface,
    layouter: &mut Layouter<'_>,
) -> Result<SmallPaint, Refusal> {
    let before = SurfaceStamp::capture(&model.doc);
    if before != spec.expected {
        return Err(Refusal::StaleDocument);
    }
    if model.is_virtualized() {
        return Err(Refusal::VirtualDocument);
    }
    if model.text.len() != before.bytes {
        return Err(Refusal::InvalidMirror);
    }
    if input.owner != Some(spec.widget_id) && spec.pending_selection.is_none() {
        return Err(Refusal::MissingPassiveSelection);
    }
    let active = input.claim(spec.widget_id)?;
    let ctx = ui.ctx().clone();
    let id = spec.widget_id;

    // Passive state is intentionally not taken from a previously active
    // widget. It can contain an obsolete in-progress composition.
    let mut state = if active {
        egui::TextEdit::load_state(&ctx, id).unwrap_or_default()
    } else {
        egui::text_edit::TextEditState::default()
    };
    let previous = selection(&state);
    let before_selection = small_input::snap_selection_with_mirror(
        &model.doc,
        &model.text,
        spec.pending_selection.or(previous).unwrap_or_else(|| {
            // Egui defaults a newly focused multiline cursor to end.
            // Audit the actual original caret, even on a first keypress.
            let end = model.doc.len_chars();
            (end, end)
        }),
    );
    if !active
        || spec.pending_selection.is_some()
        || previous.is_some_and(|r| r != before_selection)
    {
        set_selection(&mut state, before_selection);
    }
    state.clear_undoer();
    egui::TextEdit::store_state(&ctx, id, state);

    let focus_requested = active
        && (spec.request_focus
            || (spec.pending_selection.is_some() && spec.focus_on_pending_selection));
    if focus_requested {
        ctx.memory_mut(|mem| mem.request_focus(id));
    } else if !active {
        ctx.memory_mut(|mem| mem.surrender_focus(id));
    }

    let (mut output, edit) = if active {
        let mut transaction = WidgetEdit::new(model);
        let output = show(ui, spec, &mut transaction, true, layouter);
        let edit = match transaction.finish() {
            Ok(true) => EditAudit::Committed,
            Ok(false) => EditAudit::Unchanged,
            Err(reason) => EditAudit::Rejected(reason),
        };
        (output, edit)
    } else {
        // Borrow the sole contiguous mirror directly, never give a passive
        // widget a mutable model even if its Egui ID was previously focused.
        let mut mirror = model.text.as_str();
        (
            show(ui, spec, &mut mirror, false, layouter),
            EditAudit::Passive,
        )
    };

    let after = SurfaceStamp::capture(&model.doc);
    let select = if matches!(edit, EditAudit::Rejected(_)) {
        // The attempted paint is not an authoritative document snapshot.
        set_selection(&mut output.state, before_selection);
        output.cursor_range = None;
        ctx.request_repaint();
        before_selection
    } else {
        let reported = output
            .cursor_range
            .map(|r| (r.secondary.ccursor.index, r.primary.ccursor.index))
            .or_else(|| selection(&output.state))
            .unwrap_or(before_selection);
        let normalized = small_input::snap_selection_with_mirror(&model.doc, &model.text, reported);
        if reported != normalized {
            set_selection(&mut output.state, normalized);
            // Retain the actual renderer range only if valid for the same
            // logical selection. Never fabricate synthetic cursor geometry.
            output.cursor_range = None;
            ctx.request_repaint();
        }
        normalized
    };
    output.state.clear_undoer();
    egui::TextEdit::store_state(&ctx, id, output.state.clone());
    Ok(SmallPaint {
        output,
        audit: PaintAudit {
            copy_id: spec.copy_id,
            widget_id: id,
            before,
            after,
            before_selection,
            selection: select,
            edit,
            focus_requested,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(doc: &Document, id: Id, selection: Option<(usize, usize)>) -> SmallSurface {
        SmallSurface {
            widget_id: id,
            copy_id: 91,
            expected: SurfaceStamp::capture(doc),
            pending_selection: selection,
            request_focus: true,
            focus_on_pending_selection: true,
            min_size: egui::vec2(120., 100.),
            margin: egui::Margin::same(2.),
        }
    }

    fn paint_for_test(
        ui: &mut egui::Ui,
        frame: &mut FrameInput,
        model: &mut Model,
        spec: SmallSurface,
    ) -> Result<SmallPaint, Refusal> {
        paint_small(ui, frame, model, spec, &mut |ui, text, width| {
            ui.fonts(|fonts| {
                fonts.layout(
                    text.into(),
                    egui::FontId::monospace(12.),
                    egui::Color32::WHITE,
                    width,
                )
            })
        })
    }

    #[test]
    fn active_and_passive_share_one_edit_and_independent_widget_selection() {
        let ctx = egui::Context::default();
        let mut model = Model::new("a🦀b".into());
        let (a, b) = (Id::new("group-a"), Id::new("group-b"));
        let initial = SurfaceStamp::capture(&model.doc);
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Text("é".into())],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    // Prime the old pane's focus. Active selection has already
                    // been chosen by the workbench; passive cannot steal it.
                    ctx.memory_mut(|m| m.request_focus(b));
                    let mut gate = FrameInput::new(Some(a));
                    let active_spec = params(&model.doc, a, Some((1, 1)));
                    let stale = params(&model.doc, b, Some((3, 3)));
                    let out = paint_for_test(ui, &mut gate, &mut model, active_spec).unwrap();
                    assert_eq!(out.output.response.id, a);
                    assert_eq!(out.audit.edit, EditAudit::Committed);
                    assert_eq!(out.audit.before, initial);
                    assert_eq!(out.audit.selection, (2, 2));
                    assert_eq!(
                        out.audit.external_edit(),
                        Some((91, initial.revision, model.doc.revision(), (1, 1), (2, 2)))
                    );
                    assert_eq!(model.text, "aé🦀b");
                    assert_eq!(model.doc.to_string(), model.text);
                    let same = params(&model.doc, a, None);
                    assert!(matches!(
                        paint_for_test(ui, &mut gate, &mut model, same),
                        Err(Refusal::DuplicateWidget)
                    ));
                    assert!(matches!(
                        paint_for_test(ui, &mut gate, &mut model, stale),
                        Err(Refusal::StaleDocument)
                    ));
                    let valid = params(&model.doc, b, Some((4, 3)));
                    let passive = paint_for_test(ui, &mut gate, &mut model, valid).unwrap();
                    assert_eq!(passive.output.response.id, b);
                    assert_eq!(passive.output.galley.text(), "aé🦀b");
                    assert_eq!(passive.audit.edit, EditAudit::Passive);
                    assert_eq!(passive.audit.selection, (4, 3));
                    assert!(!passive.audit.focus_requested);
                    assert!(passive.output.cursor_range.is_none());
                    assert_eq!(passive.audit.before, passive.audit.after);
                    assert_eq!(passive.audit.external_edit(), None);
                    assert!(ctx.memory(|m| m.has_focus(a)));
                    assert_eq!(
                        selection(&egui::TextEdit::load_state(ctx, a).unwrap()),
                        Some((2, 2))
                    );
                    assert_eq!(
                        selection(&egui::TextEdit::load_state(ctx, b).unwrap()),
                        Some((4, 3))
                    );
                });
            },
        );
        model.history(false);
        assert_eq!(model.text, "a🦀b");
        assert_eq!(SurfaceStamp::capture(&model.doc).revision, initial.revision);
        assert!(!model.doc.is_dirty());
    }

    #[test]
    fn refuse_replaced_instance_before_touching_state_or_input() {
        let ctx = egui::Context::default();
        let mut model = Model::new("same".into());
        let id = Id::new("expected-old");
        let old = params(&model.doc, id, Some((1, 1)));
        model = Model::new("same".into());
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Text("X".into())],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut frame = FrameInput::new(None);
                    assert!(matches!(
                        paint_for_test(ui, &mut frame, &mut model, old),
                        Err(Refusal::StaleDocument)
                    ));
                    assert!(egui::TextEdit::load_state(ctx, id).is_none());
                    assert!(!ctx.memory(|m| m.has_focus(id)));
                    assert_eq!(ctx.input(|i| i.events.len()), 1);
                    let spec = params(&model.doc, id, Some((1, 1)));
                    let passive = paint_for_test(ui, &mut frame, &mut model, spec).unwrap();
                    assert_eq!(passive.audit.edit, EditAudit::Passive);
                    assert_eq!(ctx.input(|i| i.events.len()), 1);
                });
            },
        );
        assert_eq!(model.text, "same");
    }

    #[test]
    fn parked_composition_cannot_consume_the_new_owners_ime_batch() {
        let ctx = egui::Context::default();
        let mut model = Model::new("abc".into());
        let (a, b) = (Id::new("prior-ime"), Id::new("current-ime"));
        // Warm a focused widget first; Egui clears IME on the initial
        // gained-focus frame, so enabling composition only in a second
        // frame is necessary for this regression.
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut frame = FrameInput::new(Some(a));
                let spec = params(&model.doc, a, Some((2, 2)));
                paint_for_test(ui, &mut frame, &mut model, spec).unwrap();
            });
        });
        // Make Egui actually hold IME state for the prior active widget.
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Ime(egui::ImeEvent::Enabled)],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut frame = FrameInput::new(Some(a));
                    let spec = params(&model.doc, a, Some((2, 2)));
                    let out = paint_for_test(ui, &mut frame, &mut model, spec).unwrap();
                    assert_eq!(out.audit.edit, EditAudit::Unchanged);
                });
            },
        );
        // The new input owner is chosen before either pane paints.
        let _ = ctx.run(
            egui::RawInput {
                events: vec![
                    egui::Event::Ime(egui::ImeEvent::Enabled),
                    egui::Event::Ime(egui::ImeEvent::Commit("猫".into())),
                ],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ctx.memory_mut(|m| m.request_focus(b));
                    let mut frame = FrameInput::new(Some(b));
                    let pas = params(&model.doc, a, Some((2, 2)));
                    let before = ctx.input(|i| i.events.len());
                    let out = paint_for_test(ui, &mut frame, &mut model, pas).unwrap();
                    assert_eq!(out.audit.edit, EditAudit::Passive);
                    assert_eq!(ctx.input(|i| i.events.len()), before);
                    assert!(ctx.memory(|m| m.has_focus(b)));
                    let active = params(&model.doc, b, Some((1, 1)));
                    let out = paint_for_test(ui, &mut frame, &mut model, active).unwrap();
                    assert_eq!(out.audit.edit, EditAudit::Committed);
                });
            },
        );
        assert_eq!(model.text, "a猫bc");
        assert_eq!(model.doc.to_string(), model.text);
    }
    #[test]
    fn frame_gate_inline_capacity_matches_editor_group_limit() {
        assert_eq!(MAX_VISIBLE_SURFACES, fe_editor_groups::MAX_GROUPS);
        let owner = Id::new(("view", 7usize));
        let mut gate = FrameInput::new(Some(owner));
        for index in 0..MAX_VISIBLE_SURFACES {
            assert_eq!(gate.claim(Id::new(("view", index))), Ok(index == 7));
        }
        assert_eq!(gate.claim(owner), Err(Refusal::DuplicateWidget));
        assert_eq!(
            gate.claim(Id::new("overflow")),
            Err(Refusal::CapacityExceeded)
        );
        assert_eq!(gate.count, MAX_VISIBLE_SURFACES);
    }

    #[test]
    fn passive_never_owns_clipboard_or_uses_stale_missing_selection() {
        let ctx = egui::Context::default();
        let mut model = Model::new("abc猫".into());
        let (active_id, passive_id) = (Id::new("active-clip"), Id::new("passive-clip"));
        let out = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Copy],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    // Deliberately give the passive widget stale ownership
                    // before dispatch selects the real active editor.
                    ctx.memory_mut(|m| m.request_focus(passive_id));
                    let mut gate = FrameInput::new(Some(active_id));
                    let bad = params(&model.doc, passive_id, None);
                    assert!(matches!(
                        paint_for_test(ui, &mut gate, &mut model, bad),
                        Err(Refusal::MissingPassiveSelection)
                    ));
                    assert!(egui::TextEdit::load_state(ctx, passive_id).is_none());
                    let p = params(&model.doc, passive_id, Some((0, 2)));
                    let painted = paint_for_test(ui, &mut gate, &mut model, p).unwrap();
                    assert_eq!(painted.audit.edit, EditAudit::Passive);
                    assert_eq!(painted.audit.selection, (0, 2));
                    assert!(!ctx.memory(|m| m.has_focus(passive_id)));
                    assert_eq!(ctx.input(|i| i.events.len()), 1);
                    let a = params(&model.doc, active_id, Some((3, 4)));
                    let painted = paint_for_test(ui, &mut gate, &mut model, a).unwrap();
                    assert_eq!(painted.audit.edit, EditAudit::Unchanged);
                    assert_eq!(painted.audit.selection, (3, 4));
                });
            },
        );
        assert_eq!(out.platform_output.copied_text, "猫");
        // Even cut and paste cannot mutate a passive-only frame.
        let out = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Cut, egui::Event::Paste("X".into())],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut gate = FrameInput::new(None);
                    let p = params(&model.doc, passive_id, Some((0, 4)));
                    assert_eq!(
                        paint_for_test(ui, &mut gate, &mut model, p)
                            .unwrap()
                            .audit
                            .edit,
                        EditAudit::Passive
                    );
                    assert_eq!(ctx.input(|i| i.events.len()), 2);
                });
            },
        );
        assert!(out.platform_output.copied_text.is_empty());
        assert_eq!(model.doc.to_string(), "abc猫");
        assert_eq!(model.text, "abc猫");
        assert!(!model.doc.is_dirty());
    }
}
