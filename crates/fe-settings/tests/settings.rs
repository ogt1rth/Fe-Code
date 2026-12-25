use fe_settings::*;
use std::fs;

#[test]
fn defaults_and_registry_stay_in_sync() {
    let cfg = resolve(None, None, None);
    assert_eq!(cfg.values.font_size, if cfg!(target_os = "macos") { 12.0 } else { 14.0 });
    assert_eq!(cfg.values.tab_size, 4);
    assert!(cfg.values.insert_spaces);
    assert!(cfg.values.detect_indentation);
    assert!(cfg.values.minimap_enabled);
    assert_eq!(cfg.values.word_wrap_column, 80);
    assert_eq!(cfg.values.line_numbers, LineNumbers::On);
    assert_eq!(cfg.values.render_whitespace, RenderWhitespace::Selection);
    let json = cfg.values.as_json();
    assert_eq!(json.as_object().unwrap().len(), REGISTRY.len());
    for spec in REGISTRY {
        assert!(json.get(spec.key).is_some());
        assert_eq!(cfg.origin(spec.key), Some(Layer::Default));
    }
}

#[test]
fn jsonc_quoting_comments_and_trailing_commas() {
    let text = concat!("\u{feff}{// comment\r\n", r#""example": "http://example.invalid/*escaped*/\" // text","#,
                       " /* block \n comment */ ", r#""arr": [1,2,], "other": {"x": 3,},}"#);
    let json = parse_jsonc(text).unwrap();
    assert_eq!(json["example"], "http://example.invalid/*escaped*/\" // text");
    assert_eq!(json["arr"].as_array().unwrap().len(), 2);
    assert_eq!(json["other"]["x"], 3);
    for invalid in ["{,}", "[,]", "{\"x\":,}", "[1,,]", "{} /*", "{\"x\":\"/*}"] {
        assert!(parse_jsonc(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn user_and_workspace_layering_with_nested_keys() {
    let user = r#"{"editor.tabSize": 2, "editor.fontSize": 17, "editor.minimap": {"enabled": false}}"#;
    let workspace = r#"{"editor": {"tabSize": 8, "lineNumbers":"relative"}, "workbench.sideBar.location":"right"}"#;
    let cfg = resolve(Some(user), Some(workspace), None);
    assert_eq!(cfg.values.tab_size, 8);
    assert_eq!(cfg.values.font_size, 17.0);
    assert!(!cfg.values.minimap_enabled);
    assert_eq!(cfg.values.line_numbers, LineNumbers::Relative);
    assert_eq!(cfg.values.side_bar_location, SideBarLocation::Right);
    assert_eq!(cfg.origin("editor.tabSize"), Some(Layer::Workspace));
    assert_eq!(cfg.origin("editor.fontSize"), Some(Layer::User));
    assert_eq!(cfg.origin("editor.minimap.enabled"), Some(Layer::User));
    assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
}

// Adapted from the Code OSS configuration model's matching-identifier,
// nonmatching-identifier and layered merge behavioral checks.
#[test]
fn language_group_merging_and_specificity() {
    let user = r#"{
      "editor.tabSize":3, "editor.fontSize": 13,
      "[rust]":{"editor.fontSize":20},
      "[rust][typescript]":{"editor.fontSize":16,"editor.tabSize":5}
    }"#;
    let workspace = r#"{
      "editor.fontSize":15,
      "[rust][typescript]":{"editor.fontSize":18, "editor.insertSpaces":false},
      "[typescript]":{"editor.tabSize":2},
      "[rust]":{"editor.minimap.enabled":false}
    }"#;
    let rust = resolve(Some(user), Some(workspace), Some("rust"));
    assert_eq!(rust.values.font_size,20.0);
    assert_eq!(rust.origin("editor.fontSize"),Some(Layer::UserLanguage));
    assert_eq!(rust.values.tab_size,5);
    assert_eq!(rust.origin("editor.tabSize"),Some(Layer::UserLanguage));
    assert!(!rust.values.insert_spaces);
    assert!(!rust.values.minimap_enabled);
    assert_eq!(rust.origin("editor.minimap.enabled"),Some(Layer::WorkspaceLanguage));
    let ts = resolve(Some(user), Some(workspace), Some("typescript"));
    assert_eq!(ts.values.font_size,18.0);
    assert_eq!(ts.values.tab_size,2);
    assert_eq!(ts.origin("editor.tabSize"),Some(Layer::WorkspaceLanguage));
    let other = resolve(Some(user), Some(workspace), Some("python"));
    assert_eq!(other.values.font_size,15.0);
    assert_eq!(other.values.tab_size,3);
    assert!(other.values.insert_spaces);
    assert!(other.values.minimap_enabled);
}

#[test]
fn invalid_settings_keep_valid_lower_layer_and_do_not_execute() {
    let user = r#"{"editor.fontSize":19,"editor.tabSize":2,"editor.insertSpaces":false}"#;
    let workspace = r#"{"editor.fontSize":0,"editor.tabSize":-3,"editor.insertSpaces":"true",
      "editor.lineNumbers":"unsupported","editor.wordWrap":"on",
      "terminal.integrated.shellArgs":["do-not-run"],
      "tasks":{"version":"2.0.0"},"[rust]":{"workbench.sideBar.location":"right"}
    }"#;
    let cfg = resolve(Some(user), Some(workspace), Some("rust"));
    assert_eq!(cfg.values.font_size,19.0);
    assert_eq!(cfg.values.tab_size,2);
    assert!(!cfg.values.insert_spaces);
    assert_eq!(cfg.values.line_numbers,LineNumbers::On);
    assert_eq!(cfg.values.word_wrap,WordWrap::On);
    assert_eq!(cfg.values.side_bar_location,SideBarLocation::Left);
    assert_eq!(cfg.diagnostics.len(),7,"{:?}",cfg.diagnostics);
    assert!(cfg.diagnostics.iter().any(|d| d.kind==DiagnosticKind::UnsupportedSetting));
    assert!(cfg.diagnostics.iter().all(|d| !d.message.contains("do-not-run")));
    let invalid = resolve(Some(user), Some(r#"{"editor.fontSize":40, invalid"#), None);
    assert_eq!(invalid.values.font_size,19.0);
    assert_eq!(invalid.diagnostics[0].kind,DiagnosticKind::InvalidDocument);
}

#[test]
fn config_size_and_diagnostic_count_are_bounded() {
    let oversized = " ".repeat(MAX_CONFIG_BYTES + 1);
    let cfg = resolve(None,Some(&oversized),None);
    assert_eq!(cfg.values, Settings::default());
    assert_eq!(cfg.diagnostics[0].kind,DiagnosticKind::InvalidDocument);
    let unknown = (0..MAX_DIAGNOSTICS + 10)
        .map(|i| (format!("unknown.{i}"), serde_json::Value::Bool(true)))
        .collect::<serde_json::Map<_,_>>();
    let cfg = resolve(Some(&serde_json::to_string(&unknown).unwrap()),None,None);
    assert_eq!(cfg.diagnostics.len(),MAX_DIAGNOSTICS);
    assert_eq!(cfg.additional_diagnostics,10);
}

#[test]
fn reads_explicit_config_files_without_mutation() {
    let dir=tempfile::tempdir().unwrap();
    let user=dir.path().join("fe-code-settings.json");
    let root=dir.path().join("project");
    let ws=root.join(".vscode/settings.json");
    fs::create_dir_all(ws.parent().unwrap()).unwrap();
    let user_content=b"{\"editor.fontSize\": 18}";
    let ws_content=b"{/* workspace */\"editor.tabSize\": 2,}";
    fs::write(&user,user_content).unwrap();
    fs::write(&ws,ws_content).unwrap();
    let cfg=load(Some(&user),Some(&root),None);
    assert_eq!(cfg.values.font_size,18.0);
    assert_eq!(cfg.values.tab_size,2);
    assert!(cfg.diagnostics.is_empty(),"{:?}",cfg.diagnostics);
    assert_eq!(fs::read(&user).unwrap(),user_content);
    assert_eq!(fs::read(&ws).unwrap(),ws_content);
    fs::remove_file(ws).unwrap();
    let cfg=load(Some(&user),Some(&root),None);
    assert_eq!(cfg.values.tab_size,4);
    assert!(cfg.diagnostics.is_empty());
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_configs_and_workspace_directory() {
    use std::os::unix::fs::symlink;
    let dir=tempfile::tempdir().unwrap();
    let outside=tempfile::tempdir().unwrap();
    let root=dir.path().join("repo");
    let vscode=root.join(".vscode");
    fs::create_dir_all(&vscode).unwrap();
    let external=outside.path().join("settings.json");
    fs::write(&external,r#"{"editor.fontSize":99}"#).unwrap();
    let target=vscode.join("settings.json");
    symlink(&external,&target).unwrap();
    let cfg=load(Some(&target),Some(&root),None);
    assert_eq!(cfg.values.font_size,Settings::default().font_size);
    assert_eq!(cfg.diagnostics.len(),2);
    assert!(cfg.diagnostics.iter().all(|d|d.kind==DiagnosticKind::ReadError));
    fs::remove_file(target).unwrap();
    fs::remove_dir(&vscode).unwrap();
    symlink(outside.path(),&vscode).unwrap();
    let cfg=load(None,Some(&root),None);
    assert_eq!(cfg.values.font_size,Settings::default().font_size);
    assert_eq!(cfg.diagnostics.len(),1);
}


#[test]
fn line_height_registration_layering_and_native_platform_values() {
    let default = Settings::default();
    assert_eq!(default.line_height, 0.);
    assert_eq!(default.as_json()["editor.lineHeight"], 0.);
    let spec = REGISTRY.iter().find(|s| s.key == "editor.lineHeight").unwrap();
    assert_eq!(spec.kind, Kind::Float { min: 0., max: 150. });
    assert!(spec.language_overridable);
    let user = r#"{"editor.fontSize":14,"editor.lineHeight":1.25,"[rust]":{"editor.lineHeight":1.8}}"#;
    let workspace = r#"{"editor":{"lineHeight":24},"[typescript]":{"editor.lineHeight":0}}"#;
    let rust = resolve(Some(user), Some(workspace), Some("rust"));
    assert_eq!(rust.values.line_height, 1.8);
    assert_eq!(rust.origin("editor.lineHeight"), Some(Layer::UserLanguage));
    assert_eq!(rust.values.computed_line_height(), 25.);
    let plain = resolve(Some(user), Some(workspace), None);
    assert_eq!(plain.values.computed_line_height(), 24.);
    assert_eq!(plain.origin("editor.lineHeight"), Some(Layer::Workspace));
    let ts = resolve(Some(user), Some(workspace), Some("typescript"));
    assert_eq!(ts.values.line_height, 0.);
    assert_eq!(ts.origin("editor.lineHeight"), Some(Layer::WorkspaceLanguage));
    assert_eq!(ts.values.computed_line_height_for(true), 21.);
    assert_eq!(ts.values.computed_line_height_for(false), 19.);
    assert_eq!(ts.values.computed_line_height(), if cfg!(target_os="macos") { 21. } else { 19. });
    assert_eq!(ts.values.native_line_height(1.5), (ts.values.computed_line_height() * 1.5).round() / 1.5);
}

#[test]
fn line_height_exact_multiplier_threshold_minimum_round_and_schema_clamp() {
    let mut prefs = Settings { font_size: 14., ..Default::default() };
    for (raw, expected) in [(0.01,8.),(0.5,8.),(1.25,18.),(7.9999999,112.),(8.,8.),(8.49,8.),(8.5,9.),(24.5,25.),(150.,150.)] {
        prefs.line_height = raw;
        assert_eq!(prefs.computed_line_height_for(true), expected, "mac {raw}");
        assert_eq!(prefs.computed_line_height_for(false), expected, "other {raw}");
    }
    let user = r#"{"editor.lineHeight":24}"#;
    for (raw, expected) in [("-10",0.),("200",150.)] {
        let workspace = format!(r#"{{"editor.lineHeight":{raw}}}"#);
        let result = resolve(Some(user), Some(&workspace), None);
        assert_eq!(result.values.line_height, expected);
        assert_eq!(result.origin("editor.lineHeight"), Some(Layer::Workspace));
        assert!(result.diagnostics.iter().any(|d| d.key.as_deref()==Some("editor.lineHeight") && d.kind==DiagnosticKind::InvalidValue));
    }
    let result = resolve(Some(user), Some(r#"{"editor.lineHeight":"2"}"#), None);
    assert_eq!(result.values.line_height,24.);
    assert_eq!(result.origin("editor.lineHeight"),Some(Layer::User));
    assert!(result.diagnostics.iter().any(|d|d.kind==DiagnosticKind::InvalidValue));
}
