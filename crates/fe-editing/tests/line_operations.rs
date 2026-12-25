// Adapted MIT Code-OSS linesOperations.test.ts at
// 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d, DeleteLinesAction fixtures.
// Additional regressions cover checked UTF-8/mixed EOL and grouped history.
use fe_buffer::{Document, EditError, Position};
use fe_editing::{delete_lines, Error, Selection, MAX_COMMAND_BYTES};
fn at(doc: &Document, line: usize, col: usize) -> usize {
    doc.position_to_byte(Position {
        line: line - 1,
        utf16_column: col - 1,
    })
    .unwrap()
}
fn sel(doc: &Document, s: [usize; 4]) -> Selection {
    Selection {
        anchor: at(doc, s[0], s[1]),
        cursor: at(doc, s[2], s[3]),
    }
}
fn fixture(lines: &[&str], selections: &[[usize; 4]], expected: &[&str], carets: &[[usize; 2]]) {
    let source = lines.join("\n");
    let mut doc = Document::from(source.as_str());
    let ranges = selections.iter().map(|s| sel(&doc, *s)).collect::<Vec<_>>();
    let result = delete_lines(&mut doc, &ranges).unwrap();
    assert_eq!(doc.to_string(), expected.join("\n"));
    let targets = carets
        .iter()
        .map(|s| Selection::caret(at(&doc, s[0], s[1])))
        .collect::<Vec<_>>();
    assert_eq!(result.selections, targets);
    assert_eq!(result.changed, doc.to_string() != source);
    if result.changed {
        assert!(doc.undo());
        assert_eq!(doc.to_string(), source);
        assert!(!doc.is_dirty());
        assert!(!doc.undo());
        assert!(doc.redo());
        assert_eq!(doc.to_string(), expected.join("\n"));
    }
}
const LINES: [&str; 5] = ["first", "second line", "third line", "fourth line", "fifth"];
#[test]
fn source_empty_selections_top_middle_end() {
    fixture(
        &LINES,
        &[[2, 3, 2, 3]],
        &["first", "third line", "fourth line", "fifth"],
        &[[2, 3]],
    );
    fixture(
        &LINES,
        &[[1, 5, 1, 5]],
        &["second line", "third line", "fourth line", "fifth"],
        &[[1, 5]],
    );
    fixture(
        &LINES,
        &[[5, 2, 5, 2]],
        &["first", "second line", "third line", "fourth line"],
        &[[4, 2]],
    );
}
#[test]
fn source_selections_top_middle_end_and_active_direction() {
    fixture(
        &LINES,
        &[[3, 3, 2, 2]],
        &["first", "fourth line", "fifth"],
        &[[2, 2]],
    );
    fixture(
        &LINES,
        &[[1, 4, 1, 5]],
        &["second line", "third line", "fourth line", "fifth"],
        &[[1, 5]],
    );
    fixture(
        &LINES,
        &[[5, 1, 5, 2]],
        &["first", "second line", "third line", "fourth line"],
        &[[4, 2]],
    );
}
#[test]
fn source_full_line_selections_exclude_terminal_zero_column() {
    fixture(
        &LINES,
        &[[4, 1, 2, 1]],
        &["first", "fourth line", "fifth"],
        &[[2, 1]],
    );
    fixture(
        &LINES,
        &[[2, 1, 1, 5]],
        &["second line", "third line", "fourth line", "fifth"],
        &[[1, 5]],
    );
    fixture(
        &LINES,
        &[[4, 1, 5, 2]],
        &["first", "second line", "third line"],
        &[[3, 2]],
    );
}
#[test]
fn source_issue_62112_multiple_cursors_same_and_adjacent_lines() {
    fixture(
        &["a", "foo boo", "too", "c"],
        &[[2, 4, 2, 4], [2, 8, 2, 8], [3, 4, 3, 4]],
        &["a", "c"],
        &[[2, 2]],
    );
}
#[test]
fn source_multicursor_disjoint_lines() {
    fixture(
        &[
            "class P {",
            "",
            "    getA() {",
            "        if (true) {",
            "            return \"a\";",
            "        }",
            "    }",
            "",
            "    getB() {",
            "        if (true) {",
            "            return \"b\";",
            "        }",
            "    }",
            "",
            "    getC() {",
            "        if (true) {",
            "            return \"c\";",
            "        }",
            "    }",
            "}",
        ],
        &[[4, 1, 5, 1], [10, 1, 11, 1], [16, 1, 17, 1]],
        &[
            "class P {",
            "",
            "    getA() {",
            "            return \"a\";",
            "        }",
            "    }",
            "",
            "    getB() {",
            "            return \"b\";",
            "        }",
            "    }",
            "",
            "    getC() {",
            "            return \"c\";",
            "        }",
            "    }",
            "}",
        ],
        &[[4, 1], [9, 1], [14, 1]],
    );
}
#[test]
fn nested_overlaps_keep_union_sorted_order_and_one_undo() {
    fixture(
        &["a", "b", "c", "d", "e", "f", "g", "h"],
        &[[7, 1, 7, 1], [2, 1, 6, 1], [3, 1, 4, 1]],
        &["a", "f", "h"],
        &[[2, 1], [3, 1]],
    );
}
#[test]
fn mixed_unicode_eol_removal_preserves_unaffected_bytes() {
    let source = "α\r\n🦀abcd\rshort\n🦀\r\nlast";
    let mut doc = Document::from(source);
    let s = sel(&doc, [2, 4, 2, 4]);
    let r = delete_lines(&mut doc, &[s]).unwrap();
    assert_eq!(doc.to_string(), "α\r\nshort\n🦀\r\nlast");
    assert_eq!(r.selections, [Selection::caret(at(&doc, 2, 4))]);
    assert!(doc.undo());
    let s = sel(&doc, [5, 2, 5, 2]);
    let r = delete_lines(&mut doc, &[s]).unwrap();
    assert_eq!(doc.to_string(), "α\r\n🦀abcd\rshort\n🦀");
    // Active UTF16 column=1 of last row would split 🦀, snap to its start.
    assert_eq!(r.selections, [Selection::caret(at(&doc, 4, 1))]);
    assert!(doc.undo());
    assert_eq!(doc.to_string(), source);
}
#[test]
fn whole_document_and_empty_unchanged_and_synthesized_crlf() {
    let mut doc = Document::from("a\rX\n\nb");
    let s = sel(&doc, [2, 1, 2, 1]);
    let r = delete_lines(&mut doc, &[s]).unwrap();
    assert_eq!(doc.to_string(), "a\r\nb");
    assert_eq!(r.selections, [Selection::caret(at(&doc, 2, 1))]);
    assert!(doc.undo());
    let s = Selection {
        anchor: 0,
        cursor: doc.len_bytes(),
    };
    let r = delete_lines(&mut doc, &[s]).unwrap();
    assert_eq!(doc.to_string(), "");
    assert_eq!(r.selections, [Selection::caret(0)]);
    let version = doc.revision();
    let r = delete_lines(&mut doc, &[Selection::caret(0)]).unwrap();
    assert!(!r.changed);
    assert_eq!(doc.revision(), version);
}
#[test]
fn invalid_caret_and_wide_group_refuse_before_edit() {
    let mut doc = Document::from("🦀\r\nfoo");
    assert_eq!(
        delete_lines(&mut doc, &[Selection::caret(1)]),
        Err(Error::Buffer(EditError::InsideCodepoint))
    );
    assert_eq!(
        delete_lines(&mut doc, &[Selection::caret(5)]),
        Err(Error::Buffer(EditError::InsideLineEnding))
    );
    assert!(!doc.can_undo());
    let mut doc = Document::from(format!("a\n{}\nb", "x".repeat(MAX_COMMAND_BYTES + 1)));
    let n = doc.len_bytes();
    assert_eq!(
        delete_lines(&mut doc, &[Selection::caret(0), Selection::caret(n)]),
        Err(Error::Limit)
    );
    assert_eq!(doc.len_bytes(), n);
    assert!(!doc.can_undo());
}

// Whole-line CopyLinesCommand / MoveLinesCommand fixture port, same pinned
// Code-OSS MIT revision. Move fixtures exercise the non-auto-indent mode.
use fe_editing::{copy_lines, move_lines, LineDirection, LineEditResult};
use LineDirection::{Down, Up};
type Action = fn(&mut Document, &[Selection], LineDirection) -> Result<LineEditResult, Error>;
fn action_fixture(
    action: Action,
    direction: LineDirection,
    lines: &[&str],
    input: &[[usize; 4]],
    expected: &[&str],
    expected_selections: &[[usize; 4]],
) {
    let source = lines.join("\n");
    let mut doc = Document::from(source.as_str());
    let selections = input.iter().map(|s| sel(&doc, *s)).collect::<Vec<_>>();
    let result = action(&mut doc, &selections, direction).unwrap();
    // Fixtures with multiple input rows explicitly contain LF separators.
    // A single input row has no separator, so the platform default applies.
    let expected_eol = if lines.len() == 1 && cfg!(windows) {
        "\r\n"
    } else {
        "\n"
    };
    let expected = expected.join(expected_eol);
    assert_eq!(doc.to_string(), expected);
    assert_eq!(
        result.selections,
        expected_selections
            .iter()
            .map(|s| sel(&doc, *s))
            .collect::<Vec<_>>()
    );
    assert_eq!(result.changed, source != expected);
    if result.changed {
        assert!(doc.undo());
        assert_eq!(doc.to_string(), source);
        assert!(!doc.is_dirty());
        assert!(!doc.undo());
        assert!(doc.redo());
        assert_eq!(doc.to_string(), expected);
    } else {
        assert!(!doc.can_undo());
    }
}
#[test]
fn source_copy_first_last_up_down_and_active_orientation() {
    let first = [
        "first",
        "first",
        "second line",
        "third line",
        "fourth line",
        "fifth",
    ];
    let last = [
        "first",
        "second line",
        "third line",
        "fourth line",
        "fifth",
        "fifth",
    ];
    action_fixture(
        copy_lines,
        Down,
        &LINES,
        &[[1, 3, 1, 1]],
        &first,
        &[[2, 3, 2, 1]],
    );
    action_fixture(
        copy_lines,
        Up,
        &LINES,
        &[[1, 3, 1, 1]],
        &first,
        &[[1, 3, 1, 1]],
    );
    action_fixture(
        copy_lines,
        Down,
        &LINES,
        &[[5, 3, 5, 1]],
        &last,
        &[[6, 3, 6, 1]],
    );
    action_fixture(
        copy_lines,
        Up,
        &LINES,
        &[[5, 3, 5, 1]],
        &last,
        &[[5, 3, 5, 1]],
    );
}
#[test]
fn source_copy_issue_1322_line_end_and_multiple_rows() {
    action_fixture(
        copy_lines,
        Up,
        &LINES,
        &[[3, 11, 3, 11]],
        &[
            "first",
            "second line",
            "third line",
            "third line",
            "fourth line",
            "fifth",
        ],
        &[[3, 11, 3, 11]],
    );
    action_fixture(
        copy_lines,
        Up,
        &LINES,
        &[[5, 6, 5, 6]],
        &[
            "first",
            "second line",
            "third line",
            "fourth line",
            "fifth",
            "fifth",
        ],
        &[[5, 6, 5, 6]],
    );
    action_fixture(
        copy_lines,
        Up,
        &LINES,
        &[[4, 3, 2, 1]],
        &[
            "first",
            "second line",
            "third line",
            "fourth line",
            "second line",
            "third line",
            "fourth line",
            "fifth",
        ],
        &[[4, 3, 2, 1]],
    );
}
#[test]
fn source_copy_ignore_terminal_next_start() {
    action_fixture(
        copy_lines,
        Up,
        &LINES,
        &[[2, 1, 1, 1]],
        &[
            "first",
            "first",
            "second line",
            "third line",
            "fourth line",
            "fifth",
        ],
        &[[2, 1, 1, 1]],
    );
    action_fixture(
        copy_lines,
        Down,
        &LINES,
        &[[2, 1, 1, 1]],
        &[
            "first",
            "first",
            "second line",
            "third line",
            "fourth line",
            "fifth",
        ],
        &[[3, 1, 2, 1]],
    );
}
#[test]
fn copy_disjoint_and_same_line_cursors_keep_primary_and_copy_once() {
    action_fixture(
        copy_lines,
        Down,
        &["a", "b", "c", "d"],
        &[[3, 1, 3, 1], [2, 2, 2, 2], [2, 1, 2, 1]],
        &["a", "b", "b", "c", "c", "d"],
        &[[5, 1, 5, 1], [3, 2, 3, 2], [3, 1, 3, 1]],
    );
    action_fixture(
        copy_lines,
        Down,
        &["A", "B", "C", "D"],
        &[[1, 1, 3, 1], [2, 1, 3, 2]],
        &["A", "B", "C", "A", "B", "C", "D"],
        &[[4, 1, 6, 1], [5, 1, 6, 2]],
    );
}
#[test]
fn copy_single_row_uses_platform_default_but_existing_lf_is_preserved() {
    for (direction, row) in [(Up, 1), (Down, 2)] {
        action_fixture(
            copy_lines,
            direction,
            &["🦀x"],
            &[[1, 3, 1, 1]],
            &["🦀x", "🦀x"],
            &[[row, 3, row, 1]],
        );
        action_fixture(
            copy_lines,
            direction,
            &["🦀x", "tail"],
            &[[1, 3, 1, 1]],
            &["🦀x", "🦀x", "tail"],
            &[[row, 3, row, 1]],
        );
    }
}
#[test]
fn copy_empty_row_and_mixed_eol_safely() {
    action_fixture(
        copy_lines,
        Down,
        &[""],
        &[[1, 1, 1, 1]],
        &["", ""],
        &[[2, 1, 2, 1]],
    );
    action_fixture(
        copy_lines,
        Up,
        &[""],
        &[[1, 1, 1, 1]],
        &["", ""],
        &[[1, 1, 1, 1]],
    );
    let source = "α\r\n🦀x\rshort\n";
    for (direction, row) in [(Up, 2), (Down, 3)] {
        let mut d = Document::from(source);
        let s = sel(&d, [2, 3, 2, 1]);
        let r = copy_lines(&mut d, &[s], direction).unwrap();
        assert_eq!(d.to_string(), "α\r\n🦀x\r🦀x\rshort\n");
        assert_eq!(r.selections, [sel(&d, [row, 3, row, 1])]);
        assert!(d.undo());
        assert_eq!(d.to_string(), source);
    }
    // The copied block begins LF and the original trailing separator is a
    // bare CR. The newly added separator is safely upgraded to CRLF.
    for (direction, rows) in [(Up, [1, 1, 2, 2]), (Down, [3, 1, 4, 2])] {
        let mut d = Document::from("\nA\rb");
        let s = sel(&d, [1, 1, 2, 2]);
        let r = copy_lines(&mut d, &[s], direction).unwrap();
        assert_eq!(d.to_string(), "\nA\r\n\nA\rb");
        assert_eq!(r.selections, [sel(&d, rows)]);
        assert_eq!(d.line_count(), 5);
        assert!(d.undo());
        assert_eq!(d.to_string(), "\nA\rb");
    }
}
#[test]
fn source_move_boundaries_and_basic_single_rows() {
    action_fixture(
        move_lines,
        Up,
        &LINES,
        &[[1, 1, 1, 1]],
        &LINES,
        &[[1, 1, 1, 1]],
    );
    action_fixture(
        move_lines,
        Down,
        &LINES,
        &[[5, 1, 5, 1]],
        &LINES,
        &[[5, 1, 5, 1]],
    );
    let swapped = ["second line", "first", "third line", "fourth line", "fifth"];
    action_fixture(
        move_lines,
        Down,
        &LINES,
        &[[1, 4, 1, 1]],
        &swapped,
        &[[2, 4, 2, 1]],
    );
    action_fixture(
        move_lines,
        Up,
        &LINES,
        &[[2, 1, 2, 1]],
        &swapped,
        &[[1, 1, 1, 1]],
    );
}
#[test]
fn source_move_issue_1322_end_and_reverse_selection() {
    action_fixture(
        move_lines,
        Up,
        &LINES,
        &[[2, 12, 2, 12]],
        &["second line", "first", "third line", "fourth line", "fifth"],
        &[[1, 12, 1, 12]],
    );
    let last = ["first", "second line", "third line", "fifth", "fourth line"];
    action_fixture(
        move_lines,
        Up,
        &LINES,
        &[[5, 6, 5, 6]],
        &last,
        &[[4, 6, 4, 6]],
    );
    action_fixture(
        move_lines,
        Up,
        &LINES,
        &[[5, 6, 5, 1]],
        &last,
        &[[4, 6, 4, 1]],
    );
    action_fixture(
        move_lines,
        Up,
        &LINES,
        &[[5, 1, 5, 1]],
        &last,
        &[[4, 1, 4, 1]],
    );
    action_fixture(
        move_lines,
        Down,
        &LINES,
        &[[4, 1, 4, 1]],
        &last,
        &[[5, 1, 5, 1]],
    );
}
#[test]
fn source_move_multi_row_and_terminal_zero_selection() {
    action_fixture(
        move_lines,
        Down,
        &LINES,
        &[[4, 4, 2, 2]],
        &["first", "fifth", "second line", "third line", "fourth line"],
        &[[5, 4, 3, 2]],
    );
    action_fixture(
        move_lines,
        Down,
        &LINES,
        &[[2, 1, 1, 1]],
        &["second line", "first", "third line", "fourth line", "fifth"],
        &[[3, 1, 2, 1]],
    );
    // Upstream guards the *original* terminal row at document bottom.
    action_fixture(
        move_lines,
        Down,
        &["a", "b", "c"],
        &[[2, 1, 3, 1]],
        &["a", "b", "c"],
        &[[2, 1, 3, 1]],
    );
    action_fixture(
        move_lines,
        Up,
        &["a", "b", "c", "d"],
        &[[3, 1, 2, 1]],
        &["b", "a", "c", "d"],
        &[[2, 1, 1, 1]],
    );
}
#[test]
fn source_move_without_indentation_rules() {
    let original = [
        "if (true) {",
        "    var task = new Task(() => {",
        "        var work = 1234;",
        "    });",
        "}",
    ];
    let moved = [
        "if (true) {",
        "        var work = 1234;",
        "    var task = new Task(() => {",
        "    });",
        "}",
    ];
    action_fixture(
        move_lines,
        Up,
        &original,
        &[[3, 1, 3, 1]],
        &moved,
        &[[2, 1, 2, 1]],
    );
}
#[test]
fn move_multiple_groups_and_noop_identical_lines() {
    action_fixture(
        move_lines,
        Down,
        &["a", "b", "c", "d", "e"],
        &[[3, 1, 3, 1], [2, 1, 2, 1]],
        &["a", "d", "b", "c", "e"],
        &[[4, 1, 4, 1], [3, 1, 3, 1]],
    );
    action_fixture(
        move_lines,
        Down,
        &["a", "b", "c", "d", "e", "f"],
        &[[4, 1, 4, 1], [2, 1, 2, 1]],
        &["a", "c", "b", "e", "d", "f"],
        &[[5, 1, 5, 1], [3, 1, 3, 1]],
    );
    action_fixture(
        move_lines,
        Down,
        &["same", "same"],
        &[[1, 3, 1, 3]],
        &["same", "same"],
        &[[2, 3, 2, 3]],
    );
}
#[test]
fn move_mixed_unicode_and_prevent_crlf_coalescence() {
    let source = "α\r\n🦀x\rshort\nz";
    let mut d = Document::from(source);
    let s = sel(&d, [2, 3, 2, 1]);
    let r = move_lines(&mut d, &[s], Down).unwrap();
    assert_eq!(d.to_string(), "α\r\nshort\r🦀x\nz");
    assert_eq!(r.selections, [sel(&d, [3, 3, 3, 1])]);
    assert!(d.undo());
    assert_eq!(d.to_string(), source);
    let source = "a\rX\n\nb";
    let mut d = Document::from(source);
    let s = sel(&d, [2, 2, 2, 1]);
    let r = move_lines(&mut d, &[s], Down).unwrap();
    assert_eq!(d.to_string(), "a\r\r\nX\nb");
    assert_eq!(d.line_count(), 4);
    assert_eq!(r.selections, [sel(&d, [3, 2, 3, 1])]);
    assert!(d.undo());
    assert_eq!(d.to_string(), source);
}
#[test]
fn copy_move_refuse_invalid_and_oversized_spans_without_mutation() {
    let mut d = Document::from("🦀\r\nx");
    for action in [copy_lines as Action, move_lines as Action] {
        assert_eq!(
            action(&mut d, &[Selection::caret(2)], Down),
            Err(Error::Buffer(EditError::InsideCodepoint))
        );
        assert!(!d.can_undo());
    }
    let source = format!("{}\nx", "a".repeat(MAX_COMMAND_BYTES + 1));
    let mut d = Document::from(source.as_str());
    for action in [copy_lines as Action, move_lines as Action] {
        assert_eq!(
            action(&mut d, &[Selection::caret(0)], Down),
            Err(Error::Limit)
        );
        assert_eq!(d.to_string(), source);
        assert!(!d.can_undo());
    }
}

#[test]
fn randomized_mixed_eol_whole_line_actions_match_logical_row_reference() {
    let mut seed = 0x51a0947du32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as usize
    };
    let choices = ["", "α", "🦀", "hello", "x🙂y"];
    for _ in 0..160 {
        let n = 2 + next() % 7;
        let rows = (0..n)
            .map(|_| choices[next() % choices.len()])
            .collect::<Vec<_>>();
        let mut source = String::new();
        for (i, row) in rows.iter().enumerate() {
            source.push_str(row);
            if i + 1 < n {
                let mut eol = ["\n", "\r", "\r\n"][next() % 3];
                if source.ends_with('\r') && eol.starts_with('\n') {
                    eol = "\r\n";
                }
                source.push_str(eol);
            }
        }
        let start = next() % n;
        let ordered_end = start + next() % (n - start);
        let actual_end = if ordered_end > start && rows[ordered_end].is_empty() {
            ordered_end - 1
        } else {
            ordered_end
        };
        for (action, is_copy) in [(copy_lines as Action, true), (move_lines as Action, false)] {
            for direction in [Up, Down] {
                let mut doc = Document::from(source.as_str());
                assert_eq!(doc.line_count(), n, "{source:?}");
                let anchor = doc.line_start_byte(start).unwrap();
                let cursor = doc
                    .position_to_byte(Position {
                        line: ordered_end,
                        utf16_column: rows[ordered_end].encode_utf16().count(),
                    })
                    .unwrap();
                // Preserve orientation even while exercising terminal empty rows.
                let s = Selection {
                    anchor: cursor,
                    cursor: anchor,
                };
                let mut expected = rows.clone();
                if is_copy {
                    let copied = rows[start..=actual_end].to_vec();
                    let insert = if direction == Down {
                        start
                    } else {
                        actual_end + 1
                    };
                    expected.splice(insert..insert, copied);
                } else if direction == Up && start > 0 {
                    expected[start - 1..=actual_end].rotate_left(1);
                } else if direction == Down && ordered_end + 1 < n {
                    expected[start..=actual_end + 1].rotate_right(1);
                }
                let result = action(&mut doc, &[s], direction).unwrap();
                assert_eq!(doc.line_count(),expected.len(),"source {source:?}; direction {direction:?}; start {start} end {ordered_end} copy {is_copy}");
                let got = (0..doc.line_count())
                    .map(|row| doc.line_text(row).unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(got,expected,"source {source:?}; direction {direction:?}; start {start} end {ordered_end} copy {is_copy}");
                for s in result.selections {
                    assert!(doc.byte_to_position(s.anchor).is_ok());
                    assert!(doc.byte_to_position(s.cursor).is_ok());
                }
                if result.changed {
                    assert!(doc.undo());
                    assert_eq!(doc.to_string(), source);
                }
            }
        }
    }
}
