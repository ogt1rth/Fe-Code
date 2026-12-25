//! Logical line-ending and grapheme-boundary adapter for the small egui editor.
//! Ordinary native typing remains unchanged. Intercept simple horizontal or
//! deletion keys only when native scalar stepping would split a visible cluster
//! or mishandle a physical line ending.
//!
//! Source behavior: pinned Code OSS TextModel._validatePosition
//! (src/vs/editor/common/model/textModel.ts) clamps to logical line columns;
//! PieceTreeTextBuffer.applyEdits (src/vs/editor/common/model/pieceTreeTextBuffer/
//! pieceTreeTextBuffer.ts) normalizes new input separators to model EOL.
//! Original implementation in Rust, upstream MIT license in docs/parity.
use super::model::Tab;
use eframe::egui::{self, Event, Key, Modifiers};
use fe_buffer::Document;
use std::ops::Range;
#[cfg(test)]
use std::borrow::Cow;

// The same new-input policy also serves the virtual editor and IME.
pub use fe_buffer::normalize_insert;

/// Only the boundary between CR and LF is an invalid logical caret.
fn inside_crlf(text: &str, at: usize) -> bool {
    at > 0 && at < text.len() && text.as_bytes()[at - 1] == b'\r' && text.as_bytes()[at] == b'\n'
}

/// Safe fallback for the widget's own proposed mutation ranges. A rejected
/// range must roll back the widget transaction, not be silently expanded
/// behind egui's already calculated post-edit caret.
pub fn is_valid_mutation_range(text: &str, range: &Range<usize>) -> bool {
    snap_mutation_range(text, range.clone()).as_ref() == Some(range)
}

/// Explicit caller-selected normalization of a byte range. A collapsed
/// interior caret snaps before CRLF; a nonempty selection includes the
/// entire separator on either partially selected boundary. Do not substitute
/// this behind the text widget's back after it has computed a new cursor.
pub fn snap_mutation_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    if range.start > range.end
        || range.end > text.len()
        || !text.is_char_boundary(range.start)
        || !text.is_char_boundary(range.end)
    {
        return None;
    }
    if range.is_empty() {
        let at = range.start - usize::from(inside_crlf(text, range.start));
        return Some(at..at);
    }
    Some(
        range.start - usize::from(inside_crlf(text, range.start))
            ..range.end + usize::from(inside_crlf(text, range.end)),
    )
}

/// Check a logical position in the rope using only a two-byte probe, rather
/// than rescanning a whole long line or flattening the document.
fn doc_inside_crlf(doc: &Document, scalar: usize) -> bool {
    let Ok(byte) = doc.char_to_byte(scalar) else {
        return false;
    };
    if byte == 0 || byte >= doc.len_bytes() {
        return false;
    }
    doc.text_in_bytes(byte - 1..byte + 1)
        .is_ok_and(|pair| pair == "\r\n")
}

fn snap_endpoints(
    selection: (usize, usize),
    max: usize,
    interior: impl Fn(usize) -> bool,
) -> (usize, usize) {
    let (a, b) = (selection.0.min(max), selection.1.min(max));
    if a == b {
        let at = a - usize::from(interior(a));
        return (at, at);
    }
    let (lo, hi) = (a.min(b), a.max(b));
    let lo = lo - usize::from(interior(lo));
    let hi = hi + usize::from(interior(hi));
    if a <= b {
        (lo, hi)
    } else {
        (hi, lo)
    }
}

/// Logical selection normalization, preserving anchor/head direction and
/// treating CRLF as a single separator. Use before storing widget selection.
pub fn snap_selection(doc: &Document, selection: (usize, usize)) -> (usize, usize) {
    snap_endpoints(selection, doc.len_chars(), |scalar| {
        doc_inside_crlf(doc, scalar)
    })
}

/// Equivalent for the current bounded small mirror, avoiding allocation for
/// the two-byte lookahead on repeated paints. If length is stale, use rope.
pub fn snap_selection_with_mirror(
    doc: &Document,
    text: &str,
    selection: (usize, usize),
) -> (usize, usize) {
    if text.len() != doc.len_bytes() {
        return snap_selection(doc, selection);
    }
    snap_endpoints(selection, doc.len_chars(), |scalar| {
        doc.char_to_byte(scalar)
            .is_ok_and(|byte| inside_crlf(text, byte))
    })
}

/// A CRLF or standalone CR immediately before the caret, or containing a
/// stale interior caret. LF-only transitions do not need this adapter.
fn ending_left(text: &str, at: usize) -> Option<Range<usize>> {
    let b = text.as_bytes();
    if inside_crlf(text, at) {
        Some(at - 1..at + 1)
    } else if at >= 2 && b.get(at - 2..at) == Some(&b"\r\n"[..]) {
        Some(at - 2..at)
    } else if at >= 1 && b.get(at - 1) == Some(&b'\r') {
        Some(at - 1..at)
    } else {
        None
    }
}

/// A CRLF or standalone CR immediately after, or containing the caret.
fn ending_right(text: &str, at: usize) -> Option<Range<usize>> {
    let b = text.as_bytes();
    if inside_crlf(text, at) {
        Some(at - 1..at + 1)
    } else if b.get(at) == Some(&b'\r') {
        let len = if b.get(at + 1) == Some(&b'\n') { 2 } else { 1 };
        Some(at..at + len)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundaryKey {
    Left { extend: bool },
    Right { extend: bool },
    Backspace,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum BoundaryPlan {
    Move((usize, usize)),
    Delete(Range<usize>),
}

fn plan(
    doc: &Document,
    text: &str,
    selection: (usize, usize),
    key: BoundaryKey,
) -> Option<BoundaryPlan> {
    if text.len() != doc.len_bytes() {
        return None;
    }
    let (a, h) = (
        selection.0.min(doc.len_chars()),
        selection.1.min(doc.len_chars()),
    );
    let anchor_byte = doc.char_to_byte(a).ok()?;
    let head_byte = doc.char_to_byte(h).ok()?;
    if !text.is_char_boundary(anchor_byte) || !text.is_char_boundary(head_byte) {
        return None;
    }
    // Two ASCII neighbors on either side rule out a multi-scalar cluster
    // touching this caret (except CRLF, handled separately below). Keep the
    // common native ASCII keystroke off the rope segmentation path.
    let plain_neighborhood = text.as_bytes()
        [head_byte.saturating_sub(2)..head_byte.saturating_add(2).min(text.len())]
        .is_ascii();
    let invalid_anchor = inside_crlf(text, anchor_byte);
    let invalid_head = inside_crlf(text, head_byte);
    let invalid = invalid_anchor || invalid_head;
    let snapped = snap_selection_with_mirror(doc, text, (a, h));
    match key {
        BoundaryKey::Left { extend } | BoundaryKey::Right { extend } => {
            let left = matches!(key, BoundaryKey::Left { .. });
            // A normal non-extending move of a valid selection may remain
            // native: its collapsing endpoint is already a logical caret.
            if a != h && !extend {
                if !invalid {
                    return None;
                }
                let target = if left {
                    snapped.0.min(snapped.1)
                } else {
                    snapped.0.max(snapped.1)
                };
                return Some(BoundaryPlan::Move((target, target)));
            }

            let ending = if left {
                ending_left(text, head_byte)
            } else {
                ending_right(text, head_byte)
            };
            let target = if let Some(span) = ending {
                let byte = if left { span.start } else { span.end };
                doc.byte_to_char(byte).ok()?
            } else {
                if !invalid && plain_neighborhood {
                    return None;
                }
                let target = if left {
                    doc.previous_grapheme(h).ok()?
                } else {
                    doc.next_grapheme(h).ok()?
                };
                let ordinary = if left {
                    h.saturating_sub(1)
                } else {
                    h.saturating_add(1).min(doc.len_chars())
                };
                // A scalar step is fine; leave ordinary native behavior
                // (including platform-specific key processing) intact.
                if !invalid && target == ordinary {
                    return None;
                }
                target
            };
            Some(BoundaryPlan::Move(if extend {
                (snapped.0, target)
            } else {
                (target, target)
            }))
        }
        BoundaryKey::Backspace | BoundaryKey::Delete => {
            if a != h {
                if !invalid {
                    return None; // Native deletion of a valid selection.
                }
                let start = doc.char_to_byte(snapped.0.min(snapped.1)).ok()?;
                let end = doc.char_to_byte(snapped.0.max(snapped.1)).ok()?;
                return Some(BoundaryPlan::Delete(start..end));
            }
            let range = if matches!(key, BoundaryKey::Backspace) {
                ending_left(text, head_byte)
            } else {
                ending_right(text, head_byte)
            };
            if let Some(range) = range {
                return Some(BoundaryPlan::Delete(range));
            }
            if plain_neighborhood {
                return None;
            }
            let (lo, hi) = if matches!(key, BoundaryKey::Backspace) && h > 0 {
                let lo = doc.previous_grapheme(h).ok()?;
                (lo, doc.next_grapheme(lo).ok()?)
            } else if matches!(key, BoundaryKey::Delete) && h < doc.len_chars() {
                let hi = doc.next_grapheme(h).ok()?;
                (doc.previous_grapheme(hi).ok()?, hi)
            } else {
                return None;
            };
            if hi - lo <= 1 {
                return None;
            }
            Some(BoundaryPlan::Delete(
                doc.char_to_byte(lo).ok()?..doc.char_to_byte(hi).ok()?,
            ))
        }
    }
}

fn binding(key: Key, modifiers: Modifiers) -> Option<BoundaryKey> {
    // Modified word/home/end motions belong to the shared navigation layer.
    if modifiers.alt || modifiers.ctrl || modifiers.command || modifiers.mac_cmd {
        return None;
    }
    match key {
        Key::ArrowLeft => Some(BoundaryKey::Left {
            extend: modifiers.shift,
        }),
        Key::ArrowRight => Some(BoundaryKey::Right {
            extend: modifiers.shift,
        }),
        Key::Backspace => Some(BoundaryKey::Backspace),
        Key::Delete => Some(BoundaryKey::Delete),
        _ => None,
    }
}

fn candidate(events: &[Event]) -> Option<(usize, BoundaryKey)> {
    let mut found = None;
    for (index, event) in events.iter().enumerate() {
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
                found = Some((index, binding(*key, *modifiers)?));
            }
            // IME, text/paste and mixed pointer batches must remain with the
            // owning input/session. Do not remove an IME/clipboard event.
            Event::Ime(_)
            | Event::Text(_)
            | Event::Paste(_)
            | Event::Cut
            | Event::Copy
            | Event::PointerButton { pressed: true, .. } => return None,
            _ => {}
        }
    }
    found
}

fn apply(tab: &mut Tab, action: BoundaryPlan, read_only: bool) -> Result<(usize, usize), String> {
    match action {
        BoundaryPlan::Move(selection) => Ok(selection),
        BoundaryPlan::Delete(range) => {
            if read_only {
                return Err("Editor is read-only.".into());
            }
            if !is_valid_mutation_range(&tab.model.text, &range) {
                return Err("Could not map edit to a logical line-ending boundary.".into());
            }
            let caret = tab
                .model
                .doc
                .byte_to_char(range.start)
                .map_err(|e| e.to_string())?;
            tab.model
                .doc
                .replace_bytes(range, "")
                .map_err(|e| e.to_string())?;
            tab.model.sync_small_mirror();
            Ok((caret, caret))
        }
    }
}

/// Call once for the focused small editor after multi-cursor interception
/// and before general navigation/egui. A Some result consumes only the
/// supported key; a None leaves the exact event batch untouched. Caller must
/// skip custom interception during an active native composition and record
/// external selection history when a successful mutation changed revision.
pub fn intercept(
    c: &egui::Context,
    tab: &mut Tab,
    selection: (usize, usize),
    editor_focused: bool,
    read_only: bool,
) -> Option<Result<(usize, usize), String>> {
    if !editor_focused || tab.model.is_virtualized() {
        return None;
    }
    let (index, key) = c.input(|input| candidate(&input.events))?;
    let action = plan(&tab.model.doc, &tab.model.text, selection, key)?;
    let result = apply(tab, action, read_only);
    c.input_mut(|input| {
        if index < input.events.len() {
            input.events.remove(index);
        }
    });
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_only_newline_sequences_does_not_touch_unicode_or_existing_text() {
        assert!(matches!(
            normalize_insert("é🐈text", "\r\n"),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            normalize_insert("a\r\nb\r\n", "\r\n"),
            Cow::Borrowed(_)
        ));
        assert!(matches!(normalize_insert("a\nb\n", "\n"), Cow::Borrowed(_)));
        assert_eq!(normalize_insert("é\n🐈\rZ\r\n", "\r\n"), "é\r\n🐈\r\nZ\r\n");
        assert_eq!(normalize_insert("é\r\n🐈\rZ\n", "\n"), "é\n🐈\nZ\n");
        assert_eq!(normalize_insert("a\r\nb\n", "\r"), "a\rb\r");
        assert!(matches!(
            normalize_insert("a\r\n", "invalid"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn mutation_and_selection_snapping_is_utf8_safe_and_keeps_direction() {
        let text = "é\r\n🦀\rfoo";
        let doc = Document::from(text);
        // byte 3/scalar 2 is the sole invalid logical boundary in CRLF.
        assert!(!is_valid_mutation_range(text, &(3..3)));
        assert!(!is_valid_mutation_range(text, &(2..3)));
        assert!(!is_valid_mutation_range(text, &(3..4)));
        assert!(is_valid_mutation_range(text, &(2..4)));
        assert!(!is_valid_mutation_range(text, &(1..2)));
        assert!(snap_mutation_range(text, 1..2).is_none());
        assert!(snap_mutation_range(text, 0..100).is_none());
        assert_eq!(snap_mutation_range(text, 3..3), Some(2..2));
        assert_eq!(snap_mutation_range(text, 0..3), Some(0..4));
        assert_eq!(snap_mutation_range(text, 3..8), Some(2..8));
        assert_eq!(snap_selection(&doc, (2, 2)), (1, 1));
        assert_eq!(snap_selection(&doc, (0, 2)), (0, 3));
        assert_eq!(snap_selection(&doc, (4, 2)), (4, 1));
        assert_eq!(snap_selection_with_mirror(&doc, text, (2, 4)), (1, 4));
    }

    fn tab(text: &str) -> Tab {
        let mut tab = Tab::new(1);
        tab.model = super::super::model::Model::new(text.into());
        tab
    }

    #[test]
    fn plain_and_shift_left_right_skip_crlf_and_bare_cr_only_when_crossing() {
        let tab = tab("a\r\nb\rc\nd");
        let doc = &tab.model.doc;
        let text = &tab.model.text;
        let left = |extend| BoundaryKey::Left { extend };
        let right = |extend| BoundaryKey::Right { extend };
        assert_eq!(
            plan(doc, text, (1, 1), right(false)),
            Some(BoundaryPlan::Move((3, 3)))
        );
        assert_eq!(
            plan(doc, text, (3, 3), left(false)),
            Some(BoundaryPlan::Move((1, 1)))
        );
        assert_eq!(
            plan(doc, text, (1, 1), right(true)),
            Some(BoundaryPlan::Move((1, 3)))
        );
        assert_eq!(
            plan(doc, text, (3, 3), left(true)),
            Some(BoundaryPlan::Move((3, 1)))
        );
        // Residual interior caret never remains inside the pair.
        assert_eq!(
            plan(doc, text, (2, 2), left(false)),
            Some(BoundaryPlan::Move((1, 1)))
        );
        assert_eq!(
            plan(doc, text, (2, 2), right(false)),
            Some(BoundaryPlan::Move((3, 3)))
        );
        assert_eq!(
            plan(doc, text, (4, 4), right(false)),
            Some(BoundaryPlan::Move((5, 5)))
        );
        assert_eq!(
            plan(doc, text, (5, 5), left(false)),
            Some(BoundaryPlan::Move((4, 4)))
        );
        assert_eq!(
            plan(doc, text, (4, 4), right(true)),
            Some(BoundaryPlan::Move((4, 5)))
        );
        assert_eq!(plan(doc, text, (0, 0), right(false)), None);
        assert_eq!(plan(doc, text, (6, 6), right(false)), None); // ordinary LF
        assert_eq!(plan(doc, text, (0, 3), right(false)), None); // valid selection
    }

    #[test]
    fn delete_crosses_whole_separator_with_one_undo_and_respects_read_only() {
        for (text, selection, key, expected) in [
            ("a\r\nb", (3, 3), BoundaryKey::Backspace, "ab"),
            ("a\r\nb", (1, 1), BoundaryKey::Delete, "ab"),
            ("a\r\nb", (2, 2), BoundaryKey::Backspace, "ab"),
            ("a\r\nb", (2, 2), BoundaryKey::Delete, "ab"),
            ("a\rb", (2, 2), BoundaryKey::Backspace, "ab"),
            ("a\rb", (1, 1), BoundaryKey::Delete, "ab"),
            ("a\r\nb", (0, 2), BoundaryKey::Delete, "b"),
            ("a\r\nb", (4, 2), BoundaryKey::Backspace, "a"),
        ] {
            let mut tab = tab(text);
            let action = plan(&tab.model.doc, &tab.model.text, selection, key).unwrap();
            assert!(apply(&mut tab, action.clone(), true).is_err());
            assert_eq!(tab.model.doc.to_string(), text);
            let revision = tab.model.doc.revision();
            let selected = apply(&mut tab, action, false).unwrap();
            assert_eq!(selected.0, selected.1);
            assert_eq!(tab.model.doc.to_string(), expected);
            assert_eq!(tab.model.text, expected);
            assert_eq!(tab.model.doc.last_edit().unwrap().before_revision, revision);
            tab.model.history(false);
            assert_eq!(tab.model.text, text);
            assert_eq!(tab.model.doc.revision(), revision);
            tab.model.history(true);
            assert_eq!(tab.model.text, expected);
        }
        let doc = Document::from("a\nb");
        assert_eq!(plan(&doc, "a\nb", (1, 1), BoundaryKey::Delete), None);
        assert_eq!(plan(&doc, "a\nb", (2, 2), BoundaryKey::Backspace), None);
    }

    fn event(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn real_small_editor_hook_moves_and_deletes_clusters_but_leaves_ime_and_modified_keys() {
        let mut tab = tab("a👩🏽‍💻e\u{301}🇮🇳b");
        let ctx = egui::Context::default();
        let mut run = |selection, events, read_only| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut response = None;
            let _ = ctx.run(input, |c| {
                response = Some((
                    intercept(c, &mut tab, selection, true, read_only),
                    c.input(|i| i.events.len()),
                ));
            });
            response.expect("egui ran")
        };
        assert_eq!(
            run((1, 1), vec![event(Key::ArrowRight, Modifiers::SHIFT)], false),
            (Some(Ok((1, 5))), 0)
        );
        assert_eq!(
            run((5, 5), vec![event(Key::ArrowLeft, Modifiers::NONE)], false),
            (Some(Ok((1, 1))), 0)
        );
        assert_eq!(
            run((2, 2), vec![event(Key::Delete, Modifiers::NONE)], true),
            (Some(Err("Editor is read-only.".into())), 0)
        );
        assert_eq!(
            run((2, 2), vec![event(Key::Delete, Modifiers::ALT)], false),
            (None, 1)
        );
        assert_eq!(
            run(
                (2, 2),
                vec![Event::Ime(egui::ImeEvent::Enabled), event(Key::Backspace, Modifiers::NONE)],
                false,
            ),
            (None, 2)
        );
        assert_eq!(
            run((2, 2), vec![event(Key::Backspace, Modifiers::NONE)], false),
            (Some(Ok((1, 1))), 0)
        );
        assert_eq!(tab.model.text, "ae\u{301}🇮🇳b");
        assert_eq!(tab.model.doc.to_string(), tab.model.text);
        tab.model.history(false);
        assert_eq!(tab.model.text, "a👩🏽‍💻e\u{301}🇮🇳b");
        assert!(!tab.model.doc.can_undo());
    }

    #[test]
    fn declines_ime_paste_and_ambiguous_native_batches() {
        let k = event(Key::ArrowRight, Modifiers::SHIFT);
        assert_eq!(
            candidate(std::slice::from_ref(&k)),
            Some((0, BoundaryKey::Right { extend: true }))
        );
        assert_eq!(
            candidate(&[event(Key::Backspace, Modifiers::SHIFT)]),
            Some((0, BoundaryKey::Backspace))
        );
        assert!(candidate(&[k.clone(), Event::Paste("x".into())]).is_none());
        assert!(candidate(&[k.clone(), Event::Ime(egui::ImeEvent::Enabled)]).is_none());
        assert!(candidate(&[k.clone(), Event::Text("x".into())]).is_none());
        assert!(candidate(&[k.clone(), event(Key::ArrowLeft, Modifiers::NONE)]).is_none());
        assert!(candidate(&[event(Key::ArrowLeft, Modifiers::ALT)]).is_none());
        assert!(candidate(&[event(Key::Enter, Modifiers::NONE)]).is_none());
    }

    #[test]
    fn focused_intercept_consumes_only_boundary_key_and_leaves_ordinary_events() {
        let ctx = egui::Context::default();
        let mut tab = tab("a\r\nb");
        let input = egui::RawInput {
            events: vec![event(Key::Delete, Modifiers::NONE)],
            ..Default::default()
        };
        let _ = ctx.run(input, |c| {
            assert!(intercept(c, &mut tab, (1, 1), false, false).is_none());
            assert_eq!(c.input(|i| i.events.len()), 1);
            assert_eq!(
                intercept(c, &mut tab, (1, 1), true, false),
                Some(Ok((1, 1)))
            );
            assert!(c.input(|i| i.events.is_empty()));
        });
        assert_eq!(tab.model.text, "ab");
        let input = egui::RawInput {
            events: vec![event(Key::ArrowRight, Modifiers::NONE)],
            ..Default::default()
        };
        let _ = ctx.run(input, |c| {
            assert!(intercept(c, &mut tab, (0, 0), true, false).is_none());
            assert_eq!(c.input(|i| i.events.len()), 1);
        });
    }
}
