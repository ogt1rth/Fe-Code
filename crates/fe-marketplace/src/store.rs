//! Descriptor-bound, exclusive publication into FE Code's extension store.
//! No extension is loaded, no package scripts are run and no existing
//! version is overwritten. All entry permissions are chosen by FE Code.
use super::*;
use std::io::Read;
use serde::{Deserialize,Serialize};

pub(crate) const RECEIPT_NAME:&str=".fe-install-receipt.json";
const MAX_INVENTORY_ENTRIES:usize=1024;
const MAX_INVENTORY_BYTES:usize=32*1024*1024;
const MAX_MANIFEST_BYTES:usize=1024*1024;
const MAX_RECEIPT_BYTES:usize=16*1024;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum InstalledSource{LocalVsix,OpenVsx}
/// An unsigned, local FE Code receipt of the reviewed package at publication.
/// It does not establish current file integrity or extension trust.
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ManagedProvenance{
    pub source:InstalledSource,
    pub sha256:String,
    pub registry_checksum_verified_at_install:bool,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ManagedEntry{
    pub id:ExtensionId,
    pub version:String,
    pub installed:Installed,
    pub license:Option<String>,
    pub provenance:Option<ManagedProvenance>,
}
#[derive(Debug,Clone,PartialEq,Eq,Default)]
pub struct ManagedInventory{
    pub entries:Vec<ManagedEntry>,
    pub rejected:usize,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct RemovalSummary{
    pub id:ExtensionId,
    pub version:String,
    pub original:PathBuf,
    pub backup:PathBuf,
    pub sha256:String,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Removed{
    pub original:PathBuf,
    pub backup:PathBuf,
}
#[derive(Debug,Clone,PartialEq,Eq)]
struct MetadataFingerprint{
    package_identity:(u64,u64),
    manifest_sha256:String,
    receipt_sha256:Option<String>,
}
/// Private captured metadata and physical identities bind the final confirmed
/// move. No public constructor can supply replacement paths.
pub struct RemovalReview{
    summary:RemovalSummary,
    store_identity:(u64,u64),
    entry:ManagedEntry,
    fingerprint:MetadataFingerprint,
}
impl RemovalReview{
    pub fn summary(&self)->&RemovalSummary{&self.summary}
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt{
    schema:u32,namespace:String,name:String,version:String,license:Option<String>,
    source:InstalledSource,sha256:String,registry_checksum_verified_at_install:bool,
}
impl Receipt{
    fn of(review:&ReviewedVsix)->Self{
        Self{schema:1,namespace:review.summary.id.namespace().to_owned(),name:review.summary.id.name().to_owned(),
            version:review.summary.version.clone(),license:review.summary.license.clone(),
            source:if review.from_registry{InstalledSource::OpenVsx}else{InstalledSource::LocalVsix},
            sha256:review.summary.sha256.clone(),
            registry_checksum_verified_at_install:review.summary.registry_checksum_verified}
    }
    fn validate(self,id:&ExtensionId,exact_version:&str,license:&Option<String>)->Result<ManagedProvenance,Error>{
        if self.schema!=1||self.namespace!=id.namespace()||self.name!=id.name()
            ||self.version!=exact_version||&self.license!=license||self.sha256.len()!=64
            ||!self.sha256.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))
            ||self.source==InstalledSource::LocalVsix&&self.registry_checksum_verified_at_install{
            return Err(Error::Invalid("managed installation receipt does not match manifest"));
        }
        Ok(ManagedProvenance{source:self.source,sha256:self.sha256,registry_checksum_verified_at_install:self.registry_checksum_verified_at_install})
    }
}
#[derive(Deserialize)]
struct Manifest{publisher:String,name:String,version:String,license:Option<String>}

pub struct Store{
    location:PathBuf,
    anchor:PathBuf,
    relative:PathBuf,
    #[cfg(unix)] identity:(u64,u64),
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Installed{pub root:PathBuf,pub manifest:PathBuf}
impl Store{
    pub fn location(&self)->&Path{&self.location}
    pub fn destination(&self,review:&ReviewedVsix)->PathBuf{
        self.location.join(format!("{}-{}",review.summary.id.display(),review.summary.version))
    }
    /// Resolve default app-specific storage without creating anything.
    pub fn default_location()->Result<Self,Error>{
        #[cfg(target_vendor="apple")]
        let relative=PathBuf::from("Library/Application Support/Ferrous Code/extensions");
        #[cfg(all(not(target_vendor="apple"),unix))]
        let relative=PathBuf::from(".local/share/ferrous-code/extensions");
        #[cfg(not(unix))]
        let relative=PathBuf::from("Ferrous Code/extensions");
        let home=std::env::var_os("HOME").filter(|h|!h.is_empty()).ok_or(Error::Unsupported("application data home unavailable"))?;
        Self::capture(Path::new(&home),relative)
    }
    /// An explicitly selected existing application-data storage directory.
    /// Never infer this path from a workspace or VSIX manifest.
    pub fn at_existing_directory(path:&Path)->Result<Self,Error>{
        Self::capture(path,PathBuf::new())
    }
    fn capture(anchor:&Path,relative:PathBuf)->Result<Self,Error>{
        let meta=std::fs::symlink_metadata(anchor)?;
        if !meta.is_dir()||meta.file_type().is_symlink(){return Err(Error::Invalid("extension storage anchor must be an ordinary directory"));}
        let anchor=anchor.canonicalize()?;
        #[cfg(unix)]{
            use std::os::unix::fs::MetadataExt;
            let actual=std::fs::metadata(&anchor)?;
            if (actual.dev(),actual.ino())!=(meta.dev(),meta.ino()){
                return Err(Error::Invalid("extension storage anchor changed"));
            }
            Ok(Self{location:anchor.join(&relative),anchor,relative,identity:(actual.dev(),actual.ino())})
        }
        #[cfg(not(unix))]
        {let _=(anchor,relative);Err(Error::Unsupported("safe local VSIX installation on this platform"))}
    }
}

#[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
mod native{
    use super::*;
    use rustix::{fs::{self as fsx,Mode,OFlags,AtFlags,RenameFlags,Dir,FlockOperation},io::Errno};
    use std::{ffi::OsStr,fs::File,io::Write,os::unix::fs::MetadataExt,path::Component};
    const DIR:OFlags=OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);
    const READ:OFlags=OFlags::RDONLY.union(OFlags::NOFOLLOW).union(OFlags::NONBLOCK).union(OFlags::CLOEXEC);
    const NEW:OFlags=OFlags::WRONLY.union(OFlags::CREATE).union(OFlags::EXCL).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);
    fn ioerr(e:Errno)->Error{Error::Io(io::Error::from(e))}
    fn identity(file:&File)->Result<(u64,u64),Error>{let m=file.metadata()?;Ok((m.dev(),m.ino()))}
    // Cooperative descriptor locks coordinate FE Code instances without a
    // stale lock file. External writers are still checked before/after.
    fn store_lock(root:&File,exclusive:bool)->Result<(),Error>{
        let operation=if exclusive{FlockOperation::NonBlockingLockExclusive}else{FlockOperation::NonBlockingLockShared};
        match fsx::flock(root,operation){
            Ok(())=>Ok(()),Err(Errno::AGAIN)=>Err(Error::StoreBusy),Err(e)=>Err(ioerr(e)),
        }
    }
    fn random_name(prefix:&str)->Result<String,Error>{
        let mut random=[0u8;16];
        getrandom::fill(&mut random).map_err(|_|Error::Unsupported("random private storage name"))?;
        let token=random.iter().map(|b|format!("{b:02x}")).collect::<String>();
        Ok(format!("{prefix}{token}"))
    }
    fn directory_at(parent:&File,name:&OsStr)->Result<File,Error>{
        Ok(fsx::openat(parent,name,DIR,Mode::empty()).map_err(ioerr)?.into())
    }
    fn absolute(path:&Path)->Result<File,Error>{
        let mut parts=path.components();
        if parts.next()!=Some(Component::RootDir){return Err(Error::Invalid("absolute storage path required"));}
        let mut dir:File=fsx::open("/",DIR,Mode::empty()).map_err(ioerr)?.into();
        for p in parts{
            let Component::Normal(name)=p else{return Err(Error::Invalid("invalid storage path"));};
            dir=directory_at(&dir,name)?;
        }
        Ok(dir)
    }
    fn ensure_directory(parent:&File,name:&OsStr)->Result<File,Error>{
        match fsx::mkdirat(parent,name,Mode::from_raw_mode(0o700)){
            Ok(())|Err(Errno::EXIST)=>{},
            Err(e)=>return Err(ioerr(e)),
        }
        let dir=directory_at(parent,name)?;
        if dir.metadata()?.mode()&0o022!=0{return Err(Error::Invalid("extension directory writable by other users"));}
        Ok(dir)
    }
    fn open_store(store:&Store,create:bool)->Result<File,Error>{
        let mut dir=absolute(&store.anchor)?;
        if identity(&dir)?!=store.identity{return Err(Error::Invalid("extension storage anchor identity changed"));}
        for part in store.relative.components(){
            let Component::Normal(name)=part else{return Err(Error::Invalid("unsafe extension storage path"));};
            dir=if create{ensure_directory(&dir,name)?}else{directory_at(&dir,name)?};
        }
        if dir.metadata()?.mode()&0o022!=0{return Err(Error::Invalid("extension storage writable by other users"));}
        Ok(dir)
    }
    fn create_reviewed_directory(root:&File,path:&Path)->Result<(),Error>{
        let mut parent=root.try_clone()?;
        for component in path.components(){
            let Component::Normal(name)=component else{return Err(Error::Invalid("invalid reviewed directory path"));};
            parent=ensure_directory(&parent,name)?;
        }
        Ok(())
    }
    fn write_file(root:&File,path:&Path,bytes:&[u8])->Result<(),Error>{
        let mut components=path.components().peekable();
        let mut parent=root.try_clone()?;
        while let Some(component)=components.next(){
            let Component::Normal(name)=component else{return Err(Error::Invalid("invalid reviewed extraction path"));};
            if components.peek().is_some(){parent=ensure_directory(&parent,name)?;}
            else{
                let mut f:File=fsx::openat(&parent,name,NEW,Mode::from_raw_mode(0o600)).map_err(ioerr)?.into();
                f.write_all(bytes)?;
                f.sync_all()?;
                return Ok(());
            }
        }
        Err(Error::Invalid("empty reviewed file path"))
    }
    fn cleanup(root:&File,depth:usize)->Result<(),Error>{
        if depth>48{return Err(Error::Invalid("private stage cleanup depth"));}
        let entries=Dir::read_from(root).map_err(ioerr)?;
        for e in entries{
            let e=e.map_err(ioerr)?;
            let name=e.file_name().to_bytes();
            if name==b"."||name==b".."{continue;}
            use std::os::unix::ffi::OsStrExt;
            let name=OsStr::from_bytes(name);
            let meta=fsx::statat(root,name,AtFlags::SYMLINK_NOFOLLOW).map_err(ioerr)?;
            if fsx::FileType::from_raw_mode(meta.st_mode)==fsx::FileType::Directory{
                let nested=directory_at(root,name)?;
                cleanup(&nested,depth+1)?;
                fsx::unlinkat(root,name,AtFlags::REMOVEDIR).map_err(ioerr)?;
            }else{
                fsx::unlinkat(root,name,AtFlags::empty()).map_err(ioerr)?;
            }
        }
        Ok(())
    }
    pub(super) fn publish(store:&Store,review:&ReviewedVsix)->Result<Installed,Error>{
        let root=open_store(store,true)?;
        store_lock(&root,true)?;
        let id=identity(&root)?;
        let final_path=store.destination(review);
        let name=final_path.file_name().ok_or(Error::Invalid("extension destination"))?.to_owned();
        match fsx::statat(&root,&name,AtFlags::SYMLINK_NOFOLLOW){
            Ok(_)=>return Err(Error::Exists),Err(Errno::NOENT)=>{},Err(e)=>return Err(ioerr(e)),
        }
        let temp_name=random_name(".fe-install-")?;
        fsx::mkdirat(&root,temp_name.as_str(),Mode::from_raw_mode(0o700)).map_err(ioerr)?;
        let stage=directory_at(&root,OsStr::new(&temp_name))?;
        let stage_id=identity(&stage)?;
        let result=(||{
            for dir in &review.directories{create_reviewed_directory(&stage,dir)?;}
            for file in &review.files{write_file(&stage,&file.path,&file.bytes)?;}
            // Publication records only safe package facts, not local source
            // path or credentials. Archive input cannot own this reserved name.
            let receipt=serde_json::to_vec(&Receipt::of(review))?;
            if receipt.len()>MAX_RECEIPT_BYTES{return Err(Error::Invalid("installation receipt byte limit"));}
            write_file(&stage,Path::new(RECEIPT_NAME),&receipt)?;
            let _=stage.sync_all();
            let live=open_store(store,false)?;
            let live_stage=directory_at(&live,OsStr::new(&temp_name))?;
            if identity(&live)?!=id||identity(&live_stage)?!=stage_id{return Err(Error::Invalid("extension storage changed before install"));}
            match fsx::renameat_with(&root,temp_name.as_str(),&root,&name,RenameFlags::NOREPLACE){
                Ok(())=>{},
                Err(Errno::EXIST)=>return Err(Error::Exists),
                Err(e)=>return Err(ioerr(e)),
            }
            let _=root.sync_all();
            Ok(installed_paths(final_path))
        })();
        if result.is_err(){
            // Remove only the exact privately created stage directory. If
            // a different directory has replaced it, leave it alone.
            if directory_at(&root,OsStr::new(&temp_name)).and_then(|d|identity(&d)).ok()==Some(stage_id){
                let _=cleanup(&stage,0);
                if directory_at(&root,OsStr::new(&temp_name)).and_then(|d|identity(&d)).ok()==Some(stage_id){
                    let _=fsx::unlinkat(&root,temp_name.as_str(),AtFlags::REMOVEDIR);
                }
            }
        }
        result
    }
    fn inventory_root(store:&Store)->Result<Option<File>,Error>{
        let mut dir=absolute(&store.anchor)?;
        if identity(&dir)?!=store.identity{return Err(Error::Invalid("extension storage anchor identity changed"));}
        for part in store.relative.components(){
            let Component::Normal(name)=part else{return Err(Error::Invalid("unsafe extension storage path"));};
            dir=match directory_at(&dir,name){
                Ok(dir)=>dir,
                Err(Error::Io(e)) if e.kind()==io::ErrorKind::NotFound=>{
                    // Only a missing child below the verified captured anchor
                    // means an empty store, never a dropped/replaced anchor.
                    if identity(&absolute(&store.anchor)?)?!=store.identity{
                        return Err(Error::Invalid("extension storage anchor identity changed"));
                    }
                    return Ok(None);
                }
                Err(e)=>return Err(e),
            };
        }
        if dir.metadata()?.mode()&0o022!=0{return Err(Error::Invalid("extension storage writable by other users"));}
        Ok(Some(dir))
    }
    struct InventoryBudget{remaining:usize,exhausted:bool}
    fn read_stable(dir:&File,name:&str,limit:usize,budget:&mut InventoryBudget,cancel:&Cancellation)->Result<Vec<u8>,Error>{
        cancel.check()?;
        let stat=fsx::statat(dir,name,AtFlags::SYMLINK_NOFOLLOW).map_err(ioerr)?;
        if fsx::FileType::from_raw_mode(stat.st_mode)!=fsx::FileType::RegularFile{
            return Err(Error::Invalid("ordinary managed metadata file required"));
        }
        let mut file:File=fsx::openat(dir,name,READ,Mode::empty()).map_err(ioerr)?.into();
        let before=file.metadata()?;
        let len=usize::try_from(before.len()).map_err(|_|Error::Invalid("managed metadata byte limit"))?;
        if !before.is_file()||len>limit{return Err(Error::Invalid("managed metadata byte limit"));}
        if len>budget.remaining{budget.exhausted=true;return Err(Error::Invalid("managed inventory aggregate byte limit"));}
        budget.remaining-=len;
        let mut bytes=Vec::with_capacity(len);
        let mut chunk=[0u8;16*1024];
        loop{
            cancel.check()?;
            let n=file.read(&mut chunk)?;
            if n==0{break;}
            if bytes.len().saturating_add(n)>len{return Err(Error::Invalid("managed metadata changed while reading"));}
            bytes.extend_from_slice(&chunk[..n]);
        }
        let after=file.metadata()?;
        let live:File=fsx::openat(dir,name,READ,Mode::empty()).map_err(ioerr)?.into();
        let now=live.metadata()?;
        let stamp=|m:&std::fs::Metadata|(m.dev(),m.ino(),m.len(),m.mtime(),m.mtime_nsec(),m.ctime(),m.ctime_nsec());
        if !now.is_file()||bytes.len()!=len||stamp(&before)!=stamp(&after)||stamp(&before)!=stamp(&now){
            return Err(Error::Invalid("managed metadata changed while reading"));
        }
        Ok(bytes)
    }
    fn read_entry(root:&File,location:&Path,disk_name:&str,logical_name:&str,budget:&mut InventoryBudget,cancel:&Cancellation)
        ->Result<(ManagedEntry,MetadataFingerprint),Error>{
        let package=directory_at(root,OsStr::new(disk_name))?;
        if package.metadata()?.mode()&0o022!=0{return Err(Error::Invalid("managed extension directory writable by other users"));}
        let original=identity(&package)?;
        let bytes=read_stable(&package,"package.json",MAX_MANIFEST_BYTES,budget,cancel)?;
        let manifest_sha256=digest(&bytes);
        let manifest:Manifest=serde_json::from_slice(&bytes)?;
        let id=ExtensionId::new(&manifest.publisher,&manifest.name)?;
        let exact_version=version(&manifest.version)?;
        let license=manifest.license.map(|s|bounded_label(&s,1024)).transpose()?;
        if logical_name!=format!("{}-{exact_version}",id.display()){return Err(Error::Invalid("managed folder does not match manifest identity"));}
        let (provenance,receipt_sha256)=match read_stable(&package,RECEIPT_NAME,MAX_RECEIPT_BYTES,budget,cancel){
            Ok(receipt)=>(Some(serde_json::from_slice::<Receipt>(&receipt)?.validate(&id,&exact_version,&license)?),Some(digest(&receipt))),
            Err(Error::Io(e)) if e.kind()==io::ErrorKind::NotFound=>(None,None),
            Err(e)=>return Err(e),
        };
        if identity(&directory_at(root,OsStr::new(disk_name))?)?!=original{
            return Err(Error::Invalid("managed extension directory identity changed"));
        }
        Ok((ManagedEntry{id,version:exact_version,license,installed:installed_paths(location.join(logical_name)),provenance},
            MetadataFingerprint{package_identity:original,manifest_sha256,receipt_sha256}))
    }
    fn private_storage_name(name:&str,prefix:&str)->bool{
        name.strip_prefix(prefix).is_some_and(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')))
    }
    fn metadata_budget()->InventoryBudget{InventoryBudget{remaining:MAX_INVENTORY_BYTES,exhausted:false}}
    fn live_root(store:&Store,expected:(u64,u64))->Result<(),Error>{
        let live=open_store(store,false)?;
        if identity(&live)?!=expected{return Err(Error::Invalid("extension storage identity changed"));}
        Ok(())
    }
    pub(super) fn inventory(store:&Store,cancel:&Cancellation)->Result<ManagedInventory,Error>{
        cancel.check()?;
        let Some(root)=inventory_root(store)?else{return Ok(ManagedInventory::default());};
        store_lock(&root,false)?;
        let original=identity(&root)?;
        let mut result=ManagedInventory::default();
        let mut count=0;
        let mut budget=metadata_budget();
        let entries=Dir::read_from(&root).map_err(ioerr)?;
        for entry in entries{
            cancel.check()?;
            let entry=entry.map_err(ioerr)?;
            let name=entry.file_name().to_bytes();
            if name==b"."||name==b".."{continue;}
            count+=1;
            if count>MAX_INVENTORY_ENTRIES{return Err(Error::Invalid("managed inventory entry limit"));}
            let Ok(name)=std::str::from_utf8(name)else{result.rejected+=1;continue;};
            if private_storage_name(name,".fe-install-")||private_storage_name(name,".fe-removed-"){continue;}
            match read_entry(&root,&store.location,name,name,&mut budget,cancel){
                Ok((entry,_))=>result.entries.push(entry),
                Err(error) if budget.exhausted||cancel.is_cancelled()=>return Err(error),
                Err(_)=>result.rejected+=1,
            }
        }
        cancel.check()?;
        let live=inventory_root(store)?.ok_or(Error::Invalid("extension storage disappeared during inventory"))?;
        if identity(&live)?!=original{return Err(Error::Invalid("extension storage identity changed during inventory"));}
        result.entries.sort_by(|a,b|a.id.namespace().cmp(b.id.namespace()).then_with(||a.id.name().cmp(b.id.name())).then_with(||a.version.cmp(&b.version)));
        Ok(result)
    }
    fn expect_missing(root:&File,name:&str)->Result<(),Error>{
        match fsx::statat(root,name,AtFlags::SYMLINK_NOFOLLOW){
            Err(Errno::NOENT)=>Ok(()),Ok(_)=>Err(Error::Invalid("reviewed backup destination exists; review again")),
            Err(e)=>Err(ioerr(e)),
        }
    }
    pub(super) fn capture_removal(store:&Store,entry:&ManagedEntry,cancel:&Cancellation)->Result<RemovalReview,Error>{
        cancel.check()?;
        let Some(provenance)=entry.provenance.as_ref()else{
            return Err(Error::Unsupported("removal requires an FE Code recorded installation receipt"));
        };
        let name=format!("{}-{}",entry.id.display(),version(&entry.version)?);
        if entry.installed!=installed_paths(store.location.join(&name)){
            return Err(Error::Invalid("selected extension is outside the exact managed store destination"));
        }
        let root=open_store(store,false)?;
        store_lock(&root,false)?;
        let store_identity=identity(&root)?;
        let (now,fingerprint)=read_entry(&root,&store.location,&name,&name,&mut metadata_budget(),cancel)?;
        if &now!=entry||fingerprint.receipt_sha256.is_none(){
            return Err(Error::Invalid("selected managed extension changed; refresh inventory"));
        }
        let backup_name=random_name(".fe-removed-")?;
        expect_missing(&root,&backup_name)?;
        live_root(store,store_identity)?;
        cancel.check()?;
        Ok(RemovalReview{
            summary:RemovalSummary{id:entry.id.clone(),version:entry.version.clone(),original:entry.installed.root.clone(),
                backup:store.location.join(backup_name),sha256:provenance.sha256.clone()},
            store_identity,entry:now,fingerprint,
        })
    }
    pub(super) fn remove(store:&Store,review:&RemovalReview)->Result<Removed,Error>{
        let summary=&review.summary;
        let name=format!("{}-{}",summary.id.display(),version(&summary.version)?);
        let backup=summary.backup.file_name().and_then(OsStr::to_str)
            .filter(|n|private_storage_name(n,".fe-removed-")).ok_or(Error::Invalid("invalid reviewed backup name"))?;
        if summary.original!=store.location.join(&name)||summary.backup!=store.location.join(backup){
            return Err(Error::Invalid("reviewed extension storage destination changed"));
        }
        let root=open_store(store,false)?;
        store_lock(&root,true)?;
        if identity(&root)?!=review.store_identity{return Err(Error::Invalid("reviewed extension storage identity changed"));}
        let cancel=Cancellation::default();
        let (now,fingerprint)=read_entry(&root,&store.location,&name,&name,&mut metadata_budget(),&cancel)?;
        if now!=review.entry||fingerprint!=review.fingerprint{
            return Err(Error::Invalid("reviewed managed extension or metadata changed; review again"));
        }
        expect_missing(&root,backup)?;
        live_root(store,review.store_identity)?;
        if identity(&directory_at(&root,OsStr::new(&name))?)?!=fingerprint.package_identity{
            return Err(Error::Invalid("reviewed extension directory changed before removal"));
        }
        // A same-store exclusive rename keeps every byte, preserving even
        // unreviewed extra user files in the package. No recursive deletion.
        fsx::renameat_with(&root,name.as_str(),&root,backup,RenameFlags::NOREPLACE).map_err(ioerr)?;
        let check=(||{
            let (moved,fp)=read_entry(&root,&store.location,backup,&name,&mut metadata_budget(),&cancel)?;
            if moved!=review.entry||fp!=review.fingerprint{return Err(Error::Invalid("managed extension changed during removal"));}
            live_root(store,review.store_identity)
        })();
        if let Err(error)=check{
            // If an external writer raced the pathname, only move back the
            // captured reviewed inode and only to an unoccupied source name.
            // When rollback is not demonstrably safe, retain the backup and
            // report both reviewed paths. Never delete or overwrite anything.
            let same=directory_at(&root,OsStr::new(backup)).and_then(|d|identity(&d)).ok()==Some(fingerprint.package_identity);
            if same&&fsx::renameat_with(&root,backup,&root,name.as_str(),RenameFlags::NOREPLACE).is_ok(){
                let _=root.sync_all();
                return Err(error);
            }
            return Err(Error::RemovalRecovery{original:summary.original.clone(),backup:summary.backup.clone()});
        }
        let _=root.sync_all();
        Ok(Removed{original:summary.original.clone(),backup:summary.backup.clone()})
    }
    pub(super) fn read_local(path:&Path,cancel:&Cancellation)->Result<Vec<u8>,Error>{
        cancel.check()?;
        let mut f:File=fsx::open(path,READ,Mode::empty()).map_err(ioerr)?.into();
        let before=f.metadata()?;
        if !before.is_file()||before.len()>MAX_ARCHIVE_BYTES as u64{return Err(Error::Invalid("ordinary bounded VSIX file required"));}
        let mut out=Vec::new();let mut chunk=[0u8;32*1024];
        loop{
            cancel.check()?;
            let n=f.read(&mut chunk)?;
            if n==0{break;}
            if out.len().saturating_add(n)>MAX_ARCHIVE_BYTES{return Err(Error::Invalid("VSIX archive byte limit"));}
            out.extend_from_slice(&chunk[..n]);
        }
        let after=f.metadata()?;
        let current=std::fs::symlink_metadata(path)?;
        let version=|m:&std::fs::Metadata|(m.dev(),m.ino(),m.len(),m.mtime(),m.mtime_nsec(),m.ctime(),m.ctime_nsec());
        if version(&before)!=version(&after)||version(&before)!=version(&current)||out.len() as u64!=before.len(){
            return Err(Error::Invalid("local VSIX changed during review"));
        }
        Ok(out)
    }
}
pub(crate) fn install(store:&Store,review:&ReviewedVsix)->Result<Installed,Error>{
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    {native::publish(store,review)}
    #[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
    {let _=(store,review);Err(Error::Unsupported("safe local VSIX installation on this platform"))}
}
pub(crate) fn review_removal(store:&Store,entry:&ManagedEntry,cancel:&Cancellation)->Result<RemovalReview,Error>{
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    {native::capture_removal(store,entry,cancel)}
    #[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
    {let _=(store,entry,cancel);Err(Error::Unsupported("safe managed extension removal on this platform"))}
}
pub(crate) fn remove_reviewed(store:&Store,review:&RemovalReview)->Result<Removed,Error>{
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    {native::remove(store,review)}
    #[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
    {let _=(store,review);Err(Error::Unsupported("safe managed extension removal on this platform"))}
}
pub(crate) fn list_installed(store:&Store,cancel:&Cancellation)->Result<ManagedInventory,Error>{
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    {native::inventory(store,cancel)}
    #[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
    {let _=(store,cancel);Err(Error::Unsupported("safe managed extension inventory on this platform"))}
}
pub(crate) fn read_local(path:&Path,cancel:&Cancellation)->Result<Vec<u8>,Error>{
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    {native::read_local(path,cancel)}
    #[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
    {let _=(path,cancel);Err(Error::Unsupported("safe local VSIX review on this platform"))}
}

#[cfg(all(test,any(target_vendor="apple",target_os="linux",target_os="android")))]
mod inventory_tests{
    use super::*;
    #[test]
    fn missing_store_below_captured_anchor_is_empty_and_never_created(){
        let dir=tempfile::tempdir().unwrap();
        let store=Store::capture(dir.path(),PathBuf::from("missing/extensions")).unwrap();
        assert_eq!(list_installed(&store,&Cancellation::default()).unwrap(),ManagedInventory::default());
        assert!(!dir.path().join("missing").exists());
    }
}
