use fe_buffer::{Document, EditError, Position};

#[test]
fn line_endings_empty_lines_and_utf16() {
    let text = "a🙂e\u{301}\r\n\n犬\r\nx";
    let doc = Document::from(text);
    assert_eq!(doc.line_count(), 4);
    assert_eq!(doc.line_text(0).as_deref(), Some("a🙂e\u{301}"));
    assert_eq!(doc.line_text(1).as_deref(), Some(""));
    assert_eq!(doc.line_text(2).as_deref(), Some("犬"));
    assert_eq!(doc.line_text(4), None);
    for (i, c) in text.char_indices() {
        if c == '\n' && text[..i].ends_with('\r') {
            assert_eq!(doc.byte_to_position(i), Err(EditError::InsideLineEnding));
        } else {
            assert_eq!(
                doc.position_to_byte(doc.byte_to_position(i).unwrap()),
                Ok(i)
            );
        }
    }
    let pos = |line, utf16_column| Position { line, utf16_column };
    assert_eq!(
        doc.position_to_byte(pos(0, 2)),
        Err(EditError::InsideCodepoint)
    );
    assert_eq!(doc.position_to_byte(pos(0, 3)), Ok(5));
    assert_eq!(doc.position_to_byte(pos(0, 6)), Err(EditError::OutOfBounds));
    assert_eq!(doc.position_to_byte(pos(4, 0)), Err(EditError::OutOfBounds));
    assert_eq!(
        doc.position_to_byte(pos(0, usize::MAX)),
        Err(EditError::OutOfBounds)
    );
    assert_eq!(doc.byte_to_position(doc.len_bytes()), Ok(pos(3, 1)));
    assert_eq!(Document::default().line_count(), 1);
    assert_eq!(Document::from("a\n").line_text(1).as_deref(), Some(""));
}
#[test]
fn invalid_ranges_do_not_clear_redo() {
    let mut d = Document::from("猫🙂");
    d.replace_text("hat");
    d.undo();
    for (a, b, err) in [
        (2, 3, EditError::InsideCodepoint),
        (0, 5, EditError::InsideCodepoint),
        (5, 1, EditError::ReversedRange),
        (0, 99, EditError::OutOfBounds),
    ] {
        assert_eq!(d.replace_bytes(a..b, "x"), Err(err));
        assert!(!d.is_dirty());
    }
    assert_eq!(d.replace_bytes(0..3, "猫"), Ok(false));
    assert!(d.redo());
    assert_eq!(d.to_string(), "hat");
}
#[test]
fn save_mark_distinguishes_undo_branches() {
    let mut d = Document::from("a");
    d.replace_text("b");
    d.mark_saved();
    let saved = d.revision();
    d.replace_text("bc");
    assert!(d.is_dirty());
    d.undo();
    assert!(!d.is_dirty());
    assert_eq!(d.revision(), saved);
    d.undo();
    d.replace_text("c");
    assert!(d.is_dirty());
    assert!(!d.can_redo());
    assert_ne!(d.revision(), saved);
}
#[test]
fn adapter_prefix_suffix_and_repetition() {
    let mut d = Document::from("🙂🙂|中\r\n");
    for (start, end) in [
        ("🙂🙂|中\r\n", "🙂|中\r\n"),
        ("🙂|中\r\n", ""),
        ("", "🙂"),
        ("🙂", "🙂🙂"),
        ("🙂🙂", "🙂🙂🙂"),
        ("🙂🙂🙂", "🙂🙂ab🙂"),
        ("🙂🙂ab🙂", "🙂🙂ab🙂x"),
    ] {
        assert!(d.replace_text(end));
        assert!(!d.replace_text(end));
        assert_eq!(d.to_string(), end);
        assert!(d.undo());
        assert_eq!(d.to_string(), start);
        assert!(d.redo());
    }
}
#[test]
fn streaming_save_load_and_read_error() {
    let orig = "ASCII\n¼\r\n🙂\n".repeat(301);
    let d = Document::from_reader(orig.as_bytes()).unwrap();
    let mut out = vec![];
    d.write_to(&mut out).unwrap();
    assert_eq!(out, orig.as_bytes());
    assert!(Document::from_reader(&[0x80u8][..]).is_err());
}
#[test]
fn large_tail_edit_and_middle_query() {
    let line = "0123456789abcdef🙂\n";
    let rows = 100_000;
    let mut d = Document::from(line.repeat(rows));
    assert_eq!(d.line_count(), rows + 1);
    assert_eq!(d.line_start_byte(rows / 2), Some(line.len() * rows / 2));
    let mid = d.line_start_byte(rows / 2).unwrap();
    d.replace_bytes(mid..mid + 1, "ø").unwrap();
    let n = d.len_bytes();
    d.replace_bytes(n..n, "EOF").unwrap();
    assert_eq!(d.line_text(rows / 2).unwrap(), "ø123456789abcdef🙂");
    assert_eq!(
        d.text_in_bytes(d.len_bytes() - 3..d.len_bytes()).unwrap(),
        "EOF"
    );
    assert!(d.undo());
    assert!(d.undo());
    assert!(!d.is_dirty());
    assert_eq!(d.len_bytes(), line.len() * rows);
}
#[test]
fn deterministic_reference_model_edits_undo_redo() {
    let mut d = Document::new();
    let mut states = vec![String::new()];
    let mut seed = 0xa592_0372_2c2a_6703u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize
    };
    let pieces = ["", "a", "\n", "🙂", "है", "\r\n", "\0", "word", "👩‍💻"];
    for _ in 0..1400 {
        let mut s = states.last().unwrap().clone();
        let ix: Vec<_> = s.char_indices().map(|(p, _)| p).chain([s.len()]).collect();
        let a = ix[next() % ix.len()];
        let b = ix[next() % ix.len()];
        let range = a.min(b)..a.max(b);
        let ins = pieces[next() % pieces.len()];
        s.replace_range(range.clone(), ins);
        let changed = d.replace_bytes(range, ins).unwrap();
        assert_eq!(changed, s != *states.last().unwrap());
        assert_eq!(d.to_string(), s);
        if changed {
            states.push(s);
        }
    }
    for i in (0..states.len() - 1).rev() {
        assert!(d.undo());
        assert_eq!(d.to_string(), states[i]);
    }
    assert!(!d.undo());
    assert!(!d.is_dirty());
    for state in &states[1..] {
        assert!(d.redo());
        assert_eq!(&d.to_string(), state);
    }
    assert!(!d.redo());
}

#[test]
fn viewport_slices_and_scalar_indices() {
    let d = Document::from("a🙂\r\n\n".to_string() + &"犬".repeat(700_000) + "\n");
    assert_eq!(d.line_chars(0), Some(2));
    assert_eq!(d.line_start_char(1), Some(4));
    assert_eq!(d.line_of_char(1), Some(0));
    assert_eq!(d.line_of_char(4), Some(1));
    assert_eq!(d.line_of_char(d.len_chars() + 1), None);
    assert_eq!(d.line_segment(0, 1, usize::MAX).as_deref(), Some("🙂"));
    assert_eq!(d.line_segment(0, 2, 1).as_deref(), Some(""));
    assert_eq!(d.line_segment(0, 3, 1), None);
    assert_eq!(d.line_segment(2, 699_998, 10).as_deref(), Some("犬犬"));
    assert_eq!(d.line_chars(2), Some(700_000));
    assert_eq!(d.line_chars(99), None);
}

#[test]
fn standalone_cr_and_crlf_edit_boundaries() {
    let mut d = Document::from("a\rb\rc\r\n");
    assert_eq!(d.line_count(), 4);
    assert_eq!(d.line_start_byte(1), Some(2));
    assert_eq!(d.line_text(0).as_deref(), Some("a"));
    assert_eq!(d.line_text(2).as_deref(), Some("c"));
    assert_eq!(d.line_text(3).as_deref(), Some(""));
    for i in [0, 1, 2, 3, 4, 5, 7] {
        assert_eq!(d.position_to_byte(d.byte_to_position(i).unwrap()), Ok(i));
    }
    assert_eq!(d.byte_to_position(6), Err(EditError::InsideLineEnding));
    d.replace_bytes(2..2, "\n").unwrap(); // merge standalone CR into CRLF
    assert_eq!(d.line_count(), 4);
    assert_eq!(d.line_text(0).as_deref(), Some("a"));
    d.replace_bytes(1..2, "").unwrap();
    assert_eq!(d.to_string(), "a\nb\rc\r\n");
    assert_eq!(d.line_count(), 4);
    assert!(d.undo());
    assert!(d.undo());
    assert!(!d.is_dirty());
    assert_eq!(d.to_string(), "a\rb\rc\r\n");
}

#[test]
fn indexed_recent_edit_metadata_does_not_replay_history_traversal() {
    let mut d = Document::from("🙂猫");
    let epoch = d.change_epoch();
    d.replace_bytes(4..7, "犬犬").unwrap();
    let edit = d.last_edit().unwrap();
    assert_eq!(edit.old_range, 4..7);
    assert_eq!(edit.inserted_bytes, 6);
    assert_eq!(edit.before_revision, 0);
    assert_eq!(edit.after_revision, d.revision());
    assert_eq!(d.change_epoch(), epoch + 1);
    assert!(d.undo());
    assert_eq!(d.change_epoch(), epoch + 2);
    assert!(d.last_edit().is_none());
    assert!(d.redo());
    assert_eq!(d.change_epoch(), epoch + 3);
    assert!(d.last_edit().is_none());
    d.replace_bytes(4..10, "犬犬").unwrap();
    assert_eq!(d.change_epoch(), epoch + 3);
}

#[test]
fn preferred_endings_follow_upstream_cr_majority_without_normalizing_source() {
    for (original, eol) in [
        ("a\nb\r\nc\r\n", "\r\n"),
        ("a\nb\r\n", "\n"),
        ("a\rb\r", "\r\n"),
        ("🙂", if cfg!(windows) { "\r\n" } else { "\n" }),
    ] {
        let doc = Document::from(original);
        assert_eq!(doc.preferred_eol(), eol);
        assert_eq!(doc.to_string(), original);
        assert!(!doc.is_dirty());
    }
    let mut original = Document::from_reader("a\rb\rc\n".as_bytes()).unwrap();
    // First query may happen after an edit; the preference still describes the opened copy.
    original
        .replace_bytes(0..original.len_bytes(), "plain")
        .unwrap();
    assert_eq!(original.preferred_eol(), "\r\n");
    assert!(original.undo());
    assert_eq!(original.to_string(), "a\rb\rc\n");
}
