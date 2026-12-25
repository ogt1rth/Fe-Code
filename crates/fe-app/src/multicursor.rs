//! Multi-cursor controller for the native small-buffer editor. User keyboard
//! events are handled in the focused editor only; the large virtual viewport,
//! IME and unsupported interactions keep their ordinary single-cursor behavior.
use super::model::{Model, Tab, VIRTUAL_THRESHOLD};
use eframe::egui::{self, Event, Key, Modifiers};
use fe_selection::{EditReceipt, OccurrenceOptions, Selection, SelectionSet};
use std::collections::{BTreeMap, VecDeque};

const MAX_TABS: usize = 64;
const MAX_HISTORY_POINTS: usize = 8192;
const MAX_PAINT_RECTS: usize = 2048;

#[derive(Clone, Copy)]
pub enum MultiCommand {
    Next,
    Previous,
    All,
}
#[derive(Clone, Copy)]
pub enum LineOperation {
    Delete,
    TrimTrailingWhitespace,
    Reverse,
    RemoveDuplicates,
    Join,
    Copy(fe_editing::LineDirection),
    Move(fe_editing::LineDirection),
}
#[derive(Default)]
struct TabState {
    selection: Option<SelectionSet>,
    history: VecDeque<EditReceipt>,
    history_points: usize,
}
impl TabState {
    fn record(&mut self, receipt: EditReceipt) {
        if !receipt.changed {
            return;
        }
        let n = receipt.before.len() + receipt.after.len();
        if n > MAX_HISTORY_POINTS {
            return;
        }
        while self.history_points + n > MAX_HISTORY_POINTS {
            let Some(old) = self.history.pop_front() else {
                break;
            };
            self.history_points -= old.before.len() + old.after.len();
        }
        self.history_points += n;
        self.history.push_back(receipt);
    }
}

#[derive(Default)]
pub struct MultiCursorDriver {
    tabs: BTreeMap<u64, TabState>,
}
impl MultiCursorDriver {
    fn tab_state(&mut self, id: u64) -> &mut TabState {
        if !self.tabs.contains_key(&id) && self.tabs.len() >= MAX_TABS {
            if let Some(first) = self.tabs.keys().next().copied() {
                self.tabs.remove(&first);
            }
        }
        self.tabs.entry(id).or_default()
    }
    pub fn forget(&mut self, id: u64) {
        self.tabs.remove(&id);
    }
    /// Escape/native selection changes remove secondary selections; keep undo
    /// history so a later undo of a group can restore the precise cursor set.
    pub fn cancel(&mut self, id: u64) {
        if let Some(state) = self.tabs.get_mut(&id) {
            state.selection = None;
        }
    }
    pub fn active(&self, tab: &Tab) -> bool {
        !tab.model.is_virtualized()
            && self
                .tabs
                .get(&tab.id)
                .and_then(|t| t.selection.as_ref())
                .is_some_and(|s| s.is_current(&tab.model.doc) && s.len() > 1)
    }
    fn all_for(&self, tab: &Tab, selected: (usize, usize)) -> Result<Vec<Selection>, String> {
        let doc = &tab.model.doc;
        let primary =
            Selection::from_chars(doc, selected.0, selected.1).map_err(|e| e.to_string())?;
        if !tab.model.is_virtualized() {
            if let Some(set) = self
                .tabs
                .get(&tab.id)
                .and_then(|t| t.selection.as_ref())
                .filter(|s| s.is_current(doc) && s.primary() == primary)
            {
                return Ok(set.selections().to_vec());
            }
        }
        Ok(vec![primary])
    }
    pub fn expand_lines(
        &mut self,
        tab: &Tab,
        selected: (usize, usize),
    ) -> Result<(usize, usize), String> {
        let source = self.all_for(tab, selected)?;
        let d = &tab.model.doc;
        let ranges: Result<Vec<_>, _> = source
            .iter()
            .map(|s| {
                let old = s.to_chars(d)?;
                let (a, h) = super::line_select::expand(d, old);
                Selection::from_chars(d, a, h)
            })
            .collect();
        let set = SelectionSet::new(d, ranges.map_err(|e: fe_selection::Error| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let primary = set.primary().to_chars(d).map_err(|e| e.to_string())?;
        if !tab.model.is_virtualized() {
            self.tab_state(tab.id).selection = Some(set);
        }
        Ok(primary)
    }
    pub fn line_edit(
        &mut self,
        tab: &mut Tab,
        selected: (usize, usize),
        operation: LineOperation,
    ) -> Result<(usize, usize), String> {
        let before = self.all_for(tab, selected)?;
        let initial = tab.model.doc.revision();
        let edits: Vec<_> = before
            .iter()
            .map(|s| fe_editing::Selection {
                anchor: s.anchor,
                cursor: s.cursor,
            })
            .collect();
        let result = match operation {
            LineOperation::Delete => fe_editing::delete_lines(&mut tab.model.doc, &edits),
            LineOperation::Reverse => fe_editing::reverse_lines(&mut tab.model.doc, &edits),
            LineOperation::RemoveDuplicates => fe_editing::delete_duplicate_lines(&mut tab.model.doc, &edits),
            LineOperation::Join => fe_editing::join_lines(&mut tab.model.doc, &edits),
            LineOperation::TrimTrailingWhitespace => {
                fe_editing::trim_trailing_whitespace(&mut tab.model.doc, &edits)
            }
            LineOperation::Move(direction) => {
                fe_editing::move_lines(&mut tab.model.doc, &edits, direction)
            }
            LineOperation::Copy(direction) => {
                fe_editing::copy_lines(&mut tab.model.doc, &edits, direction)
            }
        }
        .map_err(|e| e.to_string())?;
        if result.changed {
            tab.model.sync_small_mirror();
        }
        let new: Vec<_> = result
            .selections
            .iter()
            .map(|s| Selection::new(s.anchor, s.cursor))
            .collect();
        let set = SelectionSet::new(&tab.model.doc, new).map_err(|e| e.to_string())?;
        let primary = set
            .primary()
            .to_chars(&tab.model.doc)
            .map_err(|e| e.to_string())?;
        if !tab.model.is_virtualized() {
            let state = self.tab_state(tab.id);
            state.record(EditReceipt {
                changed: result.changed,
                document_instance: tab.model.doc.instance_id(),
                before_revision: initial,
                after_revision: tab.model.doc.revision(),
                before,
                after: set.selections().to_vec(),
            });
            state.selection = Some(set);
        }
        Ok(primary)
    }
    pub fn dispatch(
        &mut self,
        tab: &Tab,
        sel: (usize, usize),
        command: MultiCommand,
        options: OccurrenceOptions,
    ) -> Result<(usize, usize), String> {
        if tab.model.is_virtualized() {
            self.cancel(tab.id);
            return Err("Multiple cursors currently support the small editor only.".into());
        }
        let doc = &tab.model.doc;
        let primary = Selection::from_chars(doc, sel.0, sel.1).map_err(|e| e.to_string())?;
        let state = self.tab_state(tab.id);
        if !state
            .selection
            .as_ref()
            .is_some_and(|s| s.is_current(doc) && s.primary() == primary)
        {
            state.selection =
                Some(SelectionSet::new(doc, vec![primary]).map_err(|e| e.to_string())?);
        }
        let set = state.selection.as_mut().expect("selection created above");
        match command {
            MultiCommand::Next => set.select_next(doc, options),
            MultiCommand::Previous => set.select_previous(doc, options),
            MultiCommand::All => set.select_all(doc, options),
        }
        .map_err(|e| e.to_string())?;
        set.primary().to_chars(doc).map_err(|e| e.to_string())
    }
    /// Call before the single-caret pair/typing adapter and TextEdit. A Some
    /// result means the input was handled (including an atomic refusal); do not
    /// route it through the other typing path. Never read clipboard or OS input.
    pub fn intercept(
        &mut self,
        c: &egui::Context,
        tab: &mut Tab,
        sel: (usize, usize),
        editor_focused: bool,
        read_only: bool,
    ) -> Option<Result<(usize, usize), String>> {
        if !editor_focused {
            return None;
        }
        if tab.model.is_virtualized() || read_only {
            self.cancel(tab.id);
            return None;
        }
        let state = self.tabs.get_mut(&tab.id)?;
        let set = state.selection.as_mut()?;
        if !set.is_current(&tab.model.doc)
            || set.primary().to_chars(&tab.model.doc).ok() != Some(sel)
        {
            state.selection = None;
            return None;
        }
        if set.len() < 2 {
            return None;
        }
        let input = c.input(|i| classify(&i.events));
        let Candidate::Handle(indices, action) = input else {
            if matches!(input, Candidate::Cancel) {
                state.selection = None;
            }
            return None;
        };
        // Multiple cursors are not yet rendered in the virtual editor. Refuse
        // a group that would cross the transition instead of applying input to
        // only the primary or silently discarding the secondary caret state.
        let result = apply_input(set, tab, &action);
        if let Ok(receipt) = &result {
            if receipt.changed {
                tab.model.text = tab.model.doc.to_string();
            }
        }
        let mapped = match result {
            Ok(receipt) => {
                let next = set
                    .primary()
                    .to_chars(&tab.model.doc)
                    .map_err(|e| e.to_string());
                state.record(receipt);
                next
            }
            Err(reason) => Err(reason),
        };
        c.input_mut(|i| {
            for event in indices.iter().rev() {
                if *event < i.events.len() {
                    i.events.remove(*event);
                }
            }
        });
        Some(mapped)
    }
    /// The ordinary edit driver owns actual Document undo/redo. Invoke this
    /// after it, using the revision from before undo/redo for exact restoration.
    pub fn restore_after_history(
        &mut self,
        tab: &Tab,
        before_revision: u64,
        redo: bool,
    ) -> Option<(usize, usize)> {
        let state = self.tabs.get_mut(&tab.id)?;
        let after_revision = tab.model.doc.revision();
        if before_revision == after_revision {
            return None;
        }
        if tab.model.is_virtualized() {
            state.selection = None;
            return None;
        }
        let snapshot = state
            .history
            .iter()
            .rev()
            .find(|h| {
                if h.document_instance != tab.model.doc.instance_id() {
                    return false;
                }
                if redo {
                    h.before_revision == before_revision && h.after_revision == after_revision
                } else {
                    h.after_revision == before_revision && h.before_revision == after_revision
                }
            })
            .map(|h| {
                if redo {
                    h.after.clone()
                } else {
                    h.before.clone()
                }
            });
        state.selection = snapshot.and_then(|s| SelectionSet::new(&tab.model.doc, s).ok());
        state
            .selection
            .as_ref()?
            .primary()
            .to_chars(&tab.model.doc)
            .ok()
    }
    /// Paint secondary carets/ranges using the actual widget galley and clip
    /// rect. The native editor already paints the primary. If its output
    /// selection changes unexpectedly, do not show stale secondary geometry.
    pub fn paint_model(
        &mut self,
        ui: &egui::Ui,
        copy_id: u64,
        model: &Model,
        out: &egui::text_edit::TextEditOutput,
    ) {
        let Some(state) = self.tabs.get_mut(&copy_id) else {
            return;
        };
        let Some(set) = state.selection.as_ref() else {
            return;
        };
        if model.is_virtualized() || !set.is_current(&model.doc) {
            state.selection = None;
            return;
        }
        let Some(primary) = out.cursor_range else {
            return;
        };
        let visible_primary = (
            primary.secondary.ccursor.index,
            primary.primary.ccursor.index,
        );
        if set.primary().to_chars(&model.doc).ok() != Some(visible_primary) {
            state.selection = None;
            return;
        }
        if set.len() < 2 {
            return;
        }
        let geometry = geometry(
            model,
            set,
            &out.galley,
            out.galley_pos,
            out.text_clip_rect.intersect(ui.clip_rect()),
        );
        let painter = ui
            .painter()
            .with_clip_rect(out.text_clip_rect.intersect(ui.clip_rect()));
        // Overlay remains translucent, as this public widget API paints after
        // text layout, unlike its internal primary selection background.
        let fill = ui.visuals().selection.bg_fill.gamma_multiply(0.42);
        let stroke = ui.visuals().text_cursor.stroke;
        for rect in geometry.ranges {
            painter.rect_filled(rect, 0.0, fill);
        }
        for rect in geometry.carets {
            painter.line_segment([rect.center_top(), rect.center_bottom()], stroke);
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Text(String),
    Paste(String),
    Backspace,
    Delete,
    Enter,
    Oversize,
}
#[derive(Debug, PartialEq, Eq)]
enum Candidate {
    Handle(Vec<usize>, Action),
    Preserve,
    Cancel,
}
fn no_command(m: Modifiers) -> bool {
    !m.ctrl && !m.command && !m.mac_cmd && !m.alt
}
fn plain_key(m: Modifiers) -> bool {
    no_command(m) && !m.shift
}
fn printable(key: Key) -> bool {
    // Key traffic accompanying a Text event must be a plausible printable key,
    // never navigation, delete, shortcuts, or a panel's action.
    let name = key.name();
    name.chars().count() == 1
        || matches!(
            key,
            Key::Space
                | Key::Colon
                | Key::Comma
                | Key::Minus
                | Key::Period
                | Key::Plus
                | Key::Equals
                | Key::Semicolon
                | Key::Backslash
                | Key::Slash
                | Key::Pipe
                | Key::Questionmark
                | Key::OpenBracket
                | Key::CloseBracket
                | Key::Backtick
                | Key::Quote
        )
}
fn classify(events: &[Event]) -> Candidate {
    let mut text = String::new();
    let mut text_ids = Vec::new();
    let mut oversize = false;
    let mut paste = None;
    let mut keys = Vec::new();
    for (i, e) in events.iter().enumerate() {
        match e {
            Event::PointerButton { pressed: true, .. }
            | Event::Copy
            | Event::Cut
            | Event::Ime(_) => return Candidate::Cancel,
            Event::Text(s) => {
                if s.is_empty() {
                    continue;
                }
                oversize |= text.len().saturating_add(s.len()) >= VIRTUAL_THRESHOLD;
                if !oversize {
                    text.push_str(s);
                }
                text_ids.push(i);
            }
            Event::Paste(s) => {
                if paste.is_some() {
                    return Candidate::Cancel;
                }
                paste = Some((i, s.as_str()));
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => keys.push((i, *key, *modifiers)),
            _ => {}
        }
    }
    let key_ids = || keys.iter().map(|(i, _, _)| *i).collect::<Vec<_>>();
    if let Some((i, value)) = paste {
        if !text_ids.is_empty()
            || !keys.iter().all(|(_, k, m)| {
                matches!(k, Key::Paste)
                    || (matches!(k, Key::V) && (m.command || m.ctrl || m.mac_cmd))
            })
        {
            return Candidate::Cancel;
        }
        let mut ids = key_ids();
        ids.push(i);
        ids.sort_unstable();
        return Candidate::Handle(
            ids,
            if value.len() >= VIRTUAL_THRESHOLD {
                Action::Oversize
            } else {
                Action::Paste(value.to_owned())
            },
        );
    }
    if keys.len() == 1 {
        let (i, key, m) = keys[0];
        if plain_key(m) {
            match key {
                Key::Backspace if text_ids.is_empty() => {
                    return Candidate::Handle(vec![i], Action::Backspace)
                }
                Key::Delete if text_ids.is_empty() => {
                    return Candidate::Handle(vec![i], Action::Delete)
                }
                Key::Enter
                    if !oversize
                        && (text.is_empty() || matches!(text.as_str(), "\n" | "\r\n" | "\r")) =>
                {
                    text_ids.push(i);
                    text_ids.sort_unstable();
                    return Candidate::Handle(text_ids, Action::Enter);
                }
                _ => {}
            }
        }
    }
    if !text_ids.is_empty() {
        if !keys.iter().all(|(_, k, m)| no_command(*m) && printable(*k)) {
            return Candidate::Cancel;
        }
        text_ids.extend(key_ids());
        text_ids.sort_unstable();
        return Candidate::Handle(
            text_ids,
            if oversize {
                Action::Oversize
            } else {
                Action::Text(text)
            },
        );
    }
    if keys.iter().any(|(_, k, m)| {
        // Leave workbench shortcuts for the keybinding resolver; movement,
        // escape, tab and unsupported editing collapse secondaries.
        matches!(
            k,
            Key::ArrowDown
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::ArrowUp
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
                | Key::Escape
                | Key::Tab
                | Key::Backspace
                | Key::Delete
                | Key::Enter
                | Key::Cut
                | Key::Copy
        ) || (matches!(k, Key::A | Key::C | Key::X) && (m.command || m.ctrl || m.mac_cmd))
    }) {
        Candidate::Cancel
    } else {
        Candidate::Preserve
    }
}

fn check_result_size(tab: &Tab, set: &SelectionSet, inserted: usize) -> Result<(), String> {
    let removed = set
        .selections()
        .iter()
        .map(|s| s.range().len())
        .sum::<usize>();
    if tab
        .model
        .doc
        .len_bytes()
        .saturating_sub(removed)
        .saturating_add(inserted)
        >= VIRTUAL_THRESHOLD
    {
        return Err(
            "Multi-cursor input would exceed the small-editor size limit; no text was changed."
                .into(),
        );
    }
    Ok(())
}
fn apply_input(
    set: &mut SelectionSet,
    tab: &mut Tab,
    action: &Action,
) -> Result<EditReceipt, String> {
    match action {
        Action::Text(s) | Action::Paste(s) => {
            if s.contains('\0') {
                return Err("NUL bytes are not supported in text documents.".into());
            }
            if matches!(action, Action::Paste(_)) {
                // Explicit paste with exactly one line per cursor is spread in
                // document order. Other pasted text is repeated at every cursor.
                let mut lines = s.split('\n').collect::<Vec<_>>();
                if lines.len() == set.len() {
                    let last = lines.len() - 1;
                    for part in &mut lines[..last] {
                        *part = part.strip_suffix('\r').unwrap_or(part);
                    }
                    let inserted = lines.iter().map(|s| s.len()).sum();
                    check_result_size(tab, set, inserted)?;
                    return set
                        .paste_in_document_order(&mut tab.model.doc, &lines)
                        .map_err(|e| e.to_string());
                }
            }
            check_result_size(tab, set, s.len().saturating_mul(set.len()))?;
            set.replace_all(&mut tab.model.doc, s)
        }
        Action::Enter => {
            let ending = tab.model.doc.preferred_eol();
            check_result_size(tab, set, ending.len().saturating_mul(set.len()))?;
            set.replace_all(&mut tab.model.doc, ending)
        }
        Action::Backspace => set.delete_backward(&mut tab.model.doc),
        Action::Delete => set.delete_forward(&mut tab.model.doc),
        Action::Oversize => {
            return Err(
                "Multi-cursor input exceeds the small-editor size limit; no text was changed."
                    .into(),
            )
        }
    }
    .map_err(|e| e.to_string())
}

#[derive(Default)]
struct Geometry {
    ranges: Vec<egui::Rect>,
    carets: Vec<egui::Rect>,
}
fn geometry(
    model: &Model,
    set: &SelectionSet,
    galley: &egui::Galley,
    origin: egui::Pos2,
    clip: egui::Rect,
) -> Geometry {
    let mut geometry = Geometry::default();
    if galley.rows.is_empty()
        || !crate::line_projection::matches_display(&model.text, galley.text())
    {
        return geometry;
    }
    // Compute logical scalar rows once, using exactly egui's row/glyph counts.
    // No per-cursor linear document scan, and paint only intersecting rows.
    let mut starts = Vec::with_capacity(galley.rows.len());
    let mut n = 0usize;
    for row in &galley.rows {
        starts.push(n);
        n += row.char_count_including_newline();
    }
    if n != model.doc.len_chars() {
        return geometry;
    }
    let locate = |scalar: usize| {
        let row = starts.partition_point(|s| *s <= scalar).saturating_sub(1);
        (row, scalar - starts[row])
    };
    let first_visible = galley
        .rows
        .partition_point(|r| origin.y + r.max_y() < clip.top());
    let end_visible = galley
        .rows
        .partition_point(|r| origin.y + r.min_y() <= clip.bottom());
    for &selection in &set.selections()[1..] {
        let Ok((a, b)) = selection.to_chars(&model.doc) else {
            continue;
        };
        let (r1, c1) = locate(a.min(b));
        let (r2, c2) = locate(a.max(b));
        if a != b {
            for i in r1.max(first_visible)..(r2 + 1).min(end_visible) {
                let row = &galley.rows[i];
                let left = if i == r1 {
                    row.x_offset(c1)
                } else {
                    row.rect.left()
                };
                let right = if i == r2 {
                    row.x_offset(c2)
                } else {
                    row.rect.right()
                        + if row.ends_with_newline {
                            row.height() / 2.0
                        } else {
                            0.0
                        }
                };
                let rect = egui::Rect::from_min_max(
                    egui::pos2(left, row.min_y()),
                    egui::pos2(right, row.max_y()),
                )
                .translate(origin.to_vec2());
                if rect.intersects(clip)
                    && rect.width() > 0.0
                    && geometry.ranges.len() < MAX_PAINT_RECTS
                {
                    geometry.ranges.push(rect.intersect(clip));
                }
            }
        }
        let (row, column) = locate(b);
        if row >= first_visible && row < end_visible {
            let row = &galley.rows[row];
            let x = row.x_offset(column);
            let caret =
                egui::Rect::from_min_max(egui::pos2(x, row.min_y()), egui::pos2(x, row.max_y()))
                    .translate(origin.to_vec2());
            if caret.expand(1.0).intersects(clip) {
                geometry.carets.push(caret);
            }
        }
    }
    geometry
}

#[cfg(test)]
mod tests {
    use super::*;
    fn new_tab(id: u64, value: &str) -> Tab {
        Tab::from_opened(id, std::path::PathBuf::from("synthetic.txt"), value.into()).unwrap()
    }

    #[test]
    fn source_line_actions_route_to_one_undo_and_restore_primary_and_secondary_selections() {
        let mut tab = new_tab(77, "a\nb\nx\nc\nd");
        let mut driver = MultiCursorDriver::default();
        driver.tab_state(tab.id).selection = Some(
            SelectionSet::new(&tab.model.doc, vec![Selection::new(6, 9), Selection::new(0, 3)])
                .unwrap()
        );
        let instance = tab.model.doc.instance_id();
        assert_eq!(driver.line_edit(&mut tab, (6, 9), LineOperation::Reverse).unwrap(), (8, 7));
        assert_eq!(tab.model.text, "b\na\nx\nd\nc");
        assert_eq!(tab.model.doc.instance_id(), instance);
        assert!(driver.active(&tab));
        let before = tab.model.doc.revision();
        tab.model.history(false);
        assert_eq!(driver.restore_after_history(&tab, before, false), Some((6, 9)));
        assert_eq!(tab.model.text, "a\nb\nx\nc\nd");
        assert!(!tab.model.doc.is_dirty());
        assert_eq!(driver.tab_state(tab.id).selection.as_ref().unwrap().selections(),
            &[Selection::new(6, 9), Selection::new(0, 3)]);
        let before = tab.model.doc.revision();
        tab.model.history(true);
        assert_eq!(driver.restore_after_history(&tab, before, true), Some((8, 7)));
        assert_eq!(tab.model.text, "b\na\nx\nd\nc");
        assert_eq!(driver.tab_state(tab.id).selection.as_ref().unwrap().selections(),
            &[Selection::new(8, 7), Selection::new(2, 1)]);

        let mut dedup = new_tab(78, "a\nb\na");
        assert_eq!(driver.line_edit(&mut dedup, (2, 2), LineOperation::RemoveDuplicates).unwrap(), (2, 2));
        assert_eq!(dedup.model.text, "a\nb");
        let mut join = new_tab(79, "hello\nworld");
        assert_eq!(driver.line_edit(&mut join, (1, 1), LineOperation::Join).unwrap(), (5, 5));
        assert_eq!(join.model.text, "hello world");
    }

    #[test]
    fn ordinary_text_and_multiple_text_are_safe_group_candidates() {
        assert_eq!(
            classify(&[Event::Text("é".into()), Event::Text("人".into())]),
            Candidate::Handle(vec![0, 1], Action::Text("é人".into()))
        );
        assert_eq!(
            classify(&[Event::Paste("a\nb".into())]),
            Candidate::Handle(vec![0], Action::Paste("a\nb".into()))
        );
        assert_eq!(classify(&[Event::Copy]), Candidate::Cancel);
        assert_eq!(classify(&[Event::Cut]), Candidate::Cancel);
    }
    #[test]
    fn real_document_group_input_and_selection_history() {
        let mut tab = new_tab(1, "foo foo");
        let mut driver = MultiCursorDriver::default();
        let opt = OccurrenceOptions::default();
        let sel = driver
            .dispatch(&tab, (0, 3), MultiCommand::Next, opt)
            .unwrap();
        assert!(driver.active(&tab));
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![Event::Text("猫".into())],
                ..Default::default()
            },
            |c| {
                let next = driver
                    .intercept(c, &mut tab, sel, true, false)
                    .unwrap()
                    .unwrap();
                assert_eq!(next, (1, 1));
                assert!(c.input(|i| i.events.is_empty()));
            },
        );
        assert_eq!(tab.model.text, "猫 猫");
        assert!(tab.model.doc.is_dirty());
        let before = tab.model.doc.revision();
        tab.model.history(false);
        assert_eq!(
            driver.restore_after_history(&tab, before, false),
            Some((0, 3))
        );
        assert_eq!(tab.model.text, "foo foo");
        assert!(!tab.model.doc.is_dirty());
        let before = tab.model.doc.revision();
        tab.model.history(true);
        assert_eq!(
            driver.restore_after_history(&tab, before, true),
            Some((1, 1))
        );
        assert!(driver.active(&tab));
        assert_eq!(tab.model.text, "猫 猫");
    }
    #[test]
    fn replacing_a_buffer_with_same_tab_id_and_revisions_cannot_replay_old_carets() {
        let mut old = new_tab(1, "foo foo");
        let mut driver = MultiCursorDriver::default();
        let primary = driver
            .dispatch(&old, (0, 3), MultiCommand::Next, Default::default())
            .unwrap();
        let mut fresh = new_tab(1, "bar bar");
        assert!(!driver.active(&fresh));
        assert!(driver.active(&old));
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![Event::Text("x".into())],
                ..Default::default()
            },
            |c| {
                driver
                    .intercept(c, &mut old, primary, true, false)
                    .unwrap()
                    .unwrap();
            },
        );
        // The new model has its own ordinary edit. Its 1 -> 0 revision
        // transition on undo looks identical to the former group's undo.
        fresh.model.doc.replace_bytes(0..3, "x").unwrap();
        fresh.model.sync_small_mirror();
        let before = fresh.model.doc.revision();
        assert_eq!(before, old.model.doc.revision());
        fresh.model.history(false);
        assert_eq!(driver.restore_after_history(&fresh, before, false), None);
        assert!(!driver.active(&fresh));
        assert_eq!(fresh.model.text, "bar bar");
    }

    #[test]
    fn unfocused_input_and_virtual_document_stay_inert() {
        let mut tab = new_tab(1, "foo foo");
        let mut driver = MultiCursorDriver::default();
        let sel = driver
            .dispatch(
                &tab,
                (0, 3),
                MultiCommand::All,
                OccurrenceOptions::default(),
            )
            .unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![Event::Text("X".into())],
                ..Default::default()
            },
            |c| {
                assert!(driver.intercept(c, &mut tab, sel, false, false).is_none());
                assert!(!c.input(|i| i.events.is_empty()));
            },
        );
        assert_eq!(tab.model.text, "foo foo");
        assert!(!tab.model.doc.is_dirty());
        let large = new_tab(2, &"x".repeat(VIRTUAL_THRESHOLD));
        assert!(driver
            .dispatch(
                &large,
                (0, 0),
                MultiCommand::Next,
                OccurrenceOptions::default()
            )
            .is_err());
        driver.cancel(tab.id);
        assert!(!driver.active(&tab));
        driver.forget(tab.id);
    }
    #[test]
    fn paste_order_and_over_limit_refusal() {
        let mut tab = new_tab(1, "foo\nfoo");
        let mut driver = MultiCursorDriver::default();
        let sel = driver
            .dispatch(
                &tab,
                (4, 7),
                MultiCommand::Previous,
                OccurrenceOptions::default(),
            )
            .unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![Event::Paste("x\r\ny".into())],
                ..Default::default()
            },
            |c| {
                driver
                    .intercept(c, &mut tab, sel, true, false)
                    .unwrap()
                    .unwrap();
            },
        );
        assert_eq!(tab.model.text, "x\ny");
        let mut tab = new_tab(2, "foo foo");
        let sel = driver
            .dispatch(
                &tab,
                (0, 3),
                MultiCommand::All,
                OccurrenceOptions::default(),
            )
            .unwrap();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![Event::Paste("z".repeat(VIRTUAL_THRESHOLD))],
                ..Default::default()
            },
            |c| {
                assert!(driver
                    .intercept(c, &mut tab, sel, true, false)
                    .unwrap()
                    .is_err());
                assert!(c.input(|i| i.events.is_empty()));
            },
        );
        assert_eq!(tab.model.text, "foo foo");
        assert!(!tab.model.doc.is_dirty());
    }
    #[test]
    fn galley_projection_uses_visible_secondary_ranges_and_caret() {
        let tab = new_tab(1, "foo\nfoo\nfoo");
        let set = SelectionSet::new(
            &tab.model.doc,
            vec![
                Selection::new(0, 3),
                Selection::new(4, 7),
                Selection::caret(11),
            ],
        )
        .unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                let galley = ui.painter().layout_no_wrap(
                    tab.model.text.clone(),
                    egui::FontId::monospace(14.0),
                    egui::Color32::WHITE,
                );
                let origin = egui::pos2(30.0, 40.0);
                let clip = egui::Rect::from_min_size(origin, egui::vec2(300.0, 300.0));
                let g = geometry(&tab.model, &set, &galley, origin, clip);
                assert_eq!(g.ranges.len(), 1);
                assert_eq!(g.carets.len(), 2);
                assert!(g.ranges[0].width() > 0.0);
                assert!(g.ranges[0].top() > origin.y);
            });
        });
    }
}
