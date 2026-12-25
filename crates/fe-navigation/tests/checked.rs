use fe_buffer::{Document, EditError};
use fe_navigation::{
    delete_word, move_selection,
    Direction::{Left, Right},
    Error, Move, Options, Selection as S,
    WordMode::{End, Start, StartFast},
    MAX_SCAN_SCALARS,
};
#[test]
fn smart_home_toggles_and_shift_keeps_anchor() {
    let doc = Document::from("    \tword\r\n   next");
    for (start, extend, first, second) in [
        (7, false, S::caret(5), S::caret(0)),
        (1, false, S::caret(5), S::caret(0)),
        (7, true, S::new(7, 5), S::new(7, 0)),
    ] {
        let moved = move_selection(
            &doc,
            S::caret(start),
            Move::Home,
            extend,
            Options::default(),
        )
        .unwrap();
        assert_eq!(moved, first);
        assert_eq!(
            move_selection(&doc, moved, Move::Home, extend, Options::default()).unwrap(),
            second
        );
    }
    let s = move_selection(
        &doc,
        S::new(0, doc.len_bytes()),
        Move::Home,
        true,
        Options::default(),
    )
    .unwrap();
    assert_eq!(s, S::new(0, 14));
}
#[test]
fn crlf_and_utf8_positions_strict_and_cross_line_delete() {
    let mut doc = Document::from("😀\r\n  é");
    assert_eq!(
        move_selection(
            &doc,
            S::caret(0),
            Move::Word(Right, End),
            false,
            Options::default()
        )
        .unwrap(),
        S::caret(4)
    );
    assert!(matches!(
        move_selection(&doc, S::caret(5), Move::Home, false, Options::default()),
        Err(Error::Buffer(EditError::InsideLineEnding))
    ));
    assert!(matches!(
        move_selection(&doc, S::caret(1), Move::Home, false, Options::default()),
        Err(Error::Buffer(EditError::InsideCodepoint))
    ));
    delete_word(&mut doc, S::caret(4), Right, End, true, Options::default()).unwrap();
    assert_eq!(doc.to_string(), "😀é");
    assert!(doc.undo());
    assert_eq!(doc.to_string(), "😀\r\n  é");
    delete_word(&mut doc, S::caret(6), Left, Start, true, Options::default()).unwrap();
    assert_eq!(doc.to_string(), "😀  é");
}
#[test]
fn huge_line_local_navigation_and_bounded_long_word_refusal() {
    let mut text = "x ".repeat(MAX_SCAN_SCALARS * 3);
    let p = text.len() / 2;
    text.replace_range(p..p + 4, "abc ");
    let doc = Document::from(text);
    // Match a local word without materializing the entire giant logical line.
    assert_eq!(
        move_selection(
            &doc,
            S::caret(p),
            Move::Word(Right, End),
            false,
            Options::default()
        )
        .unwrap(),
        S::caret(p + 3)
    );
    let doc = Document::from("x".repeat(MAX_SCAN_SCALARS * 4));
    assert!(matches!(
        move_selection(
            &doc,
            S::caret(MAX_SCAN_SCALARS * 2),
            Move::Word(Left, StartFast),
            false,
            Options::default()
        ),
        Err(Error::ScanLimit)
    ));
    assert_eq!(
        move_selection(&doc, S::caret(0), Move::LineEnd, false, Options::default()).unwrap(),
        S::caret(doc.len_bytes())
    );
}
#[test]
fn word_separator_fast_left_disabled_in_multi_context() {
    let doc = Document::from("deep.object");
    let fast = move_selection(
        &doc,
        S::caret(5),
        Move::Word(Left, StartFast),
        false,
        Options::default(),
    )
    .unwrap();
    assert_eq!(fast, S::caret(0));
    let opts = Options {
        multicursor: true,
        ..Options::default()
    };
    assert_eq!(
        move_selection(&doc, S::caret(5), Move::Word(Left, StartFast), false, opts).unwrap(),
        S::caret(4)
    );
}
#[test]
fn word_deletion_selection_one_undo_and_noop_at_edges() {
    let mut doc = Document::from("foobar");
    let d = delete_word(&mut doc, S::new(5, 1), Right, End, true, Options::default()).unwrap();
    assert_eq!(d, S::caret(1));
    assert_eq!(doc.to_string(), "fr");
    assert!(doc.undo());
    assert_eq!(doc.to_string(), "foobar");
    delete_word(&mut doc, S::caret(0), Left, Start, true, Options::default()).unwrap();
    assert!(doc.can_redo());
    assert!(!doc.is_dirty());
}
