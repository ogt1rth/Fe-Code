#![cfg(any(target_os="macos",target_os="linux"))]
//! No user extension, profile scan, package install or automatic node lookup.
//! The ignored integration gates require an explicitly chosen Node executable
//! in FE_CODE_TEST_NODE and execute only these self-authored temporary fixtures.
use fe_extensions::{Registry,host::{Completion,HostError,HostSession,RuntimeReview,Stage}};
use serde_json::json;
use std::{collections::BTreeSet,fs,path::{Path,PathBuf},os::unix::fs::PermissionsExt,time::{Duration,Instant}};

fn package(dir:&Path,source:&str,commands:&[(&str,&str)])->Registry{
    let manifest=dir.join("package.json");
    fs::write(&manifest,serde_json::to_vec(&json!({"publisher":"fixture","name":"hello","version":"1.0.0",
        "engines":{"vscode":"*"},"main":"entry.cjs",
        "contributes":{"commands":commands.iter().map(|(id,title)|json!({"command":id,"title":title})).collect::<Vec<_>>()}})).unwrap()).unwrap();
    fs::write(dir.join("entry.cjs"),source).unwrap();
    Registry::load(&[manifest]).unwrap()
}
fn reserved()->BTreeSet<String>{BTreeSet::from(["workbench.action.files.save".into()])}
fn fake_native(path:&Path){
    // Header fixture for review tests only. Never spawn this file.
    fs::write(path,[0xcf,0xfa,0xed,0xfe,1,2,3,4]).unwrap();
    fs::set_permissions(path,fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn review_binds_exact_manifest_entry_executable_and_confirmation(){
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path().canonicalize().unwrap();
    let extension=root.join("extension");fs::create_dir(&extension).unwrap();
    let executable=root.join("never-run-native");fake_native(&executable);
    let registry=package(&extension,"exports.activate=()=>{};",&[("fixture.hello","Hello")]);
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).unwrap();
    assert_eq!(review.summary().entry_path,extension.join("entry.cjs"));
    assert_eq!(review.summary().entry_sha256.len(),64);
    let shown=review.summary().clone();
    assert!(matches!(review.confirm(&shown,false),Err(HostError::NotApproved)));
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).unwrap();
    let mut wrong=review.summary().clone();
    wrong.commands.clear();
    assert!(matches!(review.confirm(&wrong,true),Err(HostError::NotApproved)));
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).unwrap();
    let shown=review.summary().clone();
    fs::write(extension.join("entry.cjs"),"exports.activate=()=>{throw Error('changed')};").unwrap();
    assert!(matches!(review.confirm(&shown,true),Err(HostError::NotApproved)));
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).unwrap();
    let shown=review.summary().clone();
    fs::write(&executable,[0xcf,0xfa,0xed,0xfe,4,3,2,1]).unwrap();
    assert!(matches!(review.confirm(&shown,true),Err(HostError::NotApproved)));
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).unwrap();
    let shown=review.summary().clone();
    let mut manifest:serde_json::Value=serde_json::from_slice(&fs::read(extension.join("package.json")).unwrap()).unwrap();
    manifest["unrelated"]=json!("changed bytes");
    fs::write(extension.join("package.json"),serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(matches!(review.confirm(&shown,true),Err(HostError::NotApproved)));
}

#[test]
fn review_refuses_symlink_entry_native_collision_and_script_runtime(){
    let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
    let extension=root.join("extension");fs::create_dir(&extension).unwrap();
    let executable=root.join("native");fake_native(&executable);
    let collision=package(&extension,"exports.activate=()=>{};",&[("workbench.action.files.save","Never")]);
    assert!(RuntimeReview::inspect_selected(&collision,"fixture.hello",&executable,&reserved()).is_err());
    let registry=package(&extension,"exports.activate=()=>{};",&[("fixture.hello","Hello")]);
    let script=root.join("script");fs::write(&script,b"#!/bin/sh\nexit 0").unwrap();
    fs::set_permissions(&script,fs::Permissions::from_mode(0o700)).unwrap();
    assert!(RuntimeReview::inspect_selected(&registry,"fixture.hello",&script,&reserved()).is_err());
    let outside=root.join("outside.cjs");fs::write(&outside,"exports.activate=()=>{};").unwrap();
    fs::remove_file(extension.join("entry.cjs")).unwrap();
    std::os::unix::fs::symlink(outside,extension.join("entry.cjs")).unwrap();
    assert!(RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).is_err());
}

#[test]
fn reviewed_manifest_rejects_directional_title_without_launching_selected_runtime(){
    let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
    let extension=root.join("extension");fs::create_dir(&extension).unwrap();
    let executable=root.join("never-launch");fake_native(&executable);
    let invalid=package(&extension,"throw Error('must not run');",&[("fixture.hello","Hello\u{202e}Native")]);
    assert!(RuntimeReview::inspect_selected(&invalid,"fixture.hello",&executable,&reserved()).is_err());
    let valid=package(&extension,"throw Error('must not run');",&[("fixture.hello","مرحبا שלום")]);
    assert_eq!(RuntimeReview::inspect_selected(&valid,"fixture.hello",&executable,&reserved()).unwrap().summary().commands[0].title,"مرحبا שלום");
}

fn fixture_node()->PathBuf {
    let path=PathBuf::from(std::env::var_os("FE_CODE_TEST_NODE").expect("Set FE_CODE_TEST_NODE to explicitly chosen local Node binary"));
    assert!(path.is_absolute());path
}

#[test]
#[ignore="requires explicitly chosen local Node executable via FE_CODE_TEST_NODE; synthetic fixture only"]
fn real_commonjs_activation_command_and_subscription_disposal(){
    let node=fixture_node();
    let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
    let registry=package(&root,r#"
        const vscode=require('vscode');
        exports.activate=function(context){
            context.subscriptions.push(vscode.commands.registerCommand('fixture.hello',async()=>{
                await vscode.window.showInformationMessage('Hello from reviewed fixture');
                return 7;
            }));
            context.subscriptions.push(vscode.commands.registerCommand('fixture.spoof',async()=>{
                await vscode.window.showInformationMessage('notice\u202espoof');
            }));
            context.subscriptions.push(new vscode.Disposable(()=>{vscode.window.showInformationMessage('disposed fixture');}));
        };
        exports.deactivate=async()=>{await vscode.window.showInformationMessage('deactivated fixture');};
    "#,&[("fixture.hello","Hello"),("fixture.spoof","Literal guard")]);
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&node,&reserved()).unwrap();
    let shown=review.summary().clone();
    let approved=review.confirm(&shown,true).unwrap();
    let (mut host,activation)=HostSession::start(approved,&reserved()).unwrap();
    assert_eq!(activation,Completion::Activated{messages:vec![]});
    assert_eq!(host.stage(),Stage::Active);
    assert_eq!(host.registered()[0].id,"fixture.hello");
    host.poll().unwrap();
    assert!(matches!(host.execute("workbench.action.files.save"),Err(HostError::NotApproved)));
    assert_eq!(host.execute("fixture.hello").unwrap(),Completion::Executed{value:json!(7),messages:vec!["Hello from reviewed fixture".into()]});
    assert_eq!(host.execute("fixture.spoof").unwrap(),Completion::CommandFailed{error:"Expected bounded literal string".into(),messages:vec![]});
    assert_eq!(host.stage(),Stage::Active);
    assert_eq!(host.stop().unwrap(),Completion::Deactivated{disposed:3,messages:vec!["deactivated fixture".into(),"disposed fixture".into()]});
}

#[test]
#[ignore="requires explicitly chosen local Node executable via FE_CODE_TEST_NODE; synthetic fixture only"]
fn real_hung_command_revokes_session_and_refuses_late_invocation(){
    let node=fixture_node();
    let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
    let registry=package(&root,r#"
        const vscode=require('vscode');
        exports.activate=(ctx)=>ctx.subscriptions.push(vscode.commands.registerCommand('fixture.hang',()=>new Promise(()=>{})));
    "#,&[("fixture.hang","Hang")]);
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&node,&reserved()).unwrap();
    let shown=review.summary().clone();
    let (mut host,_)=HostSession::start(review.confirm(&shown,true).unwrap(),&reserved()).unwrap();
    let start=Instant::now();
    assert!(matches!(host.execute("fixture.hang"),Err(HostError::TimedOut)));
    assert!(start.elapsed()<Duration::from_secs(8));
    assert_eq!(host.stage(),Stage::Faulted);
    assert!(host.registered().is_empty());
    assert!(host.execute("fixture.hang").is_err());
}

#[test]
fn canceled_review_and_approved_start_do_not_spawn_any_program(){
    use fe_extensions::host::HostCancel;
    let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
    let extension=root.join("extension");fs::create_dir(&extension).unwrap();
    let executable=root.join("never-launch");fake_native(&executable);
    let registry=package(&extension,"exports.activate=()=>{};",&[("fixture.hello","Hello")]);
    let cancel=HostCancel::default();
    cancel.cancel();
    assert!(matches!(RuntimeReview::inspect_selected_cancelable(&registry,"fixture.hello",&executable,&reserved(),&cancel),Err(HostError::Canceled)));
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).unwrap();
    let shown=review.summary().clone();
    assert!(matches!(review.confirm_cancelable(&shown,true,&cancel),Err(HostError::Canceled)));
    let review=RuntimeReview::inspect_selected(&registry,"fixture.hello",&executable,&reserved()).unwrap();
    let shown=review.summary().clone();
    let approved=review.confirm(&shown,true).unwrap();
    // A synthetic native header is not an executable. If the canceled path
    // attempts spawn it returns a different error, so this checks the gate.
    assert!(matches!(HostSession::start_cancelable(approved,&reserved(),cancel),Err(HostError::Canceled)));
}

#[test]
#[ignore="requires explicitly chosen local Node executable via FE_CODE_TEST_NODE; synthetic fixture only"]
fn real_pending_command_abort_immediately_revokes_the_owned_host(){
    use fe_extensions::host::HostCancel;
    let node=fixture_node();
    let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
    let registry=package(&root,r#"
        const vscode=require('vscode');
        exports.activate=(ctx)=>ctx.subscriptions.push(vscode.commands.registerCommand('fixture.hang',()=>new Promise(()=>{})));
    "#,&[("fixture.hang","Hang")]);
    let cancel=HostCancel::default();
    let review=RuntimeReview::inspect_selected_cancelable(&registry,"fixture.hello",&node,&reserved(),&cancel).unwrap();
    let shown=review.summary().clone();
    let approved=review.confirm_cancelable(&shown,true,&cancel).unwrap();
    let (mut host,_)=HostSession::start_cancelable(approved,&reserved(),cancel.clone()).unwrap();
    let start=Instant::now();
    let revoker=std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(150));cancel.cancel();
    });
    assert!(matches!(host.execute("fixture.hang"),Err(HostError::Canceled)));
    revoker.join().unwrap();
    assert!(start.elapsed()<Duration::from_secs(2));
    assert_eq!(host.stage(),Stage::Faulted);
    assert!(host.registered().is_empty());
}
