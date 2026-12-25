//! Full LSP semantic tokens with strict Fe current-source
//! receipts. NO host I/O, parser execution, editor rendering or claims of
//! language-server compatibility. Original Rust adaptation of Code-OSS and
//! RSCode's licensed behavior. See accompanying Apache-2.0/MIT/NOTICE.
//! Changes: LSP JSON uinteger input (not RSCode extension-host binary DTO),
//! bounded all-or-nothing decode and exact immutable model/approval guards;
//! reject invalid tokens, do not translate stale spans across revisions.

use std::{collections::BTreeSet, fmt, ops::Range, sync::Arc};
use serde_json::{json,Value};
use crate::SharedRevision;

pub const MAX_SOURCE_BYTES: usize = 512 * 1024; // Fe LocalSession shared-file cap.
pub const MAX_TOKENS: usize = 32_768;
pub const MAX_LEGEND_TYPES: usize = 256;
pub const MAX_LEGEND_MODIFIERS: usize = 31;
const MAX_NAME_BYTES: usize = 128;
// LSP uinteger is 0..=2^31-1. In particular, the highest usable modifier
// bit is 30, not 31. JSON wire parser must reject negatives/floats/overflows.
const MAX_UINTEGER: u32 = 0x7fff_ffff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    SourceLimit, TokenLimit, InvalidLegend, InvalidPayload, IncompleteTuple, InvalidInteger,
    Overflow, UnknownType, UnknownModifier, EmptyToken, Overlap,
    LineOutOfBounds, ColumnOutOfBounds, InsideSurrogate, InvalidSnapshot,
    StaleReceipt, TimedOut, Server(i32),
}
type Result<T> = std::result::Result<T, Failure>;
impl fmt::Display for Failure{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        match self{
            Self::Server(code)=>write!(f,"Semantic tokens server error ({code})"),
            _=>write!(f,"Semantic tokens unavailable: {self:?}"),
        }
    }
}
impl std::error::Error for Failure{}

/// Retain type/modifier names in order; do not sort the indices. Only
/// printable conservative identifiers are admitted; unknown but well-formed
/// names are ordinary opaque labels, not executable selectors or commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Legend {
    types: Vec<String>,
    modifiers: Vec<String>,
}
impl Legend {
    pub fn new(types: Vec<String>, modifiers: Vec<String>) -> Result<Self> {
        fn valid(names: &[String], cap: usize) -> bool {
            names.len() <= cap && names.iter().all(|name|
                !name.is_empty() && name.len() <= MAX_NAME_BYTES &&
                name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c,b'_'|b'-'|b'.'))
            )
        }
        // The legend is an indexed sequence, not a set. clangd's native
        // internal global/local/static symbol kinds can have the same LSP
        // token-type name at different numeric indices. Preserve every slot
        // without collapsing or sorting it (LSP SemanticTokensLegend).
        // Modifier labels remain unique for this conservative slice.
        if types.is_empty() || !valid(&types, MAX_LEGEND_TYPES)
            || !valid(&modifiers, MAX_LEGEND_MODIFIERS)
            || modifiers.iter().collect::<BTreeSet<_>>().len()!=modifiers.len() {
            return Err(Failure::InvalidLegend);
        }
        Ok(Self { types, modifiers })
    }
    pub fn token_type(&self, index: u32) -> Option<&str> {
        self.types.get(index as usize).map(String::as_str)
    }
    pub fn token_modifiers(&self, bits: u32) -> impl Iterator<Item=&str> {
        self.modifiers.iter().enumerate().filter_map(move |(i, name)|
            ((bits & (1u32 << i)) != 0).then_some(name.as_str()))
    }
    fn validate_token(&self, kind: u32, modifiers: u32) -> Result<()> {
        if self.token_type(kind).is_none() { return Err(Failure::UnknownType); }
        let defined = (1u32 << self.modifiers.len()) - 1;
        if modifiers & !defined != 0 { return Err(Failure::UnknownModifier); }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Canonical absolute UTF-8 bytes in the exact approved document.
    pub bytes: Range<usize>,
    pub line: u32,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub token_type: u32,
    pub modifier_bits: u32,
}

// Locate one LF, CRLF or standalone CR boundary. This matches Fe's logical
// line model for the supported EOLs, not a split by UTF-8 bytes or Unicode
// line separators. Scan each reached line at most once.
fn line_bounds(source: &str, start: usize) -> (usize, Option<usize>) {
    let bytes=source.as_bytes();
    let mut end=start;
    while end<bytes.len() && !matches!(bytes[end], b'\r'|b'\n') {end+=1;}
    if end==bytes.len(){return (end,None);}
    let next=if bytes[end]==b'\r' && bytes.get(end+1)==Some(&b'\n'){end+2}else{end+1};
    (end,Some(next))
}

/// Monotonic cursor walks source lines and UTF-8 scalars in token order.
/// No per-line vector or O(n^2) rescanning of a long line for every token:
/// line discovery scans each reached byte once, position mapping at most once.
struct Cursor<'a>{
    source:&'a str,
    line:u32,
    end:usize,
    next_line:Option<usize>,
    byte:usize,
    column:u32,
}
impl<'a> Cursor<'a>{
    fn new(source:&'a str)->Self{
        let (end,next_line)=line_bounds(source,0);
        Self{source,line:0,end,next_line,byte:0,column:0}
    }
    fn advance_to_line(&mut self,line:u32)->Result<()>{
        if line<self.line{return Err(Failure::Overlap);}
        // Out-of-range delta never allocates line_count records or loops
        // after the last actual physical line. At most source length + 1.
        while self.line<line{
            let start=self.next_line.ok_or(Failure::LineOutOfBounds)?;
            (self.end,self.next_line)=line_bounds(self.source,start);
            self.line+=1;self.byte=start;self.column=0;
        }
        Ok(())
    }
    fn advance_to_column(&mut self,column:u32)->Result<usize>{
        if column<self.column {return Err(Failure::Overlap);}
        while self.column<column{
            let scalar=self.source[self.byte..self.end].chars().next()
                .ok_or(Failure::ColumnOutOfBounds)?;
            let after=self.column+scalar.len_utf16() as u32;
            if after>column{return Err(Failure::InsideSurrogate);}
            self.byte+=scalar.len_utf8();self.column=after;
        }
        Ok(self.byte)
    }
}

/// Decode LSP full data: [deltaLine, deltaStart, length, typeIndex,
/// modifierBitset] tuples. Coordinates are relative to the previous **start**
/// on the same line; deltaStart on a new line is absolute. Validate *every*
/// tuple (also those whose theme supplies no style). We did not advertise
/// overlapping or multiline token support, so any malformed tuple invalidates
/// the whole response; lexical highlighting is retained. No integer wrapping,
/// guessed columns, stale edits or partial misleading classifications.
pub fn decode_full(source:&str, legend:&Legend, data:&[u32])->Result<Vec<Token>>{
    if source.len()>MAX_SOURCE_BYTES{return Err(Failure::SourceLimit);}
    if data.len()>MAX_TOKENS*5{return Err(Failure::TokenLimit);}
    if !data.len().is_multiple_of(5){return Err(Failure::IncompleteTuple);}
    let mut tokens=Vec::with_capacity(data.len()/5);
    let mut cursor=Cursor::new(source);
    let (mut line,mut previous_start,mut previous_end)=(0u32,0u32,0u32);
    for tuple in data.chunks_exact(5){
        if tuple.iter().any(|v|*v>MAX_UINTEGER){return Err(Failure::InvalidInteger);}
        let (dl,ds,length,kind,mods)=(tuple[0],tuple[1],tuple[2],tuple[3],tuple[4]);
        let next_line=line.checked_add(dl).filter(|v|*v<=MAX_UINTEGER).ok_or(Failure::Overflow)?;
        let start=if dl==0 {
            previous_start.checked_add(ds).filter(|v|*v<=MAX_UINTEGER).ok_or(Failure::Overflow)?
        }else{ds};
        if length==0{return Err(Failure::EmptyToken);}
        let end=start.checked_add(length).filter(|v|*v<=MAX_UINTEGER).ok_or(Failure::Overflow)?;
        if dl==0 && start<previous_end{return Err(Failure::Overlap);}
        legend.validate_token(kind,mods)?;
        cursor.advance_to_line(next_line)?;
        let start_byte=cursor.advance_to_column(start)?;
        let end_byte=cursor.advance_to_column(end)?;
        tokens.push(Token{bytes:start_byte..end_byte,line:next_line,utf16_start:start,
            utf16_end:end,token_type:kind,modifier_bits:mods});
        line=next_line;previous_start=start;previous_end=end;
    }
    Ok(tokens)
}


/// LSP standardized token types and modifiers let an actual server choose a
/// compatible relative legend. Full requests only, no dynamic registration,
/// overlapping/multiline support, refresh, delta, or workspace disclosure.
pub(crate) fn client_capabilities()->Value{
    json!({"dynamicRegistration":false,"requests":{"full":true},
        "tokenTypes":["namespace","type","class","enum","interface","struct","typeParameter",
            "parameter","variable","property","enumMember","event","function","method","macro",
            "keyword","modifier","comment","string","number","regexp","operator","decorator"],
        "tokenModifiers":["declaration","definition","readonly","static","deprecated","abstract",
            "async","modification","documentation","defaultLibrary"],
        "formats":["relative"],"overlappingTokenSupport":false,"multilineTokenSupport":false})
}
/// Invalid optional semantic capabilities must not prevent other real
/// language features from connecting. Missing/range-only/full:false means no
/// provider; malformed full capability or legend is a distinguishable error.
pub(crate) fn negotiated_legend(initialize_result:&Value)->Result<Option<Legend>>{
    let Some(provider)=initialize_result.get("capabilities").and_then(|c|c.get("semanticTokensProvider")) else{return Ok(None);};
    if provider.is_null()||provider==&Value::Bool(false){return Ok(None);}
    let provider=provider.as_object().ok_or(Failure::InvalidLegend)?;
    match provider.get("full"){
        None|Some(Value::Bool(false))=>return Ok(None),
        Some(Value::Bool(true))=>{},
        Some(Value::Object(full)) if full.get("delta").is_none_or(Value::is_boolean)=>{},
        _=>return Err(Failure::InvalidLegend),
    }
    let legend=provider.get("legend").and_then(Value::as_object).ok_or(Failure::InvalidLegend)?;
    fn names(value:Option<&Value>,limit:usize)->Result<Vec<String>>{
        let array=value.and_then(Value::as_array).ok_or(Failure::InvalidLegend)?;
        if array.len()>limit{return Err(Failure::InvalidLegend);}
        array.iter().map(|item|item.as_str().filter(|s|s.len()<=MAX_NAME_BYTES)
            .map(str::to_owned).ok_or(Failure::InvalidLegend)).collect()
    }
    Legend::new(names(legend.get("tokenTypes"),MAX_LEGEND_TYPES)?,
        names(legend.get("tokenModifiers"),MAX_LEGEND_MODIFIERS)?).map(Some)
}
fn decode_result(source:&str,legend:&Legend,value:Value)->Result<Vec<Token>>{
    if value.is_null(){return Ok(Vec::new());}
    let object=value.as_object().ok_or(Failure::InvalidPayload)?;
    if object.contains_key("edits") || object.get("resultId").is_some_and(|id|
        id.as_str().is_none_or(|s|s.len()>256)){return Err(Failure::InvalidPayload);}
    let data=object.get("data").and_then(Value::as_array).ok_or(Failure::InvalidPayload)?;
    if data.len()>MAX_TOKENS*5{return Err(Failure::TokenLimit);}
    if !data.len().is_multiple_of(5){return Err(Failure::IncompleteTuple);}
    let data=data.iter().map(|v|v.as_u64().filter(|n|*n<=u64::from(MAX_UINTEGER))
        .map(|n|n as u32).ok_or(Failure::InvalidInteger)).collect::<Result<Vec<_>>>()?;
    decode_full(source,legend,&data)
}

/// Private receipt created only by the live explicitly approved LocalSession.
/// Its session Arc and monotonic document version identify the precise share
/// (including close/reopen); SharedRevision and epoch distinguish changed or
/// replaced buffers even if bytes are subsequently undone. Retain one bounded
/// source copy for decoding off the UI thread.
#[derive(Debug)]
pub(crate) struct Origin{
    pub(crate) session:Arc<()>,
    pub(crate) uri:String,
    pub(crate) version:i32,
    pub(crate) approval:SharedRevision,
    pub(crate) epoch:u64,
    pub(crate) id:i32,
    pub(crate) language:String,
    pub(crate) source:Arc<str>,
    pub(crate) legend:Arc<Legend>,
}
#[derive(Debug)]
pub struct DecodeJob{
    pub(crate) origin:Arc<Origin>,
    pub(crate) result:Value,
}
impl DecodeJob{
    pub fn request_id(&self)->i32{self.origin.id}
    pub fn uri(&self)->&str{&self.origin.uri}
    /// Convert the already bounded wire array on a controlled worker.
    /// A private batch receipt cannot be relabeled for a different request.
    pub fn decode(self)->Result<Batch>{
        let Self{origin,result}=self;
        let tokens=decode_result(&origin.source,&origin.legend,result)?;
        Ok(Batch{origin,tokens})
    }
}
#[derive(Clone,Debug)]
pub struct Batch{
    pub(crate) origin:Arc<Origin>,
    tokens:Vec<Token>,
}
impl Batch{
    pub fn legend(&self)->&Legend{&self.origin.legend}
    pub fn language_id(&self)->&str{&self.origin.language}
    pub fn uri(&self)->&str{&self.origin.uri}
    pub fn all(&self)->&[Token]{&self.tokens}
    /// Only valid while the owning live session checks this exact batch
    /// against the currently approved editor revision. Query intersection via
    /// binary search; clip spans to actual rendered range at paint.
    pub fn visible(&self,range:Range<usize>)->&[Token]{
        if range.start>=range.end{return &[];}
        let start=self.tokens.partition_point(|t|t.bytes.end<=range.start);
        let stop=start+self.tokens[start..].partition_point(|t|t.bytes.start<range.end);
        &self.tokens[start..stop]
    }
}
/// Separate readout, not an interactive editor query. Existing SessionEvent
/// and QueryKind remain unchanged; poll the session normally, then take this
/// single bounded readout. Invalid/cancelled request never applies an edit.
#[derive(Debug)]
pub struct Response{
    pub id:i32,
    pub outcome:Result<DecodeJob>,
}
#[cfg(test)]
mod tests{
    use super::*;
    fn legend()->Arc<Legend>{
        Arc::new(Legend::new(vec!["variable".into(),"function".into()],
            vec!["declaration".into(),"readonly".into()]).unwrap())
    }
    #[test]fn full_tuples_use_previous_start_and_newline_reset_and_exact_utf16(){
        let source="😀 abcd\r\nλ\txy\nz";
        let l=legend();
        let data=[0,0,2,0,3, 0,3,2,1,0, 0,2,2,0,1,
                  1,0,1,0,0, 0,2,2,1,2, 1,0,1,0,0];
        let result=decode_full(source,&l,&data).unwrap();
        let text=result.iter().map(|t|&source[t.bytes.clone()]).collect::<Vec<_>>();
        assert_eq!(text,["😀","ab","cd","λ","xy","z"]);
        let layout=result.iter().map(|t|(t.line,t.utf16_start,t.utf16_end)).collect::<Vec<_>>();
        assert_eq!(layout,[(0,0,2),(0,3,5),(0,5,7),(1,0,1),(1,2,4),(2,0,1)]);
        assert_eq!(l.token_type(result[1].token_type),Some("function"));
        assert_eq!(l.token_modifiers(result[0].modifier_bits).collect::<Vec<_>>(),["declaration","readonly"]);
    }
    #[test]fn standalone_cr_empty_lines_and_final_line_are_exact(){
        let source="a\r\r\nb\n";
        let tokens=decode_full(source,&legend(),&[0,0,1,0,0, 2,0,1,0,0]).unwrap();
        assert_eq!(tokens[0].bytes,0..1);assert_eq!(tokens[1].bytes,4..5);
        assert_eq!(tokens[1].line,2);
        assert_eq!(decode_full(source,&legend(),&[3,0,1,0,0]),Err(Failure::ColumnOutOfBounds));
        assert_eq!(decode_full(source,&legend(),&[4,0,1,0,0]),Err(Failure::LineOutOfBounds));
    }
    #[test]fn malformed_data_never_produces_partial_output_or_guessed_coordinates(){
        let l=legend();
        for (data,reason) in [
            (vec![0,0,1,0],Failure::IncompleteTuple),
            (vec![0,0,0,0,0],Failure::EmptyToken),
            (vec![0,0,2,2,0],Failure::UnknownType),
            (vec![0,0,2,0,4],Failure::UnknownModifier),
            (vec![0,0,2,0,u32::MAX],Failure::InvalidInteger),
            (vec![0,0,2,0,0,0,1,1,0,0],Failure::Overlap),
            (vec![0,1,1,0,0],Failure::InsideSurrogate),
            (vec![0,0,1,0,0],Failure::InsideSurrogate),
            (vec![0,0,4,0,0],Failure::ColumnOutOfBounds),
            (vec![1,0,1,0,0],Failure::LineOutOfBounds),
            (vec![0,MAX_UINTEGER,1,0,0],Failure::Overflow),
        ]{
            assert_eq!(decode_full("😀x",&l,&data),Err(reason));
        }
    }
    #[test]fn legend_and_resource_caps_are_strict(){
        assert_eq!(Legend::new(vec![],vec![]),Err(Failure::InvalidLegend));
        let aliases=Legend::new(vec!["variable".into(),"function".into(),"variable".into()],vec![]).unwrap();
        assert_eq!(aliases.token_type(2),Some("variable"));
        let tokens=decode_full("abc",&aliases,&[0,0,1,0,0, 0,1,1,1,0, 0,1,1,2,0]).unwrap();
        assert_eq!(tokens.iter().map(|t|t.token_type).collect::<Vec<_>>(),[0,1,2]);
        assert_eq!(decode_full("a",&aliases,&[0,0,1,3,0]),Err(Failure::UnknownType));
        assert_eq!(Legend::new(vec!["x".into()],vec!["m".into(),"m".into()]),Err(Failure::InvalidLegend));
        assert_eq!(Legend::new(vec!["x\n".into()],vec![]),Err(Failure::InvalidLegend));
        let mods=(0..31).map(|i|format!("m{i}")).collect();
        let l=Legend::new(vec!["valid".into()],mods).unwrap();
        assert_eq!(decode_full("a",&l,&[0,0,1,0,1<<30]).unwrap().len(),1);
        assert_eq!(decode_full("a",&l,&[0,0,1,0,1<<31]),Err(Failure::InvalidInteger));
        assert_eq!(decode_full("a",&l,&vec![0;MAX_TOKENS*5+5]),Err(Failure::TokenLimit));
        assert_eq!(decode_full(&"a".repeat(MAX_SOURCE_BYTES+1),&l,&[]),Err(Failure::SourceLimit));
        assert!(decode_full("a",&l,&[]).unwrap().is_empty());
    }
    #[test]fn many_tokens_on_long_line_do_not_require_repeated_prefix_rescans(){
        let source="ab".repeat(MAX_TOKENS);
        let mut data=Vec::with_capacity(MAX_TOKENS*5);
        for i in 0..MAX_TOKENS{
            data.extend_from_slice(&[0,if i==0{0}else{2},1,0,0]);
        }
        let tokens=decode_full(&source,&legend(),&data).unwrap();
        assert_eq!(tokens.len(),MAX_TOKENS);
        assert_eq!(tokens.last().unwrap().bytes,source.len()-2..source.len()-1);
    }
    #[test]fn full_capability_negotiation_refuses_range_only_or_malformed_optional_provider(){
        let good=json!({"capabilities":{"semanticTokensProvider":{"full":{"delta":true},"range":true,
            "legend":{"tokenTypes":["variable"],"tokenModifiers":["readonly"]}}}});
        assert_eq!(negotiated_legend(&good).unwrap().unwrap().token_type(0),Some("variable"));
        assert!(negotiated_legend(&json!({"capabilities":{}})).unwrap().is_none());
        assert!(negotiated_legend(&json!({"capabilities":{"semanticTokensProvider":{"range":true}}})).unwrap().is_none());
        let aliases=json!({"capabilities":{"semanticTokensProvider":{"full":true,
            "legend":{"tokenTypes":["variable","function","variable"],"tokenModifiers":[]}}}});
        let alias_legend=negotiated_legend(&aliases).unwrap().unwrap();
        assert_eq!(alias_legend.token_type(2),Some("variable"));
        assert_eq!(negotiated_legend(&json!({"capabilities":{"semanticTokensProvider":{"full":true,
            "legend":{"tokenTypes":["x",""],"tokenModifiers":[]}}}})),Err(Failure::InvalidLegend));
    }
    #[test]fn json_wire_full_only_no_negative_float_or_delta_coercion(){
        let l=legend();
        assert!(decode_result("a",&l,Value::Null).unwrap().is_empty());
        assert_eq!(decode_result("a",&l,json!({"data":[0,0,1,0,0],"resultId":"1"})).unwrap()[0].bytes,0..1);
        for data in [json!([-1,0,1,0,0]),json!([0,0,1.5,0,0]),json!([0,0,1,0,2147483648u64])]{
            assert_eq!(decode_result("a",&l,json!({"data":data})),Err(Failure::InvalidInteger));
        }
        assert_eq!(decode_result("a",&l,json!({"edits":[],"data":[]})),Err(Failure::InvalidPayload));
    }

}
