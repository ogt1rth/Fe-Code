//! Shared source-derived native editor word and logical-line key dispatch.
//! Only runs for an explicitly focused editor, never global or other inputs.
use super::model::Tab;
use eframe::egui::{self, Event, Key, Modifiers};
use fe_navigation::{self as nav, Direction, Move, Options, Selection, WordMode};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Move(Move, bool),
    Delete(Direction, WordMode),
}
fn binding(key: Key, m: Modifiers, mac: bool) -> Option<Command> {
    let no_mod = !m.alt && !m.ctrl && !m.command && !m.mac_cmd;
    let word = if mac {
        m.alt && !m.ctrl && !m.command && !m.mac_cmd
    } else {
        (m.ctrl || m.command) && !m.alt && !m.mac_cmd
    };
    let command = if mac {
        (m.mac_cmd || m.command) && !m.ctrl && !m.alt
    } else {
        word
    };
    let direction = match key {
        Key::ArrowLeft | Key::Backspace => Direction::Left,
        Key::ArrowRight | Key::Delete => Direction::Right,
        _ => Direction::Left,
    };
    if word {
        match key {
            Key::ArrowLeft => {
                return Some(Command::Move(
                    Move::Word(direction, WordMode::StartFast),
                    m.shift,
                ))
            }
            Key::ArrowRight => {
                return Some(Command::Move(Move::Word(direction, WordMode::End), m.shift))
            }
            Key::Backspace if !m.shift => return Some(Command::Delete(direction, WordMode::Start)),
            Key::Delete if !m.shift => return Some(Command::Delete(direction, WordMode::End)),
            _ => {}
        }
    }
    let motion = match key {
        Key::Home if no_mod => Move::Home,
        Key::End if no_mod => Move::LineEnd,
        Key::ArrowLeft if mac && command => Move::Home,
        Key::ArrowRight if mac && command => Move::LineEnd,
        Key::ArrowUp if mac && command => Move::DocumentStart,
        Key::ArrowDown if mac && command => Move::DocumentEnd,
        Key::Home if !mac && command => Move::DocumentStart,
        Key::End if !mac && command => Move::DocumentEnd,
        _ => return None,
    };
    Some(Command::Move(motion, m.shift))
}
fn candidate(events: &[Event], mac: bool) -> Option<(usize, Command)> {
    let mut found = None;
    for (i, event) in events.iter().enumerate() {
        match event {
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if found.is_some() {
                    return None;
                }
                found = Some((i, binding(*key, *modifiers, mac)?));
            }
            Event::PointerButton { pressed: true, .. }
            | Event::Text(_)
            | Event::Ime(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_) => return None,
            _ => {}
        }
    }
    found
}
fn scalar(doc: &fe_buffer::Document, index: usize) -> usize {
    let n = index.min(doc.len_chars());
    // Native contiguous widgets may leave an endpoint between CR and LF.
    // Snap that invalid logical caret to the preceding EOL boundary.
    if doc
        .char_to_byte(n)
        .ok()
        .and_then(|b| doc.byte_to_position(b).ok())
        .is_some()
    {
        n
    } else {
        n.saturating_sub(1)
    }
}
fn apply(
    tab: &mut Tab,
    sel: (usize, usize),
    command: Command,
    read_only: bool,
) -> Result<(usize, usize), String> {
    let old_rev = tab.model.doc.revision();
    let selection = Selection::from_chars(
        &tab.model.doc,
        scalar(&tab.model.doc, sel.0),
        scalar(&tab.model.doc, sel.1),
    )
    .map_err(|e| e.to_string())?;
    let updated = match command {
        Command::Move(m, extend) => {
            nav::move_selection(&tab.model.doc, selection, m, extend, Options::default())
        }
        Command::Delete(direction, mode) => {
            if read_only {
                return Err("Editor is read-only.".into());
            }
            nav::delete_word(
                &mut tab.model.doc,
                selection,
                direction,
                mode,
                true,
                Options::default(),
            )
        }
    }
    .map_err(|e| e.to_string())?;
    if tab.model.doc.revision() != old_rev {
        tab.model.sync_small_mirror();
    }
    updated.to_chars(&tab.model.doc).map_err(|e| e.to_string())
}
/// Call after multi-cursor interception/cancellation and before widget input.
/// A Some result (including a bound/read-only error) consumes exactly the
/// supported key event, preventing duplicate native editing. A None leaves the
/// original event list intact. Main sets scalar endpoints in either viewport.
pub fn intercept(
    c: &egui::Context,
    tab: &mut Tab,
    sel: (usize, usize),
    editor_focused: bool,
    read_only: bool,
) -> Option<Result<(usize, usize), String>> {
    if !editor_focused {
        return None;
    }
    let (index, command) = c.input(|i| candidate(&i.events, cfg!(target_os = "macos")))?;
    let result = apply(tab, sel, command, read_only);
    c.input_mut(|i| {
        if index < i.events.len() {
            i.events.remove(index);
        }
    });
    Some(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    fn tab(value: &str) -> Tab {
        Tab::from_opened(1, std::path::PathBuf::from("fixture.txt"), value.into()).unwrap()
    }
    #[test]
    fn exact_source_platform_bindings_and_shift_anchor() {
        for (mac, m) in [(true, Modifiers::ALT), (false, Modifiers::CTRL)] {
            assert_eq!(
                binding(Key::ArrowLeft, m, mac),
                Some(Command::Move(
                    Move::Word(Direction::Left, WordMode::StartFast),
                    false
                ))
            );
            assert_eq!(
                binding(Key::ArrowRight, m | Modifiers::SHIFT, mac),
                Some(Command::Move(
                    Move::Word(Direction::Right, WordMode::End),
                    true
                ))
            );
            assert_eq!(
                binding(Key::Backspace, m, mac),
                Some(Command::Delete(Direction::Left, WordMode::Start))
            );
            assert_eq!(
                binding(Key::Delete, m, mac),
                Some(Command::Delete(Direction::Right, WordMode::End))
            );
        }
        assert_eq!(
            binding(Key::ArrowLeft, Modifiers::MAC_CMD, true),
            Some(Command::Move(Move::Home, false))
        );
        assert_eq!(
            binding(Key::ArrowDown, Modifiers::MAC_CMD | Modifiers::SHIFT, true),
            Some(Command::Move(Move::DocumentEnd, true))
        );
        assert_eq!(
            binding(Key::Home, Modifiers::CTRL, false),
            Some(Command::Move(Move::DocumentStart, false))
        );
        assert_eq!(binding(Key::ArrowLeft, Modifiers::CTRL, true), None);
        assert_eq!(binding(Key::ArrowRight, Modifiers::ALT, false), None);
        assert_eq!(
            binding(Key::Backspace, Modifiers::SHIFT | Modifiers::ALT, true),
            None
        );
    }
    #[test]
    fn decline_mixed_input_and_ordinary_keys() {
        assert!(candidate(&[key(Key::ArrowLeft, Modifiers::NONE)], true).is_none());
        assert!(candidate(
            &[key(Key::ArrowLeft, Modifiers::ALT), Event::Text("x".into())],
            true
        )
        .is_none());
        assert!(candidate(
            &[
                key(Key::ArrowLeft, Modifiers::ALT),
                key(Key::ArrowRight, Modifiers::ALT)
            ],
            true
        )
        .is_none());
    }
    #[test]
    fn actual_small_model_word_delete_single_undo_and_readonly() {
        let mut t = tab("console.log");
        let s = apply(
            &mut t,
            (7, 7),
            Command::Move(Move::Word(Direction::Right, WordMode::End), true),
            false,
        )
        .unwrap();
        assert_eq!(s, (7, 11));
        assert!(apply(
            &mut t,
            s,
            Command::Delete(Direction::Left, WordMode::Start),
            true
        )
        .is_err());
        assert_eq!(t.model.text, "console.log");
        let s = apply(
            &mut t,
            s,
            Command::Delete(Direction::Left, WordMode::Start),
            false,
        )
        .unwrap();
        assert_eq!(s, (7, 7));
        assert_eq!(t.model.text, "console");
        t.model.history(false);
        assert_eq!(t.model.text, "console.log");
        assert!(!t.model.doc.is_dirty());
    }
    #[test]
    fn virtual_model_moves_without_materializing_text() {
        let mut t = tab(&format!(
            "abc def\n{}",
            "x".repeat(super::super::model::VIRTUAL_THRESHOLD)
        ));
        assert!(t.viewport.is_some());
        assert!(t.model.text.is_empty());
        let s = apply(
            &mut t,
            (0, 0),
            Command::Move(Move::Word(Direction::Right, WordMode::End), false),
            false,
        )
        .unwrap();
        assert_eq!(s, (3, 3));
        assert!(t.model.text.is_empty());
        assert!(!t.model.doc.is_dirty());
        apply(
            &mut t,
            s,
            Command::Delete(Direction::Left, WordMode::Start),
            false,
        )
        .unwrap();
        assert!(t.model.text.is_empty());
        assert!(t.model.doc.is_dirty());
        assert_eq!(t.model.doc.text_in_bytes(0..4).unwrap(), " def");
    }
    #[test]
    fn focus_gate_and_event_consumption() {
        let mut t = tab("foo bar");
        let ctx = egui::Context::default();
        let modifier = if cfg!(target_os = "macos") {
            Modifiers::ALT
        } else {
            Modifiers::CTRL
        };
        let _ = ctx.run(
            egui::RawInput {
                events: vec![key(Key::ArrowRight, modifier)],
                ..Default::default()
            },
            |c| {
                assert!(intercept(c, &mut t, (0, 0), false, false).is_none());
                assert_eq!(c.input(|i| i.events.len()), 1);
                assert_eq!(
                    intercept(c, &mut t, (0, 0), true, false).unwrap().unwrap(),
                    (3, 3)
                );
                assert!(c.input(|i| i.events.is_empty()));
            },
        );
    }
}
