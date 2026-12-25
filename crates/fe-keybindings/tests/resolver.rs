use fe_keybindings::{
    parse_sequence, Binding, Chord, ChordState, Context, Resolution, Resolver, When,
};
fn b(keys: &str, command: &str, when: &str) -> Binding {
    Binding::new(keys, command, when).unwrap()
}
#[test]
fn normalized_chord_aliases_and_order() {
    let chord = Chord::parse("Shift+Control+Alt+Meta+K").unwrap();
    assert_eq!(chord.to_string(), "ctrl+shift+alt+cmd+k");
    assert!(chord.ctrl() && chord.shift() && chord.alt() && chord.meta());
    assert_eq!(chord.key(), "k");
    assert_eq!(Chord::parse("F01"), Chord::parse("f1"));
    assert_eq!(Chord::parse("CTRL+RETURN"), Chord::parse("ctrl+enter"));
    assert_eq!(Chord::parse("+"), Chord::parse("plus"));
    assert_eq!(Chord::parse("ctrl++"), Chord::parse("ctrl+plus"));
    assert_eq!(
        parse_sequence("Cmd+K  Ctrl+U").unwrap(),
        [
            Chord::parse("cmd+k").unwrap(),
            Chord::parse("ctrl+u").unwrap()
        ]
    );
    for key in [
        "cmd+cmd+k",
        "cmd+ctrl",
        "ctrl++k",
        "ctrl+unknown",
        "cmd+🙂",
        " ctrl+a",
        "ctrl+",
        "+k",
        "++",
    ] {
        assert!(Chord::parse(key).is_err(), "{key:?}");
    }
}
#[test]
fn editor_focus_and_readonly_context_and_user_override() {
    let resolver = Resolver::new(
        vec![
            b("cmd+s", "workbench.save", ""),
            b(
                "cmd+k cmd+c",
                "editor.comment",
                "editorTextFocus && !editorReadonly",
            ),
        ],
        vec![b(
            "cmd+s",
            "user.save",
            "editorTextFocus && !editorReadonly",
        )],
    )
    .unwrap();
    let mut ctx = Context::default();
    ctx.set_bool("editorTextFocus", false);
    ctx.set_bool("editorReadonly", false);
    let save = parse_sequence("cmd+s").unwrap();
    let edit = parse_sequence("cmd+k cmd+c").unwrap();
    assert!(
        matches!(resolver.resolve(&ctx,&save),Resolution::Found(b) if b.command()=="workbench.save")
    );
    assert_eq!(resolver.resolve(&ctx, &edit), Resolution::NoMatch);
    ctx.set_bool("editorTextFocus", true);
    assert!(
        matches!(resolver.resolve(&ctx,&save),Resolution::Found(b) if b.command()=="user.save")
    );
    assert!(
        matches!(resolver.resolve(&ctx,&edit),Resolution::Found(b) if b.command()=="editor.comment")
    );
    ctx.set_bool("editorReadonly", true);
    assert_eq!(resolver.resolve(&ctx, &edit[..1]), Resolution::NoMatch);
    assert!(
        matches!(resolver.resolve(&ctx,&save),Resolution::Found(b) if b.command()=="workbench.save")
    );
}
#[test]
fn chord_state_resets_no_match_and_context_changes() {
    let r = Resolver::new(
        vec![
            b("cmd+k cmd+c", "editor.comment", "editorTextFocus"),
            b("cmd+k", "fallback", "!editorTextFocus"),
            b("cmd+s", "save", ""),
        ],
        vec![],
    )
    .unwrap();
    let mut ctx = Context::default();
    ctx.set_bool("editorTextFocus", true);
    let mut s = ChordState::default();
    assert!(matches!(
        s.feed(&r, &ctx, Chord::parse("cmd+k").unwrap()),
        Resolution::MoreChords(_)
    ));
    assert_eq!(s.pending().len(), 1);
    assert_eq!(
        s.feed(&r, &ctx, Chord::parse("cmd+s").unwrap()),
        Resolution::NoMatch
    );
    assert!(s.pending().is_empty());
    assert!(matches!(
        s.feed(&r, &ctx, Chord::parse("cmd+s").unwrap()),
        Resolution::Found(_)
    ));
    assert!(matches!(
        s.feed(&r, &ctx, Chord::parse("cmd+k").unwrap()),
        Resolution::MoreChords(_)
    ));
    ctx.set_bool("editorTextFocus", false);
    assert_eq!(
        s.feed(&r, &ctx, Chord::parse("cmd+c").unwrap()),
        Resolution::NoMatch
    );
    assert!(
        matches!(s.feed(&r,&ctx,Chord::parse("cmd+k").unwrap()),Resolution::Found(b) if b.command()=="fallback")
    );
}
#[test]
fn removal_of_prefix_only_removes_matching_default() {
    let r = Resolver::new(
        vec![
            b("cmd+k cmd+c", "editor.comment", "editorTextFocus"),
            b("cmd+u", "editor.comment", ""),
        ],
        vec![
            b("cmd+k", "-editor.comment", ""),
            b("cmd+k cmd+c", "editor.comment", "editorTextFocus"),
        ],
    )
    .unwrap();
    assert_eq!(r.bindings().len(), 2);
    assert_eq!(r.bindings()[0].chords(), parse_sequence("cmd+u").unwrap());
    assert_eq!(
        r.bindings()[1].chords(),
        parse_sequence("cmd+k cmd+c").unwrap()
    );
}
#[test]
fn expression_normalization_precedence_and_membership() {
    let mut ctx = Context::default();
    ctx.set_string("editorLangId", "rust");
    ctx.set_strings("enabled", vec!["rust".into(), "python".into()]);
    ctx.set_bool("focus", true);
    let w = When::parse(
        "editorLangId in 'enabled' && (focus || !blocked) && editorLangId != 'javascript'",
    )
    .unwrap();
    assert!(w.evaluate(&ctx));
    assert_eq!(When::parse(&w.to_string()).unwrap(), w);
    ctx.set_string("editorLangId", "javascript");
    assert!(!w.evaluate(&ctx));
    let w = When::parse("!focus && editorReadonly || editorLangId == javascript").unwrap();
    assert!(w.evaluate(&ctx));
    assert!(!When::parse("editorLangId not in enabled")
        .unwrap()
        .evaluate(&{
            let mut c = Context::default();
            c.set_string("editorLangId", "rust");
            c.set_strings("enabled", vec!["rust".into()]);
            c
        }));
    assert!(When::parse("focus || !focus").unwrap().evaluate(&ctx));
}
#[test]
fn unsupported_or_malformed_expressions_and_budgets_fail() {
    for e in [
        "foo =~ /a/",
        "foo < 4",
        "(foo",
        ")",
        "foo &&",
        "foo == '",
        r#"foo == "\q""#,
        "foo bar",
        "foo ||| bar",
        "foo not thing",
    ] {
        assert!(When::parse(e).is_err(), "{e:?}");
    }
    assert!(When::parse(&"!".repeat(200)).is_err());
    assert!(Binding::new(&"a ".repeat(20), "cmd", "").is_err());
    let mut values = vec![];
    for i in 0..257 {
        values.push(b("cmd+k", &format!("cmd{i}"), "focus"));
    }
    assert!(Resolver::new(values, vec![]).is_err());
}
#[test]
fn lookup_primary_context_matches_and_fallback() {
    let r = Resolver::new(
        vec![b("a", "which", "focus"), b("b", "which", "other")],
        vec![],
    )
    .unwrap();
    let mut c = Context::default();
    assert!(r.lookup_primary("which", &c, true).is_none());
    assert_eq!(
        r.lookup_primary("which", &c, false).unwrap().chords(),
        parse_sequence("b").unwrap()
    );
    c.set_bool("focus", true);
    assert_eq!(
        r.lookup_primary("which", &c, true).unwrap().chords(),
        parse_sequence("a").unwrap()
    );
}
