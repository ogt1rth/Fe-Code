use fe_buffer::{Document, EditError};
use fe_selection::{
    Error, OccurrenceChange as Change, OccurrenceOptions as Options, Selection as S,
    SelectionSet as Set, MAX_CURSORS, MAX_GROUP_BYTES,
};

#[test]
fn overlap_merge_direction_primary_identity_and_touching() {
    let doc = Document::from("0123456789");
    let set = Set::new(
        &doc,
        vec![S::new(5, 3), S::new(1, 4), S::caret(9), S::new(6, 4)],
    )
    .unwrap();
    // Latest overlapping cursor is RTL: union 1..6, primary identity retained.
    assert_eq!(set.selections(), &[S::new(6, 1), S::caret(9)]);
    let set = Set::new(
        &doc,
        vec![S::new(1, 3), S::new(3, 5), S::caret(8), S::caret(8)],
    )
    .unwrap();
    assert_eq!(set.selections(), &[S::new(1, 3), S::new(3, 5), S::caret(8)]);
    let set = Set::new(&doc, vec![S::new(5, 3), S::caret(3)]).unwrap();
    assert_eq!(set.selections(), &[S::new(3, 5)]);
}
#[test]
fn utf8_and_crlf_checked_before_mutation() {
    let doc = Document::from("a😀\r\nb");
    assert!(matches!(
        Set::new(&doc, vec![S::caret(2)]),
        Err(Error::Buffer(EditError::InsideCodepoint))
    ));
    assert!(matches!(
        Set::new(&doc, vec![S::caret(6)]),
        Err(Error::Buffer(EditError::InsideLineEnding))
    ));
    assert!(matches!(Set::new(&doc, vec![]), Err(Error::Empty)));
    let s = S::from_chars(&doc, 2, 1).unwrap();
    assert_eq!(s, S::new(5, 1));
    assert_eq!(s.to_chars(&doc).unwrap(), (2, 1));
}
#[test]
fn equal_epochs_and_revisions_do_not_authorize_edits_to_another_document() {
    let original = Document::from("one one");
    let mut reopened = Document::from("one one");
    let mut set = Set::new(&original, vec![S::caret(1), S::caret(5)]).unwrap();
    assert_eq!(original.revision(), reopened.revision());
    assert_eq!(original.change_epoch(), reopened.change_epoch());
    assert!(!set.is_current(&reopened));
    assert!(matches!(set.delete_forward(&mut reopened), Err(Error::StaleSelections)));
    assert_eq!(reopened.to_string(), "one one");
    assert!(!reopened.can_undo());
}
#[test]
fn grouped_unicode_and_reverse_selection_undo_redo() {
    let mut doc = Document::from("😀é\r\n😀é\n");
    let mut set = Set::new(&doc, vec![S::new(14, 12), S::new(6, 4)]).unwrap();
    let receipt = set.replace_all(&mut doc, "人").unwrap();
    assert_eq!(doc.to_string(), "😀人\r\n😀人\n");
    assert_eq!(set.selections(), &[S::caret(16), S::caret(7)]);
    assert_eq!(receipt.before, &[S::new(14, 12), S::new(6, 4)]);
    assert!(doc.undo());
    assert_eq!(doc.to_string(), "😀é\r\n😀é\n");
    assert!(!set.is_current(&doc));
    assert!(doc.redo());
    assert!(!set.is_current(&doc)); // same revision, different epoch
    assert_eq!(doc.to_string(), "😀人\r\n😀人\n");
    assert!(matches!(
        set.replace_all(&mut doc, "x"),
        Err(Error::StaleSelections)
    ));
    set.set(&doc, receipt.after).unwrap();
    assert!(set.is_current(&doc));
}
#[test]
fn backspace_delete_operate_on_emoji_and_crlf_atomically() {
    let mut doc = Document::from("a😀\r\nb");
    let mut set = Set::new(&doc, vec![S::caret(5), S::caret(7)]).unwrap();
    let receipt = set.delete_backward(&mut doc).unwrap();
    assert_eq!(doc.to_string(), "ab");
    assert_eq!(receipt.after, &[S::caret(1)]);
    assert!(doc.undo());
    set.set(&doc, vec![S::caret(1), S::caret(5)]).unwrap();
    set.delete_forward(&mut doc).unwrap();
    assert_eq!(doc.to_string(), "ab");
    assert_eq!(set.selections(), &[S::caret(1)]);
}
#[test]
fn multiple_carets_delete_whole_clusters_even_when_two_land_inside_one() {
    // Multiple scalar positions inside the same family are a single visible
    // deletion, not two overlapping rope edits. Explicit selections remain
    // exact: e.g. protocols can still replace one combining scalar.
    let original = "a👨‍👩‍👧‍👦b🇮🇳c e\u{301}z";
    for backwards in [false, true] {
        let mut doc = Document::from(original);
        let selections = [2, 4, 10, 15]
            .into_iter()
            .map(|at| S::from_chars(&doc, at, at).unwrap())
            .collect::<Vec<_>>();
        let mut set = Set::new(&doc, selections.clone()).unwrap();
        let receipt = if backwards {
            set.delete_backward(&mut doc).unwrap()
        } else {
            set.delete_forward(&mut doc).unwrap()
        };
        assert_eq!(receipt.before, selections);
        assert_eq!(doc.to_string(), if backwards { "abc z" } else { "abc e\u{301}" });
        assert!(doc.undo());
        assert_eq!(doc.to_string(), original);
        assert!(!doc.undo());
    }
}

#[test]
fn newly_formed_crlf_does_not_leave_invalid_caret() {
    let mut doc = Document::from("a\nb");
    let mut set = Set::new(&doc, vec![S::caret(1)]).unwrap();
    set.replace_all(&mut doc, "\r").unwrap();
    assert_eq!(doc.to_string(), "a\r\nb");
    assert_eq!(set.primary(), S::caret(3));
    assert!(doc.byte_to_position(set.primary().cursor).is_ok());
}
#[test]
fn stale_set_rejected_before_edit_and_bad_paste_unchanged() {
    let mut doc = Document::from("test");
    let mut set = Set::new(&doc, vec![S::caret(0), S::caret(4)]).unwrap();
    assert!(matches!(
        set.paste_in_document_order(&mut doc, &["one"]),
        Err(Error::ReplacementCount)
    ));
    assert_eq!(doc.to_string(), "test");
    assert!(!doc.can_undo());
    doc.replace_bytes(0..0, "x").unwrap();
    assert!(matches!(
        set.replace_all(&mut doc, "q"),
        Err(Error::StaleSelections)
    ));
    assert_eq!(doc.to_string(), "xtest");
}
#[test]
fn wide_edit_refuses_atomically_and_noop_preserves_redo() {
    let mut doc = Document::from("x".repeat(MAX_GROUP_BYTES + 1));
    let mut set = Set::new(&doc, vec![S::caret(0), S::caret(MAX_GROUP_BYTES + 1)]).unwrap();
    assert!(matches!(
        set.replace_all(&mut doc, "z"),
        Err(Error::GroupTooLarge)
    ));
    assert!(!doc.can_undo());
    assert_eq!(doc.len_bytes(), MAX_GROUP_BYTES + 1);
    let mut doc = Document::from("abc");
    doc.replace_bytes(1..2, "x").unwrap();
    doc.undo();
    let mut set = Set::new(&doc, vec![S::new(0, 1)]).unwrap();
    let receipt = set.replace_all(&mut doc, "a").unwrap();
    assert!(!receipt.changed);
    assert!(doc.can_redo());
}
#[test]
fn unicode_occurrences_previous_wrap_and_direction() {
    let doc = Document::from("😀é\r\n😀É\r\n😀é");
    let mut set = Set::new(&doc, vec![S::new(6, 0)]).unwrap();
    assert_eq!(
        set.select_previous(
            &doc,
            Options {
                wrap: false,
                ..Options::default()
            }
        )
        .unwrap(),
        Change::Unchanged
    );
    assert_eq!(
        set.select_previous(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_eq!(set.selections(), &[S::new(6, 0), S::new(16, 22)]);
    assert_eq!(
        set.select_previous(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_eq!(
        set.selections(),
        &[S::new(6, 0), S::new(16, 22), S::new(8, 14)]
    );
}
#[test]
fn cursor_limit_and_huge_word_refuse() {
    let doc = Document::from("x".repeat(MAX_CURSORS + 1));
    let set = Set::new(&doc, (0..=MAX_CURSORS).map(S::caret).collect());
    assert!(matches!(set, Err(Error::TooManyCursors)));
    let doc = Document::from("x".repeat(65_536));
    let mut set = Set::new(&doc, vec![S::caret(42)]).unwrap();
    assert!(matches!(
        set.select_next(&doc, Options::default()),
        Err(Error::OccurrenceLimit)
    ));
    assert_eq!(set.primary(), S::caret(42));
}

#[test]
fn select_all_preserves_primary_and_refuses_over_limit() {
    let doc = Document::from("foo foo foo");
    let mut set = Set::new(&doc, vec![S::new(7, 4)]).unwrap();
    assert_eq!(
        set.select_all(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_eq!(
        set.selections(),
        &[S::new(7, 4), S::new(0, 3), S::new(8, 11)]
    );
    let doc = Document::from("x ".repeat(MAX_CURSORS + 1));
    let mut set = Set::new(&doc, vec![S::new(0, 1)]).unwrap();
    assert!(matches!(
        set.select_all(&doc, Options::default()),
        Err(Error::TooManyCursors)
    ));
    assert_eq!(set.len(), 1);
}

#[test]
fn randomized_normalized_ranges_and_group_edits_match_plain_reference() {
    let input = "0123456789abcdef";
    let mut seed = 0x2342234u32;
    for _ in 0..256 {
        let mut doc = Document::from(input);
        let mut selections = vec![];
        for _ in 0..12 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let a = (seed as usize) % (input.len() + 1);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let b = (seed as usize) % (input.len() + 1);
            selections.push(S::new(a, b));
        }
        let mut set = Set::new(&doc, selections).unwrap();
        let mut ranges = set
            .selections()
            .iter()
            .map(|s| s.range())
            .collect::<Vec<_>>();
        ranges.sort_unstable_by_key(|r| (r.start, r.end));
        for p in ranges.windows(2) {
            assert!(if p[0].is_empty() || p[1].is_empty() {
                p[0].end < p[1].start
            } else {
                p[0].end <= p[1].start
            });
        }
        let mut expected = input.to_owned();
        for r in ranges.iter().rev() {
            expected.replace_range(r.clone(), "Z");
        }
        set.replace_all(&mut doc, "Z").unwrap();
        assert_eq!(doc.to_string(), expected);
        assert!(doc.undo());
        assert_eq!(doc.to_string(), input);
    }
}
