#![cfg(unix)]
use fe_buffer::Document;
use fe_lsp::{Diagnostic,Position,Range,PublishDiagnostics};
use fe_problems::*;
use std::path::Path;
fn diagnostic(severity:Option<u32>,message:&str,source:Option<&str>)->Diagnostic{
    Diagnostic{range:Range{start:Position{line:0,character:1},end:Position{line:0,character:3}},severity,source:source.map(str::to_owned),code:None,message:message.into()}
}
fn track(p:&mut Problems,path:&str,version:i32,doc:&Document)->DocumentScope{
    let path=Path::new(path);let uri=p.expected_uri(path).unwrap();p.track(path,&uri,version,doc).unwrap()
}
#[test]
fn uri_scope_rejects_other_files_relative_escapes_and_fragments(){
    let mut p=Problems::new("/workspace".into()).unwrap();
    let d=Document::from("a😀z");
    assert_eq!(p.expected_uri(Path::new("a #é.rs")).unwrap(),"file:///workspace/a%20%23%C3%A9.rs");
    assert_eq!(p.expected_uri(Path::new("../secret")),Err(ProblemError::InvalidPath));
    assert_eq!(p.expected_uri(Path::new("/elsewhere")),Err(ProblemError::InvalidPath));
    assert_eq!(p.track(Path::new("a.rs"),"file:///elsewhere/a.rs",1,&d),Err(ProblemError::UriMismatch));
    assert_eq!(p.track(Path::new("a.rs"),"file:///workspace/a.rs#fragment",1,&d),Err(ProblemError::UriMismatch));
    let scope=track(&mut p,"a.rs",1,&d);
    let update=PublishDiagnostics{uri:"file:///workspace/b.rs".into(),version:Some(1),diagnostics:vec![diagnostic(Some(1),"x",None)]};
    assert_eq!(p.publish_update(&scope,"lsp",&update,&d),Err(ProblemError::UriMismatch));
    let stale=PublishDiagnostics{uri:scope.uri().into(),version:None,diagnostics:update.diagnostics.clone()};
    assert_eq!(p.publish_update(&scope,"lsp",&stale,&d),Err(ProblemError::StaleScope));
    assert_eq!(p.counts().total(),0);
}
#[test]
fn exact_buffer_version_navigation_and_unsent_edits(){
    let mut p=Problems::new("/workspace".into()).unwrap();let mut d=Document::from("a😀z");let scope=track(&mut p,"a.rs",1,&d);
    let update=PublishDiagnostics{uri:scope.uri().into(),version:Some(1),diagnostics:vec![diagnostic(Some(1),"unicode",Some("rust-analyzer"))]};
    p.publish_update(&scope,"lsp",&update,&d).unwrap();
    let row=p.groups(&ProblemsFilter::default(),SortOrder::Severity)[0].problems[0].clone();
    assert_eq!((row.line,row.column),(1,2)); // UTF-16 display, actual byte range 1..5
    assert_eq!(p.navigation(&scope,row.id,Path::new("a.rs"),scope.uri(),&d).unwrap(),1..5);
    assert_eq!(p.navigation(&scope,row.id,Path::new("other.rs"),scope.uri(),&d),Err(ProblemError::UriMismatch));
    let other=Document::from("b😀z");
    assert_eq!(p.navigation(&scope,row.id,Path::new("a.rs"),scope.uri(),&other),Err(ProblemError::DocumentChanged));
    d.replace_bytes(0..1,"b").unwrap();
    assert!(p.invalidate_if_changed(&scope,&d).unwrap());
    assert_eq!(p.counts().total(),0);
    assert_eq!(p.publish_update(&scope,"lsp",&update,&Document::from("a😀z")),Err(ProblemError::DocumentChanged));
    assert!(!p.scope_is_current(&scope,&d));
    let newer=track(&mut p,"a.rs",2,&d);
    assert_eq!(p.close(&scope),Err(ProblemError::StaleScope));
    assert_eq!(p.publish_update(&newer,"lsp",&update,&d),Err(ProblemError::StaleScope));
    let accepted=PublishDiagnostics{version:Some(2),..update};
    p.publish_update(&newer,"lsp",&accepted,&d).unwrap();
    let new=p.groups(&ProblemsFilter::default(),SortOrder::Severity)[0].problems[0].clone();
    assert_ne!(new.id,row.id);
    p.reset().unwrap();
    let fresh=track(&mut p,"a.rs",1,&d);
    assert_ne!(fresh,scope);
    assert_eq!(p.close(&newer),Err(ProblemError::StaleScope));
}
#[test]
fn invalid_update_atomic_and_bounded(){
    let mut p=Problems::new("/workspace".into()).unwrap();let d=Document::from("a😀z");let scope=track(&mut p,"a.rs",1,&d);
    let m=diagnostic(Some(2),"first",None);
    p.publish(&scope,"lsp",std::slice::from_ref(&m),&d).unwrap();
    let mut malformed=m.clone();malformed.range.end.character=2;
    assert_eq!(p.publish(&scope,"lsp",&[malformed],&d),Err(ProblemError::InvalidMarker));
    assert_eq!(p.publish(&scope,"lsp",&vec![m.clone();513],&d),Err(ProblemError::LimitExceeded));
    let big=diagnostic(Some(1),&"x".repeat(32769),None);
    assert_eq!(p.publish(&scope,"lsp",&[big],&d),Err(ProblemError::LimitExceeded));
    assert_eq!(p.counts().warnings,1);
    assert_eq!(p.groups(&ProblemsFilter::default(),SortOrder::Severity)[0].problems[0].message,"first");
}
#[test]
fn real_filter_counts_and_severity_unknown(){
    let mut p=Problems::new("/workspace".into()).unwrap();let d=Document::from("a😀z");let scope=track(&mut p,"src/file.rs",1,&d);
    p.publish(&scope,"lsp",&[diagnostic(Some(1),"Missing item",Some("ts")),diagnostic(Some(2),"Warning",Some("eslint")),diagnostic(None,"Unknown source",None)],&d).unwrap();
    assert_eq!(p.counts(),Counts{errors:1,warnings:1,infos:0,hints:0,unknown:1});
    let f=ProblemsFilter::parse("missing @source:TS",SeverityMask::default()).unwrap();
    let g=p.groups(&f,SortOrder::Severity);assert_eq!(g[0].counts.errors,1);
    let f=ProblemsFilter::parse("!missing",SeverityMask{warnings:false,..Default::default()}).unwrap();
    let g=p.groups(&f,SortOrder::Severity);assert_eq!(g[0].counts.unknown,1);
    let f=ProblemsFilter::parse("src/file",SeverityMask::default()).unwrap();
    assert_eq!(p.groups(&f,SortOrder::Severity)[0].problems.len(),3);
    assert!(ProblemsFilter::parse("@source:\"unfinished",SeverityMask::default()).is_err());
}
#[test]
fn view_revision_updates_only_on_model_change_and_old_store_scope_never_matches(){
    let d=Document::from("a😀z");
    let mut p=Problems::new("/workspace".into()).unwrap();
    let before=p.revision();
    let scope=track(&mut p,"a.rs",1,&d);
    assert_ne!(p.revision(),before);
    let revision=p.revision();
    let same=track(&mut p,"a.rs",1,&d);
    assert_eq!(scope,same);assert_eq!(revision,p.revision());
    let mut other=Problems::new("/workspace".into()).unwrap();
    let other_scope=track(&mut other,"a.rs",1,&d);
    assert_ne!(other_scope,scope);
    assert_eq!(other.close(&scope),Err(ProblemError::StaleScope));
    assert_eq!(p.revision(),revision);
    p.publish(&scope,"lsp",&[diagnostic(Some(1),"x",None)],&d).unwrap();
    assert_ne!(p.revision(),revision);
}

#[test]
fn identical_text_in_replacement_buffer_does_not_inherit_markers() {
    let mut model=Problems::new("/workspace".into()).unwrap();
    let original=Document::from("abc");
    let scope=track(&mut model,"a.rs",1,&original);
    let replacement=Document::from("abc");
    assert!(!model.scope_is_current(&scope,&replacement));
    assert!(model.invalidate_if_changed(&scope,&replacement).unwrap());
    let path=Path::new("a.rs");
    let uri=model.expected_uri(path).unwrap();
    assert_eq!(model.track(path,&uri,1,&replacement),Err(ProblemError::DocumentChanged));
    let fresh=track(&mut model,"a.rs",2,&replacement);
    assert!(model.scope_is_current(&fresh,&replacement));
    assert!(!model.scope_is_current(&fresh,&original));
}
