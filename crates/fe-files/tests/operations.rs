// Selected safety cases adapted from Code-OSS test/browser/fileService.test.ts
// and explorerService.test.ts at the pinned source commit.
// Copyright (c) Microsoft Corporation. All rights reserved.
// Licensed under the MIT License; see ../LICENSE-CODE-OSS.txt.
#![cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
use fe_files::{EntryKind, FileOps, MAX_FILE_BYTES};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Barrier},
    thread,
};
fn setup() -> (tempfile::TempDir, FileOps) {
    let t = tempfile::tempdir().unwrap();
    let ops = FileOps::open(t.path()).unwrap();
    (t, ops)
}
fn put(root: &Path, relative: &str, contents: &[u8]) {
    let p = root.join(relative);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, contents).unwrap();
}
#[test]
fn create_directory_and_unicode_file_and_parent_refresh() {
    let (d, ops) = setup();
    let c = ops.create_dir("资料").unwrap();
    assert_eq!(c.kind, EntryKind::Directory);
    assert_eq!(c.affected_parents(), vec![PathBuf::new()]);
    let f = ops.create_file("资料/hello🦀.rs", "é\r\n").unwrap();
    assert_eq!(f.kind, EntryKind::File);
    assert_eq!(f.affected_parents(), vec![PathBuf::from("资料")]);
    assert_eq!(
        fs::read(d.path().join("资料/hello🦀.rs")).unwrap(),
        "é\r\n".as_bytes()
    );
    assert_eq!(fs::read_dir(d.path().join("资料")).unwrap().count(), 1);
    assert_eq!(f.retarget("资料/hello🦀.rs"), None);
}
#[test]
fn refuses_existing_file_directory_and_missing_parent_without_side_effects() {
    let (d, ops) = setup();
    put(d.path(), "file", b"old");
    fs::create_dir(d.path().join("dir")).unwrap();
    for path in ["file", "dir"] {
        assert_eq!(
            ops.create_file(path, "new").unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            ops.create_dir(path).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
    }
    assert!(ops.create_file("missing/a", "new").is_err());
    assert!(ops.create_dir("missing/b").is_err());
    assert_eq!(fs::read(d.path().join("file")).unwrap(), b"old");
    assert!(!d.path().join("missing").exists());
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
}
#[test]
fn upstream_move_conflict_preserves_both_files_even_when_target_empty() {
    // FileService: still requires overwrite permission; no overwrite path.
    let (d, ops) = setup();
    put(d.path(), "source", b"new");
    put(d.path(), "target", b"old");
    assert_eq!(
        ops.rename("source", "target").unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(d.path().join("source")).unwrap(), b"new");
    assert_eq!(fs::read(d.path().join("target")).unwrap(), b"old");
    fs::create_dir(d.path().join("dir")).unwrap();
    fs::create_dir(d.path().join("empty")).unwrap();
    assert!(ops.rename("dir", "empty").is_err());
    assert!(d.path().join("dir").is_dir());
    assert!(d.path().join("empty").is_dir());
    // Missing source must not remove target.
    assert!(ops.rename("missing", "target").is_err());
    assert_eq!(fs::read(d.path().join("target")).unwrap(), b"old");
}
#[test]
fn file_move_rename_preserves_bytes_and_mode_and_same_path_is_noop() {
    let (d, ops) = setup();
    put(d.path(), "a/file", b"payload");
    fs::create_dir(d.path().join("b")).unwrap();
    fs::set_permissions(d.path().join("a/file"), fs::Permissions::from_mode(0o740)).unwrap();
    let m = ops.move_path("a/file", "b/editor.rs").unwrap();
    assert_eq!(m.from, Some("a/file".into()));
    assert_eq!(m.to, Path::new("b/editor.rs"));
    assert_eq!(m.retarget("a/file"), Some("b/editor.rs".into()));
    assert_eq!(m.retarget("a/file/child"), None);
    assert_eq!(
        m.affected_parents(),
        vec![PathBuf::from("a"), PathBuf::from("b")]
    );
    assert!(!d.path().join("a/file").exists());
    assert_eq!(fs::read(d.path().join("b/editor.rs")).unwrap(), b"payload");
    assert_eq!(
        fs::metadata(d.path().join("b/editor.rs"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o740
    );
    let same = ops.rename("./b/editor.rs", "b/editor.rs").unwrap();
    assert!(same.unchanged);
    assert!(same.affected_parents().is_empty());
    assert!(same.retarget("b/editor.rs").is_none());
}
#[test]
fn upstream_folder_move_preserves_descendants_without_traversing_links() {
    // ExplorerService "preserves folder descendants, renames and recursive
    // nesting refreshes": the moved descendant remains reachable at new path.
    let (d, ops) = setup();
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "untouched", b"outside");
    put(d.path(), "from/nested/child.ts", b"child");
    fs::create_dir(d.path().join("target")).unwrap();
    symlink(outside.path().join("untouched"), d.path().join("from/link")).unwrap();
    let r = ops.rename("from", "target/moved").unwrap();
    assert_eq!(r.kind, EntryKind::Directory);
    assert_eq!(
        r.retarget("from/nested/child.ts"),
        Some("target/moved/nested/child.ts".into())
    );
    assert_eq!(r.retarget("from"), Some("target/moved".into()));
    assert_eq!(r.retarget("from-other/a"), None);
    assert_eq!(r.retarget("from/sub/../a"), None);
    assert_eq!(
        r.affected_parents(),
        vec![PathBuf::new(), PathBuf::from("target")]
    );
    assert_eq!(
        fs::read(d.path().join("target/moved/nested/child.ts")).unwrap(),
        b"child"
    );
    assert!(fs::symlink_metadata(d.path().join("target/moved/link"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::read(outside.path().join("untouched")).unwrap(),
        b"outside"
    );
    assert!(!d.path().join("from").exists());
}
#[test]
fn refuses_subtree_self_move_or_implicit_parent_creation() {
    let (d, ops) = setup();
    put(d.path(), "dir/sub/a", b"old");
    assert!(ops.rename("dir", "dir/sub/moved").is_err());
    assert!(ops.rename("dir", "absent/moved").is_err());
    assert_eq!(fs::read(d.path().join("dir/sub/a")).unwrap(), b"old");
    assert!(!d.path().join("absent").exists());
}
#[test]
fn no_escape_by_absolute_parent_link_or_version_control_metadata() {
    let (d, ops) = setup();
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "untouched", b"safe");
    put(d.path(), "source", b"here");
    put(d.path(), ".git/config", b"protected");
    symlink(outside.path(), d.path().join("linkdir")).unwrap();
    symlink(outside.path().join("untouched"), d.path().join("linkfile")).unwrap();
    for p in [
        Path::new(""),
        Path::new("."),
        Path::new(".."),
        Path::new("../new"),
        Path::new("linkdir/new"),
        Path::new(".git/config"),
        Path::new(".GIT/other"),
        outside.path().join("new").as_path(),
    ] {
        assert!(ops.create_file(p, "new").is_err(), "{p:?}");
        assert!(ops.create_dir(p).is_err());
        assert!(ops.rename("source", p).is_err());
    }
    assert!(ops.rename("linkfile", "new").is_err());
    assert!(ops.rename("linkdir", "new").is_err());
    assert!(ops.rename("source", "linkfile").is_err());
    assert_eq!(fs::read(outside.path().join("untouched")).unwrap(), b"safe");
    assert!(!outside.path().join("new").exists());
    assert_eq!(
        fs::read(d.path().join(".git/config")).unwrap(),
        b"protected"
    );
    assert_eq!(fs::read(d.path().join("source")).unwrap(), b"here");
}
#[test]
fn renamed_workspace_root_requires_reopen() {
    let parent = tempfile::tempdir().unwrap();
    let chosen = parent.path().join("chosen");
    put(&chosen, "a", b"old");
    let ops = FileOps::open(&chosen).unwrap();
    fs::rename(&chosen, parent.path().join("moved")).unwrap();
    put(&chosen, "a", b"replacement");
    assert!(ops.create_file("b", "new").is_err());
    assert!(ops.rename("a", "b").is_err());
    assert_eq!(fs::read(parent.path().join("moved/a")).unwrap(), b"old");
    assert_eq!(fs::read(chosen.join("a")).unwrap(), b"replacement");
    assert!(!chosen.join("b").exists());
}
#[test]
fn simultaneous_creates_publish_single_complete_winner() {
    let (d, ops) = setup();
    let barrier = Arc::new(Barrier::new(8));
    let jobs = (0..8)
        .map(|n| {
            let ops = ops.clone();
            let bar = barrier.clone();
            thread::spawn(move || {
                let text = format!("complete {n}").repeat(1000);
                bar.wait();
                (text.clone(), ops.create_file("only", &text))
            })
        })
        .collect::<Vec<_>>();
    let results = jobs
        .into_iter()
        .map(|t| t.join().unwrap())
        .collect::<Vec<_>>();
    let winners = results
        .iter()
        .filter(|(_, r)| r.is_ok())
        .collect::<Vec<_>>();
    assert_eq!(winners.len(), 1);
    assert_eq!(
        fs::read_to_string(d.path().join("only")).unwrap(),
        winners[0].0
    );
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
}
#[test]
fn simultaneous_moves_preserve_the_loser_and_never_replace_winner() {
    let (d, ops) = setup();
    put(d.path(), "a", b"A");
    put(d.path(), "b", b"B");
    let barrier = Arc::new(Barrier::new(2));
    let (r1, r2) = thread::scope(|scope| {
        let left = scope.spawn(|| {
            barrier.wait();
            ops.rename("a", "only")
        });
        let right = scope.spawn(|| {
            barrier.wait();
            ops.rename("b", "only")
        });
        (left.join().unwrap(), right.join().unwrap())
    });
    assert_ne!(r1.is_ok(), r2.is_ok());
    if r1.is_ok() {
        assert_eq!(fs::read(d.path().join("only")).unwrap(), b"A");
        assert_eq!(fs::read(d.path().join("b")).unwrap(), b"B");
        assert!(!d.path().join("a").exists());
    } else {
        assert_eq!(fs::read(d.path().join("only")).unwrap(), b"B");
        assert_eq!(fs::read(d.path().join("a")).unwrap(), b"A");
        assert!(!d.path().join("b").exists());
    }
}
#[test]
fn case_only_rename_preserves_content_and_exact_spelling() {
    let (d, ops) = setup();
    put(d.path(), "Upper", b"case");
    let insensitive = d.path().join("upper").exists();
    let result = ops.rename("Upper", "upper");
    if cfg!(target_os = "macos") || !insensitive {
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(fs::read(d.path().join("upper")).unwrap(), b"case");
        let names = fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(names, vec![std::ffi::OsString::from("upper")]);
    } else if result.is_err() {
        assert_eq!(fs::read(d.path().join("Upper")).unwrap(), b"case");
    }
}
#[test]
fn case_sensitive_sibling_and_same_inode_hardlink_never_overwritten() {
    let (d, ops) = setup();
    put(d.path(), "Upper", b"original");
    if d.path().join("upper").exists() {
        // APFS insensitive: a different actual filename still cannot be
        // replaced; case-only behavior covered independently above.
        put(d.path(), "different", b"preserve");
        assert!(ops.rename("Upper", "different").is_err());
        assert_eq!(fs::read(d.path().join("different")).unwrap(), b"preserve");
    } else {
        fs::hard_link(d.path().join("Upper"), d.path().join("upper")).unwrap();
        assert!(ops.rename("Upper", "upper").is_err());
        assert_eq!(fs::read(d.path().join("Upper")).unwrap(), b"original");
        assert_eq!(fs::read(d.path().join("upper")).unwrap(), b"original");
    }
}
#[test]
fn case_only_directory_rename_preserves_children() {
    let (d, ops) = setup();
    put(d.path(), "Folder/child", b"child");
    let insensitive = d.path().join("folder").exists();
    let r = ops.rename("Folder", "folder");
    if cfg!(target_os = "macos") || !insensitive {
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(fs::read(d.path().join("folder/child")).unwrap(), b"child");
        let names = fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(names, vec![std::ffi::OsString::from("folder")]);
    }
}
#[test]
fn bounded_text_and_no_binary_nul() {
    let (d, ops) = setup();
    assert!(ops
        .create_file("large", &"x".repeat(MAX_FILE_BYTES + 1))
        .is_err());
    assert!(ops.create_file("binary", "\0").is_err());
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
}

fn expected_setup() -> (
    tempfile::TempDir,
    PathBuf,
    fe_files::DirectoryIdentity,
    FileOps,
) {
    use std::os::unix::fs::MetadataExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let m = fs::metadata(&root).unwrap();
    let id = (m.dev(), m.ino());
    let ops = FileOps::open_expected(&root, id).unwrap();
    (temp, root, id, ops)
}

#[test]
fn expected_root_refuses_replacement_before_open_and_after_retained_capability() {
    let (t, root, id, ops) = expected_setup();
    put(&root, "source", b"original");
    let old = t.path().join("old");
    fs::rename(&root, &old).unwrap();
    fs::create_dir(&root).unwrap();
    put(&root, "source", b"replacement");
    assert!(FileOps::open_expected(&root, id).is_err());
    assert!(ops.create_file("new.txt", "data").is_err());
    assert!(ops.create_dir("new-dir").is_err());
    assert!(ops.rename("source", "renamed").is_err());
    assert_eq!(fs::read(old.join("source")).unwrap(), b"original");
    assert_eq!(fs::read(root.join("source")).unwrap(), b"replacement");
    for name in ["new.txt", "new-dir", "renamed"] {
        assert!(!old.join(name).exists());
        assert!(!root.join(name).exists());
    }
}

#[test]
fn expected_root_refuses_final_and_ancestor_symlink_even_if_identity_matches() {
    let (t, root, id, ops) = expected_setup();
    let direct = t.path().join("link");
    symlink(&root, &direct).unwrap();
    assert!(FileOps::open_expected(&direct, id).is_err());
    let parent = t.path().join("parent");
    symlink(t.path().canonicalize().unwrap(), &parent).unwrap();
    assert!(FileOps::open_expected(&parent.join("root"), id).is_err());
    let old = t.path().join("old");
    fs::rename(&root, &old).unwrap();
    symlink(&old, &root).unwrap();
    assert!(ops.create_file("ignored", "no").is_err());
    assert!(!old.join("ignored").exists());
}

#[test]
fn expected_create_rejects_parent_replacement_and_no_overwrite() {
    let (_t, root, _id, ops) = expected_setup();
    fs::create_dir(root.join("dir")).unwrap();
    let parent = ops.parent_identity("dir/new.txt").unwrap();
    fs::rename(root.join("dir"), root.join("old")).unwrap();
    fs::create_dir(root.join("dir")).unwrap();
    assert!(ops
        .create_file_expected("dir/new.txt", "data", parent)
        .is_err());
    assert!(ops.create_dir_expected("dir/folder", parent).is_err());
    assert!(!root.join("old/new.txt").exists());
    assert!(!root.join("dir/new.txt").exists());
    assert!(!root.join("dir/folder").exists());
    let current = ops.parent_identity("dir/new.txt").unwrap();
    ops.create_file_expected("dir/new.txt", "new", current)
        .unwrap();
    assert!(ops
        .create_file_expected("dir/new.txt", "overwrite", current)
        .is_err());
    assert_eq!(fs::read(root.join("dir/new.txt")).unwrap(), b"new");
}

#[test]
fn expected_rename_refuses_source_and_destination_parent_replacements() {
    use fe_files::RenameIdentity;
    let (_t, root, _id, ops) = expected_setup();
    put(&root, "old/source", b"before");
    fs::create_dir(root.join("new")).unwrap();
    let expected = RenameIdentity {
        source: ops.inspect_existing("old/source").unwrap(),
        from_parent: ops.parent_identity("old/source").unwrap(),
        to_parent: ops.parent_identity("new/renamed").unwrap(),
    };
    fs::rename(root.join("old/source"), root.join("former")).unwrap();
    put(&root, "old/source", b"replacement");
    assert!(ops
        .rename_expected("old/source", "new/renamed", expected)
        .is_err());
    assert_eq!(fs::read(root.join("old/source")).unwrap(), b"replacement");
    let expected = RenameIdentity {
        source: ops.inspect_existing("old/source").unwrap(),
        from_parent: ops.parent_identity("old/source").unwrap(),
        to_parent: ops.parent_identity("new/renamed").unwrap(),
    };
    fs::rename(root.join("new"), root.join("old-destination")).unwrap();
    fs::create_dir(root.join("new")).unwrap();
    assert!(ops
        .rename_expected("old/source", "new/renamed", expected)
        .is_err());
    assert!(!root.join("new/renamed").exists());
    assert!(!root.join("old-destination/renamed").exists());
    let latest = RenameIdentity {
        source: ops.inspect_existing("old/source").unwrap(),
        from_parent: ops.parent_identity("old/source").unwrap(),
        to_parent: ops.parent_identity("new/renamed").unwrap(),
    };
    ops.rename_expected("old/source", "new/renamed", latest)
        .unwrap();
    assert_eq!(fs::read(root.join("new/renamed")).unwrap(), b"replacement");
}

#[test]
fn expected_exact_names_decline_aliases_but_legal_case_only_rename_works() {
    use fe_files::RenameIdentity;
    let (_t, root, _id, ops) = expected_setup();
    put(&root, "Directory/Exact.txt", b"same");
    assert!(ops.create_file("directory/new", "no").is_err());
    assert!(ops.inspect_existing("Directory/exact.txt").is_err());
    let old = "Directory/Exact.txt";
    let new = "Directory/exact.txt";
    let parent = ops.parent_identity(old).unwrap();
    let expected = RenameIdentity {
        source: ops.inspect_existing(old).unwrap(),
        from_parent: parent,
        to_parent: parent,
    };
    let result = ops.rename_expected(old, new, expected).unwrap();
    assert_eq!(result.to, Path::new(new));
    assert_eq!(fs::read(root.join(new)).unwrap(), b"same");
    let names: Vec<_> = fs::read_dir(root.join("Directory"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("exact.txt")]);
}

#[test]
fn expected_source_hardlink_alias_is_refused() {
    let (_t, root, _id, ops) = expected_setup();
    put(&root, "source", b"same");
    fs::hard_link(root.join("source"), root.join("alias")).unwrap();
    assert!(ops.inspect_existing("source").is_err());
    assert!(ops.rename("source", "target").is_err());
    assert_eq!(fs::read(root.join("source")).unwrap(), b"same");
    assert_eq!(fs::read(root.join("alias")).unwrap(), b"same");
    assert!(!root.join("target").exists());
}

#[test]
fn metadata_directory_or_descendant_cannot_become_mutation_root() {
    use std::os::unix::fs::MetadataExt;
    for name in [".git", ".GIT", ".Hg", ".SVN", ".fe-files-create-fixture"] {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap().join(name);
        let child = base.join("nested");
        fs::create_dir_all(&child).unwrap();
        for root in [&base, &child] {
            let m = fs::metadata(root).unwrap();
            assert!(FileOps::open(root).is_err(), "{root:?}");
            assert!(
                FileOps::open_expected(root, (m.dev(), m.ino())).is_err(),
                "{root:?}"
            );
        }
        assert_eq!(fs::read_dir(&child).unwrap().count(), 0);
    }
}
