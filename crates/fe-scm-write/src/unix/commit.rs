//! Narrow ordinary local branch commit. All user-repository publication is
//! descriptor-relative; libgit2 only writes immutable objects in a private
//! scratch ODB. The existing index lock and owned HEAD/branch lock files
//! protect the reviewed identity and exact compare-and-swap branch update.
use super::*;
use std::{collections::HashSet, ffi::OsString};

const MAX_REF_BYTES:u64=4096;
const MAX_LOG_BYTES:u64=16*1024*1024;
const MAX_INDEX_ENTRIES:usize=250_000;
const MAX_CHANGED_PATHS:usize=1024;
const MAX_MESSAGE_BYTES:usize=8192;

fn digest(bytes:&[u8])->Result<Oid,Error>{Ok(Oid::hash_object(ObjectType::Blob,bytes)?)}

struct NamedFile {
    relative:PathBuf,
    parent:File,
    name:OsString,
    bytes:Vec<u8>,
    metadata:Metadata,
}
fn locate(root:&Root,relative:&Path)->Result<(File,OsString),Error>{
    let parts=path_names(relative)?;
    let (name,ancestors)=parts.split_last().ok_or(Error::InvalidPath)?;
    let mut parent=root.git.try_clone()?;
    for n in ancestors{exact(&parent,n)?;parent=directory(&parent,n,root.dev)?;}
    exact(&parent,name)?;
    Ok((parent,name.to_os_string()))
}
impl NamedFile{
    fn read(root:&Root,relative:&Path,limit:u64)->Result<Self,Error>{
        let (parent,name)=locate(root,relative)?;
        let (bytes,metadata)=read_bounded(&mut open_file(&parent,&name)?,root.dev,limit)?;
        Ok(Self{relative:relative.to_owned(),parent,name,bytes,metadata})
    }
    fn verify(&self,root:&Root,limit:u64)->Result<(),Error>{
        root.verify()?;
        let (parent,name)=locate(root,&self.relative)?;
        if !identity(&parent.metadata()?,&self.parent.metadata()?){return Err(Error::ChangedOnDisk);}
        let (bytes,meta)=read_bounded(&mut open_file(&parent,&name)?,root.dev,limit)?;
        if bytes!=self.bytes || !same(&meta,&self.metadata){return Err(Error::ChangedOnDisk);}
        Ok(())
    }
}
struct RefLock<'a>{
    target:&'a NamedFile,
    name:OsString,
    file:File,
    published:bool,
}
impl<'a> RefLock<'a>{
    fn acquire(root:&Root,target:&'a NamedFile,limit:u64)->Result<Self,Error>{
        target.verify(root,limit)?;
        let mut name=target.name.clone();name.push(".lock");
        let file:File=match fsx::openat(&target.parent,&name,EXCLUSIVE,PRIVATE){
            Ok(fd)=>fd.into(),Err(Errno::EXIST)=>return Err(unsupported("Git reference or reflog locked by another operation")),Err(e)=>return Err(e.into())
        };
        Ok(Self{target,name,file,published:false})
    }
    fn owned(&self)->bool{
        let Ok(m)=self.file.metadata()else{return false;};
        fsx::statat(&self.target.parent,&self.name,AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s|{
            native_device_number(&s)==m.dev() && s.st_ino==m.ino() && s.st_nlink==1
        })
    }
    fn publish(mut self,root:&Root,bytes:&[u8],limit:u64)->Result<(),Error>{
        if bytes.len() as u64>limit{return Err(unsupported("new reference or reflog exceeds limit"));}
        self.target.verify(root,limit)?;
        if !self.owned(){return Err(Error::ChangedOnDisk);}
        self.file.write_all(bytes)?;
        fsx::fchmod(&self.file,Mode::from_raw_mode((self.target.metadata.mode()&0o777) as _))?;
        self.file.sync_all()?;
        self.target.verify(root,limit)?;
        if !self.owned(){return Err(Error::ChangedOnDisk);}
        fsx::renameat(&self.target.parent,&self.name,&self.target.parent,&self.target.name)?;
        self.published=true;
        let _=self.target.parent.sync_all();
        Ok(())
    }
}
impl Drop for RefLock<'_>{
    fn drop(&mut self){if !self.published && self.owned(){let _=fsx::unlinkat(&self.target.parent,&self.name,AtFlags::empty());}}
}

fn read_branch(root:&Root)->Result<(NamedFile,NamedFile,String,Oid),Error>{
    let head=NamedFile::read(root,Path::new("HEAD"),MAX_REF_BYTES)?;
    let branch=std::str::from_utf8(&head.bytes).ok()
        .and_then(|s|s.strip_prefix("ref: "))
        .and_then(|s|s.strip_suffix('\n'))
        .filter(|s|s.starts_with("refs/heads/") && git2::Reference::is_valid_name(s) && !s.chars().any(char::is_control))
        .ok_or_else(||unsupported("commit requires an existing symbolic local HEAD"))?.to_owned();
    let reference=NamedFile::read(root,Path::new(&branch),MAX_REF_BYTES)
        .map_err(|_|unsupported("commit requires an existing ordinary loose branch reference"))?;
    let parent=std::str::from_utf8(&reference.bytes).ok().and_then(|s|s.strip_suffix('\n'))
        .filter(|s|s.len()==40 && s.bytes().all(|b|b.is_ascii_hexdigit()))
        .ok_or_else(||unsupported("invalid direct branch object ID"))?;
    let parent=Oid::from_str(parent)?;
    Ok((head,reference,branch,parent))
}
fn check_hooks(root:&Root)->Result<(),Error>{
    if present(&root.git,OsStr::new("hooks"))?{
        let hooks=directory(&root.git,OsStr::new("hooks"),root.dev)?;
        for name in ["pre-commit","prepare-commit-msg","commit-msg","post-commit","reference-transaction","post-rewrite"]{
            if present(&hooks,OsStr::new(name))?{return Err(unsupported("active Git commit or reference hook"));}
        }
    }
    Ok(())
}
fn clean_identity(s:&str)->bool{
    !s.is_empty() && s.trim()==s && s.len()<=256 && !s.chars().any(|c|c.is_control() || matches!(c,'<'|'>'))
}
fn normalize_message(message:&str)->Result<String,Error>{
    if message.trim().is_empty() || message.len()>=MAX_MESSAGE_BYTES ||
        message.chars().any(|c|c.is_control() && !matches!(c,'\n'|'\t')){
        return Err(unsupported("provide a nonempty bounded plain-text commit message"));
    }
    let mut out=message.to_owned();if !out.ends_with('\n'){out.push('\n');}Ok(out)
}
fn validate_index(index:&Index)->Result<(),Error>{
    if index.has_conflicts() || index.len()>MAX_INDEX_ENTRIES{return Err(unsupported("unmerged or over-budget index"));}
    let mut paths=HashSet::new();
    for e in index.iter(){
        if !regular_mode(e.mode) || e.flags_extended!=0 || e.flags&0xb000!=0{
            return Err(unsupported("commit requires ordinary stage-zero regular index entries"));
        }
        let path=Path::new(OsStr::from_bytes(&e.path));
        path_names(path)?;
        if path.to_str().is_none_or(|s|s.chars().any(char::is_control)){return Err(unsupported("commit path cannot be reviewed unambiguously"));}
        let p=folded(&e.path);
        if !paths.insert(p){return Err(unsupported("ambiguous index path spelling"));}
    }
    for path in &paths{
        for (i,_) in path.iter().enumerate().filter(|(_,b)|**b==b'/'){
            if paths.contains(&path[..i]){return Err(unsupported("index file/directory collision"));}
        }
    }
    Ok(())
}
fn logs(root:&Root,branch:&str,enabled:bool)->Result<Vec<NamedFile>,Error>{
    if !present(&root.git,OsStr::new("logs"))?{
        if enabled{return Err(unsupported("enabled reflogs are missing"));}
        return Ok(vec![]);
    }
    let dir=directory(&root.git,OsStr::new("logs"),root.dev)?;
    let mut seen=0;
    validate_tree(&dir,root.dev,0,&mut seen)?;
    let mut out=Vec::new();
    for path in [PathBuf::from("logs/HEAD"),PathBuf::from("logs").join(branch)]{
        match NamedFile::read(root,&path,MAX_LOG_BYTES){
            Ok(file)=>{
                if !file.bytes.is_empty() && !file.bytes.ends_with(b"\n"){return Err(unsupported("malformed existing reflog"));}
                out.push(file);
            }
            Err(_) if enabled=>return Err(unsupported("enabled reflog is not an ordinary existing file")),
            Err(_) => {
                // Do not silently omit an unreadable or unusual existing log.
                // A disabled repository with any log directory must still
                // have both ordinary local reflogs for this narrow adapter.
                return Err(unsupported("existing reflog layout unsupported"));
            }
        }
    }
    Ok(out)
}

struct Prepared{
    _scratch:tempfile::TempDir,
    actual:Repository,
    scratch:Repository,
    head:NamedFile,
    branch_ref:NamedFile,
    index:NamedFile,
    config:NamedFile,
    logs:Vec<NamedFile>,
    review:CommitReview,
}
impl Prepared{
    fn verify(&self,root:&Root)->Result<(),Error>{
        self.head.verify(root,MAX_REF_BYTES)?;
        self.branch_ref.verify(root,MAX_REF_BYTES)?;
        self.index.verify(root,MAX_INDEX_BYTES)?;
        self.config.verify(root,MAX_CONFIG_BYTES)?;
        for log in &self.logs{log.verify(root,MAX_LOG_BYTES)?;}
        if self.actual.head()?.target()!=Some(self.review.target.parent){return Err(Error::ChangedOnDisk);}
        check_hooks(root)?;
        root.verify()
    }
}
fn prepare(root:&Root,message:&str)->Result<Prepared,Error>{
    root.check_metadata()?;check_hooks(root)?;
    let (head,branch_ref,branch,parent)=read_branch(root)?;
    let index_file=NamedFile::read(root,Path::new("index"),MAX_INDEX_BYTES)?;
    let config=NamedFile::read(root,Path::new("config"),MAX_CONFIG_BYTES)?;
    let tmp=tempfile::tempdir()?;
    if tmp.path().canonicalize()?.starts_with(&root.path){return Err(unsupported("scratch inside selected repository"));}
    let cfg=verified_config(&tmp.path().join("config"),&config.bytes)?;
    if cfg.get_string("user.signingkey").is_ok(){return Err(unsupported("configured signing identity; commit signing not supported"));}
    let name=cfg.get_string("user.name").map_err(|_|unsupported("configure a repository-local user.name"))?;
    let email=cfg.get_string("user.email").map_err(|_|unsupported("configure a repository-local user.email"))?;
    if !clean_identity(&name)||!clean_identity(&email){return Err(unsupported("invalid repository-local author identity"));}
    let message=normalize_message(message)?;
    let log_targets=logs(root,&branch,cfg.get_bool("core.logallrefupdates").unwrap_or(true))?;
    let actual=Repository::open_ext(root.path.join(".git"),git2::RepositoryOpenFlags::NO_SEARCH
        |git2::RepositoryOpenFlags::NO_DOTGIT|git2::RepositoryOpenFlags::BARE,std::iter::empty::<&Path>())?;
    if actual.path().canonicalize()?!=root.path.join(".git"){return Err(unsupported("Git metadata outside selected root"));}
    actual.set_config(&cfg)?;
    if actual.object_format()!=git2::ObjectFormat::Sha1 || actual.state()!=git2::RepositoryState::Clean
        || actual.head()?.target()!=Some(parent){return Err(unsupported("commit requires a clean ordinary existing local SHA-1 branch"));}
    let index_path=tmp.path().join("index");
    fs::write(&index_path,&index_file.bytes)?;
    let mut index=Index::open(&index_path)?;
    validate_index(&index)?;
    let parent_tree=actual.find_commit(parent)?.tree()?;
    let mut options=git2::DiffOptions::new();options.ignore_submodules(false).include_typechange(true);
    let diff=actual.diff_tree_to_index(Some(&parent_tree),Some(&index),Some(&mut options))?;
    if diff.deltas().len()==0{return Err(unsupported("no staged changes to commit"));}
    if diff.deltas().len()>MAX_CHANGED_PATHS{return Err(unsupported("staged file review limit"));}
    let mut files=Vec::with_capacity(diff.deltas().len());
    for delta in diff.deltas(){
        let (change,path)=match delta.status(){
            git2::Delta::Added=>('A',delta.new_file().path().map(Path::to_owned)),
            git2::Delta::Modified=>('M',delta.new_file().path().map(Path::to_owned)),
            git2::Delta::Deleted=>('D',delta.old_file().path().map(Path::to_owned)),
            _=>return Err(unsupported("unsupported staged structural change")),
        };
        let path=path.and_then(|p|p.into_os_string().into_string().ok()).filter(|s|!s.chars().any(char::is_control))
            .ok_or_else(||unsupported("staged path cannot be presented exactly"))?;
        files.push(CommitFile{path,change});
    }
    drop(diff);drop(parent_tree);
    let mut opts=git2::RepositoryInitOptions::new();
    opts.bare(true).external_template(false).no_reinit(true);
    let scratch=Repository::init_opts(tmp.path().join("odb"),&opts)?;
    scratch.odb()?.add_disk_alternate(root.path.join(".git/objects").to_str()
        .ok_or_else(||unsupported("non-UTF-8 selected object directory"))?)?;
    let tree=index.write_tree_to(&scratch)?;
    let target=CommitTarget{repository:root.repository_identity()?,head_version:file_version(&head.metadata),
        head_digest:digest(&head.bytes)?,branch:branch.clone(),branch_version:file_version(&branch_ref.metadata),parent,
        index_version:file_version(&index_file.metadata),index_digest:digest(&index_file.bytes)?,
        config_version:file_version(&config.metadata),config_digest:digest(&config.bytes)?,
        tree,name:name.clone(),email:email.clone(),message:message.clone()};
    let review=CommitReview{target,branch,parent:parent.to_string(),tree:tree.to_string(),author_name:name,
        author_email:email,message,files};
    let prepared=Prepared{_scratch:tmp,actual,scratch,head,branch_ref,index:index_file,config,logs:log_targets,review};
    prepared.verify(root)?;Ok(prepared)
}

pub(crate) fn review(path:&Path,repository:RepositoryIdentity,message:&str)->Result<CommitReview,Error>{
    let root=Root::open(path,Some(repository.root))?;
    if root.repository_identity()?!=repository{return Err(Error::ChangedOnDisk);}
    Ok(prepare(&root,message)?.review)
}
fn copy_tree(root:&Root,actual:&Repository,scratch:&Repository,id:Oid,depth:usize,seen:&mut usize)->Result<(),Error>{
    if depth>64 || *seen>=MAX_INDEX_ENTRIES{return Err(unsupported("commit tree traversal budget"));}
    *seen+=1;
    let odb=scratch.odb()?;
    let object=odb.read(id)?;
    if object.kind()!=ObjectType::Tree || object.data().len()>MAX_INDEX_BYTES as usize{return Err(unsupported("invalid or over-budget reviewed tree"));}
    // Traverse all subtrees: even an existing parent object must not be
    // assumed to prove all descendants exist in a corrupt object store.
    let tree=scratch.find_tree(id)?;
    for entry in tree.iter(){
        if entry.kind()==Some(ObjectType::Tree){
            copy_tree(root,actual,scratch,entry.id(),depth+1,seen)?;
        } else if entry.kind()!=Some(ObjectType::Blob)
            || actual.odb()?.read_header(entry.id())?.1!=ObjectType::Blob {
            return Err(unsupported("reviewed tree references a missing or unsupported object"));
        }
    }
    publish_object(root,actual,ObjectType::Tree,id,object.data())
}
fn log_line(parent:Oid,new:Oid,sig:&git2::Signature<'_>,message:&str)->String{
    let when=sig.when();let offset=when.offset_minutes();let sign=if offset<0{'-'}else{'+'};
    let minutes=offset.unsigned_abs();
    let summary=message.lines().next().unwrap_or("").replace('\t'," ");
    format!("{parent} {new} {} <{}> {} {sign}{:02}{:02}\tcommit: {summary}\n",
        sig.name().unwrap_or(""),sig.email().unwrap_or(""),when.seconds(),minutes/60,minutes%60)
}
pub(crate) fn publish(path:&Path,target:&CommitTarget)->Result<CommitOutcome,Error>{
    let root=Root::open(path,Some(target.repository.root))?;
    if root.repository_identity()?!=target.repository{return Err(Error::ChangedOnDisk);}
    root.check_metadata()?;
    let (head,branch_ref,branch,parent)=read_branch(&root)?;
    if branch!=target.branch || parent!=target.parent{return Err(Error::ChangedOnDisk);}
    let index_lock=IndexLock::acquire(&root)?;
    let head_lock=RefLock::acquire(&root,&head,MAX_REF_BYTES)?;
    let branch_lock=RefLock::acquire(&root,&branch_ref,MAX_REF_BYTES)?;
    let prepared=prepare(&root,&target.message)?;
    if prepared.review.target!=*target{return Err(Error::ChangedOnDisk);}
    let mut log_locks=Vec::new();
    for log in &prepared.logs{log_locks.push(RefLock::acquire(&root,log,MAX_LOG_BYTES)?);}
    let sig=git2::Signature::now(&target.name,&target.email)?;
    let tree=prepared.scratch.find_tree(target.tree)?;
    let parent_commit=prepared.scratch.find_commit(parent)?;
    let id=prepared.scratch.commit(None,&sig,&sig,&target.message,&tree,&[&parent_commit])?;
    let line=log_line(parent,id,&sig,&target.message);
    if prepared.logs.iter().any(|l|l.bytes.len().saturating_add(line.len())>MAX_LOG_BYTES as usize){
        return Err(unsupported("reflog exceeds commit publication limit"));
    }
    let mut seen=0;
    copy_tree(&root,&prepared.actual,&prepared.scratch,target.tree,0,&mut seen)?;
    let odb=prepared.scratch.odb()?;
    let object=odb.read(id)?;
    publish_object(&root,&prepared.actual,ObjectType::Commit,id,object.data())?;
    let actual_commit=prepared.actual.find_commit(id)?;
    if actual_commit.tree_id()!=target.tree || actual_commit.parent_count()!=1 || actual_commit.parent_id(0)?!=parent
        || actual_commit.message_bytes()!=target.message.as_bytes()
        || actual_commit.author().name()?!=target.name || actual_commit.author().email()?!=target.email
        || actual_commit.committer().name()?!=target.name || actual_commit.committer().email()?!=target.email{
        return Err(unsupported("published commit failed exact tree/parent/message/author verification"));
    }
    prepared.verify(&root)?;
    root.check_metadata()?;
    if !index_lock.owned()? || !head_lock.owned() || !branch_lock.owned() || log_locks.iter().any(|lock|!lock.owned()){
        return Err(Error::ChangedOnDisk);
    }
    // This single descriptor-relative branch CAS is the commit point.
    // HEAD and index remain locked, but never rewritten.
    branch_lock.publish(&root,format!("{id}\n").as_bytes(),MAX_REF_BYTES)?;
    let mut warnings=Vec::new();
    for (log,lock) in prepared.logs.iter().zip(log_locks){
        let mut bytes=log.bytes.clone();bytes.extend_from_slice(line.as_bytes());
        if let Err(e)=lock.publish(&root,&bytes,MAX_LOG_BYTES){
            warnings.push(format!("{}: {e}",log.relative.display()));
        }
    }
    Ok(CommitOutcome{id:id.to_string(),branch,
        reflog_warning:(!warnings.is_empty()).then(||warnings.join("; "))})
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn replaced_owned_reference_lock_is_never_overwritten_or_removed(){
        let tmp=tempfile::tempdir().unwrap();
        let repo=Repository::init(tmp.path()).unwrap();
        let root=Root::open(tmp.path(),None).unwrap();
        let target=NamedFile::read(&root,Path::new("HEAD"),MAX_REF_BYTES).unwrap();
        let lock=RefLock::acquire(&root,&target,MAX_REF_BYTES).unwrap();
        let file=repo.path().join("HEAD.lock");
        fs::rename(&file,repo.path().join("parked.lock")).unwrap();
        fs::write(&file,b"foreign owner").unwrap();
        assert!(matches!(lock.publish(&root,b"never publish\n",MAX_REF_BYTES),Err(Error::ChangedOnDisk)));
        assert_eq!(fs::read(&file).unwrap(),b"foreign owner");
        assert_eq!(fs::read(repo.path().join("HEAD")).unwrap(),target.bytes);
    }
}
