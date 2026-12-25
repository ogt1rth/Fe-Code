//! Real on-disk Git index stages, created exclusively in an empty fixture.
use fe_scm::{Change, Conflict, DiffSide, Repository, MAX_PATCH_BYTES};
use git2::{IndexEntry, IndexTime};
use std::{fs, path::Path};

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
    fn stages(&self, name: &str, stages: [Option<&[u8]>; 3]) {
        let mut index = self.git.index().unwrap();
        for (i, bytes) in stages.into_iter().enumerate() {
            let Some(bytes) = bytes else { continue };
            let entry = IndexEntry {
                ctime: IndexTime::new(0, 0), mtime: IndexTime::new(0, 0),
                dev: 0, ino: 0, mode: 0o100644, uid: 0, gid: 0,
                file_size: bytes.len().try_into().unwrap(),
                id: self.git.blob(bytes).unwrap(),
                flags: ((i as u16 + 1) << 12) | (name.len() as u16),
                flags_extended: 0, path: name.as_bytes().to_vec(),
            };
            index.add(&entry).unwrap();
        }
        index.write().unwrap();
        fs::write(self.tmp.path().join(name), b"unresolved worktree text\n").unwrap();
    }
    fn scm(&self) -> Repository { Repository::open(self.tmp.path()).unwrap() }
}
#[test]
fn all_seven_porcelain_conflict_states_are_read_only_and_show_correct_sides() {
    use Conflict::*;
    let f = Fixture::new();
    let cases = [
        ("dd", [true,false,false], BothDeleted, ['D','D']),
        ("au", [false,true,false], AddedByUs, ['A','U']),
        ("ud", [true,true,false], DeletedByThem, ['U','D']),
        ("ua", [false,false,true], AddedByThem, ['U','A']),
        ("du", [true,false,true], DeletedByUs, ['D','U']),
        ("aa", [false,true,true], BothAdded, ['A','A']),
        ("uu", [true,true,true], BothModified, ['U','U']),
    ];
    let contents = ["base snapshot\n", "our snapshot\n", "their snapshot\n"];
    for (path, present, _, _) in cases {
        f.stages(path, std::array::from_fn(|i| present[i].then_some(contents[i].as_bytes())));
    }
    let index_path = f.tmp.path().join(".git/index");
    let before = fs::read(&index_path).unwrap();
    let scm = f.scm();
    let rows = scm.status().unwrap();
    assert_eq!(rows.len(), cases.len());
    for (path, present, kind, xy) in cases {
        let row = rows.iter().find(|row| row.path == Path::new(path)).unwrap();
        assert_eq!((row.index, row.worktree), (Change::Unmerged, Change::Unmerged));
        assert_eq!(row.conflict, Some(kind));
        assert_eq!(row.xy(), xy);
        let preview = scm.diff(path, DiffSide::Conflict).unwrap();
        assert!(preview.contains(kind.label()));
        assert!(!preview.contains("unresolved worktree"));
        assert_eq!(preview.matches("[Absent]").count(), present.iter().filter(|&&p| !p).count());
        for (idx, text) in contents.iter().enumerate() {
            assert_eq!(preview.contains(text), present[idx], "{path}: {preview}");
        }
        assert_eq!(fs::read(f.tmp.path().join(path)).unwrap(), b"unresolved worktree text\n");
    }
    assert_eq!(fs::read(&index_path).unwrap(), before);
    assert!(!f.tmp.path().join(".git/index.lock").exists());
}

#[test]
fn binary_and_overbudget_stages_are_summarized_independently() {
    let f = Fixture::new();
    let oversized = vec![b'x'; MAX_PATCH_BYTES/4 + 1];
    f.stages("data.txt", [Some(&oversized), Some(b"\0\xff\0"), Some(b"readable incoming")]);
    let preview = f.scm().diff("data.txt",DiffSide::Conflict).unwrap();
    assert!(preview.contains("too large to preview"));
    assert!(preview.contains("[Binary content]"));
    assert!(preview.contains("readable incoming\n"));
    assert!(preview.len() < 512);
    assert!(f.scm().diff("not-a-conflict", DiffSide::Conflict).is_err());
}

#[test]
fn exact_three_way_regions_preserve_nonconflicting_bytes_and_allow_sequential_choices(){
    let f=Fixture::new();
    let middle="common 1\ncommon 2\ncommon 3\ncommon 4\ncommon 5\ncommon 6\ncommon 7\n";
    let base=format!("start\nbase A\n{middle}base B\nend\n");
    let current=format!("start\ncurrent A\n{middle}current B\nend\n");
    let incoming=format!("start\nincoming A\n{middle}incoming B\nend\n");
    f.stages("merge.txt",[Some(base.as_bytes()),Some(current.as_bytes()),Some(incoming.as_bytes())]);
    let path=f.tmp.path().join("merge.txt");
    let mut working=format!("start\n<<<<<<< HEAD\ncurrent A\n=======\nincoming A\n>>>>>>> branch\n{middle}<<<<<<< ours\ncurrent B\n||||||| base\nbase B\n=======\nincoming B\n>>>>>>> theirs\nend\n");
    fs::write(&path,&working).unwrap();
    let index=fs::read(f.tmp.path().join(".git/index")).unwrap();
    let scm=f.scm();
    let snapshot=scm.conflict_snapshot("merge.txt").unwrap();
    assert_eq!(snapshot.kind,Conflict::BothModified);
    assert_eq!(snapshot.current.as_ref().unwrap().text.as_deref(),Some(current.as_str()));
    assert_eq!(snapshot.base.as_ref().unwrap().text.as_deref(),Some(base.as_str()));
    assert_eq!(snapshot.incoming.as_ref().unwrap().text.as_deref(),Some(incoming.as_str()));
    let plan=snapshot.plan.as_ref().expect("ordinary UTF-8 three-way conflict");
    assert_eq!(plan.regions().len(),2);
    assert!(plan.review(&working.replace("common 4\n","manual outside edit\n"),0,fe_scm::Choice::Both).is_none());
    assert!(plan.review(&working.replace("base B\n","wrong base\n"),1,fe_scm::Choice::Incoming).is_none());
    assert!(plan.review(&working.replace("current A\n","wrong side\n"),0,fe_scm::Choice::Both).is_none());
    let first=plan.review(&working,0,fe_scm::Choice::Both).unwrap();
    assert_eq!(first.replacement,"current A\nincoming A\n");
    assert_eq!(&working[first.range.clone()],first.expected);
    working.replace_range(first.range,&first.replacement);
    assert!(plan.review(&working,0,fe_scm::Choice::Incoming).is_none());
    let second=plan.review(&working,1,fe_scm::Choice::Incoming).unwrap();
    working.replace_range(second.range,&second.replacement);
    assert_eq!(working,format!("start\ncurrent A\nincoming A\n{middle}incoming B\nend\n"));
    // Pure review never mutates the actual working file or index.
    assert!(fs::read_to_string(&path).unwrap().contains("<<<<<<<"));
    assert_eq!(fs::read(f.tmp.path().join(".git/index")).unwrap(),index);
    assert!(!f.tmp.path().join(".git/index.lock").exists());
    assert!(snapshot.same_stages(&scm.conflict_snapshot("merge.txt").unwrap()));
    f.stages("merge.txt",[Some(base.as_bytes()),Some(current.as_bytes()),Some(b"new incoming\n")]);
    assert!(!snapshot.same_stages(&scm.conflict_snapshot("merge.txt").unwrap()));
}
#[test]
fn absent_binary_or_literal_preexisting_marker_stages_are_read_only(){
    let f=Fixture::new();
    for (path,stages) in [
        ("absent",[None,Some(b"ours\n".as_slice()),Some(b"theirs\n".as_slice())]),
        ("binary",[Some(b"\0".as_slice()),Some(b"ours\n".as_slice()),Some(b"theirs\n".as_slice())]),
        ("literal",[Some(b"base\n".as_slice()),Some(b"<<<<<<< literal\n".as_slice()),Some(b"theirs\n".as_slice())]),
        ("noeol",[Some(b"base".as_slice()),Some(b"ours".as_slice()),Some(b"theirs".as_slice())]),
    ]{
        f.stages(path,stages);
        assert!(f.scm().conflict_snapshot(path).unwrap().plan.is_none());
    }
}
