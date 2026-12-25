use fe_settings::{resolve,Layer,SessionOverrides,SettingValue,Settings,SideBySideDirection,SplitSizing};
#[test]
fn editor_group_policy_uses_pinned_defaults_and_only_non_language_scope() {
    let d=Settings::default();
    assert!(d.split_on_drag_and_drop && d.close_empty_groups);
    assert_eq!(d.open_side_by_side_direction,SideBySideDirection::Right);
    assert_eq!(d.split_sizing,SplitSizing::Auto);
    let mut u=SessionOverrides::default();
    u.set("workbench.editor.openSideBySideDirection",SettingValue::Choice("down".into())).unwrap();
    u.set("workbench.editor.splitSizing",SettingValue::Choice("distribute".into())).unwrap();
    assert!(u.set("workbench.editor.splitSizing",SettingValue::Choice("equal".into())).is_err());
    let w=r#"{"workbench.editor.splitSizing":"split","workbench.editor.closeEmptyGroups":false,"workbench.editor.splitOnDragAndDrop":false,"[rust]":{"workbench.editor.closeEmptyGroups":true}}"#;
    let r=resolve(Some(u.json()),Some(w),Some("rust"));
    assert_eq!(r.diagnostics.len(),1);
    assert_eq!(r.values.split_sizing,SplitSizing::Split);
    assert!(!r.values.split_on_drag_and_drop && !r.values.close_empty_groups);
    assert_eq!(r.values.open_side_by_side_direction,SideBySideDirection::Down);
    assert_eq!(r.values.as_json()["workbench.editor.splitOnDragAndDrop"],false);
    assert_eq!(r.origin("workbench.editor.splitSizing"),Some(Layer::Workspace));
    assert_eq!(r.origin("workbench.editor.openSideBySideDirection"),Some(Layer::User));
}
