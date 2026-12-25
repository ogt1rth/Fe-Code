//! Glue between the scalar-coordinate native editor and grouped, checked
//! byte-coordinate Fe Code actions. Normal text/paste/IME events still belong
//! to the existing widgets; intercept only one unequivocal generated pair action.
use super::model::Tab;
use eframe::egui::{self, Event, Key, Modifiers};
use fe_buffer::Document;
use fe_editing::{
    self, AutoCloseState, CommentOptions, IndentOptions, Language, Selection, SyntaxRegion,
};
use fe_syntax::Highlighter;
use std::collections::{BTreeMap, VecDeque};

const MAX_TABS: usize = 128;
const MAX_SELECTION_HISTORY: usize = 256;
pub enum EditCommand {
    Indent,
    Outdent,
    ToggleComment,
    MatchBracket,
    Undo,
    Redo,
}
#[derive(Clone, Copy)]
pub struct EditOptions {
    pub indent: IndentOptions,
    pub comment: CommentOptions,
    pub auto_close: bool,
    pub read_only: bool,
}
impl Default for EditOptions {
    fn default() -> Self {
        Self {
            indent: IndentOptions::default(),
            comment: CommentOptions::default(),
            auto_close: true,
            read_only: false,
        }
    }
}
#[derive(Clone, Copy)]
struct CaretHistory {
    before_rev: u64,
    after_rev: u64,
    before: (usize, usize),
    after: (usize, usize),
}
#[derive(Default)]
struct TabState {
    auto: AutoCloseState,
    carets: VecDeque<CaretHistory>,
}
impl TabState {
    fn record(
        &mut self,
        before_rev: u64,
        after_rev: u64,
        before: (usize, usize),
        after: (usize, usize),
    ) {
        if before_rev == after_rev {
            return;
        }
        if self.carets.len() >= MAX_SELECTION_HISTORY {
            self.carets.pop_front();
        }
        self.carets.push_back(CaretHistory {
            before_rev,
            after_rev,
            before,
            after,
        });
    }
}
#[derive(Default)]
pub struct EditDriver {
    tabs: BTreeMap<u64, TabState>,
    syntax: Highlighter,
}
fn state_for(tabs: &mut BTreeMap<u64, TabState>, id: u64) -> &mut TabState {
    if !tabs.contains_key(&id) && tabs.len() >= MAX_TABS {
        if let Some(old) = tabs.keys().next().copied() {
            tabs.remove(&old);
        }
    }
    tabs.entry(id).or_default()
}
fn language(tab: &Tab) -> Language {
    tab.path
        .as_ref()
        .map_or(Language::Plain, Language::from_path)
}
fn valid_scalar(doc: &Document, index: usize) -> usize {
    let index = index.min(doc.len_chars());
    if doc
        .char_to_byte(index)
        .ok()
        .and_then(|b| doc.byte_to_position(b).ok())
        .is_some()
    {
        index
    } else {
        index.saturating_sub(1)
    }
}
fn bounded_selection(doc: &Document, sel: (usize, usize)) -> (usize, usize) {
    (valid_scalar(doc, sel.0), valid_scalar(doc, sel.1))
}
fn mirror(tab: &mut Tab) {
    // Virtual editor owns only its viewport/rope; no large flattening here.
    tab.model.sync_small_mirror();
}
impl EditDriver {
    pub fn note_external(
        &mut self,
        id: u64,
        before_rev: u64,
        after_rev: u64,
        before: (usize, usize),
        after: (usize, usize),
    ) {
        if before_rev != after_rev {
            state_for(&mut self.tabs, id).record(before_rev, after_rev, before, after);
        }
    }

    /// Clear bookkeeping when a tab is permanently closed (optional; bounded
    /// fallback drops the oldest entries if many tabs are opened).
    pub fn forget(&mut self, tab_id: u64) {
        self.tabs.remove(&tab_id);
    }
    pub fn dispatch(
        &mut self,
        tab: &mut Tab,
        sel: (usize, usize),
        command: EditCommand,
        options: EditOptions,
    ) -> Result<(usize, usize), String> {
        let lang = language(tab);
        if options.read_only && !matches!(command, EditCommand::MatchBracket) {
            return Err("Editor is read-only".into());
        }
        let sel = bounded_selection(&tab.model.doc, sel);
        let selection =
            Selection::from_chars(&tab.model.doc, sel.0, sel.1).map_err(|e| e.to_string())?;
        let state = state_for(&mut self.tabs, tab.id);
        let before = tab.model.doc.revision();
        if matches!(command, EditCommand::Undo | EditCommand::Redo) {
            state.auto.clear();
            let redo = matches!(command, EditCommand::Redo);
            tab.model.history(redo);
            let after = tab.model.doc.revision();
            let history = state.carets.iter().rev().find(|h| {
                if redo {
                    h.before_rev == before && h.after_rev == after
                } else {
                    h.after_rev == before && h.before_rev == after
                }
            });
            let target = history.map_or(sel, |h| if redo { h.after } else { h.before });
            return Ok(bounded_selection(&tab.model.doc, target));
        }
        if matches!(command, EditCommand::MatchBracket) {
            return fe_editing::matching_bracket(
                &tab.model.doc,
                selection.cursor,
                lang,
                &mut self.syntax,
            )
            .map_err(|e| e.to_string())
            .and_then(|result| {
                if let Some(pair) = result {
                    let char = tab
                        .model
                        .doc
                        .byte_to_char(pair.target)
                        .map_err(|e| e.to_string())?;
                    Ok((char, char))
                } else {
                    Ok(sel)
                }
            });
        }
        let result = match command {
            EditCommand::Indent => {
                fe_editing::indent(&mut tab.model.doc, selection, options.indent)
            }
            EditCommand::Outdent => {
                fe_editing::outdent(&mut tab.model.doc, selection, options.indent)
            }
            EditCommand::ToggleComment => fe_editing::toggle_line_comment(
                &mut tab.model.doc,
                selection,
                lang,
                options.comment,
            ),
            _ => unreachable!("other commands handled above"),
        }
        .map_err(|e| e.to_string())?;
        let next = result
            .selection
            .to_chars(&tab.model.doc)
            .map_err(|e| e.to_string())?;
        state.auto.clear(); // line transactions are not typing
        if result.changed {
            state.record(before, tab.model.doc.revision(), sel, next);
            mirror(tab);
        }
        Ok(next)
    }

    /// Called once with current active editor focus, before the editor widget
    /// handles events. Never intercept a normal letter, unmatched backspace,
    /// paste/IME, or a multi-event batch; do not remove events on failure.
    pub fn intercept(
        &mut self,
        c: &egui::Context,
        tab: &mut Tab,
        sel: (usize, usize),
        editor_focused: bool,
        options: EditOptions,
    ) -> Option<(usize, usize)> {
        if !editor_focused || options.read_only || !options.auto_close {
            return None;
        }
        let lang = language(tab);
        let state = state_for(&mut self.tabs, tab.id);
        state.auto.observe(&tab.model.doc);
        if lang == Language::Plain {
            return None;
        }
        let (event_index, action) = c.input(|i| candidate(&i.events))?;
        let sel = bounded_selection(&tab.model.doc, sel);
        let selection = Selection::from_chars(&tab.model.doc, sel.0, sel.1).ok()?;
        let before = tab.model.doc.revision();
        let result = match action {
            Input::Type(ch) => {
                let region =
                    if matches!(ch, '(' | '[' | '{' | '\'' | '"' | '`') && selection.is_empty() {
                        fe_editing::syntax_region(
                            &tab.model.doc,
                            selection.cursor,
                            lang,
                            &mut self.syntax,
                        )
                    } else {
                        SyntaxRegion::Unknown
                    };
                if !state
                    .auto
                    .handles_character(&tab.model.doc, selection, lang, ch, region)
                    .ok()?
                {
                    return None;
                }
                state
                    .auto
                    .type_character(&mut tab.model.doc, selection, lang, ch, region)
                    .ok()?
            }
            Input::Backspace => {
                if !state
                    .auto
                    .handles_backspace(&tab.model.doc, selection)
                    .ok()?
                {
                    return None;
                }
                state.auto.backspace(&mut tab.model.doc, selection).ok()?
            }
        };
        let next = result.selection.to_chars(&tab.model.doc).ok()?;
        if result.changed {
            state.record(before, tab.model.doc.revision(), sel, next);
            mirror(tab);
        }
        // The frame's event list is frozen during this synchronous adapter call.
        // Only remove the single event actually handled above; physical key
        // companions to Text remain for inert native input handling.
        c.input_mut(|i| {
            if event_index < i.events.len() {
                i.events.remove(event_index);
            }
        });
        Some(next)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Input {
    Type(char),
    Backspace,
}
fn syntax_character(ch: char) -> bool {
    matches!(
        ch,
        '(' | ')' | '[' | ']' | '{' | '}' | '\'' | '"' | '`' | '<' | '>'
    )
}
fn character_key(key: Key) -> bool {
    matches!(
        key,
        Key::OpenBracket
            | Key::CloseBracket
            | Key::Quote
            | Key::Backtick
            | Key::Comma
            | Key::Period
            | Key::Num0
            | Key::Num1
            | Key::Num2
            | Key::Num3
            | Key::Num4
            | Key::Num5
            | Key::Num6
            | Key::Num7
            | Key::Num8
            | Key::Num9
    )
}
fn acceptable_modifiers(m: Modifiers) -> bool {
    !m.ctrl && !m.alt && !m.command && !m.mac_cmd
}
fn candidate(events: &[Event]) -> Option<(usize, Input)> {
    let mut text = None;
    let mut pressed = None;
    for (id, event) in events.iter().enumerate() {
        match event {
            Event::Text(s) => {
                if text.is_some() {
                    return None;
                }
                let mut chars = s.chars();
                let ch = chars.next().filter(|c| syntax_character(*c))?;
                if chars.next().is_some() {
                    return None;
                }
                text = Some((id, Input::Type(ch)));
            }
            Event::Key {
                pressed: true,
                key,
                modifiers,
                ..
            } => {
                if pressed.is_some() || !acceptable_modifiers(*modifiers) {
                    return None;
                }
                pressed = Some((id, *key, *modifiers));
            }
            Event::Ime(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_)
            | Event::PointerButton { pressed: true, .. } => return None,
            _ => {}
        }
    }
    match (text, pressed) {
        (Some(item), None) => Some(item),
        (Some(item), Some((_, key, _))) if character_key(key) => Some(item),
        (None, Some((id, Key::Backspace, m))) if !m.shift => Some((id, Input::Backspace)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn tab(id: u64, s: &str) -> Tab {
        Tab::from_opened(id, PathBuf::from("fixture.rs"), s.into()).unwrap()
    }
    #[test]
    fn candidate_declines_ambiguous_batches_and_ordinary_typing() {
        assert_eq!(candidate(&[Event::Text("a".into())]), None);
        assert_eq!(candidate(&[Event::Text("()".into())]), None);
        assert_eq!(candidate(&[Event::Paste("(".into())]), None);
        assert_eq!(
            candidate(&[Event::Text("(".into()), Event::Text(")".into())]),
            None
        );
        assert_eq!(
            candidate(&[Event::Text("(".into())]),
            Some((0, Input::Type('(')))
        );
    }
    #[test]
    fn dispatch_updates_real_mirror_and_per_tab_selection_history() {
        let mut driver = EditDriver::default();
        let mut t = tab(1, "a\nb");
        let mut other = tab(2, "x");
        let opts = EditOptions::default();
        let sel = driver
            .dispatch(&mut t, (0, 3), EditCommand::ToggleComment, opts)
            .unwrap();
        assert_eq!(t.model.text, "// a\n// b");
        assert_eq!(t.model.doc.to_string(), t.model.text);
        driver
            .dispatch(&mut other, (1, 1), EditCommand::Indent, opts)
            .unwrap();
        let undo = driver
            .dispatch(&mut t, sel, EditCommand::Undo, opts)
            .unwrap();
        assert_eq!(undo, (0, 3));
        assert_eq!(t.model.text, "a\nb");
        assert!(!t.model.doc.is_dirty());
        let redo = driver
            .dispatch(&mut t, undo, EditCommand::Redo, opts)
            .unwrap();
        assert_eq!(redo, sel);
        assert_eq!(other.model.text, "    x");
        driver.forget(2);
    }
    #[test]
    fn read_only_dispatch_cannot_change_model() {
        let mut driver = EditDriver::default();
        let mut t = tab(7, "a");
        assert!(driver
            .dispatch(
                &mut t,
                (0, 0),
                EditCommand::Indent,
                EditOptions {
                    read_only: true,
                    ..EditOptions::default()
                }
            )
            .is_err());
        assert_eq!(t.model.text, "a");
        assert!(!t.model.doc.is_dirty());
    }
}
