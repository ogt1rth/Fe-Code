use fe_settings::{resolve, Layer, SessionOverrides, SettingValue, Settings, MAX_SEARCH_DELAY_MS};

const ON: &str = "search.searchOnType";
const DELAY: &str = "search.searchOnTypeDebouncePeriod";

#[test]
fn search_timing_resolves_user_workspace_and_session_as_non_language_preferences() {
    let defaults = Settings::default();
    assert!(defaults.search_on_type);
    assert_eq!(defaults.search_delay_ms, 300);

    let mut session = SessionOverrides::default();
    session.set(ON, SettingValue::Bool(false)).unwrap();
    session.set(DELAY, SettingValue::Integer(125)).unwrap();
    let workspace = r#"{
        "search": {"searchOnTypeDebouncePeriod": 0},
        "[rust]": {"search.searchOnType": true}
    }"#;
    let result = resolve(Some(session.json()), Some(workspace), Some("rust"));
    assert!(!result.values.search_on_type);
    assert_eq!(result.values.search_delay_ms, 0);
    assert_eq!(result.origin(ON), Some(Layer::User));
    assert_eq!(result.origin(DELAY), Some(Layer::Workspace));
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(result.values.get(ON), Some(SettingValue::Bool(false)));
    let exported=result.values.as_json();
    assert_eq!(exported[ON], false);
    assert_eq!(exported[DELAY], 0);
    assert!(session.reset(DELAY));
    assert_eq!(session.values().search_delay_ms, 300);
}

#[test]
fn invalid_delay_or_switch_does_not_change_previous_layer() {
    let user = r#"{"search.searchOnType":false,"search.searchOnTypeDebouncePeriod":45}"#;
    for bad in ["-1","1.5","2147483648","\"300\""] {
        let workspace=format!(r#"{{"{ON}":1,"{DELAY}":{bad}}}"#);
        let resolved=resolve(Some(user),Some(&workspace),None);
        assert!(!resolved.values.search_on_type);
        assert_eq!(resolved.values.search_delay_ms,45);
        assert_eq!(resolved.diagnostics.len(),2);
    }
    let mut session=SessionOverrides::default();
    session.set(DELAY,SettingValue::Integer(u64::from(MAX_SEARCH_DELAY_MS))).unwrap();
    assert!(session.set(DELAY,SettingValue::Integer(u64::from(MAX_SEARCH_DELAY_MS)+1)).is_err());
}
