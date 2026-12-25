// Derived from pinned MIT Code-OSS linesOperations.ts and test assertions
// at 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d. Exact reference source,
// SHA/Git provenance, isolated runner, and original LICENSE-Code-OSS.txt
// retained in the separate parity editor packet. This target uses real Fe
// Document and grouped transaction entry points rather than the oracle.
use fe_buffer::{Document, Position};
use fe_editing::{delete_duplicate_lines, join_lines, reverse_lines, Error, LineEditResult, Selection};

type Command = fn(&mut Document, &[Selection]) -> Result<LineEditResult, Error>;
fn at(doc: &Document, line: usize, col: usize) -> usize {
    doc.position_to_byte(Position { line: line - 1, utf16_column: col - 1 }).unwrap()
}
fn selections(doc: &Document, rows: &[[usize; 4]]) -> Vec<Selection> {
    rows.iter().map(|r| Selection { anchor: at(doc, r[0], r[1]), cursor: at(doc, r[2], r[3]) }).collect()
}
fn case(command: Command, before: &str, source: &[[usize; 4]], after: &str, expected: Option<&[[usize; 4]]>) {
    let mut doc = Document::from(before);
    let ranges = selections(&doc, source);
    let got = command(&mut doc, &ranges).unwrap();
    assert_eq!(doc.to_string(), after);
    assert_eq!(got.changed, before != after);
    if let Some(rows) = expected {
        assert_eq!(got.selections, selections(&doc, rows));
    } else {
        assert_eq!(got.selections.len(), 1);
        if ranges[0].is_empty() { assert!(got.selections[0].is_empty()); }
        got.selections[0].to_chars(&doc).unwrap();
    }
    if got.changed {
        assert!(doc.undo());
        assert_eq!(doc.to_string(), before);
        assert!(!doc.is_dirty());
        assert!(!doc.undo());
        assert!(doc.redo());
        assert_eq!(doc.to_string(), after);
    } else {
        assert!(!doc.undo());
    }
}

// case-1: reverses lines
#[test]
fn oracle_case_01() {
    case(
        reverse_lines,
        "alice\nbob\ncharlie",
        &[[1, 1, 1, 1]],
        "charlie\nbob\nalice",
        Some(&[[3, 1, 3, 1]]),
    );
}

// case-2: excludes empty last line
#[test]
fn oracle_case_02() {
    case(
        reverse_lines,
        "alice\nbob\ncharlie\n",
        &[[1, 1, 1, 1]],
        "charlie\nbob\nalice\n",
        Some(&[[3, 1, 3, 1]]),
    );
}

// case-3: updates cursor
#[test]
fn oracle_case_03() {
    case(
        reverse_lines,
        "alice\nbob\ncharlie",
        &[[3, 3, 3, 3]],
        "charlie\nbob\nalice",
        Some(&[[1, 3, 1, 3]]),
    );
}

// case-4: preserves cursor on empty last line
#[test]
fn oracle_case_04() {
    case(
        reverse_lines,
        "alice\nbob\ncharlie\n",
        &[[4, 1, 4, 1]],
        "charlie\nbob\nalice\n",
        Some(&[[4, 1, 4, 1]]),
    );
}

// case-5: does not duplicate a line when another cursor is on the empty last line
#[test]
fn oracle_case_05() {
    case(
        reverse_lines,
        "alice\nbob\ncharlie\n",
        &[[1, 1, 2, 4], [4, 1, 4, 1]],
        "bob\nalice\ncharlie\n",
        Some(&[[2, 1, 1, 4], [4, 1, 4, 1]]),
    );
}

// case-6: is a no-op on an empty document
#[test]
fn oracle_case_06() {
    case(
        reverse_lines,
        "",
        &[[1, 1, 1, 1]],
        "",
        Some(&[[1, 1, 1, 1]]),
    );
}

// case-7: preserves selected text when selections do not span lines
#[test]
fn oracle_case_07() {
    case(
        reverse_lines,
        "alice\nbob\ncharlie\n",
        &[[1, 1, 1, 3], [2, 1, 2, 4], [3, 1, 3, 5]],
        "alice\nbob\ncharlie\n",
        Some(&[[1, 1, 1, 3], [2, 1, 2, 4], [3, 1, 3, 5]]),
    );
}

// case-8: reverses lines within selection
#[test]
fn oracle_case_08() {
    case(
        reverse_lines,
        "line1\nline2\nline3\nline4\nline5",
        &[[2, 1, 4, 6]],
        "line1\nline4\nline3\nline2\nline5",
        Some(&[[4, 1, 2, 6]]),
    );
}

// case-9: reverses lines within partial selection
#[test]
fn oracle_case_09() {
    case(
        reverse_lines,
        "line1\nline2\nline3\nline4\nline5",
        &[[2, 3, 4, 3]],
        "line1\nline4\nline3\nline2\nline5",
        Some(&[[4, 3, 2, 3]]),
    );
}

// case-10: reverses lines with multiple selections
#[test]
fn oracle_case_10() {
    case(
        reverse_lines,
        "line1\nline2\nline3\nline4\nline5\nline6",
        &[[1, 1, 2, 6], [4, 1, 5, 6]],
        "line2\nline1\nline3\nline5\nline4\nline6",
        Some(&[[2, 1, 1, 6], [5, 1, 4, 6]]),
    );
}

// case-11: updates selection positions after reversal
#[test]
fn oracle_case_11() {
    case(
        reverse_lines,
        "line1\nline2\nline3\nline4",
        &[[1, 2, 3, 3]],
        "line3\nline2\nline1\nline4",
        Some(&[[3, 2, 1, 3]]),
    );
}

// case-12: applies to whole document when selection is single line
#[test]
fn oracle_case_12() {
    case(
        reverse_lines,
        "line1\nline2\nline3",
        &[[2, 1, 2, 6]],
        "line3\nline2\nline1",
        Some(&[[2, 1, 2, 6]]),
    );
}

// case-13: excludes end line when selection ends at column 1
#[test]
fn oracle_case_13() {
    case(
        reverse_lines,
        "line1\nline2\nline3\nline4\nline5",
        &[[2, 1, 4, 1]],
        "line1\nline3\nline2\nline4\nline5",
        Some(&[[3, 1, 4, 1]]),
    );
}

// case-14: applies to whole document when selection is single line
#[test]
fn oracle_case_14() {
    case(
        reverse_lines,
        "omicron\nbeta\nalpha",
        &[[2, 1, 2, 4]],
        "alpha\nbeta\nomicron",
        Some(&[[2, 1, 2, 4]]),
    );
}

// case-15: should remove duplicate lines within selection
#[test]
fn oracle_case_15() {
    case(
        delete_duplicate_lines,
        "alpha\nbeta\nbeta\nbeta\nalpha\nomicron",
        &[[1, 3, 6, 4]],
        "alpha\nbeta\nomicron",
        Some(&[[1, 1, 3, 8]]),
    );
}

// case-16: should remove duplicate lines
#[test]
fn oracle_case_16() {
    case(
        delete_duplicate_lines,
        "alpha\nbeta\nbeta\nbeta\nalpha\nomicron",
        &[[1, 1, 1, 1]],
        "alpha\nbeta\nomicron",
        None,
    );
}

// case-17: should remove duplicate lines in multiple selections
#[test]
fn oracle_case_17() {
    case(
        delete_duplicate_lines,
        "alpha\nbeta\nbeta\nomicron\n\nalpha\nalpha\nbeta",
        &[[1, 2, 4, 3], [6, 2, 8, 3]],
        "alpha\nbeta\nomicron\n\nalpha\nbeta",
        Some(&[[1, 1, 3, 8], [5, 1, 6, 5]]),
    );
}

// case-18: applies to whole document when selection is single line
#[test]
fn oracle_case_18() {
    case(
        delete_duplicate_lines,
        "alpha\nbeta\nalpha\nomicron",
        &[[2, 1, 2, 2]],
        "alpha\nbeta\nomicron",
        None,
    );
}

// case-19: should join lines and insert space if necessary
#[test]
fn oracle_case_19() {
    case(
        join_lines,
        "hello\nworld\nhello \nworld\nhello\t\t\n\tworld\nhello   \n\tworld\n\n\nhello world",
        &[[1, 2, 1, 2]],
        "hello world\nhello \nworld\nhello\t\t\n\tworld\nhello   \n\tworld\n\n\nhello world",
        Some(&[[1, 6, 1, 6]]),
    );
}

// case-20: should join lines and insert space if necessary
#[test]
fn oracle_case_20() {
    case(
        join_lines,
        "hello world\nhello \nworld\nhello\t\t\n\tworld\nhello   \n\tworld\n\n\nhello world",
        &[[2, 2, 2, 2]],
        "hello world\nhello world\nhello\t\t\n\tworld\nhello   \n\tworld\n\n\nhello world",
        Some(&[[2, 7, 2, 7]]),
    );
}

// case-21: should join lines and insert space if necessary
#[test]
fn oracle_case_21() {
    case(
        join_lines,
        "hello world\nhello world\nhello\t\t\n\tworld\nhello   \n\tworld\n\n\nhello world",
        &[[3, 2, 3, 2]],
        "hello world\nhello world\nhello world\nhello   \n\tworld\n\n\nhello world",
        Some(&[[3, 7, 3, 7]]),
    );
}

// case-22: should join lines and insert space if necessary
#[test]
fn oracle_case_22() {
    case(
        join_lines,
        "hello world\nhello world\nhello world\nhello   \n\tworld\n\n\nhello world",
        &[[4, 2, 5, 3]],
        "hello world\nhello world\nhello world\nhello world\n\n\nhello world",
        Some(&[[4, 2, 4, 8]]),
    );
}

// case-23: should join lines and insert space if necessary
#[test]
fn oracle_case_23() {
    case(
        join_lines,
        "hello world\nhello world\nhello world\nhello world\n\n\nhello world",
        &[[5, 1, 7, 3]],
        "hello world\nhello world\nhello world\nhello world\nhello world",
        Some(&[[5, 1, 5, 3]]),
    );
}

// case-24: #50471 Join lines at the end of document
#[test]
fn oracle_case_24() {
    case(
        join_lines,
        "hello\nworld",
        &[[2, 1, 2, 1]],
        "hello\nworld",
        Some(&[[2, 6, 2, 6]]),
    );
}

// case-25: should work in multi cursor mode
#[test]
fn oracle_case_25() {
    case(
        join_lines,
        "hello\nworld\nhello \nworld\nhello\t\t\n\tworld\nhello   \n\tworld\n\n\nhello world",
        &[[5, 2, 5, 2], [1, 2, 1, 2], [3, 2, 4, 2], [5, 4, 6, 3], [7, 5, 8, 4], [10, 1, 10, 1]],
        "hello world\nhello world\nhello world\nhello world\n\nhello world",
        Some(&[[3, 4, 3, 8], [1, 6, 1, 6], [2, 2, 2, 8], [4, 5, 4, 9], [6, 1, 6, 1]]),
    );
}

// case-26: should push undo stop
#[test]
fn oracle_case_26() {
    case(
        join_lines,
        "hello my dear\nworld",
        &[[1, 14, 1, 14]],
        "hello my dear world",
        Some(&[[1, 14, 1, 14]]),
    );
}

// case-27: unicode caret with trailing EOL
#[test]
fn oracle_case_27() {
    case(
        reverse_lines,
        "甲🦀\nét\n",
        &[[1, 4, 1, 4]],
        "ét\n甲🦀\n",
        Some(&[[2, 4, 2, 4]]),
    );
}

// case-28: backward range ending at column one
#[test]
fn oracle_case_28() {
    case(
        reverse_lines,
        "a\n螢🐈\nxyz\n",
        &[[3, 1, 1, 1]],
        "螢🐈\na\nxyz\n",
        Some(&[[3, 1, 2, 1]]),
    );
}

// case-29: nonadjacent bites with retained middle
#[test]
fn oracle_case_29() {
    case(
        reverse_lines,
        "a\na💡\nx\n\tb\nyz",
        &[[5, 3, 4, 1], [2, 4, 1, 1]],
        "a💡\na\nx\nyz\n\tb",
        Some(&[[4, 3, 5, 1], [1, 4, 2, 1]]),
    );
}

// case-30: space and tab not equal
#[test]
fn oracle_case_30() {
    case(
        delete_duplicate_lines,
        "a\na\n a\n\ta\n\n",
        &[[1, 1, 6, 1]],
        "a\n a\n\ta\n",
        Some(&[[1, 1, 4, 1]]),
    );
}

// case-31: combining sequence not normalized
#[test]
fn oracle_case_31() {
    case(
        delete_duplicate_lines,
        "é\né\né",
        &[[1, 1, 3, 2]],
        "é\né",
        Some(&[[1, 1, 2, 3]]),
    );
}

// case-32: astral and visual indentation
#[test]
fn oracle_case_32() {
    case(
        join_lines,
        "🐈é\n\t\t 世界\n",
        &[[1, 3, 1, 3]],
        "🐈é 世界\n",
        Some(&[[1, 5, 1, 5]]),
    );
}

// case-33: white-space-only interior lines
#[test]
fn oracle_case_33() {
    case(
        join_lines,
        "a  \n \t\n𐐨\nz",
        &[[1, 1, 3, 3]],
        "a 𐐨\nz",
        Some(&[[1, 1, 1, 5]]),
    );
}

// case-34: unicode caret with trailing EOL
#[test]
fn oracle_case_34() {
    case(
        reverse_lines,
        "甲🦀\r\nét\r\n",
        &[[1, 4, 1, 4]],
        "ét\r\n甲🦀\r\n",
        Some(&[[2, 4, 2, 4]]),
    );
}

// case-35: backward range ending at column one
#[test]
fn oracle_case_35() {
    case(
        reverse_lines,
        "a\r\n螢🐈\r\nxyz\r\n",
        &[[3, 1, 1, 1]],
        "螢🐈\r\na\r\nxyz\r\n",
        Some(&[[3, 1, 2, 1]]),
    );
}

// case-36: nonadjacent bites with retained middle
#[test]
fn oracle_case_36() {
    case(
        reverse_lines,
        "a\r\na💡\r\nx\r\n\tb\r\nyz",
        &[[5, 3, 4, 1], [2, 4, 1, 1]],
        "a💡\r\na\r\nx\r\nyz\r\n\tb",
        Some(&[[4, 3, 5, 1], [1, 4, 2, 1]]),
    );
}

// case-37: space and tab not equal
#[test]
fn oracle_case_37() {
    case(
        delete_duplicate_lines,
        "a\r\na\r\n a\r\n\ta\r\n\r\n",
        &[[1, 1, 6, 1]],
        "a\r\n a\r\n\ta\r\n",
        Some(&[[1, 1, 4, 1]]),
    );
}

// case-38: combining sequence not normalized
#[test]
fn oracle_case_38() {
    case(
        delete_duplicate_lines,
        "é\r\né\r\né",
        &[[1, 1, 3, 2]],
        "é\r\né",
        Some(&[[1, 1, 2, 3]]),
    );
}

// case-39: astral and visual indentation
#[test]
fn oracle_case_39() {
    case(
        join_lines,
        "🐈é\r\n\t\t 世界\r\n",
        &[[1, 3, 1, 3]],
        "🐈é 世界\r\n",
        Some(&[[1, 5, 1, 5]]),
    );
}

// case-40: white-space-only interior lines
#[test]
fn oracle_case_40() {
    case(
        join_lines,
        "a  \r\n \t\r\n𐐨\r\nz",
        &[[1, 1, 3, 3]],
        "a 𐐨\r\nz",
        Some(&[[1, 1, 1, 5]]),
    );
}

#[test]
fn actual_tracked_cursor_is_clamped_in_utf16_after_whole_document_deduplication() {
    case(delete_duplicate_lines, "🦀\na\na", &[[3, 2, 3, 2]], "🦀\na", Some(&[[2, 2, 2, 2]]));
    case(delete_duplicate_lines, "a\nb\na", &[[2, 1, 2, 2]], "a\nb", Some(&[[2, 1, 2, 2]]));
}
#[test]
fn primary_first_nonmonotonic_dedup_selections_and_cr_only_source() {
    case(
        delete_duplicate_lines, "a\ra\rb\rx\ry\ry",
        &[[4, 1, 6, 2], [1, 1, 3, 2]], "a\rb\rx\ry",
        Some(&[[3, 1, 4, 2], [1, 1, 2, 2]]),
    );
    case(reverse_lines, "a\rb\r", &[[1, 1, 1, 1]], "b\ra\r", Some(&[[2, 1, 2, 1]]));
    case(join_lines, "a\r\tb", &[[1, 1, 1, 1]], "a b", Some(&[[1, 2, 1, 2]]));
}
#[test]
fn unsafe_mixed_or_overlapping_ranges_are_not_mutated() {
    let mut document = Document::from("one\r\ntwo\nthree");
    assert_eq!(reverse_lines(&mut document, &[Selection::caret(0)]), Err(Error::MixedLineEndings));
    assert_eq!(document.to_string(), "one\r\ntwo\nthree");
    assert!(!document.undo());
    let mut document = Document::from("one\ntwo\nthree");
    let s = selections(&document, &[[1, 1, 2, 2], [2, 3, 3, 2]]);
    assert!(reverse_lines(&mut document, &s).is_err());
    assert_eq!(document.to_string(), "one\ntwo\nthree");
    assert!(!document.undo());
}
#[test]
fn bounded_source_preflight_rejects_oversized_ranges_and_crlf_interior() {
    let large = "x".repeat(fe_editing::MAX_COMMAND_BYTES + 1);
    let mut doc = Document::from(large.as_str());
    assert_eq!(reverse_lines(&mut doc, &[Selection::caret(0)]), Err(Error::Limit));
    assert_eq!(doc.len_bytes(), large.len());
    assert!(!doc.undo());
    let mut doc = Document::from("a\r\nb");
    assert!(join_lines(&mut doc, &[Selection::caret(2)]).is_err());
    assert_eq!(doc.to_string(), "a\r\nb");
    assert!(!doc.undo());
}
