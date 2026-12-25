//! The exact fast path must emit byte-for-byte equivalent public hit records,
//! preserving disk/snapshot approval, ignore rules, stale hints and hit caps.
#![cfg(unix)]
use fe_buffer::Document;
use fe_workspace::{OpenText,SearchPathFilters,TextSearchOptions,Workspace};
use std::{fs,path::Path,sync::atomic::AtomicBool};

fn put(root:&Path,name:&str,text:&[u8]) {
    let path=root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path,text).unwrap();
}
#[test]
fn exact_fast_path_public_matches_equal_escaped_case_sensitive_line_regex() {
    let dir=tempfile::tempdir().unwrap();
    let root=dir.path();
    let mixed=format!("\r\n🦀针🦀 needle针🦀\r\r\n末针🦀\r{}针🦀 needle\nlast 针🦀",
        "λ".repeat(4095));
    put(root,"src/mixed.txt",mixed.as_bytes());
    put(root,"src/overlap.txt",b"aaaaaa\r\naaaa\r\nC++ C++ ./.\n");
    put(root,"src/dirty.txt","saved needle 针🦀".as_bytes());
    put(root,"src/skipped-copy.txt","saved 针🦀".as_bytes());
    put(root,"src/no-match.txt",&vec![b'x';256*1024]);
    put(root,"src/binary.bin",b"\0needle");
    put(root,"ignored.txt","ignored 针🦀".as_bytes());
    put(root,"src/.gitignore",b"ignored-local.txt\n");
    put(root,"src/ignored-local.txt","ignored 针🦀".as_bytes());
    put(root,".gitignore",b"ignored.txt\n");
    let long="λ".repeat(2048);
    put(root,"src/long-needle.txt",format!("{}{long}{long}\r\n{long}","x".repeat(8190)).as_bytes());
    let ws=Workspace::open(root).unwrap();
    let mut open=OpenText::default();
    let mut dirty=Document::from("old saved");
    dirty.replace_bytes(0..dirty.len_bytes(),"new only\r\n🦀针🦀\r\r\nneedle 针🦀").unwrap();
    let identity=ws.file_stamp("src/dirty.txt").unwrap().file_identity();
    open.capture(&ws,Path::new("src/dirty.txt"),25,Some(identity),&dirty).unwrap();
    // Dirty contents with no verified physical identity suppress disk hits.
    open.capture(&ws,Path::new("src/skipped-copy.txt"),26,None,&dirty).unwrap();
    let options=TextSearchOptions{match_case:true,..Default::default()};
    let regex=TextSearchOptions{regex:true,..options};
    let filters=SearchPathFilters::default();
    let cancel=AtomicBool::new(false);
    for (query,limit) in [("针🦀",2048),("针🦀",1),("needle",2048),("needle",2),("aaa",2048),("C++",2048),(".",2048),("absent123",2048),(long.as_str(),2048)] {
        let literal=ws.search_open_text(query,options,&filters,&open,limit,&cancel).unwrap();
        let reference=ws.search_open_text(&regex::escape(query),regex,&filters,&open,limit,&cancel).unwrap();
        assert_eq!(literal.items,reference.items,"{query:.20} with limit {limit}");
        assert_eq!((literal.truncated,literal.cancelled,literal.skipped),(reference.truncated,reference.cancelled,reference.skipped));
    }
    let hits=ws.search_open_text("针🦀",options,&filters,&open,100,&cancel).unwrap();
    assert_eq!(hits.items.iter().filter(|m|m.path==Path::new("src/dirty.txt")).count(),2);
    assert!(hits.items.iter().filter(|m|m.path==Path::new("src/dirty.txt")).all(|m|m.open.is_some()));
    assert!(hits.items.iter().all(|m|!m.path.to_string_lossy().contains("ignored")&&!m.path.to_string_lossy().contains("skipped-copy")));
    assert_eq!(fs::read_to_string(root.join("src/dirty.txt")).unwrap(),"saved needle 针🦀");
    let cancelled=ws.search_open_text("针🦀",options,&filters,&open,100,&AtomicBool::new(true)).unwrap();
    assert!(cancelled.cancelled&&cancelled.items.is_empty());
}
#[test]
fn exact_fast_path_honors_large_line_preview_and_public_limit_order() {
    let dir=tempfile::tempdir().unwrap();
    let needle="needle";
    let text=format!("{}{}{}\r\n{}","🦀".repeat(2048),needle,needle,needle.repeat(3000));
    put(dir.path(),"a.txt",text.as_bytes());
    put(dir.path(),"b.txt",b"needle");
    let ws=Workspace::open(dir.path()).unwrap();
    let c=AtomicBool::new(false);
    let exact=ws.search_text(needle,2048,&c).unwrap();
    let regex=ws.search_text_with(needle,TextSearchOptions{match_case:true,regex:true,whole_word:false},2048,&c).unwrap();
    assert_eq!(exact.items,regex.items);
    assert!(exact.truncated&&regex.truncated);
    assert_eq!(exact.items.len(),2048);
    assert!(exact.items.iter().all(|m|m.path==Path::new("a.txt")));
    assert_eq!(exact.items[0].column,2049);
    assert_eq!(exact.items[0].line,1);
    assert_eq!(exact.items[1].column,2055);
    assert_eq!(exact.items[2].line,2);
}

#[test]
fn large_parallel_literal_preserves_order_cap_ignored_files_and_dirty_snapshot_records() {
    let dir=tempfile::tempdir().unwrap();
    let root=dir.path();
    // Enough eligible files to cross the production pool's lazy threshold;
    // keep the exact hit cap in the same ordered directory batch.
    put(root,".gitignore",b"group/file-0259.txt\n");
    for i in 0..310{
        let name=format!("group/file-{i:04}.txt");
        let contents=match i{
            252|258=>b"\0needle".as_slice(),
            256=>b"saved needle disk".as_slice(),
            257|259|280=>b"needle".as_slice(),
            _=>b"ordinary text".as_slice(),
        };
        put(root,&name,contents);
    }
    let ws=Workspace::open(root).unwrap();
    let dirty_path=Path::new("group/file-0256.txt");
    let identity=ws.file_stamp(dirty_path).unwrap().file_identity();
    let mut doc=Document::from("saved needle disk");
    doc.replace_bytes(0..doc.len_bytes(),"new\r\n🦀 needle needle\r").unwrap();
    let mut open=OpenText::default();
    open.capture(&ws,dirty_path,42,Some(identity),&doc).unwrap();
    let options=TextSearchOptions{match_case:true,..Default::default()};
    let regex=TextSearchOptions{regex:true,..options};
    let c=AtomicBool::new(false);
    for limit in [1,3,100]{
        let fast=ws.search_open_text("needle",options,&SearchPathFilters::default(),&open,limit,&c).unwrap();
        let serial=ws.search_open_text("needle",regex,&SearchPathFilters::default(),&open,limit,&c).unwrap();
        assert_eq!(fast.items,serial.items);
        assert_eq!((fast.truncated,fast.cancelled,fast.skipped),(serial.truncated,serial.cancelled,serial.skipped));
        if limit==3{
            assert_eq!(fast.skipped,1,"invalid candidate after the accepted prefix is not counted");
            assert!(fast.truncated);
            assert!(fast.items[0].open.is_some()&&fast.items[1].open.is_some());
            assert_eq!(fast.items[2].path,Path::new("group/file-0257.txt"));
        }
        if limit==100{
            assert_eq!(fast.items.len(),4);
            assert_eq!(fast.skipped,2);
            assert!(fast.items.iter().all(|m|m.path!=Path::new("group/file-0259.txt")));
        }
    }
    assert_eq!(fs::read_to_string(root.join(dirty_path)).unwrap(),"saved needle disk");
}
