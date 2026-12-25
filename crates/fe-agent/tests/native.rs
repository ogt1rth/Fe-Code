#![cfg(all(unix,feature="fixture-agent"))]
use fe_agent::{Kind,ReviewedAsk,Run,Status,TaskMode,verify_workspace};
use std::os::unix::fs::MetadataExt;
use std::{fs,path::PathBuf,time::{Duration,Instant}};
struct Fixture{_tmp:tempfile::TempDir,root:PathBuf,exe:PathBuf}
fn fixture()->Fixture{
    let temp=tempfile::tempdir().unwrap();let root=temp.path().join("workspace space");fs::create_dir(&root).unwrap();let root=fs::canonicalize(root).unwrap();let exe=temp.path().join("codex");
    fs::copy(env!("CARGO_BIN_EXE_fe-agent-fixture"),&exe).unwrap();Fixture{_tmp:temp,root,exe}
}
fn identity(path:&std::path::Path)->(u64,u64){let m=fs::metadata(path).unwrap();(m.dev(),m.ino())}
fn until(job:&Run,pred:impl Fn(&fe_agent::Snapshot)->bool)->fe_agent::Snapshot{
    let deadline=Instant::now()+Duration::from_secs(8);
    loop{let s=job.snapshot();if pred(&s){return s;}assert!(Instant::now()<deadline,"{s:?}");std::thread::sleep(Duration::from_millis(10));}
}
#[test]fn explicit_native_jsonl_stream_and_unicode_prompt_are_real(){
    let f=fixture();let prompt="--flags are text here 🧠\nInspect only";
    let review=ReviewedAsk::review(&f.exe,&f.root,prompt.into()).unwrap();assert_eq!(review.prompt(),prompt);assert_eq!(review.root(),fs::canonicalize(&f.root).unwrap());
    let job=Run::start(review).unwrap();let s=until(&job,|s|!s.status.active());assert_eq!(s.status,Status::Completed);
    assert!(s.entries.iter().any(|e|e.kind==Kind::Answer&&e.text==format!("Fixture received: {prompt}")));
    assert!(s.entries.iter().any(|e|e.kind==Kind::Command&&e.text.starts_with("Completed")));
    assert_eq!(fs::read_dir(&f.root).unwrap().count(),0);
}
#[test]fn reviewed_path_replacement_is_rejected_and_cancel_stops_running_child(){
    let f=fixture();let review=ReviewedAsk::review(&f.exe,&f.root,"hold fixture".into()).unwrap();
    fs::rename(&f.exe,f.exe.with_extension("old")).unwrap();fs::copy(env!("CARGO_BIN_EXE_fe-agent-fixture"),&f.exe).unwrap();
    let job=Run::start(review).unwrap();assert_eq!(until(&job,|s|!s.status.active()).status,Status::Failed);
    let review=ReviewedAsk::review(&f.exe,&f.root,"hold fixture".into()).unwrap();let job=Run::start(review).unwrap();
    let s=until(&job,|s|s.entries.iter().any(|e|e.text.starts_with("pid:")));
    let pid=s.entries.iter().find_map(|e|e.text.strip_prefix("pid:")?.parse::<i32>().ok()).unwrap();
    job.cancel();assert_eq!(until(&job,|s|!s.status.active()).status,Status::Cancelled);
    assert_eq!(nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid),None),Err(nix::errno::Errno::ESRCH),"owned synthetic child must be reaped");
    let job=Run::start(ReviewedAsk::review(&f.exe,&f.root,"hold fixture".into()).unwrap()).unwrap();
    let s=until(&job,|s|s.entries.iter().any(|e|e.text.starts_with("pid:")));
    let pid=s.entries.iter().find_map(|e|e.text.strip_prefix("pid:")?.parse::<i32>().ok()).unwrap();drop(job);
    assert_eq!(nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid),None),Err(nix::errno::Errno::ESRCH),"dropping owner must cancel and reap");
}
#[test]fn unsupported_change_stops_and_oversize_line_is_bounded(){
    let f=fixture();let job=Run::start(ReviewedAsk::review(&f.exe,&f.root,"violate fixture".into()).unwrap()).unwrap();
    let s=until(&job,|s|!s.status.active());assert_eq!(s.status,Status::Failed);assert!(s.entries.iter().any(|e|e.text.contains("file change")));
    let job=Run::start(ReviewedAsk::review(&f.exe,&f.root,"oversize fixture".into()).unwrap()).unwrap();let s=until(&job,|s|!s.status.active());
    assert_eq!(s.status,Status::Completed);assert!(s.omitted);assert!(s.entries.iter().any(|e|e.kind==Kind::Answer));
}

#[test]fn explicit_agent_mode_writes_only_disposable_fixture_and_reports_scoped_changes(){
    let f=fixture();let changed=f.root.join("fixture-change.rs");fs::write(&changed,"original").unwrap();
    let review=ReviewedAsk::review_agent(&f.exe,&f.root,"write fixture".into(),identity(&f.root)).unwrap();
    assert_eq!(review.mode(),TaskMode::Agent);assert_eq!(fs::read_to_string(&changed).unwrap(),"original");
    let job=Run::start(review).unwrap();let s=until(&job,|s|!s.status.active());
    assert_eq!(s.status,Status::Completed);assert_eq!(fs::read_to_string(&changed).unwrap(),"// written by native fixture\n");
    assert!(s.entries.iter().any(|e|e.kind==Kind::Change&&e.text.contains("Updated · fixture-change.rs")));
    let review=ReviewedAsk::review_agent(&f.exe,&f.root,"out-of-scope report fixture".into(),identity(&f.root)).unwrap();
    let job=Run::start(review).unwrap();let s=until(&job,|s|!s.status.active());assert_eq!(s.status,Status::Failed);
    assert!(s.entries.iter().any(|e|e.text.contains("out-of-scope")));
    assert_eq!(fs::read_dir(&f.root).unwrap().count(),1);
}

#[test]fn same_name_root_replacement_before_review_or_send_never_spawns_agent(){
    let f=fixture();let held=identity(&f.root);
    let selected=ReviewedAsk::review_agent(&f.exe,&f.root,"write fixture".into(),held).unwrap();
    let displaced=f.root.with_extension("old");
    fs::rename(&f.root,&displaced).unwrap();fs::create_dir(&f.root).unwrap();
    assert_ne!(identity(&f.root),held);
    assert!(verify_workspace(&f.root,held).is_err());
    assert!(ReviewedAsk::review_agent(&f.exe,&f.root,"write fixture".into(),held).is_err());
    assert!(Run::start(selected).is_err());
    assert_eq!(fs::read_dir(&f.root).unwrap().count(),0);
    assert_eq!(fs::read_dir(&displaced).unwrap().count(),0);
    let alias=f.root.with_extension("alias");
    std::os::unix::fs::symlink(&f.root,&alias).unwrap();
    assert!(verify_workspace(&alias,identity(&f.root)).is_err());
}

#[test]fn active_agent_independently_detects_same_name_root_replacement(){
    let f=fixture();let held=identity(&f.root);
    let reviewed=ReviewedAsk::review_agent(&f.exe,&f.root,"hold fixture".into(),held).unwrap();
    let job=Run::start(reviewed).unwrap();
    let s=until(&job,|s|s.entries.iter().any(|e|e.text.starts_with("pid:")));
    let pid=s.entries.iter().find_map(|e|e.text.strip_prefix("pid:")?.parse::<i32>().ok()).unwrap();
    let displaced=f.root.with_extension("old");
    fs::rename(&f.root,&displaced).unwrap();fs::create_dir(&f.root).unwrap();
    let out=until(&job,|s|!s.status.active());
    assert_eq!(out.status,Status::Failed);
    assert!(out.entries.iter().any(|e|e.text.contains("workspace directory changed")));
    assert_eq!(nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid),None),Err(nix::errno::Errno::ESRCH));
    assert_eq!(fs::read_dir(&f.root).unwrap().count(),0);
    assert_eq!(fs::read_dir(&displaced).unwrap().count(),0);
}

#[test]fn normal_leader_exit_stops_owned_descendant_before_reporting_completion(){
    for (prompt,expected) in [("descendant pipe fixture",Status::Failed),("descendant closed fixture",Status::Completed)] {
        let f=fixture();
        let review=ReviewedAsk::review_agent(&f.exe,&f.root,prompt.into(),identity(&f.root)).unwrap();
        let job=Run::start(review).unwrap();
        let out=until(&job,|s|!s.status.active());
        assert_eq!(out.status,expected);
        assert!(out.entries.iter().any(|e|e.text.contains("synthetic child started")));
        // The harmless descendant would create a marker in its private
        // fixture workspace if it survives the supervisor. No process outside
        // this owned group is inspected or signalled.
        std::thread::sleep(Duration::from_millis(2800));
        assert!(!f.root.join("descendant-late-marker").exists());
    }
}
