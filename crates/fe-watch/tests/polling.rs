// Nonrecursive CRUD, replacement and cancellation cases adapted from
// Code-OSS file watcher tests. Copyright (c) Microsoft Corporation.
// MIT: see ../LICENSE-CODE-OSS.txt.
#![cfg(unix)]
use fe_watch::*;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
const TICK: Duration = Duration::from_millis(100);
fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if predicate() {
            return;
        }
        assert!(Instant::now() < deadline, "watch timed out");
        thread::sleep(Duration::from_millis(10));
    }
}
fn put(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
fn ready(w: &Watcher) {
    wait(|| w.status().ready);
}
fn event(w: &Watcher, path: &str, kind: ChangeKind) {
    wait(|| {
        w.take_changes().is_some_and(|batch| {
            batch
                .changes
                .iter()
                .any(|c| c.path == Path::new(path) && c.kind == kind)
        })
    });
}
#[test]
fn nonrecursive_basics_modify_add_rename_and_delete() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "one", "old");
    let w = Watcher::start(t.path(), WatchTargets::default(), TICK).unwrap();
    ready(&w);
    assert!(w.take_changes().is_none());
    put(t.path(), "one", "new text");
    event(&w, "one", ChangeKind::Modified);
    put(t.path(), "two", "2");
    event(&w, "two", ChangeKind::Added);
    fs::rename(t.path().join("two"), t.path().join("renamed")).unwrap();
    let mut old_seen = false;
    let mut new_seen = false;
    wait(|| {
        if let Some(b) = w.take_changes() {
            for c in b.changes {
                old_seen |= c.path == Path::new("two") && c.kind == ChangeKind::Deleted;
                new_seen |= c.path == Path::new("renamed") && c.kind == ChangeKind::Added;
            }
        }
        old_seen && new_seen
    });
    fs::remove_file(t.path().join("one")).unwrap();
    event(&w, "one", ChangeKind::Deleted);
}
#[test]
fn atomic_replacement_same_path_reports_modified() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "a", "original");
    let w = Watcher::start(t.path(), WatchTargets::default(), TICK).unwrap();
    ready(&w);
    put(t.path(), "replacement", "new text");
    fs::rename(t.path().join("replacement"), t.path().join("a")).unwrap();
    event(&w, "a", ChangeKind::Modified);
}
#[test]
fn explicit_document_watched_even_without_parent_expansion() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "src/deep/a.rs", "old");
    put(t.path(), "src/deep/unwatched", "unchanged");
    let targets = WatchTargets {
        documents: vec!["src/deep/a.rs".into()],
        ..Default::default()
    };
    let w = Watcher::start(t.path(), targets, TICK).unwrap();
    ready(&w);
    put(t.path(), "src/deep/a.rs", "changed");
    event(&w, "src/deep/a.rs", ChangeKind::Modified);
    put(t.path(), "src/deep/unwatched", "not watched");
    thread::sleep(TICK * 3);
    let b = w.take_changes();
    assert!(b.is_none_or(|b| !b
        .changes
        .iter()
        .any(|c| c.path == Path::new("src/deep/unwatched"))));
}
#[test]
fn explicit_expanded_directories_rebase_without_fake_root_changes() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "src/nested/old", "baseline");
    let w = Watcher::start(t.path(), WatchTargets::default(), TICK).unwrap();
    ready(&w);
    w.set_targets(WatchTargets {
        directories: vec!["src/nested".into()],
        documents: vec![],
    })
    .unwrap();
    ready(&w);
    assert!(w.take_changes().is_none());
    put(t.path(), "src/nested/new", "new");
    event(&w, "src/nested/new", ChangeKind::Added);
    w.set_targets(WatchTargets::default()).unwrap();
    ready(&w);
    assert!(w.take_changes().is_none());
    fs::remove_file(t.path().join("src/nested/new")).unwrap();
    thread::sleep(TICK * 3);
    assert!(w.take_changes().is_none_or(|b| !b
        .changes
        .iter()
        .any(|x| x.path == Path::new("src/nested/new"))));
}
#[test]
fn changing_watch_targets_keeps_existing_open_file_signal() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "a", "old");
    put(t.path(), "src/f", "one");
    let w = Watcher::start(t.path(), WatchTargets::default(), TICK).unwrap();
    ready(&w);
    put(t.path(), "a", "changed");
    w.set_targets(WatchTargets {
        directories: vec!["src".into()],
        documents: vec!["a".into()],
    })
    .unwrap();
    ready(&w);
    event(&w, "a", ChangeKind::Modified);
}
#[test]
fn never_follows_link_or_scans_excluded_generated_tree() {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "hidden", "outside");
    symlink(outside.path(), t.path().join("alias")).unwrap();
    symlink(outside.path().join("hidden"), t.path().join("linked_file")).unwrap();
    put(t.path(), "node_modules/generation", "old");
    put(t.path(), "safe", "here");
    assert!(Watcher::start(t.path().join("alias"), WatchTargets::default(), TICK).is_err());
    let w = Watcher::start(
        t.path(),
        WatchTargets {
            directories: vec!["alias".into()],
            documents: vec!["alias/hidden".into(), "linked_file".into(), "safe".into()],
        },
        TICK,
    )
    .unwrap();
    ready(&w);
    put(outside.path(), "hidden", "updated outside");
    put(t.path(), "node_modules/generation", "updated ignored");
    thread::sleep(TICK * 3);
    assert!(w.take_changes().is_none_or(|b| b
        .changes
        .iter()
        .all(|c| c.path == Path::new("node_modules") && c.kind == ChangeKind::Modified)));
    // Replacing a previously observed regular document by a link is absence,
    // never reading or watching the link's target.
    fs::remove_file(t.path().join("safe")).unwrap();
    symlink(outside.path().join("hidden"), t.path().join("safe")).unwrap();
    event(&w, "safe", ChangeKind::Deleted);
    assert_eq!(
        fs::read_to_string(outside.path().join("hidden")).unwrap(),
        "updated outside"
    );
}
#[test]
fn unreadable_text_file_still_observable_via_metadata_only() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "no_read", "private");
    fs::set_permissions(t.path().join("no_read"), fs::Permissions::from_mode(0o000)).unwrap();
    let w = Watcher::start(
        t.path(),
        WatchTargets {
            documents: vec!["no_read".into()],
            ..Default::default()
        },
        TICK,
    )
    .unwrap();
    ready(&w);
    assert!(!w.status().incomplete);
    fs::set_permissions(t.path().join("no_read"), fs::Permissions::from_mode(0o600)).unwrap();
    event(&w, "no_read", ChangeKind::Modified);
}
#[test]
fn queue_overflow_requests_refresh_instead_of_partial_changes() {
    let t = tempfile::tempdir().unwrap();
    let w = Watcher::start_with_limits(
        t.path(),
        WatchTargets::default(),
        TICK,
        WatchLimits {
            entries: 100,
            pending_events: 2,
        },
    )
    .unwrap();
    ready(&w);
    for i in 0..5 {
        put(t.path(), &format!("n{i}"), "new");
    }
    wait(|| {
        w.take_changes().is_some_and(|b| {
            if b.overflow {
                assert!(b.changes.is_empty());
                true
            } else {
                false
            }
        })
    });
    put(t.path(), "after", "after overflow");
    event(&w, "after", ChangeKind::Added);
}
#[test]
fn scan_overflow_never_fabricates_deletions_from_incomplete_baseline() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "original", "old");
    let w = Watcher::start_with_limits(
        t.path(),
        WatchTargets::default(),
        TICK,
        WatchLimits {
            entries: 4,
            pending_events: 20,
        },
    )
    .unwrap();
    ready(&w);
    for i in 0..5 {
        put(t.path(), &format!("too-many{i}"), "more");
    }
    wait(|| w.status().incomplete);
    assert!(!w.status().ready);
    let first = w.take_changes().unwrap();
    assert!(first.overflow && first.changes.is_empty());
    for i in 0..5 {
        fs::remove_file(t.path().join(format!("too-many{i}"))).unwrap();
    }
    ready(&w);
    let recovered = w.take_changes().unwrap();
    assert!(recovered.overflow && recovered.changes.is_empty());
    put(t.path(), "original", "changed");
    event(&w, "original", ChangeKind::Modified);
}
#[test]
fn root_replacement_never_reattaches_to_unapproved_new_directory() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("selected");
    let moved = t.path().join("old");
    fs::create_dir(&root).unwrap();
    put(&root, "a", "old");
    let w = Watcher::start(&root, WatchTargets::default(), TICK).unwrap();
    ready(&w);
    fs::rename(&root, &moved).unwrap();
    fs::create_dir(&root).unwrap();
    put(&root, "other", "not the original");
    wait(|| w.status().root_unavailable);
    assert!(!w.status().ready);
    let b = w.take_changes().unwrap();
    assert!(b.root_unavailable && b.overflow);
    assert!(b.changes.is_empty());
    fs::remove_file(root.join("other")).unwrap();
    fs::remove_dir(&root).unwrap();
    fs::rename(&moved, &root).unwrap();
    ready(&w);
    assert!(w.take_changes().unwrap().overflow);
    put(&root, "a", "changed original");
    event(&w, "a", ChangeKind::Modified);
}
#[test]
fn stop_prevents_later_events_and_target_restarts() {
    let t = tempfile::tempdir().unwrap();
    let w = Watcher::start(t.path(), WatchTargets::default(), TICK).unwrap();
    ready(&w);
    w.stop();
    assert!(w.status().stopped);
    assert!(!w.status().ready);
    assert!(w
        .set_targets(WatchTargets {
            directories: vec!["a".into()],
            documents: vec![]
        })
        .is_err());
    put(t.path(), "after-stop", "new");
    thread::sleep(TICK * 3);
    assert!(w.take_changes().is_none());
}
#[test]
fn validation_relative_bounds_and_no_same_target_churn() {
    let t = tempfile::tempdir().unwrap();
    for targets in [
        WatchTargets {
            directories: vec!["../escape".into()],
            documents: vec![],
        },
        WatchTargets {
            directories: vec![],
            documents: vec!["/elsewhere".into()],
        },
        WatchTargets {
            directories: vec![],
            documents: vec![".git/config".into()],
        },
        WatchTargets {
            directories: (0..MAX_DIRECTORIES + 1)
                .map(|i| PathBuf::from(format!("d{i}")))
                .collect(),
            documents: vec![],
        },
    ] {
        assert!(Watcher::start(t.path(), targets, TICK).is_err());
    }
    let w = Watcher::start(
        t.path(),
        WatchTargets {
            directories: vec!["src".into(), "src".into()],
            documents: vec![],
        },
        TICK,
    )
    .unwrap();
    ready(&w);
    let generation = w.status().generation;
    w.set_targets(WatchTargets {
        directories: vec!["src".into()],
        documents: vec![],
    })
    .unwrap();
    assert_eq!(w.status().generation, generation);
    assert!(w.status().ready);
}
#[test]
fn selecting_excluded_directory_does_not_invent_creation_or_deletion() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "node_modules/package/a", "old");
    let w = Watcher::start(t.path(), WatchTargets::default(), TICK).unwrap();
    ready(&w);
    w.set_targets(WatchTargets {
        directories: vec!["node_modules".into()],
        documents: vec![],
    })
    .unwrap();
    ready(&w);
    assert!(w.take_changes().is_none());
    put(t.path(), "node_modules/new", "new");
    event(&w, "node_modules/new", ChangeKind::Added);
    w.set_targets(WatchTargets::default()).unwrap();
    ready(&w);
    assert!(w.take_changes().is_none());
}

fn approved_identity(root: &Path) -> (fs::File, RootIdentity) {
    use std::os::unix::fs::MetadataExt;
    // Synthetic fixture's selected directory handle, held across replacement.
    let selected = fs::File::open(root).unwrap();
    let metadata = selected.metadata().unwrap();
    assert!(metadata.is_dir());
    (selected, (metadata.dev(), metadata.ino()))
}

#[test]
fn expected_root_refuses_replacement_before_worker_start_and_accepts_new_approval() {
    let t = tempfile::tempdir().unwrap();
    let parent = t.path().canonicalize().unwrap();
    let root = parent.join("selected");
    let moved = parent.join("original");
    fs::create_dir(&root).unwrap();
    put(&root, "original.txt", "old");
    let (_approved, identity) = approved_identity(&root);
    fs::rename(&root, &moved).unwrap();
    fs::create_dir(&root).unwrap();
    put(&root, "replacement.txt", "new");
    // The originally approved handle remains alive, making substitution
    // distinguishable by physical inode. Failure happens before a watcher
    // is returned (and before any baseline/child metadata scan is started).
    let refused = Watcher::start_expected(&root, identity, WatchTargets::default(), TICK);
    assert_eq!(
        refused.err().unwrap().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    let (_new_approval, replacement_identity) = approved_identity(&root);
    assert_ne!(identity, replacement_identity);
    let w = Watcher::start_expected(&root, replacement_identity, WatchTargets::default(), TICK)
        .unwrap();
    ready(&w);
    assert!(w.take_changes().is_none());
    put(&root, "new-after-approval.txt", "new");
    event(&w, "new-after-approval.txt", ChangeKind::Added);
}

#[test]
fn expected_root_rejects_final_and_ancestor_links_even_to_same_approved_inode() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let parent = base.join("parent");
    let moved_parent = base.join("moved-parent");
    let root = parent.join("selected");
    fs::create_dir_all(&root).unwrap();
    put(&root, "a", "original");
    let (_approved, identity) = approved_identity(&root);
    let moved = root.with_file_name("held");
    fs::rename(&root, &moved).unwrap();
    symlink(&moved, &root).unwrap();
    let (_alias, alias_identity) = approved_identity(&root);
    assert_eq!(identity, alias_identity);
    assert!(Watcher::start_expected(&root, identity, WatchTargets::default(), TICK).is_err());
    fs::remove_file(&root).unwrap();
    fs::rename(&moved, &root).unwrap();
    fs::rename(&parent, &moved_parent).unwrap();
    symlink(&moved_parent, &parent).unwrap();
    let (_ancestor_alias, alias_identity) = approved_identity(&root);
    assert_eq!(identity, alias_identity);
    // Final directory is not itself a symlink; its ancestor is. The
    // expected startup must not canonicalize that substituted component.
    assert!(fs::symlink_metadata(&root).unwrap().is_dir());
    assert!(Watcher::start_expected(&root, identity, WatchTargets::default(), TICK).is_err());
    fs::remove_file(&parent).unwrap();
    fs::rename(&moved_parent, &parent).unwrap();
    let watch = Watcher::start_expected(&root, identity, WatchTargets::default(), TICK).unwrap();
    ready(&watch);
}

#[test]
fn expected_root_poll_rejects_substituted_ancestor_and_never_publishes_alias_changes() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let parent = base.join("parent");
    let moved = base.join("moved-parent");
    let root = parent.join("selected");
    fs::create_dir_all(&root).unwrap();
    put(&root, "before.txt", "x");
    let (_approved, identity) = approved_identity(&root);
    let w = Watcher::start_expected(&root, identity, WatchTargets::default(), TICK).unwrap();
    ready(&w);
    fs::rename(&parent, &moved).unwrap();
    symlink(&moved, &parent).unwrap();
    put(
        &moved.join("selected"),
        "while-aliased.txt",
        "not a valid selected path",
    );
    wait(|| w.status().root_unavailable);
    assert!(!w.status().ready);
    let batch = w.take_changes().unwrap();
    assert!(batch.root_unavailable && batch.overflow && batch.changes.is_empty());
    thread::sleep(TICK * 3);
    assert!(w.take_changes().is_none());
    fs::remove_file(&parent).unwrap();
    fs::rename(&moved, &parent).unwrap();
    // Returning to the identical physically approved root with actual
    // no-follow ancestry is not reauthorization of a replacement.
    ready(&w);
    assert!(w.take_changes().unwrap().overflow);
    put(&root, "after-original-restored.txt", "valid");
    event(&w, "after-original-restored.txt", ChangeKind::Added);
}
