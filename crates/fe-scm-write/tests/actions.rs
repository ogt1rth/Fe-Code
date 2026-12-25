#![cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
use fe_scm_write::{stage, unstage, Error, MAX_FILE_BYTES};
use git2::{IndexEntry, IndexTime, Oid, Repository, Status};
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
};

struct Fixture {
    p: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        let p = tempfile::tempdir().unwrap();
        let repo = Repository::init(p.path()).unwrap();
        let f = Self { p };
        f.write("main.rs", b"base\n");
        f.write("other.rs", b"other\n");
        let mut idx = repo.index().unwrap();
        idx.add_path(Path::new("main.rs")).unwrap();
        idx.add_path(Path::new("other.rs")).unwrap();
        idx.write().unwrap();
        let tree = repo.find_tree(idx.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("Fe fixture", "fixture@example.invalid").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "synthetic baseline", &tree, &[])
            .unwrap();
        f
    }
    fn root(&self) -> &Path {
        self.p.path()
    }
    fn path(&self, p: &str) -> PathBuf {
        self.root().join(p)
    }
    fn repo(&self) -> Repository {
        Repository::open(self.root()).unwrap()
    }
    fn write(&self, path: &str, bytes: &[u8]) {
        let p = self.path(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }
    fn staged(&self, path: &str) -> Option<(Vec<u8>, u32)> {
        let repo = self.repo();
        let idx = repo.index().unwrap();
        idx.get_path(Path::new(path), 0)
            .map(|e| (repo.find_blob(e.id).unwrap().content().to_vec(), e.mode))
    }
    fn status(&self, path: &str) -> Status {
        self.repo().status_file(Path::new(path)).unwrap()
    }
    fn stage(&self, path: &str) -> Result<fe_scm_write::Outcome, Error> {
        stage(self.root(), Path::new(path), true)
    }
    fn unstage(&self, path: &str) -> Result<fe_scm_write::Outcome, Error> {
        unstage(self.root(), Path::new(path), true)
    }
    fn index(&self) -> Vec<u8> {
        fs::read(self.path(".git/index")).unwrap()
    }
    fn no_lock(&self) {
        assert!(!self.path(".git/index.lock").exists());
    }
}

#[test]
fn stage_then_unstage_preserves_worktree_and_another_staged_path() {
    let f = Fixture::new();
    f.write("main.rs", b"change\r\n\x00");
    f.write("other.rs", b"unrelated");
    assert!(f.stage("other.rs").unwrap().changed);
    let other = f.staged("other.rs");
    let head = f.repo().head().unwrap().target().unwrap();
    assert!(f.stage("main.rs").unwrap().changed);
    assert_eq!(f.staged("main.rs").unwrap().0, b"change\r\n\x00");
    assert!(f.status("main.rs").contains(Status::INDEX_MODIFIED));
    assert_eq!(f.staged("other.rs"), other);
    let stage_index = f.index();
    assert!(!f.stage("main.rs").unwrap().changed);
    assert_eq!(f.index(), stage_index);
    assert!(f.unstage("main.rs").unwrap().changed);
    assert_eq!(f.staged("main.rs").unwrap().0, b"base\n");
    assert!(f.status("main.rs").contains(Status::WT_MODIFIED));
    assert_eq!(fs::read(f.path("main.rs")).unwrap(), b"change\r\n\x00");
    assert_eq!(f.staged("other.rs"), other);
    assert_eq!(f.repo().head().unwrap().target(), Some(head));
    assert!(!f.unstage("main.rs").unwrap().changed);
    f.no_lock();
}

#[test]
fn literal_new_file_and_executable_mode() {
    let f = Fixture::new();
    f.write("sub/新 [1].sh", b"echo test\n");
    f.write("sub/新 1.sh", b"unrelated");
    fs::set_permissions(f.path("sub/新 [1].sh"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(f.stage("sub/新 [1].sh").unwrap().changed);
    assert_eq!(
        f.staged("sub/新 [1].sh"),
        Some((b"echo test\n".to_vec(), 0o100755))
    );
    assert!(f.staged("sub/新 1.sh").is_none());
    assert!(f.unstage("sub/新 [1].sh").unwrap().changed);
    assert!(f.staged("sub/新 [1].sh").is_none());
    assert!(f.status("sub/新 [1].sh").contains(Status::WT_NEW));
    assert_eq!(fs::read(f.path("sub/新 [1].sh")).unwrap(), b"echo test\n");
    f.no_lock();
}

#[test]
fn confirmation_and_invalid_paths_do_not_write() {
    let f = Fixture::new();
    let before = f.index();
    assert!(matches!(
        stage(Path::new("/missing"), Path::new("any"), false),
        Err(Error::ConfirmationRequired)
    ));
    for path in [
        "/main.rs",
        "../main.rs",
        "./main.rs",
        "a/../main.rs",
        ".git/config",
        ".GIT/config",
        "a//b",
        "",
        "a/",
    ] {
        assert!(f.stage(path).is_err(), "{path}");
        assert!(f.unstage(path).is_err(), "{path}");
    }
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn ignored_or_filtered_path_is_refused() {
    let f = Fixture::new();
    f.write(".gitignore", b"private.txt\n");
    f.write("private.txt", b"not to stage");
    f.write(".gitattributes", b"main.rs filter=external\n");
    f.write("main.rs", b"changed");
    let before = f.index();
    assert!(matches!(f.stage("private.txt"), Err(Error::Unsupported(_))));
    assert!(matches!(f.stage("main.rs"), Err(Error::Unsupported(_))));
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn transforms_other_than_filters_declined() {
    for attribute in [
        "text",
        "eol=lf",
        "ident",
        "working-tree-encoding=UTF-16",
        "crlf",
    ] {
        let f = Fixture::new();
        f.write(
            ".gitattributes",
            format!("main.rs {attribute}\n").as_bytes(),
        );
        f.write("main.rs", b"modified");
        let before = f.index();
        assert!(f.stage("main.rs").is_err(), "{attribute}");
        assert_eq!(f.index(), before);
        f.no_lock();
    }
}

#[test]
fn local_config_include_and_external_driver_are_not_applied() {
    for config in [
        "[include]\npath = /does-not-exist\n",
        "[includeIf \"gitdir:/**\"]\npath = /does-not-exist\n",
        "[filter \"test\"]\nclean = false\n",
        "[core]\nworktree = /outside\n",
        "[core]\nautocrlf = true\n",
    ] {
        let f = Fixture::new();
        let mut bytes = fs::read(f.path(".git/config")).unwrap();
        bytes.extend_from_slice(config.as_bytes());
        f.write(".git/config", &bytes);
        f.write("main.rs", b"changed");
        let before = f.index();
        assert!(f.stage("main.rs").is_err(), "{config}");
        assert_eq!(f.index(), before);
        f.no_lock();
    }
}

#[test]
fn symlinked_leaf_and_ancestors_never_staged() {
    let f = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("outside.txt");
    fs::write(&secret, b"outside").unwrap();
    symlink(&secret, f.path("leaf")).unwrap();
    symlink(outside.path(), f.path("nested")).unwrap();
    let before = f.index();
    for p in ["leaf", "nested/outside.txt"] {
        assert!(f.stage(p).is_err());
        assert!(f.unstage(p).is_err());
    }
    assert_eq!(f.index(), before);
    assert_eq!(fs::read(secret).unwrap(), b"outside");
    f.no_lock();
}

#[test]
fn symlinked_index_metadata_refused() {
    let f = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    let dest = outside.path().join("index");
    let before = f.index();
    fs::rename(f.path(".git/index"), &dest).unwrap();
    symlink(&dest, f.path(".git/index")).unwrap();
    f.write("main.rs", b"change");
    assert!(f.stage("main.rs").is_err());
    assert!(f.unstage("main.rs").is_err());
    assert_eq!(fs::read(dest).unwrap(), before);
    f.no_lock();
}

#[test]
fn alternate_or_symlinked_objects_refused() {
    let f = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    fs::write(
        f.path(".git/objects/info/alternates"),
        outside.path().as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    f.write("main.rs", b"change");
    let before = f.index();
    assert!(f.stage("main.rs").is_err());
    fs::remove_file(f.path(".git/objects/info/alternates")).unwrap();
    let unused = (0u16..256).map(|n| f.path(&format!(".git/objects/{n:02x}")))
        .find(|p| !p.exists()).expect("small fixture leaves unused object buckets");
    symlink(outside.path(),unused).unwrap();
    assert!(f.stage("main.rs").is_err());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn existing_index_lock_is_not_removed_or_replaced() {
    let f = Fixture::new();
    f.write(".git/index.lock", b"another process");
    f.write("main.rs", b"change");
    let before = f.index();
    assert!(matches!(f.stage("main.rs"), Err(Error::IndexBusy)));
    assert!(matches!(f.unstage("main.rs"), Err(Error::IndexBusy)));
    assert_eq!(
        fs::read(f.path(".git/index.lock")).unwrap(),
        b"another process"
    );
    assert_eq!(f.index(), before);
}

#[test]
fn nested_repository_and_missing_file_refused() {
    let f = Fixture::new();
    f.write("nested/source.txt", b"nested");
    Repository::init(f.path("nested")).unwrap();
    fs::remove_file(f.path("main.rs")).unwrap();
    let before = f.index();
    for p in ["main.rs", "nested/source.txt", "nested"] {
        assert!(f.stage(p).is_err());
    }
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn unborn_and_in_progress_are_explicitly_unsupported() {
    let p = tempfile::tempdir().unwrap();
    let r = Repository::init(p.path()).unwrap();
    fs::write(p.path().join("a"), b"one").unwrap();
    let mut idx = r.index().unwrap();
    idx.add_path(Path::new("a")).unwrap();
    idx.write().unwrap();
    assert!(matches!(
        stage(p.path(), Path::new("a"), true),
        Err(Error::Unsupported("unborn HEAD"))
    ));
    let f = Fixture::new();
    f.write(".git/MERGE_HEAD", b"not valid");
    let before = f.index();
    assert!(f.stage("main.rs").is_err());
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn conflicted_index_refuses_write() {
    let f = Fixture::new();
    let r = f.repo();
    let mut idx = r.index().unwrap();
    let mut c = idx.get_path(Path::new("main.rs"), 0).unwrap();
    idx.remove_path(Path::new("main.rs")).unwrap();
    c.flags = 1 << 12;
    idx.add(&c).unwrap();
    idx.write().unwrap();
    let before = f.index();
    assert!(matches!(
        f.stage("other.rs"),
        Err(Error::Unsupported("unmerged index"))
    ));
    assert!(matches!(
        f.unstage("other.rs"),
        Err(Error::Unsupported("unmerged index"))
    ));
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn file_limit_rejects_without_reading_or_index_write() {
    let f = Fixture::new();
    let file = fs::File::create(f.path("large")).unwrap();
    file.set_len(MAX_FILE_BYTES + 1).unwrap();
    let before = f.index();
    assert!(f.stage("large").is_err());
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn index_mode_and_extended_flags_guard() {
    let f = Fixture::new();
    let r = f.repo();
    let mut idx = r.index().unwrap();
    let mut entry = idx.get_path(Path::new("main.rs"), 0).unwrap();
    entry.flags |= 0x8000;
    idx.add(&entry).unwrap();
    idx.write().unwrap();
    let before = f.index();
    assert!(f.stage("main.rs").is_err());
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn submodule_index_entry_is_not_treated_as_regular() {
    let f = Fixture::new();
    f.write("submodule", b"file");
    let r = f.repo();
    let mut idx = r.index().unwrap();
    let id = r.head().unwrap().target().unwrap();
    idx.add(&IndexEntry {
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode: 0o160000,
        uid: 0,
        gid: 0,
        file_size: 0,
        id,
        flags: 0,
        flags_extended: 0,
        path: b"submodule".to_vec(),
    })
    .unwrap();
    idx.write().unwrap();
    let before = f.index();
    assert!(f.stage("submodule").is_err());
    assert!(f.unstage("submodule").is_err());
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn exact_case_and_existing_git_object() {
    let f = Fixture::new();
    f.write("Exact.txt", b"base\n"); // existing main.rs blob
    let before = f.index();
    assert!(f.stage("exact.txt").is_err());
    assert_eq!(f.index(), before);
    assert!(f.stage("Exact.txt").unwrap().changed);
    let id = Oid::hash_object(git2::ObjectType::Blob, b"base\n").unwrap();
    assert_eq!(
        f.repo()
            .index()
            .unwrap()
            .get_path(Path::new("Exact.txt"), 0)
            .unwrap()
            .id,
        id
    );
    f.no_lock();
}

#[test]
fn filemode_false_preserves_head_mode() {
    let f = Fixture::new();
    f.repo()
        .config()
        .unwrap()
        .set_bool("core.filemode", false)
        .unwrap();
    f.write("main.rs", b"change");
    fs::set_permissions(f.path("main.rs"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(f.stage("main.rs").unwrap().changed);
    assert_eq!(f.staged("main.rs").unwrap().1, 0o100644);
    f.no_lock();
}

#[test]
fn index_attribute_fallback_refuses_transformation() {
    let f = Fixture::new();
    f.write(".gitattributes", b"main.rs eol=lf\n");
    let repo = f.repo();
    let mut idx = repo.index().unwrap();
    idx.add_path(Path::new(".gitattributes")).unwrap();
    idx.write().unwrap();
    fs::remove_file(f.path(".gitattributes")).unwrap();
    f.write("main.rs", b"new\r\n");
    let before = f.index();
    assert!(f.stage("main.rs").is_err());
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn expected_root_replacement_refused_before_touching_either_index() {
    use fe_scm_write::{stage_expected, unstage_expected, RootIdentity};
    let original = Fixture::new();
    let replacement = Fixture::new();
    let expected_path = original.root().canonicalize().unwrap();
    let identity = RootIdentity::capture(&expected_path).unwrap();
    let prior_index = original.index();
    replacement.write("main.rs", b"replacement content");
    let replacement_index = replacement.index();
    let parked = tempfile::tempdir().unwrap();
    let parked_root = parked.path().join("original");
    fs::rename(original.root(), &parked_root).unwrap();
    fs::rename(replacement.root(), original.root()).unwrap();
    assert!(matches!(
        stage_expected(&expected_path, Path::new("main.rs"), true, identity),
        Err(Error::RootChanged)
    ));
    assert!(matches!(
        unstage_expected(&expected_path, Path::new("main.rs"), true, identity),
        Err(Error::RootChanged)
    ));
    assert_eq!(
        fs::read(parked_root.join(".git/index")).unwrap(),
        prior_index
    );
    assert_eq!(original.index(), replacement_index);
    assert!(!parked_root.join(".git/index.lock").exists());
    original.no_lock();
}

#[test]
fn expected_root_does_not_follow_symlink_substitution() {
    use fe_scm_write::{stage_expected, RootIdentity};
    let f = Fixture::new();
    let canonical = f.root().canonicalize().unwrap();
    let identity = RootIdentity::capture(&canonical).unwrap();
    let parked = tempfile::tempdir().unwrap();
    let old = parked.path().join("former");
    fs::rename(f.root(), &old).unwrap();
    let other = Fixture::new();
    let before = other.index();
    symlink(other.root(), f.root()).unwrap();
    assert!(matches!(
        stage_expected(&canonical, Path::new("main.rs"), true, identity),
        Err(Error::RootChanged)
    ));
    assert_eq!(other.index(), before);
    other.no_lock();
    fs::remove_file(f.root()).unwrap(); // synthetic symlink only
}

#[test]
fn expected_identity_valid_and_confirmation_is_still_required() {
    use fe_scm_write::{stage_expected, unstage_expected, RootIdentity};
    let f = Fixture::new();
    let root = f.root().canonicalize().unwrap();
    let identity = RootIdentity::capture(&root).unwrap();
    f.write("main.rs", b"new contents");
    assert!(matches!(
        stage_expected(&root, Path::new("main.rs"), false, identity),
        Err(Error::ConfirmationRequired)
    ));
    assert!(
        stage_expected(&root, Path::new("main.rs"), true, identity)
            .unwrap()
            .changed
    );
    assert_eq!(f.staged("main.rs").unwrap().0, b"new contents");
    assert!(
        unstage_expected(&root, Path::new("main.rs"), true, identity)
            .unwrap()
            .changed
    );
    assert_eq!(fs::read(f.path("main.rs")).unwrap(), b"new contents");
    f.no_lock();
}

#[test]
fn target_binds_selected_path_file_version_and_repo_metadata() {
    use fe_scm_write::{
        stage_target, unstage_target, FileTarget, RepositoryIdentity, RootIdentity,
    };
    let f = Fixture::new();
    let root = f.root().canonicalize().unwrap();
    let repository =
        RepositoryIdentity::capture(&root, RootIdentity::capture(&root).unwrap()).unwrap();
    f.write("main.rs", b"edited");
    let target = FileTarget::capture(&root, Path::new("main.rs"), repository).unwrap();
    let before = f.index();
    assert!(matches!(
        stage_target(&root, Path::new("other.rs"), true, &target),
        Err(Error::ChangedOnDisk)
    ));
    assert_eq!(f.index(), before);
    assert!(
        stage_target(&root, Path::new("main.rs"), true, &target)
            .unwrap()
            .changed
    );
    assert_eq!(f.staged("main.rs").unwrap().0, b"edited");
    assert!(
        unstage_target(&root, Path::new("main.rs"), true, &target)
            .unwrap()
            .changed
    );
    let before = f.index();
    fs::rename(f.path("main.rs"), f.path("former.rs")).unwrap();
    f.write("main.rs", b"edited"); // same bytes, different file identity
    assert!(matches!(
        stage_target(&root, Path::new("main.rs"), true, &target),
        Err(Error::ChangedOnDisk)
    ));
    assert!(matches!(
        unstage_target(&root, Path::new("main.rs"), true, &target),
        Err(Error::ChangedOnDisk)
    ));
    assert_eq!(f.index(), before);
    let latest = FileTarget::capture(&root, Path::new("main.rs"), repository).unwrap();
    f.write("main.rs", b"changed since confirmation");
    assert!(matches!(
        stage_target(&root, Path::new("main.rs"), true, &latest),
        Err(Error::ChangedOnDisk)
    ));
    assert_eq!(f.index(), before);
    f.no_lock();
}

#[test]
fn target_does_not_allow_git_directory_replacement_in_same_root() {
    use fe_scm_write::{
        stage_target, unstage_target, FileTarget, RepositoryIdentity, RootIdentity,
    };
    let f = Fixture::new();
    let root = f.root().canonicalize().unwrap();
    let repository =
        RepositoryIdentity::capture(&root, RootIdentity::capture(&root).unwrap()).unwrap();
    f.write("main.rs", b"edited");
    let target = FileTarget::capture(&root, Path::new("main.rs"), repository).unwrap();
    let before = f.index();
    let other = Fixture::new();
    let replacement_index = other.index();
    fs::rename(f.path(".git"), f.path("parked-git")).unwrap();
    fs::rename(other.path(".git"), f.path(".git")).unwrap();
    assert!(matches!(
        repository.verify(&root),
        Err(Error::ChangedOnDisk)
    ));
    assert!(matches!(
        stage_target(&root, Path::new("main.rs"), true, &target),
        Err(Error::ChangedOnDisk)
    ));
    assert!(matches!(
        unstage_target(&root, Path::new("main.rs"), true, &target),
        Err(Error::ChangedOnDisk)
    ));
    assert_eq!(f.index(), replacement_index);
    assert_eq!(fs::read(f.path("parked-git/index")).unwrap(), before);
    assert!(!f.path("parked-git/index.lock").exists());
    f.no_lock();
}

fn hunk_fixture() -> (Fixture, String, String, String) {
    let f = Fixture::new();
    let base = (0..50).map(|i| format!("line {i}\n")).collect::<String>();
    f.write("main.rs", base.as_bytes());
    assert!(f.stage("main.rs").unwrap().changed);
    // Make two well-separated changes atop a preexisting staged version.
    let first = base.replace("line 4\n", "FIRST HUNK\n");
    let both = first.replace("line 42\n", "SECOND HUNK\n");
    f.write("main.rs",both.as_bytes());
    (f,base,first,both)
}
fn capture_review(f: &Fixture, ordinal: usize) -> fe_scm_write::HunkReview {
    let root = f.root().canonicalize().unwrap();
    let identity = fe_scm_write::RootIdentity::capture(&root).unwrap();
    let repo = fe_scm_write::RepositoryIdentity::capture(&root, identity).unwrap();
    fe_scm_write::review_hunk(&root,Path::new("main.rs"),repo,ordinal).unwrap()
}
#[test]
fn review_and_publish_only_one_hunk_keep_all_other_index_and_working_bytes() {
    let (f,_base,first,both) = hunk_fixture();
    f.write("other.rs",b"independently staged\n");
    assert!(f.stage("other.rs").unwrap().changed);
    let other = f.staged("other.rs");
    let index = f.index();
    let head = f.repo().head().unwrap().target();
    let review = capture_review(&f,0);
    assert_eq!((review.ordinal,review.count),(0,2));
    assert!(review.preview.contains("-line 4\n+FIRST HUNK\n"),"{}",review.preview);
    assert!(!review.preview.contains("SECOND HUNK"));
    assert_eq!(f.index(),index);
    f.no_lock();
    let root = f.root().canonicalize().unwrap();
    assert!(matches!(fe_scm_write::stage_hunk(&root,Path::new("main.rs"),false,&review.target),
        Err(Error::ConfirmationRequired)));
    assert_eq!(f.index(),index);
    assert!(fe_scm_write::stage_hunk(&root,Path::new("main.rs"),true,&review.target).unwrap().changed);
    assert_eq!(f.staged("main.rs").unwrap().0,first.as_bytes());
    assert_eq!(fs::read(f.path("main.rs")).unwrap(),both.as_bytes());
    assert_eq!(f.staged("other.rs"),other);
    assert_eq!(f.repo().head().unwrap().target(),head);
    assert!(f.status("main.rs").contains(Status::WT_MODIFIED));
    f.no_lock();
    let after = f.index();
    assert!(fe_scm_write::stage_hunk(&root,Path::new("main.rs"),true,&review.target).is_err());
    assert_eq!(f.index(),after);
    let second = capture_review(&f,0);
    assert_eq!(second.count,1);
    assert!(second.preview.contains("SECOND HUNK"));
    assert!(fe_scm_write::stage_hunk(&root,Path::new("main.rs"),true,&second.target).unwrap().changed);
    assert_eq!(f.staged("main.rs").unwrap().0,both.as_bytes());
    f.no_lock();
}

#[test]
fn stale_review_rejects_changed_file_or_unrelated_index_and_keeps_current_index() {
    use fe_scm_write::stage_hunk;
    let (f,_base,_first,both) = hunk_fixture();
    let root = f.root().canonicalize().unwrap();
    let review = capture_review(&f,0);
    let before = f.index();
    assert!(stage_hunk(&root,Path::new("other.rs"),true,&review.target).is_err());
    assert_eq!(f.index(),before);
    let edited = format!("{both}later\n");
    f.write("main.rs",edited.as_bytes());
    assert!(matches!(stage_hunk(&root,Path::new("main.rs"),true,&review.target),Err(Error::ChangedOnDisk)));
    assert_eq!(f.index(),before);
    f.no_lock();
    let review = capture_review(&f,0);
    f.write("other.rs",b"changed index independently\n");
    f.stage("other.rs").unwrap();
    let before = f.index();
    assert!(stage_hunk(&root,Path::new("main.rs"),true,&review.target).is_err());
    assert_eq!(f.index(),before);
    f.no_lock();
}

#[test]
fn unsupported_binary_or_untracked_hunk_never_mutates_the_index() {
    let f = Fixture::new();
    let root = f.root().canonicalize().unwrap();
    let identity = fe_scm_write::RootIdentity::capture(&root).unwrap();
    let repo = fe_scm_write::RepositoryIdentity::capture(&root,identity).unwrap();
    f.write("main.rs",b"binary\0");
    f.write("untracked.txt",b"new");
    let before = f.index();
    for name in ["main.rs","untracked.txt"] {
        assert!(fe_scm_write::review_hunk(&root,Path::new(name),repo,0).is_err());
    }
    assert_eq!(f.index(),before);
    f.no_lock();
}

#[test]
fn reviewed_hunk_matches_the_read_only_worktree_patch_and_leaves_foreign_lock_untouched() {
    let (f,_,_,_) = hunk_fixture();
    let repo=f.repo();
    let mut opts=git2::DiffOptions::new();
    opts.disable_pathspec_match(true).include_ignored(false).ignore_submodules(true)
        .include_typechange(true).update_index(false).max_size(8*1024*1024)
        .context_lines(3).include_untracked(true).show_untracked_content(true).pathspec("main.rs").unwrap();
    let diff=repo.diff_index_to_workdir(None,Some(&mut opts)).unwrap();
    let mut patch=Vec::new();
    diff.print(git2::DiffFormat::Patch,|_,_,line|{
        if matches!(line.origin(),'+'|'-'|' ') {patch.push(line.origin() as u8);}
        patch.extend_from_slice(line.content());
        true
    }).unwrap();
    let patch=String::from_utf8(patch).unwrap();
    let start=patch.find("\n@@ -").unwrap()+1;
    let second=patch[start+1..].find("\n@@ -").unwrap()+start+2;
    let lock=f.path(".git/index.lock");
    fs::write(&lock,b"separate cooperating lock").unwrap();
    let before=f.index();
    let first=capture_review(&f,0);
    let next=capture_review(&f,1);
    assert_eq!(first.preview,&patch[start..second]);
    assert_eq!(next.preview,&patch[second..]);
    let root=f.root().canonicalize().unwrap();
    assert!(matches!(fe_scm_write::stage_hunk(&root,Path::new("main.rs"),true,&first.target),Err(Error::IndexBusy)));
    assert_eq!(f.index(),before);
    assert_eq!(fs::read(lock).unwrap(),b"separate cooperating lock");
}

fn commit_identity(f:&Fixture)->(PathBuf,fe_scm_write::RepositoryIdentity){
    let root=f.root().canonicalize().unwrap();
    let identity=fe_scm_write::RootIdentity::capture(&root).unwrap();
    let repository=fe_scm_write::RepositoryIdentity::capture(&root,identity).unwrap();
    (root,repository)
}
fn configure_commit_author(f:&Fixture){
    let mut c=f.repo().config().unwrap();
    c.set_str("user.name","Explicit Fixture").unwrap();
    c.set_str("user.email","fixture@example.invalid").unwrap();
}
fn all_files(root:&Path)->Vec<PathBuf>{
    fn visit(root:&Path,path:&Path,out:&mut Vec<PathBuf>){
        for e in fs::read_dir(path).unwrap(){
            let p=e.unwrap().path();
            if p.is_dir(){visit(root,&p,out);}else{out.push(p.strip_prefix(root).unwrap().to_owned());}
        }
    }
    let mut out=Vec::new();visit(root,root,&mut out);out.sort();out
}
#[test]
fn commit_review_is_read_only_and_commit_publishes_exact_staged_tree_only() {
    let f=Fixture::new();
    configure_commit_author(&f);
    let parent=f.repo().head().unwrap().target().unwrap();
    f.write("main.rs",b"reviewed staged bytes\n");
    f.stage("main.rs").unwrap();
    f.write("nested/new.rs",b"new staged file\n");
    f.stage("nested/new.rs").unwrap();
    f.write("main.rs",b"later unstaged bytes\n");
    f.write("other.rs",b"working changes only\n");
    let before=f.index();
    let head_file=fs::read(f.path(".git/HEAD")).unwrap();
    let objects=all_files(&f.path(".git/objects"));
    let (root,identity)=commit_identity(&f);
    let review=fe_scm_write::review_commit(&root,identity,"Reviewed fixture commit\n\nDetail").unwrap();
    assert_eq!(review.parent,parent.to_string());
    assert_eq!(review.author_name,"Explicit Fixture");
    assert_eq!(review.author_email,"fixture@example.invalid");
    assert_eq!(review.message,"Reviewed fixture commit\n\nDetail\n");
    assert_eq!(review.files.iter().map(|f|(f.path.as_str(),f.change)).collect::<Vec<_>>(),
        vec![("main.rs",'M'),("nested/new.rs",'A')]);
    assert_eq!(all_files(&f.path(".git/objects")),objects);
    assert_eq!(f.index(),before);
    assert_eq!(f.repo().head().unwrap().target(),Some(parent));
    f.no_lock();
    assert!(matches!(fe_scm_write::commit_reviewed(&root,false,&review.target),Err(Error::ConfirmationRequired)));
    assert_eq!(all_files(&f.path(".git/objects")),objects);
    let result=fe_scm_write::commit_reviewed(&root,true,&review.target).unwrap();
    assert!(result.reflog_warning.is_none(),"{result:?}");
    let repo=f.repo();
    let id=Oid::from_str(&result.id).unwrap();
    let commit=repo.find_commit(id).unwrap();
    assert_eq!(repo.head().unwrap().target(),Some(id));
    assert_eq!(commit.parent_id(0).unwrap(),parent);
    assert_eq!(commit.tree_id().to_string(),review.tree);
    assert_eq!(commit.message().unwrap(),review.message);
    assert_eq!(commit.author().name().unwrap(),"Explicit Fixture");
    let tree=commit.tree().unwrap();
    let content=|p:&str|repo.find_blob(tree.get_path(Path::new(p)).unwrap().id()).unwrap().content().to_vec();
    assert_eq!(content("main.rs"),b"reviewed staged bytes\n");
    assert_eq!(content("nested/new.rs"),b"new staged file\n");
    assert_eq!(content("other.rs"),b"other\n");
    assert_eq!(fs::read(f.path("main.rs")).unwrap(),b"later unstaged bytes\n");
    assert_eq!(fs::read(f.path("other.rs")).unwrap(),b"working changes only\n");
    assert_eq!(f.index(),before);
    assert_eq!(fs::read(f.path(".git/HEAD")).unwrap(),head_file);
    for log in [f.path(".git/logs/HEAD"),f.path(".git/logs").join(&result.branch)]{
        let text=fs::read_to_string(log).unwrap();
        assert!(text.lines().last().unwrap().contains(&format!("{parent} {id} Explicit Fixture <fixture@example.invalid>")));
    }
    assert!(!f.path(".git/HEAD.lock").exists());
    f.no_lock();
    let after_objects=all_files(&f.path(".git/objects"));
    assert!(fe_scm_write::commit_reviewed(&root,true,&review.target).is_err());
    assert_eq!(all_files(&f.path(".git/objects")),after_objects);
}
#[test]
fn commit_review_rejects_stale_index_author_ref_lock_and_active_hooks(){
    let f=Fixture::new();
    configure_commit_author(&f);
    f.write("main.rs",b"first\n");f.stage("main.rs").unwrap();
    let (root,identity)=commit_identity(&f);
    let parent=f.repo().head().unwrap().target();
    let review=fe_scm_write::review_commit(&root,identity,"first review").unwrap();
    f.write("other.rs",b"another stage");f.stage("other.rs").unwrap();
    let before=f.index();
    let objects=all_files(&f.path(".git/objects"));
    assert!(fe_scm_write::commit_reviewed(&root,true,&review.target).is_err());
    assert_eq!(f.index(),before);
    assert_eq!(all_files(&f.path(".git/objects")),objects);
    assert_eq!(f.repo().head().unwrap().target(),parent);
    let review=fe_scm_write::review_commit(&root,identity,"second review").unwrap();
    f.repo().config().unwrap().set_str("user.email","different@example.invalid").unwrap();
    assert!(fe_scm_write::commit_reviewed(&root,true,&review.target).is_err());
    assert_eq!(all_files(&f.path(".git/objects")),objects);
    let review=fe_scm_write::review_commit(&root,identity,"third review").unwrap();
    let lock=f.path(".git").join(format!("{}.lock",review.branch));
    fs::write(&lock,b"foreign branch lock").unwrap();
    assert!(fe_scm_write::commit_reviewed(&root,true,&review.target).is_err());
    assert_eq!(fs::read(&lock).unwrap(),b"foreign branch lock");
    assert_eq!(f.repo().head().unwrap().target(),parent);
    assert!(!f.path(".git/HEAD.lock").exists());f.no_lock();
    fs::remove_file(lock).unwrap();
    fs::create_dir_all(f.path(".git/hooks")).unwrap();
    f.write(".git/hooks/pre-commit",b"#!/bin/sh\nexit 99\n");
    assert!(fe_scm_write::review_commit(&root,identity,"not allowed").is_err());
    assert_eq!(f.index(),before);
    assert_eq!(all_files(&f.path(".git/objects")),objects);
}

#[test]
fn reviewed_commit_refuses_a_replaced_head_even_when_bytes_and_branch_oid_match(){
    let f=Fixture::new();configure_commit_author(&f);
    f.write("main.rs",b"staged");f.stage("main.rs").unwrap();
    let (root,identity)=commit_identity(&f);
    let review=fe_scm_write::review_commit(&root,identity,"review exact physical HEAD").unwrap();
    let head=f.path(".git/HEAD");
    let bytes=fs::read(&head).unwrap();
    fs::rename(&head,f.path(".git/HEAD.old")).unwrap();
    fs::write(&head,&bytes).unwrap();
    let index=f.index();let objects=all_files(&f.path(".git/objects"));
    let parent=f.repo().head().unwrap().target();
    assert!(matches!(fe_scm_write::commit_reviewed(&root,true,&review.target),Err(Error::ChangedOnDisk)));
    assert_eq!(fs::read(head).unwrap(),bytes);
    assert_eq!(f.index(),index);
    assert_eq!(all_files(&f.path(".git/objects")),objects);
    assert_eq!(f.repo().head().unwrap().target(),parent);
    assert!(!f.path(".git/HEAD.lock").exists());f.no_lock();
}

#[test]
fn reviewed_staged_hunk_unstages_only_selected_change_and_rejects_direction_mismatch(){
    let f=Fixture::new();
    let base=(0..50).map(|i|format!("line {i}\n")).collect::<String>();
    f.write("main.rs",base.as_bytes());f.stage("main.rs").unwrap();
    let repo=f.repo();
    let parent=repo.head().unwrap().peel_to_commit().unwrap();
    let mut idx=repo.index().unwrap();
    let tree=repo.find_tree(idx.write_tree().unwrap()).unwrap();
    let sig=git2::Signature::now("fixture","fixture@example.invalid").unwrap();
    let head=repo.commit(Some("HEAD"),&sig,&sig,"long baseline",&tree,&[&parent]).unwrap();
    let first=base.replace("line 3\n","FIRST STAGED\n");
    let second=base.replace("line 42\n","SECOND STAGED\n");
    let both=first.replace("line 42\n","SECOND STAGED\n");
    f.write("main.rs",both.as_bytes());f.stage("main.rs").unwrap();
    f.write("other.rs",b"another staged file");f.stage("other.rs").unwrap();
    let other=f.staged("other.rs");
    let working=format!("{both}unstaged content\n");
    f.write("main.rs",working.as_bytes());
    let (root,repository)=commit_identity(&f);
    let before=f.index();
    let review=fe_scm_write::review_staged_hunk(&root,Path::new("main.rs"),repository,0).unwrap();
    assert_eq!(review.side,fe_scm_write::HunkSide::Staged);
    assert_eq!(review.count,2);
    assert!(review.preview.contains("-line 3\n+FIRST STAGED\n"));
    assert!(!review.preview.contains("SECOND STAGED"));
    assert_eq!(f.index(),before);
    assert!(matches!(fe_scm_write::unstage_hunk(&root,Path::new("main.rs"),false,&review.target),Err(Error::ConfirmationRequired)));
    assert!(matches!(fe_scm_write::stage_hunk(&root,Path::new("main.rs"),true,&review.target),Err(Error::ChangedOnDisk)));
    assert_eq!(f.index(),before);
    assert!(fe_scm_write::unstage_hunk(&root,Path::new("main.rs"),true,&review.target).unwrap().changed);
    assert_eq!(f.staged("main.rs").unwrap().0,second.as_bytes());
    assert_eq!(f.staged("other.rs"),other);
    assert_eq!(fs::read(f.path("main.rs")).unwrap(),working.as_bytes());
    assert_eq!(f.repo().head().unwrap().target(),Some(head));
    f.no_lock();
    let next=fe_scm_write::review_staged_hunk(&root,Path::new("main.rs"),repository,0).unwrap();
    assert_eq!(next.count,1);
    assert!(next.preview.contains("SECOND STAGED"));
    assert!(fe_scm_write::unstage_hunk(&root,Path::new("main.rs"),true,&next.target).unwrap().changed);
    assert_eq!(f.staged("main.rs").unwrap().0,base.as_bytes());
    assert_eq!(fs::read(f.path("main.rs")).unwrap(),working.as_bytes());
    f.no_lock();
}
