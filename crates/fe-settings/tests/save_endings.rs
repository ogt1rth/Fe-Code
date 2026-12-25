use fe_settings::{resolve, Layer, SessionOverrides, SettingValue, Settings};

#[test]
fn save_ending_settings_are_opt_in_language_scoped_and_typed() {
    let defaults=Settings::default();
    assert!(!defaults.insert_final_newline && !defaults.trim_final_newlines);
    let insert="files.insertFinalNewline";
    let trim="files.trimFinalNewlines";
    let mut session=SessionOverrides::default();
    session.set(trim,SettingValue::Bool(true)).unwrap();
    assert!(session.set(insert,SettingValue::Integer(1)).is_err());
    let ws=r#"{"[rust]":{"files.insertFinalNewline":true,"files.trimFinalNewlines":false}}"#;
    let rust=resolve(Some(session.json()),Some(ws),Some("rust"));
    assert!(rust.diagnostics.is_empty());
    assert_eq!(rust.origin(trim),Some(Layer::WorkspaceLanguage));
    assert!(rust.values.insert_final_newline && !rust.values.trim_final_newlines);
    assert_eq!(rust.values.as_json()[insert],true);
    let plain=resolve(Some(session.json()),Some(ws),Some("plaintext"));
    assert_eq!(plain.values.get(trim),Some(SettingValue::Bool(true)));
    assert!(!plain.values.insert_final_newline);
}
