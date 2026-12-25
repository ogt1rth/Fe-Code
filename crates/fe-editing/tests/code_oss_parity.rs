// Copyright (c) 2015 - present Microsoft Corporation.
// Licensed under the MIT License; see ../LICENSE-Code-OSS.txt.
// Adapted from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d
// shiftCommand.test.ts, lineCommentCommand.test.ts, bracketMatching.test.ts,
// controller/cursor.test.ts. Source UTF-16 1-based coordinates converted via
// the Fe Code document API. No upstream runtime/tokenization fixture copied.
use fe_buffer::{Document, Position};
use fe_editing::*;
use fe_syntax::Highlighter;

fn sel(doc: &Document, a: (usize, usize), c: (usize, usize)) -> Selection {
    let p = |(line, column): (usize, usize)| {
        doc.position_to_byte(Position {
            line: line - 1,
            utf16_column: column - 1,
        })
        .unwrap()
    };
    Selection {
        anchor: p(a),
        cursor: p(c),
    }
}
fn check_shift(
    before: &[&str],
    a: (usize, usize),
    c: (usize, usize),
    expected: &[&str],
    ea: (usize, usize),
    ec: (usize, usize),
    unshift: bool,
) {
    let initial = before.join("\n");
    let mut doc = Document::from(initial.as_str());
    let selection = sel(&doc, a, c);
    let opts = IndentOptions {
        insert_spaces: false,
        ..IndentOptions::default()
    };
    let out = if unshift {
        outdent(&mut doc, selection, opts)
    } else {
        indent(&mut doc, selection, opts)
    }
    .unwrap();
    assert_eq!(doc.to_string(), expected.join("\n"));
    assert_eq!(out.selection, sel(&doc, ea, ec));
    if out.changed {
        assert!(doc.undo());
        assert_eq!(doc.to_string(), initial);
        assert!(!doc.is_dirty());
    }
}
#[test]
fn shift_without_selection_and_backward_selection_bug_9503() {
    let before = [
        "My First Line",
        "\t\tMy Second Line",
        "    Third Line",
        "",
        "123",
    ];
    let after = [
        "\tMy First Line",
        "\t\tMy Second Line",
        "    Third Line",
        "",
        "123",
    ];
    check_shift(&before, (1, 1), (1, 1), &after, (1, 2), (1, 2), false);
    check_shift(&before, (1, 3), (1, 1), &after, (1, 4), (1, 1), false);
    check_shift(&before, (1, 1), (1, 3), &after, (1, 1), (1, 4), false);
    check_shift(&before, (1, 1), (2, 1), &after, (1, 1), (2, 1), false);
}
#[test]
fn shift_two_lines_and_skip_empty_issue_1120() {
    let before = [
        "My First Line",
        "\t\tMy Second Line",
        "    Third Line",
        "",
        "123",
    ];
    check_shift(
        &before,
        (1, 2),
        (2, 2),
        &[
            "\tMy First Line",
            "\t\t\tMy Second Line",
            "    Third Line",
            "",
            "123",
        ],
        (1, 3),
        (2, 2),
        false,
    );
    check_shift(
        &before,
        (1, 1),
        (5, 2),
        &[
            "\tMy First Line",
            "\t\t\tMy Second Line",
            "\t\tThird Line",
            "",
            "\t123",
        ],
        (1, 1),
        (5, 3),
        false,
    );
    check_shift(
        &before,
        (4, 1),
        (5, 1),
        &[
            "My First Line",
            "\t\tMy Second Line",
            "    Third Line",
            "\t",
            "123",
        ],
        (4, 1),
        (5, 1),
        false,
    );
}
#[test]
fn unshift_single_and_multiple_lines() {
    let before = [
        "My First Line",
        "\t\tMy Second Line",
        "    Third Line",
        "",
        "123",
    ];
    let after = [
        "My First Line",
        "\tMy Second Line",
        "    Third Line",
        "",
        "123",
    ];
    check_shift(&before, (1, 1), (2, 1), &before, (1, 1), (2, 1), true);
    check_shift(&before, (1, 2), (2, 2), &after, (1, 2), (2, 2), true);
    check_shift(&before, (2, 3), (2, 1), &after, (2, 2), (2, 1), true);
}
fn check_comment(
    before: &[&str],
    a: (usize, usize),
    c: (usize, usize),
    after: &[&str],
    ea: (usize, usize),
    ec: (usize, usize),
) {
    let initial = before.join("\n");
    let mut d = Document::from(initial.as_str());
    let selection = sel(&d, a, c);
    let out = line_comment(
        &mut d,
        selection,
        CommentSpec {
            marker: "!@#",
            no_indent: false,
        },
        CommentOptions::default(),
        CommentMode::Toggle,
    )
    .unwrap();
    assert_eq!(d.to_string(), after.join("\n"));
    assert_eq!(out.selection, sel(&d, ea, ec));
    assert!(out.changed);
    assert!(d.undo());
    assert_eq!(d.to_string(), initial);
}
#[test]
fn single_line_comment_and_toggle() {
    check_comment(
        &["some text", "\tsome more text"],
        (1, 1),
        (1, 1),
        &["!@# some text", "\tsome more text"],
        (1, 5),
        (1, 5),
    );
    check_comment(
        &["!@# first", "\tsecond line"],
        (1, 4),
        (1, 4),
        &["first", "\tsecond line"],
        (1, 1),
        (1, 1),
    );
    check_comment(
        &["\t !@#first", "\tsecond line"],
        (1, 1),
        (1, 1),
        &["\t first", "\tsecond line"],
        (1, 1),
        (1, 1),
    );
}
#[test]
fn detects_indent_and_ignores_whitespace_lines() {
    check_comment(
        &["\tsome text", "    some more text"],
        (2, 2),
        (1, 1),
        &["\t!@# some text", "    !@# some more text"],
        (2, 2),
        (1, 1),
    );
    check_comment(
        &["\tsome text", "\t   ", "", "\tsome more text"],
        (4, 2),
        (1, 1),
        &["\t!@# some text", "\t   ", "", "\t!@# some more text"],
        (4, 2),
        (1, 1),
    );
    check_comment(
        &["\t!@# some text", "\t   ", "\t\t!@# some more text"],
        (3, 2),
        (1, 1),
        &["\tsome text", "\t   ", "\t\tsome more text"],
        (3, 2),
        (1, 1),
    );
}
#[test]
fn only_whitespace_and_line_boundary_selection() {
    check_comment(
        &["\t    ", "\t", "\t\tsome more text"],
        (3, 1),
        (1, 1),
        &["\t!@#     ", "\t!@# ", "\t\tsome more text"],
        (3, 1),
        (1, 1),
    );
    check_comment(
        &["first", "", "\tsecond line"],
        (2, 1),
        (2, 1),
        &["first", "!@# ", "\tsecond line"],
        (2, 5),
        (2, 5),
    );
    check_comment(
        &["first", "\tsecond line", "third line"],
        (2, 1),
        (1, 1),
        &["!@# first", "\tsecond line", "third line"],
        (2, 1),
        (1, 5),
    );
}
#[test]
fn toggle_multiple_lines_selection_direction() {
    check_comment(
        &["first", "\tsecond line", "third line"],
        (2, 4),
        (1, 1),
        &["!@# first", "!@# \tsecond line", "third line"],
        (2, 8),
        (1, 5),
    );
    check_comment(
        &["!@# first", "!@# \tsecond line", "third line"],
        (2, 7),
        (1, 4),
        &["first", "\tsecond line", "third line"],
        (2, 3),
        (1, 1),
    );
}
#[test]
fn jump_to_matching_and_enclosing_brackets() {
    let doc = Document::from("var x = (3 + (5-7)) + ((5+3)+5);");
    let mut h = Highlighter::new();
    for (at, expected) in [(20, 9), (9, 19), (19, 9), (23, 31), (31, 23)] {
        let m = matching_bracket(&doc, at - 1, Language::Plain, &mut h)
            .unwrap()
            .unwrap();
        assert_eq!(m.target, expected - 1);
    }
    let doc=Document::from("const x = {\n    something: [0, 1, 2],\n    another: true,\n    somethingmore: [0, 2, 4]\n};");
    let caret = sel(&doc, (3, 5), (3, 5)).cursor;
    let result = matching_bracket(&doc, caret, Language::TypeScript, &mut h)
        .unwrap()
        .unwrap();
    assert_eq!(
        doc.byte_to_position(result.target).unwrap(),
        Position {
            line: 4,
            utf16_column: 0
        }
    );
}
fn type_text(state: &mut AutoCloseState, doc: &mut Document, sel: &mut Selection, text: &str) {
    for ch in text.chars() {
        *sel = state
            .type_character(doc, *sel, Language::TypeScript, ch, SyntaxRegion::Code)
            .unwrap()
            .selection;
    }
}
#[test]
fn nested_autoclose_instances_issue_37315_and_only_generated_deletion_118270() {
    let mut d = Document::from("\ny=();");
    let mut state = AutoCloseState::default();
    let mut selection = Selection::caret(0);
    type_text(&mut state, &mut d, &mut selection, "x=((");
    assert_eq!(d.line_text(0).as_deref(), Some("x=(())"));
    type_text(&mut state, &mut d, &mut selection, "))");
    assert_eq!(d.line_text(0).as_deref(), Some("x=(())"));
    let mut d = Document::from("\ny=();");
    let mut state = AutoCloseState::default();
    let mut selection = Selection::caret(0);
    type_text(&mut state, &mut d, &mut selection, "x=(asd");
    assert_eq!(d.line_text(0).as_deref(), Some("x=(asd)"));
    for _ in 0..3 {
        selection = state.backspace(&mut d, selection).unwrap().selection;
    }
    assert_eq!(d.line_text(0).as_deref(), Some("x=()"));
    let _ = state.backspace(&mut d, selection).unwrap();
    assert_eq!(d.line_text(0).as_deref(), Some("x="));
    let position = sel(&d, (2, 4), (2, 4));
    let _ = state.backspace(&mut d, position).unwrap();
    assert_eq!(d.line_text(1).as_deref(), Some("y=);"));
}
#[test]
fn quote_word_policy_and_backtick_issue_61070() {
    for quote in ['\'', '"'] {
        let mut d = Document::from("teste1 = teste");
        let mut state = AutoCloseState::default();
        let at = Selection::caret(d.len_bytes());
        state
            .type_character(&mut d, at, Language::TypeScript, quote, SyntaxRegion::Code)
            .unwrap();
        assert_eq!(d.to_string(), format!("teste1 = teste{quote}"));
    }
    let mut d = Document::from("const markup = highlight");
    let mut state = AutoCloseState::default();
    let at = Selection::caret(d.len_bytes());
    state
        .type_character(&mut d, at, Language::TypeScript, '`', SyntaxRegion::Code)
        .unwrap();
    assert_eq!(d.to_string(), "const markup = highlight``");
}
