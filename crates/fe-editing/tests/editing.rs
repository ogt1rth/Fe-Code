use fe_buffer::Document;
use fe_editing::*;
use fe_syntax::Highlighter;

#[test]
fn grouped_preserves_unicode_and_mixed_line_endings() {
    let text = "🙂\r\n\t犬\r\n\n  é\rfinal";
    let mut d = Document::from(text);
    let selection = Selection {
        anchor: 0,
        cursor: d.len_bytes(),
    };
    let r = indent(&mut d, selection, IndentOptions::default()).unwrap();
    assert_eq!(d.to_string(), "    🙂\r\n        犬\r\n\n    é\r    final");
    assert_eq!(
        r.selection,
        Selection {
            anchor: 0,
            cursor: d.len_bytes()
        }
    );
    assert!(d.undo());
    assert_eq!(d.to_string(), text);
    assert!(!d.is_dirty());
    assert!(d.redo());
    let r = outdent(&mut d, r.selection, IndentOptions::default()).unwrap();
    assert!(r.changed);
    assert!(d.undo());
    assert_eq!(d.to_string(), "    🙂\r\n        犬\r\n\n    é\r    final");
}
#[test]
fn indentation_at_previous_tab_stop_and_non_tab_stop() {
    let mut d = Document::from("   x\n  \ty");
    let all = Selection {
        anchor: 0,
        cursor: d.len_bytes(),
    };
    let r = indent(&mut d, all, IndentOptions::default()).unwrap();
    assert_eq!(d.to_string(), "    x\n        y");
    outdent(&mut d, r.selection, IndentOptions::default()).unwrap();
    assert_eq!(d.to_string(), "x\n    y");
    let mut d = Document::from(" \tx");
    let r = Selection::caret(2);
    outdent(
        &mut d,
        r,
        IndentOptions {
            use_tab_stops: false,
            ..IndentOptions::default()
        },
    )
    .unwrap();
    assert_eq!(d.to_string(), "x");
}
#[test]
fn python_comment_align_and_uncomment_with_one_undo() {
    let mut d = Document::from("    print('犬')\n        x = 2\n\n");
    let original = d.to_string();
    let selection = Selection {
        anchor: 0,
        cursor: d.len_bytes(),
    };
    let r = toggle_line_comment(
        &mut d,
        selection,
        Language::Python,
        CommentOptions::default(),
    )
    .unwrap();
    assert_eq!(d.to_string(), "    # print('犬')\n    #     x = 2\n\n");
    assert!(d.undo());
    assert_eq!(d.to_string(), original);
    assert!(!d.can_undo());
    assert!(d.redo());
    let r = toggle_line_comment(
        &mut d,
        r.selection,
        Language::Python,
        CommentOptions::default(),
    )
    .unwrap();
    assert!(r.changed);
    assert_eq!(d.to_string(), original);
}
#[test]
fn invalid_inputs_are_atomic_and_work_is_bounded() {
    let mut d = Document::from("🙂\r\n");
    for at in [1, 5, d.len_bytes() + 1] {
        let selection = Selection::caret(at);
        assert!(indent(&mut d, selection, IndentOptions::default()).is_err());
        assert_eq!(d.to_string(), "🙂\r\n");
        assert!(!d.is_dirty());
    }
    let mut d = Document::from("\t".repeat(MAX_COMMAND_BYTES / 2) + "x");
    let opts = IndentOptions {
        tab_size: 32,
        ..IndentOptions::default()
    };
    assert_eq!(indent(&mut d, Selection::caret(0), opts), Err(Error::Limit));
    assert!(!d.is_dirty());
    assert_eq!(
        toggle_line_comment(
            &mut d,
            Selection::caret(0),
            Language::Plain,
            CommentOptions::default()
        ),
        Err(Error::UnsupportedLanguage)
    );
}
#[test]
fn syntax_aware_brackets_ignore_comment_and_string_and_unicode_ranges() {
    let text = "fn main() { let s = \"🙂}\"; /* ] */ let a = [1,2]; }";
    let mut h = Highlighter::new();
    let d = Document::from(text);
    let open = text.find('{').unwrap();
    let close = text.rfind('}').unwrap();
    let result = matching_bracket(&d, open, Language::Rust, &mut h)
        .unwrap()
        .unwrap();
    assert_eq!(
        (result.open, result.close, result.target),
        (open, close, close)
    );
    let result = matching_bracket(&d, close + 1, Language::Rust, &mut h)
        .unwrap()
        .unwrap();
    assert_eq!(result.target, open);
    let doc = Document::from("([)]");
    assert_eq!(
        matching_bracket(&doc, 0, Language::Plain, &mut h).unwrap(),
        None
    );
    let doc = Document::from("x".repeat(MAX_BRACKET_BYTES + 1));
    assert_eq!(
        matching_bracket(&doc, 0, Language::Rust, &mut h),
        Err(Error::Limit)
    );
}
#[test]
fn auto_surround_and_utf8_selection_and_grouped_undo() {
    let mut d = Document::from("犬🙂");
    let mut s = AutoCloseState::default();
    let len = d.len_bytes();
    let r = s
        .type_character(
            &mut d,
            Selection {
                anchor: len,
                cursor: 0,
            },
            Language::Rust,
            '(',
            SyntaxRegion::Code,
        )
        .unwrap();
    assert_eq!(d.to_string(), "(犬🙂)");
    assert_eq!(
        r.selection,
        Selection {
            anchor: len + 1,
            cursor: 1
        }
    );
    assert_eq!(r.selection.to_chars(&d).unwrap(), (3, 1));
    assert!(d.undo());
    assert_eq!(d.to_string(), "犬🙂");
}
#[test]
fn autoclose_before_word_unknown_and_exact_external_edit_remaps() {
    let mut d = Document::from("word");
    let mut s = AutoCloseState::default();
    let r = s
        .type_character(
            &mut d,
            Selection::caret(0),
            Language::Rust,
            '(',
            SyntaxRegion::Code,
        )
        .unwrap();
    assert_eq!(d.to_string(), "(word");
    assert_eq!(r.selection, Selection::caret(1));
    let mut d = Document::new();
    s.clear();
    s.type_character(
        &mut d,
        Selection::caret(0),
        Language::Rust,
        '(',
        SyntaxRegion::Unknown,
    )
    .unwrap();
    assert_eq!(d.to_string(), "(");
    let mut d = Document::new();
    s.clear();
    s.type_character(
        &mut d,
        Selection::caret(0),
        Language::Rust,
        '(',
        SyntaxRegion::Code,
    )
    .unwrap();
    assert_eq!(d.to_string(), "()");
    d.replace_bytes(0..0, "x").unwrap();
    s.type_character(
        &mut d,
        Selection::caret(2),
        Language::Rust,
        ')',
        SyntaxRegion::Code,
    )
    .unwrap();
    assert_eq!(d.to_string(), "x()");
    let mut d = Document::new();
    s.clear();
    s.type_character(
        &mut d,
        Selection::caret(0),
        Language::Rust,
        '(',
        SyntaxRegion::Code,
    )
    .unwrap();
    d.replace_bytes(1..1, "a").unwrap();
    d.replace_bytes(2..2, "b").unwrap(); // skipped two epochs, cannot safely replay
    s.type_character(
        &mut d,
        Selection::caret(3),
        Language::Rust,
        ')',
        SyntaxRegion::Code,
    )
    .unwrap();
    assert_eq!(d.to_string(), "(ab))");
}
#[test]
fn autoclose_context_tracks_actual_syntax() {
    let text = "let s = \"hello\"; // comment\nlet n = 42;";
    let d = Document::from(text);
    let mut h = Highlighter::new();
    assert_eq!(
        syntax_region(&d, text.find("hello").unwrap() + 1, Language::Rust, &mut h),
        SyntaxRegion::String
    );
    assert_eq!(
        syntax_region(
            &d,
            text.find("comment").unwrap() + 1,
            Language::Rust,
            &mut h
        ),
        SyntaxRegion::Comment
    );
    assert_eq!(
        syntax_region(&d, text.find("42").unwrap(), Language::Rust, &mut h),
        SyntaxRegion::Code
    );
    let mut d = Document::from("let s = \"hello\"");
    let at = d.to_string().find("hello").unwrap() + 1;
    let mut s = AutoCloseState::default();
    s.type_character(
        &mut d,
        Selection::caret(at),
        Language::Rust,
        '"',
        SyntaxRegion::String,
    )
    .unwrap();
    assert_eq!(d.to_string(), "let s = \"h\"ello\"");
}
#[test]
fn backspace_crlf_and_pair_does_not_split_scalar() {
    let mut d = Document::from("🙂\r\n犬");
    let mut s = AutoCloseState::default();
    let r = s.backspace(&mut d, Selection::caret(6)).unwrap();
    assert_eq!(d.to_string(), "🙂犬");
    assert_eq!(r.selection, Selection::caret(4));
    let r = s.backspace(&mut d, r.selection).unwrap();
    assert_eq!(d.to_string(), "犬");
    assert_eq!(r.selection, Selection::caret(0));
    assert!(d.undo());
    let mut d = Document::from("\rX\n");
    let r = s.backspace(&mut d, Selection::caret(2)).unwrap();
    assert_eq!(d.to_string(), "\r\n");
    assert_eq!(r.selection, Selection::caret(0));
}

#[test]
fn incomplete_string_and_comment_never_assumed_code_or_matched() {
    let mut h = Highlighter::new();
    for (lang, text) in [
        (Language::Rust, "let s = \"unfinished"),
        (Language::TypeScript, "const s = \"unfinished"),
        (Language::TypeScript, "const s = `something ${t1}"),
        (Language::Rust, "/* unclosed"),
        (Language::Python, "s = \"\"\"unfinished"),
    ] {
        let d = Document::from(text);
        assert_ne!(
            syntax_region(&d, d.len_bytes(), lang, &mut h),
            SyntaxRegion::Code,
            "{text:?}"
        );
    }
    let d = Document::from("/* { unclosed");
    assert_eq!(
        matching_bracket(&d, 3, Language::Rust, &mut h),
        Err(Error::SyntaxUnavailable)
    );
    let text = "{\"{\": 1, \"value\": [1,2]}";
    let d = Document::from(text);
    let pair = matching_bracket(&d, 0, Language::Json, &mut h)
        .unwrap()
        .unwrap();
    assert_eq!(pair.close, text.len() - 1);
}
#[test]
fn generated_pairs_clear_through_undo_redo_even_same_revision() {
    let mut d = Document::new();
    let mut auto = AutoCloseState::default();
    auto.type_character(
        &mut d,
        Selection::caret(0),
        Language::Rust,
        '(',
        SyntaxRegion::Code,
    )
    .unwrap();
    let before = d.revision();
    assert!(d.undo());
    assert!(d.redo());
    assert_eq!(d.revision(), before);
    assert!(!auto
        .handles_character(
            &d,
            Selection::caret(1),
            Language::Rust,
            ')',
            SyntaxRegion::Code
        )
        .unwrap());
    assert!(!auto.handles_backspace(&d, Selection::caret(1)).unwrap());
}
