//! Safe native subset of Code OSS SnippetFile/SnippetParser/Placeholder.
//! Snippets are explicitly supplied JSONC or strings, never discovered in a
//! profile or fetched. Expansion produces inert text/ranges only; no variables,
//! clipboard, environment, shell, regex transforms or external commands.

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

pub const MAX_SNIPPETS: usize = 512;
pub const MAX_PREFIXES: usize = 32;
pub const MAX_TEMPLATE_BYTES: usize = 64 * 1024;
pub const MAX_EXPANSION_BYTES: usize = 256 * 1024;
pub const MAX_NODES: usize = 4096;
pub const MAX_DEPTH: usize = 32;
pub const MAX_OCCURRENCES: usize = 2048;
pub const MAX_TABSTOP_INDEX: u32 = 9999;
pub const MAX_CHOICES: usize = 64;
pub const MAX_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SUGGESTIONS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidCatalog(String),
    ReadError(String),
    CatalogLimit,
    TemplateTooLarge,
    ExpansionTooLarge,
    DepthLimit,
    NodeLimit,
    OccurrenceLimit,
    IndexLimit,
    Malformed { byte: usize, reason: &'static str },
    UnsupportedVariable(String),
    UnsupportedTransform,
    RecursivePlaceholder(u32),
    ChoiceLimit,
    InvalidRange,
    DocumentTooLarge,
}
impl fmt::Display for Error {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        match self {
            Self::InvalidCatalog(reason)=>write!(f,"Invalid snippet catalog: {reason}"),
            Self::ReadError(reason)=>write!(f,"Could not read selected snippet file: {reason}"),
            Self::CatalogLimit=>write!(f,"Snippet catalog exceeds {MAX_SNIPPETS} entries"),
            Self::TemplateTooLarge=>write!(f,"Snippet template exceeds {MAX_TEMPLATE_BYTES} bytes"),
            Self::ExpansionTooLarge=>write!(f,"Expanded snippet exceeds {MAX_EXPANSION_BYTES} bytes"),
            Self::DepthLimit=>write!(f,"Snippet nesting exceeds {MAX_DEPTH}"),
            Self::NodeLimit=>write!(f,"Snippet has more than {MAX_NODES} elements"),
            Self::OccurrenceLimit=>write!(f,"Expanded snippet has more than {MAX_OCCURRENCES} tabstop occurrences"),
            Self::IndexLimit=>write!(f,"Snippet tabstop index exceeds {MAX_TABSTOP_INDEX}"),
            Self::Malformed{byte,reason}=>write!(f,"Malformed snippet at byte {byte}: {reason}"),
            Self::UnsupportedVariable(name)=>write!(f,"Snippet variable {name} is not supported (variables are never read)"),
            Self::UnsupportedTransform=>write!(f,"Snippet placeholder/variable transforms are not supported"),
            Self::RecursivePlaceholder(index)=>write!(f,"Recursive snippet placeholder ${index}"),
            Self::ChoiceLimit=>write!(f,"Snippet choice exceeds {MAX_CHOICES} options"),
            Self::InvalidRange=>write!(f,"Select a valid UTF-8 byte range in the current document"),
            Self::DocumentTooLarge=>write!(f,"Snippet insertion exceeds the current document size limit"),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Issue {
    pub name:String,
    pub reason:String,
}

#[derive(Debug,Clone)]
pub struct Snippet {
    pub name:String,
    pub group:Option<String>,
    pub prefixes:Vec<String>,
    pub scopes:Vec<String>,
    pub body:String,
    pub description:Option<String>,
    pub is_file_template:bool,
}
impl Snippet {
    pub fn expand(&self)->Result<Expansion,Error>{expand(&self.body)}

    pub fn matches_language(&self,language:&str)->bool{
        self.scopes.is_empty() || self.scopes.iter().any(|scope|language==scope.as_str() || language.strip_prefix(scope.as_str()).is_some_and(|rest|rest.starts_with('.')))
    }
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Suggestion {
    pub snippet_index:usize,
    pub prefix:String,
    pub exact_prefix:bool,
}

#[derive(Debug,Clone,Default)]
pub struct Catalog {
    pub snippets:Vec<Snippet>,
    pub issues:Vec<Issue>,
}
impl Catalog {
    /// A caller-supplied default scope list takes precedence over each
    /// declaration's comma-separated scope, like Code OSS SnippetFile.
    /// Passing None means global / per-entry scope; no filesystem inference.
    pub fn parse_jsonc(text:&str, default_scopes:Option<&[&str]>)->Result<Self,Error>{
        let value=fe_settings::parse_jsonc(text).map_err(Error::InvalidCatalog)?;
        let object=value.as_object().ok_or_else(||Error::InvalidCatalog("expected named snippet object".into()))?;
        let mut catalog=Self::default();
        let mut entries=0usize;
        for (name,value) in object {
            let Some(obj)=value.as_object() else {
                catalog.issue(name,"Snippet entry must be an object");
                entries+=1;
                if entries>MAX_SNIPPETS{return Err(Error::CatalogLimit);}
                continue;
            };
            if obj.contains_key("body") {
                entries+=1;
                if entries>MAX_SNIPPETS{return Err(Error::CatalogLimit);}
                catalog.add(name,None,obj,default_scopes);
            } else {
                // Code OSS allows one level of named group objects.
                for (child_name,child) in obj {
                    entries+=1;
                    if entries>MAX_SNIPPETS{return Err(Error::CatalogLimit);}
                    if let Some(child_obj)=child.as_object(){
                        catalog.add(child_name,Some(name),child_obj,default_scopes);
                    } else {
                        catalog.issue(child_name,"Grouped snippet entry must be an object");
                    }
                }
            }
        }
        Ok(catalog)
    }

    /// The original open-license Code OSS snippet files below are embedded
    /// exactly. Dynamic unsupported entries are excluded and diagnosed by
    /// the same parser as explicitly imported files.
    pub fn bundled() -> Result<Self, Error> {
        const SOURCES: &[(&[&str], &str)] = &[
            (&["javascript", "javascriptreact"], include_str!("../upstream/javascript/snippets/javascript.code-snippets")),
            (&["typescript", "typescriptreact"], include_str!("../upstream/typescript-basics/snippets/typescript.code-snippets")),
            (&["markdown"], include_str!("../upstream/markdown-basics/snippets/markdown.code-snippets")),
            (&["swift"], include_str!("../upstream/swift/snippets/swift.code-snippets")),
            (&["c"], include_str!("../upstream/cpp/snippets/c.code-snippets")),
            (&["cpp"], include_str!("../upstream/cpp/snippets/cpp.code-snippets")),
            (&["html"], include_str!("../upstream/html/snippets/html.code-snippets")),
            (&["bat"], include_str!("../upstream/bat/snippets/batchfile.code-snippets")),
            (&["coffeescript"], include_str!("../upstream/coffeescript/snippets/coffeescript.code-snippets")),
            (&["csharp"], include_str!("../upstream/csharp/snippets/csharp.code-snippets")),
            (&["fsharp"], include_str!("../upstream/fsharp/snippets/fsharp.code-snippets")),
            (&["groovy"], include_str!("../upstream/groovy/snippets/groovy.code-snippets")),
            (&["java"], include_str!("../upstream/java/snippets/java.code-snippets")),
            (&["php"], include_str!("../upstream/php/snippets/php.code-snippets")),
            (&["vb"], include_str!("../upstream/vb/snippets/vb.code-snippets")),
        ];
        let mut catalog=Self::default();
        for &(scope,text) in SOURCES {
            let parsed=Self::parse_jsonc(text,Some(scope))?;
            if catalog.snippets.len()+parsed.snippets.len()>MAX_SNIPPETS {return Err(Error::CatalogLimit);}
            catalog.snippets.extend(parsed.snippets);
            catalog.issues.extend(parsed.issues.into_iter().map(|mut issue| {
                issue.name=format!("{}: {}",scope[0],issue.name);
                issue
            }));
        }
        Ok(catalog)
    }

    /// Open only the one local file explicitly provided by the caller.
    /// No profile enumeration or automatic workspace search.
    pub fn load_file(path:&std::path::Path,default_scopes:Option<&[&str]>)->Result<Self,Error>{
        let text=read_selected(path).map_err(|err|Error::ReadError(err.to_string()))?;
        Self::parse_jsonc(&text,default_scopes)
    }

    fn issue(&mut self,name:&str,reason:impl Into<String>){
        self.issues.push(Issue{name:name.chars().take(160).collect(),reason:reason.into()});
    }

    fn add(&mut self,name:&str,group:Option<&str>,value:&Map<String,Value>,default_scopes:Option<&[&str]>){
        match parse_entry(name,group,value,default_scopes) {
            Ok(snippet)=>self.snippets.push(snippet),
            Err(reason)=>self.issue(name,reason),
        }
    }

    /// Explicit local picker candidates. Case-insensitive exact prefix first,
    /// then prefix starts-with, then in-order abbreviation. Global entries
    /// match any language; dotted language fallback matches Code OSS.
    /// Whole-file templates are not offered for ordinary range insertion.
    pub fn suggest(&self,language:&str,query:&str)->Vec<Suggestion>{
        self.suggestions(language,query,false)
    }

    /// Explicit caller opt-in to whole-file-template entries. Merely listing
    /// them does not authorize replacing a document.
    pub fn suggest_file_templates(&self,language:&str,query:&str)->Vec<Suggestion>{
        self.suggestions(language,query,true)
    }

    fn suggestions(&self,language:&str,query:&str,templates:bool)->Vec<Suggestion>{
        if query.len()>512 || language.len()>256{return Vec::new();}
        let query=query.to_lowercase();
        let mut ranked=Vec::new();
        for (index,snippet) in self.snippets.iter().enumerate(){
            if snippet.is_file_template != templates || !snippet.matches_language(language){continue;}
            for prefix in &snippet.prefixes {
                let lower=prefix.to_lowercase();
                let rank=if lower==query{0}
                else if lower.starts_with(&query){1}
                else if !query.is_empty() && subsequence(&query,&lower){2}
                else if prefix.is_empty() && snippet.name.to_lowercase().contains(&query){3}
                else{continue};
                ranked.push((rank,prefix.len(),snippet.name.to_lowercase(),index,prefix.clone()));
            }
        }
        ranked.sort();
        ranked.into_iter().take(MAX_SUGGESTIONS).map(|(rank,_,_,snippet_index,prefix)|Suggestion{snippet_index,prefix,exact_prefix:rank==0}).collect()
    }
}

fn subsequence(query:&str,target:&str)->bool{
    let mut target=target.chars();
    query.chars().all(|wanted|target.by_ref().any(|ch|ch==wanted))
}

fn parse_entry(name:&str,group:Option<&str>,obj:&Map<String,Value>,default_scopes:Option<&[&str]>)->Result<Snippet,String>{
    if obj.contains_key("include")||obj.contains_key("exclude"){
        return Err("Path-scoped include/exclude snippets are not supported; entry was not loaded".into());
    }
    let body=match obj.get("body"){
        Some(Value::String(text))=>text.clone(),
        Some(Value::Array(lines))=>lines.iter().map(|v|v.as_str().ok_or("Snippet body lines must be strings")).collect::<Result<Vec<_>,_>>()?.join("\n"),
        _=>return Err("Snippet body must be a string or array of strings".into()),
    };
    if body.len()>MAX_TEMPLATE_BYTES{return Err(Error::TemplateTooLarge.to_string());}
    let prefixes=match obj.get("prefix") {
        None=>vec![String::new()],
        Some(Value::String(prefix))=>vec![prefix.clone()],
        Some(Value::Array(prefixes))=>{
            if prefixes.len()>MAX_PREFIXES{return Err("Too many snippet prefixes".into());}
            prefixes.iter().map(|v|v.as_str().map(str::to_owned).ok_or("Snippet prefixes must be strings")).collect::<Result<Vec<_>,_>>()?
        }
        _=>return Err("Snippet prefix must be a string or string array".into()),
    };
    let mut prefixes=prefixes;
    if prefixes.is_empty(){prefixes.push(String::new());}
    if prefixes.iter().any(|p|p.len()>256 || p.chars().any(|c|matches!(c,'\n'|'\r'))){return Err("Snippet prefix too long or multiline".into());}
    let mut scopes=if let Some(scopes)=default_scopes {scopes.iter().map(|s|s.trim().to_owned()).collect::<Vec<_>>()}
        else{match obj.get("scope"){
            None=>Vec::new(),
            Some(Value::String(s))=>s.split(',').map(|s|s.trim().to_owned()).collect(),
            _=>return Err("Snippet scope must be a comma-separated language string".into()),
        }};
    scopes.retain(|s|!s.is_empty());
    scopes.sort();scopes.dedup();
    if scopes.len()>32||scopes.iter().any(|s|s.len()>128 ||s.chars().any(char::is_control)){return Err("Snippet scope exceeds supported limits".into());}
    let description=match obj.get("description"){
        None=>None,
        Some(Value::String(s))=>Some(s.clone()),
        Some(Value::Array(lines))=>Some(lines.iter().map(|v|v.as_str().ok_or("Description lines must be strings")).collect::<Result<Vec<_>,_>>()?.join("\n")),
        _=>return Err("Snippet description must be a string or array of strings".into()),
    };
    let is_file_template=match obj.get("isFileTemplate"){
        None=>false,
        Some(Value::Bool(v))=>*v,
        _=>return Err("isFileTemplate must be boolean".into()),
    };
    // Parse and expand here to filter unsupported dynamic entries out of the
    // picker rather than silently suggesting something it cannot insert.
    expand(&body).map_err(|e|e.to_string())?;
    Ok(Snippet{name:name.into(),group:group.map(str::to_owned),prefixes,scopes,body,description,is_file_template})
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Span {
    pub bytes:Range<usize>,
    pub chars:Range<usize>,
    pub utf16:Range<usize>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Tabstop {
    pub index:u32,
    /// Relative spans in Expansion; document-relative spans in InsertPlan.
    /// A repeated placeholder has multiple linked occurrences.
    pub ranges:Vec<Span>,
    pub choices:Vec<String>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Expansion {
    pub text:String,
    pub tabstops:Vec<Tabstop>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct InsertPlan {
    pub range:Range<usize>,
    pub text:String,
    pub tabstops:Vec<Tabstop>,
}
impl Expansion {
    /// Prepare a replacement for exactly the given range, using original
    /// document CRLF/CR conventions when uniform. Does not modify anything.
    pub fn plan_insert(&self,document:&str,range:Range<usize>)->Result<InsertPlan,Error>{
        if document.len()>MAX_DOCUMENT_BYTES{return Err(Error::DocumentTooLarge);}
        if range.start>range.end ||range.end>document.len()||!document.is_char_boundary(range.start)||!document.is_char_boundary(range.end)
            || inside_crlf(document,range.start)||inside_crlf(document,range.end){
            return Err(Error::InvalidRange);
        }
        if self.text.len()>MAX_EXPANSION_BYTES{return Err(Error::ExpansionTooLarge);}
        let mut endpoints=BTreeMap::new();
        let mut occurrences=0usize;
        for stop in &self.tabstops{
            for span in &stop.ranges{
                occurrences=occurrences.saturating_add(1);
                if occurrences>MAX_OCCURRENCES{return Err(Error::OccurrenceLimit);}
                if span.bytes.start>span.bytes.end||span.bytes.end>self.text.len()||!self.text.is_char_boundary(span.bytes.start)||!self.text.is_char_boundary(span.bytes.end){return Err(Error::InvalidRange);}
                endpoints.insert(span.bytes.start,(0usize,0usize));
                endpoints.insert(span.bytes.end,(0usize,0usize));
            }
        }
        let mut previous=0;
        let mut chars=0;
        let mut utf16=0;
        for (&byte,units) in &mut endpoints{
            for ch in self.text[previous..byte].chars(){chars+=1;utf16+=ch.len_utf16();}
            *units=(chars,utf16);previous=byte;
        }
        let (text, insertion_points)=conform_line_endings(&self.text,document);
        if text.len()>MAX_EXPANSION_BYTES||document.len().saturating_sub(range.len()).saturating_add(text.len())>MAX_DOCUMENT_BYTES{return Err(Error::DocumentTooLarge);}
        let prefix=&document[..range.start];
        let char_base=prefix.chars().count();
        let utf16_base=prefix.encode_utf16().count();
        let offset=|local:usize| local + insertion_points.partition_point(|point|*point<=local);
        let map=|span:&Span|->Result<Span,Error>{
            let start=offset(span.bytes.start);let end=offset(span.bytes.end);
            let (local_chars_start,local_utf16_start)=endpoints[&span.bytes.start];
            let (local_chars_end,local_utf16_end)=endpoints[&span.bytes.end];
            let chars_start=char_base+local_chars_start+(start-span.bytes.start);
            let chars_end=char_base+local_chars_end+(end-span.bytes.end);
            let utf16_start=utf16_base+local_utf16_start+(start-span.bytes.start);
            let utf16_end=utf16_base+local_utf16_end+(end-span.bytes.end);
            Ok(Span{bytes:range.start+start..range.start+end,chars:chars_start..chars_end,utf16:utf16_start..utf16_end})
        };
        let tabstops=self.tabstops.iter().map(|stop|Ok(Tabstop{index:stop.index,ranges:stop.ranges.iter().map(map).collect::<Result<Vec<_>,Error>>()?,choices:stop.choices.clone()})).collect::<Result<Vec<_>,Error>>()?;
        Ok(InsertPlan{range,text,tabstops})
    }
}
fn inside_crlf(text:&str,offset:usize)->bool{
    offset>0&&offset<text.len()&&text.as_bytes()[offset-1]==b'\r'&&text.as_bytes()[offset]==b'\n'
}
fn conform_line_endings(text:&str,document:&str)->(String,Vec<usize>){
    let mut crlf=false;let mut bare_cr=false;let mut bare_lf=false;
    let mut bytes=document.bytes().peekable();
    while let Some(b)=bytes.next(){match b{
        b'\r' if bytes.peek()==Some(&b'\n')=>{bytes.next();crlf=true;},
        b'\r'=>bare_cr=true,b'\n'=>bare_lf=true,_=>{},
    }}
    // Existing literal CRLF inside supplied snippet stays untouched. The
    // LF-joined snippet body is adjusted for ordinary uniform documents.
    if crlf && !bare_cr && !bare_lf {
        let mut out=String::with_capacity(text.len());let mut inserted=Vec::new();
        for (i,ch) in text.char_indices(){
            if ch=='\n'&&(i==0||text.as_bytes()[i-1]!=b'\r'){out.push('\r');inserted.push(i+1);}
            out.push(ch);
        }
        (out,inserted)
    } else if bare_cr && !crlf && !bare_lf && !text.contains('\r') {
        (text.replace('\n',"\r"),Vec::new())
    } else {(text.to_owned(),Vec::new())}
}

#[derive(Debug,Clone)]
pub struct TabstopSession{
    stops:Vec<Tabstop>,
    current:Option<usize>,
}
impl TabstopSession{
    pub fn new(stops:Vec<Tabstop>)->Self{let current=(!stops.is_empty()).then_some(0);Self{stops,current}}
    pub fn current(&self)->Option<&Tabstop>{self.current.and_then(|i|self.stops.get(i))}
    pub fn advance(&mut self)->Option<&Tabstop>{
        let next=self.current?.saturating_add(1);
        self.current=(next<self.stops.len()).then_some(next);
        self.current()
    }
    pub fn previous(&mut self)->Option<&Tabstop>{
        self.current=Some(self.current?.saturating_sub(1));
        self.current()
    }
}

#[derive(Clone)]
enum Node{
    Text(String),
    Placeholder{index:u32,default:Option<DefaultValue>},
}
#[derive(Clone)]
enum DefaultValue{
    Nodes(Vec<Node>),
    Choice(Vec<String>),
}

pub fn expand(template:&str)->Result<Expansion,Error>{
    if template.len()>MAX_TEMPLATE_BYTES{return Err(Error::TemplateTooLarge);}
    let mut parser=Parser{source:template,pos:0,nodes:0};
    let nodes=parser.parse_nodes(0,false)?;
    let mut defaults=BTreeMap::new();
    collect_defaults(&nodes,&mut defaults);
    let mut render=Render::default();
    render_nodes(&nodes,&defaults,&mut Vec::new(),&mut render,0)?;
    // Explicit terminal cursor stop is always available. Positive stops are
    // ordered numerically, and stop 0 is visited last (Code OSS compareByIndex).
    if !render.groups.contains_key(&0){
        let position=render.position();
        render.add_range(0,position.clone(),position,&[])?;
    }
    let terminal=render.groups.remove(&0);
    let mut stops:Vec<Tabstop>=render.groups.into_values().collect();
    if let Some(terminal)=terminal{stops.push(terminal);}
    for stop in &mut stops {stop.ranges.sort_by_key(|span|(span.bytes.start,span.bytes.end));}
    Ok(Expansion{text:render.text,tabstops:stops})
}

struct Parser<'a>{source:&'a str,pos:usize,nodes:usize}
impl Parser<'_>{
    fn peek(&self)->Option<char>{self.source[self.pos..].chars().next()}
    fn next(&mut self)->Option<char>{let ch=self.peek()?;self.pos+=ch.len_utf8();Some(ch)}
    fn malformed(&self,reason:&'static str)->Error{Error::Malformed{byte:self.pos,reason}}
    fn push(&mut self,out:&mut Vec<Node>,node:Node)->Result<(),Error>{
        self.nodes+=1;if self.nodes>MAX_NODES{return Err(Error::NodeLimit);}out.push(node);Ok(())
    }
    fn flush(&mut self,out:&mut Vec<Node>,text:&mut String)->Result<(),Error>{
        if !text.is_empty(){self.push(out,Node::Text(std::mem::take(text)))?;} Ok(())
    }
    fn parse_nodes(&mut self,depth:usize,closing:bool)->Result<Vec<Node>,Error>{
        if depth>MAX_DEPTH{return Err(Error::DepthLimit);}
        let mut out=Vec::new();let mut text=String::new();
        while let Some(ch)=self.next(){
            match ch {
                '}' if closing=>{self.flush(&mut out,&mut text)?;return Ok(out);}
                '\\'=>match self.peek(){
                    Some('$'|'}'|'\\')=>text.push(self.next().unwrap()),
                    _=>text.push('\\'),
                },
                '$'=>{
                    let begin=self.pos;
                    match self.parse_dollar(depth)?{
                        Some(node)=>{self.flush(&mut out,&mut text)?;self.push(&mut out,node)?;},
                        None=>{self.pos=begin;text.push('$');},
                    }
                }
                _=>text.push(ch),
            }
        }
        if closing{return Err(self.malformed("missing closing brace"));}
        self.flush(&mut out,&mut text)?;
        Ok(out)
    }
    fn parse_dollar(&mut self,depth:usize)->Result<Option<Node>,Error>{
        let braced=self.peek()==Some('{');
        if braced{self.next();}
        let Some(ch)=self.peek() else{
            if braced{return Err(self.malformed("missing tabstop index"));}
            return Ok(None);
        };
        if ch.is_ascii_alphabetic()||ch=='_' {
            let start=self.pos;
            while self.peek().is_some_and(|ch|ch.is_ascii_alphanumeric()||ch=='_'){self.next();}
            return Err(Error::UnsupportedVariable(self.source[start..self.pos].chars().take(128).collect()));
        }
        if !ch.is_ascii_digit(){
            if braced{return Err(self.malformed("expected numeric tabstop"));}
            return Ok(None);
        }
        let index=self.parse_index()?;
        if !braced{return Ok(Some(Node::Placeholder{index,default:None}));}
        let default=match self.next(){
            Some('}')=>None,
            Some(':')=>Some(DefaultValue::Nodes(self.parse_nodes(depth+1,true)?)),
            Some('|') if index>0=>Some(DefaultValue::Choice(self.parse_choices()?)),
            Some('|')=>return Err(self.malformed("final tabstop cannot be a choice")),
            Some('/')=>return Err(Error::UnsupportedTransform),
            _=>return Err(self.malformed("expected closing brace, default or choice")),
        };
        Ok(Some(Node::Placeholder{index,default}))
    }
    fn parse_index(&mut self)->Result<u32,Error>{
        let mut index=0u32;
        while let Some(ch)=self.peek().filter(|c|c.is_ascii_digit()){
            self.next();
            index=index.checked_mul(10).and_then(|n|n.checked_add(ch.to_digit(10).unwrap())).ok_or(Error::IndexLimit)?;
            if index>MAX_TABSTOP_INDEX{return Err(Error::IndexLimit);}
        }
        Ok(index)
    }
    fn parse_choices(&mut self)->Result<Vec<String>,Error>{
        let mut choices=Vec::new();let mut option=String::new();
        while let Some(ch)=self.next(){
            match ch{
                '\\'=>match self.peek(){
                    Some(','|'|'|'\\')=>option.push(self.next().unwrap()),
                    _=>option.push('\\'),
                },
                ','|'|'=>{
                    if option.is_empty(){return Err(self.malformed("empty choice"));}
                    if choices.len()>=MAX_CHOICES{return Err(Error::ChoiceLimit);}
                    choices.push(std::mem::take(&mut option));
                    if ch=='|' {
                        if self.next()!=Some('}') {return Err(self.malformed("choice must end with |}"));}
                        return Ok(choices);
                    }
                }
                _=>option.push(ch),
            }
        }
        Err(self.malformed("unterminated choice"))
    }
}

fn nonempty(value:&DefaultValue)->bool{match value{DefaultValue::Nodes(nodes)=>!nodes.is_empty(),DefaultValue::Choice(choices)=>!choices.is_empty()}}
fn collect_defaults<'a>(nodes:&'a [Node],defaults:&mut BTreeMap<u32,&'a DefaultValue>){
    for node in nodes{
        if let Node::Placeholder{index,default:Some(value)}=node{
            if *index!=0&&nonempty(value){defaults.entry(*index).or_insert(value);}
            if let DefaultValue::Nodes(children)=value{collect_defaults(children,defaults);}
        }
    }
}
#[derive(Clone)]
struct Position{bytes:usize,chars:usize,utf16:usize}
#[derive(Default)]
struct Render{
    text:String,
    chars:usize,
    utf16:usize,
    occurrences:usize,
    groups:BTreeMap<u32,Tabstop>,
}
impl Render{
    fn position(&self)->Position{Position{bytes:self.text.len(),chars:self.chars,utf16:self.utf16}}
    fn append(&mut self,text:&str)->Result<(),Error>{
        if self.text.len().saturating_add(text.len())>MAX_EXPANSION_BYTES{return Err(Error::ExpansionTooLarge);}
        self.text.push_str(text); self.chars+=text.chars().count();self.utf16+=text.encode_utf16().count();Ok(())
    }
    fn add_range(&mut self,index:u32,start:Position,end:Position,choices:&[String])->Result<(),Error>{
        self.occurrences+=1;if self.occurrences>MAX_OCCURRENCES{return Err(Error::OccurrenceLimit);}
        let group=self.groups.entry(index).or_insert_with(||Tabstop{index,ranges:Vec::new(),choices:choices.to_vec()});
        group.ranges.push(Span{bytes:start.bytes..end.bytes,chars:start.chars..end.chars,utf16:start.utf16..end.utf16});
        Ok(())
    }
}
fn render_nodes(nodes:&[Node],defaults:&BTreeMap<u32,&DefaultValue>,stack:&mut Vec<u32>,render:&mut Render,depth:usize)->Result<(),Error>{
    if depth>MAX_DEPTH{return Err(Error::DepthLimit);}
    for node in nodes{
        match node{
            Node::Text(text)=>render.append(text)?,
            Node::Placeholder{index,default}=>{
                let start=render.position();
                let selected=if *index==0{default.as_ref()}else{defaults.get(index).copied()};
                let mut choices:&[String]=&[];
                if let Some(value)=selected{
                    if stack.contains(index){return Err(Error::RecursivePlaceholder(*index));}
                    stack.push(*index);
                    match value{
                        DefaultValue::Nodes(children)=>render_nodes(children,defaults,stack,render,depth+1)?,
                        DefaultValue::Choice(options)=>{render.append(options.first().unwrap())?;choices=options;},
                    }
                    stack.pop();
                }
                render.add_range(*index,start,render.position(),choices)?;
            }
        }
    }
    Ok(())
}

fn read_selected(path:&std::path::Path)->std::io::Result<String>{
    use std::io::{self,Read};
    let meta=std::fs::symlink_metadata(path)?;
    if !meta.is_file(){return Err(io::Error::new(io::ErrorKind::InvalidInput,"A regular non-symlink snippet file is required."));}
    if meta.len()>fe_settings::MAX_CONFIG_BYTES as u64{return Err(io::Error::new(io::ErrorKind::InvalidData,"Snippet file exceeds size limit."));}
    #[cfg(unix)]
    let file:std::fs::File={
        use rustix::fs::{open,Mode,OFlags};
        open(path,OFlags::RDONLY|OFlags::NOFOLLOW|OFlags::NONBLOCK|OFlags::CLOEXEC,Mode::empty())?.into()
    };
    #[cfg(not(unix))]
    let file=std::fs::File::open(path)?;
    if !file.metadata()?.is_file(){return Err(io::Error::new(io::ErrorKind::InvalidInput,"A regular snippet file is required."));}
    let mut bytes=Vec::new();
    file.take((fe_settings::MAX_CONFIG_BYTES+1) as u64).read_to_end(&mut bytes)?;
    if bytes.len()>fe_settings::MAX_CONFIG_BYTES{return Err(io::Error::new(io::ErrorKind::InvalidData,"Snippet file exceeds size limit."));}
    String::from_utf8(bytes).map_err(|_|io::Error::new(io::ErrorKind::InvalidData,"Snippet file is not UTF-8."))
}
