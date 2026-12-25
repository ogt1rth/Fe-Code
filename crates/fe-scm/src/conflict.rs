use super::{Error, MAX_PATCH_BYTES};
use git2::{IndexConflict, ObjectType};
use std::fmt::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    BothDeleted,
    AddedByUs,
    DeletedByThem,
    AddedByThem,
    DeletedByUs,
    BothAdded,
    BothModified,
}

impl Conflict {
    pub(crate) fn from_stages(stages: &IndexConflict) -> Result<Self, Error> {
        use Conflict::*;
        match (stages.ancestor.is_some(), stages.our.is_some(), stages.their.is_some()) {
            (true, false, false) => Ok(BothDeleted),
            (false, true, false) => Ok(AddedByUs),
            (true, true, false) => Ok(DeletedByThem),
            (false, false, true) => Ok(AddedByThem),
            (true, false, true) => Ok(DeletedByUs),
            (false, true, true) => Ok(BothAdded),
            (true, true, true) => Ok(BothModified),
            (false, false, false) => Err(Error::UnsupportedRepository("missing conflict stages")),
        }
    }

    pub fn xy(self) -> [char; 2] {
        use Conflict::*;
        match self {
            BothDeleted => ['D', 'D'],
            AddedByUs => ['A', 'U'],
            DeletedByThem => ['U', 'D'],
            AddedByThem => ['U', 'A'],
            DeletedByUs => ['D', 'U'],
            BothAdded => ['A', 'A'],
            BothModified => ['U', 'U'],
        }
    }

    pub fn label(self) -> &'static str {
        use Conflict::*;
        match self {
            BothDeleted => "Both deleted",
            AddedByUs => "Added by us",
            DeletedByThem => "Deleted by them",
            AddedByThem => "Added by them",
            DeletedByUs => "Deleted by us",
            BothAdded => "Both added",
            BothModified => "Both modified",
        }
    }
}

pub(crate) fn preview(repo: &git2::Repository, path: &Path) -> Result<String, Error> {
    let stages = repo.index()?.conflict_get(path)?;
    let kind = Conflict::from_stages(&stages)?;
    let mut text = format!("{} — {}\n", path.display(), kind.label());
    let odb = repo.odb()?;
    for (label, entry) in [
        ("Base (common ancestor)", stages.ancestor),
        ("Current (ours)", stages.our),
        ("Incoming (theirs)", stages.their),
    ] {
        let _ = writeln!(text, "\n{label}");
        let Some(entry) = entry else {
            text.push_str("[Absent]\n");
            continue;
        };
        let _ = writeln!(text, "{:06o} {}", entry.mode, entry.id);
        if entry.mode == 0o160000 {
            text.push_str("[Submodule commit]\n");
            continue;
        }
        let (size, object_type) = odb.read_header(entry.id)?;
        if object_type != ObjectType::Blob {
            return Err(Error::UnsupportedRepository("conflict entry is not a blob"));
        }
        // A fixed per-stage budget leaves room for the other sides and headers.
        if size > MAX_PATCH_BYTES / 4 {
            let _ = writeln!(text, "[{size} bytes: too large to preview]");
            continue;
        }
        let blob = repo.find_blob(entry.id)?;
        match std::str::from_utf8(blob.content()) {
            Ok(contents) if !blob.is_binary() => {
                text.push_str(contents);
                if !contents.ends_with('\n') {
                    text.push('\n');
                }
            }
            _ => text.push_str("[Binary content]\n"),
        }
    }
    Ok(text)
}

mod regions;
pub use regions::{Choice, ConflictRegion, MergeEdit, MergePlan};

/// Immutable index stage identity and bounded exact UTF-8 contents.
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct StageSnapshot{
    pub oid:String,
    pub mode:u32,
    pub text:Option<String>,
    pub unavailable:Option<String>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ConflictSnapshot{
    pub kind:Conflict,
    pub base:Option<StageSnapshot>,
    pub current:Option<StageSnapshot>,
    pub incoming:Option<StageSnapshot>,
    pub plan:Option<MergePlan>,
}
impl ConflictSnapshot{
    /// Compare all immutable stage identities, including absent stages.
    /// The actual result file is separately bound to its working-copy ID
    /// and revision by the app before any resolution edit.
    pub fn same_stages(&self,other:&Self)->bool{
        fn equal(a:&Option<StageSnapshot>,b:&Option<StageSnapshot>)->bool{
            match(a,b){(None,None)=>true,(Some(a),Some(b))=>a.oid==b.oid&&a.mode==b.mode,_=>false}
        }
        self.kind==other.kind && equal(&self.base,&other.base)
            && equal(&self.current,&other.current) && equal(&self.incoming,&other.incoming)
    }
}
fn stage_snapshot(repo:&git2::Repository,entry:Option<git2::IndexEntry>)->Result<Option<StageSnapshot>,Error>{
    let Some(entry)=entry else{return Ok(None);};
    let oid=entry.id.to_string();
    let mode=entry.mode;
    let (text,unavailable)=if mode==0o160000{(None,Some("Submodule commit".into()))}
    else{
        let (size,t)=repo.odb()?.read_header(entry.id)?;
        if t!=ObjectType::Blob{return Err(Error::UnsupportedRepository("conflict entry is not a blob"));}
        if size>MAX_PATCH_BYTES/4{(None,Some(format!("{size} bytes: too large to preview")))}
        else{
            let blob=repo.find_blob(entry.id)?;
            match std::str::from_utf8(blob.content()){
                Ok(contents) if !blob.is_binary()=>(Some(contents.to_owned()),None),
                _=>(None,Some("Binary content".into())),
            }
        }
    };
    Ok(Some(StageSnapshot{oid,mode,text,unavailable}))
}
pub(crate) fn snapshot(repo:&git2::Repository,path:&Path)->Result<ConflictSnapshot,Error>{
    let stages=repo.index()?.conflict_get(path)?;
    let kind=Conflict::from_stages(&stages)?;
    let base=stage_snapshot(repo,stages.ancestor)?;
    let current=stage_snapshot(repo,stages.our)?;
    let incoming=stage_snapshot(repo,stages.their)?;
    let plan=match (&base,&current,&incoming){
        (Some(b),Some(c),Some(i)) if kind==Conflict::BothModified && b.mode==c.mode && c.mode==i.mode
            && matches!(c.mode,0o100644|0o100755)=>{
            match (&b.text,&c.text,&i.text){
                (Some(b),Some(c),Some(i))=>MergePlan::from_stages(b,c,i)?,
                _=>None,
            }
        }
        _=>None,
    };
    Ok(ConflictSnapshot{kind,base,current,incoming,plan})
}
