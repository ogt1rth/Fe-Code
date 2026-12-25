#![cfg(unix)]
use fe_settings::*;
use std::{fs, os::unix::fs::symlink};

#[test]
fn explicit_export_and_import_roundtrip_without_overwriting_or_scanning() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let file = root.join("fe-settings.json");
    let mut user = SessionOverrides::default();
    user.set("editor.fontSize", SettingValue::Float(20.)).unwrap();
    user.set("editor.tabSize", SettingValue::Integer(2)).unwrap();
    export_profile(&file, &user).unwrap();
    let bytes = fs::read(&file).unwrap();
    let imported = import_profile(&file).unwrap();
    assert!(imported.diagnostics.is_empty());
    assert_eq!(imported.user.json(), user.json());
    user.clear();
    assert!(export_profile(&file, &user).is_err());
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1); // no leaked temp
}

#[test]
fn profiles_refuse_links_traversal_wrong_kind_and_missing_source() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    let real = other.join("profile.json");
    fs::write(&real, r#"{"editor.tabSize":3}"#).unwrap();
    let symlink_leaf = root.join("link.json");
    symlink(&real, &symlink_leaf).unwrap();
    let symlink_parent = root.join("linkdir");
    symlink(&other, &symlink_parent).unwrap();
    for p in [symlink_leaf, symlink_parent.join("profile.json"), other.join("../other/profile.json")] {
        assert!(import_profile(&p).is_err());
        assert!(export_profile(&p, &SessionOverrides::default()).is_err());
    }
    assert_eq!(fs::read_to_string(real).unwrap(), r#"{"editor.tabSize":3}"#);
    let folder = root.join("dir.json");
    fs::create_dir(&folder).unwrap();
    assert!(import_profile(&folder).is_err());
    assert!(export_profile(&folder, &SessionOverrides::default()).is_err());
    let absent = root.join("absent.json");
    assert!(import_profile(&absent).is_err());
    assert!(!absent.exists());
    let wrong_kind = root.join("not-a-profile.sh");
    assert!(export_profile(&wrong_kind, &SessionOverrides::default()).is_err());
    assert!(!wrong_kind.exists());
}

#[test]
fn invalid_oversized_or_non_utf8_profile_is_not_silently_loaded() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().canonicalize().unwrap().join("user.jsonc");
    fs::write(&path, "{ broken").unwrap();
    assert!(import_profile(&path).is_err());
    fs::write(&path, vec![b' '; MAX_CONFIG_BYTES+1]).unwrap();
    assert!(import_profile(&path).is_err());
    fs::write(&path, [0xFF]).unwrap();
    assert!(import_profile(&path).is_err());
    fs::write(&path, r#"{
        "editor.tabSize":2, "terminal.integrated.shell.osx":"untrusted",
        "[rust]":{"editor.tabSize":7}
    }"#).unwrap();
    let imported = import_profile(&path).unwrap();
    assert_eq!(imported.user.values().tab_size, 2);
    assert!(!imported.diagnostics.is_empty());
    assert!(!imported.user.json().contains("shell"));
    assert!(!imported.user.json().contains("[rust]"));
}
