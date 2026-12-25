//! Strict single-document rename subset. A workspace edit either describes
//! the whole validated rename or is rejected; never silently drop another URI.
use super::*;
use std::ops::Range as Bytes;
const NAME:usize=256;
const MAX_RENAME_EDITS:usize=256;
const MAX_RENAME_SPAN:usize=512*1024;
/// Pure parsing context. This value is not a server or document approval.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct RenameTarget{pub uri:String,pub version:i32,pub position:Position}
impl From<&ReplyOrigin> for RenameTarget {
    fn from(o:&ReplyOrigin)->Self {Self{uri:o.uri.clone(),version:o.version,position:o.position}}
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct PreparedName{
    origin:RenameTarget,range:Range,original:String,placeholder:String,lease:Option<Lease>,
}
#[derive(Clone,Debug)]
struct Lease{session:Arc<()>,epoch:u64}
impl PartialEq for Lease{fn eq(&self,other:&Self)->bool{self.current(&other.session,other.epoch)}}
impl Eq for Lease{}
impl Lease{fn current(&self,session:&Arc<()>,epoch:u64)->bool{Arc::ptr_eq(&self.session,session)&&self.epoch==epoch}}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct RenameLocation{range:Range,bytes:Bytes<usize>,new_name:String}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct RenameEdits{origin:RenameTarget,locations:Vec<RenameLocation>,verified:Option<Box<(Lease,AtomicRename)>>}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct AtomicRename{pub range:Bytes<usize>,pub replacement:String,pub caret_after:usize}
pub fn valid_rename_name(s:&str)->bool{
    !s.is_empty()&&s.len()<=NAME&&!s.chars().any(|c|c.is_control()||c.is_whitespace()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
pub fn parse_prepared_rename(v:&Value,origin:&RenameTarget,doc:&Document)->Result<Option<PreparedName>>{
    if v.is_null(){return Ok(None);}
    if v.get("defaultBehavior").is_some(){return Err(invalid("rename requires an explicit prepared symbol range"));}
    let wire=v.get("range").unwrap_or(v);
    let r=range(wire,doc).ok_or_else(||invalid("prepared rename range is invalid"))?;
    let bytes=r.to_bytes(doc).map_err(|_|invalid("prepared rename is outside the document"))?;
    if !contains(r,origin.position)||bytes.is_empty()||bytes.len()>NAME||r.start.line!=r.end.line{
        return Err(invalid("prepared rename does not contain the invoking identifier"));
    }
    let original=doc.text_in_bytes(bytes).map_err(|_|invalid("cannot read prepared identifier"))?;
    if !valid_rename_name(&original){return Err(invalid("prepared text is not a supported rename identifier"));}
    let placeholder=match v.get("placeholder"){None=>original.clone(),Some(v)=>v.as_str().filter(|s|valid_rename_name(s))
        .ok_or_else(||invalid("unsupported rename placeholder"))?.to_owned()};
    Ok(Some(PreparedName{origin:origin.clone(),original,range:r,placeholder,lease:None}))
}
pub fn parse_workspace_rename(v:&Value,origin:&RenameTarget,doc:&Document)->Result<Option<RenameEdits>>{
    if v.is_null(){return Ok(None);}
    let top=v.as_object().ok_or_else(||invalid("rename did not return a workspace edit"))?;
    if top.keys().any(|k|!matches!(k.as_str(),"changes"|"documentChanges"|"changeAnnotations")){
        return Err(invalid("unknown workspace rename operation"));
    }
    if top.get("changeAnnotations").is_some_and(|a|a.as_object().is_none_or(|o|!o.is_empty())){
        return Err(invalid("annotated workspace renames are not supported"));
    }
    let edits=match (top.get("changes"),top.get("documentChanges")){
        (Some(changes),None)=>{
            let files=changes.as_object().ok_or_else(||invalid("invalid rename URI map"))?;
            if files.is_empty(){return Ok(None);}
            if files.len()!=1||!files.contains_key(&origin.uri){return Err(invalid("whole rename refused: another document is involved"));}
            files[&origin.uri].as_array().ok_or_else(||invalid("invalid rename edits"))?
        }
        (None,Some(changes))=>{
            let xs=changes.as_array().ok_or_else(||invalid("invalid versioned rename entries"))?;
            if xs.is_empty(){return Ok(None);}
            let [change]=xs.as_slice()else{return Err(invalid("whole rename refused: multiple document operations"));};
            if !change.as_object().is_some_and(|o|o.keys().all(|k|matches!(k.as_str(),"edits"|"textDocument"))){
                return Err(invalid("unknown or resource rename operation"));
            }
            let td=&change["textDocument"];
            if change.get("kind").is_some()||td["uri"].as_str()!=Some(&origin.uri)||td["version"].as_i64()!=Some(i64::from(origin.version)){
                return Err(invalid("whole rename refused: resource operation, external document or unverified version"));
            }
            change["edits"].as_array().ok_or_else(||invalid("invalid versioned rename edits"))?
        }
        _=>return Err(invalid("rename requires one unambiguous workspace edit format")),
    };
    if edits.is_empty(){return Ok(None);}
    if edits.len()>MAX_RENAME_EDITS{return Err(invalid("whole rename exceeds supported edit count"));}
    let mut locs=Vec::with_capacity(edits.len());
    for edit in edits{
        if !edit.as_object().is_some_and(|o|o.keys().all(|k|matches!(k.as_str(),"range"|"newText"))){
            return Err(invalid("annotated, snippet or unknown rename edit refused"));
        }
        let r=range(&edit["range"],doc).ok_or_else(||invalid("rename contains an invalid UTF-16 range"))?;
        let bytes=r.to_bytes(doc).map_err(|_|invalid("invalid rename range"))?;
        let new_name=edit["newText"].as_str().filter(|x|valid_rename_name(x)).ok_or_else(||invalid("rename contains unsupported replacement text"))?;
        if bytes.is_empty()||bytes.len()>NAME||r.start.line!=r.end.line{return Err(invalid("only whole, single-line identifier substitutions are supported"));}
        locs.push(RenameLocation{range:r,bytes,new_name:new_name.to_owned()});
    }
    locs.sort_by_key(|p|(p.bytes.start,p.bytes.end));
    if locs.windows(2).any(|w|w[1].bytes.start<w[0].bytes.end){return Err(invalid("whole rename refused: overlapping text edits"));}
    Ok(Some(RenameEdits{origin:origin.clone(),locations:locs,verified:None}))
}
impl RenameEdits{
    /// Strip no newlines, normalize no EOLs, and write nothing. Construct one
    /// contiguous replacement only after validating *every* old/new span and
    /// proving that the original prepared symbol is among the affected edits.
    pub fn atomic_preview(&self,prepared:&PreparedName,requested:&str,doc:&Document)->Result<AtomicRename>{
        if self.origin!=prepared.origin||
            !valid_rename_name(requested)||requested==prepared.original{
            return Err(invalid("rename proposal no longer matches the prepared symbol or name"));
        }
        let first=self.locations.first().ok_or_else(||invalid("empty rename"))?;
        let last=self.locations.last().unwrap();
        let span=first.bytes.start..last.bytes.end;
        if span.len()>MAX_RENAME_SPAN{return Err(invalid("rename preview span exceeds the read limit"));}
        let mut replacement=String::with_capacity(span.len());let mut caret_after=None;let mut cursor=span.start;
        for loc in &self.locations{
            if loc.new_name!=requested||doc.text_in_bytes(loc.bytes.clone()).ok().as_deref()!=Some(&prepared.original){
                return Err(invalid("whole rename refused: edit is not exactly the prepared old and requested new name"));
            }
            replacement.push_str(&doc.text_in_bytes(cursor..loc.bytes.start).map_err(|_|invalid("rename range is no longer current"))?);
            replacement.push_str(requested);cursor=loc.bytes.end;
            if replacement.len()>MAX_RENAME_SPAN{return Err(invalid("rename replacement span exceeds bound"));}
            if loc.range==prepared.range{caret_after=Some(span.start+replacement.len());}
        }
        Ok(AtomicRename{range:span,replacement,caret_after:caret_after.ok_or_else(||invalid("rename omits its prepared target"))?})
    }
    pub(crate) fn bind(&mut self,session:&Arc<()>,epoch:u64,prepared:&PreparedName,name:&str,doc:&Document)->Result<()>{
        if !prepared.leased_to(session,epoch){return Err(invalid("rename prepare approval no longer matches the session"));}
        let op=self.atomic_preview(prepared,name,doc)?;
        self.verified=Some(Box::new((Lease{session:session.clone(),epoch},op)));Ok(())
    }
    pub(crate) fn verified(&self,session:&Arc<()>,epoch:u64)->Option<&AtomicRename>{
        self.verified.as_deref().filter(|(lease,_)|lease.current(session,epoch)).map(|(_,op)|op)
    }
    pub fn target(&self)->&RenameTarget{&self.origin}
    pub fn locations(&self)->&[RenameLocation]{&self.locations}
}
impl PreparedName{
    pub(crate) fn bind(&mut self,session:&Arc<()>,epoch:u64){self.lease=Some(Lease{session:session.clone(),epoch});}
    pub(crate) fn leased_to(&self,session:&Arc<()>,epoch:u64)->bool{self.lease.as_ref().is_some_and(|l|l.current(session,epoch))}
    pub fn target(&self)->&RenameTarget{&self.origin}
    pub fn range(&self)->Range{self.range}
    pub fn original(&self)->&str{&self.original}
    pub fn placeholder(&self)->&str{&self.placeholder}
}
impl RenameLocation{pub fn range(&self)->Range{self.range}}

#[cfg(test)]
mod tests{
    use super::*;use serde_json::json;
    fn pos(line:u32,ch:u32)->Value{json!({"line":line,"character":ch})}
    fn r(line:u32,a:u32,b:u32)->Value{json!({"start":pos(line,a),"end":pos(line,b)})}
    fn o()->RenameTarget{RenameTarget{uri:"file:///shared".into(),version:4,position:Position{line:0,character:1}}}
    #[test]
    fn prepared_unicode_and_single_atomic_span_preserve_mixed_eols_and_undo(){
        let mut doc=Document::from("a🦀\r\nspare\n🦀!");
        let prepared=parse_prepared_rename(&json!({"range":r(0,1,3),"placeholder":"🦀"}),&o(),&doc).unwrap().unwrap();
        let changes=json!({"documentChanges":[{"textDocument":{"uri":"file:///shared","version":4},"edits":[
            {"range":r(2,0,2),"newText":"pear"},{"range":r(0,1,3),"newText":"pear"}]}]});
        let edits=parse_workspace_rename(&changes,&o(),&doc).unwrap().unwrap();
        let op=edits.atomic_preview(&prepared,"pear",&doc).unwrap();assert_eq!(op.caret_after,5);
        doc.replace_bytes(op.range,&op.replacement).unwrap();assert_eq!(doc.to_string(),"apear\r\nspare\npear!");
        assert!(doc.undo());assert_eq!(doc.to_string(),"a🦀\r\nspare\n🦀!");
    }
    #[test]
    fn entire_external_versionless_annotated_overlapping_or_off_target_rename_is_rejected(){
        let doc=Document::from("foo bar foo");
        let o=o();let prep_o=o.clone();
        let prepared=parse_prepared_rename(&r(0,0,3),&prep_o,&doc).unwrap().unwrap();
        let a=json!({"range":r(0,0,3),"newText":"new"});
        for payload in [
            json!({"changes":{"file:///shared":[a],"file:///other":[]}}),
            json!({"changes":{"file:///shared":[a,a]}}),
            json!({"changes":{"file:///shared":[a,{"range":r(0,8,11),"newText":"new","command":"blocked"}]}}),
            json!({"changes":{"file:///shared":[a]},"documentChanges":[]}),
            json!({"documentChanges":[{"kind":"rename","oldUri":"file:///shared","newUri":"file:///other"}]}),
            json!({"documentChanges":[{"textDocument":{"uri":"file:///shared","version":null},"edits":[a]}]}),
            json!({"documentChanges":[{"textDocument":{"uri":"file:///shared","version":3},"edits":[a]}]}),
            json!({"changeAnnotations":{"a":{"label":"approve"}},"changes":{"file:///shared":[a]}})
        ]{assert!(parse_workspace_rename(&payload,&o,&doc).is_err());}
        for x in [json!({"range":r(0,4,7),"newText":"new"}),json!({"range":r(0,8,11),"newText":"other"})]{
            let p=parse_workspace_rename(&json!({"changes":{"file:///shared":[a,x]}}),&o,&doc).unwrap().unwrap();
            assert!(p.atomic_preview(&prepared,"new",&doc).is_err());
        }
        assert!(parse_prepared_rename(&r(0,4,7),&prep_o,&doc).is_err());
        assert!(parse_prepared_rename(&json!({"defaultBehavior":true}),&prep_o,&doc).is_err());
    }
}
