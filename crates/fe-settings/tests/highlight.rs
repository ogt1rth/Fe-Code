use fe_settings::{resolve, Layer, LineHighlight, SessionOverrides, SettingValue, Settings};

#[test]
fn current_line_regions_match_pinned_focus_empty_selection_and_gutter_rules() {
    let mut p = Settings::default();
    assert!(p.status_bar_visible);
    assert_eq!(p.line_highlight, LineHighlight::Line);
    for (mode, gutter, content) in [(LineHighlight::None,false,false),(LineHighlight::Gutter,true,false),(LineHighlight::Line,false,true),(LineHighlight::All,true,true)] {
        p.line_highlight = mode;
        for only in [false, true] {
            p.line_highlight_only_when_focus = only;
            for focused in [true,false] {
                for empty in [true,false] {
                    let allowed = !only || focused;
                    assert_eq!(p.current_line_regions(focused, empty), (allowed && gutter, allowed && content && empty));
                }
            }
        }
    }
}

#[test]
fn current_line_and_status_keys_are_typed_scoped_and_exportable() {
    let mut session = SessionOverrides::default();
    session.set("editor.renderLineHighlight", SettingValue::Choice("none".into())).unwrap();
    session.set("workbench.statusBar.visible", SettingValue::Bool(false)).unwrap();
    assert!(session.set("editor.renderLineHighlight", SettingValue::Choice("yes".into())).is_err());
    let workspace = r#"{"[rust]":{"editor.renderLineHighlight":"gutter","editor.renderLineHighlightOnlyWhenFocus":true,"workbench.statusBar.visible":true}}"#;
    let active = resolve(Some(session.json()), Some(workspace), Some("rust"));
    assert_eq!(active.diagnostics.len(), 1);
    assert_eq!(active.origin("editor.renderLineHighlight"), Some(Layer::WorkspaceLanguage));
    assert_eq!(active.origin("workbench.statusBar.visible"), Some(Layer::User));
    assert_eq!(active.values.get("editor.renderLineHighlight"), Some(SettingValue::Choice("gutter".into())));
    assert!(active.values.line_highlight_only_when_focus);
    assert_eq!(active.values.as_json()["workbench.statusBar.visible"], false);
    let other = resolve(Some(session.json()), Some(workspace), Some("go"));
    assert_eq!(other.values.line_highlight, LineHighlight::None);
}

#[test]
fn mouse_wheel_zoom_is_off_by_default_language_scoped_and_never_rewrites_configured_font_size() {
    let key="editor.mouseWheelZoom";
    let session=SessionOverrides::default();
    assert_eq!(session.values().get(key), Some(SettingValue::Bool(false)));
    let ws=r#"{"editor.fontSize":17,"[rust]":{"editor.mouseWheelZoom":true}}"#;
    let r=resolve(Some(session.json()),Some(ws),Some("rust"));
    assert!(r.diagnostics.is_empty());
    assert_eq!(r.origin(key),Some(Layer::WorkspaceLanguage));
    assert!(r.values.mouse_wheel_zoom && r.values.font_size == 17.);
    assert_eq!(r.values.as_json()[key],true);
    let go=resolve(None,Some(ws),Some("go"));
    assert!(!go.values.mouse_wheel_zoom && go.values.font_size == 17.);
}
