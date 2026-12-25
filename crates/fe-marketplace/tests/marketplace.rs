use fe_marketplace::*;
use std::{collections::VecDeque,io::Write,sync::Mutex,fs};
use flate2::{write::DeflateEncoder,Compression};
use url::Url;
use sha2::{Digest,Sha256};

struct File<'a>{name:&'a str,data:&'a[u8],mode:u32,deflate:bool,descriptor:bool}
fn file<'a>(name:&'a str,data:&'a[u8])->File<'a>{File{name,data,mode:0o100644,deflate:false,descriptor:false}}
fn u16(out:&mut Vec<u8>,n:u16){out.extend_from_slice(&n.to_le_bytes());}
fn u32(out:&mut Vec<u8>,n:u32){out.extend_from_slice(&n.to_le_bytes());}
fn archive(files:&[File<'_>])->Vec<u8>{
    let mut body=Vec::new();let mut central=Vec::new();
    for f in files{
        let offset=body.len() as u32;
        let crc=crc32fast::hash(f.data);
        let compressed=if f.deflate{let mut e=DeflateEncoder::new(Vec::new(),Compression::fast());
            e.write_all(f.data).unwrap();e.finish().unwrap()}else{f.data.to_vec()};
        let flags=0x800|if f.descriptor{8}else{0};
        let method=if f.deflate{8}else{0};
        body.extend_from_slice(b"PK\x03\x04");
        for n in [20,flags,method,0,0]{u16(&mut body,n);}
        for n in if f.descriptor{[0,0,0]}else{[crc,compressed.len() as u32,f.data.len() as u32]}{u32(&mut body,n);}
        u16(&mut body,f.name.len() as u16);u16(&mut body,0);
        body.extend_from_slice(f.name.as_bytes());body.extend_from_slice(&compressed);
        if f.descriptor{body.extend_from_slice(b"PK\x07\x08");for n in [crc,compressed.len() as u32,f.data.len() as u32]{u32(&mut body,n);}}
        central.extend_from_slice(b"PK\x01\x02");
        for n in [0x314,20,flags,method,0,0]{u16(&mut central,n);}
        for n in [crc,compressed.len() as u32,f.data.len() as u32]{u32(&mut central,n);}
        for n in [f.name.len() as u16,0,0,0,0]{u16(&mut central,n);}
        u32(&mut central,(f.mode<<16)|if f.name.ends_with('/') {0x10}else{0});
        u32(&mut central,offset);central.extend_from_slice(f.name.as_bytes());
    }
    let start=body.len();body.extend_from_slice(&central);
    body.extend_from_slice(b"PK\x05\x06");for n in [0,0,files.len() as u16,files.len() as u16]{u16(&mut body,n);}
    u32(&mut body,central.len() as u32);u32(&mut body,start as u32);u16(&mut body,0);body
}
const MANIFEST:&[u8]=br#"{"publisher":"Publisher","name":"sample","version":"1.2.3","license":"MIT","main":"out/main.js"}"#;
const SCRIPT:&[u8]=b"throw new Error('fixture must remain inert');";
fn good()->Vec<u8>{
    archive(&[
        file("[Content_Types].xml",b"<x/>"),file("extension/package.json",MANIFEST),
        file("extension/LICENSE",b"Fixture license text\n"),
        File{name:"extension/empty/",data:b"",mode:0o040755,deflate:false,descriptor:false},
        File{name:"extension/out/main.js",data:SCRIPT,mode:0o100755,deflate:true,descriptor:true}
    ])
}
fn local_review(bytes:&[u8])->Result<ReviewedVsix,Error>{
    let t=tempfile::tempdir().unwrap();let p=t.path().join("package.vsix");
    fs::write(&p,bytes).unwrap();review_local(&p)
}

#[test]
fn explicit_install_publishes_only_reviewed_extension_files_inert_and_never_overwrites(){
    let bytes=good();let reviewed=local_review(&bytes).unwrap();
    let s=reviewed.summary();
    assert_eq!(s.id.display(),"publisher.sample");assert_eq!(s.version,"1.2.3");
    assert_eq!(s.license.as_deref(),Some("MIT"));assert_eq!(s.license_text.as_deref(),Some("Fixture license text\n"));
    assert_eq!(s.sha256,format!("{:x}",Sha256::digest(&bytes)));assert_eq!(s.files,3);
    assert!(!s.registry_checksum_verified);
    let t=tempfile::tempdir().unwrap();
    let store=Store::at_existing_directory(t.path()).unwrap();
    let destination=store.destination(&reviewed);
    assert!(!destination.exists());
    assert!(matches!(install(&store,&reviewed,false),Err(Error::ConfirmationRequired)));
    assert_eq!(fs::read_dir(t.path()).unwrap().count(),0);
    let installed=install(&store,&reviewed,true).unwrap();
    assert_eq!(installed.root,destination);
    assert_eq!(fs::read(&installed.manifest).unwrap(),MANIFEST);
    assert_eq!(fs::read(installed.root.join("out/main.js")).unwrap(),SCRIPT);
    assert!(!installed.root.join("[Content_Types].xml").exists());
    assert!(installed.root.join("empty").is_dir());
    #[cfg(unix)]{
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(installed.root.join("out/main.js")).unwrap().permissions().mode()&0o777,0o600);
    }
    let before=fs::read(&installed.manifest).unwrap();
    assert!(matches!(install(&store,&reviewed,true),Err(Error::Exists)));
    assert_eq!(fs::read(&installed.manifest).unwrap(),before);
    assert_eq!(fs::read_dir(t.path()).unwrap().count(),1);
}
#[test]
fn explicit_managed_inventory_survives_reopen_with_receipt_or_unknown_legacy_provenance(){
    let t=tempfile::tempdir().unwrap();
    let store=Store::at_existing_directory(t.path()).unwrap();
    let cancel=Cancellation::default();
    assert_eq!(list_installed(&store,&cancel).unwrap(),ManagedInventory::default());
    let reviewed=local_review(&good()).unwrap();
    let installed=install(&store,&reviewed,true).unwrap();
    // Fresh Store models a later app session, not an in-memory receipt.
    let store=Store::at_existing_directory(t.path()).unwrap();
    let entries=list_installed(&store,&cancel).unwrap();
    assert_eq!(entries.rejected,0);
    let entry=&entries.entries[0];
    assert_eq!(entry.id,reviewed.summary().id);
    assert_eq!(entry.version,"1.2.3");
    assert_eq!(entry.installed,installed);
    assert_eq!(entry.license.as_deref(),Some("MIT"));
    let receipt=entry.provenance.as_ref().unwrap();
    assert_eq!(receipt.source,InstalledSource::LocalVsix);
    assert_eq!(receipt.sha256,reviewed.summary().sha256);
    assert!(!receipt.registry_checksum_verified_at_install);
    let raw=fs::read_to_string(installed.root.join(".fe-install-receipt.json")).unwrap();
    assert!(!raw.contains("Local VSIX:"));
    assert!(!raw.contains("/package.vsix"));
    let legacy=t.path().join("publisher.legacy-9.8.7");
    fs::create_dir(&legacy).unwrap();
    fs::write(legacy.join("package.json"),br#"{"publisher":"Publisher","name":"legacy","version":"9.8.7"}"#).unwrap();
    let entries=list_installed(&store,&cancel).unwrap();
    assert_eq!(entries.entries.len(),2);
    assert!(entries.entries.iter().find(|e|e.id.name()=="legacy").unwrap().provenance.is_none());
    assert_eq!(entries.rejected,0);
    assert_eq!(fs::read(installed.root.join("out/main.js")).unwrap(),SCRIPT);
    assert!(!legacy.join(".fe-install-receipt.json").exists());
    let stopped=Cancellation::default();stopped.cancel();
    assert!(matches!(list_installed(&store,&stopped),Err(Error::Cancelled)));
}
#[cfg(unix)]
#[test]
fn inventory_rejects_wrong_identity_malformed_receipts_symlinks_and_skips_private_stage(){
    use std::os::unix::fs::symlink;
    let t=tempfile::tempdir().unwrap();
    let outside=tempfile::tempdir().unwrap();
    let store=Store::at_existing_directory(t.path()).unwrap();
    let reviewed=local_review(&good()).unwrap();
    let installed=install(&store,&reviewed,true).unwrap();
    let raw=fs::read(installed.root.join(".fe-install-receipt.json")).unwrap();
    fs::write(outside.path().join("sentinel"),b"untouched").unwrap();
    symlink(outside.path(),t.path().join("publisher.external-1.0.0")).unwrap();
    let linked=t.path().join("publisher.linked-1.0.0");
    fs::create_dir(&linked).unwrap();
    symlink(outside.path().join("sentinel"),linked.join("package.json")).unwrap();
    let wrong=t.path().join("publisher.wrong-1.0.0");fs::create_dir(&wrong).unwrap();
    fs::write(wrong.join("package.json"),MANIFEST).unwrap();
    let bad=t.path().join("publisher.bad-1.0.0");fs::create_dir(&bad).unwrap();
    fs::write(bad.join("package.json"),br#"{"publisher":"publisher","name":"bad","version":"1.0.0"}"#).unwrap();
    fs::write(bad.join(".fe-install-receipt.json"),b"malformed receipt").unwrap();
    let linked_receipt=t.path().join("publisher.receipt-1.0.0");fs::create_dir(&linked_receipt).unwrap();
    fs::write(linked_receipt.join("package.json"),br#"{"publisher":"publisher","name":"receipt","version":"1.0.0"}"#).unwrap();
    symlink(outside.path().join("sentinel"),linked_receipt.join(".fe-install-receipt.json")).unwrap();
    let private=t.path().join(".fe-install-abcdef0123456789abcdef0123456789");
    fs::create_dir(&private).unwrap();
    fs::write(private.join("some-private-file"),b"do not read or remove").unwrap();
    let results=list_installed(&store,&Cancellation::default()).unwrap();
    assert_eq!(results.entries.len(),1);
    assert_eq!(results.entries[0].installed,installed);
    assert_eq!(results.rejected,5);
    assert_eq!(fs::read(outside.path().join("sentinel")).unwrap(),b"untouched");
    assert_eq!(fs::read(private.join("some-private-file")).unwrap(),b"do not read or remove");
    assert_eq!(fs::read(installed.root.join(".fe-install-receipt.json")).unwrap(),raw);
    fs::write(&installed.manifest,br#"{"publisher":"Publisher","name":"sample","version":"1.2.3","license":"GPL-3.0"}"#).unwrap();
    let results=list_installed(&store,&Cancellation::default()).unwrap();
    assert_eq!(results.rejected,6);
    assert!(results.entries.is_empty());
}
#[test]
fn reviewed_exact_removal_moves_whole_package_to_retained_backup_and_allows_fresh_install(){
    let temp=tempfile::tempdir().unwrap();
    let store=Store::at_existing_directory(temp.path()).unwrap();
    let vsix=local_review(&good()).unwrap();
    let installed=install(&store,&vsix,true).unwrap();
    fs::write(installed.root.join("user-kept.txt"),b"never delete unknown data").unwrap();
    let receipt=fs::read(installed.root.join(".fe-install-receipt.json")).unwrap();
    let inventory=list_installed(&store,&Cancellation::default()).unwrap();
    let entry=&inventory.entries[0];
    let review=review_removal(&store,entry,&Cancellation::default()).unwrap();
    assert_eq!(review.summary().original,installed.root);
    assert_eq!(review.summary().id,entry.id);
    assert_eq!(review.summary().version,entry.version);
    assert_eq!(review.summary().sha256,vsix.summary().sha256);
    assert_eq!(review.summary().backup.parent(),Some(store.location()));
    assert!(!review.summary().backup.exists());
    assert!(matches!(remove_reviewed(&store,&review,false),Err(Error::RemovalConfirmationRequired)));
    assert!(installed.root.exists());
    assert_eq!(fs::read(&installed.manifest).unwrap(),MANIFEST);
    let removed=remove_reviewed(&store,&review,true).unwrap();
    assert_eq!(removed.original,review.summary().original);
    assert_eq!(removed.backup,review.summary().backup);
    assert!(!removed.original.exists());
    assert_eq!(fs::read(removed.backup.join("package.json")).unwrap(),MANIFEST);
    assert_eq!(fs::read(removed.backup.join("out/main.js")).unwrap(),SCRIPT);
    assert_eq!(fs::read(removed.backup.join("user-kept.txt")).unwrap(),b"never delete unknown data");
    assert_eq!(fs::read(removed.backup.join(".fe-install-receipt.json")).unwrap(),receipt);
    assert_eq!(list_installed(&store,&Cancellation::default()).unwrap(),ManagedInventory::default());
    assert!(remove_reviewed(&store,&review,true).is_err());
    let fresh=install(&store,&vsix,true).unwrap();
    assert_eq!(fresh.root,removed.original);
    assert_eq!(fs::read(removed.backup.join("user-kept.txt")).unwrap(),b"never delete unknown data");
    assert_eq!(list_installed(&store,&Cancellation::default()).unwrap().entries.len(),1);
}
#[cfg(unix)]
#[test]
fn removal_refuses_changed_metadata_physical_replacement_backup_and_busy_store(){
    use rustix::fs::{flock,FlockOperation};
    let t=tempfile::tempdir().unwrap();
    let store=Store::at_existing_directory(t.path()).unwrap();
    let installed=install(&store,&local_review(&good()).unwrap(),true).unwrap();
    let c=Cancellation::default();
    let entry=list_installed(&store,&c).unwrap().entries.remove(0);
    let review=review_removal(&store,&entry,&c).unwrap();
    let receipt=fs::read(installed.root.join(".fe-install-receipt.json")).unwrap();
    let mut changed:serde_json::Value=serde_json::from_slice(&receipt).unwrap();
    changed["sha256"]=serde_json::Value::String("0".repeat(64));
    fs::write(installed.root.join(".fe-install-receipt.json"),serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(remove_reviewed(&store,&review,true).is_err());
    assert!(installed.root.exists());
    assert!(!review.summary().backup.exists());
    fs::write(installed.root.join(".fe-install-receipt.json"),&receipt).unwrap();
    fs::create_dir(&review.summary().backup).unwrap();
    fs::write(review.summary().backup.join("occupied"),b"keep existing").unwrap();
    assert!(remove_reviewed(&store,&review,true).is_err());
    assert_eq!(fs::read(review.summary().backup.join("occupied")).unwrap(),b"keep existing");
    assert!(installed.root.exists());
    // Fresh review names another random backup; while another process-like
    // descriptor owns the same store lock, both inventory and removal fail.
    let review=review_removal(&store,&entry,&c).unwrap();
    let fd=fs::File::open(store.location()).unwrap();
    flock(&fd,FlockOperation::NonBlockingLockExclusive).unwrap();
    assert!(matches!(remove_reviewed(&store,&review,true),Err(Error::StoreBusy)));
    assert!(matches!(list_installed(&store,&c),Err(Error::StoreBusy)));
    drop(fd);
    // Move the genuine fixture aside and replace it by a distinct physical
    // directory with the exact same valid manifest and receipt.
    let prior=t.path().join("original-kept");
    fs::rename(&installed.root,&prior).unwrap();
    fs::create_dir(&installed.root).unwrap();
    fs::write(&installed.manifest,MANIFEST).unwrap();
    fs::write(installed.root.join(".fe-install-receipt.json"),&receipt).unwrap();
    fs::write(installed.root.join("new-data"),b"unreviewed directory").unwrap();
    assert!(remove_reviewed(&store,&review,true).is_err());
    assert_eq!(fs::read(installed.root.join("new-data")).unwrap(),b"unreviewed directory");
    assert_eq!(fs::read(prior.join("out/main.js")).unwrap(),SCRIPT);
    assert!(!review.summary().backup.exists());
}
#[test]
fn removal_requires_recorded_receipt_and_exact_current_entry(){
    let t=tempfile::tempdir().unwrap();
    let store=Store::at_existing_directory(t.path()).unwrap();
    let legacy=t.path().join("publisher.sample-1.2.3");
    fs::create_dir(&legacy).unwrap();
    fs::write(legacy.join("package.json"),MANIFEST).unwrap();
    let c=Cancellation::default();
    let entry=list_installed(&store,&c).unwrap().entries.remove(0);
    assert!(entry.provenance.is_none());
    assert!(review_removal(&store,&entry,&c).is_err());
    assert_eq!(fs::read(legacy.join("package.json")).unwrap(),MANIFEST);
    let other=tempfile::tempdir().unwrap();
    let other_store=Store::at_existing_directory(other.path()).unwrap();
    let installed=install(&other_store,&local_review(&good()).unwrap(),true).unwrap();
    let entry=list_installed(&other_store,&c).unwrap().entries.remove(0);
    assert!(review_removal(&store,&entry,&c).is_err());
    let stopped=Cancellation::default();stopped.cancel();
    assert!(matches!(review_removal(&other_store,&entry,&stopped),Err(Error::Cancelled)));
    assert!(installed.root.exists());
}
#[test]
fn package_cannot_own_installation_receipt_even_via_case_or_normalized_alias(){
    for name in [
        "extension/.fe-install-receipt.json","extension/.FE-INSTALL-RECEIPT.JSON",
        "extension/．fe-install-receipt.json","extension/.fe-install-receipt.json/child",
    ]{
        let bytes=archive(&[file("extension/package.json",MANIFEST),file(name,b"fake receipt")]);
        assert!(local_review(&bytes).is_err(),"{name}");
    }
}
#[test]
fn path_traversal_symlinks_case_normalization_duplicates_and_special_modes_rejected(){
    for name in ["../escape","extension/../../escape","/absolute","extension/a\\b","extension/CON.txt",
        "extension/dir./x","extension/a/../b","extension/a//b","extension/./b","extension/．．/b","extension/／a"]{
        let bytes=archive(&[file("extension/package.json",MANIFEST),file(name,b"x")]);
        assert!(local_review(&bytes).is_err(),"{name}");
    }
    for pair in [("extension/Case.js","extension/case.js"),("extension/caf\u{e9}","extension/cafe\u{301}"),
        ("extension/Dir/a","extension/dir/b"),("extension/café/a","extension/café/b"),
        ("extension/a","extension/a/b"),("extension/x","extension/x")]{
        let bytes=archive(&[file("extension/package.json",MANIFEST),file(pair.0,b"x"),file(pair.1,b"y")]);
        assert!(local_review(&bytes).is_err(),"{pair:?}");
    }
    for mode in [0o120777,0o010644,0o020644,0o060644]{
        let bytes=archive(&[file("extension/package.json",MANIFEST),File{name:"extension/link",data:b"../../outside",mode,deflate:false,descriptor:false}]);
        assert!(local_review(&bytes).is_err(),"mode {mode:o}");
    }
}
#[test]
fn malformed_zip_central_local_crc_size_encryption_and_trailing_bytes_rejected(){
    let bytes=good();
    let firstcentral=bytes.windows(4).position(|w|w==b"PK\x01\x02").unwrap();
    for offset in [6usize,14,18,22,30,firstcentral+16,firstcentral+42]{
        let mut broken=bytes.clone();broken[offset]^=1;
        assert!(local_review(&broken).is_err(),"offset {offset}");
    }
    let mut special=bytes.clone();special[firstcentral+41]^=0x20;
    assert!(local_review(&special).is_err());
    let mut broken=bytes.clone();broken.push(0);
    assert!(local_review(&broken).is_err());
    let mut broken=bytes.clone();broken[4]=45;
    assert!(local_review(&broken).is_err());
}
#[cfg(unix)]
#[test]
fn symlink_store_or_destination_or_local_package_never_followed(){
    use std::os::unix::fs::symlink;
    let t=tempfile::tempdir().unwrap();
    let outside=tempfile::tempdir().unwrap();
    let link=t.path().join("storage-link");
    symlink(outside.path(),&link).unwrap();
    assert!(Store::at_existing_directory(&link).is_err());
    let store=Store::at_existing_directory(t.path()).unwrap();
    let reviewed=local_review(&good()).unwrap();
    let dest=store.destination(&reviewed);
    symlink(outside.path(),&dest).unwrap();
    assert!(matches!(install(&store,&reviewed,true),Err(Error::Exists)));
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(),0);
    let path=outside.path().join("package.vsix");fs::write(&path,good()).unwrap();
    symlink(&path,t.path().join("local.vsix")).unwrap();
    assert!(review_local(&t.path().join("local.vsix")).is_err());
}
struct Mock{
    replies:Mutex<VecDeque<(String,Response)>>,
    requests:Mutex<Vec<String>>,
}
impl Mock{
    fn new(replies:Vec<(String,Response)>)->Self{Self{replies:Mutex::new(replies.into()),requests:Mutex::new(Vec::new())}}
}
impl Transport for Mock{
    fn get(&self,url:&Url,_limit:usize,cancel:&Cancellation)->Result<Response,Error>{
        assert!(!cancel.is_cancelled());
        self.requests.lock().unwrap().push(url.to_string());
        let (expected,response)=self.replies.lock().unwrap().pop_front().expect("unexpected external request");
        assert_eq!(url.as_str(),expected);Ok(response)
    }
}
fn ok(body:Vec<u8>)->Response{Response{status:200,location:None,body}}
fn redirect(to:&str)->Response{Response{status:302,location:Some(to.into()),body:Vec::new()}}
const SEARCH:&str="https://open-vsx.org/api/-/search?query=rust+code&targetPlatform=universal&size=20&offset=0";
const DETAIL:&str="https://open-vsx.org/api/publisher/sample/universal/1.2.3";
const DOWNLOAD:&str="https://open-vsx.org/api/publisher/sample/1.2.3/file/publisher.sample-1.2.3.vsix";
const CDN:&str="https://openvsx.eclipsecontent.org/publisher/sample/1.2.3/publisher.sample-1.2.3.vsix";
const SHA:&str="https://open-vsx.org/api/publisher/sample/1.2.3/file/publisher.sample-1.2.3.sha256";
fn details(url:&str,platform:&str,license:&str)->Vec<u8>{
    serde_json::to_vec(&serde_json::json!({"namespace":"publisher","name":"sample","version":"1.2.3","targetPlatform":platform,
        "displayName":"Example","description":"Fixture description","license":license,"verified":true,
        "files":{"download":url,"sha256":SHA}})).unwrap()
}
#[test]
fn exact_public_search_release_cdn_download_and_advertised_checksum_are_verified(){
    let data=good();let digest=format!("{:x}",Sha256::digest(&data));
    let search=serde_json::to_vec(&serde_json::json!({"extensions":[{"namespace":"publisher","name":"sample",
        "version":"1.2.3","displayName":"Sample","description":"Text","verified":true,"downloadCount":42}],
        "offset":0,"totalSize":1})).unwrap();
    let registry=Registry::new(Mock::new(vec![(SEARCH.into(),ok(search)),(DETAIL.into(),ok(details(DOWNLOAD,"universal","MIT"))),
        (SHA.into(),ok(digest.clone().into_bytes())),(DOWNLOAD.into(),redirect(CDN)),(CDN.into(),ok(data))]));
    let c=Cancellation::default();
    let results=registry.search("rust code",0,&c).unwrap();assert_eq!(results.total,1);
    let entry=&results.entries[0];assert_eq!(entry.id.display(),"publisher.sample");assert!(entry.verified);
    let release=registry.release(&entry.id,&entry.version,&c).unwrap();
    let review=registry.review_download(&release,&c).unwrap();
    assert_eq!(review.summary().sha256,digest);assert!(review.summary().registry_checksum_verified);
    assert_eq!(review.summary().license.as_deref(),Some("MIT"));
    let folder=tempfile::tempdir().unwrap();
    let store=Store::at_existing_directory(folder.path()).unwrap();
    install(&store,&review,true).unwrap();
    let listed=list_installed(&store,&c).unwrap();
    let receipt=listed.entries[0].provenance.as_ref().unwrap();
    assert_eq!(receipt.source,InstalledSource::OpenVsx);
    assert_eq!(receipt.sha256,digest);
    assert!(receipt.registry_checksum_verified_at_install);
}
#[test]
fn registry_wrong_origin_platform_version_digest_and_redirect_denied(){
    let id=ExtensionId::new("publisher","sample").unwrap();let c=Cancellation::default();
    for (url,platform) in [
        ("https://evil.invalid/a.vsix","universal"),
        (DOWNLOAD,"linux-x64"),
        ("https://open-vsx.org/api/publisher/sample/1.2.4/file/publisher.sample-1.2.4.vsix","universal"),
        ("https://open-vsx.org.evil.invalid/api/publisher/sample/1.2.3/file/publisher.sample-1.2.3.vsix","universal"),
    ]{
        let registry=Registry::new(Mock::new(vec![(DETAIL.into(),ok(details(url,platform,"MIT")))]));
        assert!(registry.release(&id,"1.2.3",&c).is_err());
    }
    let data=good();let hash=format!("{:x}",Sha256::digest(&data));
    for location in ["https://evil.invalid/stolen","https://openvsx.eclipsecontent.org/other/sample/1.2.3/publisher.sample-1.2.3.vsix"]{
        let registry=Registry::new(Mock::new(vec![(DETAIL.into(),ok(details(DOWNLOAD,"universal","MIT"))),
            (SHA.into(),ok(hash.clone().into_bytes())),(DOWNLOAD.into(),redirect(location))]));
        let release=registry.release(&id,"1.2.3",&c).unwrap();
        assert!(registry.review_download(&release,&c).is_err());
    }
    let registry=Registry::new(Mock::new(vec![(DETAIL.into(),ok(details(DOWNLOAD,"universal","MIT"))),
        (SHA.into(),ok("0".repeat(64).into_bytes())),(DOWNLOAD.into(),ok(data))]));
    let release=registry.release(&id,"1.2.3",&c).unwrap();
    assert!(matches!(registry.review_download(&release,&c),Err(Error::ChecksumMismatch)));
}
#[test]
fn cancellation_and_manifest_identity_license_mismatch_are_not_installable(){
    let c=Cancellation::default();c.cancel();
    let registry=Registry::new(Mock::new(vec![]));
    assert!(matches!(registry.search("",0,&c),Err(Error::Cancelled)));
    let id=ExtensionId::new("publisher","sample").unwrap();let c=Cancellation::default();
    let data=archive(&[file("extension/package.json",br#"{"publisher":"publisher","name":"sample","version":"1.2.3","license":"Apache-2.0"}"#)]);
    let hash=format!("{:x}",Sha256::digest(&data));
    let registry=Registry::new(Mock::new(vec![(DETAIL.into(),ok(details(DOWNLOAD,"universal","MIT"))),
        (SHA.into(),ok(hash.into_bytes())),(DOWNLOAD.into(),ok(data))]));
    let release=registry.release(&id,"1.2.3",&c).unwrap();
    assert!(registry.review_download(&release,&c).is_err());
    let invalid=archive(&[file("extension/package.json",br#"{"publisher":"publisher","publisher":"evil","name":"sample","version":"1.2.3"}"#)]);
    assert!(local_review(&invalid).is_err());
}

/// Opt-in live metadata smoke only; never run during offline workspace test.
/// Downloads no extension package and writes no user's files.
#[test]
#[ignore="explicit live Open VSX public metadata only"]
fn live_public_metadata_search_and_exact_release(){
    let browse=search("",0).expect("public Open VSX default universal browse");
    assert!(!browse.entries.is_empty());
    assert!(browse.total>=browse.entries.len() as u64);
    assert_eq!(browse.offset,0);
    let page=search("rust",0).expect("public Open VSX search");
    let entry=page.entries.first().expect("at least one Rust extension result");
    let detail=release(&entry.id,&entry.version).expect("exact universal release metadata");
    assert_eq!(detail.id,entry.id);
    assert_eq!(detail.version,entry.version);
}

const README:&str="https://open-vsx.org/api/publisher/sample/1.2.3/file/README.md";
const README_CDN:&str="https://openvsx.eclipsecontent.org/publisher/sample/1.2.3/README.md";
const CHANGELOG:&str="https://open-vsx.org/api/publisher/sample/universal/1.2.3/file/docs/CHANGELOG.md";
const ICON:&str="https://open-vsx.org/api/publisher/sample/1.2.3/file/icon.png";
fn asset_details(readme:Option<&str>,changelog:Option<&str>,icon:Option<&str>)->Vec<u8>{
    serde_json::to_vec(&serde_json::json!({"namespace":"publisher","name":"sample","version":"1.2.3","targetPlatform":"universal",
        "displayName":"Fixture","description":"Synthetic extension metadata","license":"MIT","verified":true,
        "files":{"download":DOWNLOAD,"readme":readme,"changelog":changelog,"icon":icon}})).unwrap()
}
fn fixture_icon()->Vec<u8>{
    let mut out=std::io::Cursor::new(Vec::new());
    let rgba=image::RgbaImage::from_pixel(4,3,image::Rgba([18,96,140,255]));
    image::DynamicImage::ImageRgba8(rgba).write_to(&mut out,image::ImageFormat::Png).unwrap();
    out.into_inner()
}
#[test]
fn exact_release_readme_changelog_and_png_are_inert_bounded_and_path_bound(){
    let registry=Registry::new(Mock::new(vec![
        (DETAIL.into(),ok(asset_details(Some(README),Some(CHANGELOG),Some(ICON)))),
        (README.into(),redirect(README_CDN)),
        (README_CDN.into(),ok(b"# Actual fixture\r\n![no remote fetch](https://invalid.example/icon.png)".to_vec())),
        (CHANGELOG.into(),ok(b"## 1.2.3\n- Real fixture change".to_vec())),
        (ICON.into(),ok(fixture_icon())),
    ]));
    let id=ExtensionId::new("publisher","sample").unwrap();let token=Cancellation::default();
    let release=registry.release(&id,"1.2.3",&token).unwrap();
    let assets=registry.release_assets(&release,&token).unwrap();
    assert_eq!(assets.readme,Asset::Ready("# Actual fixture\n![no remote fetch](https://invalid.example/icon.png)".into()));
    assert_eq!(assets.changelog,Asset::Ready("## 1.2.3\n- Real fixture change".into()));
    let Asset::Ready(icon)=assets.icon else{panic!("actual decoded icon expected")};
    assert_eq!((icon.width,icon.height,icon.rgba.len()),(4,3,48));
    assert_eq!(&icon.rgba[..4],&[18,96,140,255]);
    // Changing the public release identity cannot redirect its private
    // advertised asset capability to another package/version.
    let mut changed=release;changed.version="9.9.9".into();
    assert!(registry.release_assets(&changed,&token).is_err());
}
#[test]
fn optional_bad_file_or_redirect_does_not_turn_into_arbitrary_network_request(){
    let registry=Registry::new(Mock::new(vec![
        (DETAIL.into(),ok(asset_details(Some(README),None,Some("https://evil.example/icon.png")))),
        (README.into(),redirect("https://openvsx.eclipsecontent.org/publisher/sample/9.9.9/README.md")),
    ]));
    let id=ExtensionId::new("publisher","sample").unwrap();
    let token=Cancellation::default();let release=registry.release(&id,"1.2.3",&token).unwrap();
    let assets=registry.release_assets(&release,&token).unwrap();
    assert!(matches!(assets.readme,Asset::Unavailable(_)));
    assert_eq!(assets.changelog,Asset::NotAdvertised);
    assert!(matches!(assets.icon,Asset::Unavailable(_)));
}
#[test]
fn search_icon_capability_is_exact_and_png_only_without_other_registry_downloads(){
    let search=serde_json::to_vec(&serde_json::json!({"extensions":[
        {"namespace":"publisher","name":"sample","version":"1.2.3","files":{"icon":ICON}},
        {"namespace":"publisher","name":"other","version":"1.2.3","files":{"icon":ICON}}
    ],"offset":0,"totalSize":2})).unwrap();
    let registry=Registry::new(Mock::new(vec![(SEARCH.into(),ok(search)),(ICON.into(),ok(fixture_icon()))]));
    let token=Cancellation::default();let page=registry.search("rust code",0,&token).unwrap();
    let icon=page.entries[0].icon.as_ref().expect("valid exact PNG reference");
    assert_eq!(icon.id().display(),"publisher.sample");assert_eq!(icon.version(),"1.2.3");
    assert!(page.entries[1].icon.is_none(),"another exact identity must not inherit icon URL");
    assert_eq!(registry.icon(icon,&token).unwrap().rgba.len(),48);
}
