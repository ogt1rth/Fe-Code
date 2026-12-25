// Source-derived active-group, ordered-view and MRU serialization contracts:
// src/vs/workbench/browser/parts/editor/editorPart.ts and
// src/vs/workbench/common/editor/editorGroupModel.ts; their matching tests.
// Copyright (c) Microsoft Corporation. All rights reserved.
// MIT: see ../LICENSE-CODE-OSS.txt.
#![cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
use fe_session::*;
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

fn sample(root: PathBuf) -> Session {
    let file = |path: &str, inode: u64, text: &str| SavedCopy {
        path: path.into(),
        identity: FileIdentity { device: 1, inode },
        bytes: text.len() as u64,
        virtualized: false,
        sha256: fingerprint(text.as_bytes()).unwrap(),
    };
    let view = |copy, anchor, head, row| SavedView {
        copy,
        selection: Selection { anchor, head },
        scroll: SavedScroll {
            first_row: row,
            within_row: 3.5,
            horizontal: 4.,
        },
    };
    Session {
        split_workspace: Some(SplitWorkspaceSession {
            root,
            root_identity: FileIdentity {
                device: 1,
                inode: 8,
            },
            copies: vec![file("a.rs", 10, "secret text"), file("b.rs", 11, "other")],
            editors: EditorSession {
                layout: SavedLayout::Split {
                    axis: SplitAxis::Horizontal,
                    first_per_mille: 640,
                    first: Box::new(SavedLayout::Group { group: 0 }),
                    second: Box::new(SavedLayout::Group { group: 1 }),
                },
                groups: vec![
                    SavedGroup {
                        views: vec![view(0, 2, 1, 4), view(1, 0, 2, 1)],
                        active_view: Some(1),
                        mru: vec![1, 0],
                    },
                    SavedGroup {
                        views: vec![view(0, 7, 5, 2)],
                        active_view: Some(0),
                        mru: vec![0],
                    },
                ],
                active_group: 1,
                mru: vec![1, 0],
            },
        }),
        ..Default::default()
    }
}

#[test]
fn v2_split_metadata_roundtrip_shares_copy_no_content_or_consent() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SessionStore::open(tmp.path()).unwrap();
    let state = sample(tmp.path().join("not-opened"));
    store.save(&state).unwrap();
    let got = store.load().unwrap().unwrap();
    assert_eq!(got, state);
    assert_eq!(got.version, 2);
    assert!(got.restore_plan(true).is_none());
    assert!(got.split_restore_plan(false).is_none());
    let plan = got.split_restore_plan(true).unwrap();
    assert_eq!(plan.copies.len(), 2);
    assert_eq!(
        plan.editors.groups[0].views[0].copy,
        plan.editors.groups[1].views[0].copy
    );
    assert_ne!(
        plan.editors.groups[0].views[0].selection,
        plan.editors.groups[1].views[0].selection
    );
    let json = fs::read_to_string(store.path()).unwrap();
    assert!(!json.contains("secret text"));
    assert!(!json.contains("consent"));
    assert!(!plan.root.exists()); // data layer must never read or open it.
}

#[test]
fn v1_reads_as_v2_without_implicit_disk_migration() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SessionStore::open(tmp.path()).unwrap();
    let mut old = Session {
        version: 1,
        last_workspace: Some(WorkspaceSession {
            root: tmp.path().join("old"),
            tabs: vec![TabSession {
                path: "old.rs".into(),
                selection: Selection { anchor: 1, head: 0 },
            }],
            active_tab: Some(0),
        }),
        ..Default::default()
    };
    old.remember_workspace(tmp.path().join("old")).unwrap();
    let bytes = serde_json::to_vec(&old).unwrap();
    fs::write(store.path(), &bytes).unwrap();
    fs::set_permissions(store.path(), fs::Permissions::from_mode(0o600)).unwrap();
    let loaded = store.load().unwrap().unwrap();
    assert_eq!(loaded.version, VERSION);
    assert_eq!(loaded.last_workspace, old.last_workspace);
    assert!(loaded.split_workspace.is_none());
    assert_eq!(fs::read(store.path()).unwrap(), bytes);
    store.save(&loaded).unwrap(); // explicit save can upgrade.
    assert_eq!(store.load().unwrap().unwrap(), loaded);
}

#[test]
fn v2_hostile_or_inconsistent_metadata_never_publishes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SessionStore::open(tmp.path()).unwrap();
    let good = sample(tmp.path().join("root"));
    store.save(&good).unwrap();
    let original = fs::read(store.path()).unwrap();
    for case in 0..10 {
        let mut invalid = good.clone();
        let plan = invalid.split_workspace.as_mut().unwrap();
        match case {
            0 => plan.copies[1].identity = plan.copies[0].identity,
            1 => plan.copies[1].path = "../unscoped".into(),
            2 => plan.editors.groups[0].views[1].copy = 0,
            3 => plan.editors.groups[0].mru = vec![0, 0],
            4 => plan.editors.layout = SavedLayout::Group { group: 1 },
            5 => plan.editors.groups[1].views[0].copy = 99,
            6 => plan.editors.groups[0].active_view = Some(0),
            7 => plan.editors.groups[1].views[0].scroll.within_row = f32::NAN,
            8 => plan.copies[1].bytes = MAX_SPLIT_COPY_BYTES + 1,
            9 => match &mut plan.editors.layout {
                SavedLayout::Split {
                    first_per_mille, ..
                } => *first_per_mille = 99,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        }
        assert!(store.save(&invalid).is_err(), "case {case}");
        assert!(invalid.split_restore_plan(true).is_none());
        assert_eq!(fs::read(store.path()).unwrap(), original);
    }
    let mut old = good.clone();
    old.version = 1;
    assert!(store.save(&old).is_err());
    let mut mixed = good.clone();
    mixed.last_workspace = Some(WorkspaceSession {
        root: tmp.path().join("x"),
        tabs: vec![],
        active_tab: None,
    });
    assert!(store.save(&mixed).is_err());
    // Unknown content/approval keys are refused, not silently ignored.
    let mut json: serde_json::Value = serde_json::from_slice(&original).unwrap();
    json["split_workspace"]["copies"][0]["contents"] = "unapproved".into();
    let hostile = serde_json::to_vec(&json).unwrap();
    fs::write(store.path(), &hostile).unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&good).is_err());
    assert_eq!(fs::read(store.path()).unwrap(), hostile);
}

#[test]
fn fingerprint_known_sha256_vector() {
    assert_eq!(
        fingerprint(b"abc").unwrap(),
        [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad
        ]
    );
}
