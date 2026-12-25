//! Cheap, bounded working-copy snapshots for Find in Files. Only the normal
//! workspace traversal can request text: no direct path reads, external models,
//! or searches outside ignore/glob/owner checks. A dirty entry with no usable
//! snapshot suppresses disk results as well.
use super::{invalid, validate, Workspace, MAX_SEARCH_FILE};
use fe_buffer::{Document, Snapshot};
use std::{
    collections::HashMap, io, path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicBool, Ordering}},
};

const MAX_DIRTY_NAMES: usize = 256;
const MAX_PINNED_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OpenRevision {
    pub editor: u64,
    pub instance: u64,
    pub revision: u64,
    pub identity: (u64, u64),
}

struct WorkingText {
    version: OpenRevision,
    bytes: usize,
    rope: Snapshot,
}
type Files = HashMap<PathBuf, Option<WorkingText>>;
struct Folder {
    scope: Workspace,
    files: Files,
}

#[derive(Default)]
pub struct OpenText {
    folders: HashMap<PathBuf, Folder>,
    names: usize,
    bytes: usize,
}

impl OpenText {
    /// Capture a persistent rope root, not a String or an undo stack. The
    /// render thread never traverses document bytes or stats the filesystem.
    pub fn capture(
        &mut self,
        owner: &Workspace,
        path: &Path,
        editor: u64,
        identity: Option<(u64, u64)>,
        doc: &Document,
    ) -> io::Result<()> {
        validate(path)?;
        if !doc.is_dirty() || path.as_os_str().is_empty() {
            return Err(invalid("Expected a named dirty working copy."));
        }
        if self.names >= MAX_DIRTY_NAMES {
            return Err(invalid("Too many modified files for one bounded search (256 maximum)."));
        }

        let root = self.folders.entry(owner.root().to_owned()).or_insert_with(|| Folder {
            scope: owner.clone(),
            files: HashMap::new(),
        });
        if !Arc::ptr_eq(&root.scope.disk, &owner.disk) || root.files.contains_key(path) {
            return Err(invalid("Ambiguous owner for a modified search file."));
        }

        let bytes = doc.len_bytes();
        let text = identity
            .filter(|_| bytes <= MAX_SEARCH_FILE && bytes <= MAX_PINNED_BYTES - self.bytes)
            .map(|identity| {
                self.bytes += bytes;
                WorkingText {
                    version: OpenRevision {
                        editor,
                        instance: doc.instance_id(),
                        revision: doc.revision(),
                        identity,
                    },
                    bytes,
                    rope: doc.snapshot(),
                }
            });
        root.files.insert(path.to_owned(), text);
        self.names += 1;
        Ok(())
    }

    pub(super) fn folder(&self, ws: &Workspace) -> io::Result<OpenFolder<'_>> {
        let root = self.folders.get(ws.root());
        if root.is_some_and(|s| !Arc::ptr_eq(&s.scope.disk, &ws.disk)) {
            return Err(invalid("Modified search files belong to a different workspace approval."));
        }
        let folder = OpenFolder(root.map(|r| &r.files));
        folder.verify_owner(ws)?;
        Ok(folder)
    }
}

pub(super) struct OpenFolder<'a>(Option<&'a Files>);

pub(super) enum Source {
    Disk,
    Skip,
    Cancel,
    Editor(String, OpenRevision),
}

impl OpenFolder<'_> {
    pub(super) fn verify_owner(&self, ws: &Workspace) -> io::Result<()> {
        if self.0.is_some() {
            ws.disk.verify_display_name(ws.root())?;
        }
        Ok(())
    }

    pub(super) fn read(
        &self,
        ws: &Workspace,
        original_path: &Path,
        physical_path: &Path,
        budget: &mut usize,
        cancel: &AtomicBool,
    ) -> Source {
        let Some(entry) = self.0.and_then(|files| files.get(original_path)) else {
            return Source::Disk;
        };
        let Some(text) = entry else { return Source::Skip; };
        if cancel.load(Ordering::Relaxed) {
            return Source::Cancel;
        }

        // Only use bytes belonging to this exact approved physical file. A
        // stale tab must not expose its unsaved contents under a new owner.
        if text.bytes > *budget ||
            ws.file_stamp(physical_path).ok().map(|s| s.file_identity()) != Some(text.version.identity) {
            return Source::Skip;
        }
        *budget -= text.bytes;
        let mut value = String::with_capacity(text.bytes);
        for chunk in text.rope.chunks() {
            if cancel.load(Ordering::Relaxed) { return Source::Cancel; }
            if chunk.as_bytes().contains(&0) { return Source::Skip; }
            value.push_str(chunk);
        }
        Source::Editor(value, text.version)
    }
}

#[cfg(all(test,unix))]
mod tests {
    use super::*;
    use crate::{SearchRoots, TextSearchOptions, SearchPathFilters, WorkspaceSearch, SearchOutput};
    use std::{fs, time::{Instant,Duration}, thread};
    fn dirty(s:&str)->Document {
        let mut doc=Document::from(""); doc.replace_bytes(0..0,s).unwrap(); doc
    }
    fn run(ws:&Workspace,set:&OpenText,q:&str)->crate::SearchResults<crate::TextMatch>{
        ws.search_open_text(q,Default::default(),&Default::default(),set,100,&AtomicBool::new(false)).unwrap()
    }
    #[test]
    fn worker_searches_the_captured_revision_not_disk_or_subsequent_edits() {
        let d=tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.rs"),"old saved needle").unwrap();
        let ws=Workspace::open(d.path()).unwrap();
        let name=Path::new("a.rs");
        let identity=ws.file_stamp(name).unwrap().file_identity();
        let mut doc=dirty("édition\r\ncat🐈 needle");
        let v=OpenRevision{editor:17,instance:doc.instance_id(),revision:doc.revision(),identity};
        let mut set=OpenText::default();
        set.capture(&ws,name,17,Some(identity),&doc).unwrap();
        doc.replace_bytes(0..doc.len_bytes(),"post-submit").unwrap();
        assert!(run(&ws,&set,"old saved").items.is_empty());
        let worker=WorkspaceSearch::new(ws.clone()).unwrap();
        let id=worker.submit_open_text(None,"needle".into(),TextSearchOptions::default(),
            SearchPathFilters::default(),set,100);
        let end=Instant::now()+Duration::from_secs(5);
        let reply=loop {if let Some(r)=worker.take_result(){break r;}
            assert!(Instant::now()<end);thread::sleep(Duration::from_millis(2));};
        assert_eq!(reply.id,id);
        let SearchOutput::Text(h)=reply.result.unwrap() else{panic!("expected text");};
        assert_eq!(h.items.len(),1);
        assert_eq!((h.items[0].line,h.items[0].column,h.items[0].open),(2,6,Some(v)));
        assert_eq!(h.items[0].preview,"cat🐈 needle");
        assert_eq!(fs::read_to_string(d.path().join(name)).unwrap(),"old saved needle");
    }
    #[test]
    fn replaced_oversized_and_unidentified_models_never_fall_back_to_stale_disk_bytes() {
        let d=tempfile::tempdir().unwrap();let ws=Workspace::open(d.path()).unwrap();
        let a=Path::new("a");let b=Path::new("b");let c=Path::new("c");
        for p in [a,b,c]{fs::write(d.path().join(p),"needle disk").unwrap();}
        let mut set=OpenText::default();
        let live=dirty("needle dirty");
        set.capture(&ws,a,1,Some(ws.file_stamp(a).unwrap().file_identity()),&live).unwrap();
        set.capture(&ws,b,2,Some(ws.file_stamp(b).unwrap().file_identity()),&dirty(&"x".repeat(MAX_SEARCH_FILE+1))).unwrap();
        set.capture(&ws,c,3,None,&live).unwrap();
        // Keep the original inode alive under another name OUTSIDE the search root.
        let outside=tempfile::tempdir().unwrap();fs::rename(d.path().join(a),outside.path().join("held")).unwrap();
        fs::write(d.path().join(a),"needle new").unwrap();
        let reply=run(&ws,&set,"needle");
        assert!(reply.items.is_empty());assert_eq!(reply.skipped,3);
        assert!(Workspace::open(d.path()).unwrap().search_open_text("needle",Default::default(),
            &Default::default(),&set,100,&AtomicBool::new(false)).is_err(),"same path, different approval");
    }
    #[test]
    fn root_path_replacement_does_not_publish_unsaved_contents_from_a_displaced_folder() {
        let dir=tempfile::tempdir().unwrap();
        let root=dir.path().join("project");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file.rs"),"saved").unwrap();
        let ws=Workspace::open(&root).unwrap();
        let name=Path::new("file.rs");
        let mut inputs=OpenText::default();
        inputs.capture(&ws,name,1,Some(ws.file_stamp(name).unwrap().file_identity()),&dirty("needle unsaved")).unwrap();
        fs::rename(&root,dir.path().join("displaced")).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join(name),"new owner").unwrap();
        assert!(ws.search_open_text("needle",Default::default(),&Default::default(),&inputs,100,&AtomicBool::new(false)).is_err());
    }
    #[test]
    fn aggregate_snapshot_budget_retains_suppression_without_pinning_more_text() {
        let dir=tempfile::tempdir().unwrap();
        let ws=Workspace::open(dir.path()).unwrap();
        let doc=dirty(&"x".repeat(MAX_SEARCH_FILE));
        let mut inputs=OpenText::default();
        for i in 0..9 {
            let name=PathBuf::from(format!("{i}.txt"));
            fs::write(dir.path().join(&name),"stale needle").unwrap();
            let identity=ws.file_stamp(&name).unwrap().file_identity();
            inputs.capture(&ws,&name,i,Some(identity),&doc).unwrap();
        }
        assert_eq!(inputs.bytes,MAX_PINNED_BYTES);
        let result=run(&ws,&inputs,"needle");
        assert!(result.items.is_empty());
        assert_eq!(result.skipped,1);
        // No filesystem touch is required by capture. Refuse excessive names
        // instead of dropping the tombstones and searching stale disk bytes.
        for i in 9..MAX_DIRTY_NAMES {
            inputs.capture(&ws,Path::new(&format!("{i}.txt")),i as u64,None,&doc).unwrap();
        }
        assert!(inputs.capture(&ws,Path::new("overflow"),400,None,&doc).is_err());
    }
    #[test]
    fn real_scoped_traversal_respects_nested_ownership_ignore_glob_and_cancellation() {
        let d=tempfile::tempdir().unwrap();let nested=d.path().join("nested");fs::create_dir(&nested).unwrap();
        let pa=Arc::new(Workspace::open(d.path()).unwrap());let ch=Arc::new(Workspace::open(&nested).unwrap());
        fs::write(nested.join(".gitignore"),"ignored.rs\n").unwrap();
        let mut set=OpenText::default();
        for (i,p) in ["one.rs","two.md","ignored.rs"].iter().enumerate() {
            fs::write(nested.join(p),"disk").unwrap();
            let n=Path::new(p);let stamp=ch.file_stamp(n).unwrap().file_identity();
            set.capture(&ch,n,i as u64,Some(stamp),&dirty("needle overlay")).unwrap();
        }
        let roots=SearchRoots::new(vec![pa,ch]).unwrap();
        let filters=SearchPathFilters{include:"*.rs".into(),..Default::default()};
        let reply=roots.search_open("needle",Default::default(),&filters,&set,100,&AtomicBool::new(false)).unwrap();
        assert_eq!(reply.hits.items.len(),1);assert_eq!(reply.hits.items[0].root,1);
        assert_eq!(reply.hits.items[0].hit.path,Path::new("one.rs"));
        let stopped=roots.search_open("needle",Default::default(),&filters,&set,100,&AtomicBool::new(true)).unwrap();
        assert!(stopped.hits.cancelled && stopped.hits.items.is_empty());
    }
}
