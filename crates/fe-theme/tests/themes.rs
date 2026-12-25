use fe_theme::{Builtin, Color, Error, Kind, resolve_sources};
use serde_json::Value;

fn col(hex:&str)->Color { Color::from_hex(hex).unwrap() }

#[test]
fn all_builtin_themes_match_source_manifest_and_load() {
    let manifest:Value=serde_json::from_str(include_str!("../upstream/package.json")).unwrap();
    let entries=manifest["contributes"]["themes"].as_array().unwrap();
    assert_eq!(entries.len(),Builtin::ALL.len());
    for builtin in Builtin::ALL {
        let item=entries.iter().find(|e| e["id"].as_str()==Some(builtin.id())).unwrap();
        assert_eq!(item["path"],format!("./themes/{}",builtin.source_file()));
        let t=builtin.load().unwrap_or_else(|err|panic!("{}: {err}",builtin.id()));
        assert_eq!(t.id,builtin.id());
        assert_eq!(t.kind,builtin.kind());
        assert_eq!(t.sources.last().unwrap(),builtin.source_file());
        assert_eq!(t.editor_background().a,255);
        assert_eq!(t.editor_foreground().a,255);
        assert!(!t.token_rules.is_empty());
        assert!(t.syntax_style("Comment").foreground.is_some());
        eprintln!("{}: {} colors, {} token rules, {} semantic rules, {} unsupported scope alternatives",t.id,t.colors.len(),t.token_rules.len(),t.semantic_rules.len(),t.unsupported_selectors.len());
    }
}

#[test]
fn dark_2026_exact_source_color_and_inheritance_order() {
    let t=Builtin::Dark2026.load().unwrap();
    assert_eq!(t.sources,vec!["dark_vs.json","dark_plus.json","dark_modern.json","2026-dark.json"]);
    assert_eq!(t.color("editor.foreground"),Some(col("#BBBEBF")));
    assert_eq!(t.color("foreground"),Some(col("#bfbfbf")));
    assert_eq!(t.color("textLink.foreground"),Some(col("#48A0C7")));
    assert_eq!(t.color("focusBorder"),Some(col("#3994BCB3")));
    assert_eq!(t.color_source("editor.foreground"),Some("2026-dark.json"));
    assert_eq!(t.resolve_scope(&["source.rust","comment.line.rust"]).foreground,Some(col("#8b949e")));
    assert_eq!(t.resolve_scope(&["entity.name.function.rust"]).foreground,Some(col("#d2a8ff")));
    assert!(t.semantic_highlighting);
    assert!(!t.semantic_rules.is_empty());
}

#[test]
fn dark_and_light_modern_editor_palette_from_exact_sources() {
    let dark=Builtin::DarkModern.load().unwrap();
    let light=Builtin::LightModern.load().unwrap();
    assert_eq!(dark.color("editor.background"),Some(col("#1F1F1F")));
    assert_eq!(light.color("editor.background"),Some(col("#FFFFFF")));
    assert_eq!(light.color("editor.foreground"),Some(col("#3B3B3B")));
    assert_eq!(dark.sources,vec!["dark_vs.json","dark_plus.json","dark_modern.json"]);
    assert_eq!(light.sources,vec!["light_vs.json","light_plus.json","light_modern.json"]);
    let hc=Builtin::HighContrastLight.load().unwrap();
    assert_eq!(hc.color("editor.background"),None);
    assert_eq!(hc.editor_background(),col("#FFFFFF"));
    assert_eq!(hc.editor_foreground(),col("#292929"));
}

#[test]
fn parent_colors_default_removal_and_token_specificity() {
    let base=r##"{
      "name":"base", "semanticHighlighting":true,
      "colors":{"editor.background":"#123", "editor.foreground":"#ddd","reset":"#abcf"},
      "tokenColors":[
        {"scope":"keyword.control","settings":{"foreground":"#f80","fontStyle":"italic"}},
        {"scope":["comment","source.test variable"],"settings":{"foreground":"#aaa","fontStyle":"bold"}}
      ]
    }"##;
    let child=r##"{
      "name":"child", "include":"./base.json", "semanticHighlighting":false,
      "colors":{"editor.background":"#01020304","reset":"default","ignored":null},
      "tokenColors":[
        {"scope":"keyword","settings":{"foreground":"#111","fontStyle":"underline"}},
        {"scope":"keyword.control","settings":{"fontStyle":""}},
        {"scope":"comment, string","settings":{"foreground":"#fe0"}}
      ]
    }"##;
    let t=resolve_sources("p/child.json",Kind::Dark,|path| match path {"p/base.json"=>Some(base),"p/child.json"=>Some(child),_=>None}).unwrap();
    assert_eq!(t.sources,vec!["p/base.json","p/child.json"]);
    assert_eq!(t.source_name,"child");
    assert_eq!(t.color("editor.foreground"),Some(col("#ddd")));
    assert_eq!(t.color_source("editor.foreground"),Some("p/base.json"));
    assert_eq!(t.color("editor.background"),Some(col("#01020304")));
    assert_eq!(t.color("reset"),None);
    assert!(t.semantic_highlighting);
    let keyword=t.resolve_scope(&["keyword.control.loop"]);
    assert_eq!(keyword.foreground,Some(col("#f80")));// more specific parent wins over broad child
    assert_eq!(keyword.italic,Some(false)); // equally specific child resets
    assert_eq!(keyword.underline,Some(false));
    let comment=t.resolve_scope(&["comment"]);
    assert_eq!(comment.foreground,Some(col("#fe0")));
    assert_eq!(comment.bold,Some(true));// later color-only rule doesn't discard style
    assert_eq!(t.resolve_scope(&["source.test","variable.other"]).foreground,Some(col("#aaa")));
}

#[test]
fn semantic_metadata_scoring_and_field_overrides() {
    let src=r##"{
      "semanticHighlighting":true,
      "semanticTokenColors":{
        "*":{"foreground":"#fff"},
        "function":{"foreground":"#f00","bold":true},
        "*.readonly":{"foreground":"#0f0","italic":true},
        "function.readonly:rust":{"foreground":"#00f","bold":false},
        "variable.readonly":{"fontStyle":"underline"}
      },
      "tokenColors":[{"scope":"L: source.test variable - comment","settings":{"foreground":"#eee"}}]
    }"##;
    let t=resolve_sources("test.json",Kind::Dark,|_|Some(src)).unwrap();
    let resolved=t.resolve_semantic("function",&["readonly"],"rust");
    assert_eq!(resolved.foreground,Some(col("#00f")));
    assert_eq!(resolved.bold,Some(false));
    assert_eq!(resolved.italic,Some(true));
    assert_eq!(t.resolve_semantic("function",&[],"rust").foreground,Some(col("#f00")));
    assert_eq!(t.resolve_semantic("function",&["readonly"],"go").foreground,Some(col("#0f0")));
    assert_eq!(t.resolve_semantic("other",&[],"go").foreground,Some(col("#fff")));
    assert_eq!(t.unsupported_selectors.len(),1);
    assert!(t.resolve_scope(&["source.test","variable"]).foreground.is_none());
}

#[test]
fn path_scope_cycle_and_unknown_source_are_explicit_errors() {
    for bad in ["../secret.json","https://example.invalid/theme.json","/tmp/theme.json","dir\\theme.json","legacy.tmTheme"] {
        let input=format!(r#"{{"include":{}}}"#,serde_json::to_string(bad).unwrap());
        assert!(matches!(resolve_sources("root.json",Kind::Dark,|_|Some(input.as_str())),Err(Error::InvalidPath(_))),"{bad}");
    }
    let cyc=r#"{"include":"./a.json"}"#;
    assert!(matches!(resolve_sources("a.json",Kind::Dark,|_|Some(cyc)),Err(Error::IncludeCycle(_))));
    let missing=r#"{"include":"not-present.json"}"#;
    assert!(matches!(resolve_sources("a.json",Kind::Dark,|name|(name=="a.json").then_some(missing)),Err(Error::MissingSource(_))));
    let invalid=r##"{"colors":{"editor.background":"#gggggg"}}"##;
    assert!(matches!(resolve_sources("a.json",Kind::Dark,|_|Some(invalid)),Err(Error::InvalidColor{..})));
    assert_eq!(col("#f00a").rgba(),[255,0,0,170]);
}

#[test]
fn owned_theme_resolver_reads_only_validated_include_paths_with_identical_precedence() {
    let mut requested = vec![];
    let child = r##"{"include":"base.json","colors":{"editor.background":"#112233"},"tokenColors":[{"scope":"keyword","settings":{"foreground":"#456789"}}]}"##;
    let base = r##"{"colors":{"editor.background":"#000000","editor.foreground":"#abcdef"},"tokenColors":[{"scope":"keyword","settings":{"foreground":"#123456"}}]}"##;
    let theme = fe_theme::resolve_owned_sources("themes/child.json", Kind::Dark, |path| {
        requested.push(path.to_owned());
        match path {
            "themes/child.json"=>Ok(child.into()),
            "themes/base.json"=>Ok(base.into()),
            _=>Err(std::io::Error::new(std::io::ErrorKind::NotFound,"unexpected fixture")),
        }
    }).unwrap();
    assert_eq!(requested, ["themes/child.json","themes/base.json"]);
    assert_eq!(theme.sources, ["themes/base.json","themes/child.json"]);
    assert_eq!(theme.editor_background(), col("#112233"));
    assert_eq!(theme.editor_foreground(), col("#abcdef"));
    assert_eq!(theme.resolve_scope(&["keyword"]).foreground, Some(col("#456789")));
    for path in ["../outside.json", "link%2fbase.json", "dir /base.json", "a./base.json", "https://host/base.json", "/base.json", "external.tmTheme", "a//base.json"] {
        let mut reads=0;
        let bad = serde_json::json!({"include":path}).to_string();
        assert!(matches!(fe_theme::resolve_owned_sources("root.json", Kind::Dark, |_| { reads += 1; Ok(bad.clone()) }), Err(Error::InvalidPath(_))),"{path}");
        assert_eq!(reads,1);
    }
}

#[test]
fn owned_theme_resolver_enforces_aggregate_resource_budget_and_propagates_read_failure() {
    let oversized = serde_json::json!({"include":"second.json","padding":"x".repeat(400_000)}).to_string();
    let second = serde_json::json!({"include":"third.json","padding":"y".repeat(400_000)}).to_string();
    let third = serde_json::json!({"padding":"z".repeat(400_000)}).to_string();
    assert!(matches!(fe_theme::resolve_owned_sources("root.json", Kind::Dark, |name| Ok(match name {
        "root.json"=>oversized.clone(), "second.json"=>second.clone(), _=>third.clone()
    })),Err(Error::SourceLimit)));
    assert!(matches!(fe_theme::resolve_owned_sources("root.json", Kind::Dark, |_| Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied,"fixture denied"))),
        Err(Error::SourceRead{source,..}) if source == "root.json"));
    let mut reads = 0;
    assert!(matches!(fe_theme::resolve_owned_sources("root.json", Kind::Dark, |_| {
        reads += 1; Ok(r#"{"include":"root.json"}"#.into())
    }), Err(Error::IncludeCycle(_))));
    assert_eq!(reads,1);
}

#[test]
fn local_theme_snapshots_never_share_identity_with_prior_bytes_or_builtin() {
    use fe_theme::{ThemeKey, ThemeSnapshot};
    let builtin = ThemeSnapshot::builtin(Builtin::Dark2026).unwrap();
    let another = ThemeSnapshot::builtin(Builtin::Dark2026).unwrap();
    assert_eq!(builtin.key(), another.key());
    let same_source = |hex| resolve_sources("same.json", Kind::Dark, |_| Some(hex)).unwrap();
    let old = ThemeSnapshot::imported(same_source(r##"{"name":"Dark 2026","colors":{"editor.background":"#010203"}}"##));
    let new = ThemeSnapshot::imported(same_source(r##"{"name":"Dark 2026","colors":{"editor.background":"#040506"}}"##));
    assert_eq!(old.resolved().id,new.resolved().id);
    assert_ne!(old.key(),new.key());
    assert!(matches!(old.key(),ThemeKey::Local(_)));
    assert_ne!(old.key(),builtin.key());
    let cloned = old.clone();
    assert_eq!(old.key(),cloned.key());
    assert!(std::ptr::eq(old.resolved(),cloned.resolved()));
    assert_eq!(old.resolved().editor_background(),col("#010203"));
    assert_eq!(new.resolved().editor_background(),col("#040506"));
    assert!(old.builtin_id().is_none());
}
