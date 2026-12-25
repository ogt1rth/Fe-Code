//! Mode-specific policy and typed change summaries. No provider path is ever
//! used to read/write/open a file in Fe Code. Absolute or relative reports
//! must be lexically scoped to the exact reviewed canonical root.
use serde_json::Value;
use std::path::{Component,Path};

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum TaskMode{#[default]Ask,Agent}
impl TaskMode{
    pub(crate) fn sandbox(self)->&'static str{match self{Self::Ask=>"read-only",Self::Agent=>"workspace-write"}}
    pub fn title(self)->&'static str{match self{Self::Ask=>"Ask",Self::Agent=>"Agent"}}
    pub(crate) fn policy_args(self)->&'static [&'static str]{
        if self==Self::Agent {
            // These exact config fields are present in the installed Codex
            // 0.169.0's generated SandboxWorkspaceWrite schema. The user's
            // approved working directory is the only requested writable root.
            &["-c","sandbox_workspace_write.writable_roots=[]","-c","sandbox_workspace_write.network_access=false",
              "-c","sandbox_workspace_write.exclude_slash_tmp=true","-c","sandbox_workspace_write.exclude_tmpdir_env_var=true"]
        }else{&[]}
    }
}
fn relative<'a>(root:&Path,path:&'a Path)->Option<&'a Path>{
    let path=if path.is_absolute(){path.strip_prefix(root).ok()?}else{path};
    let mut count=0;
    for component in path.components(){
        if let Component::Normal(part)=component{
            if part.to_str().is_none_or(|s|s.chars().any(char::is_control)){return None;}
            count+=1;
        }else{return None;}
    }
    (count>0).then_some(path)
}
/// One human-readable provider-reported summary. This is not verified disk
/// evidence: the actual worktree changes remain in SCM and the file watcher.
/// A path outside the reviewed scope halts further provider work.
pub(crate) fn file_change_summary(item:&Value,root:&Path)->Result<String,()>{
    let changes=item.get("changes").and_then(Value::as_array).ok_or(())?;
    if changes.len()>64{return Err(());}
    let mut text=String::from("Provider-reported file changes:");
    for change in changes{
        let path=change.get("path").and_then(Value::as_str).filter(|p|!p.is_empty()&&p.len()<=1024).ok_or(())?;
        let path=relative(root,Path::new(path)).ok_or(())?;
        let verb=match change.get("kind").and_then(Value::as_str){Some("add")=>"Added",Some("delete")=>"Deleted",Some("update")=>"Updated",_=>"Changed"};
        text.push_str(&format!("\n{verb} · {}",path.display()));
    }
    if changes.is_empty(){text.push_str("\nNo paths supplied; inspect Source Control.");}
    Ok(text)
}
#[cfg(test)]mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn exact_mode_and_scoped_reports(){
        let root=Path::new("/approved/project");
        assert_eq!(TaskMode::default().sandbox(),"read-only");
        assert_eq!(TaskMode::Agent.sandbox(),"workspace-write");
        assert!(TaskMode::Agent.policy_args().contains(&"sandbox_workspace_write.network_access=false"));
        assert!(TaskMode::Agent.policy_args().contains(&"sandbox_workspace_write.writable_roots=[]"));
        let good=json!({"changes":[{"path":"src/main.rs","kind":"update"},{"path":"/approved/project/新.rs","kind":"add"}]});
        assert_eq!(file_change_summary(&good,root).unwrap(),"Provider-reported file changes:\nUpdated · src/main.rs\nAdded · 新.rs");
        for bad in ["../other","src/../other","/approved/other","/approved/project-2/file","/approved/project","bad\nname"]{
            assert!(file_change_summary(&json!({"changes":[{"path":bad}]}),root).is_err());
        }
    }
}
