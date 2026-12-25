#![cfg(unix)]
use fe_multiroot::*;
use serde_json::json;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        Self { _tmp: tmp, root }
    }
    fn path(&self, s: &str) -> PathBuf {
        self.root.join(s)
    }
    fn dir(&self, s: &str) -> PathBuf {
        let p = self.path(s);
        fs::create_dir_all(&p).unwrap();
        p
    }
    fn file(&self, s: &str, bytes: &[u8]) -> PathBuf {
        let p = self.path(s);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        p
    }
    fn manifest(&self, text: &str) -> PathBuf {
        self.file("config/proj.code-workspace", text.as_bytes())
    }
    fn load(&self, folders: serde_json::Value) -> WorkspaceDraft {
        WorkspaceDraft::load(&self.manifest(&json!({"folders":folders}).to_string())).unwrap()
    }
}
fn approve_all_for_test(draft: &WorkspaceDraft) -> Workspace {
    // Synthetic fixture only: do not use this helper for actual UI approvals.
    draft
        .activate(
            &draft
                .candidates()
                .iter()
                .map(FolderCandidate::id)
                .collect::<Vec<_>>(),
        )
        .unwrap()
}

#[test]
fn source_relative_absolute_alias_and_duplicates_in_manifest_order() {
    let f = Fixture::new();
    let one = f.dir("config/test2");
    let two = f.dir("test3");
    let three = f.dir("config/test1");
    let draft = f.load(json!([
        {"path":"./test2"},
        {"path":two,"name":"noName"},
        {"path":"./test1"},
        {"path":one,"name":"ignored duplicate"},
        {"path":"../test3"}
    ]));
    let candidates = draft.candidates();
    assert_eq!(candidates.len(), 3);
    assert_eq!(
        candidates
            .iter()
            .map(|c| c.proposed_path())
            .collect::<Vec<_>>(),
        vec![one.as_path(), two.as_path(), three.as_path()]
    );
    assert_eq!(
        candidates
            .iter()
            .map(FolderCandidate::name)
            .collect::<Vec<_>>(),
        vec!["test2", "noName", "test1"]
    );
    assert_eq!(candidates[1].alias(), Some("noName"));
    assert_eq!(
        candidates[0].declared_location(),
        &DeclaredLocation::Path("./test2".into())
    );
    assert_eq!(
        draft
            .diagnostics()
            .iter()
            .map(|d| d.kind)
            .collect::<Vec<_>>(),
        vec![DiagnosticKind::DuplicatePath, DiagnosticKind::DuplicatePath]
    );
    // Caller can click in any order; root order remains manifest order.
    let active = draft
        .activate(&[candidates[2].id(), candidates[0].id(), candidates[1].id()])
        .unwrap();
    assert_eq!(
        active
            .roots()
            .iter()
            .map(WorkspaceRoot::name)
            .collect::<Vec<_>>(),
        vec!["test2", "noName", "test1"]
    );
    assert_eq!(
        active
            .roots()
            .iter()
            .map(WorkspaceRoot::index)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn invalid_entries_are_diagnosed_and_valid_entries_kept() {
    let f = Fixture::new();
    f.dir("config/good");
    let draft = f.load(json!([
        {"path":"good","name":""},
        {"path":""},
        {"path":"other","name":false},
        {"path":"other","name":0},
        {"path":"other","name":null},
        {"path":"other","uri":"file:///tmp"},
        {"uri":"vscode-remote://host/project"},
        {"uri":"file://server/project"},
        {"uri":"file:///tmp?query"},
        {"path":"C:\\Users\\example"},
        {"path":"/"},
        {"path":"other","name":"unsafe\u{202e}alias"},
        null
    ]));
    assert_eq!(draft.candidates().len(), 1);
    assert_eq!(draft.candidates()[0].name(), "good");
    assert_eq!(draft.diagnostics().len(), 12);
    assert!(draft
        .diagnostics()
        .iter()
        .any(|d| d.kind == DiagnosticKind::UnsupportedUri));
    assert_eq!(approve_all_for_test(&draft).roots().len(), 1);
}

#[test]
fn parse_and_empty_activation_never_probe_declared_roots() {
    let f = Fixture::new();
    let allowed = f.dir("config/allowed");
    let missing = f.path("missing");
    let outside = f.dir("outside");
    symlink(&outside, f.path("config/linked")).unwrap();
    let draft = f.load(json!([{"path":"allowed"},{"path":missing},{"path":"linked"}]));
    assert_eq!(draft.candidates().len(), 3);
    assert!(draft.activate(&[]).unwrap().roots().is_empty());
    let workspace = draft.activate(&[draft.candidates()[0].id()]).unwrap();
    assert_eq!(workspace.roots().len(), 1);
    assert_eq!(workspace.roots()[0].canonical_path(), allowed);
    assert!(workspace.locate_absolute(&missing).unwrap().is_none());
    assert!(workspace.locate_absolute(&outside).unwrap().is_none());
    assert!(matches!(
        draft.activate(&[draft.candidates()[1].id()]),
        Err(Error::RootUnavailable { .. })
    ));
    assert!(matches!(
        draft.activate(&[draft.candidates()[2].id()]),
        Err(Error::RootUnavailable { .. })
    ));
}

#[test]
fn approvals_are_bound_to_the_exact_preview_snapshot() {
    let f = Fixture::new();
    f.dir("config/one");
    f.dir("config/two");
    let original = f.load(json!([{"path":"one"}]));
    let id = original.candidates()[0].id();
    let next = f.load(json!([{"path":"two"}]));
    assert!(matches!(next.activate(&[id]), Err(Error::InvalidApproval)));
    let workspace = original.activate(&[id, id]).unwrap();
    assert_eq!(workspace.roots().len(), 1);
    assert_eq!(workspace.roots()[0].canonical_path(), f.path("config/one"));
}

#[test]
fn source_closest_root_and_component_boundary_membership() {
    let f = Fixture::new();
    let outer = f.dir("config/parent");
    let nested = f.dir("config/parent/nested");
    let outside = f.dir("config/parent-other");
    let file = f.file("config/parent/nested/a.txt", b"data");
    let draft = f.load(json!([{"path":outer,"name":"same"},{"path":nested,"name":"same"}]));
    let workspace = approve_all_for_test(&draft);
    let roots = workspace.roots();
    let deepest = workspace.locate_absolute(&file).unwrap().unwrap();
    assert_eq!(deepest.root_id(), roots[1].id());
    assert_eq!(deepest.relative(), Path::new("a.txt"));
    assert_eq!(
        workspace.check_existing(&deepest).unwrap(),
        ResourceKind::File
    );
    let exact = workspace.locate_absolute(&nested).unwrap().unwrap();
    assert_eq!(exact.root_id(), roots[1].id());
    assert!(exact.relative().as_os_str().is_empty());
    assert_eq!(
        workspace.check_existing(&exact).unwrap(),
        ResourceKind::Directory
    );
    assert!(workspace.locate_absolute(&outside).unwrap().is_none());
    // Explicit outer-root resource and URI membership are different concepts.
    let explicit = workspace
        .resource(roots[0].id(), Path::new("nested/a.txt"))
        .unwrap();
    assert_eq!(explicit.root_id(), roots[0].id());
    assert_eq!(
        workspace.check_existing(&explicit).unwrap(),
        ResourceKind::File
    );
    assert_eq!(
        workspace
            .locate_uri(&workspace.resource_uri(&explicit).unwrap())
            .unwrap(),
        Some(deepest)
    );
}

#[test]
fn local_uri_and_percent_encoding_roundtrip_queries_do_not_change_membership() {
    let f = Fixture::new();
    let root = f.dir("config/space folder");
    let root_uri = format!("file://{}", root.to_str().unwrap().replace(' ', "%20"));
    let draft=f.load(json!([{"uri":root_uri,"name":"📁"}, {"uri":format!("file://localhost{}",root.to_str().unwrap().replace(' ',"%20"))}]));
    assert_eq!(draft.candidates().len(), 1);
    assert_eq!(draft.candidates()[0].proposed_path(), root);
    assert_eq!(draft.candidates()[0].name(), "📁");
    let workspace = approve_all_for_test(&draft);
    let path = Path::new("新 #?% file.txt");
    f.file("config/space folder/新 #?% file.txt", b"content");
    let source = workspace.resource(workspace.roots()[0].id(), path).unwrap();
    let uri = workspace.resource_uri(&source).unwrap();
    assert!(uri.contains("space%20folder"));
    assert!(uri.ends_with("%E6%96%B0%20%23%3F%25%20file.txt"), "{uri}");
    assert_eq!(workspace.locate_uri(&uri).unwrap(), Some(source.clone()));
    assert_eq!(
        workspace
            .locate_uri(&format!("{uri}?synthetic#fragment"))
            .unwrap(),
        Some(source)
    );
}

#[test]
fn relative_traversal_and_ambiguous_or_remote_uris_refused() {
    let f = Fixture::new();
    f.dir("config/approved");
    let draft = f.load(json!([{"path":"approved"}]));
    let workspace = approve_all_for_test(&draft);
    let id = workspace.roots()[0].id();
    for path in [
        "../x",
        "a/../x",
        "a/./x",
        "a//x",
        "a/",
        "/etc",
        "x\\y",
        "name\nfoo",
    ] {
        assert!(workspace.resource(id, Path::new(path)).is_err(), "{path}");
    }
    assert!(workspace.resource(id, Path::new("")).is_ok());
    let root = workspace.roots()[0].canonical_path().display();
    for uri in [
        "vscode-remote://host/a".to_owned(),
        "https://host/a".to_owned(),
        "file://server/etc".to_owned(),
        "file:/etc".to_owned(),
        format!("file://{root}/%2fetc"),
        format!("file://{root}/%5cfoo"),
        format!("file://{root}/%00"),
        format!("file://{root}/%XY"),
        format!("file://{root}/%2e%2e/out"),
    ] {
        assert!(workspace.locate_uri(&uri).is_err(), "{uri}");
    }
    assert!(workspace
        .locate_absolute(Path::new("/outside/synthetic"))
        .unwrap()
        .is_none());
}

#[test]
fn approved_roots_and_resource_ids_do_not_transfer_to_other_activation() {
    let f = Fixture::new();
    f.dir("config/one");
    let draft = f.load(json!([{"path":"one"}]));
    let old = approve_all_for_test(&draft);
    let new = approve_all_for_test(&draft);
    let root = old.roots()[0].id();
    let resource = old.resource(root, Path::new("new.txt")).unwrap();
    assert!(matches!(
        new.resource(root, Path::new("new.txt")),
        Err(Error::UnknownRoot)
    ));
    assert!(matches!(
        new.check_existing(&resource),
        Err(Error::UnknownRoot)
    ));
    assert!(matches!(
        new.resource_uri(&resource),
        Err(Error::UnknownRoot)
    ));
}

#[test]
fn existing_resource_checks_do_not_follow_symlink_leaf_or_parent() {
    let f = Fixture::new();
    let good = f.dir("config/root");
    let outside = f.dir("outside");
    let payload = f.file("outside/secret.txt", b"synthetic");
    symlink(payload, good.join("leaf")).unwrap();
    symlink(outside, good.join("linked")).unwrap();
    let draft = f.load(json!([{"path":"root"}]));
    let workspace = approve_all_for_test(&draft);
    let id = workspace.roots()[0].id();
    for rel in ["leaf", "linked/secret.txt", "missing"] {
        let resource = workspace.resource(id, Path::new(rel)).unwrap();
        assert!(workspace.check_existing(&resource).is_err(), "{rel}");
    }
}

#[test]
fn replaced_root_identity_requires_reapproval() {
    let f = Fixture::new();
    let root = f.dir("config/approved");
    f.file("config/approved/a.txt", b"original");
    let draft = f.load(json!([{"path":"approved"}]));
    let workspace = approve_all_for_test(&draft);
    let resource = workspace
        .resource(workspace.roots()[0].id(), Path::new("a.txt"))
        .unwrap();
    let previous = workspace.roots()[0].identity();
    fs::rename(&root, f.path("config/old")).unwrap();
    fs::create_dir(&root).unwrap();
    f.file("config/approved/a.txt", b"replacement");
    assert!(matches!(
        workspace.check_existing(&resource),
        Err(Error::ChangedRoot(_))
    ));
    let next = approve_all_for_test(&draft);
    assert_ne!(next.roots()[0].identity(), previous);
}

#[test]
fn same_directory_alias_identity_deduplicates_on_insensitive_volume() {
    let f = Fixture::new();
    let upper = f.dir("config/Alpha");
    let lower = f.path("config/alpha");
    let insensitive = lower.exists();
    if !insensitive {
        fs::create_dir(&lower).unwrap();
    }
    let draft = f.load(json!([{"path":upper},{"path":lower,"name":"lower"}]));
    assert_eq!(draft.candidates().len(), 2);
    let workspace = approve_all_for_test(&draft);
    if insensitive {
        assert_eq!(workspace.roots().len(), 1);
        assert_eq!(
            workspace.diagnostics()[0].kind,
            DiagnosticKind::DuplicateIdentity
        );
        assert_eq!(workspace.roots()[0].name(), "Alpha");
    } else {
        assert_eq!(workspace.roots().len(), 2);
        assert_ne!(
            workspace.roots()[0].identity(),
            workspace.roots()[1].identity()
        );
    }
}

#[test]
fn selected_config_file_nofollow_size_and_utf8_guards() {
    let f = Fixture::new();
    let real = f.manifest("{\"folders\":[]}");
    let link = f.path("config/link.code-workspace");
    symlink(real, &link).unwrap();
    assert!(WorkspaceDraft::load(&link).is_err());
    assert!(matches!(
        WorkspaceDraft::load(&f.file("wrong.json", b"{}")),
        Err(Error::InvalidConfigPath)
    ));
    assert!(matches!(
        WorkspaceDraft::load(&f.file("invalid.code-workspace", b"\xff")),
        Err(Error::Jsonc(_))
    ));
    let large = f.file("large.code-workspace", b"");
    fs::File::options()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(MAX_CONFIG_BYTES as u64 + 1)
        .unwrap();
    assert!(matches!(
        WorkspaceDraft::load(&large),
        Err(Error::ConfigTooLarge)
    ));
    let special = f.dir("directory.code-workspace");
    assert!(WorkspaceDraft::load(&special).is_err());
}

#[test]
fn jsonc_and_inert_tasks_settings_launch_extensions() {
    let f = Fixture::new();
    f.dir("config/ok");
    let text = r#"
        {
          // workspace configuration
          "folders": [{"path":"ok", "name":"Local"},],
          /* These fields are not retained as executable configuration. */
          "tasks": {"tasks":[{"type":"shell","command":"touch never-created"}]},
          "settings":{"terminal.integrated.shell":"never-run"},
          "launch":{"configurations":[{"program":"never-run"}]},
          "extensions":{"recommendations":["example.not-installed"]},
        }
    "#;
    let path = f.manifest(text);
    let draft = WorkspaceDraft::load(&path).unwrap();
    let workspace = approve_all_for_test(&draft);
    assert_eq!(workspace.roots().len(), 1);
    assert_eq!(workspace.roots()[0].name(), "Local");
    assert!(!f.path("config/never-created").exists());
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

#[test]
fn malformed_and_bounded_config_shapes_are_explicit() {
    let f = Fixture::new();
    let path = f.path("test.code-workspace"); // pure parse; need not exist
    for text in ["{}", "[]", "{\"folders\":null}", "{\"folders\":\"folder\"}"] {
        assert!(matches!(
            WorkspaceDraft::parse(&path, text),
            Err(Error::InvalidFolders)
        ));
    }
    assert!(matches!(
        WorkspaceDraft::parse(&path, "{"),
        Err(Error::Jsonc(_))
    ));
    let many = json!({"folders":vec![json!({"path":"one"});MAX_FOLDERS+1]});
    assert!(matches!(
        WorkspaceDraft::parse(&path, &many.to_string()),
        Err(Error::TooManyFolders)
    ));
    assert!(matches!(
        WorkspaceDraft::parse(Path::new("relative.code-workspace"), "{\"folders\":[]}"),
        Err(Error::InvalidConfigPath)
    ));
}

#[test]
fn ancestor_symlink_in_approved_declared_path_is_refused() {
    let f = Fixture::new();
    let outside = f.dir("outside/child");
    symlink(outside.parent().unwrap(), f.path("config-link")).unwrap();
    let draft = WorkspaceDraft::parse(
        &f.path("test.code-workspace"),
        &json!({"folders":[{"path":"config-link/child"}]}).to_string(),
    )
    .unwrap();
    assert_eq!(draft.candidates().len(), 1);
    assert!(matches!(
        draft.activate(&[draft.candidates()[0].id()]),
        Err(Error::RootUnavailable { .. })
    ));
}
