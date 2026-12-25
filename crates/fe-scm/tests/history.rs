use fe_scm::{Repository, HISTORY_PAGE_SIZE};
use git2::{Oid, Signature};

struct Fixture {
    tmp: tempfile::TempDir,
    git: git2::Repository,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let git = git2::Repository::init(tmp.path()).unwrap();
        Self { tmp, git }
    }
    fn commit(&self, message: &str, parents: &[Oid], head: bool) -> Oid {
        self.commit_files(message, parents, head, &[])
    }
    fn commit_files(&self, message: &str, parents: &[Oid], head: bool, files: &[(&str, &[u8])]) -> Oid {
        let mut builder = self.git.treebuilder(None).unwrap();
        for (name, content) in files {
            builder.insert(*name, self.git.blob(content).unwrap(), 0o100644).unwrap();
        }
        let tree = self.git.find_tree(builder.write().unwrap()).unwrap();
        let sig = Signature::now("Fixture", "test@example.invalid").unwrap();
        let parents: Vec<_> = parents.iter().map(|&id| self.git.find_commit(id).unwrap()).collect();
        let refs: Vec<_> = parents.iter().collect();
        self.git.commit(head.then_some("HEAD"), &sig, &sig, message, &tree, &refs).unwrap()
    }
    fn scm(&self) -> Repository { Repository::open(self.tmp.path()).unwrap() }
}
#[test]
fn pages_are_immutable_across_head_changes_detached_supported_no_git_writes() {
    let f = Fixture::new();
    let scm = f.scm();
    let empty = scm.history(None).unwrap();
    assert!(empty.start.is_none() && empty.older.is_none() && empty.entries.is_empty());
    let mut ids = Vec::new();
    for i in 0..HISTORY_PAGE_SIZE + 2 {
        let parents: Vec<_> = ids.last().copied().into_iter().collect();
        ids.push(f.commit(&format!("change {i}\n\nbody"), &parents, true));
    }
    let page = scm.history(None).unwrap();
    assert_eq!(page.entries.len(), HISTORY_PAGE_SIZE);
    assert_eq!(page.entries[0].id, ids.last().unwrap().to_string());
    let _new = f.commit("new tip", &[*ids.last().unwrap()], true);
    let next = scm.history(page.older.as_ref()).unwrap();
    assert_eq!(next.entries.len(), 2);
    assert_eq!(next.entries[0].id, ids[1].to_string());
    assert_eq!(next.entries[1].id, ids[0].to_string());
    assert!(next.older.is_none());
    assert_eq!(scm.history(page.start.as_ref()).unwrap(), page);
    assert_eq!(scm.history(None).unwrap().entries[0].subject, "new tip");
    assert!(Fixture::new().scm().history(page.older.as_ref()).is_err());
    f.git.set_head_detached(ids[1]).unwrap();
    let index = f.tmp.path().join(".git/index");
    let before = std::fs::read(&index).ok();
    assert_eq!(scm.history(None).unwrap().entries.len(), 2);
    assert_eq!(std::fs::read(&index).ok(), before);
    assert_eq!(f.git.head().unwrap().target(), Some(ids[1]));
    assert!(!f.tmp.path().join(".git/index.lock").exists());
}
#[test]
fn merge_follows_only_first_parent_and_commit_labels_are_bounded_plain_text() {
    let f = Fixture::new();
    let base = f.commit("base", &[], true);
    let ours = f.commit("ours", &[base], true);
    let theirs = f.commit("side", &[base], false);
    let msg = format!("merged\u{202e} subject\n\n{}", "🚀".repeat(3000));
    f.commit(&msg, &[ours,theirs], true);
    let entries = f.scm().history(None).unwrap().entries;
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].parent_count, 2);
    assert_eq!(entries[1].id, ours.to_string());
    assert_eq!(entries[2].id, base.to_string());
    assert!(!entries[0].subject.contains('\u{202e}'));
    assert_eq!(entries[0].message.chars().count(), 2049);
    assert!(entries[0].message.ends_with('…'));
    assert_eq!(entries[0].author, "Fixture");
}

#[test]
fn over_budget_commit_fails_explicitly_without_changing_head_or_index() {
    let f = Fixture::new();
    let tip = f.commit(&"x".repeat(1024 * 1024 + 1), &[], true);
    let before = std::fs::read(f.tmp.path().join(".git/index")).ok();
    assert!(matches!(f.scm().history(None), Err(fe_scm::Error::UnsupportedRepository(_))));
    assert_eq!(f.git.head().unwrap().target(), Some(tip));
    assert_eq!(std::fs::read(f.tmp.path().join(".git/index")).ok(), before);
}


#[test]
fn commit_diff_reads_only_the_selected_tree_and_first_parent_not_local_changes() {
    let f = Fixture::new();
    let base = f.commit_files("base", &[], true, &[("song.txt", b"baseline\n")]);
    let ours = f.commit_files("ours", &[base], true, &[("song.txt", b"our stage\n")]);
    let theirs = f.commit_files("side", &[base], false, &[("song.txt", b"side stage\n")]);
    let merged = f.commit_files("merge", &[ours, theirs], true, &[("song.txt", b"merged\n")]);
    let path = f.tmp.path().join("song.txt");
    std::fs::write(&path, "indexed change\n").unwrap();
    let mut index = f.git.index().unwrap();
    index.add_path(std::path::Path::new("song.txt")).unwrap();
    index.write().unwrap();
    std::fs::write(&path, "uncommitted change\n").unwrap();
    let index_path = f.tmp.path().join(".git/index");
    let before = std::fs::read(&index_path).unwrap();
    let scm = f.scm();
    let initial = scm.history_patch(&base.to_string()).unwrap();
    assert!(initial.contains("+baseline\n"), "{initial}");
    let patch = scm.history_patch(&merged.to_string()).unwrap();
    assert!(patch.contains("-our stage\n+merged\n"), "{patch}");
    for excluded in ["side stage", "indexed change", "uncommitted change"] {
        assert!(!patch.contains(excluded));
    }
    assert_eq!(std::fs::read(&index_path).unwrap(), before);
    assert_eq!(std::fs::read(&path).unwrap(), b"uncommitted change\n");
    assert_eq!(f.git.head().unwrap().target(), Some(merged));
    for invalid in ["HEAD", "HEAD~1", "deadbeef", &theirs.to_string()[..8]] {
        assert!(scm.history_patch(invalid).is_err());
    }
}

#[test]
fn history_diff_preserves_binary_markers_and_refuses_oversize_text() {
    let f = Fixture::new();
    let binary = f.commit_files("binary", &[], true, &[("file.bin", b"\0\xfe")]);
    assert!(f.scm().history_patch(&binary.to_string()).unwrap().contains("Binary files"));
    let text = "line for commit patch limit\n".repeat(90_000);
    let huge = f.commit_files("many lines", &[binary], true, &[("lines.txt", text.as_bytes())]);
    assert!(matches!(f.scm().history_patch(&huge.to_string()), Err(fe_scm::Error::PatchTooLarge)));
}
