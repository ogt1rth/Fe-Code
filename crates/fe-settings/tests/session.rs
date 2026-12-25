use fe_settings::*;

#[test]
fn typed_session_values_merge_and_remove_only_the_selected_override() {
    let mut user = SessionOverrides::default();
    assert!(user.is_empty());
    assert!(user.set("editor.fontSize", SettingValue::Float(18.)).unwrap());
    assert!(user.set("editor.tabSize", SettingValue::Integer(2)).unwrap());
    assert!(user.set("editor.insertSpaces", SettingValue::Bool(false)).unwrap());
    assert!(!user.set("editor.tabSize", SettingValue::Integer(2)).unwrap());
    let workspace = r#"{"editor.tabSize":8,"[rust]":{"editor.fontSize":16}}"#;
    let with_workspace = resolve(Some(user.json()), Some(workspace), Some("rust"));
    assert_eq!(with_workspace.values.tab_size, 8);
    assert_eq!(with_workspace.values.font_size, 16.);
    assert!(!with_workspace.values.insert_spaces);
    assert_eq!(with_workspace.origin("editor.tabSize"), Some(Layer::Workspace));
    assert_eq!(with_workspace.origin("editor.fontSize"), Some(Layer::WorkspaceLanguage));
    assert!(user.reset("editor.tabSize"));
    assert!(!user.reset("editor.tabSize"));
    assert!(!user.json().contains("editor.tabSize"));
    assert_eq!(user.values().font_size, 18.);
    assert!(user.clear());
    assert_eq!(user.values(), &Settings::default());
    assert!(!user.clear());
}
#[test]
fn invalid_session_changes_never_mutate_even_when_jsonc_could_clamp() {
    let mut user = SessionOverrides::default();
    user.set("editor.tabSize", SettingValue::Integer(2)).unwrap();
    for (key, value) in [
        ("editor.lineHeight", SettingValue::Float(999.)),
        ("editor.fontSize", SettingValue::Float(f64::NAN)),
        ("editor.tabSize", SettingValue::Float(2.)),
        ("editor.tabSize", SettingValue::Integer(101)),
        ("terminal.external.osxExec", SettingValue::Choice("unsafe".into())),
        ("workbench.colorTheme", SettingValue::Choice("unrecognized".into())),
    ] {
        assert!(user.set(key, value).is_err());
        assert_eq!(user.values().tab_size, 2);
        assert!(!user.has_override("editor.fontSize"));
    }
}
#[test]
fn import_projects_known_base_values_and_keeps_prior_on_bad_document() {
    let mut user = SessionOverrides::default();
    user.set("editor.fontSize", SettingValue::Float(18.)).unwrap();
    assert!(user.import_jsonc("{bad").is_err());
    assert_eq!(user.values().font_size, 18.);
    let issues = user.import_jsonc(r#"{
        // Base properties only
        "editor": {"fontSize": 19, "tabSize":4},
        "security.workspace.trust.enabled": false,
        "[rust]":{"editor.tabSize":2},
    }"#).unwrap();
    assert!(!issues.is_empty());
    assert_eq!(user.values().font_size, 19.);
    assert_eq!(user.values().tab_size, 4);
    assert!(!user.json().contains("security.workspace"));
    assert!(!user.json().contains("[rust]"));
}


#[test]
fn every_registry_row_has_a_roundtrip_typed_control_value() {
    let defaults = Settings::default();
    let mut user = SessionOverrides::default();
    for spec in REGISTRY {
        let typed = defaults.get(spec.key).expect("registered setting control");
        user.set(spec.key, typed).unwrap();
    }
    assert_eq!(user.values(), &defaults);
    assert_eq!(defaults.as_json(), fe_settings::parse_jsonc(user.json()).unwrap());
}
