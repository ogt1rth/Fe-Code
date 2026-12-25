#![cfg(unix)]
use fe_workspace::Workspace;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use tempfile::{tempdir, TempDir};

fn setup() -> (TempDir, Workspace) {
    let t = tempdir().unwrap();
    let w = Workspace::open(t.path()).unwrap();
    (t, w)
}
fn put(dir: &Path, path: &str, text: &[u8]) {
    let p = dir.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
#[test]
fn listing_lazy_sorted_and_skips_metadata_and_symlinks() {
    let (d, w) = setup();
    for f in [
        "src/z",
        "a",
        "node_modules/skipped",
        "target/skipped",
        ".git/config",
        "B/y",
    ] {
        put(d.path(), f, b"ok");
    }
    symlink(d.path().join("a"), d.path().join("link")).unwrap();
    let paths = w
        .list_dir("")
        .unwrap()
        .into_iter()
        .map(|e| (e.path, e.is_dir))
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        vec![
            ("B".into(), true),
            ("src".into(), true),
            ("a".into(), false)
        ]
    );
    assert_eq!(w.list_dir("src").unwrap()[0].path, PathBuf::from("src/z"));
}
#[test]
fn bounded_unicode_literal_search_and_gitignore() {
    let (d, w) = setup();
    put(d.path(), "src/世界.rs", "hello\r\n🦀针o针\r\n".as_bytes());
    put(d.path(), "top.skip", b"needle");
    put(d.path(), "sub/want.skip", "针".as_bytes());
    put(d.path(), ".gitignore", b"*.skip\n");
    put(d.path(), "sub/.gitignore", b"!want.skip\n");
    put(d.path(), "sub/bad.bin", b"\0needle");
    let c = AtomicBool::new(false);
    let r = w.search_text("针", 10, &c).unwrap();
    assert!(!r.truncated);
    assert_eq!(
        r.items
            .iter()
            .map(|m| (m.line, m.column, m.path.as_path()))
            .collect::<Vec<_>>(),
        vec![
            (2, 2, Path::new("src/世界.rs")),
            (2, 4, Path::new("src/世界.rs")),
            (1, 1, Path::new("sub/want.skip")),
        ]
    );
    let f = w.find_files("世界", 1, &c).unwrap();
    assert_eq!(f.items, vec![PathBuf::from("src/世界.rs")]);
    assert!(f.truncated);
    assert!(w.find_files("top.skip", 10, &c).unwrap().items.is_empty());
    assert_eq!(w.search_text("needle", 10, &c).unwrap().items.len(), 0);
}
#[test]
fn cancelled_and_zero_limit_have_no_effect() {
    let (_d, w) = setup();
    let c = AtomicBool::new(true);
    let r = w.find_files("", 10, &c).unwrap();
    assert!(r.cancelled && r.items.is_empty());
    assert!(w.search_text("", 10, &c).is_err());
    let r = w.find_files("", 0, &AtomicBool::new(false)).unwrap();
    assert!(r.truncated && r.items.is_empty());
}
#[test]
fn binary_and_oversize_reads_rejected() {
    let (d, w) = setup();
    put(d.path(), "binary", b"a\0b");
    put(d.path(), "invalid", &[0xff]);
    assert!(w.read_text("invalid").is_err());
    assert!(w.read_text("binary").is_err());
    fs::File::create(d.path().join("large"))
        .unwrap()
        .set_len(fe_workspace::MAX_EDIT_BYTES as u64 + 1)
        .unwrap();
    assert!(w.read_text("large").is_err());
}
#[test]
fn save_preserves_newlines_permissions_and_notice_of_external_changes() {
    let (d, w) = setup();
    let p = d.path().join("text");
    put(d.path(), "text", b"old\r\n");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o750)).unwrap();
    let old = w.read_text("text").unwrap();
    w.save_text("text", &old, "新\r\n").unwrap();
    assert_eq!(fs::read(&p).unwrap(), "新\r\n".as_bytes());
    assert_eq!(
        fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o750
    );
    fs::write(&p, b"external").unwrap();
    assert!(w.save_text("text", "新\r\n", "wrong").is_err());
    assert_eq!(fs::read(&p).unwrap(), b"external");
    assert!(w.save_text("missing", "", "new").is_err());
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
}
#[test]
fn forbid_parent_absolute_linked_parent_or_leaf_and_hardlink_save() {
    let (d, w) = setup();
    let other = tempdir().unwrap();
    put(other.path(), "stay", b"original");
    symlink(other.path(), d.path().join("alias")).unwrap();
    symlink(other.path().join("stay"), d.path().join("leaf")).unwrap();
    for path in [
        Path::new("../no"),
        other.path().join("stay").as_path(),
        Path::new("alias/stay"),
        Path::new("leaf"),
    ] {
        assert!(w.read_text(path).is_err());
        assert!(w.save_text(path, "original", "wrong").is_err());
    }
    put(d.path(), "a", b"content");
    fs::hard_link(d.path().join("a"), d.path().join("b")).unwrap();
    assert!(w.save_text("a", "content", "new").is_err());
    assert_eq!(fs::read(other.path().join("stay")).unwrap(), b"original");
    assert_eq!(w.read_text("b").unwrap(), "content");
}
#[test]
fn renamed_root_handle_does_not_follow_replacement() {
    let parent = tempdir().unwrap();
    let path = parent.path().join("chosen");
    put(&path, "a", b"first");
    let w = Workspace::open(&path).unwrap();
    fs::rename(&path, parent.path().join("moved")).unwrap();
    put(&path, "a", b"other");
    assert_eq!(w.read_text("a").unwrap(), "first");
}
#[test]
fn bounded_results_on_tree_and_read_only_scan() {
    let (d, w) = setup();
    for i in 0..500 {
        put(d.path(), &format!("d{}/f{i}.rs", i % 10), b"foo");
    }
    let c = AtomicBool::new(false);
    let r = w.search_text("foo", 7, &c).unwrap();
    assert_eq!(r.items.len(), 7);
    assert!(r.truncated);
    assert_eq!(w.list_dir("").unwrap().len(), 10);
}
#[test]
fn deeply_nested_ignore_rules_and_parent_relative_name() {
    let (d, w) = setup();
    put(d.path(), ".gitignore", b"/only-root.rs\nsub/skip/\n");
    for f in ["only-root.rs", "sub/only-root.rs", "sub/stay", "sub/skip/a"] {
        put(d.path(), f, b"content");
    }
    let r = w
        .search_text("content", 10, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(
        r.items.iter().map(|m| m.path.clone()).collect::<Vec<_>>(),
        vec![PathBuf::from("sub/only-root.rs"), PathBuf::from("sub/stay")]
    );
}
#[test]
fn create_text_never_replaces_existing_file_or_leaf_link() {
    let (d, w) = setup();
    let other = tempdir().unwrap();
    put(other.path(), "existing", b"untouched");
    w.create_text("new", "abc\n").unwrap();
    assert_eq!(w.read_text("new").unwrap(), "abc\n");
    assert!(w.create_text("new", "overwrite").is_err());
    symlink(other.path().join("existing"), d.path().join("link")).unwrap();
    assert!(w.create_text("link", "overwrite").is_err());
    assert_eq!(
        fs::read(other.path().join("existing")).unwrap(),
        b"untouched"
    );
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
}
#[cfg(target_vendor = "apple")]
#[test]
fn mac_extension_attribute_survives_atomic_save() {
    use rustix::fs::{fgetxattr, fsetxattr, XattrFlags};
    let (d, w) = setup();
    put(d.path(), "meta", b"old");
    let p = d.path().join("meta");
    {
        let target = fs::File::open(&p).unwrap();
        fsetxattr(
            &target,
            "com.fecode.test.metadata",
            b"marker",
            XattrFlags::empty(),
        )
        .unwrap();
    }
    w.save_text("meta", "old", "new").unwrap();
    let mut buf = [0u8; 64];
    let n = fgetxattr(
        fs::File::open(p).unwrap(),
        "com.fecode.test.metadata",
        &mut buf[..],
    )
    .unwrap();
    assert_eq!(&buf[..n], b"marker");
}

#[test]
fn external_checks_distinguish_change_delete_metadata_and_replacement() {
    use fe_workspace::ExternalChange;
    let (d, w) = setup();
    let f = d.path().join("doc");
    put(d.path(), "doc", b"first");
    let original = w.read_document("doc").unwrap();
    assert_eq!(
        w.check_external("doc", &original.stamp, &original.text)
            .unwrap(),
        ExternalChange::Unchanged(original.stamp)
    );
    fs::set_permissions(&f, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(matches!(
        w.check_external("doc", &original.stamp, &original.text)
            .unwrap(),
        ExternalChange::Unchanged(_)
    ));
    put(d.path(), "new", b"other");
    fs::rename(d.path().join("new"), &f).unwrap();
    assert!(matches!(
        w.check_external("doc", &original.stamp, &original.text)
            .unwrap(),
        ExternalChange::Changed(_)
    ));
    assert!(w.save_text("doc", &original.text, "dirty").is_err());
    fs::remove_file(&f).unwrap();
    assert_eq!(
        w.check_external("doc", &original.stamp, &original.text)
            .unwrap(),
        ExternalChange::Removed
    );
    symlink(d.path().join("outside"), &f).unwrap();
    assert!(w
        .check_external("doc", &original.stamp, &original.text)
        .is_err());
}
#[test]
fn async_search_delivers_only_latest_and_is_reusable_after_cancel() {
    use fe_workspace::{SearchKind, SearchOutput, SearchReply, WorkspaceSearch};
    use std::{
        thread,
        time::{Duration, Instant},
    };
    fn wait(s: &WorkspaceSearch) -> SearchReply {
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(r) = s.take_result() {
                return r;
            }
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(3));
        }
    }
    let (d, w) = setup();
    for i in 0..48 {
        put(d.path(), &format!("src/f{i}"), b"needle");
    }
    put(d.path(), "only", "skip\r\r\n🦀uniqueuniqueunique\nunique".as_bytes());
    let s = WorkspaceSearch::new(w).unwrap();
    for _ in 0..128 {
        s.submit(SearchKind::Files, String::new(), 1000);
    }
    let id = s.submit(SearchKind::Text, "unique".into(), 2);
    let r = wait(&s);
    assert_eq!(r.id, id);
    match r.result.unwrap() {
        SearchOutput::Text(found) => {
            assert!(found.truncated);
            let locations: Vec<_> = found.items.iter().map(|m| (m.line, m.column)).collect();
            assert_eq!(locations, [(3, 2), (3, 8)]);
            assert_eq!(found.items[0].path, Path::new("only"));
        }
        _ => panic!("wrong query"),
    }
    s.submit(SearchKind::Files, "".into(), 500);
    s.cancel();
    thread::sleep(Duration::from_millis(20));
    assert!(s.take_result().is_none());
    let final_id = s.submit(SearchKind::Files, "only".into(), 10);
    assert_eq!(wait(&s).id, final_id);
}

#[test]
fn bounded_anchored_reads_and_metadata_never_follow_foreign_roots() {
    use std::os::unix::fs::MetadataExt;
    let parent = tempdir().unwrap();
    let chosen = parent.path().join("chosen");
    let foreign = parent.path().join("foreign");
    put(&chosen, ".vscode/settings.json", b"original");
    put(&foreign, "secret", b"foreign");
    let workspace = Workspace::open(&chosen).unwrap();
    let md = fs::metadata(&chosen).unwrap();
    let identity = workspace.root_identity().unwrap();
    assert_eq!(identity, (md.dev(), md.ino()));
    assert_eq!(
        workspace
            .read_text_bounded(".vscode/settings.json", 8)
            .unwrap(),
        "original"
    );
    assert!(workspace
        .read_text_bounded(".vscode/settings.json", 7)
        .is_err());

    symlink(&foreign, chosen.join("link")).unwrap();
    symlink(foreign.join("secret"), chosen.join("leaf")).unwrap();
    for invalid in [
        Path::new("link/secret"),
        Path::new("leaf"),
        Path::new("../foreign/secret"),
        &foreign.join("secret"),
    ] {
        assert!(workspace.file_stamp(invalid).is_err());
        assert!(workspace.read_text_bounded(invalid, 1024).is_err());
    }
    fs::rename(&chosen, parent.path().join("held")).unwrap();
    put(&chosen, ".vscode/settings.json", b"substitute");
    let replacement = Workspace::open(&chosen).unwrap();
    assert_eq!(workspace.root_identity().unwrap(), identity);
    assert_ne!(replacement.root_identity().unwrap(), identity);
    assert_eq!(
        workspace
            .read_text_bounded(".vscode/settings.json", 1024)
            .unwrap(),
        "original"
    );
    assert_eq!(
        replacement
            .read_text_bounded(".vscode/settings.json", 1024)
            .unwrap(),
        "substitute"
    );
}

#[test]
fn exact_stamp_before_content_read_rejects_replacement_and_reports_metadata_only() {
    let (d, workspace) = setup();
    put(d.path(), "file.txt", b"same");
    let stamp = workspace.file_stamp("file.txt").unwrap();
    assert_eq!(stamp.len_bytes(), 4);
    assert_eq!(
        workspace
            .read_document_matching("file.txt", &stamp)
            .unwrap()
            .text,
        "same"
    );
    fs::hard_link(d.path().join("file.txt"), d.path().join("alias.txt")).unwrap();
    assert_eq!(
        workspace.file_stamp("alias.txt").unwrap().file_identity(),
        stamp.file_identity()
    );
    put(d.path(), "binary", b"a\0b");
    let binary_stamp = workspace.file_stamp("binary").unwrap();
    assert_eq!(binary_stamp.len_bytes(), 3);
    assert!(workspace
        .read_document_matching("binary", &binary_stamp)
        .is_err());

    // Replacement with identical bytes is still not the probed version.
    put(d.path(), "new.txt", b"same");
    fs::rename(d.path().join("new.txt"), d.path().join("file.txt")).unwrap();
    let replacement = workspace.file_stamp("file.txt").unwrap();
    assert_ne!(replacement.file_identity(), stamp.file_identity());
    assert!(workspace
        .read_document_matching("file.txt", &stamp)
        .is_err());
    assert_eq!(
        workspace
            .read_document_matching("file.txt", &replacement)
            .unwrap()
            .text,
        "same"
    );
    fs::write(d.path().join("file.txt"), b"changed").unwrap();
    assert!(workspace
        .read_document_matching("file.txt", &replacement)
        .is_err());
    // A mismatched handle is rejected before read/UTF-8 validation, even
    // where reading the substituted file would instead report binary data.
    let previously_probed = workspace.file_stamp("file.txt").unwrap();
    put(d.path(), "binary_replacement", b"a\0b");
    fs::rename(
        d.path().join("binary_replacement"),
        d.path().join("file.txt"),
    )
    .unwrap();
    let error = workspace
        .read_document_matching("file.txt", &previously_probed)
        .unwrap_err();
    assert!(error.to_string().contains("before reading"));
}

#[test]
fn save_identity_refuses_identical_byte_replacement_before_publication() {
    let (d, workspace) = setup();
    put(d.path(), "doc", b"same");
    let opened = workspace.read_document("doc").unwrap();
    let original_id = opened.stamp.file_identity();
    fs::rename(d.path().join("doc"), d.path().join("held")).unwrap();
    put(d.path(), "doc", b"same");
    let replacement = workspace.file_stamp("doc").unwrap();
    assert_ne!(replacement.file_identity(), original_id);
    assert!(workspace
        .save_text_matching_identity_from_chunks("doc", original_id, ["sa", "me"], "dirty")
        .is_err());
    assert_eq!(fs::read(d.path().join("doc")).unwrap(), b"same");
    assert_eq!(fs::read(d.path().join("held")).unwrap(), b"same");
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
    // Explicitly opening the replacement yields a new identity; ordinary
    // segmented baseline and atomic save still work, then caller refreshes.
    workspace
        .save_text_matching_identity_from_chunks(
            "doc",
            replacement.file_identity(),
            ["sa", "me"],
            "dirty",
        )
        .unwrap();
    let refreshed = workspace.file_stamp("doc").unwrap();
    assert_ne!(refreshed.file_identity(), replacement.file_identity());
    assert_eq!(workspace.read_text("doc").unwrap(), "dirty");
}
#[test]
fn save_identity_and_saved_baseline_are_both_required() {
    let (d, workspace) = setup();
    put(d.path(), "one", b"same");
    put(d.path(), "two", b"same");
    let id = workspace.file_stamp("one").unwrap().file_identity();
    let unrelated = workspace.file_stamp("two").unwrap().file_identity();
    assert_ne!(id, unrelated);
    assert!(workspace
        .save_text_matching_identity_from_chunks("one", unrelated, ["same"], "bad")
        .is_err());
    fs::write(d.path().join("one"), b"changed").unwrap();
    assert_eq!(workspace.file_stamp("one").unwrap().file_identity(), id);
    assert!(workspace
        .save_text_matching_identity_from_chunks("one", id, ["same"], "bad")
        .is_err());
    assert_eq!(workspace.read_text("one").unwrap(), "changed");
    assert_eq!(workspace.read_text("two").unwrap(), "same");
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
}

#[test]
fn search_options_respect_unicode_word_edges_case_and_punctuation() {
    use fe_workspace::TextSearchOptions;
    let (dir, ws) = setup();
    put(dir.path(), "text", "🦀 WORD word words _word word_ eword foo C++ / C++tools\r\nÉé éÉ\r末".as_bytes());
    let stop = AtomicBool::new(false);
    let options = TextSearchOptions { whole_word: true, ..Default::default() };
    let matches = |q: &str, opts| ws.search_text_with(q, opts, 100, &stop).unwrap()
        .items.into_iter().map(|m| (m.line, m.column, m.width)).collect::<Vec<_>>();
    assert_eq!(matches("word", options), [(1, 3, 4), (1, 8, 4)]);
    assert_eq!(matches("word", TextSearchOptions { match_case: true, ..options }), [(1, 8, 4)]);
    assert_eq!(matches("éé", options), [(2, 1, 2), (2, 4, 2)]);
    assert_eq!(matches("末", options), [(3, 1, 1)]);
    assert_eq!(matches("C++", options).len(), 2);
}

#[test]
fn line_regex_uses_actual_match_size_supports_empty_hits_and_stays_bounded() {
    use fe_workspace::TextSearchOptions;
    let (dir, ws) = setup();
    put(dir.path(), "text", "🦀 ẞ aaaa\r\nxx\r\rxxx\r".as_bytes());
    let opts = TextSearchOptions { regex: true, ..Default::default() };
    let stop = AtomicBool::new(false);
    let search = |pattern: &str, limit| ws.search_text_with(pattern, opts, limit, &stop);
    let hits = search(r"ß|a+|x{2,3}", 100).unwrap();
    let ranges = hits.items.iter().map(|m| (m.line, m.column, m.width)).collect::<Vec<_>>();
    assert_eq!(ranges, [(1, 3, 1), (1, 5, 4), (2, 1, 2), (4, 1, 3)]);
    let blank = search("^$", 10).unwrap();
    assert_eq!(blank.items.len(), 1);
    assert_eq!((blank.items[0].line, blank.items[0].width), (3, 0));
    let limited = search(r"^|$", 2).unwrap();
    assert_eq!(limited.items.len(), 2);
    assert!(limited.truncated);
    for invalid in ["[", "(?<=x)x", "x\ny"] {
        assert_eq!(search(invalid, 100).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    }
    let cancelled = ws.search_text_with("x", opts, 100, &AtomicBool::new(true)).unwrap();
    assert!(cancelled.cancelled && cancelled.items.is_empty());
}

#[test]
fn relative_globs_filter_files_before_io_and_prune_excluded_trees() {
    use fe_workspace::{SearchPathFilters, TextSearchOptions};
    let (dir, ws) = setup();
    for f in [
        "src/a.rs", "src/b.ts", "src/ignore.ts", "src/a.txt",
        "src/sub/c.ts", "src/sub/omit.test.ts", "lib/src/a.rs",
        "lib/src/l.ts", "test/q.js", "test/other.rs", "other.ts",
        "x,name", "generated/deep/hidden.rs",
    ] {
        put(dir.path(), f, b"needle");
    }
    put(dir.path(), ".gitignore", b"src/ignore.ts\n");
    // The excluded subtree would otherwise increment skipped.
    put(dir.path(), "generated/.gitignore", &vec![b'x'; 65537]);
    put(dir.path(), "binary.bin", b"\0should never be read");
    let search = |include: &str, exclude: &str| {
        let filters = SearchPathFilters { include: include.into(), exclude: exclude.into() };
        let hits = ws.search_text_filtered("needle", TextSearchOptions::default(), &filters, 100,
            &AtomicBool::new(false)).unwrap();
        assert!(!hits.truncated && !hits.cancelled);
        assert_eq!(hits.skipped, 0);
        let mut paths: Vec<_> = hits.items.into_iter().map(|m| m.path).collect();
        paths.sort();
        paths
    };
    let matchset = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
    // Name-only globs recurse, braces keep their comma, excludes win.
    assert_eq!(search("*.{rs,ts}, test/*.js", "generated/**, *.test.ts"), matchset(&[
        "lib/src/a.rs", "lib/src/l.ts", "other.ts", "src/a.rs", "src/b.ts", "src/sub/c.ts", "test/other.rs", "test/q.js",
    ]));
    // Anchored include doesn't admit a second nested 'src' folder.
    assert_eq!(search("./src", "generated, sub"), matchset(&["src/a.rs", "src/a.txt", "src/b.ts"]));
    assert_eq!(search(".rs, x[,]name", "generated"), matchset(&["lib/src/a.rs", "src/a.rs", "test/other.rs", "x,name"]));
}

#[test]
fn invalid_or_oversized_search_filters_never_silently_expand_scope() {
    use fe_workspace::{SearchPathFilters, TextSearchOptions};
    let (dir, ws) = setup();
    put(dir.path(), "keep", b"needle");
    for include in ["[", "{a,b", "/foreign", "../outside", "C:/outside", "!inverted",
        &"x".repeat(fe_workspace::MAX_FILTER_BYTES + 1), &["x"; 33].join(",")] {
        let filters = SearchPathFilters { include: include.into(), ..Default::default() };
        let err = ws.search_text_filtered("needle", TextSearchOptions::default(), &filters,
            100, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{include}");
    }
}

#[test]
fn scoped_search_keeps_identical_names_distinct_and_nested_hits_single_owned() {
    use fe_workspace::SearchRoots;
    use std::sync::Arc;
    let d = tempdir().unwrap();
    for p in ["a/x.rs", "a/sub/x.rs", "b/x.rs", "not-approved/x.rs"] {
        put(d.path(), p, b"shared-token");
    }
    let roots = ["a", "a/sub", "b"].iter().map(|p| Arc::new(Workspace::open(d.path().join(p)).unwrap())).collect();
    let set = SearchRoots::new(roots).unwrap();
    let query = |limit, cancelled| set.search("shared-token", Default::default(),
        &Default::default(), limit, &AtomicBool::new(cancelled)).unwrap();
    let full = query(100, false);
    let rows: Vec<_> = full.hits.items.iter().map(|h| (h.root, h.hit.path.as_path())).collect();
    assert_eq!(rows, [(0, Path::new("x.rs")), (1, Path::new("x.rs")), (2, Path::new("x.rs"))]);
    assert!(full.unavailable_roots.is_empty() && !full.hits.truncated);
    assert_eq!(query(1, false).hits.items.len(), 1);
    assert!(query(1, false).hits.truncated);
    assert!(query(100, true).hits.cancelled);
    assert!(query(100, true).hits.items.is_empty());

    // A replacement inside an approved parent is NOT searched as a fallback;
    // the child was pruned in the parent and must itself still be approved.
    fs::rename(d.path().join("a/sub"), d.path().join("moved")).unwrap();
    put(d.path(), "a/sub/replacement", b"shared-token");
    let changed = query(100, false);
    assert_eq!(changed.unavailable_roots, [1]);
    assert_eq!(changed.hits.items.iter().map(|h| h.root).collect::<Vec<_>>(), [0, 2]);
    // Even a link pointing back to the same physical directory is not silently followed.
    fs::rename(d.path().join("a/sub"), d.path().join("discarded")).unwrap();
    symlink(d.path().join("moved"), d.path().join("a/sub")).unwrap();
    assert_eq!(query(100, false).unavailable_roots, [1]);
}

#[test]
fn scoped_search_rejects_duplicate_held_roots_and_keeps_per_root_ignores() {
    use fe_workspace::SearchRoots;
    use std::sync::Arc;
    let t = tempdir().unwrap();
    for p in ["a/f.txt", "b/f.txt"] { put(t.path(), p, b"needle"); }
    put(t.path(), "b/.gitignore", b"f.txt");
    let a = Arc::new(Workspace::open(t.path().join("a")).unwrap());
    let b = Arc::new(Workspace::open(t.path().join("b")).unwrap());
    assert!(SearchRoots::new(vec![]).is_err());
    assert!(SearchRoots::new(vec![a.clone(), a.clone()]).is_err());
    let set = SearchRoots::new(vec![a, b]).unwrap();
    assert_eq!(set.search("needle", Default::default(), &Default::default(), 10, &AtomicBool::new(false))
        .unwrap().hits.items.into_iter().map(|h| (h.root, h.hit.path)).collect::<Vec<_>>(),
        [(0, PathBuf::from("f.txt"))]);
}

#[test]
fn latest_worker_request_supersedes_local_and_scoped_text_without_cross_delivery() {
    use fe_workspace::{SearchCompletion, SearchKind, SearchRoots, WorkspaceSearch};
    use std::{sync::Arc, time::{Duration, Instant}};
    let d = tempdir().unwrap();
    put(d.path(), "a/x", b"hit");
    put(d.path(), "b/x", b"hit");
    let a = Arc::new(Workspace::open(d.path().join("a")).unwrap());
    let b = Arc::new(Workspace::open(d.path().join("b")).unwrap());
    let roots = Arc::new(SearchRoots::new(vec![a.clone(), b]).unwrap());
    let worker = WorkspaceSearch::new((*a).clone()).unwrap();
    let submit = |query: &str| worker.submit_scoped_text(roots.clone(), query.into(), Default::default(), Default::default(), 20);
    worker.submit(SearchKind::Files, "x".into(), 10);
    submit("obsolete");
    let last = submit("hit");
    let until = Instant::now() + Duration::from_secs(6);
    loop {
        // A legacy consumer must not remove a new-style scoped reply.
        assert!(worker.take_result().is_none());
        if let Some(reply) = worker.take_completion() {
            assert_eq!(reply.id(), last);
            match reply {
                SearchCompletion::Scoped { roots: source, result, .. } => {
                    assert!(Arc::ptr_eq(&roots, &source));
                    assert_eq!(result.unwrap().hits.items.len(), 2);
                }
                _ => panic!("wrong search type delivered"),
            }
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    submit("hit");
    let quick = worker.submit(SearchKind::Files, "x".into(), 10);
    let until = Instant::now() + Duration::from_secs(6);
    loop {
        if let Some(reply) = worker.take_completion() {
            assert_eq!(reply.id(), quick);
            assert!(matches!(reply, SearchCompletion::Local(_)));
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    let oversized = submit(&"x".repeat(4097));
    let err = worker.take_completion().unwrap();
    assert_eq!(err.id(), oversized);
    assert!(matches!(err, SearchCompletion::Scoped { result: Err(_), .. }));
    submit("hit");
    worker.cancel();
    assert!(worker.take_completion().is_none());
}
