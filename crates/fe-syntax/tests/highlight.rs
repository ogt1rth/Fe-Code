use fe_syntax::{
    Highlighter, Language, LimitReason, Outcome, Token, TokenKind, MAX_BYTES, MAX_LINES,
    MAX_LINE_BYTES,
};
fn check_tokens(text: &str, tokens: &[Token]) {
    let mut cursor = 0;
    for token in tokens {
        assert_eq!(token.range.start, cursor);
        assert!(token.range.start < token.range.end && token.range.end <= text.len());
        assert!(text.is_char_boundary(token.range.start) && text.is_char_boundary(token.range.end));
        cursor = token.range.end;
    }
    assert_eq!(cursor, text.len());
}
fn kind_at(tokens: &[Token], offset: usize) -> TokenKind {
    tokens
        .iter()
        .find(|t| t.range.contains(&offset))
        .unwrap()
        .kind
}
fn check_case(lang: Language, text: &str, expect: &[(&str, TokenKind)]) {
    let mut h = Highlighter::new();
    let tokens = h.highlight(lang, text);
    check_tokens(text, tokens);
    for (substr, kind) in expect {
        let offset = text.find(substr).unwrap();
        assert_eq!(
            kind_at(tokens, offset),
            *kind,
            "{lang:?}: {substr}: {tokens:?}"
        );
    }
    assert_eq!(h.outcome(), &Outcome::Complete);
}
#[test]
fn supported_grammar_features() {
    use TokenKind::*;
    check_case(
        Language::Rust,
        "/* 🙂\ncomment */\nfn main() { let n = 42; }\n",
        &[("comment", Comment), ("fn ", Keyword), ("42", Number)],
    );
    check_case(
        Language::TypeScript,
        "// 🙂 hi\ninterface Shape { size: number; }\nconst size: number = 42;\n",
        &[("interface", Keyword), ("Shape", Type), ("42", Number)],
    );
    check_case(
        Language::Tsx,
        "const Element = () => <div title=\"hello\">🙂</div>;\n",
        &[("const", Keyword), ("hello", String), ("div", Tag)],
    );
    check_case(
        Language::JavaScript,
        "// 🙂 hi\nfunction hello() { const a = 42; return \"hi\"; }\n",
        &[("function", Keyword), ("42", Number), ("hi\"", String)],
    );
    check_case(
        Language::Python,
        "# 🙂\ndef greet():\n    s = \"\"\"hi\nthere\"\"\"\n    return 42\n",
        &[
            ("#", Comment),
            ("def", Keyword),
            ("there", String),
            ("42", Number),
        ],
    );
    check_case(
        Language::Json,
        "{\"a\":42, \"str\":\"🙂\", \"b\":true}",
        &[("42", Number), ("🙂", String), ("true", Constant)],
    );
}
#[test]
fn multiline_edit_invalidates_color_beyond_edit() {
    let mut h = Highlighter::new();
    let old = "/* begin\nlet x = 42;\n*/ let y = 43;";
    let old_tokens = h.highlight(Language::Rust, old).to_vec();
    assert_eq!(
        kind_at(&old_tokens, old.find("42").unwrap()),
        TokenKind::Comment
    );
    let new = "// begin\nlet x = 42;\n// let y = 43;";
    let tokens = h.highlight(Language::Rust, new);
    assert_eq!(kind_at(tokens, new.find("42").unwrap()), TokenKind::Number);
    check_tokens(new, tokens);
    assert_ne!(tokens, old_tokens.as_slice());
    assert_eq!(
        h.highlight(Language::Rust, new),
        Highlighter::new().highlight(Language::Rust, new)
    );
}
#[test]
fn language_switches_even_with_equal_content() {
    let mut h = Highlighter::new();
    let text = "if true: # hello 🙂";
    let tokens = h.highlight(Language::Python, text).to_vec();
    let plain = h.highlight(Language::Plain, text);
    check_tokens(text, plain);
    assert_eq!(
        plain,
        [Token {
            range: 0..text.len(),
            kind: TokenKind::Plain
        }]
    );
    assert_ne!(plain, tokens.as_slice());
    assert!(h.highlight(Language::Plain, "").is_empty());
    assert_eq!(h.outcome(), &Outcome::Disabled);
}
#[test]
fn budgets_fall_back_at_complete_boundaries() {
    let mut h = Highlighter::new();
    let text = "let a=1;\n".to_string() + &"🙂".repeat(MAX_LINE_BYTES / 4 + 100) + "\nlet b=2;";
    let tokens = h.highlight(Language::Rust, &text);
    check_tokens(&text, tokens);
    assert_eq!(kind_at(tokens, text.find("🙂").unwrap()), TokenKind::Plain);
    assert_eq!(
        h.outcome(),
        &Outcome::Limited {
            from_byte: 9,
            reason: LimitReason::LineBytes
        }
    );

    let text = "// comment\n".repeat(MAX_LINES + 1);
    check_tokens(&text, h.highlight(Language::Rust, &text));
    assert_eq!(
        h.outcome(),
        &Outcome::Limited {
            from_byte: MAX_LINES * 11,
            reason: LimitReason::Lines
        }
    );

    let text = "// 🙂".to_owned() + &" ".repeat(MAX_LINE_BYTES - 10) + "\n";
    let text = text.repeat(MAX_BYTES / text.len() + 2);
    let tokens = h.highlight(Language::Rust, &text);
    check_tokens(&text, tokens);
    assert!(matches!(
        h.outcome(),
        Outcome::Limited {
            reason: LimitReason::DocumentBytes,
            ..
        }
    ));
}
#[test]
fn extension_associations() {
    for (name, language) in [
        ("hello.RS", Language::Rust),
        ("app.tsx", Language::Tsx),
        ("lib.mts", Language::TypeScript),
        ("server.cjs", Language::JavaScript),
        ("setup.pyi", Language::Python),
        ("SConstruct", Language::Python),
        ("app.js.map", Language::Json),
        ("tsconfig.json", Language::Json),
        ("x.jsonc", Language::Json),
        ("README", Language::Plain),
    ] {
        assert_eq!(Language::from_path(name), language);
    }
}
#[test]
fn incomplete_and_unicode_keep_ranges_safe() {
    let mut h = Highlighter::new();
    for lang in [
        Language::Rust,
        Language::TypeScript,
        Language::Tsx,
        Language::JavaScript,
        Language::Python,
        Language::Json,
    ] {
        for text in [
            "",
            "🙂",
            "let é = \"",
            "/* 🙂\n",
            "\r\n\r\n",
            "🙂あ\0\u{0301}\r\n",
            "{[\"🙂\n\"",
            "'𐐀'",
        ] {
            let tokens = h.highlight(lang, text);
            check_tokens(text, tokens);
            assert_eq!(h.outcome(), &Outcome::Complete);
        }
    }
}

#[test]
fn bare_cr_uses_same_logical_line_boundaries_as_document() {
    let text = "// 🙂 comment\rlet a=1;\r\n// another\nlet b=2;";
    let mut h = Highlighter::new();
    let tokens = h.highlight(Language::Rust, text);
    check_tokens(text, tokens);
    assert_eq!(
        kind_at(tokens, text.find("🙂").unwrap()),
        TokenKind::Comment
    );
    assert_eq!(
        kind_at(tokens, text.find("let a").unwrap()),
        TokenKind::Keyword
    );
    assert_eq!(
        kind_at(tokens, text.find("let b").unwrap()),
        TokenKind::Keyword
    );
    let long = "// tiny\r".repeat(MAX_LINES + 5);
    check_tokens(&long, h.highlight(Language::Rust, &long));
    assert_eq!(
        h.outcome(),
        &Outcome::Limited {
            from_byte: 8 * MAX_LINES,
            reason: LimitReason::Lines
        }
    );
}
