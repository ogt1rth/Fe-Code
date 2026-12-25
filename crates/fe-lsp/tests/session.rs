#![cfg(feature="fixture-server")]
use fe_buffer::Document;
use fe_lsp::*;
use std::{fs,path::PathBuf,thread,time::{Duration,Instant}};
const URI:&str="file:///synthetic/hello.rs";
fn fixture()->PathBuf{PathBuf::from(env!("CARGO_BIN_EXE_fe-lsp-fixture"))}
// A freshly linked native fixture may still be awaiting a cold OS launch check.
// Exercise the production initialization allowance. The separate watchdog test
// below still explicitly verifies expiry without polling in 150 milliseconds.
fn start()->LocalSession{
    LocalSession::start_with_timeouts(ApprovedServer::from_user_selection(fixture()).unwrap(),
      Timeouts{initialize:Timeouts::default().initialize,request:Duration::from_millis(120),shutdown:Duration::from_secs(2)}).unwrap()
}
fn event(s:&mut LocalSession,mut predicate:impl FnMut(&SessionEvent)->bool)->SessionEvent {
    let start=Instant::now();
    while start.elapsed()<Duration::from_secs(20) {
        if let Some(e)=s.poll() {
            if predicate(&e) {return e;}
            if matches!(e,SessionEvent::Failed(_)|SessionEvent::Closed{..}) {panic!("Unexpected terminal event {e:?}");}
        }
        thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out waiting for event; state={:?}",s.state());
}
fn ready(s:&mut LocalSession){
    let r=event(s,|e|matches!(e,SessionEvent::Ready(_)));
    let SessionEvent::Ready(c)=r else{unreachable!()};
    assert_eq!(c.sync,SyncKind::Incremental);
    assert!(c.hover);
    let denied=event(s,|e|matches!(e,SessionEvent::ServerRequestDenied{..}));
    assert!(matches!(denied,SessionEvent::ServerRequestDenied{method} if method=="workspace/applyEdit"));
}
fn pos(n:u32)->Position{Position{line:0,character:n}}

#[test]
fn native_fixture_handoff_incremental_sync_stale_diagnostics_and_shutdown() {
    let mut s=start();
    ready(&mut s);
    let mut doc=Document::from("abc😀\r\n");
    let v1=s.did_open(URI.to_string(),"rust",&doc).unwrap();
    let e=event(&mut s,|e|matches!(e,SessionEvent::Diagnostics(_)));
    let SessionEvent::Diagnostics(u)=e else{unreachable!()};
    assert_eq!(u.version,Some(v1));
    assert_eq!(s.apply_diagnostics(u,&doc).unwrap(),PublishOutcome::Applied);
    assert_eq!(s.diagnostics(URI).unwrap()[0].message,"opened");

    // Read-only request; fixture returns exact synchronized text.
    let id=s.request(QueryKind::Hover,URI,pos(0),&doc).unwrap();
    let e=event(&mut s,|e|matches!(e,SessionEvent::Response{id:i,..} if *i==id));
    let SessionEvent::Response{outcome,..}=e else{unreachable!()};
    assert_eq!(outcome.unwrap(),QueryReply::Hover(Some(HoverDisplay{contents:"abc😀\r\n".into(),range:None})));
    // A different Document instance at the same buffer revision cannot
    // accidentally claim the old snapshot is current.
    let same_revision_other=Document::from("xyz");
    assert!(s.request(QueryKind::Hover,URI,pos(0),&same_revision_other).is_err());
    doc.replace_bytes(0..3,"xyz").unwrap();
    assert!(s.request(QueryKind::Hover,URI,pos(0),&doc).is_err());
    let v2=s.did_change(URI,&doc).unwrap();
    assert!(v2>v1);
    assert!(s.diagnostics(URI).unwrap().is_empty());
    event(&mut s,|e|matches!(e,SessionEvent::IgnoredDiagnostics(PublishOutcome::IgnoredStaleOrFuture)));
    let e=event(&mut s,|e|matches!(e,SessionEvent::Diagnostics(_)));
    let SessionEvent::Diagnostics(u)=e else{unreachable!()};
    assert_eq!(u.version,Some(v2));
    assert_eq!(s.apply_diagnostics(u,&doc).unwrap(),PublishOutcome::Applied);
    assert_eq!(s.diagnostics(URI).unwrap()[0].message,"changed");
    let id=s.request(QueryKind::Hover,URI,pos(0),&doc).unwrap();
    let e=event(&mut s,|e|matches!(e,SessionEvent::Response{id:i,..} if *i==id));
    let SessionEvent::Response{outcome,..}=e else{unreachable!()};
    assert_eq!(outcome.unwrap(),QueryReply::Hover(Some(HoverDisplay{contents:"xyz😀\r\n".into(),range:None})));
    assert!(s.request(QueryKind::References,URI,pos(99),&doc).is_err());
    s.did_close(URI).unwrap();
    assert!(s.diagnostics(URI).is_none());
    event(&mut s,|e|matches!(e,SessionEvent::IgnoredDiagnostics(PublishOutcome::IgnoredClosed)));
    s.shutdown().unwrap();
    let done=event(&mut s,|e|matches!(e,SessionEvent::Closed{..}));
    assert!(matches!(done,SessionEvent::Closed{success:true}));
    assert_eq!(s.state(),SessionState::Closed);
}
#[test]
fn timed_out_request_does_not_block_another_query_and_child_crash_is_detected() {
    let mut s=start();ready(&mut s);
    let doc=Document::from("abcd");
    s.did_open(URI.into(),"rust",&doc).unwrap();
    event(&mut s,|e|matches!(e,SessionEvent::Diagnostics(_)));
    let id=s.request(QueryKind::Hover,URI,pos(1),&doc).unwrap();
    event(&mut s,|e|matches!(e,SessionEvent::RequestTimedOut{id:i,..} if *i==id));
    let id=s.request(QueryKind::Hover,URI,pos(0),&doc).unwrap();
    event(&mut s,|e|matches!(e,SessionEvent::Response{id:i,..} if *i==id));
    s.request(QueryKind::Hover,URI,pos(2),&doc).unwrap();
    let done=event(&mut s,|e|matches!(e,SessionEvent::Failed(_)));
    assert!(matches!(done,SessionEvent::Failed(_)));
    assert_eq!(s.state(),SessionState::Failed);
    assert!(s.diagnostics(URI).is_none());
}
#[cfg(unix)]
#[test]
fn selection_refuses_scripts_and_revalidates_binary() {
    use std::os::unix::fs::PermissionsExt;
    let root=tempfile::tempdir().unwrap();
    let script=root.path().join("script");
    fs::write(&script,b"#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&script,fs::Permissions::from_mode(0o755)).unwrap();
    assert!(ApprovedServer::from_user_selection(script).is_err());
    assert!(ApprovedServer::from_user_selection("rust-analyzer").is_err());
    if std::path::Path::new("/bin/sh").exists() {assert!(ApprovedServer::from_user_selection("/bin/sh").is_err());}
    let copy=root.path().join("fixture");
    fs::copy(fixture(),&copy).unwrap();
    let approved=ApprovedServer::from_user_selection(&copy).unwrap();
    fs::OpenOptions::new().append(true).open(copy).unwrap().write_all(b"changed").unwrap();
    assert!(LocalSession::start(approved).is_err());
}
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
#[test]
fn initialize_timeout_supervised_even_when_not_polling() {
    let d=tempfile::tempdir().unwrap();
    let binary=d.path().join("fe-lsp-timeout");
    fs::copy(fixture(),&binary).unwrap();
    let mut s=LocalSession::start_with_timeouts(ApprovedServer::from_user_selection(binary).unwrap(),Timeouts{initialize:Duration::from_millis(150),request:Duration::from_secs(1),shutdown:Duration::from_secs(1)}).unwrap();
    thread::sleep(Duration::from_millis(350));
    let done=event(&mut s,|e|matches!(e,SessionEvent::Failed(_)));
    assert!(matches!(done,SessionEvent::Failed(s) if s.contains("timed out")));
    assert_eq!(s.state(),SessionState::Failed);
}

#[test]
fn typed_completion_definition_and_stale_query_controls() {
    let mut s=start();ready(&mut s);
    let mut doc=Document::from("abcd😀");
    let v1=s.did_open(URI.into(),"rust",&doc).unwrap();
    event(&mut s,|e|matches!(e,SessionEvent::Diagnostics(_)));
    let request=s.request(QueryKind::Completion,URI,pos(2),&doc).unwrap();
    let e=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==request));
    let SessionEvent::Response{origin,outcome,..}=e else{unreachable!()};
    assert_eq!(origin.version,v1);
    assert!(s.reply_is_current(&origin,&doc));
    let QueryReply::Completion(c)=outcome.unwrap() else{panic!("completion")};
    assert_eq!(c.items.len(),5);assert_eq!(c.blocked_count,4);
    assert_eq!(c.items[0].documentation.as_deref(),Some("[plain](command:ignored)"));
    let edit=c.items[0].edit.as_ref().unwrap();
    assert_eq!(s.completion_edit(&origin,edit,&doc).unwrap(),(0..2,"abc_value"));
    assert_eq!(doc.to_string(),"abcd😀"); // no application performed
    assert_eq!(c.items[1].blocked,Some(CompletionBlock::Command));
    assert_eq!(c.items[2].blocked,Some(CompletionBlock::Snippet));
    assert_eq!(c.items[3].blocked,Some(CompletionBlock::AdditionalEdits));
    assert_eq!(c.items[4].blocked,Some(CompletionBlock::InvalidRange));
    assert!(c.items[1..].iter().all(|item|item.edit.is_none()));

    let request=s.request(QueryKind::Definition,URI,pos(2),&doc).unwrap();
    let e=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==request));
    let SessionEvent::Response{origin:definition_origin,outcome,..}=e else{unreachable!()};
    let QueryReply::Definition(d)=outcome.unwrap() else{panic!("definition")};
    assert_eq!(d.locations.len(),2);assert_eq!(d.blocked_external,2);assert_eq!(d.invalid_count,1);
    assert_eq!(s.definition_target(&definition_origin,&d.locations[1],&doc).unwrap(),1..2);
    let stale=s.request(QueryKind::Hover,URI,pos(3),&doc).unwrap();
    doc.replace_bytes(0..1,"z").unwrap();
    assert!(!s.reply_is_current(&origin,&doc));
    assert!(s.completion_edit(&origin,edit,&doc).is_err());
    assert!(s.definition_target(&definition_origin,&d.locations[0],&doc).is_err());
    let version=s.did_change(URI,&doc).unwrap();
    let incorrectly_rebound=ReplyOrigin{version,..origin.clone()};
    assert!(s.reply_is_current(&incorrectly_rebound,&doc));
    assert!(s.completion_edit(&incorrectly_rebound,edit,&doc).is_err());
    event(&mut s,|e|matches!(e,SessionEvent::DiscardedResponse{id} if *id==stale));
    s.shutdown().unwrap();
    event(&mut s,|e|matches!(e,SessionEvent::Closed{..}));
}


#[test]
fn approved_navigation_requests_use_same_revision_no_workspace_or_automatic_edits() {
    let mut s=LocalSession::start_with_timeouts(ApprovedServer::from_user_selection(fixture()).unwrap(),
        Timeouts{initialize:Timeouts::default().initialize,request:Duration::from_secs(2),shutdown:Duration::from_secs(2)}).unwrap();
    ready(&mut s);
    let mut doc=Document::from("a😀b");
    assert!(s.request(QueryKind::DocumentSymbol,URI,pos(3),&doc).is_err());
    s.did_open(URI.into(),"rust",&doc).unwrap();
    event(&mut s,|e|matches!(e,SessionEvent::Diagnostics(_)));

    let id=s.request(QueryKind::References,URI,pos(3),&doc).unwrap();
    let SessionEvent::Response{origin:reference,outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id:i,..} if *i==id)) else{panic!("reference reply")};
    let QueryReply::References(refs)=outcome.unwrap() else{panic!("references")};
    assert_eq!(refs.locations.len(),1); assert_eq!(refs.blocked_external,1);
    assert_eq!(s.definition_target(&reference,&refs.locations[0],&doc).unwrap(),0..1);

    let id=s.request(QueryKind::DocumentSymbol,URI,pos(3),&doc).unwrap();
    let SessionEvent::Response{origin,outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id:i,..} if *i==id)) else{panic!("symbol reply")};
    let QueryReply::DocumentSymbols(list)=outcome.unwrap() else{panic!("symbols")};
    assert_eq!(list.items.len(),2);
    let child=&list.items[1];
    assert_eq!((child.name.as_str(),child.depth),("inner",1));
    assert_eq!(s.symbol_target(&origin,child,&doc).unwrap(),1..5);
    assert!(s.symbol_target(&reference,child,&doc).is_err());
    let replacement=Document::from("a😀b");
    assert!(!s.reply_is_current(&origin,&replacement));
    assert!(s.symbol_target(&origin,child,&replacement).is_err());
    let fresh=s.did_change(URI,&replacement).unwrap();
    assert!(fresh>origin.version);
    assert!(s.symbol_target(&origin,child,&replacement).is_err());
    assert!(s.request(QueryKind::DocumentSymbol,URI,pos(3),&doc).is_err());
    doc.replace_bytes(0..1,"z").unwrap();
    assert!(s.symbol_target(&origin,child,&doc).is_err());
    let version=s.did_change(URI,&doc).unwrap();
    assert!(s.symbol_target(&ReplyOrigin{version,..origin},child,&doc).is_err());
    s.shutdown().unwrap();
    event(&mut s,|e|matches!(e,SessionEvent::Closed{..}));
}

#[test]
fn prepared_rename_is_bound_to_session_epoch_and_exact_full_workspace_edit(){
    fn response(s:&mut LocalSession,id:i32)->Result<QueryReply,QueryFailure>{
        match event(s,|e|matches!(e,SessionEvent::Response{id:i,..} if *i==id)){
            SessionEvent::Response{outcome,..}=>outcome,_=>unreachable!()
        }
    }
    let mut a=start();ready(&mut a);let mut b=start();ready(&mut b);
    let mut doc=Document::from("let old=1;\r\nold();\n");
    a.did_open(URI.into(),"rust",&doc).unwrap();b.did_open(URI.into(),"rust",&doc).unwrap();
    let p=Position{line:0,character:4};
    assert!(a.request(QueryKind::Rename,URI,p,&doc).is_err());
    let req=a.request(QueryKind::PrepareRename,URI,p,&doc).unwrap();
    let QueryReply::PreparedRename(Some(name))=response(&mut a,req).unwrap()else{panic!("prepared name")};
    assert_eq!(name.original(),"old");assert!(a.prepared_rename_current(&name,&doc));
    assert!(!b.prepared_rename_current(&name,&doc));assert!(b.request_rename(&name,"fresh",&doc).is_err());
    let x=a.request_rename(&name,"external",&doc).unwrap();assert!(response(&mut a,x).is_err());
    assert_eq!(doc.to_string(),"let old=1;\r\nold();\n");
    let q=a.request_rename(&name,"fresh",&doc).unwrap();
    let QueryReply::Rename(Some(edits))=response(&mut a,q).unwrap()else{panic!("rename plan")};
    assert_eq!(edits.locations().len(),2);let op=a.checked_rename(&edits,&doc).unwrap();
    assert_eq!(op.range,4..15);assert_eq!(op.replacement,"fresh=1;\r\nfresh");assert_eq!(op.caret_after,9);
    assert!(b.checked_rename(&edits,&doc).is_err());
    doc.replace_bytes(0..0," ").unwrap();assert!(doc.undo());
    assert!(!a.prepared_rename_current(&name,&doc));assert!(a.checked_rename(&edits,&doc).is_err());
}

#[test]
fn explicit_code_actions_require_the_exact_accepted_diagnostic_and_whole_doc_edit(){
    let mut s=start();ready(&mut s);let mut d=Document::from("teh\r\nok\n");
    let version=s.did_open(URI.into(),"rust",&d).unwrap();let p=Position{line:0,character:0};
    assert!(s.request(QueryKind::QuickFix,URI,p,&d).is_err());
    let SessionEvent::Diagnostics(update)=event(&mut s,|e|matches!(e,SessionEvent::Diagnostics(_)))else{unreachable!()};
    assert_eq!(s.apply_diagnostics(update.clone(),&d).unwrap(),PublishOutcome::Applied);
    assert!(s.request(QueryKind::QuickFix,URI,Position{line:1,character:0},&d).is_err());
    let req=s.request(QueryKind::QuickFix,URI,p,&d).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==req))else{unreachable!()};
    let QueryReply::QuickFix(actions)=outcome.unwrap()else{panic!("typed quick fixes")};
    assert_eq!(actions.items().len(),4);
    for i in 0..3{assert!(s.checked_quick_fix(&actions,i,&d).is_err());}
    let op=s.checked_quick_fix(&actions,3,&d).unwrap();assert_eq!(op.replacement,"the\r\nok;");
    let same_version=PublishDiagnostics{version:Some(version),..update};
    s.apply_diagnostics(same_version.clone(),&d).unwrap();assert!(!s.quick_fix_current(&actions,&d));
    let late=s.request(QueryKind::QuickFix,URI,p,&d).unwrap();
    s.apply_diagnostics(same_version,&d).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==late))else{unreachable!()};
    assert!(matches!(outcome,Err(QueryFailure::InvalidPayload(_))));
    let q=s.request(QueryKind::QuickFix,URI,p,&d).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==q))else{unreachable!()};
    let QueryReply::QuickFix(fresh)=outcome.unwrap()else{unreachable!()};
    assert!(s.quick_fix_current(&fresh,&d));d.replace_bytes(0..0,"x").unwrap();assert!(d.undo());
    assert!(!s.quick_fix_current(&fresh,&d));assert!(s.request(QueryKind::QuickFix,URI,p,&d).is_err());
}

#[test]
fn format_document_uses_explicit_editor_options_and_epoch_session_bound_whole_preview(){
    let mut s=start();ready(&mut s);let mut other=start();ready(&mut other);
    let mut doc=Document::from("let t=1;\r\nnext();\n");let p=Position{line:1,character:4};
    let opts=FormatOptions{tab_size:3,insert_spaces:false};let wrong=FormatOptions{insert_spaces:true,..opts};
    s.did_open(URI.into(),"rust",&doc).unwrap();other.did_open(URI.into(),"rust",&doc).unwrap();
    assert!(s.request(QueryKind::Format,URI,p,&doc).is_err());
    assert!(s.request_format(URI,p,&doc,FormatOptions{tab_size:0,..opts}).is_err());
    let q=s.request_format(URI,p,&doc,opts).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==q))else{unreachable!()};
    let QueryReply::Format(Some(plan))=outcome.unwrap()else{panic!("complete format")};
    assert_eq!(plan.changes().len(),1);assert_eq!(plan.changes()[0].before(),"=");assert_eq!(plan.changes()[0].after()," = ");
    let op=s.checked_format(&plan,&doc,opts).unwrap();assert_eq!(op.range,5..6);assert_eq!(op.caret_after,16);
    assert!(s.checked_format(&plan,&doc,wrong).is_err());assert!(other.checked_format(&plan,&doc,opts).is_err());
    doc.replace_bytes(0..0," ").unwrap();assert!(doc.undo());assert!(s.checked_format(&plan,&doc,opts).is_err());
}

#[test]
fn declaration_type_definition_and_implementation_are_independent_checked_locations(){
    use NavigationProvider::*;
    let mut s=start();ready(&mut s);let doc=Document::from("invoke\nimplementation\nType😃\ndeclaration\n");
    s.did_open(URI.into(),"rust",&doc).unwrap();
    for (provider,want) in [(Declaration,"declaration"),(TypeDefinition,"😃"),(Implementation,"implementation")]{
        let q=s.request(QueryKind::Navigation(provider),URI,Position{line:0,character:0},&doc).unwrap();
        let SessionEvent::Response{origin,outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==q))else{unreachable!()};
        let QueryReply::Definition(locations)=outcome.unwrap()else{panic!("typed location")};
        let target=locations.unambiguous_location().unwrap();let bytes=s.definition_target(&origin,target,&doc).unwrap();
        assert_eq!(doc.text_in_bytes(bytes).unwrap(),want);
        let wrong=ReplyOrigin{kind:QueryKind::Navigation(if provider==Declaration{Implementation}else{Declaration}),..origin.clone()};
        assert!(s.definition_target(&wrong,target,&doc).is_err());
    }
    let q=s.request(QueryKind::Navigation(Declaration),URI,Position{line:2,character:4},&doc).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut s,|e|matches!(e,SessionEvent::Response{id,..} if *id==q))else{unreachable!()};
    let QueryReply::Definition(xs)=outcome.unwrap()else{unreachable!()};
    assert_eq!((xs.locations.len(),xs.blocked_external),(1,1));assert!(xs.unambiguous_location().is_none());
}

#[test]
fn peek_excerpt_and_location_require_original_receiving_session_and_edit_epoch(){
    let mut a=start();ready(&mut a);let mut b=start();ready(&mut b);let mut d=Document::from("a😀b");
    a.did_open(URI.into(),"rust",&d).unwrap();b.did_open(URI.into(),"rust",&d).unwrap();
    let q=a.request(QueryKind::Definition,URI,pos(0),&d).unwrap();
    let SessionEvent::Response{origin,outcome,..}=event(&mut a,|e|matches!(e,SessionEvent::Response{id,..} if *id==q))else{unreachable!()};
    let QueryReply::Definition(ls)=outcome.unwrap()else{unreachable!()};let loc=ls.unambiguous_location().unwrap();
    let excerpt=a.definition_excerpt(&origin,loc,&d).unwrap();let row=&excerpt.rows[0];assert_eq!(&row.text[row.highlight.clone().unwrap()],"😀");
    assert!(b.definition_excerpt(&origin,loc,&d).is_err());assert!(b.definition_target(&origin,loc,&d).is_err());
    d.replace_bytes(0..0,"t").unwrap();assert!(d.undo());assert!(a.definition_excerpt(&origin,loc,&d).is_err());
    assert!(a.definition_target(&origin,loc,&d).is_err());
}

#[test]
fn compact_reference_pair_preserves_session_epoch_scope_and_real_wire_flag(){
    let mut a=start();ready(&mut a);let mut b=start();ready(&mut b);
    let mut d=Document::from("refs-pair\nalpha\nlet value = 1;\nlet 🦀 = 2;\n");
    a.did_open(URI.into(),"rust",&d).unwrap();b.did_open(URI.into(),"rust",&d).unwrap();
    let first=a.request(QueryKind::References,URI,pos(0),&d).unwrap();
    let SessionEvent::Response{origin,outcome,..}=event(&mut a,|e|matches!(e,SessionEvent::Response{id,..} if *id==first))else{unreachable!()};
    let QueryReply::References(pair)=outcome.unwrap()else{unreachable!()};assert_eq!(pair.locations.len(),2);
    let mut incomplete=pair.clone();incomplete.blocked_external=1;assert!(a.request_reference_uses(&origin,&incomplete,&d).is_err());
    incomplete.blocked_external=0;incomplete.invalid_count=1;assert!(a.request_reference_uses(&origin,&incomplete,&d).is_err());
    let mut duplicate=pair.clone();duplicate.locations[1]=duplicate.locations[0].clone();assert!(a.request_reference_uses(&origin,&duplicate,&d).is_err());
    assert!(b.request_reference_uses(&origin,&pair,&d).is_err());
    let again=a.request(QueryKind::References,URI,pos(0),&d).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut a,|e|matches!(e,SessionEvent::Response{id,..} if *id==again))else{unreachable!()};
    let QueryReply::References(mut splice)=outcome.unwrap()else{unreachable!()};
    splice.locations[0]=pair.locations[0].clone();assert!(a.request_reference_uses(&origin,&splice,&d).is_err(),"matching caret and epoch do not make two different replies one pair");
    let follow=a.request_reference_uses(&origin,&pair,&d).unwrap();
    let SessionEvent::Response{origin:second,outcome,..}=event(&mut a,|e|matches!(e,SessionEvent::Response{id,..} if *id==follow))else{unreachable!()};
    assert_eq!(origin,second);let QueryReply::References(uses)=outcome.unwrap()else{unreachable!()};
    let loc=uses.unambiguous_location().unwrap();assert_eq!(loc.selection(),pair.locations[1].selection());assert_eq!(d.text_in_bytes(a.definition_target(&second,loc,&d).unwrap()).unwrap(),"🦀");
    let mixed_doc=Document::from("refs-mixed\nalpha\nlet value = 1;\nlet 🦀 = 2;\n");
    let mixed_uri="file:///mixed.rs";a.did_open(mixed_uri.into(),"rust",&mixed_doc).unwrap();
    let q=a.request(QueryKind::References,mixed_uri,pos(0),&mixed_doc).unwrap();
    let SessionEvent::Response{origin:mixed_origin,outcome,..}=event(&mut a,|e|matches!(e,SessionEvent::Response{id,..} if *id==q))else{unreachable!()};
    let QueryReply::References(mut mixed)=outcome.unwrap()else{unreachable!()};assert_eq!(mixed.blocked_external,1);mixed.blocked_external=0;
    assert!(a.request_reference_uses(&mixed_origin,&mixed,&mixed_doc).is_err(),"presentation edits cannot authorize a compact query on an incomplete reply");
    d.replace_bytes(0..0,"t").unwrap();assert!(d.undo());assert!(a.request_reference_uses(&origin,&pair,&d).is_err());
}

fn semantic_readout(session:&mut LocalSession, id:i32)->SemanticTokensResponse {
    let deadline=Instant::now()+Duration::from_secs(12);
    loop{
        if let Some(event)=session.poll(){
            assert!(!matches!(event,SessionEvent::Failed(_)|SessionEvent::Closed{..}),"{event:?}");
        }
        if let Some(response)=session.take_semantic_tokens_response(){
            assert_eq!(response.id,id);return response;
        }
        assert!(Instant::now()<deadline,"no full semantic tokens response");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn actual_full_semantic_tokens_are_independent_and_exact_shared_utf16_revision(){
    let mut session=LocalSession::start_with_timeouts(ApprovedServer::from_user_selection(fixture()).unwrap(),
        Timeouts{initialize:Timeouts::default().initialize,request:Duration::from_secs(3),shutdown:Duration::from_secs(3)}).unwrap();
    ready(&mut session);
    assert_eq!(session.semantic_tokens_legend().unwrap().token_type(0),Some("variable"));
    let original="😀 value\r\nnext value\n";
    let mut doc=Document::from(original);
    assert!(session.request_semantic_tokens_full(URI,&doc).is_err());
    let first=session.did_open(URI.into(),"cpp",&doc).unwrap();
    // Concurrent real wire query: semantic full has no caret and does not
    // replace an independent pending hover.
    let hover=session.request(QueryKind::Hover,URI,pos(0),&doc).unwrap();
    let request=session.request_semantic_tokens_full(URI,&doc).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut session,|e|matches!(e,SessionEvent::Response{id,..} if *id==hover)) else{unreachable!()};
    assert!(matches!(outcome.unwrap(),QueryReply::Hover(Some(HoverDisplay{contents,..})) if contents==original));
    let job=semantic_readout(&mut session,request).outcome.unwrap();
    assert!(session.semantic_job_current(&job,URI,&doc));
    let batch=job.decode().unwrap();
    assert_eq!(batch.language_id(),"cpp");
    assert_eq!(batch.all().iter().map(|token|&original[token.bytes.clone()]).collect::<Vec<_>>(),["value","value"]);
    assert_eq!(batch.legend().token_modifiers(batch.all()[0].modifier_bits).collect::<Vec<_>>(),["declaration","readonly"]);
    assert!(session.semantic_tokens_current(&batch,URI,&doc));
    assert!(!session.semantic_tokens_current(&batch,"file:///different.cpp",&doc));
    assert!(!session.semantic_tokens_current(&batch,URI,&Document::from(original)));

    // A newer semantic request on the same exact revision invalidates
    // prior receipts; separately cancelling it cannot cancel ordinary hover.
    let old_job=session.request_semantic_tokens_full(URI,&doc).unwrap();
    let stale=semantic_readout(&mut session,old_job).outcome.unwrap();
    assert!(!session.semantic_tokens_current(&batch,URI,&doc));
    assert!(session.cancel_semantic_tokens().unwrap());
    assert!(!session.semantic_job_current(&stale,URI,&doc));

    doc.replace_bytes(5..10,"name").unwrap();
    assert!(session.request_semantic_tokens_full(URI,&doc).is_err());
    assert!(!session.semantic_tokens_current(&batch,URI,&doc));
    assert!(doc.undo());
    // Same bytes and undo revision do not revive an older epoch; explicit
    // reapproval with unchanged text sends no edit and allows a fresh query.
    assert_eq!(doc.to_string(),original);
    assert!(session.request_semantic_tokens_full(URI,&doc).is_err());
    assert_eq!(session.did_change(URI,&doc).unwrap(),first);
    let refreshed=session.request_semantic_tokens_full(URI,&doc).unwrap();
    let batch=semantic_readout(&mut session,refreshed).outcome.unwrap().decode().unwrap();
    assert!(session.semantic_tokens_current(&batch,URI,&doc));
    let end=doc.len_bytes();
    doc.replace_bytes(0..end,"😀 name\r\nnext name\n").unwrap();
    let second=session.did_change(URI,&doc).unwrap();
    assert!(second>first);
    assert!(!session.semantic_tokens_current(&batch,URI,&doc));
    let q=session.request_semantic_tokens_full(URI,&doc).unwrap();
    let batch=semantic_readout(&mut session,q).outcome.unwrap().decode().unwrap();
    let rewritten=doc.to_string();
    assert_eq!(batch.all().iter().map(|token|&rewritten[token.bytes.clone()]).collect::<Vec<_>>(),["name","name"]);
    assert!(session.semantic_tokens_current(&batch,URI,&doc));
    session.did_close(URI).unwrap();
    assert!(!session.semantic_tokens_current(&batch,URI,&doc));
    let third=session.did_open(URI.into(),"cpp",&doc).unwrap();
    assert!(third>second);
    assert!(!session.semantic_tokens_current(&batch,URI,&doc));
    session.did_close(URI).unwrap();
    session.shutdown().unwrap();
    assert!(matches!(event(&mut session,|e|matches!(e,SessionEvent::Closed{..})),SessionEvent::Closed{success:true}));
}

#[test]
fn actual_semantic_timeout_stale_wire_reply_and_malformed_result_do_not_poison_other_queries(){
    let mut session=start();ready(&mut session);
    let mut doc=Document::from("semantic timeout");
    session.did_open(URI.into(),"cpp",&doc).unwrap();
    let id=session.request_semantic_tokens_full(URI,&doc).unwrap();
    assert!(matches!(semantic_readout(&mut session,id).outcome,Err(SemanticTokensFailure::TimedOut)));
    let end=doc.len_bytes();doc.replace_bytes(0..end,"semantic delay").unwrap();
    session.did_change(URI,&doc).unwrap();
    let old=session.request_semantic_tokens_full(URI,&doc).unwrap();
    let end=doc.len_bytes();doc.replace_bytes(0..end,"semantic invalid").unwrap();
    session.did_change(URI,&doc).unwrap();
    let new=session.request_semantic_tokens_full(URI,&doc).unwrap();
    event(&mut session,|e|matches!(e,SessionEvent::DiscardedResponse{id} if *id==old));
    let job=semantic_readout(&mut session,new).outcome.unwrap();
    assert!(session.semantic_job_current(&job,URI,&doc));
    assert!(matches!(job.decode(),Err(SemanticTokensFailure::UnknownType)));
    let hover=session.request(QueryKind::Hover,URI,pos(0),&doc).unwrap();
    let SessionEvent::Response{outcome,..}=event(&mut session,|e|matches!(e,SessionEvent::Response{id,..} if *id==hover)) else{unreachable!()};
    assert!(matches!(outcome.unwrap(),QueryReply::Hover(Some(_))));
    session.did_close(URI).unwrap();
    session.shutdown().unwrap();
    assert!(matches!(event(&mut session,|e|matches!(e,SessionEvent::Closed{..})),SessionEvent::Closed{success:true}));
}
