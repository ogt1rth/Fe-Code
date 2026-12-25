use fe_settings::{resolve, FontFamilies, FontWeight, Layer, SessionOverrides, SettingValue, Settings};
#[test]
fn font_requests_preserve_order_scopes_and_numeric_weight() {
    let f=FontFamilies::parse("'Missing, Font', Menlo, monospace").unwrap();
    assert_eq!(f.names(),["missing, font","menlo","monospace"]);
    for bad in ["../../some.ttf","url(/tmp/font)", "file:font","one\nrequest","'unterminated","a;b"] {assert!(FontFamilies::parse(bad).is_none());}
    assert!(FontFamilies::parse(&"x".repeat(513)).is_none());
    for bad in ["0200","0","1001","3.5","heavy","-1"]{assert!(FontWeight::parse(bad).is_none());}
    let key="editor.fontWeight";
    let mut user=SessionOverrides::default();user.set(key,SettingValue::Text("bold".into())).unwrap();
    let raw=r#"{"[rust]":{"editor.fontFamily":"Monaco, monospace","editor.fontWeight":550}}"#;
    let rust=resolve(Some(user.json()),Some(raw),Some("rust"));
    assert_eq!(rust.values.font_weight,FontWeight::Number(550));
    assert_eq!(rust.values.font_family.names(),["monaco","monospace"]);
    assert_eq!(rust.origin(key),Some(Layer::WorkspaceLanguage));
    assert_eq!(rust.values.get(key),Some(SettingValue::Text("550".into())));
    assert_eq!(rust.values.as_json()[key],"550");
    let js=resolve(Some(user.json()),Some(raw),Some("javascript"));
    assert_eq!(js.values.font_weight,FontWeight::Bold);
    assert_eq!(js.values.font_family,Settings::default().font_family);
    let invalid=resolve(Some(user.json()),Some(r#"{"editor.fontFamily":"/tmp/f.ttf","editor.fontWeight":1001}"#),None);
    assert_eq!(invalid.diagnostics.len(),2);
    assert_eq!(invalid.values.font_weight,FontWeight::Number(1000));
    assert_eq!(resolve(None,Some(r#"{"editor.fontWeight":450.9}"#),None).values.font_weight,FontWeight::Number(450));
}
