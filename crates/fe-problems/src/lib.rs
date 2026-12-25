// Copyright (c) Microsoft Corporation. All rights reserved.
// Licensed under the MIT License. See docs/parity/CODE-OSS-LICENSE.txt.
// Model behavior adapted from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d:
// src/vs/workbench/contrib/markers/browser/markersModel.ts (resource grouping,
// severity/location order, deduplication), src/vs/platform/markers/common/markerService.ts
// (owner-specific replace/clear), src/vs/workbench/contrib/markers/browser/markersFilterOptions.ts
// (source include/exclude logic). Rust-specific scope and revision guards.
#![forbid(unsafe_code)]
use fe_buffer::Document;
use fe_lsp::{Diagnostic,DiagnosticCode,Position,PublishDiagnostics,Range};
use std::{
    collections::BTreeMap,
    fmt,
    path::{Component,Path,PathBuf},
    sync::atomic::{AtomicU64,Ordering},
};

const MAX_DOCS:usize=128;
const MAX_DOC_BYTES:usize=512*1024;
const MAX_TRACKED_BYTES:usize=8*1024*1024;
const MAX_MARKERS_PER_DOC:usize=512;
const MAX_MARKERS_TOTAL:usize=4096;
const MAX_MARKER_TEXT:usize=256*1024;
const MAX_TOTAL_TEXT:usize=8*1024*1024;
const MAX_SINGLE_MESSAGE:usize=32*1024;
const MAX_OWNER:usize=128;
const MAX_OWNERS:usize=8;
const MAX_URI:usize=8192;
const MAX_FILTER:usize=1024;
static NEXT_SCOPE:AtomicU64=AtomicU64::new(1);

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ProblemError {
    InvalidRoot,InvalidPath,UriMismatch,VersionNotIncreasing,StaleScope,
    DocumentChanged,InvalidMarker,LimitExceeded,InvalidOwner,InvalidFilter,
    MarkerNotFound,UnsupportedPlatform,
}
impl fmt::Display for ProblemError {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        f.write_str(match self {
            Self::InvalidRoot=>"Expected an explicitly selected absolute workspace root.",
            Self::InvalidPath=>"Expected a normal workspace-relative file path.",
            Self::UriMismatch=>"Document URI is not the exact selected workspace file.",
            Self::VersionNotIncreasing=>"Document version must increase within this language session.",
            Self::StaleScope=>"Problems scope belongs to an old workspace or document version.",
            Self::DocumentChanged=>"The current document differs from the verified revision.",
            Self::InvalidMarker=>"Diagnostic contains an invalid severity, text, or range.",
            Self::LimitExceeded=>"Problems model limit exceeded.",
            Self::InvalidOwner=>"Invalid diagnostic owner.",
            Self::InvalidFilter=>"Invalid or oversized Problems filter.",
            Self::MarkerNotFound=>"Problem no longer exists in this document version.",
            Self::UnsupportedPlatform=>"This URI path implementation is not verified for this platform.",
        })
    }
}
impl std::error::Error for ProblemError {}
type Result<T>=std::result::Result<T,ProblemError>;
fn next_epoch()->Result<u64>{
    NEXT_SCOPE.fetch_update(Ordering::Relaxed,Ordering::Relaxed,|n|n.checked_add(1)).map_err(|_|ProblemError::LimitExceeded)
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord)]
pub enum Severity { Error, Warning, Info, Hint, Unknown }
impl Severity {
    fn from_lsp(value:Option<u32>)->Result<Self>{
        match value{Some(1)=>Ok(Self::Error),Some(2)=>Ok(Self::Warning),Some(3)=>Ok(Self::Info),Some(4)=>Ok(Self::Hint),None=>Ok(Self::Unknown),_=>Err(ProblemError::InvalidMarker)}
    }
    pub fn label(self)->&'static str{match self{Self::Error=>"Error",Self::Warning=>"Warning",Self::Info=>"Information",Self::Hint=>"Hint",Self::Unknown=>"Unknown"}}
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Counts {pub errors:usize,pub warnings:usize,pub infos:usize,pub hints:usize,pub unknown:usize}
impl Counts {
    fn add(&mut self,s:Severity){match s{Severity::Error=>self.errors+=1,Severity::Warning=>self.warnings+=1,Severity::Info=>self.infos+=1,Severity::Hint=>self.hints+=1,Severity::Unknown=>self.unknown+=1}}
    pub fn total(self)->usize{self.errors+self.warnings+self.infos+self.hints+self.unknown}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct SeverityMask {pub errors:bool,pub warnings:bool,pub infos:bool,pub hints:bool,pub unknown:bool}
impl Default for SeverityMask{fn default()->Self{Self{errors:true,warnings:true,infos:true,hints:true,unknown:true}}}
impl SeverityMask {
    fn includes(self,s:Severity)->bool{match s{Severity::Error=>self.errors,Severity::Warning=>self.warnings,Severity::Info=>self.infos,Severity::Hint=>self.hints,Severity::Unknown=>self.unknown}}
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum SortOrder{#[default] Severity,Position}

#[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord)]
enum Code{Integer(i32),Text(String)}
impl Code{
    fn display(&self)->String{match self{Self::Integer(x)=>x.to_string(),Self::Text(s)=>literal(s)}}
    fn bytes(&self)->usize{match self{Self::Integer(_)=>0,Self::Text(s)=>s.len()}}
}
#[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord)]
struct MarkerKey{
    severity:Severity,start:Position,end:Position,message:String,source:Option<String>,code:Option<Code>,
}
impl MarkerKey{
    fn range(&self)->Range{Range{start:self.start,end:self.end}}
    fn bytes(&self)->usize{self.message.len()+self.source.as_ref().map_or(0,String::len)+self.code.as_ref().map_or(0,Code::bytes)}
    fn from_diagnostic(d:&Diagnostic,doc:&Document)->Result<Self>{
        d.range.to_bytes(doc).map_err(|_|ProblemError::InvalidMarker)?;
        if d.message.len()>MAX_SINGLE_MESSAGE
            ||d.source.as_ref().is_some_and(|s|s.len()>MAX_SINGLE_MESSAGE)
            ||matches!(&d.code,Some(DiagnosticCode::String(s)) if s.len()>MAX_SINGLE_MESSAGE){
            return Err(ProblemError::LimitExceeded);
        }
        let code=d.code.as_ref().map(|x|match x{DiagnosticCode::Integer(n)=>Code::Integer(*n),DiagnosticCode::String(s)=>Code::Text(s.clone())});
        Ok(Self{severity:Severity::from_lsp(d.severity)?,start:d.range.start,end:d.range.end,message:d.message.clone(),source:d.source.clone(),code})
    }
}
fn literal(s:&str)->String {
    // Keep content literal and avoid controls that can misrepresent the row.
    // The real source text is not changed; callers render this as plain text.
    s.chars().filter(|&c|(!c.is_control()||matches!(c,'\n'|'\r'|'\t'))&&!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).collect()
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct DocumentScope{
    epoch:u64,
    relative:PathBuf,
    uri:String,
    version:i32,
}
impl DocumentScope{
    pub fn relative(&self)->&Path{&self.relative}
    pub fn uri(&self)->&str{&self.uri}
    pub fn version(&self)->i32{self.version}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord,Hash)]
pub struct ProblemId(u64);
impl ProblemId{pub fn get(self)->u64{self.0}}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Problem{
    pub id:ProblemId,
    pub scope:DocumentScope,
    pub severity:Severity,
    pub range:Range,
    /// One-based logical line and UTF-16 column, matching the VS Code status
    /// convention; range stays zero-based LSP, navigation returns UTF-8 bytes.
    pub line:u32,pub column:u32,
    pub message:String,pub source:Option<String>,pub code:Option<String>,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct FileGroup{pub relative:PathBuf,pub scope:DocumentScope,pub problems:Vec<Problem>,pub counts:Counts}

struct DocumentState{
    scope:DocumentScope,
    approval:fe_lsp::SharedRevision,
    byte_len:usize,
    invalidated:bool,
    owners:BTreeMap<String,Vec<MarkerKey>>,
    dedup:BTreeMap<MarkerKey,ProblemId>,
}
impl DocumentState{
    fn matches(&self,doc:&Document)->bool{
        !self.invalidated && self.approval == fe_lsp::SharedRevision::of(doc)
    }
    fn raw_count(&self)->usize{self.owners.values().map(Vec::len).sum()}
    fn raw_bytes(&self)->usize{self.owners.values().flatten().map(MarkerKey::bytes).sum()}
}
/// A model for one explicitly selected workspace and one language-server
/// session/generation. It never reads disk, follows links, canonicalizes an
/// untrusted URI, starts commands or opens an external file. Caller supplies
/// a verified workspace-relative path and the exact current buffer when
/// tracking a user-approved document. Reset on workspace/session change.
pub struct Problems{
    root:PathBuf,
    epoch:u64,
    next_id:u64,
    revision:u64,
    last_version:Option<i32>,
    docs:BTreeMap<PathBuf,DocumentState>,
}
impl Problems{
    pub fn new(root:PathBuf)->Result<Self>{
        if !root.is_absolute()||root.components().any(|c|matches!(c,Component::ParentDir|Component::CurDir)){
            return Err(ProblemError::InvalidRoot);
        }
        Ok(Self{root,epoch:next_epoch()?,next_id:1,revision:0,last_version:None,docs:BTreeMap::new()})
    }
    pub fn root(&self)->&Path{&self.root}
    /// Changes whenever accepted model state changes. The UI may cache groups
    /// until this revision (or its filter/sort/root) changes.
    pub fn revision(&self)->u64{self.revision}
    fn changed(&mut self){self.revision=self.revision.wrapping_add(1);}
    /// Forget all files/versions and invalidate all previous tokens. Use when
    /// a server restarts (LSP version namespace changes).
    pub fn reset(&mut self)->Result<()>{
        self.epoch=next_epoch()?;self.last_version=None;self.docs.clear();self.changed();Ok(())
    }
    fn valid_relative(path:&Path)->Result<PathBuf>{
        if path.as_os_str().is_empty()||path.is_absolute()||path.components().any(|c|!matches!(c,Component::Normal(_))){
            return Err(ProblemError::InvalidPath);
        }
        Ok(path.components().collect())
    }
    /// Build URI from a verified local selected-root path, never decode a URI
    /// to a path. Exact matching avoids alias/fragment/remote ambiguity.
    pub fn expected_uri(&self,relative:&Path)->Result<String>{
        let relative=Self::valid_relative(relative)?;
        file_uri(&self.root.join(relative))
    }
    pub fn track(&mut self,relative:&Path,uri:&str,version:i32,doc:&Document)->Result<DocumentScope>{
        let relative=Self::valid_relative(relative)?;
        if self.expected_uri(&relative)?!=uri{return Err(ProblemError::UriMismatch);}
        if let Some(old)=self.docs.get(&relative){
            if old.scope.version==version{
                if old.matches(doc){return Ok(old.scope.clone());}
                // Re-registration is an explicit caller action. The exact
                // same acknowledged text may be re-enabled after invalidation;
                // cleared markers are not restored from a cache.
                if old.approval != fe_lsp::SharedRevision::of(doc) {
                    return Err(ProblemError::DocumentChanged);
                }
                let scope=old.scope.clone();
                self.docs.get_mut(&relative).expect("tracked").invalidated=false;
                self.changed();
                return Ok(scope);
            }
        }
        if version<0||self.last_version.is_some_and(|v|v>=version){return Err(ProblemError::VersionNotIncreasing);}
        let old_len=self.docs.get(&relative).map_or(0,|d|d.byte_len);
        let total:usize=self.docs.values().map(|d|d.byte_len).sum();
        if doc.len_bytes()>MAX_DOC_BYTES||total.saturating_sub(old_len).saturating_add(doc.len_bytes())>MAX_TRACKED_BYTES
            ||(!self.docs.contains_key(&relative)&&self.docs.len()>=MAX_DOCS){
            return Err(ProblemError::LimitExceeded);
        }
        let scope=DocumentScope{epoch:self.epoch,relative:relative.clone(),uri:uri.into(),version};
        self.docs.insert(relative,DocumentState{scope:scope.clone(),approval:fe_lsp::SharedRevision::of(doc),byte_len:doc.len_bytes(),invalidated:false,owners:BTreeMap::new(),dedup:BTreeMap::new()});
        self.last_version=Some(version);
        self.changed();
        Ok(scope)
    }
    fn state(&self,scope:&DocumentScope)->Result<&DocumentState>{
        self.docs.get(&scope.relative).filter(|d|d.scope==*scope&&scope.epoch==self.epoch).ok_or(ProblemError::StaleScope)
    }
    pub fn scope_is_current(&self,scope:&DocumentScope,doc:&Document)->bool{
        self.state(scope).is_ok_and(|s|s.matches(doc))
    }
    /// On a local unsent edit, clear visible diagnostics immediately. Keep the
    /// registered scope invalid until the next explicitly confirmed track.
    pub fn invalidate_if_changed(&mut self,scope:&DocumentScope,doc:&Document)->Result<bool>{
        let state=self.state(scope)?;
        if state.matches(doc){return Ok(false);}
        let state=self.docs.get_mut(&scope.relative).expect("validated scope");
        if state.invalidated{return Ok(false);}
        state.owners.clear();state.dedup.clear();state.invalidated=true;
        self.changed();
        Ok(true)
    }
    /// Direct LSP notification gate: exact tracked URI and version are needed
    /// in addition to matching current text and validated protocol ranges.
    pub fn publish_update(&mut self,scope:&DocumentScope,owner:&str,update:&PublishDiagnostics,doc:&Document)->Result<()>{
        if update.uri!=scope.uri{return Err(ProblemError::UriMismatch);}
        if update.version!=Some(scope.version){return Err(ProblemError::StaleScope);}
        self.publish(scope,owner,&update.diagnostics,doc)
    }
    pub fn close(&mut self,scope:&DocumentScope)->Result<()>{
        self.state(scope)?;
        self.docs.remove(&scope.relative);self.changed();Ok(())
    }
    /// Replace this owner's results atomically. An empty report clears only
    /// this owner; identical reports from other owners remain deduplicated.
    /// Invalid ranges, stale text or resource bounds reject the whole update.
    pub fn publish(&mut self,scope:&DocumentScope,owner:&str,diagnostics:&[Diagnostic],doc:&Document)->Result<()>{
        let old=self.state(scope)?;
        if !old.matches(doc){return Err(ProblemError::DocumentChanged);}
        if owner.is_empty()||owner.len()>MAX_OWNER||owner.chars().any(char::is_control){return Err(ProblemError::InvalidOwner);}
        if diagnostics.len()>MAX_MARKERS_PER_DOC{return Err(ProblemError::LimitExceeded);}
        let mut incoming=Vec::with_capacity(diagnostics.len());
        let mut incoming_bytes=0usize;
        for d in diagnostics{
            let key=MarkerKey::from_diagnostic(d,doc)?;
            incoming_bytes=incoming_bytes.checked_add(key.bytes()).ok_or(ProblemError::LimitExceeded)?;
            if incoming_bytes>MAX_MARKER_TEXT{return Err(ProblemError::LimitExceeded);}
            incoming.push(key);
        }
        let mut owners=old.owners.clone();
        if incoming.is_empty(){owners.remove(owner);}
        else{owners.insert(owner.into(),incoming);}
        let count:usize=owners.values().map(Vec::len).sum();
        let raw_bytes:usize=owners.values().flatten().map(MarkerKey::bytes).sum();
        let global_count:usize=self.docs.values().map(DocumentState::raw_count).sum();
        let global_bytes:usize=self.docs.values().map(DocumentState::raw_bytes).sum();
        if owners.len()>MAX_OWNERS||count>MAX_MARKERS_PER_DOC||
            raw_bytes>MAX_MARKER_TEXT||global_count-old.raw_count()+count>MAX_MARKERS_TOTAL
            ||global_bytes-old.raw_bytes()+raw_bytes>MAX_TOTAL_TEXT{
            return Err(ProblemError::LimitExceeded);
        }
        // Stable marker identity over owner replacement within same version.
        let mut dedup=BTreeMap::new();
        let mut next_id=self.next_id;
        for key in owners.values().flatten(){
            if !dedup.contains_key(key){
                let id=if let Some(existing)=old.dedup.get(key){*existing}
                else{let id=ProblemId(next_id);next_id=next_id.checked_add(1).ok_or(ProblemError::LimitExceeded)?;id};
                dedup.insert(key.clone(),id);
            }
        }
        let state=self.docs.get_mut(&scope.relative).expect("validated scope");
        state.owners=owners;state.dedup=dedup;self.next_id=next_id;self.changed();Ok(())
    }
    pub fn counts(&self)->Counts{
        let mut counts=Counts::default();
        for key in self.docs.values().flat_map(|d|d.dedup.keys()){counts.add(key.severity);}
        counts
    }
    pub fn groups(&self,filter:&ProblemsFilter,sort:SortOrder)->Vec<FileGroup>{
        let mut groups=Vec::new();
        for doc in self.docs.values(){
            let mut problems=Vec::new();
            let mut counts=Counts::default();
            for (key,&id) in &doc.dedup{
                if !filter.matches(&doc.scope.relative,key){continue;}
                counts.add(key.severity);
                problems.push(Problem{
                    id,scope:doc.scope.clone(),severity:key.severity,range:key.range(),
                    line:key.start.line.saturating_add(1),column:key.start.character.saturating_add(1),
                    message:literal(&key.message),source:key.source.as_ref().map(|s|literal(s)),code:key.code.as_ref().map(Code::display),
                });
            }
            if problems.is_empty(){continue;}
            problems.sort_by(|a,b|match sort{
                SortOrder::Severity=>a.severity.cmp(&b.severity).then(a.range.start.cmp(&b.range.start)).then(a.range.end.cmp(&b.range.end)).then(a.id.cmp(&b.id)),
                SortOrder::Position=>a.range.start.cmp(&b.range.start).then(a.range.end.cmp(&b.range.end)).then(a.severity.cmp(&b.severity)).then(a.id.cmp(&b.id)),
            });
            groups.push(FileGroup{relative:doc.scope.relative.clone(),scope:doc.scope.clone(),problems,counts});
        }
        groups.sort_by(|a,b|match sort{
            SortOrder::Severity=>a.problems[0].severity.cmp(&b.problems[0].severity).then(a.relative.cmp(&b.relative)),
            SortOrder::Position=>a.relative.cmp(&b.relative),
        });
        groups
    }
    /// Resolve an explicitly clicked marker for the already selected document.
    /// No data is read from disk and no URI path is inferred/opened. Caller
    /// supplies exact current workspace-relative path, URI and buffer.
    pub fn navigation(&self,scope:&DocumentScope,id:ProblemId,relative:&Path,uri:&str,doc:&Document)->Result<std::ops::Range<usize>>{
        let state=self.state(scope)?;
        if Self::valid_relative(relative)?!=scope.relative||uri!=scope.uri{return Err(ProblemError::UriMismatch);}
        if !state.matches(doc){return Err(ProblemError::DocumentChanged);}
        let key=state.dedup.iter().find_map(|(key,&candidate)|if candidate==id{Some(key)}else{None}).ok_or(ProblemError::MarkerNotFound)?;
        key.range().to_bytes(doc).map_err(|_|ProblemError::InvalidMarker)
    }
}
fn file_uri(path:&Path)->Result<String>{
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes=path.as_os_str().as_bytes();
        if !path.is_absolute()||bytes.first()!=Some(&b'/'){return Err(ProblemError::InvalidRoot);}
        let mut uri=String::from("file://");
        const HEX:&[u8]=b"0123456789ABCDEF";
        for &b in bytes {
            if b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'|b'~'|b'/'){uri.push(char::from(b));}
            else{uri.push('%');uri.push(char::from(HEX[(b>>4)as usize]));uri.push(char::from(HEX[(b&15)as usize]));}
            if uri.len()>MAX_URI{return Err(ProblemError::LimitExceeded);}
        }
        Ok(uri)
    }
    #[cfg(not(unix))]
    {
        let _=path;
        Err(ProblemError::UnsupportedPlatform)
    }
}

#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub struct ProblemsFilter{
    pub severities:SeverityMask,
    text:String,
    negate_text:bool,
    include_sources:Vec<String>,
    exclude_sources:Vec<String>,
}
impl ProblemsFilter{
    /// Implements source filters at token boundaries, quoted source names,
    /// exact case-insensitive OR includes and override excludes, plus simple
    /// text/filter negation. No glob expansion, URI decoding or file access.
    pub fn parse(input:&str,severities:SeverityMask)->Result<Self>{
        if input.len()>MAX_FILTER{return Err(ProblemError::InvalidFilter);}
        let mut result=Self{severities,..Default::default()};
        let mut plain=String::new();
        let mut i=0usize;
        while i<input.len(){
            let tail=&input[i..];
            let boundary=i==0||input[..i].chars().next_back().is_some_and(|c|c.is_whitespace()||c==',');
            let neg=tail.get(..9).is_some_and(|p|p.eq_ignore_ascii_case("!@source:"));
            let pos=tail.get(..8).is_some_and(|p|p.eq_ignore_ascii_case("@source:"));
            if boundary&&(neg||pos){
                i+=if neg{9}else{8};
                let rest=&input[i..];
                let (source,len)=if let Some(quoted)=rest.strip_prefix('"'){
                    let end=quoted.find('"').ok_or(ProblemError::InvalidFilter)?;
                    (&quoted[..end],end+2)
                }else{
                    let end=rest.find(|c:char|c.is_whitespace()||c==',').unwrap_or(rest.len());
                    (&rest[..end],end)
                };
                if source.is_empty(){return Err(ProblemError::InvalidFilter);}
                let list=if neg{&mut result.exclude_sources}else{&mut result.include_sources};
                list.push(source.to_lowercase());
                i+=len;
                while let Some(c)=input[i..].chars().next(){
                    if c.is_whitespace(){i+=c.len_utf8()}else{break;}
                }
                continue;
            }
            let c=tail.chars().next().expect("nonempty suffix");
            plain.push(c);i+=c.len_utf8();
        }
        let plain=plain.trim();
        let text=if plain.starts_with('!'){result.negate_text=true;plain.trim_start_matches('!').trim()}else{plain};
        result.text=text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        Ok(result)
    }
    pub fn text(&self)->&str{&self.text}
    pub fn include_sources(&self)->&[String]{&self.include_sources}
    pub fn exclude_sources(&self)->&[String]{&self.exclude_sources}
    pub fn matches_source(&self,source:Option<&str>)->bool{
        let source=source.map(str::to_lowercase);
        if source.as_ref().is_some_and(|s|self.exclude_sources.contains(s)){return false;}
        self.include_sources.is_empty()||source.as_ref().is_some_and(|s|self.include_sources.contains(s))
    }
    fn matches(&self,path:&Path,key:&MarkerKey)->bool{
        if !self.severities.includes(key.severity)||!self.matches_source(key.source.as_deref()){return false;}
        if self.text.is_empty(){return true;}
        let matches=path.to_string_lossy().to_lowercase().contains(&self.text)
            ||key.message.to_lowercase().contains(&self.text)
            ||key.source.as_ref().is_some_and(|s|s.to_lowercase().contains(&self.text))
            ||key.code.as_ref().is_some_and(|c|c.display().to_lowercase().contains(&self.text));
        matches!=self.negate_text
    }
}
