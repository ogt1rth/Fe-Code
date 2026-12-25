//! Explorer's folder action, aligned with the pinned searchActionsFind.ts and
//! queryBuilder.resolveResourcesForSearchIncludes. The friendly include text
//! is not an authorization token and is never parsed into an absolute path.
use super::*;
use fe_workspace::{SearchFolder,SearchPathFilters,SearchRoots};

pub(super) struct Selected {
    label:String,
    folder:SearchFolder,
    roots:Option<Arc<SearchRoots>>,
}

fn escape(path:&str)->String{
    let mut s=String::with_capacity(path.len());
    for ch in path.chars(){if matches!(ch,'?'|'*'|'['|']'){s.push('[');s.push(ch);s.push(']');}else{s.push(ch);}}
    s
}

impl App {
    pub(in crate) fn find_in_explorer_folder(&mut self,owner:Arc<Workspace>,relative:&Path){
        let path=if relative.as_os_str().is_empty(){owner.root().to_path_buf()}else{owner.root().join(relative)};
        let roots=self.multi_root.search_roots().cloned();
        let label=if let Some(set)=&roots {
            let idx=set.roots().iter().position(|r|Arc::ptr_eq(r,&owner));
            let current=self.multi_root.lexical_owner(&path).is_some_and(|r|Arc::ptr_eq(&r,&owner));
            let Some(idx)=idx.filter(|_|current) else{self.status="Explorer search folder is no longer approved.".into();return;};
            let name=self.multi_root.search_root_label(idx).unwrap_or("");
            let unique=(0..set.roots().len()).filter(|i|self.multi_root.search_root_label(*i)==Some(name)).count()==1;
            if !unique {escape(&path.to_string_lossy())}
            else if relative.as_os_str().is_empty(){escape(&format!("./{name}"))}
            else {escape(&format!("./{name}/{}",relative.display()))}
        }else{
            if !self.root.as_ref().is_some_and(|r|Arc::ptr_eq(r,&owner)){
                self.status="Explorer search folder is no longer open.".into();return;
            }
            if relative.as_os_str().is_empty(){String::new()}else{escape(&format!("./{}",relative.display()))}
        };
        if label.len()>fe_workspace::MAX_FILTER_BYTES{
            self.status="This folder name is too long for the Search include field.".into();return;
        }
        let folder=match SearchFolder::bind(owner,relative){Ok(f)=>f,Err(e)=>{self.status=e.to_string();return;}};
        let seed=self.selected_search_seed(&self.ui_ctx);
        self.stop_job();
        self.act(Action::Search);
        self.search_view.resume=false;
        self.search_view.clear_results();
        self.search_view.details |= !label.is_empty();
        self.search_paths.include.clone_from(&label);
        self.search_view.folder=Some(Selected{label,folder,roots});
        if let Some(query)=seed {self.search_view.query=query;}
        if !self.search_view.query.is_empty(){self.run_search(false);}
    }

    pub(in crate) fn open_folder_match(&mut self,folder:&SearchFolder,path:&Path,relative:&Path)->Result<(),String>{
        self.watched_dirty=true;
        let stamp=folder.file_stamp(relative).map_err(|e|e.to_string())?;
        let identity=stamp.file_identity();
        if let Some(i)=self.copy_at(Some(path),Some(identity)).map_err(|e|e.to_string())?{
            if self.tabs[i].path.as_deref()!=Some(path) || self.tabs[i].file_identity!=Some(identity) {
                return Err("The selected search file no longer names the same editor.".into());
            }
        }
        self.open_copy(Some(path),Some(identity),|id|{
            let opened=folder.read_document_matching(relative,&stamp)?;
            Tab::from_stamped(id,path.to_owned(),opened)
        })
            .map(|_|()).map_err(|e|e.to_string())
    }

    /// The exact folder remains bound across query, options and exclude
    /// changes. Editing the include field starts a new ordinary glob query.
    pub(in crate) fn search_input_scope(&mut self)->Result<(SearchPathFilters,Option<SearchFolder>),String>{
        self.drop_edited_search_folder();
        let mut paths=self.search_paths.clone();
        let Some(selected)=&self.search_view.folder else{return Ok((paths,None));};
        let applicable=match (&selected.roots,self.multi_root.search_roots()){
            (Some(a),Some(b))=>Arc::ptr_eq(a,b),
            (None,None)=>self.root.as_ref().is_some_and(|r|Arc::ptr_eq(r,selected.folder.owner())),
            _=>false,
        };
        if !applicable{return Err("The original Find in Folder scope is unavailable. Choose the folder again.".into());}
        paths.include.clear(); // label may contain globs, comma, or an absolute display path
        Ok((paths,Some(selected.folder.clone())))
    }
    pub(in crate) fn drop_edited_search_folder(&mut self){
        if self.search_view.folder.as_ref().is_some_and(|f|f.label!=self.search_paths.include){
            self.search_view.folder=None;
        }
    }
    pub(in crate) fn published_search_folder(&self)->Option<SearchFolder>{
        self.search_view.folder.as_ref().map(|selected|selected.folder.clone())
    }
    pub(in crate) fn selected_search_folder_label(&self)->Option<&str>{
        self.search_view.folder.as_ref().map(|s|s.label.as_str()).filter(|s|!s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs,thread,time::{Duration,Instant}};
    fn frame(a:&mut App,c:&egui::Context,events:Vec<egui::Event>)->egui::FullOutput{
        c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1080.,710.))),events,..Default::default()},|c|a.draw(c))
    }
    fn point(a:&mut App,c:&egui::Context,label:&str,last:bool)->Pos2{
        let end=Instant::now()+Duration::from_secs(5);
        loop {
            let out=frame(a,c,vec![]);
            let mut positions=out.shapes.iter().filter_map(|s|{
                let egui::Shape::Text(t)=&s.shape else{return None;};let center=s.shape.visual_bounding_rect().center();
                (t.galley.text()==label && s.clip_rect.contains(center)).then_some(center)
            }).collect::<Vec<_>>();
            positions.sort_by(|a,b|a.y.total_cmp(&b.y));
            if let Some(p)=if last{positions.last()}else{positions.first()}{return *p;}
            assert!(Instant::now()<end,"Missing {label:?}: {}",a.status);thread::sleep(Duration::from_millis(2));
        }
    }
    fn click(a:&mut App,c:&egui::Context,label:&str,last:bool,button:egui::PointerButton){
        let pos=point(a,c,label,last);
        for pressed in [true,false]{frame(a,c,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button,pressed,modifiers:egui::Modifiers::NONE}]);}
    }
    fn menu(a:&mut App,c:&egui::Context,label:&str,last:bool){
        click(a,c,label,last,egui::PointerButton::Secondary);
        click(a,c,"Find in Folder...",false,egui::PointerButton::Primary);
    }
    fn finish(a:&mut App,c:&egui::Context){
        let end=Instant::now()+Duration::from_secs(4);
        while a.requested.is_some(){frame(a,c,vec![]);assert!(Instant::now()<end);thread::sleep(Duration::from_millis(2));}
    }
    #[test]
    fn real_explorer_folder_menu_escapes_the_label_and_refuses_replaced_directory(){
        let d=tempfile::tempdir().unwrap();
        let folder=d.path().join("lib[1],x");fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.rs"),"needle selected").unwrap();
        fs::write(d.path().join("sibling.rs"),"needle other").unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,Some(d.path().to_owned()));
        a.search_view.query="needle".into();a.search_options.match_case=true;a.search_paths.exclude="*.md".into();
        menu(&mut a,&c,"lib[1],x",false);finish(&mut a,&c);
        assert!(a.mode==Mode::Search && a.search_view.details && a.search_options.match_case);
        assert_eq!(a.search_paths.include,"./lib[[]1[]],x");assert_eq!(a.search_paths.exclude,"*.md");
        assert_eq!(a.search_view.hits.len(),1);
        let hit=a.search_view.hits[0].clone();assert_eq!(hit.path,Path::new("lib[1],x/a.rs"));
        fs::rename(&folder,d.path().join("held")).unwrap();fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.rs"),"needle selected").unwrap();
        a.jump(hit);assert!(a.select.is_none() && a.tabs.is_empty());
        assert!(a.status.contains("folder changed"));
        a.run_search(false);finish(&mut a,&c);assert!(a.search_view.hits.is_empty(),"never broaden after replacement");
        a.folder(d.path().to_owned());
        assert!(a.search_view.folder.is_none() && a.search_paths.include.is_empty(),
            "new workspace releases the handle and must not reinterpret its generated label as a glob");
    }
    #[test]
    fn inactive_duplicate_named_root_context_targets_only_that_group_without_activating_it(){
        let d=tempfile::tempdir().unwrap();
        for n in ["one","two"]{fs::create_dir(d.path().join(n)).unwrap();fs::write(d.path().join(n).join("same.rs"),format!("{n} needle")).unwrap();}
        let manifest=d.path().join("both.code-workspace");
        fs::write(&manifest,r#"{"folders":[{"path":"one","name":"Same"},{"path":"two","name":"Same"}]}"#).unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,None);
        let first=a.multi_root.approve_fixture(&manifest,&[0,1]).unwrap();
        a.apply_workspace_event(multiroot_ui::Event::ActiveRoot(first.clone()));
        a.search_view.query="needle".into();menu(&mut a,&c,"Same",true);finish(&mut a,&c);
        assert!(a.root.as_ref().is_some_and(|r|Arc::ptr_eq(r,&first.workspace)));
        assert_eq!(a.search_paths.include,fs::canonicalize(d.path().join("two")).unwrap().to_string_lossy());
        assert_eq!(a.search_view.hits.len(),1);assert_eq!(a.search_view.hits[0].preview,"two needle");
        assert_eq!(a.search_view.hits[0].origin.as_ref().unwrap().1,1);
        a.search_paths.include="*.rs".into();a.run_search(false);finish(&mut a,&c);
        assert!(a.search_view.folder.is_none());assert_eq!(a.search_view.hits.len(),2,"an explicitly edited include returns to ordinary glob search");
    }
}
