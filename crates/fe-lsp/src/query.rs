// Native typed LSP adapter. Observable feature contracts consulted in
// microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d:
//   src/vs/editor/common/languages.ts (Hover, CompletionItem, Location,
//   LocationLink; particularly single-line completion ranges containing the
//   request position), src/vs/editor/contrib/suggest/browser/suggestModel.ts,
//   src/vs/editor/contrib/gotoSymbol/browser/goToCommands.ts.
// This is original LSP wire parsing, not a wholesale TS module translation.
mod peek;
pub use peek::{PeekExcerpt,PeekLine};
pub(crate) use peek::excerpt as checked_excerpt;
mod navigation_provider;
pub use navigation_provider::{NavigationCapabilities,NavigationProvider};
mod format;
pub use format::{AtomicFormat,FormatLocation,FormatOptions,FormatPlan,FormatSide};
mod quick_fix;
pub use quick_fix::{AtomicFix,FixActions,FixItem,FixLocation};
mod rename;
pub use rename::{AtomicRename,PreparedName,RenameEdits,RenameLocation,RenameTarget,parse_prepared_rename,parse_workspace_rename,valid_rename_name};
mod signature;
pub use signature::{Parameter,Signature,SignatureHelp};
mod symbols;
pub use symbols::{DocumentSymbol, DocumentSymbolDisplay};

use crate::{Position, QueryKind, Range, RpcError};
use fe_buffer::Document;
use serde_json::Value;
use std::{fmt,sync::Arc};

const MAX_HOVER:usize=16*1024;
const MAX_HOVER_PARTS:usize=16;
const MAX_LABEL:usize=1024;
const MAX_DETAIL:usize=4096;
const MAX_INSERT:usize=8192;
const MAX_ITEMS:usize=256;
const MAX_LOCATIONS:usize=128;
const MAX_DISPLAY_BYTES:usize=512*1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyOrigin {
    pub uri:String,
    pub version:i32,
    pub position:Position,
    pub kind:QueryKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverDisplay {
    /// Literal text only. Do not interpret this as executable HTML, markdown
    /// links, command URIs, or rich content from the server.
    pub contents:String,
    pub range:Option<Range>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionBlock {
    Command,
    AdditionalEdits,
    Snippet,
    ComplexEdit,
    InvalidRange,
    InvalidText,
    ItemDefaults,
}
impl fmt::Display for CompletionBlock {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        f.write_str(match self {
            Self::Command=>"Server command blocked",
            Self::AdditionalEdits=>"Additional edits blocked",
            Self::Snippet=>"Snippet expansion unsupported",
            Self::ComplexEdit=>"Complex completion edit unsupported",
            Self::InvalidRange=>"Completion range is not valid in the shared document",
            Self::InvalidText=>"Completion text exceeds the plain single-line policy",
            Self::ItemDefaults=>"Completion-list edit defaults unsupported",
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionEdit {
    origin:Arc<ReplyOrigin>,
    range:Range,
    text:String,
}
impl CompletionEdit {
    pub fn range(&self)->Range{self.range}
    pub fn text(&self)->&str{&self.text}
    pub(crate) fn matches_origin(&self,origin:&ReplyOrigin)->bool{self.origin.as_ref()==origin}
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label:String,
    pub detail:Option<String>,
    pub documentation:Option<String>,
    pub kind:Option<u32>,
    pub sort_text:Option<String>,
    pub filter_text:Option<String>,
    /// A proposal, never an executed edit. Recheck ReplyOrigin/current document
    /// and require explicit user selection before using it.
    pub edit:Option<CompletionEdit>,
    pub blocked:Option<CompletionBlock>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionDisplay {
    pub items:Vec<CompletionItem>,
    pub is_incomplete:bool,
    pub truncated:bool,
    pub blocked_count:usize,
    pub invalid_count:usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionLocation {
    origin:Arc<ReplyOrigin>,
    /// Target only in the exact currently shared URI; no external path retained.
    target:Range,
    selection:Range,
    receipt:Option<Arc<LocationReceipt>>,
}
#[derive(Clone,Debug)]
pub(crate) struct LocationReceipt{session:Arc<()>,epoch:u64,complete_reference_pair:bool}
impl PartialEq for LocationReceipt{
    fn eq(&self,other:&Self)->bool{self.epoch==other.epoch&&self.complete_reference_pair==other.complete_reference_pair&&Arc::ptr_eq(&self.session,&other.session)}
}
impl Eq for LocationReceipt{}
impl LocationReceipt{
    pub(crate) fn new(session:&Arc<()>,epoch:u64,complete_reference_pair:bool)->Arc<Self>{Arc::new(Self{session:session.clone(),epoch,complete_reference_pair})}
}
impl DefinitionLocation {
    pub fn target(&self)->Range{self.target}
    pub fn selection(&self)->Range{self.selection}
    pub(crate) fn bind(&mut self,receipt:&Arc<LocationReceipt>){self.receipt=Some(receipt.clone());}
    pub(crate) fn is_original_pair_with(&self,other:&Self)->bool{
        self.receipt.as_ref().zip(other.receipt.as_ref()).is_some_and(|(a,b)|a.complete_reference_pair&&Arc::ptr_eq(a,b))
    }
    pub(crate) fn current_receipt(&self,session:&Arc<()>,epoch:u64)->bool{
        self.receipt.as_ref().is_some_and(|r|Arc::ptr_eq(&r.session,session)&&r.epoch==epoch)
    }
    pub(crate) fn matches_origin(&self,origin:&ReplyOrigin)->bool{self.origin.as_ref()==origin}
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionDisplay {
    pub locations:Vec<DefinitionLocation>,
    pub blocked_external:usize,
    pub invalid_count:usize,
    pub truncated:bool,
}
impl DefinitionDisplay {
    /// Shortcut navigation may select directly only when the whole response
    /// contains one usable target and no omitted or ambiguous alternatives.
    pub fn unambiguous_location(&self) -> Option<&DefinitionLocation> {
        if self.blocked_external != 0 || self.invalid_count != 0 || self.truncated {
            return None;
        }
        match self.locations.as_slice() {
            [location] => Some(location),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryReply {
    Format(Option<Box<FormatPlan>>),
    QuickFix(Box<FixActions>),
    Hover(Option<HoverDisplay>),
    SignatureHelp(Option<SignatureHelp>),
    PreparedRename(Option<Box<PreparedName>>),
    Rename(Option<Box<RenameEdits>>),
    Completion(CompletionDisplay),
    Definition(DefinitionDisplay),
    References(DefinitionDisplay),
    DocumentSymbols(DocumentSymbolDisplay),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryFailure {
    Server{code:i32,message:String},
    InvalidPayload(&'static str),
    Unsupported,
}
impl fmt::Display for QueryFailure {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        match self {
            Self::Server{code,message}=>write!(f,"Server error {code}: {message}"),
            Self::InvalidPayload(reason)=>write!(f,"Invalid language result: {reason}"),
            Self::Unsupported=>f.write_str("Typed response not supported for this method"),
        }
    }
}
impl std::error::Error for QueryFailure {}
impl From<RpcError> for QueryFailure {
    fn from(e:RpcError)->Self {
        // Arbitrary server data and command structures must not reach the UI.
        Self::Server{code:e.code,message:bounded_display(&e.message,MAX_DETAIL).unwrap_or_else(||"Server error (message omitted)".into())}
    }
}
type Result<T>=std::result::Result<T,QueryFailure>;
fn invalid(s:&'static str)->QueryFailure{QueryFailure::InvalidPayload(s)}
fn bounded_display(s:&str,cap:usize)->Option<String>{
    if s.len()>cap {return None;}
    // Renderable plain text, excluding terminal controls and bidi override/
    // isolate wrappers that could spoof another label. Unicode content retained.
    Some(s.chars().filter(|&c|(!c.is_control()||matches!(c,'\t'|'\n'|'\r'))&&!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).collect())
}
fn text_field(v:&Value,field:&str,cap:usize)->Option<String>{
    v.get(field).and_then(Value::as_str).and_then(|s|bounded_display(s,cap))
}
fn range(v:&Value,doc:&Document)->Option<Range>{
    let r:Range=serde_json::from_value(v.clone()).ok()?;
    r.to_bytes(doc).ok()?;
    Some(r)
}
fn contains(r:Range,p:Position)->bool {r.start<=p&&p<=r.end}
fn markup_text(value:&Value,cap:usize)->Result<String>{
    if let Some(s)=value.as_str(){return bounded_display(s,cap).ok_or_else(||invalid("display text exceeds bound"));}
    let obj=value.as_object().ok_or_else(||invalid("expected plain or marked string"))?;
    let text=obj.get("value").and_then(Value::as_str).ok_or_else(||invalid("markup lacks value"))?;
    if let Some(kind)=obj.get("kind"){
        if !matches!(kind.as_str(),Some("plaintext"|"markdown")){return Err(invalid("unknown markup kind"));}
    }else if obj.get("language").and_then(Value::as_str).is_none(){
        return Err(invalid("unknown marked string shape"));
    }
    bounded_display(text,cap).ok_or_else(||invalid("markup exceeds bound"))
}
fn parse_hover(value:&Value,origin:&ReplyOrigin,doc:&Document)->Result<QueryReply>{
    if value.is_null(){return Ok(QueryReply::Hover(None));}
    if !value.is_object(){return Err(invalid("expected hover object"));}
    let content=value.get("contents").ok_or_else(||invalid("missing hover contents"))?;
    let contents=if let Some(parts)=content.as_array(){
        if parts.len()>MAX_HOVER_PARTS{return Err(invalid("too many hover parts"));}
        let mut all=String::new();
        for part in parts {
            let text=markup_text(part,MAX_HOVER)?;
            if all.len().saturating_add(text.len()).saturating_add(2)>MAX_HOVER{return Err(invalid("hover text exceeds bound"));}
            if !all.is_empty(){all.push_str("\n\n");}
            all.push_str(&text);
        }
        all
    }else{markup_text(content,MAX_HOVER)?};
    let range=match value.get("range"){
        None=>None,
        Some(r)=>Some(range(r,doc).filter(|r|contains(*r,origin.position)).ok_or_else(||invalid("invalid hover range"))?),
    };
    Ok(QueryReply::Hover(Some(HoverDisplay{contents,range})))
}
fn completion_edit(item:&Value,defaults:bool,origin:&Arc<ReplyOrigin>,doc:&Document)->std::result::Result<CompletionEdit,CompletionBlock>{
    if item.get("command").is_some_and(|v|!v.is_null()){return Err(CompletionBlock::Command);}
    if item.get("additionalTextEdits").is_some_and(|v|!v.as_array().is_some_and(Vec::is_empty)){return Err(CompletionBlock::AdditionalEdits);}
    if defaults{return Err(CompletionBlock::ItemDefaults);}
    if item.get("insertTextFormat").is_some_and(|v|v.as_u64()!=Some(1)){return Err(CompletionBlock::Snippet);}
    if item.get("insertTextMode").is_some_and(|v|v.as_u64()!=Some(1))||item.get("textEditText").is_some(){
        return Err(CompletionBlock::ComplexEdit);
    }
    let (r,text)=if let Some(edit)=item.get("textEdit") {
        if edit.get("insert").is_some()||edit.get("replace").is_some(){return Err(CompletionBlock::ComplexEdit);}
        let r=edit.get("range").and_then(|v|range(v,doc)).ok_or(CompletionBlock::InvalidRange)?;
        if r.start.line!=r.end.line||!contains(r,origin.position){return Err(CompletionBlock::InvalidRange);}
        let text=edit.get("newText").and_then(Value::as_str).ok_or(CompletionBlock::InvalidText)?;
        (r,text)
    }else{
        let text=if let Some(value)=item.get("insertText"){value.as_str().ok_or(CompletionBlock::InvalidText)?}
        else{item.get("label").and_then(Value::as_str).ok_or(CompletionBlock::InvalidText)?};
        (Range{start:origin.position,end:origin.position},text)
    };
    if r.to_bytes(doc).is_err(){return Err(CompletionBlock::InvalidRange);}
    if text.len()>MAX_INSERT||text.chars().any(|c|c.is_control()&&c!='\t'||matches!(c,'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){
        return Err(CompletionBlock::InvalidText);
    }
    Ok(CompletionEdit{origin:origin.clone(),range:r,text:text.into()})
}
fn parse_completion(value:&Value,origin:&ReplyOrigin,doc:&Document)->Result<QueryReply>{
    let mut result=CompletionDisplay{items:vec![],is_incomplete:false,truncated:false,blocked_count:0,invalid_count:0};
    if value.is_null(){return Ok(QueryReply::Completion(result));}
    let (items,defaults)=if let Some(a)=value.as_array(){(a,false)}
    else if let Some(obj)=value.as_object(){
        result.is_incomplete=obj.get("isIncomplete").and_then(Value::as_bool).ok_or_else(||invalid("completion list lacks isIncomplete"))?;
        (obj.get("items").and_then(Value::as_array).ok_or_else(||invalid("completion list lacks items"))?,
         obj.get("itemDefaults").is_some_and(|v|!v.as_object().is_some_and(|o|o.is_empty())))
    }else{return Err(invalid("expected completion array or list"));};
    result.truncated=items.len()>MAX_ITEMS;
    let mut bytes=0usize;
    let binding=Arc::new(origin.clone());
    for item in items.iter().take(MAX_ITEMS) {
        let Some(label)=text_field(item,"label",MAX_LABEL).filter(|s|!s.is_empty()) else {result.invalid_count+=1;continue};
        let detail=text_field(item,"detail",MAX_DETAIL);
        let documentation=item.get("documentation").and_then(|v|markup_text(v,MAX_DETAIL).ok());
        let sort_text=text_field(item,"sortText",MAX_LABEL);
        let filter_text=text_field(item,"filterText",MAX_LABEL);
        let (edit,blocked)=match completion_edit(item,defaults,&binding,doc) {
            Ok(edit)=>(Some(edit),None),
            Err(reason)=>(None,Some(reason)),
        };
        let amount=label.len()+detail.as_ref().map_or(0,String::len)+documentation.as_ref().map_or(0,String::len)+sort_text.as_ref().map_or(0,String::len)+filter_text.as_ref().map_or(0,String::len)+edit.as_ref().map_or(0,|x|x.text.len());
        if bytes.saturating_add(amount)>MAX_DISPLAY_BYTES{result.truncated=true;break;}
        bytes+=amount;
        if blocked.is_some(){result.blocked_count+=1;}
        let kind=item.get("kind").and_then(Value::as_u64).filter(|n|(1..=25).contains(n)).map(|n|n as u32);
        result.items.push(CompletionItem{label,detail,documentation,kind,sort_text,filter_text,edit,blocked});
    }
    Ok(QueryReply::Completion(result))
}
fn parse_definitions(value:&Value,origin:&ReplyOrigin,doc:&Document)->Result<QueryReply>{
    let references=origin.kind==QueryKind::References;
    let wrap=if references {QueryReply::References} else {QueryReply::Definition};
    let mut result=DefinitionDisplay{locations:vec![],blocked_external:0,invalid_count:0,truncated:false};
    if value.is_null(){return Ok(wrap(result));}
    let items=if let Some(items)=value.as_array(){items.as_slice()}else if !references && value.is_object(){std::slice::from_ref(value)}else{return Err(invalid("expected location or location array"));};
    result.truncated=items.len()>MAX_LOCATIONS;
    let binding=Arc::new(origin.clone());
    for item in items.iter().take(MAX_LOCATIONS){
        let linked=item.get("targetUri").is_some();
        if references && linked {result.invalid_count+=1;continue;}
        let uri=item.get(if linked{"targetUri"}else{"uri"}).and_then(Value::as_str);
        let Some(uri)=uri else{result.invalid_count+=1;continue};
        // Match exact approved URI. No decoding paths, URI schemes, external
        // file reads or navigation; even another local file is out of scope.
        if uri!=origin.uri {result.blocked_external+=1;continue;}
        let target=item.get(if linked{"targetRange"}else{"range"}).and_then(|r|range(r,doc));
        let Some(target)=target else{result.invalid_count+=1;continue};
        let selection=if linked {
            let selection=item.get("targetSelectionRange").and_then(|r|range(r,doc));
            let Some(selection)=selection.filter(|s|contains(target,s.start)&&contains(target,s.end)) else{result.invalid_count+=1;continue};
            if item.get("originSelectionRange").is_some_and(|r|!range(r,doc).is_some_and(|r|contains(r,origin.position))){
                result.invalid_count+=1;continue;
            }
            selection
        }else{target};
        let location=DefinitionLocation{origin:binding.clone(),target,selection,receipt:None};
        if !result.locations.contains(&location){result.locations.push(location);}
    }
    Ok(wrap(result))
}

pub(crate) fn parse_result(value:Value,origin:&ReplyOrigin,doc:&Document)->Result<QueryReply>{
    match origin.kind {
        QueryKind::Format=>format::parse(&value,origin,doc).map(|p|QueryReply::Format(p.map(Box::new))),
        QueryKind::QuickFix=>quick_fix::parse(&value,origin,doc).map(|xs|QueryReply::QuickFix(Box::new(xs))),
        QueryKind::Hover=>parse_hover(&value,origin,doc),
        QueryKind::Completion=>parse_completion(&value,origin,doc),
        QueryKind::Definition|QueryKind::References|QueryKind::Navigation(_)=>parse_definitions(&value,origin,doc),
        QueryKind::PrepareRename=>parse_prepared_rename(&value,&RenameTarget::from(origin),doc).map(|p|QueryReply::PreparedRename(p.map(Box::new))),
        QueryKind::Rename=>parse_workspace_rename(&value,&RenameTarget::from(origin),doc).map(|p|QueryReply::Rename(p.map(Box::new))),
        QueryKind::SignatureHelp=>signature::parse(&value).map(QueryReply::SignatureHelp),
        QueryKind::DocumentSymbol=>symbols::parse(&value,origin,doc).map(QueryReply::DocumentSymbols),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn p(line:u32,character:u32)->Position {Position{line,character}}
    fn origin(kind:QueryKind)->ReplyOrigin {ReplyOrigin{uri:"file:///shared".into(),version:4,position:p(0,3),kind}}
    #[test]
    fn hover_markup_is_literal_bounded_and_requires_valid_range(){
        let doc=Document::from("a😀b\n");
        let o=origin(QueryKind::Hover);
        let markup=json!({"contents":[{"language":"rust","value":"let x = 1;"},{"kind":"markdown","value":"[run](command:fake)\u{001b}\u{202e}"}],"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}}});
        let QueryReply::Hover(Some(h))=parse_result(markup,&o,&doc).unwrap() else{panic!("hover")};
        assert_eq!(h.contents,"let x = 1;\n\n[run](command:fake)");
        assert_eq!(h.range.unwrap().to_bytes(&doc).unwrap(),1..5);
        let half_surrogate=json!({"contents":"x","range":{"start":{"line":0,"character":2},"end":{"line":0,"character":3}}});
        assert!(parse_result(half_surrogate,&o,&doc).is_err());
        assert!(parse_result(json!({"contents":{"kind":"html","value":"<a>"}}),&o,&doc).is_err());
        assert!(parse_result(json!({"contents":"x".repeat(MAX_HOVER+1)}),&o,&doc).is_err());
        assert_eq!(parse_result(Value::Null,&o,&doc).unwrap(),QueryReply::Hover(None));
    }
    #[test]
    fn completion_defaults_complex_edit_and_single_line_range_contract(){
        let doc=Document::from("a😀b\nnext");
        let o=origin(QueryKind::Completion);
        let defaults=json!({"isIncomplete":true,"itemDefaults":{"insertTextFormat":2},"items":[{"label":"foo"}]});
        let QueryReply::Completion(c)=parse_result(defaults,&o,&doc).unwrap() else{panic!("completion")};
        assert!(c.is_incomplete);assert_eq!(c.items[0].blocked,Some(CompletionBlock::ItemDefaults));
        let values=json!([
          {"label":"complex","textEdit":{"insert":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}},"replace":{"start":{"line":0,"character":0},"end":{"line":0,"character":4}},"newText":"x"}},
          {"label":"half surrogate","textEdit":{"range":{"start":{"line":0,"character":2},"end":{"line":0,"character":3}},"newText":"x"}},
          {"label":"wrong line","textEdit":{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":1}},"newText":"x"}},
          {"label":"multiline","insertText":"x\ny"},
          {"label":"single","textEdit":{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"newText":"ok"}},
          {"label":"plain"}
        ]);
        let QueryReply::Completion(c)=parse_result(values,&o,&doc).unwrap() else{panic!("completion")};
        assert_eq!(c.blocked_count,4);
        assert_eq!(c.items[0].blocked,Some(CompletionBlock::ComplexEdit));
        assert_eq!(c.items[1].blocked,Some(CompletionBlock::InvalidRange));
        assert_eq!(c.items[2].blocked,Some(CompletionBlock::InvalidRange));
        assert_eq!(c.items[3].blocked,Some(CompletionBlock::InvalidText));
        let edit=c.items[4].edit.as_ref().unwrap();
        assert_eq!(edit.range().to_bytes(&doc).unwrap(),1..5);
        assert!(edit.matches_origin(&o));
        assert!(!edit.matches_origin(&ReplyOrigin{version:o.version+1,..o.clone()}));
        assert_eq!(c.items[5].edit.as_ref().unwrap().range().to_bytes(&doc).unwrap(),5..5);
    }
    #[test]
    fn definition_external_special_scheme_and_reversed_selection_are_not_navigable(){
        let doc=Document::from("a😀b");
        let o=origin(QueryKind::Definition);
        let r=json!({"start":{"line":0,"character":0},"end":{"line":0,"character":3}});
        let values=json!([
            {"uri":"command:unsafe","range":r},
            {"uri":"file:///shared%00","range":r},
            {"uri":"file:///shared","range":r},
            {"targetUri":"file:///shared","targetRange":r,"targetSelectionRange":{"start":{"line":0,"character":3},"end":{"line":0,"character":0}}}
        ]);
        let QueryReply::Definition(d)=parse_result(values,&o,&doc).unwrap() else{panic!("definition")};
        assert_eq!(d.blocked_external,2);assert_eq!(d.invalid_count,1);assert_eq!(d.locations.len(),1);
        assert!(d.locations[0].matches_origin(&o));
        assert!(!d.locations[0].matches_origin(&ReplyOrigin{version:5,..o}));
    }
    #[test]
    fn direct_navigation_never_picks_an_incomplete_or_ambiguous_response(){
        let doc=Document::from("abcd");
        let o=origin(QueryKind::Definition);
        let local=json!({"uri":o.uri,"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}});
        let other=json!({"uri":o.uri,"range":{"start":{"line":0,"character":2},"end":{"line":0,"character":3}}});
        let external=json!({"uri":"file:///unshared","range":local["range"]});
        let parse=|rows| match parse_result(rows,&o,&doc).unwrap(){QueryReply::Definition(d)=>d,_=>panic!("definition")};
        assert!(parse(json!([local])).unambiguous_location().is_some());
        assert!(parse(json!([local,other])).unambiguous_location().is_none());
        assert!(parse(json!([local,external])).unambiguous_location().is_none());
        assert!(parse(json!([local,{}])).unambiguous_location().is_none());
        assert!(parse(json!(vec![local;MAX_LOCATIONS+1])).unambiguous_location().is_none());
    }
    #[test]
    fn reply_counts_and_total_text_are_bounded(){
        let doc=Document::from("abcd");
        let o=origin(QueryKind::Completion);
        let items=vec![json!({"label":"x","documentation":"d".repeat(MAX_DETAIL),"insertText":"i".repeat(MAX_INSERT)});MAX_ITEMS+5];
        let QueryReply::Completion(c)=parse_result(json!(items),&o,&doc).unwrap() else{panic!("completion")};
        assert!(c.truncated);assert!(c.items.len()<MAX_ITEMS);
        assert!(c.items.len()*(MAX_DETAIL+MAX_INSERT)<=MAX_DISPLAY_BYTES);
        let o=origin(QueryKind::Definition);
        let items=vec![json!({"uri":"file:///unshared","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}});MAX_LOCATIONS+1];
        let QueryReply::Definition(d)=parse_result(json!(items),&o,&doc).unwrap() else{panic!("definition")};
        assert!(d.truncated);assert_eq!(d.blocked_external,MAX_LOCATIONS);
        assert!(d.locations.is_empty());
    }
}
