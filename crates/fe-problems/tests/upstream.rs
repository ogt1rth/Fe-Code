// Copyright (c) Microsoft Corporation. All rights reserved.
// Licensed under the MIT License. See docs/parity/CODE-OSS-LICENSE.txt.
//
// Adapted regression scenarios from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d:
// src/vs/workbench/contrib/markers/test/browser/markersModel.test.ts
// src/vs/workbench/contrib/markers/test/browser/markersFilterOptions.test.ts
// src/vs/platform/markers/test/common/markerService.test.ts
// Upstream marker UI positions are 1-based; this crate stores zero-based LSP
// ranges and provides checked 1-based display fields.
#![cfg(unix)]
use fe_buffer::Document;
use fe_lsp::{Diagnostic,Position,Range};
use fe_problems::*;
use std::path::{Path,PathBuf};
fn doc()->Document{Document::from("abcdefghijklmnopqrst\n".repeat(24))}
fn marker(severity:u32,l1:u32,c1:u32,l2:u32,c2:u32,message:&str)->Diagnostic {
    Diagnostic{range:Range{start:Position{line:l1-1,character:c1-1},end:Position{line:l2-1,character:c2-1}},severity:Some(severity),code:None,source:Some("eslint".into()),message:message.into()}
}
fn track(p:&mut Problems,path:&str,version:i32,doc:&Document)->DocumentScope{
    let path=Path::new(path);
    let uri=p.expected_uri(path).unwrap();
    p.track(path,&uri,version,doc).unwrap()
}
fn groups(p:&Problems)->Vec<FileGroup>{p.groups(&ProblemsFilter::default(),SortOrder::Severity)}

#[test]
fn source_derived_owner_override_dedupe_and_clear() {
    let mut p=Problems::new("/fixture".into()).unwrap();
    let d=doc();let scope=track(&mut p,"some resource",1,&d);
    let m=marker(1,10,5,11,10,"some message");
    p.publish(&scope,"taskOwner",std::slice::from_ref(&m),&d).unwrap();
    p.publish(&scope,"extensionOwner",std::slice::from_ref(&m),&d).unwrap();
    assert_eq!(p.counts().total(),1);
    let id=groups(&p)[0].problems[0].id;
    let mut different=m.clone();different.message.push('.');
    p.publish(&scope,"taskOwner",&[m.clone(),different],&d).unwrap();
    assert_eq!(p.counts().total(),2);
    let rows=&groups(&p)[0].problems;
    assert_ne!(rows[0].id,rows[1].id);
    assert!(rows.iter().any(|r|r.id==id));
    p.publish(&scope,"taskOwner",&[],&d).unwrap();
    assert_eq!(p.counts().total(),1);
    assert_eq!(groups(&p)[0].problems[0].id,id);
    p.publish(&scope,"extensionOwner",&[],&d).unwrap();
    assert_eq!(p.counts().total(),0);assert!(groups(&p).is_empty());
}
#[test]
fn source_derived_resource_group_severity_then_path_and_reset(){
    let mut p=Problems::new("/fixture".into()).unwrap();
    let d=doc();
    for (i,(path,sev)) in [("a/res1",2),("a/res2",1),("res4",1),("b/res3",1),("c/res2",3)].into_iter().enumerate(){
        let scope=track(&mut p,path,i as i32+1,&d);
        p.publish(&scope,"fixture",&[marker(sev,3,5,4,10,"problem")],&d).unwrap();
    }
    let paths=groups(&p).into_iter().map(|g|g.relative).collect::<Vec<_>>();
    assert_eq!(paths,["a/res2","b/res3","res4","a/res1","c/res2"].map(PathBuf::from));
    let paths=p.groups(&ProblemsFilter::default(),SortOrder::Position).into_iter().map(|g|g.relative).collect::<Vec<_>>();
    assert_eq!(paths,["a/res1","a/res2","b/res3","c/res2","res4"].map(PathBuf::from));
    assert_eq!(p.counts(),Counts{errors:3,warnings:1,infos:1,hints:0,unknown:0});
    p.reset().unwrap();assert!(groups(&p).is_empty());assert_eq!(p.counts().total(),0);
}
#[test]
fn source_derived_marker_order_by_severity_line_and_column(){
    let mut p=Problems::new("/fixture".into()).unwrap();let d=doc();let scope=track(&mut p,"res",1,&d);
    let cases=[
        marker(2,8,1,9,3,"warn"),marker(2,3,5,4,10,"warn"),marker(1,8,1,9,3,"error"),
        marker(4,5,5,6,10,"hint"),marker(3,8,1,8,4,"ab"),marker(1,3,5,4,10,"error"),
        marker(1,5,5,6,10,"error"),marker(3,5,5,6,10,"info"),marker(1,8,1,8,4,"ab"),
        marker(1,10,5,11,10,"error"),marker(1,8,1,8,4,"ba"),marker(4,3,5,4,10,"hint"),
        marker(2,5,5,6,10,"warn"),marker(1,4,5,5,10,"error"),marker(1,8,2,8,4,"error"),
    ];
    p.publish(&scope,"fixture",&cases,&d).unwrap();
    let expected=[5,13,6,8,10,2,14,9,1,12,0,7,4,11,3];
    let rows=&groups(&p)[0].problems;
    assert_eq!(rows.len(),expected.len());
    for (row,i) in rows.iter().zip(expected){
        assert_eq!(row.range,cases[i].range);
        assert_eq!(row.message,cases[i].message);
        assert_eq!(row.line,cases[i].range.start.line+1);
        assert_eq!(row.column,cases[i].range.start.character+1);
    }
}
#[test]
fn source_derived_source_filter_exact_or_excludes_and_quoted(){
    let f=ProblemsFilter::parse("important @source:ESLint @source:\"TypeScript Compiler\" !@source:\"my extension\"",SeverityMask::default()).unwrap();
    assert_eq!(f.text(),"important");
    assert_eq!(f.include_sources(),["eslint","typescript compiler"]);
    assert_eq!(f.exclude_sources(),["my extension"]);
    assert!(f.matches_source(Some("ESLint")));
    assert!(f.matches_source(Some("TypeScript Compiler")));
    assert!(!f.matches_source(Some("eslint-plugin")));
    assert!(!f.matches_source(Some("my extension")));
    assert!(!f.matches_source(None));
    let only_negative=ProblemsFilter::parse("!@source:eslint !@source:ts",SeverityMask::default()).unwrap();
    assert!(only_negative.matches_source(None));
    assert!(!only_negative.matches_source(Some("ESLINT")));
    assert!(only_negative.matches_source(Some("eslint-plugin")));
    let override_filter=ProblemsFilter::parse("@source:ts @source:eslint !@source:ts",SeverityMask::default()).unwrap();
    assert!(!override_filter.matches_source(Some("ts")));
    assert!(override_filter.matches_source(Some("eslint")));
}
