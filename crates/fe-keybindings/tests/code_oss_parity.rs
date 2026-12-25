// Copyright (c) 2015 - present Microsoft Corporation.
// Licensed under the MIT License; see ../LICENSE-Code-OSS.txt.
// Adapted from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d,
// src/vs/platform/keybinding/test/common/keybindingResolver.test.ts.
// Native dispatch labels use cmd in place of the fixture's OS-dependent CtrlCmd.
use fe_keybindings::{parse_sequence, Binding, Context, Resolution, Resolver, When};
fn binding(keys: &str, cmd: &str, when: &str) -> Binding {
    Binding::new(keys, cmd, when).unwrap()
}
fn found(r: &Resolver, ctx: &Context, keys: &str) -> Option<String> {
    match r.resolve(ctx, &parse_sequence(keys).unwrap()) {
        Resolution::Found(b) => Some(b.command().to_owned()),
        _ => None,
    }
}

#[test]
fn resolve_key() {
    let r = Resolver::new(vec![binding("cmd+shift+z", "yes", "bar == baz")], vec![]).unwrap();
    let mut ctx = Context::default();
    ctx.set_string("bar", "baz");
    assert_eq!(found(&r, &ctx, "cmd+shift+z").as_deref(), Some("yes"));
    ctx.set_string("bar", "bz");
    assert_eq!(
        r.resolve(&ctx, &parse_sequence("cmd+shift+z").unwrap()),
        Resolution::NoMatch
    );
}

#[test]
fn handle_keybinding_removals() {
    let base = vec![
        binding("a", "yes1", "1 == a"),
        binding("b", "yes2", "2 == b"),
    ];
    for (removal, removed) in [
        (binding("a", "-yes1", "1 == b"), false), // nonmatching when
        (binding("b", "-yes1", "1 == a"), false), // nonmatching key
        (binding("a", "-yes1", "1 == a"), true),
        (binding("", "-yes1", "1 == a"), true), // unspecified binding
        (binding("a", "-yes1", ""), true),      // unspecified when
        (binding("", "-yes1", ""), true),
    ] {
        let expected = if removed { &base[1..] } else { &base };
        assert_eq!(
            Resolver::new(base.clone(), vec![removal])
                .unwrap()
                .bindings(),
            expected
        );
    }
    let mut defaults = base.clone();
    defaults.push(binding("", "-yes1", ""));
    assert_eq!(
        Resolver::new(defaults, vec![]).unwrap().bindings(),
        &base[1..]
    );
}

#[test]
fn removal_never_removes_user_bindings_issues_140884_141638() {
    let default = vec![binding("a", "command1", "")];
    for when in ["", "a == 1"] {
        let user = binding("a", "command1", when);
        let removal = binding("a", "-command1", "");
        for overrides in [
            vec![removal.clone(), user.clone()],
            vec![user.clone(), removal.clone()],
        ] {
            assert_eq!(
                Resolver::new(default.clone(), overrides)
                    .unwrap()
                    .bindings(),
                std::slice::from_ref(&user)
            );
        }
    }
}

#[test]
fn removal_matches_more_specific_default_and_caret() {
    let r = Resolver::new(
        vec![binding(
            "a",
            "command1",
            "inChatInput && !withinEditSessionDiff",
        )],
        vec![binding("a", "-command1", "inChatInput")],
    )
    .unwrap();
    assert!(r.bindings().is_empty());
    let base = binding("a", "command1", "inChatInput");
    let r = Resolver::new(
        vec![base.clone()],
        vec![binding(
            "a",
            "-command1",
            "inChatInput && !withinEditSessionDiff",
        )],
    )
    .unwrap();
    assert_eq!(r.bindings(), &[base]);
    let r = Resolver::new(
        vec![binding("a", "^yes1", ""), binding("b", "yes2", "")],
        vec![binding("a", "-yes1", "")],
    )
    .unwrap();
    assert_eq!(r.bindings(), &[binding("b", "yes2", "")]);
}

#[test]
fn removal_normalizes_quotes_and_true() {
    let base=vec![binding("a","command1","editorTextFocus && activeEditor != workbench.editor.notebook && editorLangId in julia.supportedLanguageIds")];
    let override_rule=binding("a","-command1","editorTextFocus && activeEditor != 'workbench.editor.notebook' && editorLangId in 'julia.supportedLanguageIds'");
    assert!(Resolver::new(base, vec![override_rule])
        .unwrap()
        .bindings()
        .is_empty());
    assert!(Resolver::new(
        vec![binding("a", "command1", "")],
        vec![binding("a", "-command1", "true")]
    )
    .unwrap()
    .bindings()
    .is_empty());
}

#[test]
fn context_is_entirely_included() {
    let check = |a: &str, b: &str, expected| {
        assert_eq!(
            When::parse(a).unwrap().implies(&When::parse(b).unwrap()),
            expected,
            "{a:?} -> {b:?}"
        )
    };
    for (a, b) in [
        ("", ""),
        ("", "true"),
        ("true", ""),
        ("true", "true"),
        ("key1", ""),
        ("key1", "key1"),
        ("key1", "true"),
        ("!key1", ""),
        ("!key1", "!key1"),
        ("key2", ""),
        ("key2", "key2"),
        ("key1 && key1 && key2 && key2", "key2"),
        ("key1 && key2", "key2"),
        ("key1 && key2", "key1"),
        ("key1 && key2", ""),
        ("key1", "key1 || key2"),
        ("key1 || !key1", "key2 || !key2"),
        ("key1", "key1 || key2 && key3"),
    ] {
        check(a, b, true);
    }
    for (a, b) in [
        ("key1", "!key1"),
        ("!key1", "key1"),
        ("key1 && key2", "key3"),
        ("key1 && key2", "key4"),
        ("key1", "key2"),
        ("key1 || key2", "key2"),
        ("", "key2"),
    ] {
        check(a, b, false);
    }
}

#[test]
fn resolve_command_and_lookup_fixture() {
    let r = Resolver::new(
        vec![
            binding("x", "first", "key1 == true && key2 != false"),
            binding("x", "second", "key2 == true"),
            binding("z", "second", ""),
            binding("x", "third", "key3 == true"),
            binding("cmd+y", "fourth", "key4 == true"),
            binding("cmd+y z", "fifth", ""),
            binding("", "sixth", ""),
            binding("cmd+k cmd+u", "seventh", ""),
            binding("cmd+k cmd+k", "seventh", ""),
            binding("cmd+k cmd+u", "uncomment.lines", ""),
            binding("cmd+k cmd+c", "comment.lines", ""),
            binding("cmd+g cmd+c", "unreachablechord", ""),
            binding("cmd+g", "eleven", ""),
            binding("cmd+k a b", "long.multi.chord", ""),
            binding("cmd+b cmd+c", "shadowed-by-long-multi-chord-2", ""),
            binding("cmd+b cmd+c i", "long-multi-chord-2", ""),
        ],
        vec![],
    )
    .unwrap();
    for cmd in [
        "first",
        "fourth",
        "sixth",
        "unreachablechord",
        "shadowed-by-long-multi-chord-2",
    ] {
        assert!(r.lookup_keybindings(cmd).is_empty(), "{cmd}");
    }
    let keys = |cmd: &str| {
        r.lookup_keybindings(cmd)
            .iter()
            .map(|b| {
                b.chords()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(keys("second"), ["z", "x"]);
    assert_eq!(keys("third"), ["x"]);
    assert_eq!(keys("fifth"), ["cmd+y z"]);
    assert_eq!(keys("seventh"), ["cmd+k cmd+k"]);
    assert_eq!(keys("uncomment.lines"), ["cmd+k cmd+u"]);
    assert_eq!(keys("comment.lines"), ["cmd+k cmd+c"]);
    assert_eq!(keys("eleven"), ["cmd+g"]);
    assert_eq!(keys("long.multi.chord"), ["cmd+k a b"]);
    let mut context = Context::default();
    context.set_bool("key2", true);
    assert_eq!(found(&r, &context, "x").as_deref(), Some("second"));
    context.set_bool("key3", true);
    assert_eq!(found(&r, &context, "x").as_deref(), Some("third"));
    for (keys, command) in [
        ("z", "second"),
        ("cmd+y z", "fifth"),
        ("cmd+k cmd+k", "seventh"),
        ("cmd+k cmd+u", "uncomment.lines"),
        ("cmd+k cmd+c", "comment.lines"),
        ("cmd+g", "eleven"),
        ("cmd+k a b", "long.multi.chord"),
        ("cmd+b cmd+c i", "long-multi-chord-2"),
    ] {
        let chords = parse_sequence(keys).unwrap();
        let empty = Context::default();
        for len in 1..chords.len() {
            assert!(matches!(
                r.resolve(&empty, &chords[..len]),
                Resolution::MoreChords(_)
            ));
        }
        assert_eq!(found(&r, &empty, keys).as_deref(), Some(command));
    }
}

#[test]
fn contributed_context_never_bypasses_native_guard_or_unknown_key_limits() {
    let guard = fe_keybindings::When::parse("editorVisible && !inQuickOpen").unwrap();
    let rules = ["editorVisible", "inQuickOpen", "editorTextFocus"];
    let bind = |source| fe_keybindings::Binding::guarded_booleans(
        "ctrl+shift+9", "workbench.action.quickOpen", source, &rules, &guard);
    let approved = bind("editorTextFocus || true").unwrap();
    let mut ctx = fe_keybindings::Context::default();
    assert!(!approved.when().evaluate(&ctx));
    ctx.set_bool("editorVisible", true);
    assert!(approved.when().evaluate(&ctx));
    ctx.set_bool("inQuickOpen", true);
    assert!(!approved.when().evaluate(&ctx));
    let blocked = bind("!editorVisible").unwrap();
    assert!(blocked.when().is_never());
    for source in ["!unknownKey", "true || unknownKey", ") || true || (",
        "editorTextFocus == editorVisible", "editorVisible in inQuickOpen",
        "editorVisible == 'true'"] {
        assert!(bind(source).is_err(), "{source:?}");
    }
    assert!(bind("editorTextFocus == true && !inQuickOpen").is_ok());
}
