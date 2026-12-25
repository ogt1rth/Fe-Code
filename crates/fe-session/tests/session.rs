// Data-only roundtrip and active-tab/MRU cases adapted from Code-OSS
// workspaces history storage and editor group serialization tests.
// Copyright (c) Microsoft Corporation. All rights reserved.
// MIT: see ../LICENSE-CODE-OSS.txt.
#![cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
use fe_session::*;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};
fn setup() -> (tempfile::TempDir, SessionStore) {
    let d = tempfile::tempdir().unwrap();
    let store = SessionStore::open(d.path()).unwrap();
    (d, store)
}
fn sample(root: &Path) -> Session {
    let mut s = Session::default();
    s.layout.sidebar_width = 238.5;
    s.layout.panel_visible = true;
    s.layout.panel_height = 220.;
    s.remember_workspace(root).unwrap();
    s.last_workspace = Some(WorkspaceSession {
        root: root.to_path_buf(),
        tabs: vec![
            TabSession {
                path: "src/世界.rs".into(),
                selection: Selection { anchor: 7, head: 3 },
            },
            TabSession {
                path: "README.md".into(),
                selection: Selection { anchor: 0, head: 1 },
            },
        ],
        active_tab: Some(1),
    });
    s
}
fn private_write(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}
#[test]
fn initial_state_does_not_create_or_read_a_workspace() {
    let (d, store) = setup();
    assert!(store.load().unwrap().is_none());
    assert!(!store.path().exists());
    assert!(SessionStore::open(d.path().join("missing")).is_err());
    assert!(!d.path().join("missing").exists());
    let nonexistent = d.path().join("workspace-not-created");
    let state = sample(&nonexistent);
    store.save(&state).unwrap();
    let got = store.load().unwrap().unwrap();
    assert_eq!(got, state);
    assert!(!nonexistent.exists());
    assert!(got.restore_plan(false).is_none());
    assert_eq!(got.restore_plan(true).unwrap().root, nonexistent);
    assert!(!nonexistent.exists()); // even approval returns metadata only
}
#[test]
fn source_style_history_and_active_tab_metadata_roundtrip() {
    let (d, store) = setup();
    let workspace = d.path().join("project");
    fs::create_dir(&workspace).unwrap();
    fs::write(
        workspace.join("README.md"),
        b"distinct secret file payload never saved",
    )
    .unwrap();
    let s = sample(&workspace);
    store.save(&s).unwrap();
    let got = store.load().unwrap().unwrap();
    assert_eq!(got, s);
    assert_eq!(got.last_workspace.as_ref().unwrap().active_tab, Some(1));
    assert_eq!(
        got.last_workspace.as_ref().unwrap().tabs[0].selection,
        Selection { anchor: 7, head: 3 }
    );
    let bytes = fs::read(store.path()).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("distinct secret file payload"));
    let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed.as_object().unwrap().len(), 4);
    assert_eq!(
        parsed["last_workspace"]["tabs"][0]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        fs::metadata(store.path()).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read(workspace.join("README.md")).unwrap(),
        b"distinct secret file payload never saved"
    );
}
#[test]
fn mru_dedup_order_cap_and_clear_metadata() {
    let (d, store) = setup();
    let mut s = Session::default();
    for i in 0..MAX_RECENT + 10 {
        s.remember_workspace(d.path().join(format!("w{i}")))
            .unwrap();
    }
    assert_eq!(s.recent_workspaces.len(), MAX_RECENT);
    assert_eq!(
        s.recent_workspaces[0],
        d.path().join(format!("w{}", MAX_RECENT + 9))
    );
    let old = s.recent_workspaces[10].clone();
    s.remember_workspace(&old).unwrap();
    assert_eq!(s.recent_workspaces[0], old);
    assert_eq!(s.recent_workspaces.iter().filter(|p| **p == old).count(), 1);
    s.last_workspace = sample(&old).last_workspace;
    store.save(&s).unwrap();
    s.clear_workspace_history();
    store.save(&s).unwrap();
    let s = store.load().unwrap().unwrap();
    assert!(s.recent_workspaces.is_empty());
    assert!(s.last_workspace.is_none());
    assert!(s.restore_plan(true).is_none());
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
}
#[test]
fn invalid_absolute_tab_and_selection_data_never_publish() {
    let (d, store) = setup();
    let root = d.path().join("root");
    for path in [
        PathBuf::from("../escape"),
        PathBuf::from("/absolute"),
        PathBuf::new(),
        PathBuf::from("src/../../wrong"),
        PathBuf::from(".git/config"),
        PathBuf::from("a\0b"),
    ] {
        let mut s = sample(&root);
        s.last_workspace.as_mut().unwrap().tabs[0].path = path;
        assert!(s.validate().is_err());
        assert!(store.save(&s).is_err());
        assert!(s.restore_plan(true).is_none());
    }
    let mut s = sample(&root);
    s.last_workspace.as_mut().unwrap().tabs[0].selection.head = MAX_SELECTION_INDEX + 1;
    assert!(store.save(&s).is_err());
    let mut s = sample(&root);
    s.last_workspace.as_mut().unwrap().active_tab = Some(2);
    assert!(store.save(&s).is_err());
    let mut s = sample(&root);
    s.last_workspace.as_mut().unwrap().root = "relative".into();
    assert!(store.save(&s).is_err());
    let mut s = sample(&root);
    s.recent_workspaces.push(root.clone());
    assert!(store.save(&s).is_err());
    let mut s = sample(&root);
    s.layout.sidebar_width = f32::NAN;
    assert!(store.save(&s).is_err());
    let mut s = sample(&root);
    let tab = s.last_workspace.as_ref().unwrap().tabs[0].clone();
    s.last_workspace.as_mut().unwrap().tabs.push(tab);
    assert!(store.save(&s).is_err());
    assert!(!store.path().exists());
}
#[test]
fn malformed_and_future_version_records_preserved_on_save() {
    let (d, store) = setup();
    for bytes in [
        &b"{not json"[..],
        &b"{\"version\":2}"[..],
        &b"{\"version\":1,\"terminal_history\":\"scope violation\"}"[..],
    ] {
        private_write(&store.path(), bytes);
        assert!(store.load().is_err());
        assert!(store.save(&sample(&d.path().join("future"))).is_err());
        assert_eq!(fs::read(store.path()).unwrap(), bytes);
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }
}
#[test]
fn top_level_unknown_contents_field_refused_even_when_other_fields_valid() {
    let (d, store) = setup();
    let s = sample(&d.path().join("project"));
    store.save(&s).unwrap();
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    value["last_workspace"]["tabs"][0]["contents"] =
        serde_json::Value::String("unapproved buffer contents".into());
    let hostile = serde_json::to_vec(&value).unwrap();
    private_write(&store.path(), &hostile);
    assert!(store.load().is_err());
    assert!(store.save(&s).is_err());
    assert_eq!(fs::read(store.path()).unwrap(), hostile);
}
#[test]
fn refuses_oversized_record_and_paths() {
    let (d, store) = setup();
    let mut s = sample(&d.path().join("project"));
    s.last_workspace.as_mut().unwrap().tabs[0].path = "x".repeat(MAX_PATH_BYTES + 1).into();
    assert!(store.save(&s).is_err());
    private_write(&store.path(), &vec![b'x'; MAX_SESSION_BYTES + 1]);
    assert!(store.load().is_err());
    assert!(store.save(&Session::default()).is_err());
    assert_eq!(
        fs::metadata(store.path()).unwrap().len(),
        MAX_SESSION_BYTES as u64 + 1
    );
}
#[test]
fn symlink_hardlink_and_public_session_not_accessed_or_overwritten() {
    let (d, store) = setup();
    let outside = tempfile::tempdir().unwrap();
    let outside_file = outside.path().join("other");
    private_write(&outside_file, b"other");
    symlink(&outside_file, store.path()).unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&Session::default()).is_err());
    fs::remove_file(store.path()).unwrap();
    fs::hard_link(&outside_file, store.path()).unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&Session::default()).is_err());
    fs::remove_file(store.path()).unwrap();
    assert_eq!(fs::read(outside_file).unwrap(), b"other");
    store.save(&Session::default()).unwrap();
    fs::set_permissions(store.path(), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&sample(&d.path().join("root"))).is_err());
}
#[test]
fn no_automatic_session_follow_after_app_dir_replaced() {
    let parent = tempfile::tempdir().unwrap();
    let app = parent.path().join("app");
    fs::create_dir(&app).unwrap();
    let store = SessionStore::open(&app).unwrap();
    store.save(&Session::default()).unwrap();
    fs::rename(&app, parent.path().join("old")).unwrap();
    fs::create_dir(&app).unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&Session::default()).is_err());
    assert!(!app.join(SESSION_FILENAME).exists());
    assert!(parent.path().join("old").join(SESSION_FILENAME).exists());
}
#[test]
fn concurrent_clones_publish_complete_private_json_and_no_staged_files() {
    let (d, store) = setup();
    let store = Arc::new(store);
    store.save(&Session::default()).unwrap();
    let writers = (0..4)
        .map(|i| {
            let store = store.clone();
            let root = d.path().join(format!("w{i}"));
            thread::spawn(move || {
                for _ in 0..4 {
                    store.save(&sample(&root)).unwrap();
                    assert!(store.load().unwrap().is_some());
                }
            })
        })
        .collect::<Vec<_>>();
    for w in writers {
        w.join().unwrap();
    }
    let got = store.load().unwrap().unwrap();
    assert!(got.last_workspace.is_some());
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
}
