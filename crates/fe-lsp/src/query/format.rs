//! Explicit textDocument/formatting only. Validate the entire edit set, then
//! remove common edge context (including from full-document replacements).
//! Original bytes between changes are never normalized.
use super::*;
use std::ops::Range as Bytes;
const MAX_EDITS:usize=256;
const MAX_BYTES:usize=512*1024;
const MAX_LINES:usize=8192;
const MAX_LINE:usize=4096;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct FormatOptions{pub tab_size:u8,pub insert_spaces:bool}
impl FormatOptions{pub fn valid(self)->bool{(1..=32).contains(&self.tab_size)}}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct FormatLocation{pub range:Range,bytes:Bytes<usize>,before:String,after:String}
impl FormatLocation{
    pub fn before(&self)->&str{&self.before} pub fn after(&self)->&str{&self.after}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum FormatSide{Header,Before,After}
#[derive(Clone,Debug,PartialEq,Eq)]
struct Line{location:usize,side:FormatSide,bytes:Bytes<usize>}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct FormatPlan{
    origin:ReplyOrigin,changes:Vec<FormatLocation>,rows:Vec<Line>,max_line_bytes:usize,
    op:AtomicFormat,grant:Option<Grant>,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct AtomicFormat{pub range:Bytes<usize>,pub replacement:String,pub caret_after:usize}
#[derive(Clone,Debug)]
struct Grant{session:Arc<()>,epoch:u64,options:FormatOptions}
impl PartialEq for Grant{fn eq(&self,o:&Self)->bool{Arc::ptr_eq(&self.session,&o.session)&&self.epoch==o.epoch&&self.options==o.options}}
impl Eq for Grant{}
impl FormatPlan{
    pub fn origin(&self)->&ReplyOrigin{&self.origin}
    pub fn changes(&self)->&[FormatLocation]{&self.changes}
    pub fn line_count(&self)->usize{self.rows.len()}
    pub fn max_line_bytes(&self)->usize{self.max_line_bytes}
    pub fn line(&self,index:usize)->Option<(FormatSide,&FormatLocation,&str)>{
        let row=self.rows.get(index)?;let e=self.changes.get(row.location)?;
        let text=match row.side{FormatSide::Header=>"",FormatSide::Before=>e.before.get(row.bytes.clone())?,FormatSide::After=>e.after.get(row.bytes.clone())?};
        Some((row.side,e,text))
    }
    pub(crate) fn bind(&mut self,session:&Arc<()>,epoch:u64,options:FormatOptions){self.grant=Some(Grant{session:session.clone(),epoch,options});}
    pub(crate) fn verified(&self,session:&Arc<()>,epoch:u64,options:FormatOptions)->Option<&AtomicFormat>{
        self.grant.as_ref().filter(|g|Arc::ptr_eq(&g.session,session)&&g.epoch==epoch&&g.options==options).map(|_|&self.op)
    }
}
fn split_crlf(s:&str,b:usize)->bool{b>0 && s.as_bytes().get(b-1)==Some(&b'\r') && s.as_bytes().get(b)==Some(&b'\n')}
fn trimmed(a:&str,b:&str)->(usize,usize){
    let mut start=a.chars().zip(b.chars()).take_while(|(x,y)|x==y).map(|(x,_)|x.len_utf8()).sum();
    if split_crlf(a,start)||split_crlf(b,start){start-=1;}
    let mut end=a[start..].chars().rev().zip(b[start..].chars().rev()).take_while(|(x,y)|x==y).map(|(x,_)|x.len_utf8()).sum();
    if split_crlf(a,a.len()-end)||split_crlf(b,b.len()-end){end-=1;}
    (start,end)
}
fn renderable(s:&str)->bool{!s.chars().any(|c|(c.is_control()&&!matches!(c,'\r'|'\n'|'\t'))||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))}
pub(super) fn parse(value:&Value,origin:&ReplyOrigin,doc:&Document)->Result<Option<FormatPlan>>{
    if value.is_null(){return Ok(None);}
    let edits=value.as_array().filter(|a|a.len()<=MAX_EDITS).ok_or_else(||invalid("format result exceeds limit or is not a list of edits"))?;
    if doc.len_bytes()>MAX_BYTES{return Err(invalid("format document exceeds the review limit"));}
    let mut edits_by_byte=Vec::with_capacity(edits.len());let mut output_bytes=0;
    for e in edits{
        let object=e.as_object().filter(|o|o.len()==2&&o.contains_key("range")&&o.contains_key("newText")).ok_or_else(||invalid("unknown, annotated, or unsupported formatting edit"))?;
        let r=range(&object["range"],doc).ok_or_else(||invalid("formatting range is not a valid UTF-16 boundary"))?;
        let bytes=r.to_bytes(doc).map_err(|_|invalid("formatting range is invalid"))?;
        let after=object["newText"].as_str().ok_or_else(||invalid("formatting edit has no replacement"))?;
        output_bytes+=after.len();if output_bytes>MAX_BYTES{return Err(invalid("formatting replacements exceed the review limit"));}
        edits_by_byte.push((bytes,after));
    }
    edits_by_byte.sort_by_key(|(r,_)|(r.start,r.end));
    if edits_by_byte.windows(2).any(|w|w[0].0.end>w[1].0.start||w[0].0.start==w[1].0.start){return Err(invalid("formatting edits overlap or have ambiguous insertion order"));}
    let mut changes=Vec::new();let mut rows=Vec::new();let mut max_line_bytes=0;
    for (bytes,after) in edits_by_byte{
        let original=doc.text_in_bytes(bytes.clone()).map_err(|_|invalid("cannot read formatting source"))?;
        if original==after{continue;}
        let (pre,post)=trimmed(&original,after);
        let original=&original[pre..original.len()-post];let after=&after[pre..after.len()-post];
        let bytes=bytes.start+pre..bytes.end-post;
        if !renderable(original)||!renderable(after){return Err(invalid("formatting contains unsupported invisible controls"));}
        let range=Range{start:Position::from_byte(doc,bytes.start).map_err(|_|invalid("invalid trimmed format boundary"))?,
            end:Position::from_byte(doc,bytes.end).map_err(|_|invalid("invalid trimmed format boundary"))?};
        let index=changes.len();rows.push(Line{location:index,side:FormatSide::Header,bytes:0..0});
        for (side,text) in [(FormatSide::Before,original),(FormatSide::After,after)]{
            if text.is_empty(){rows.push(Line{location:index,side,bytes:0..0});}
            let mut start=0;
            for line in text.split_inclusive('\n'){
                if line.len()>MAX_LINE||rows.len()>=MAX_LINES{return Err(invalid("formatting exceeds the complete line preview limit"));}
                max_line_bytes=max_line_bytes.max(line.len());rows.push(Line{location:index,side,bytes:start..start+line.len()});start+=line.len();
            }
        }
        if rows.len()>MAX_LINES{return Err(invalid("formatting exceeds the complete line preview limit"));}
        changes.push(FormatLocation{range,bytes,before:original.into(),after:after.into()});
    }
    if changes.is_empty(){return Ok(None);}
    let span=changes[0].bytes.start..changes.last().unwrap().bytes.end;
    let mut cursor=span.start;let mut replacement=String::new();
    for e in &changes{
        replacement.push_str(&doc.text_in_bytes(cursor..e.bytes.start).map_err(|_|invalid("cannot verify formatting context"))?);
        replacement.push_str(&e.after);cursor=e.bytes.end;
    }
    if doc.len_bytes()-span.len()+replacement.len()>MAX_BYTES{return Err(invalid("whole formatted document exceeds review limit"));}
    // Keep a caret in unchanged text, even when a formatter returns a single
    // replacement for the entire file. Map a caret inside a changed section by
    // scalar index (never a half UTF-8 scalar); at its old end use the new end.
    let caret=origin.position.to_byte(doc).map_err(|_|invalid("format origin caret is invalid"))?;
    let mut mapped=caret;let mut old_cursor=0;let mut new_cursor=0;
    for e in &changes{
        if caret<e.bytes.start{mapped=new_cursor+(caret-old_cursor);break;}
        new_cursor+=e.bytes.start-old_cursor;
        if caret<e.bytes.end{
            let offset=e.before[..caret-e.bytes.start].chars().count();
            let local=e.after.char_indices().nth(offset).map_or(e.after.len(),|(i,_)|i);mapped=new_cursor+local;break;
        }
        new_cursor+=e.after.len();old_cursor=e.bytes.end;mapped=new_cursor+(caret-old_cursor);
    }
    let caret_after=mapped;
    Ok(Some(FormatPlan{origin:origin.clone(),changes,rows,max_line_bytes,op:AtomicFormat{range:span,replacement,caret_after},grant:None}))
}
#[cfg(test)]
mod tests{
    use super::*;use serde_json::json;
    fn origin()->ReplyOrigin{ReplyOrigin{uri:"file:///s".into(),version:3,position:Position{line:0,character:0},kind:QueryKind::Format}}
    fn r(start:(u32,u32),end:(u32,u32),s:&str)->Value{json!({"range":{"start":{"line":start.0,"character":start.1},"end":{"line":end.0,"character":end.1}},"newText":s})}
    #[test]fn full_document_response_reduces_to_small_unicode_safe_preview_and_preserves_mixed_eol(){
        let original=format!("{}\r\nlet😃 =1;\nend","p".repeat(9000));
        let next=original.replace("=1","= 1");let mut d=Document::from(original.as_str());
        let plan=parse(&json!([r((0,0),(2,3),&next)]),&origin(),&d).unwrap().unwrap();
        let c=&plan.changes[0];assert_eq!(c.before(),"");assert_eq!(c.after()," ");assert_eq!(c.range.start,Position{line:1,character:7});
        assert_eq!(plan.op.caret_after,0);assert_eq!(plan.line_count(),3);assert_eq!(plan.line(2).unwrap().2," ");
        d.replace_bytes(plan.op.range,&plan.op.replacement).unwrap();assert_eq!(d.to_string(),next);assert!(d.undo());assert_eq!(d.to_string(),original);
        let d=Document::from("a\r\nβ");let p=parse(&json!([r((0,0),(1,1),"a\nβ")]),&origin(),&d).unwrap().unwrap();
        assert_eq!(p.changes()[0].before(),"\r\n");assert_eq!(p.changes()[0].after(),"\n");
    }
    #[test]fn unsupported_or_ambiguous_or_oversized_response_is_rejected_in_full(){
        let d=Document::from("😃xyz");
        let a=r((0,2),(0,3),"x ");
        for v in [json!([a,r((0,1),(0,2),"z")]),json!([a,a]),json!([a,{"kind":"rename"}]),json!([a,r((0,3),(0,4),"b\u{202e}")]),
            json!([r((0,0),(0,0),&"a".repeat(MAX_LINE+1))]),json!([r((0,0),(0,0),&"a\n".repeat(MAX_LINES))])]{assert!(parse(&v,&origin(),&d).is_err());}
        assert!(parse(&json!([r((0,2),(0,3),"x")]),&origin(),&d).unwrap().is_none());
    }
}
