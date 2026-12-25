//! A reviewed single-file Search replacement is an in-memory editor edit.
//! No Save, patch, rename, or other disk mutation API is available here.
use super::*;
use fe_workspace::{FileStamp,OpenedText,replace_preview::{FileReplacePreview,MAX_REPLACE_FILE}};
use std::{sync::{atomic::{AtomicBool,Ordering},mpsc::{Receiver,TryRecvError}},time::Duration};

#[derive(Clone)]
struct Resource {owner:Arc<Workspace>,path:PathBuf,folder:Option<fe_workspace::SearchFolder>,set:Option<(Arc<fe_workspace::SearchRoots>,usize)>}
impl Resource {
    fn approved(&self,a:&App)->Result<(),String>{
        let current=match &self.set {
            Some((set,n))=>a.multi_root.search_roots().is_some_and(|r|Arc::ptr_eq(r,set))
                && set.roots().get(*n).is_some_and(|r|Arc::ptr_eq(r,&self.owner)),
            None=>!a.multi_root.is_active() && a.root.as_ref().is_some_and(|r|Arc::ptr_eq(r,&self.owner)),
        };
        if !current{return Err("The approved workspace changed. Preview the file again.".into());}
        if let Some(folder)=&self.folder{
            if !Arc::ptr_eq(folder.owner(),&self.owner)||!self.path.starts_with(folder.relative()){return Err("The file is outside the selected search folder.".into());}
            folder.verify().map_err(|e|e.to_string())?;
        }
        a.verify_resource_root(&self.owner)?;
        if self.set.is_some() {
            let current=a.multi_root.workspace_for_path(&self.abs())?.ok_or("The approved file owner is no longer available.")?;
            if !Arc::ptr_eq(&current,&self.owner) {return Err("The file now belongs to a different approved folder.".into());}
        }
        Ok(())
    }
    fn abs(&self)->PathBuf{self.owner.root().join(&self.path)}
    fn read(&self,prior:Option<FileStamp>)->Result<OpenedText,String>{
        if let Some(folder)=&self.folder{folder.verify().map_err(|e|e.to_string())?;}
        tree_loader::verify_held_root(&self.owner)?;
        let stamp=match &self.folder {
            Some(f)=>f.file_stamp(&self.path),None=>self.owner.file_stamp(&self.path),
        }.map_err(|e|e.to_string())?;
        if prior.is_some_and(|s|s!=stamp){return Err("The file changed or was replaced. Preview it again.".into());}
        if stamp.len_bytes()>MAX_REPLACE_FILE as u64{return Err("Replace preview is limited to 1 MiB per file.".into());}
        let opened=match &self.folder {
            Some(f)=>f.read_document_matching(&self.path,&stamp),None=>self.owner.read_document_matching(&self.path,&stamp),
        }.map_err(|e|e.to_string())?;
        tree_loader::verify_held_root(&self.owner)?;
        if let Some(folder)=&self.folder {folder.verify().map_err(|e|e.to_string())?;}
        Ok(opened)
    }
}

#[derive(Clone,Copy,PartialEq,Eq)]
struct CopyKey {id:u64,rev:u64,identity:(u64,u64)}
struct Snapshot {key:CopyKey, source:fe_buffer::Snapshot, saved:Arc<fe_buffer::Snapshot>}
struct Review {resource:Resource,stamp:FileStamp,disk:Arc<str>,key:Option<CopyKey>,plan:FileReplacePreview}
enum Ready {Preview(Review),Validated(Review,Option<u64>)}
type Ticket=Receiver<Result<Ready,String>>;

#[derive(Default)]
pub(super) struct ReplaceUi {
    pub(super) expanded:bool,
    pub(super) text:String,
    pub(super) preserve:bool,
    busy:Arc<AtomicBool>,
    pending:Option<Ticket>,
    review:Option<Review>,
    note:String,
}
impl ReplaceUi {
    pub(super) fn working(&self)->bool{self.busy.load(Ordering::Acquire)}
    pub(super) fn invalidate(&mut self){self.review=None;self.pending=None;self.note.clear();}
    pub(super) fn reset(&mut self){self.invalidate();self.expanded=false;self.preserve=false;self.text.clear();}
    fn launch(&mut self,ctx:&egui::Context,task:impl FnOnce()->Result<Ready,String>+Send+'static)->Result<(),String>{
        if self.busy.swap(true,Ordering::AcqRel){return Err("The previous file check is still finishing; try again.".into());}
        let (tx,rx)=std::sync::mpsc::sync_channel(1);
        let busy=self.busy.clone();let ctx=ctx.clone();
        if let Err(e)=std::thread::Builder::new().name("fe-replace-preview".into()).spawn(move||{
            struct Release(Arc<AtomicBool>);
            impl Drop for Release{fn drop(&mut self){self.0.store(false,Ordering::Release);}}
            let release=Release(busy);let answer=task();drop(release);
            let _=tx.send(answer);ctx.request_repaint();
        }){self.busy.store(false,Ordering::Release);return Err(e.to_string());}
        self.pending=Some(rx);Ok(())
    }
    fn done(&mut self)->Option<Result<Ready,String>>{
        let result=match self.pending.as_ref()?.try_recv(){
            Ok(v)=>v,Err(TryRecvError::Empty)=>return None,
            Err(TryRecvError::Disconnected)=>Err("The file check did not finish.".into())
        };self.pending=None;Some(result)
    }
}

fn same<'a>(chunks:impl Iterator<Item=&'a str>,text:&str)->bool{
    let mut bytes=text.as_bytes();
    for s in chunks {
        let Some(tail)=bytes.strip_prefix(s.as_bytes()) else {return false;};bytes=tail;
    }
    bytes.is_empty()
}
fn key(tab:&Tab)->Result<CopyKey,String>{
    Ok(CopyKey{id:tab.id,rev:tab.model.doc.revision(),identity:tab.file_identity.ok_or("The editor has no verified disk identity.")?})
}

impl App {
    pub(super) fn selected_search_seed(&self,c:&egui::Context)->Option<String>{
        self.current.and_then(|i|self.tabs.get(i)).and_then(|t|{
            let (a,b)=self.active_input_selection(c,false);
            if a==b{return None;}
            let from=t.model.doc.char_to_byte(a.min(b)).ok()?;
            let to=t.model.doc.char_to_byte(a.max(b)).ok()?;
            if to-from>4096{return None;}
            let text=t.model.doc.text_in_bytes(from..to).ok()?;
            (!text.is_empty() && !text.contains(['\r','\n'])).then_some(text)
        })
    }
    /// SearchActionsNav.findOrReplaceInFiles(true): expand the real folder
    /// search widget, seed from an explicit editor selection (not a word under
    /// the caret), and move focus to the replacement only when a seed exists.
    pub(in crate) fn open_replace_in_files(&mut self) {
        let c=self.ui_ctx.clone();
        let seed=self.selected_search_seed(&c);
        self.act(Action::Search);
        self.search_view.replace.expanded=true;
        let seeded=seed.is_some();
        if let Some(text)=seed {
            if self.search_view.query!=text {
                self.search_view.query=text;
                self.run_search(false);
            }
        }
        self.focus=false;self.focus_editor=false;
        let (id,count)=if seeded {("fe.search.replace.text",self.search_view.replace.text.chars().count())}
            else {("fe.search.pattern",self.search_view.query.chars().count())};
        let id=egui::Id::new(id);
        let mut state=egui::TextEdit::load_state(&c,id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0),egui::text::CCursor::new(count))));
        egui::TextEdit::store_state(&c,id,state);
        c.memory_mut(|m|m.request_focus(id));
        c.request_repaint();
    }
    pub(super) fn preview_replace_file(&mut self,index:usize){
        let result=(||->Result<(),String>{
            let hit=self.search_view.hits.get(index).ok_or("No current file result.")?;
            let resource=Resource{owner:hit.scope.clone(),folder:hit.folder.clone(),path:hit.path.clone(),set:hit.origin.clone()};
            resource.approved(self)?;
            let abs=resource.abs();
            let open=self.tabs.iter().find(|t|t.path.as_deref()==Some(abs.as_path())).map(|t|->Result<Snapshot,String>{
                if t.model.doc.len_bytes()>MAX_REPLACE_FILE{return Err("The open buffer exceeds the 1 MiB preview limit.".into());}
                Ok(Snapshot{key:key(t)?,source:t.model.doc.snapshot(),saved:t.saved.clone().ok_or("No exact saved baseline for this editor.")?})
            }).transpose()?;
            let query=self.search_view.query.clone();
            let opt=self.search_options;
            let replacement=self.search_view.replace.text.clone();
            let preserve=self.search_view.replace.preserve;
            self.search_view.replace.invalidate();
            self.search_view.replace.note="Reading complete file for review…".into();
            self.search_view.replace.launch(&self.ui_ctx,move||{
                let opened=resource.read(None)?;
                let disk:Arc<str>=Arc::from(opened.text);
                let (source,key)=if let Some(copy)=open {
                    if copy.key.identity!=opened.stamp.file_identity() || !copy.saved.matches(&disk){
                        return Err("Disk no longer matches the editor’s saved baseline. Nothing changed.".into());
                    }
                    (Arc::from(copy.source.chunks().collect::<String>()),Some(copy.key))
                } else {(disk.clone(),None)};
                let plan=FileReplacePreview::build_with_case(source,&query,&replacement,opt,preserve).map_err(|e|e.to_string())?;
                Ok(Ready::Preview(Review{resource,stamp:opened.stamp,disk,key,plan}))
            })
        })();
        if let Err(e)=result{self.search_view.replace.note=e;}
    }

    fn matching_copy(&self,r:&Review)->Result<Option<usize>,String>{
        r.resource.approved(self)?;
        let abs=r.resource.abs();
        let i=self.copy_at(Some(&abs),Some(r.stamp.file_identity())).map_err(|e|e.to_string())?;
        match (r.key,i) {
            (None,None)=>Ok(None),
            (Some(expected),Some(i))=>{
                let t=&self.tabs[i];
                if t.path.as_deref()!=Some(abs.as_path()) || key(t)?!=expected ||
                    !same(t.model.doc.chunks(),r.plan.source()) || !t.saved.as_ref().is_some_and(|s|s.matches(&r.disk)){
                    return Err("The open editor changed since preview. Your edits were kept; preview again.".into());
                }
                Ok(Some(i))
            }
            _=>Err("The file opened, closed, or has an open alias since preview. No edit applied.".into())
        }
    }
    fn apply_reviewed(&mut self,r:Review)->Result<(),String>{
        if self.edit_options().read_only{return Err("The editor is read-only; no edit applied.".into());}
        let current=self.matching_copy(&r)?;
        if r.resource.owner.file_stamp(&r.resource.path).map_err(|e|e.to_string())?!=r.stamp {
            return Err("The file changed after validation. Preview again.".into());
        }
        let index=if let Some(i)=current {
            self.focus_copy_checked(i).map_err(|e|e.to_string())?;i
        } else {
            let abs=r.resource.abs();
            let opened=OpenedText{text:r.disk.to_string(),stamp:r.stamp};
            let identity=r.stamp.file_identity();
            let added=self.open_copy(Some(&abs),Some(identity),|id|Tab::from_stamped(id,abs.clone(),opened)).map_err(|e|e.to_string())?;
            if !added{return Err("An open copy already exists. No edit applied.".into());}
            self.current.ok_or("The reviewed file did not open.")?
        };
        let t=&mut self.tabs[index];
        if t.path.as_deref()!=Some(r.resource.abs().as_path()) || t.file_identity!=Some(r.stamp.file_identity()) || !same(t.model.doc.chunks(),r.plan.source()){
            return Err("Editor content does not match the reviewed file. No edit applied.".into());
        }
        let (span,insert)=r.plan.splice();
        t.model.doc.replace_bytes(span,insert).map_err(|e|e.to_string())?;
        t.model.sync_small_mirror();
        self.focus_editor=true;
        self.status=format!("Replaced {} matches in the editor. File has not been saved; Search results still reflect disk.",r.plan.matches);
        self.search_view.replace.note=self.status.clone();
        Ok(())
    }
    fn start_reviewed_apply(&mut self){
        let Some(r)=self.search_view.replace.review.take() else{return};
        let result=(||->Result<(),String>{
            self.matching_copy(&r)?;
            if self.edit_options().read_only{return Err("The editor is read-only; no edit applied.".into());}
            let active=self.current.and_then(|i|self.tabs.get(i)).map(|t|t.id);
            self.search_view.replace.note="Checking the reviewed file before applying…".into();
            self.search_view.replace.launch(&self.ui_ctx,move||{
                let opened=r.resource.read(Some(r.stamp))?;
                if opened.text.as_str()!=&*r.disk{return Err("Disk content no longer matches this preview. No edit applied.".into());}
                Ok(Ready::Validated(r,active))
            })
        })();if let Err(e)=result{self.search_view.replace.note=e;}
    }
    pub(in crate) fn poll_replace_review(&mut self,c:&egui::Context){
        if self.search_view.replace.pending.is_none(){return;}
        if !self.side || self.mode!=Mode::Search || self.palette.is_some() || self.pending.is_some() ||
            self.fs_prompt.is_some() || self.multi_root.preview_visible() || self.prefs.settings_open() || self.language.tools_open() || self.key_sheet {
            self.search_view.replace.invalidate();
            return;
        }
        if let Some(answer)=self.search_view.replace.done(){
            let result=match answer{
                Ok(Ready::Preview(r))=>self.matching_copy(&r).map(|_|{self.search_view.replace.note.clear();self.search_view.replace.review=Some(r);}),
                Ok(Ready::Validated(r,active))=>{
                    if self.current.and_then(|i|self.tabs.get(i)).map(|t|t.id)!=active {
                        Err("The active editor changed before apply. Nothing was edited.".into())
                    } else {self.apply_reviewed(r)}
                },Err(e)=>Err(e)
            };if let Err(err)=result{self.search_view.replace.note=err;}
        }
        if self.search_view.replace.pending.is_some(){c.request_repaint_after(Duration::from_millis(40));}
    }
    pub(super) fn show_replace_review(&mut self,ui:&mut egui::Ui){
        let p=self.theme.palette();
        if self.search_view.replace.pending.is_some() && theme_ui::button(ui,p,"Cancel file check",theme_ui::ButtonKind::Secondary,true).clicked() {
            self.search_view.replace.invalidate();
        }
        if !self.search_view.replace.note.is_empty(){ui.label(egui::RichText::new(&self.search_view.replace.note).small());}
        let Some(r)=&self.search_view.replace.review else{return;};
        let name=r.resource.abs();let mut open=true;
        let (mut apply,mut cancel)=(false,false);
        egui::Window::new("Replace Preview").id(egui::Id::new("fe.search.replace.preview"))
            .open(&mut open).collapsible(false).default_width(580.)
            .frame(egui::Frame::none().fill(p.widget).rounding(6.).stroke(Stroke::new(1.,p.control_edge))
                .inner_margin(egui::Margin::same(12.))).show(ui.ctx(),|w|{
            w.label(egui::RichText::new(name.display().to_string()).size(13.).strong().color(p.fg));
            w.label(format!("{} matches in this file. Apply makes one undoable editor change. Nothing is saved to disk.",r.plan.matches));
            egui::ScrollArea::vertical().max_height(320.).show(w,|w|{
                for line in &r.plan.lines {
                    w.small(format!("Line {}",line.number));
                    for (marker,s,fill) in [('−',&r.plan.source()[line.before.clone()],p.diff_removed_line),('+',line.after.as_str(),p.diff_added_line)] {
                        egui::Frame::none().fill(fill).inner_margin(egui::Margin::symmetric(8.,2.)).show(w,|w|{
                            w.set_min_width(w.available_width());
                            w.add(egui::Label::new(egui::RichText::new(format!("{marker} {s}")).monospace().color(p.editor_fg)).wrap());
                        });
                    }
                }
            });
            w.horizontal(|w|{
                cancel=theme_ui::button_on(w,p,p.widget,"Cancel",theme_ui::ButtonKind::Secondary,true).clicked();
                apply=theme_ui::button_on(w,p,p.widget,"Apply to Editor",theme_ui::ButtonKind::Primary,true).clicked();
            });
        });
        if !open||cancel{self.search_view.replace.review=None;}
        else if apply{self.start_reviewed_apply();}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs,thread,time::Instant};
    fn update(a:&mut App,c:&egui::Context){
        a.poll_replace_review(c);
        let _=c.run(egui::RawInput::default(),|c|{egui::CentralPanel::default().show(c,|ui|a.show_replace_review(ui));});
    }
    fn wait(a:&mut App,c:&egui::Context){
        let until=Instant::now()+Duration::from_secs(5);
        while a.search_view.replace.pending.is_some(){update(a,c);assert!(Instant::now()<until);thread::sleep(Duration::from_millis(2));}
    }
    fn setup(tmp:&Path,c:&egui::Context)->App {
        let mut a=App::new(c,Some(tmp.to_owned()));a.act(Action::Search);
        a.search_view.query="cat".into();a.run_search(false);
        let until=Instant::now()+Duration::from_secs(5);
        while a.requested.is_some(){a.poll(c);assert!(Instant::now()<until);thread::sleep(Duration::from_millis(2));}
        assert!(!a.search_view.hits.is_empty());a.search_view.replace.expanded=true;a.search_view.replace.text="fox".into();a
    }
    #[test]
    fn reviewed_closed_file_applies_one_dirty_undo_edit_without_writing_disk(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("a.rs");fs::write(&path,"cat\r\ncat!").unwrap();
        let c=egui::Context::default();let mut a=setup(d.path(),&c);
        a.preview_replace_file(0);wait(&mut a,&c);
        assert!(a.search_view.replace.review.is_some(),"{}",a.search_view.replace.note);
        assert!(a.tabs.is_empty());assert_eq!(fs::read_to_string(&path).unwrap(),"cat\r\ncat!");
        a.start_reviewed_apply();wait(&mut a,&c);
        let t=&mut a.tabs[a.current.unwrap()];
        assert_eq!(t.model.all(),"fox\r\nfox!");
        assert!(t.model.doc.is_dirty());
        t.model.history(false);
        assert_eq!(t.model.all(),"cat\r\ncat!");
        assert_eq!(fs::read_to_string(&path).unwrap(),"cat\r\ncat!");
    }
    #[test]
    fn preview_uses_dirty_editor_and_refuses_later_revision_without_touching_it(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("a.rs");fs::write(&path,"cat").unwrap();
        let c=egui::Context::default();let mut a=setup(d.path(),&c);a.open(fs::canonicalize(&path).unwrap());
        let i=a.current.unwrap();a.tabs[i].model.doc.replace_bytes(0..0,"my ").unwrap();a.tabs[i].model.sync_small_mirror();
        a.preview_replace_file(0);wait(&mut a,&c);
        assert_eq!(a.search_view.replace.review.as_ref().unwrap().plan.source(),"my cat");
        a.tabs[i].model.doc.replace_bytes(0..0,"new ").unwrap();a.tabs[i].model.sync_small_mirror();
        a.start_reviewed_apply();wait(&mut a,&c);
        assert!(a.search_view.replace.note.contains("changed since preview"),"{}",a.search_view.replace.note);
        assert_eq!(a.tabs[i].model.all(),"new my cat");
        assert_eq!(fs::read_to_string(&path).unwrap(),"cat");
    }
    #[test]
    fn same_content_replacement_or_workspace_reapproval_drops_authority(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("a.rs");fs::write(&path,"cat").unwrap();
        let c=egui::Context::default();let mut a=setup(d.path(),&c);
        a.preview_replace_file(0);wait(&mut a,&c);
        fs::write(d.path().join("new"),"cat").unwrap();fs::rename(d.path().join("new"),&path).unwrap();
        a.start_reviewed_apply();wait(&mut a,&c);
        assert!(a.search_view.replace.note.contains("changed")||a.search_view.replace.note.contains("replaced"));
        assert!(a.tabs.is_empty());assert_eq!(fs::read_to_string(path).unwrap(),"cat");
        a.preview_replace_file(0);wait(&mut a,&c);assert!(a.search_view.replace.review.is_some());
        a.folder(d.path().to_path_buf());a.start_reviewed_apply();wait(&mut a,&c);
        assert!(a.tabs.is_empty());
    }
    #[test]
    fn inactive_folder_receipt_cannot_be_redirected_to_a_same_named_active_file() {
        let d=tempfile::tempdir().unwrap();
        for n in ["one","two"]{fs::create_dir(d.path().join(n)).unwrap();fs::write(d.path().join(n).join("a.rs"),format!("{n} cat")).unwrap();}
        let manifest=d.path().join("both.code-workspace");
        fs::write(&manifest,r#"{"folders":[{"path":"one"},{"path":"two"}]}"#).unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,None);
        let root=a.multi_root.approve_fixture(&manifest,&[0,1]).unwrap();
        a.apply_workspace_event(multiroot_ui::Event::ActiveRoot(root));
        a.act(Action::Search);a.search_view.query="cat".into();a.run_search(false);
        let until=Instant::now()+Duration::from_secs(5);
        while a.requested.is_some(){a.poll(&c);assert!(Instant::now()<until);thread::sleep(Duration::from_millis(2));}
        let other=a.search_view.hits.iter().position(|h|h.origin.as_ref().is_some_and(|(_,i)|*i==1)).unwrap();
        a.search_view.replace.text="fox".into();a.preview_replace_file(other);wait(&mut a,&c);
        assert!(a.search_view.replace.review.is_some(),"{}",a.search_view.replace.note);
        a.start_reviewed_apply();wait(&mut a,&c);
        let t=&a.tabs[a.current.unwrap()];
        assert_eq!(t.model.all(),"two fox");
        assert_eq!(t.path,Some(fs::canonicalize(d.path().join("two/a.rs")).unwrap()));
        assert_eq!(fs::read_to_string(d.path().join("one/a.rs")).unwrap(),"one cat");
        assert_eq!(fs::read_to_string(d.path().join("two/a.rs")).unwrap(),"two cat");
    }

    fn frame(a:&mut App,c:&egui::Context,events:Vec<egui::Event>)->egui::FullOutput {
        c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1100.,720.))),events,..Default::default()},|c|a.draw(c))
    }
    fn shape_pos(out:&egui::FullOutput,label:&str)->Option<Pos2>{
        out.shapes.iter().filter_map(|s|match &s.shape{
            egui::Shape::Text(t) if t.galley.text()==label=>{
                let p=s.shape.visual_bounding_rect().center();s.clip_rect.contains(p).then_some(p)
            },_=>None
        }).min_by(|a,b|a.y.total_cmp(&b.y))
    }
    fn click(a:&mut App,c:&egui::Context,p:Pos2){
        for pressed in [true,false] {
            frame(a,c,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
        }
    }
    #[test]
    fn native_replace_disclosure_preview_and_explicit_apply_are_distinct_pointer_actions(){
        let d=tempfile::tempdir().unwrap();let p=d.path().join("a.rs");fs::write(&p,"cat").unwrap();
        let c=egui::Context::default();let mut a=setup(d.path(),&c);
        a.search_view.replace.expanded=false;a.search_view.replace.text.clear();
        let init=frame(&mut a,&c,vec![]);
        let chevron=workbench_icons::glyph("chevron-right").unwrap().to_string();
        click(&mut a,&c,shape_pos(&init,&chevron).expect("replace disclosure"));
        assert!(a.search_view.replace.expanded);
        let before=frame(&mut a,&c,vec![]);
        click(&mut a,&c,shape_pos(&before,"Replace").unwrap());
        let typed=frame(&mut a,&c,vec![egui::Event::Text("dog".into())]);
        assert_eq!(a.search_view.replace.text,"dog");
        let group=shape_pos(&typed,"a.rs").unwrap();
        let over=frame(&mut a,&c,vec![egui::Event::PointerMoved(group)]);
        let preview=workbench_icons::glyph("replace").unwrap().to_string();
        click(&mut a,&c,shape_pos(&over,&preview).expect("preview action on file group"));
        let end=Instant::now()+Duration::from_secs(5);
        let button=loop {
            let out=frame(&mut a,&c,vec![]);
            if let Some(btn)=shape_pos(&out,"Apply to Editor"){break btn;}
            assert!(Instant::now()<end,"{}",a.search_view.replace.note);
            thread::sleep(Duration::from_millis(2));
        };
        assert!(a.tabs.is_empty());assert_eq!(fs::read_to_string(&p).unwrap(),"cat");
        click(&mut a,&c,button);
        while a.current.is_none(){
            frame(&mut a,&c,vec![]);assert!(Instant::now()<end,"{}",a.search_view.replace.note);thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(a.tabs[a.current.unwrap()].model.all(),"dog");
        assert_eq!(fs::read_to_string(p).unwrap(),"cat");
    }

    #[test]
    fn changing_editors_after_approval_discards_late_apply(){
        let d=tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.rs"),"cat").unwrap();
        fs::write(d.path().join("b.rs"),"unrelated").unwrap();
        let c=egui::Context::default();let mut a=setup(d.path(),&c);
        a.preview_replace_file(0);wait(&mut a,&c);
        a.start_reviewed_apply();a.open(fs::canonicalize(d.path().join("b.rs")).unwrap());wait(&mut a,&c);
        assert_eq!(a.tabs.len(),1);assert_eq!(a.tabs[a.current.unwrap()].model.all(),"unrelated");
        assert!(a.search_view.replace.note.contains("active editor changed"));
        assert_eq!(fs::read_to_string(d.path().join("a.rs")).unwrap(),"cat");
    }

    #[test]
    fn command_shift_h_uses_registered_replace_action_and_goes_to_real_inputs() {
        let d=tempfile::tempdir().unwrap();let path=d.path().join("a.rs");fs::write(&path,"cat dog").unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,Some(d.path().into()));
        a.side=false;a.search_view.query="old".into();
        frame(&mut a,&c,vec![]);
        let key=||egui::Event::Key{key:Key::H,physical_key:Some(Key::H),pressed:true,repeat:false,modifiers:egui::Modifiers::COMMAND|egui::Modifiers::SHIFT};
        let shortcut=|a:&mut App| {
            let modifiers=egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
            let _=c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1100.,720.))),
                modifiers,events:vec![key()],..Default::default()},|c|a.draw(c));
        };
        assert_eq!(Action::ReplaceInFiles.id(),"workbench.action.replaceInFiles");
        shortcut(&mut a);
        assert!(a.side && a.mode==Mode::Search && a.search_view.replace.expanded);
        assert!(c.memory(|m|m.has_focus(egui::Id::new("fe.search.pattern"))));
        frame(&mut a,&c,vec![egui::Event::Text("needle".into())]);
        assert_eq!(a.search_view.query,"needle");
        a.open(fs::canonicalize(path).unwrap());a.select=Some((0,3));a.focus_editor=true;
        frame(&mut a,&c,vec![]);frame(&mut a,&c,vec![]);
        let (start,end)=a.active_input_selection(&c,false);assert_eq!((start.min(end),start.max(end)),(0,3));
        shortcut(&mut a);
        assert_eq!(a.search_view.query,"cat");
        assert!(c.memory(|m|m.has_focus(egui::Id::new("fe.search.replace.text"))));
        frame(&mut a,&c,vec![egui::Event::Text("fox".into())]);
        assert_eq!(a.search_view.replace.text,"fox");
    }

    #[test]
    fn preserve_case_control_and_regex_worker_build_one_reviewed_capture_edit() {
        let d=tempfile::tempdir().unwrap();let p=d.path().join("a.rs");fs::write(&p,"cat=2 CAT=3 Cat=4").unwrap();
        let c=egui::Context::default();let mut a=setup(d.path(),&c);
        a.search_options.regex=true;a.search_view.query=r"(cat)=(\d+)".into();a.search_view.replace.text="$2-new".into();
        a.run_search(false);
        let until=Instant::now()+Duration::from_secs(5);
        while a.requested.is_some(){frame(&mut a,&c,vec![]);assert!(Instant::now()<until);thread::sleep(Duration::from_millis(2));}
        assert_eq!(a.search_view.hits.len(),3);
        let out=frame(&mut a,&c,vec![]);
        let glyph=workbench_icons::glyph("preserve-case").unwrap().to_string();
        click(&mut a,&c,shape_pos(&out,&glyph).unwrap());
        assert!(a.search_view.replace.preserve);
        a.preview_replace_file(0);wait(&mut a,&c);
        let r=a.search_view.replace.review.as_ref().expect("valid capture review");
        assert_eq!(r.plan.lines[0].after,"2-new 3-NEW 4-new");
        assert_eq!(fs::read_to_string(&p).unwrap(),"cat=2 CAT=3 Cat=4");
        a.start_reviewed_apply();wait(&mut a,&c);
        let t=&mut a.tabs[a.current.unwrap()];
        assert_eq!(t.model.all(),"2-new 3-NEW 4-new");
        t.model.history(false);
        assert_eq!(t.model.all(),"cat=2 CAT=3 Cat=4");
        assert_eq!(fs::read_to_string(p).unwrap(),"cat=2 CAT=3 Cat=4");
    }

}
