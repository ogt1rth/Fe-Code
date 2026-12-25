//! A Find in Folder selection is a held directory, not an include-pattern
//! string. Keep its descriptor alive and check its displayed name under the
//! original workspace on the worker and before opening a result.
use super::{invalid, Workspace};
use std::{io, path::{Component,Path,PathBuf}, sync::Arc};

#[derive(Clone,Debug)]
pub struct SearchFolder(Arc<Folder>);
#[derive(Debug)]
struct Folder {
    owner: Arc<Workspace>,
    relative: PathBuf,
    held: Workspace,
    identity: (u64,u64),
}
impl SearchFolder {
    pub fn bind(owner:Arc<Workspace>, relative:&Path)->io::Result<Self>{
        if relative.components().any(|c| !matches!(c,Component::Normal(_))) {
            return Err(invalid("Find in Folder requires an exact relative directory."));
        }
        owner.disk.verify_display_name(owner.root())?;
        let disk=owner.disk.hold_folder(relative)?;
        let identity=disk.root_identity()?;
        let held=Workspace{root:owner.root().join(relative),disk:Arc::new(disk)};
        Ok(Self(Arc::new(Folder{owner,relative:relative.to_owned(),held,identity})))
    }
    pub fn owner(&self)->&Arc<Workspace>{&self.0.owner}
    pub fn relative(&self)->&Path{&self.0.relative}
    pub fn verify(&self)->io::Result<()>{
        let ws=self.owner();
        ws.disk.verify_display_name(ws.root())?;
        if ws.disk.hold_folder(self.relative())?.root_identity()?!=self.0.identity {
            return Err(invalid("The selected search folder changed. Choose Find in Folder again."));
        }
        Ok(())
    }
    pub(super) fn project<'a,'b>(&'a self,path:&'b Path)->Option<(&'a Workspace,&'b Path)>{
        let suffix=path.strip_prefix(self.relative()).ok()?;
        Some((&self.0.held,suffix))
    }
    /// Neither a transient pathname substitution nor an absolute caller path
    /// can redirect reads away from the directory selected in Explorer.
    pub fn file_stamp(&self,path:&Path)->io::Result<super::FileStamp>{
        self.verify()?;
        let (held,relative)=self.project(path).ok_or_else(||invalid("File outside selected search folder."))?;
        let stamp=held.file_stamp(relative)?;
        self.verify()?;
        Ok(stamp)
    }
    pub fn read_document_matching(&self,path:&Path,stamp:&super::FileStamp)->io::Result<super::OpenedText>{
        self.verify()?;
        let (held,relative)=self.project(path).ok_or_else(||invalid("File outside selected search folder."))?;
        let opened=held.read_document_matching(relative,stamp)?;
        self.verify()?;
        Ok(opened)
    }
    pub(super) fn owns(&self,ws:&Workspace)->bool{Arc::ptr_eq(&self.owner().disk,&ws.disk)}
    pub(super) fn allows(&self,path:&Path,is_dir:bool)->bool {
        path.starts_with(self.relative()) || (is_dir && self.relative().starts_with(path))
    }
}

#[cfg(all(test,unix))]
mod tests {
    use super::*;
    use crate::{OpenText,SearchCompletion,SearchPathFilters,SearchRoots,WorkspaceSearch};
    use std::{fs,os::unix::fs::symlink,sync::atomic::AtomicBool,thread,time::{Duration,Instant}};

    #[test]
    fn bounded_walk_obeys_literal_directory_names_inherited_ignores_and_excludes() {
        let d=tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("parent/lit[1],x!/sub")).unwrap();
        fs::create_dir_all(d.path().join("parent/lit1,x!/sub")).unwrap();
        fs::write(d.path().join(".gitignore"),"ignored.rs\n").unwrap();
        for f in ["good.rs","skip.md","ignored.rs"]{fs::write(d.path().join("parent/lit[1],x!/sub").join(f),"needle").unwrap();}
        fs::write(d.path().join("parent/lit1,x!/sub/other.rs"),"needle").unwrap();
        fs::write(d.path().join("outside.bin"),[0]).unwrap();
        let ws=Arc::new(Workspace::open(d.path()).unwrap());
        let folder=SearchFolder::bind(ws.clone(),Path::new("parent/lit[1],x!")).unwrap();
        let filters=SearchPathFilters{exclude:"*.md".into(),..Default::default()};
        let r=ws.search_within("needle",Default::default(),&filters,&OpenText::default(),100,&AtomicBool::new(false),Some(&folder)).unwrap();
        assert_eq!(r.items.len(),1);assert_eq!(r.items[0].path,Path::new("parent/lit[1],x!/sub/good.rs"));
        assert_eq!(r.skipped,0,"unrelated binary files were never read");
    }
    #[test]
    fn displaced_directory_reapproval_or_symlink_never_falls_back_to_the_surrounding_root() {
        let d=tempfile::tempdir().unwrap();let ws=Arc::new(Workspace::open(d.path()).unwrap());
        fs::create_dir(d.path().join("part")).unwrap();
        let folder=SearchFolder::bind(ws.clone(),Path::new("part")).unwrap();
        assert!(SearchFolder::bind(ws.clone(),Path::new("../")).is_err());
        symlink("part",d.path().join("alias")).unwrap();assert!(SearchFolder::bind(ws.clone(),Path::new("alias")).is_err());
        let another=Workspace::open(d.path()).unwrap();
        assert!(another.search_within("x",Default::default(),&Default::default(),&OpenText::default(),100,&AtomicBool::new(false),Some(&folder)).is_err());
        fs::rename(d.path().join("part"),d.path().join("original")).unwrap();
        fs::create_dir(d.path().join("part")).unwrap();
        fs::write(d.path().join("part/new"),"needle").unwrap();
        assert!(folder.verify().is_err());
        assert!(ws.search_within("needle",Default::default(),&Default::default(),&OpenText::default(),100,&AtomicBool::new(false),Some(&folder)).is_err());
    }
    #[test]
    fn replacing_and_restoring_the_displayed_directory_never_redirects_enumeration_ignores_or_file_reads() {
        let d=tempfile::tempdir().unwrap();let root=d.path().join("root");let original=root.join("selected");
        fs::create_dir_all(original.join("sub")).unwrap();
        fs::write(original.join(".gitignore"),"omit.rs\n").unwrap();
        fs::write(original.join("sub/keep.rs"),"original bytes").unwrap();
        fs::write(original.join("sub/omit.rs"),"ignored").unwrap();
        let ws=Arc::new(Workspace::open(&root).unwrap());
        let f=SearchFolder::bind(ws.clone(),Path::new("selected")).unwrap();
        let filter=crate::path_filter::Filters::compile_within(&Default::default(),Some(&f)).unwrap();
        // Deterministically bracket the SAME walker and descriptor projection
        // used by search_prepared with a replace-then-restore pathname swap.
        filter.verify_folder(&ws).unwrap();
        let held=d.path().join("held");fs::rename(&original,&held).unwrap();
        fs::create_dir_all(original.join("sub")).unwrap();
        fs::write(original.join(".gitignore"),"keep.rs\n").unwrap();
        fs::write(original.join("sub/keep.rs"),"replacement bytes").unwrap();
        fs::write(original.join("sub/injected.rs"),"wrong directory").unwrap();
        let r=ws.walk_bounded(100,&AtomicBool::new(false),&filter,&[],&mut Default::default(),|entry,state,_,_|{
            if entry.path.extension().and_then(|e|e.to_str())==Some("rs"){
                let (base,rel)=filter.project(&ws,&entry.path);
                state.items.push((entry.path.clone(),base.read_text(rel).unwrap()));
            }
        }).unwrap();
        fs::rename(&original,d.path().join("replacement")).unwrap();fs::rename(&held,&original).unwrap();
        filter.verify_folder(&ws).unwrap();
        assert_eq!(r.items,vec![(PathBuf::from("selected/sub/keep.rs"),String::from("original bytes"))]);
    }
    #[test]
    fn existing_single_worker_targets_only_one_of_two_identically_named_project_paths() {
        let d=tempfile::tempdir().unwrap();
        let mut ws=Vec::new();
        for n in ["one","two"]{
            let root=d.path().join(n).join("project");fs::create_dir_all(root.join("src")).unwrap();
            fs::write(root.join("src/same.rs"),format!("{n} needle")).unwrap();
            ws.push(Arc::new(Workspace::open(root).unwrap()));
        }
        let roots=Arc::new(SearchRoots::new(ws.clone()).unwrap());
        let folder=SearchFolder::bind(ws[1].clone(),Path::new("src")).unwrap();
        let worker=WorkspaceSearch::new((*ws[0]).clone()).unwrap();
        let id=worker.submit_folder_text(Some(roots),"needle".into(),Default::default(),Default::default(),OpenText::default(),100,folder);
        let end=Instant::now()+Duration::from_secs(4);
        let reply=loop{if let Some(r)=worker.take_completion(){break r;}assert!(Instant::now()<end);thread::sleep(Duration::from_millis(2));};
        assert_eq!(reply.id(),id);
        let SearchCompletion::Scoped{result,..}=reply else{panic!("expected scoped result")};let r=result.unwrap();
        assert_eq!(r.hits.items.len(),1);assert_eq!(r.hits.items[0].root,1);
        assert_eq!(r.hits.items[0].hit.preview,"two needle");
    }
}
