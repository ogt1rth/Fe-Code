use fe_scm::{Change, DiffSide, Error, Repository, StatusEntry, MAX_PATCH_BYTES};
use std::fs;
use std::path::Path;

struct Fixture {
    dir: tempfile::TempDir,
    git: git2::Repository,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let git = git2::Repository::init(dir.path()).unwrap();
        Self { dir, git }
    }
    fn write(&self, path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
        let path = self.dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fn stage(&self, path: impl AsRef<Path>) {
        let mut index = self.git.index().unwrap();
        index.add_path(path.as_ref()).unwrap();
        index.write().unwrap();
    }
    fn commit(&self) {
        let mut index = self.git.index().unwrap();
        let tree = self.git.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("Fe fixture", "fixture@example.invalid").unwrap();
        let parents = self.git.head().ok().map(|h| h.peel_to_commit().unwrap());
        let parents: Vec<_> = parents.iter().collect();
        self.git.commit(Some("HEAD"), &sig, &sig, "Synthetic baseline", &tree, &parents).unwrap();
    }
    fn scm(&self) -> Repository {
        Repository::open(self.dir.path()).unwrap()
    }
}

fn entry<'a>(entries: &'a [StatusEntry], path: &str) -> &'a StatusEntry {
    entries.iter().find(|x| x.path == Path::new(path)).unwrap()
}

#[test]
fn index_worktree_and_untracked_are_distinct_and_read_only() {
    let f = Fixture::new();
    f.write("main.rs", "base\n");
    f.write("other.rs", "delete me\n");
    f.write(".gitignore", "ignored/\n");
    for path in ["main.rs", "other.rs", ".gitignore"] { f.stage(path); }
    f.commit();
    f.write("main.rs", "staged\n");
    f.stage("main.rs");
    f.write("main.rs", "worktree\nextra line\n");
    f.write("new file.rs", "new\n");
    f.write("ignored/key", "dummy");
    fs::remove_file(f.dir.path().join("other.rs")).unwrap();
    let index_path = f.dir.path().join(".git/index");
    let index_before = fs::read(&index_path).unwrap();
    let mtime = fs::metadata(&index_path).unwrap().modified().unwrap();
    let scm = f.scm();
    let status = scm.status().unwrap();
    assert_eq!(status.len(), 3, "{status:?}");
    let both = entry(&status, "main.rs");
    assert_eq!((both.index,both.worktree),(Change::Modified,Change::Modified));
    assert_eq!(both.xy(), ['M','M']);
    assert_eq!(entry(&status, "new file.rs").xy(), ['?','?']);
    assert_eq!(entry(&status, "other.rs").xy(), [' ','D']);
    let staged = scm.diff("main.rs", DiffSide::Staged).unwrap();
    assert!(staged.contains("-base\n+staged\n"), "{staged}");
    assert!(!staged.contains("worktree"));
    let unstaged = scm.diff("main.rs", DiffSide::Unstaged).unwrap();
    assert!(unstaged.contains("-staged\n+worktree\n+extra line\n"), "{unstaged}");
    let untracked = scm.diff("new file.rs", DiffSide::Unstaged).unwrap();
    assert!(untracked.contains("+new\n"), "{untracked}");
    assert!(scm.diff("new file.rs", DiffSide::Staged).unwrap().is_empty());
    assert_eq!(fs::read(&index_path).unwrap(), index_before);
    assert_eq!(fs::metadata(&index_path).unwrap().modified().unwrap(), mtime);
    assert_eq!(fs::read_to_string(f.dir.path().join("main.rs")).unwrap(), "worktree\nextra line\n");
}

#[test]
fn unborn_branch_reports_staged_initial_file_and_later_worktree_version() {
    let f = Fixture::new();
    f.write("new.rs", "first\n");
    f.stage("new.rs");
    f.write("new.rs", "second version\n");
    let scm = f.scm();
    let status = scm.status().unwrap();
    assert_eq!(entry(&status,"new.rs").xy(), ['A','M']);
    let staged = scm.diff("new.rs", DiffSide::Staged).unwrap();
    assert!(staged.contains("+first\n"), "{staged}");
    let unstaged = scm.diff("new.rs", DiffSide::Unstaged).unwrap();
    assert!(unstaged.contains("-first\n+second version\n"), "{unstaged}");
}

// Adapted Code OSS GitStatusParser observable contract (see UPSTREAM-LICENSE.txt):
// multiple untracked filenames remain separate rows. This native implementation
// reads actual repository state rather than parsing TypeScript command streams.
#[test]
fn separate_literal_and_unicode_paths() {
    let f = Fixture::new();
    for name in ["file.txt", "file2.txt", "file3.txt", "q[1].txt", "q1.txt", "日本語.txt", "new\nline.txt"] {
        f.write(name, format!("{name}\n"));
    }
    let scm=f.scm();
    let status=scm.status().unwrap();
    assert_eq!(status.len(),7,"{status:?}");
    for name in ["file.txt", "file2.txt", "file3.txt", "q[1].txt", "q1.txt", "日本語.txt", "new\nline.txt"] {
        assert_eq!(entry(&status,name).xy(),['?','?']);
    }
    let diff=scm.diff("q[1].txt", DiffSide::Unstaged).unwrap();
    assert!(diff.contains("+q[1].txt\n"),"{diff}");
    assert!(!diff.contains("q1.txt"));
}

#[test]
fn refuses_scope_escape_and_non_root() {
    let f=Fixture::new();
    f.write("sub/f", "one");
    let scm=f.scm();
    assert!(matches!(Repository::open(f.dir.path().join("sub")), Err(Error::NotRepository)));
    for name in ["", "../outside", "/tmp/outside", ".git/config", "sub/../f", "sub", "sub/f/x"] {
        assert!(matches!(scm.diff(name,DiffSide::Unstaged), Err(Error::InvalidPath)), "{name}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/tmp", f.dir.path().join("link")).unwrap();
        assert!(matches!(scm.diff("link/outside",DiffSide::Unstaged), Err(Error::InvalidPath)));
    }
}

#[test]
fn never_dispatches_configured_external_diff_and_rejects_active_filter() {
    let f=Fixture::new();
    f.write(".gitattributes","main.txt diff=fixture\n");
    f.write("main.txt","base\n");
    f.stage(".gitattributes");
    f.stage("main.txt");
    f.commit();
    // This command does not exist, so a shell-dispatched diff would fail.
    f.git.config().unwrap().set_str("diff.fixture.command","/nonexistent/fe-fixture-command").unwrap();
    f.git.config().unwrap().set_str("diff.fixture.textconv","/nonexistent/fe-fixture-command").unwrap();
    f.write("main.txt","modified\n");
    let scm=f.scm();
    assert_eq!(entry(&scm.status().unwrap(),"main.txt").xy(),[' ','M']);
    let diff=scm.diff("main.txt",DiffSide::Unstaged).unwrap();
    assert!(diff.contains("-base\n+modified\n"),"{diff}");
    f.git.config().unwrap().set_str("filter.fixture.clean","/nonexistent/fe-fixture-command").unwrap();
    f.write(".gitattributes","main.txt filter=fixture\n");
    assert!(matches!(scm.diff("main.txt",DiffSide::Unstaged),Err(Error::UnsupportedRepository(_))));
    assert!(matches!(scm.status(),Err(Error::UnsupportedRepository(_))));
}

#[test]
fn reports_binary_and_limits_oversized_patch() {
    let f=Fixture::new();
    f.write("data.bin", b"\0\xff\xa0");
    f.stage("data.bin");
    f.commit();
    f.write("data.bin", b"\0\x11\x22\xff");
    let scm=f.scm();
    let diff=scm.diff("data.bin",DiffSide::Unstaged).unwrap();
    assert!(diff.contains("Binary files"),"{diff}");
    // Patch output, not the file size, crosses the limit.
    let large="fixture data repeated deliberately\n".repeat(MAX_PATCH_BYTES/30);
    f.write("large.txt", large);
    assert!(matches!(scm.diff("large.txt",DiffSide::Unstaged),Err(Error::PatchTooLarge)));
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_untracked_path_is_not_lossily_rewritten() {
    use std::os::unix::ffi::OsStrExt;
    let f=Fixture::new();
    let path=Path::new(std::ffi::OsStr::from_bytes(b"raw\xff.txt"));
    f.write(path,b"test\n");
    let scm=f.scm();
    let status=scm.status().unwrap();
    assert!(status.iter().any(|entry|entry.path==path));
    assert!(scm.diff(path, DiffSide::Unstaged).unwrap().contains("+test\n"));
}
