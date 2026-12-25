//! In-memory working copies shadow their saved file for Find in Files. Use
//! only files owned by this exact approved workspace and never open an editor,
//! read the filesystem, flatten a rope or mutate a model to capture inputs.
use super::*;
use fe_workspace::{OpenRevision,OpenText};
use std::collections::HashMap;

fn version(t:&Tab)->Option<OpenRevision>{
    Some(OpenRevision{editor:t.id,instance:t.model.doc.instance_id(),revision:t.model.doc.revision(),identity:t.file_identity?})
}

impl App {
    pub(super) fn search_open_inputs(&self, roots:Option<&fe_workspace::SearchRoots>, folder:Option<&fe_workspace::SearchFolder>)->std::io::Result<OpenText>{
        let mut open=OpenText::default();
        for t in self.tabs.iter().filter(|t|t.model.doc.is_dirty()){
            let Some(path)=t.path.as_deref() else {continue;};
            let owner=if let Some(roots)=roots {
                self.multi_root.lexical_owner(path).filter(|ws|roots.roots().iter().any(|r|Arc::ptr_eq(ws,r)))
            }else{self.root.as_ref().filter(|w|path.starts_with(w.root())).cloned()};
            let Some(owner)=owner else{continue;};
            let Ok(relative)=path.strip_prefix(owner.root()) else{continue;};
            if folder.is_some_and(|f|!Arc::ptr_eq(f.owner(),&owner) || !relative.starts_with(f.relative())) {continue;}
            open.capture(&owner,relative,t.id,t.file_identity,&t.model.doc)?;
        }
        Ok(open)
    }

    pub(super) fn search_hit_owner_current(&self,hit:&Hit)->bool {
        if let Some((set,index))=&hit.origin {
            self.multi_root.search_roots().is_some_and(|current|Arc::ptr_eq(current,set)) &&
                set.roots().get(*index).is_some_and(|scope|Arc::ptr_eq(scope,&hit.scope)) &&
                self.multi_root.lexical_owner(&hit.scope.root().join(&hit.path)).is_some_and(|owner|Arc::ptr_eq(&owner,&hit.scope))
        }else{
            self.root.as_ref().is_some_and(|scope|Arc::ptr_eq(scope,&hit.scope))
        }
    }

    /// Build the dirty map once on publication, not per-hit on each frame.
    /// A new dirty copy also invalidates results previously read from disk.
    pub(super) fn publish_search_hits(&mut self, mut hits:Hits)->usize{
        let mut live=HashMap::new();
        for t in self.tabs.iter().filter(|t|t.model.doc.is_dirty()){
            if let Some(name)=t.path.as_deref(){
                live.entry(name).and_modify(|v|*v=None).or_insert_with(||version(t));
            }
        }
        let before=hits.len();
        hits.retain(|h|{
            if !self.search_hit_owner_current(h){return false;}
            match (h.open,live.get(h.scope.root().join(&h.path).as_path())) {
                (None,None)=>true,
                (Some(rev),Some(Some(now)))=>rev==*now,
                _=>false,
            }
        });
        let stale=before-hits.len();
        self.search_view.publish(hits);
        stale
    }

    /// Before activation, an unsaved result still has to name its captured
    /// editor and the same physical file under the still-approved directory.
    pub(super) fn search_hit_source_current(&self,hit:&Hit,path:&Path)->bool{
        let mut dirty=self.tabs.iter().filter(|t|t.path.as_deref()==Some(path) && t.model.doc.is_dirty());
        match (hit.open,dirty.next()){
            (None,None)=>true,
            (Some(rev),Some(tab))=>dirty.next().is_none() && version(tab)==Some(rev) &&
                match &hit.folder {Some(f)=>f.file_stamp(&hit.path),None=>hit.scope.file_stamp(&hit.path)}
                    .ok().map(|s|s.file_identity())==Some(rev.identity),
            _=>false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs,thread,time::{Duration,Instant}};
    fn finish(a:&mut App,c:&egui::Context){
        let end=Instant::now()+Duration::from_secs(5);
        while a.requested.is_some(){a.poll(c);assert!(Instant::now()<end,"{}",a.status);thread::sleep(Duration::from_millis(2));}
    }
    fn search(a:&mut App,c:&egui::Context,q:&str){
        a.search_view.query=q.into();a.run_search(false);finish(a,c);
    }
    fn edit(a:&mut App,s:&str){
        let t=&mut a.tabs[a.current.unwrap()];t.model.doc.replace_text(s);t.model.sync_small_mirror();
    }
    #[test]
    fn dirty_results_replace_disk_matches_and_expire_by_revision_not_just_line_bytes(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("a.rs");
        fs::write(&path,"saved-only needle\n").unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,Some(d.path().to_path_buf()));
        a.open(fs::canonicalize(&path).unwrap());let editor=a.tabs[a.current.unwrap()].id;
        a.act(Action::Search);edit(&mut a,"🦀 unsaved-only\r\nreal needle");
        search(&mut a,&c,"saved-only needle");assert!(a.search_view.hits.is_empty());
        search(&mut a,&c,"needle");assert_eq!(a.search_view.hits.len(),1);
        let h=a.search_view.hits[0].clone();assert_eq!(h.open.unwrap().editor,editor);
        assert_eq!(h.position,Some((2,6,6)));a.jump(h.clone());
        assert_eq!(a.select,Some((21,27)));
        edit(&mut a,"x unsaved-only\r\nreal needle");
        a.jump(h);assert!(a.select.is_none() && a.status.contains("changed since the search"));
        a.search_view.query="needle".into();a.run_search(false);
        edit(&mut a,"y unsaved-only\r\nreal needle");
        finish(&mut a,&c);assert!(a.search_view.hits.is_empty());
        assert!(a.status.contains("changed"),"{}",a.status);
        search(&mut a,&c,"needle");let h=a.search_view.hits[0].clone();
        fs::write(d.path().join("other"),"replaced").unwrap();fs::rename(d.path().join("other"),&path).unwrap();
        a.jump(h);assert!(a.select.is_none());assert_eq!(fs::read_to_string(&path).unwrap(),"replaced");
        assert_eq!(a.tabs[a.current.unwrap()].model.all(),"y unsaved-only\r\nreal needle");
    }
    #[test]
    fn replacement_document_with_the_same_tab_and_revision_cannot_inherit_a_search_result(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("a.rs");
        fs::write(&path,"baseline").unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,Some(d.path().to_owned()));
        a.open(fs::canonicalize(path).unwrap());edit(&mut a,"needle");a.act(Action::Search);
        search(&mut a,&c,"needle");let hit=a.search_view.hits[0].clone();
        let i=a.current.unwrap();let previous=hit.open.unwrap();
        a.tabs[i].model=model::Model::new("baseline".into());edit(&mut a,"needle");
        assert_eq!(a.tabs[i].model.doc.revision(),previous.revision);
        assert_ne!(a.tabs[i].model.doc.instance_id(),previous.instance);
        a.jump(hit);assert!(a.select.is_none() && a.status.contains("changed since the search"));
    }
    #[test]
    fn dirty_scoped_search_keeps_same_names_in_separate_approved_roots(){
        let d=tempfile::tempdir().unwrap();
        for name in ["one","two"]{fs::create_dir(d.path().join(name)).unwrap();fs::write(d.path().join(name).join("a.rs"),"disk needle").unwrap();}
        let manifest=d.path().join("both.code-workspace");
        fs::write(&manifest,r#"{"folders":[{"path":"one"},{"path":"two"}]}"#).unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,None);
        let root=a.multi_root.approve_fixture(&manifest,&[0,1]).unwrap();
        a.apply_workspace_event(multiroot_ui::Event::ActiveRoot(root));
        let path=fs::canonicalize(d.path().join("two/a.rs")).unwrap();a.open(path.clone());
        edit(&mut a,"unsaved needle");a.act(Action::Search);
        search(&mut a,&c,"needle");assert_eq!(a.search_view.hits.len(),2);
        let mut hits=a.search_view.hits.iter();
        let first=hits.next().unwrap();let second=hits.next().unwrap().clone();
        assert_eq!((first.preview.as_str(),first.open),("disk needle",None));
        assert_eq!(second.preview,"unsaved needle");assert_eq!(second.origin.as_ref().unwrap().1,1);
        a.jump(second);assert_eq!(a.tabs[a.current.unwrap()].path.as_ref(),Some(&path));assert_eq!(a.select,Some((8,14)));
        assert_eq!(fs::read_to_string(path).unwrap(),"disk needle");
    }
}
