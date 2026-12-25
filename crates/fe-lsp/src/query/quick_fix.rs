//! A read-only subset of LSP CodeAction. Each alternative is independent.
//! Within one alternative, rejection is all-or-nothing: there is no partial
//! application of foreign files, commands or operations we did not present.
use super::*;
use std::ops::Range as Bytes;

const ACTIONS: usize = 32;
const CHANGES: usize = 32;
const ONE_SIDE: usize = 4096;
const DISPLAY_BUDGET: usize = 64 * 1024;
const SPAN: usize = 128 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixLocation {
    pub range: Range,
    bytes: Bytes<usize>,
    before: String,
    after: String,
}
impl FixLocation {
    pub fn before(&self) -> &str { &self.before }
    pub fn after(&self) -> &str { &self.after }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixItem {
    title: String,
    preferred: bool,
    proposal: std::result::Result<Vec<FixLocation>, String>,
}
impl FixItem {
    pub fn title(&self) -> &str { &self.title }
    pub fn preferred(&self) -> bool { self.preferred }
    pub fn changes(&self) -> std::result::Result<&[FixLocation], &str> {
        self.proposal.as_deref().map_err(String::as_str)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixActions {
    pub(super) origin: ReplyOrigin,
    items: Vec<FixItem>,
    grant: Option<Grant>,
}
#[derive(Clone, Debug)]
struct Grant { session:Arc<()>, epoch:u64, generation:u64 }
impl PartialEq for Grant {
    fn eq(&self, o:&Self)->bool{
        self.epoch==o.epoch && self.generation==o.generation && Arc::ptr_eq(&self.session,&o.session)
    }
}
impl Eq for Grant {}
impl FixActions {
    pub fn items(&self)->&[FixItem]{ &self.items }
    pub fn origin(&self)->&ReplyOrigin{ &self.origin }
    pub(crate) fn bind(&mut self, session:&Arc<()>, epoch:u64, generation:u64){
        self.grant=Some(Grant{session:session.clone(),epoch,generation});
    }
    pub(crate) fn granted(&self, session:&Arc<()>, epoch:u64, generation:u64)->bool {
        self.grant.as_ref().is_some_and(|g|Arc::ptr_eq(&g.session,session)&&g.epoch==epoch&&g.generation==generation)
    }
    // Called only after the entire response, origin and grant are current.
    // Re-read every old range, not just the range on the invoking line.
    pub(crate) fn atomic_edit(&self,index:usize,doc:&Document)->Result<AtomicFix>{
        let edits=self.items.get(index).and_then(|i|i.changes().ok()).ok_or_else(||invalid("quick fix is disabled or missing"))?;
        let mut cursor=edits[0].bytes.start;let start=cursor;
        let mut replacement=String::new();
        for e in edits{
            if doc.text_in_bytes(e.bytes.clone()).ok().as_deref()!=Some(e.before()){
                return Err(invalid("quick fix original no longer matches"));
            }
            replacement.push_str(&doc.text_in_bytes(cursor..e.bytes.start).map_err(|_|invalid("quick fix range is stale"))?);
            replacement.push_str(e.after());cursor=e.bytes.end;
            if replacement.len()>SPAN{return Err(invalid("whole quick fix exceeds preview span"));}
        }
        Ok(AtomicFix{range:start..cursor,replacement})
    }
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct AtomicFix {pub range:Bytes<usize>,pub replacement:String}

fn one_line(v:&Value,max:usize)->Option<String>{
    let s=v.as_str()?;
    if s.trim().is_empty()||s.len()>max||s.chars().any(|c|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){return None;}
    Some(s.to_owned())
}
fn section_text(s:&str)->bool{
    s.len()<=ONE_SIDE && !s.chars().any(|c|(c.is_control()&&!matches!(c,'\n'|'\r'|'\t'))||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn proposal(action:&Value,o:&ReplyOrigin,doc:&Document)->std::result::Result<Vec<FixLocation>, &'static str>{
    let object=action.as_object().ok_or("Not a structured quick fix.")?;
    if object.contains_key("command"){return Err("Requires a command; commands are not executed.");}
    if object.keys().any(|k|!matches!(k.as_str(),"title"|"kind"|"diagnostics"|"isPreferred"|"disabled"|"edit"|"data")){
        return Err("Uses unsupported code-action fields.");
    }
    if !action["kind"].as_str().is_some_and(|k|k=="quickfix"||k.starts_with("quickfix.")){
        return Err("No verified quick-fix kind.");
    }
    let edit=action["edit"].as_object().ok_or("Needs server-side resolution or has no edits.")?;
    if edit.keys().any(|k|!matches!(k.as_str(),"changes"|"documentChanges"|"changeAnnotations"))
        ||edit.get("changeAnnotations").is_some_and(|v|v.as_object().is_none_or(|m|!m.is_empty())){
        return Err("Uses unsupported workspace operations or annotations.");
    }
    let edits=match(edit.get("changes"),edit.get("documentChanges")){
        (Some(v),None)=>{
            let files=v.as_object().ok_or("Invalid workspace edit.")?;
            if files.len()!=1||!files.contains_key(&o.uri){return Err("Includes another document; the entire fix is unavailable.");}
            files[&o.uri].as_array()
        }
        (None,Some(v))=>{
            let arr=v.as_array().ok_or("Invalid document changes.")?;
            let [change]=arr.as_slice()else{return Err("Includes multiple documents or operations.");};
            if !change.as_object().is_some_and(|m|m.keys().all(|k|matches!(k.as_str(),"edits"|"textDocument"))){
                return Err("File operations and unknown operations are unavailable.");
            }
            let target=&change["textDocument"];
            if target["uri"].as_str()!=Some(&o.uri)||target["version"].as_i64()!=Some(i64::from(o.version)){
                return Err("Another document or an unverified version is involved.");
            }
            change["edits"].as_array()
        }
        _=>return Err("Requires one unambiguous workspace edit."),
    }.filter(|e|!e.is_empty()&&e.len()<=CHANGES).ok_or("No edits or too many edits for review.")?;
    let mut result=Vec::with_capacity(edits.len());let mut bytes_seen=0;
    for edit in edits{
        if !edit.as_object().is_some_and(|m|m.len()==2&&m.contains_key("range")&&m.contains_key("newText")){
            return Err("Annotated edits, snippets, or unsupported operations.");
        }
        let r=range(&edit["range"],doc).ok_or("Invalid UTF-16 range.")?;
        let bytes=r.to_bytes(doc).map_err(|_|"Invalid or stale text range.")?;
        let after=edit["newText"].as_str().filter(|s|section_text(s)).ok_or("Replacement cannot be safely shown in full.")?;
        if bytes.len()>ONE_SIDE{return Err("Original text exceeds the review limit.");}
        let before=doc.text_in_bytes(bytes.clone()).map_err(|_|"Invalid text range.")?;
        if !section_text(&before)||before==after{return Err("Original text cannot be shown safely, or the edit is a no-op.");}
        bytes_seen+=before.len()+after.len();
        if bytes_seen>DISPLAY_BUDGET{return Err("The full change exceeds the review limit.");}
        result.push(FixLocation{range:r,bytes,before,after:after.into()});
    }
    result.sort_by_key(|e|(e.bytes.start,e.bytes.end));
    if result.windows(2).any(|w|w[0].bytes.end>w[1].bytes.start||w[0].bytes.start==w[1].bytes.start){
        return Err("Edits overlap or have ambiguous insertion order.");
    }
    let span=result.last().unwrap().bytes.end-result[0].bytes.start;
    let new_span=result.iter().fold(span,|n,e|n-e.bytes.len()+e.after.len());
    if span>SPAN||new_span>SPAN{return Err("The complete change exceeds the supported span.");}
    Ok(result)
}
pub(super) fn parse(v:&Value,o:&ReplyOrigin,doc:&Document)->Result<FixActions>{
    let mut out=FixActions{origin:o.clone(),items:Vec::new(),grant:None};
    if v.is_null(){return Ok(out);}
    let actions=v.as_array().filter(|a|a.len()<=ACTIONS).ok_or_else(||invalid("invalid or oversized code-action list"))?;
    let mut budget=0;
    for a in actions{
        let title=one_line(&a["title"],512).ok_or_else(||invalid("invalid code-action title"))?;
        let proposed=if a.get("disabled").is_some(){
            Err(one_line(&a["disabled"]["reason"],1024).unwrap_or_else(||"Disabled by the provider.".into()))
        }else{proposal(a,o,doc).map_err(str::to_owned)};
        budget+=title.len()+match &proposed{Ok(es)=>es.iter().map(|e|e.before.len()+e.after.len()).sum(),Err(why)=>why.len()};
        if budget>DISPLAY_BUDGET{return Err(invalid("code-action responses exceed full preview budget"));}
        out.items.push(FixItem{title,preferred:a["isPreferred"].as_bool()==Some(true),proposal:proposed});
    }
    Ok(out)
}

#[cfg(test)]
mod tests{
    use super::*;use serde_json::json;
    fn origin()->ReplyOrigin{ReplyOrigin{uri:"file:///x".into(),version:3,position:Position{line:0,character:0},kind:QueryKind::QuickFix}}
    fn edit(a:u32,b:u32,s:&str)->Value{json!({"range":{"start":{"line":0,"character":a},"end":{"line":0,"character":b}},"newText":s})}
    fn action(e:Value)->Value{json!({"title":"Fix","kind":"quickfix.test","edit":e})}
    #[test]fn malformed_overlapping_resource_and_mixed_command_actions_never_have_partial_edits(){
        let d=Document::from("😎ok\n");let o=origin();let a=edit(2,4,"yes");let local=json!({"changes":{"file:///x":[a]}});
        let xs=parse(&json!([
            action(json!({"changes":{"file:///x":[a],"file:///y":[]}})),
            action(json!({"changes":{"file:///x":[a,edit(3,4,"!") ]}})),
            action(json!({"changes":{"file:///x":[a,edit(1,2,"z")]}})),
            action(json!({"changes":{"file:///x":[edit(0,0,"!"),edit(0,0,"?")]}})),
            action(json!({"documentChanges":[{"kind":"delete","uri":"file:///x"}]})),
            action(json!({"documentChanges":[{"textDocument":{"uri":"file:///x","version":null},"edits":[a]}]})),
            {"title":"Command","kind":"quickfix","edit":local,"command":{"command":"never"}},
            {"title":"Off","kind":"quickfix","disabled":{"reason":"Already changed"}},
            action(local)
        ]),&o,&d).unwrap();
        assert!(xs.items()[..8].iter().all(|i|i.changes().is_err()));
        assert_eq!(xs.items()[7].changes().unwrap_err(),"Already changed");
        assert_eq!(xs.items()[8].changes().unwrap()[0].before(),"ok");
        assert_eq!(xs.atomic_edit(8,&d).unwrap().replacement,"yes");
        assert!(xs.atomic_edit(0,&d).is_err());
        assert!(parse(&json!([{"title":"fake\u{202e}title"}]),&o,&d).is_err());
    }
    #[test]fn complete_multiedit_preserves_mixed_eols_and_insertion_and_deletion(){
        let mut d=Document::from("😎ok\r\nspare\nend");let o=origin();
        let xs=parse(&json!([action(json!({"documentChanges":[{"textDocument":{"uri":"file:///x","version":3},"edits":[
            edit(0,2,""),{"range":{"start":{"line":2,"character":3},"end":{"line":2,"character":3}},"newText":"!"}
        ]}]}))]),&o,&d).unwrap();
        let op=xs.atomic_edit(0,&d).unwrap();d.replace_bytes(op.range,&op.replacement).unwrap();
        assert_eq!(d.to_string(),"ok\r\nspare\nend!");assert!(d.undo());assert_eq!(d.to_string(),"😎ok\r\nspare\nend");
    }
}
