//! Bounded, source-driven native TextMate syntax tokenization. Exact grammar
//! assets and language associations derive from pinned Code OSS manifests.
//! This is not vscode-textmate parity: regex dialect, retokenized captures,
//! anchor handling and complex injection selectors have explicit limits.
#![deny(unsafe_code)]
mod association;
mod embedded;
mod grammar;
mod selector;
mod regex_backend;
pub use association::Language;
use association::Associations;
use regex_backend::{Captures, Regex};
use grammar::{Capture, Grammars, Injection, RuleId};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet, HashMap, HashSet}, ops::Range, path::Path, rc::Rc, time::{Duration,Instant}};

#[cfg(feature="native-onig")]
pub const REGEX_BACKEND:&str="Native Oniguruma";
#[cfg(not(feature="native-onig"))]
pub const REGEX_BACKEND:&str="Pure Rust (partial Oniguruma dialect)";
pub const MAX_BYTES:usize=64*1024;
pub const MAX_LINE_BYTES:usize=8192;
pub const MAX_LINES:usize=2048;
pub const MAX_TOKENS:usize=32_768;
const MAX_STACK:usize=96;
const MAX_CAPTURE_DEPTH:usize=8;
const MAX_CAPTURE_RUNS:usize=2048;
const MAX_CAPTURE_BYTES:usize=1024*1024;
const MAX_CAPTURE_SPANS:usize=MAX_TOKENS*2;
const MAX_SEARCHES:usize=150_000;
const MAX_REGEX_CACHE:usize=1024;
const MAX_FLATTEN_CACHE:usize=512;
const MAX_DIAGNOSTICS:usize=64;
const MAX_PATTERN_BYTES:usize=32*1024;

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Token{
    pub range:Range<usize>,
    pub scopes:Vec<String>,
}
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub struct Highlight{
    pub scope:Option<String>,
    pub tokens:Vec<Token>,
    pub warnings:Vec<String>,
    pub limited:Option<String>,
    pub searches:usize,
    /// Started bounded capture-subgrammar scans, including nested calls.
    pub capture_runs:usize,
}
type RegexResult=Result<Rc<Regex>,String>;
type FlatKey=(RuleId,RuleId,bool);
type Flattened=(Rc<Vec<RuleId>>,Rc<Vec<String>>);
pub struct Engine{
    association:Associations,
    grammar:Grammars,
    assets:HashMap<String,&'static str>,
    injection_assets:HashMap<String,Vec<String>>,
    injection_selectors:HashMap<RuleId,String>,
    regexes:HashMap<String,RegexResult>,
    flattened:HashMap<FlatKey,Flattened>,
}
#[derive(Clone)]
struct Frame{
    rule:RuleId,
    end:Option<String>,
    while_match:Option<String>,
    name:Vec<String>,
    content:Vec<String>,
}
#[derive(Clone)]
enum Action { Pattern(RuleId), End }
struct Candidate{
    action:Action,
    expr:Rc<Regex>,
    range:Range<usize>,
}
struct Budget{
    searches:usize,
    warnings:BTreeSet<String>,
    limited:Option<String>,
    deadline:Option<Instant>,
    capture_depth:usize,
    capture_runs:usize,
    capture_bytes:usize,
    capture_spans:usize,
}
impl Budget{
    fn new(deadline:Option<Instant>)->Self{Self{searches:0,warnings:BTreeSet::new(),limited:None,deadline,capture_depth:0,capture_runs:0,capture_bytes:0,capture_spans:0}}
    fn warn(&mut self,message:String){if self.warnings.len()<MAX_DIAGNOSTICS {self.warnings.insert(message);}}
    fn search(&mut self)->bool{
        if self.searches.is_multiple_of(32) && self.deadline.is_some_and(|deadline|Instant::now()>=deadline){self.limit("cooperative syntax time budget");return false;}
        if self.searches>=MAX_SEARCHES{self.limited=Some("regex search budget".into());false}else{
            self.searches+=1;true
        }
    }
    fn limit(&mut self,message:&str){self.limited.get_or_insert_with(||message.into());}
    fn enter_capture(&mut self,bytes:usize,scopes:usize)->bool{
        if self.limited.is_some(){return false;}
        if self.capture_depth>=MAX_CAPTURE_DEPTH||scopes>=MAX_STACK*4{
            self.warn("capture retokenization nesting bound reached".into());return false;
        }
        if self.capture_runs>=MAX_CAPTURE_RUNS||self.capture_bytes.saturating_add(bytes)>MAX_CAPTURE_BYTES
            ||self.capture_spans>=MAX_CAPTURE_SPANS{
            self.warn("capture retokenization work bound reached".into());return false;
        }
        self.capture_depth+=1;self.capture_runs+=1;self.capture_bytes+=bytes;
        true
    }
    fn leave_capture(&mut self,spans:usize)->bool{
        self.capture_depth-=1;
        let total=self.capture_spans.saturating_add(spans);
        if total>MAX_CAPTURE_SPANS{
            self.capture_spans=MAX_CAPTURE_SPANS;
            self.warn("capture retokenization emitted-span bound reached".into());
            return false;
        }
        self.capture_spans=total;true
    }
}
impl Engine{
    /// Index embedded, immutable sources and load grammar dependencies lazily.
    /// No filesystem/network access. Build
    /// this once in a background syntax worker, not on each editor frame.
    pub fn bundled()->Result<Self,String>{
        let index:Value=serde_json::from_str(embedded::INDEX).map_err(|e|e.to_string())?;
        let association=Associations::from_index(&index);
        let bytes=embedded::GRAMMARS.iter().copied().collect::<HashMap<_,_>>();
        let mut assets=HashMap::new();
        let mut injection_assets:HashMap<String,Vec<String>>=HashMap::new();
        for entry in index["grammars"].as_array().into_iter().flatten(){
            let scope=entry["scope"].as_str().ok_or("grammar entry lacks scope")?;
            let asset=entry["asset"].as_str().ok_or("grammar entry lacks asset")?;
            assets.insert(scope.to_owned(),*bytes.get(asset).ok_or_else(||format!("missing embedded asset {asset}"))?);
            for contribution in entry["contributions"].as_array().into_iter().flatten(){
                for dest in contribution["injectTo"].as_array().into_iter().flatten().filter_map(Value::as_str){
                    injection_assets.entry(dest.into()).or_default().push(scope.into());
                }
            }
        }
        Ok(Self{association,grammar:Grammars::default(),assets,injection_assets,injection_selectors:HashMap::new(),regexes:HashMap::new(),flattened:HashMap::new()})
    }
    // Only parse a grammar when first requested and then recursively load
    // the pinned external scopes it references. This avoids eagerly parsing
    // all 7 MB of grammar assets on editor startup.
    fn ensure_scope(&mut self,scope:&str)->Result<RuleId,String>{
        if let Some(&root)=self.grammar.roots.get(scope){return Ok(root);}
        let text=*self.assets.get(scope).ok_or_else(||format!("Missing bundled grammar {scope}"))?;
        let parsed:Value=serde_json::from_str(text).map_err(|e|format!("{scope}: {e}"))?;
        if parsed["scopeName"].as_str()!=Some(scope){return Err(format!("Grammar scope mismatch: {scope}"));}
        let root=self.grammar.add(scope,&parsed)?;
        if let Some(selector)=parsed["injectionSelector"].as_str(){self.injection_selectors.insert(root,selector.into());}
        let mut dependencies=BTreeSet::new();
        external_includes(&parsed,&mut dependencies);
        drop(parsed);
        for dependency in dependencies{
            if self.assets.contains_key(&dependency){self.ensure_scope(&dependency)?;}
        }
        for injection in self.injection_assets.get(scope).cloned().unwrap_or_default(){
            match self.ensure_scope(&injection){
                Ok(source)=>if let Some(selector)=self.injection_selectors.get(&source){
                    self.grammar.injections.entry(root).or_default().push(Injection{selector:selector.clone(),rule:source});
                }else{self.grammar.diagnostics.push(format!("missing selector for injection {injection} into {scope}"));},
                Err(e)=>self.grammar.diagnostics.push(e),
            }
        }
        Ok(root)
    }
    pub fn languages(&self)->impl Iterator<Item=&Language>{self.association.languages.values()}
    pub fn grammar_count(&self)->usize{self.assets.len()}
    pub fn loaded_grammar_count(&self)->usize{self.grammar.roots.len()}
    pub fn diagnostics(&self)->impl Iterator<Item=&str>{
        self.association.diagnostics.iter().chain(&self.grammar.diagnostics).map(String::as_str)
    }
    pub fn language_for(&self,path:&Path,first_line:Option<&str>)->Option<&Language>{self.association.detect(path,first_line)}

    fn compiled(&mut self,pattern:&str,first:bool,anchor:bool,budget:&mut Budget)->Option<Rc<Regex>>{
        let pattern=anchors(pattern,first,anchor);
        #[cfg(not(feature="native-onig"))]
        let pattern=normalize_oniguruma(&pattern);
        if pattern.len()>MAX_PATTERN_BYTES{budget.warn("oversized grammar expression".into());return None;}
        if let Some(result)=self.regexes.get(&pattern){
            return match result{Ok(regex)=>Some(regex.clone()),Err(error)=>{budget.warn(error.clone());None}};
        }
        // Limit total cache entries so opening many grammar-heavy files does
        // not keep every compiled expression for the process lifetime.
        if self.regexes.len()>=MAX_REGEX_CACHE{
            self.regexes.clear();
        }
        let result=Regex::compile(&pattern)
            .map(Rc::new).map_err(|error|format!("unsupported regex {}: {}",pattern.chars().take(100).collect::<String>(),error));
        let result_copy=result.clone();
        self.regexes.insert(pattern,result);
        match result_copy{Ok(regex)=>Some(regex),Err(error)=>{budget.warn(error);None}}
    }
    fn flatten(&mut self,context:RuleId,base:RuleId,as_rule:bool,budget:&mut Budget)->Rc<Vec<RuleId>>{
        let key=(context,base,as_rule);
        if self.flattened.len()>=MAX_FLATTEN_CACHE&&!self.flattened.contains_key(&key){
            self.flattened.clear();
        }
        let (rules,warnings)=self.flattened.entry(key).or_insert_with(||{
            let (rules,warnings)=self.grammar.flatten(context,base,as_rule);
            (Rc::new(rules),Rc::new(warnings))
        }).clone();
        for warning in warnings.iter(){budget.warn(warning.clone());}
        rules
    }
    fn find(&mut self,pattern:&str,line:&str,pos:usize,first:bool,anchor:bool,budget:&mut Budget)->Option<(Rc<Regex>,Range<usize>)>{
        if !budget.search(){return None;}
        let regex=self.compiled(pattern,first,anchor,budget)?;
        match regex.find_from_pos(line,pos){
            Ok(Some(found))=>{let range=found.start()..found.end();Some((regex,range))},
            Ok(None)=>None,
            Err(e)=>{budget.warn(format!("bounded regex match failed: {e}"));None}
        }
    }
    /// Total UTF-8-aligned coverage (base scope even for unmatched text).
    /// Warnings indicate unavailable regex/includes/capture modes, not success
    /// at full TextMate compatibility. No semantic tokens or execution.
    pub fn highlight(&mut self,language:&str,text:&str)->Highlight{
        self.run(language,text,None)
    }
    /// Cooperative deadline checked between bounded regex operations. One
    /// grammar parse or a single regex compile/search cannot be preempted.
    pub fn highlight_with_timeout(&mut self,language:&str,text:&str,timeout:Duration)->Highlight{
        let deadline=Instant::now().checked_add(timeout.min(Duration::from_secs(10)));
        self.run(language,text,deadline)
    }
    fn run(&mut self,language:&str,text:&str,deadline:Option<Instant>)->Highlight{
        let mut output=Highlight::default();
        let Some(scope)=self.association.languages.get(language).and_then(|v|v.scope.clone()) else{
            if language!="plaintext"{output.warnings.push(format!("No standalone bundled TextMate grammar for {language}"));}
            if !text.is_empty(){output.tokens.push(Token{range:0..text.len(),scopes:vec![]});}
            return output;
        };
        let base=match self.ensure_scope(&scope){
            Ok(base)=>base,Err(error)=>{
                output.warnings.push(error);
                if !text.is_empty(){output.tokens.push(Token{range:0..text.len(),scopes:vec![]});}
                return output;
            }
        };
        output.scope=Some(scope.clone());
        let root_scopes=vec![scope];
        let mut frames=Vec::<Frame>::new();
        let mut budget=Budget::new(deadline);
        let mut offset=0;
        for (line_number,raw_line) in text.split_inclusive('\n').enumerate(){
            if line_number>=MAX_LINES{budget.limit("document line budget");break;}
            if raw_line.len()>MAX_LINE_BYTES{budget.limit("line byte budget");break;}
            if offset+raw_line.len()>MAX_BYTES {budget.limit("document byte budget");break;}
            let mut final_line=String::new();
            let line=if raw_line.ends_with('\n'){raw_line}else{
                final_line.push_str(raw_line);final_line.push('\n');&final_line
            };
            let mut start=0;
            let first=line_number==0;
            if !first{
                // Apply while constraints from outermost to innermost, testing
                // only at the beginning or end position of the preceding while.
                let mut depth=0;
                while depth<frames.len(){
                    let Some(pattern)=frames[depth].while_match.clone()else{depth+=1;continue;};
                    let Some((regex,matched))=self.find(&pattern,line,start,false,true,&mut budget)else{frames.truncate(depth);break;};
                    if matched.start!=start{frames.truncate(depth);break;}
                    let rule=frames[depth].rule;
                    let scopes=frame_scopes(&root_scopes,&frames[..=depth],true);
                    let caps=exact_captures(&regex,line,start,&matched,&mut budget);
                    let capture_rules=self.grammar.rules[rule].while_captures.clone();
                    self.emit_captures(base,&mut output.tokens,&scopes,&capture_rules,caps.as_ref(),line,matched.clone(),offset,raw_line.len(),false,&mut budget);
                    start=matched.end;
                    depth+=1;
                }
            }
            self.line(base,base,false,&root_scopes,line,raw_line.len(),offset,first,start,&mut frames,&mut output.tokens,&mut budget);
            offset+=raw_line.len();
            if budget.limited.is_some(){break;}
        }
        // Partial coverage is explicit; residual bytes are base scope only.
        finalize_tokens(&mut output.tokens,text.len(),&root_scopes,&mut budget);
        // On the portable backend, a skipped expression can make a valid
        // construct fall into the grammar's invalid catch-all. Don't assign
        // a red error scope when the regex dialect was incomplete.
        #[cfg(not(feature="native-onig"))]
        if budget.warnings.iter().any(|w|w.starts_with("unsupported regex")||w.starts_with("bounded regex match failed")){
            let mut removed=false;
            for token in &mut output.tokens {
                let before=token.scopes.len();
                token.scopes.retain(|scope|!scope.starts_with("invalid."));
                removed|=before!=token.scopes.len();
            }
            if removed{budget.warn("unreliable invalid scopes suppressed after unsupported regex".into());}
        }
        output.warnings=budget.warnings.into_iter().collect();
        output.limited=budget.limited;
        output.searches=budget.searches;
        output.capture_runs=budget.capture_runs;
        output
    }

    #[allow(clippy::too_many_arguments)]
    fn line(&mut self,base:RuleId,initial:RuleId,initial_as_rule:bool,root_scopes:&[String],line:&str,actual_len:usize,offset:usize,first:bool,start:usize,frames:&mut Vec<Frame>,tokens:&mut Vec<Token>,budget:&mut Budget){
        let mut pos=start;
        let mut anchor=start;
        let mut zero_states=HashSet::<(usize,Vec<RuleId>)>::new();
        let mut skip_at_pos=HashSet::<RuleId>::new();
        while pos<=line.len(){
            if budget.limited.is_some(){break;}
            if frames.len()>=MAX_STACK{budget.limit("nested context budget");break;}
            if tokens.len()>=MAX_TOKENS{budget.limit("token budget");break;}
            let scopes=frame_scopes(root_scopes,frames,false);
            let context=frames.last().map_or(initial,|f|f.rule);
            let grammar_root=self.grammar.rules[context].root;
            let mut left=Vec::new();
            let mut right=Vec::new();
            for root in [base,grammar_root].into_iter().collect::<BTreeSet<_>>(){
                let injections=self.grammar.injections.get(&root).cloned().unwrap_or_default();
                for injection in injections {
                    match selector::priority(&injection.selector,&scopes) { Ok(Some(priority))=>{
                        let rules=self.flatten(injection.rule,base,true,budget);
                        if priority<0 {left.extend_from_slice(&rules);}else{right.extend_from_slice(&rules);}
                    }, Ok(None)=>{}, Err(())=>budget.warn(format!("unsupported injection selector {}",injection.selector)) }
                }
            }
            let end_rule=frames.last().and_then(|frame|frame.end.clone());
            let end_last=frames.last().is_some_and(|frame|self.grammar.rules[frame.rule].apply_end_last);
            let rules=self.flatten(context,base,frames.is_empty()&&initial_as_rule,budget);
            let mut candidates=Vec::with_capacity(left.len()+right.len()+rules.len()+1);
            candidates.extend(left.into_iter().map(Action::Pattern));
            if end_rule.is_some()&&!end_last{candidates.push(Action::End);}
            candidates.extend(rules.iter().copied().map(Action::Pattern));
            candidates.extend(right.into_iter().map(Action::Pattern));
            if end_rule.is_some()&&end_last{candidates.push(Action::End);}
            let mut best:Option<Candidate>=None;
            for action in candidates {
                let expr=match action{
                    Action::Pattern(id)=>{
                        if skip_at_pos.contains(&id){continue;}
                        let rule=&self.grammar.rules[id];
                        rule.matcher.as_ref().or(rule.begin.as_ref()).cloned()
                    },
                    Action::End=>end_rule.clone()
                };
                let Some(pattern)=expr else{continue;};
                if let Some((expr,range))=self.find(&pattern,line,pos,first,pos==anchor,budget){
                    if best.as_ref().is_none_or(|current|range.start<current.range.start){
                        let at_pos=range.start==pos;
                        best=Some(Candidate{action,expr,range});
                        if at_pos{break;}
                    }
                }
                if budget.limited.is_some(){break;}
            }
            if budget.limited.is_some(){break;}
            let Some(candidate)=best else{
                emit_line(tokens,pos..line.len(),offset,actual_len,&scopes);
                break;
            };
            let range=candidate.range.clone();
            if range.start>pos{
                emit_line(tokens,pos..range.start,offset,actual_len,&scopes);
                zero_states.clear();skip_at_pos.clear();
            }
            let caps=exact_captures(&candidate.expr,line,candidate.range.start,&range,budget);
            match candidate.action{
                Action::End=>{
                    let Some(frame)=frames.pop()else{break};
                    let end_scopes=frame_scopes(root_scopes,frames,false).into_iter().chain(frame.name).collect::<Vec<_>>();
                    let capture_rules=self.grammar.rules[frame.rule].end_captures.clone();
                    self.emit_captures(base,tokens,&end_scopes,&capture_rules,caps.as_ref(),line,range.clone(),offset,actual_len,first,budget);
                },
                Action::Pattern(id)=>{
                    let rule=&self.grammar.rules[id];
                    let name=scope_names(&rule.name,caps.as_ref(),line);
                    let named=scopes.iter().cloned().chain(name.iter().cloned()).collect::<Vec<_>>();
                    if rule.matcher.is_some(){
                        let capture_rules=rule.captures.clone();
                        self.emit_captures(base,tokens,&named,&capture_rules,caps.as_ref(),line,range.clone(),offset,actual_len,first,budget);
                        if range.is_empty(){skip_at_pos.insert(id);}
                    }else{
                        let capture_rules=rule.begin_captures.clone();
                        let end=rule.end.as_ref().map(|s|backrefs(s,caps.as_ref(),true));
                        let while_match=rule.while_match.as_ref().map(|s|backrefs(s,caps.as_ref(),true));
                        let content=scope_names(&rule.content,caps.as_ref(),line);
                        self.emit_captures(base,tokens,&named,&capture_rules,caps.as_ref(),line,range.clone(),offset,actual_len,first,budget);
                        if end.is_some()||while_match.is_some(){
                            frames.push(Frame{rule:id,end,while_match,name,content});
                            anchor=range.end;
                        }else{
                            budget.warn("begin rule without end/while is unsupported".into());
                            if range.is_empty(){skip_at_pos.insert(id);}
                        }
                    }
                }
            }
            if range.is_empty() {
                if !zero_states.insert((range.end,frames.iter().map(|f|f.rule).collect()))&&skip_at_pos.is_empty(){
                    budget.warn("zero-width grammar cycle stopped".into());
                    if range.end>=line.len(){break;}
                    let next=range.end+line[range.end..].chars().next().map_or(1,char::len_utf8);
                    let scopes=frame_scopes(root_scopes,frames,false);
                    emit_line(tokens,range.end..next,offset,actual_len,&scopes);
                    pos=next;zero_states.clear();skip_at_pos.clear();
                    continue;
                }
            }else{zero_states.clear();skip_at_pos.clear();}
            pos=range.end;
        }
    }
}

fn external_includes(value:&Value,dependencies:&mut BTreeSet<String>){
    match value{
        Value::Object(obj)=>{
            if let Some(include)=obj.get("include").and_then(Value::as_str){
                if !include.starts_with('#')&&!include.starts_with('$'){
                    let scope=include.split('#').next().unwrap_or_default();
                    if !scope.is_empty(){dependencies.insert(scope.to_owned());}
                }
            }
            for child in obj.values(){external_includes(child,dependencies);}
        },
        Value::Array(items)=>for child in items{external_includes(child,dependencies);},
        _=>{}
    }
}
fn frame_scopes(root:&[String],frames:&[Frame],_while_match:bool)->Vec<String>{
    let mut result=root.to_vec();
    for frame in frames {
        result.extend(frame.name.iter().cloned());
        result.extend(frame.content.iter().cloned());
    }
    result
}
fn anchors(pattern:&str,first:bool,anchor:bool)->String{
    let mut output=String::with_capacity(pattern.len());
    let mut chars=pattern.chars();
    while let Some(c)=chars.next(){
        if c=='\\'{
            match chars.next(){
                Some('A') if !first=>output.push_str("(?!)"),
                Some('G') if !anchor=>output.push_str("(?!)"),
                Some(ch)=>{output.push(c);output.push(ch);},
                None=>output.push(c)
            }
        }else{output.push(c);}
    }
    output
}
#[cfg(not(feature="native-onig"))]
fn normalize_oniguruma(pattern:&str)->String{
    // Oniguruma allows an omitted lower bound ({,3}); Rust regex spells this
    // {0,3}. Do not rewrite escaped braces or text inside character classes.
    let mut out=String::with_capacity(pattern.len());
    let mut chars=pattern.chars().peekable();
    let mut bracket_depth=0usize;
    while let Some(ch)=chars.next(){
        match ch{
            '\\'=>{out.push(ch);if let Some(next)=chars.next(){out.push(next);}},
            '['=>{bracket_depth+=1;out.push(ch);},
            ']'=>{bracket_depth=bracket_depth.saturating_sub(1);out.push(ch);},
            '{' if bracket_depth==0&&chars.peek()==Some(&',')=>{out.push('{');out.push('0');},
            _=>out.push(ch)
        }
    }
    out
}
fn backrefs(pattern:&str,caps:Option<&Captures<'_>>,regex_literal:bool)->String{
    // TextMate begin/end and begin/while use the actual begin capture as an
    // escaped literal in the closing expression. Scope names use $n instead.
    let mut output=String::new();
    let mut chars=pattern.chars().peekable();
    while let Some(ch)=chars.next(){
        let marker=if regex_literal{'\\'}else{'$'};
        if ch!=marker{output.push(ch);continue;}
        if regex_literal&&chars.peek()==Some(&'\\'){output.push(ch);output.push(chars.next().unwrap());continue;}
        let mut digits=String::new();
        while chars.peek().is_some_and(|ch|ch.is_ascii_digit()){digits.push(chars.next().unwrap());}
        if digits.is_empty(){output.push(ch);if regex_literal{if let Some(next)=chars.next(){output.push(next);}}continue;}
        let value=digits.parse::<usize>().ok().and_then(|idx|caps.and_then(|c|c.get(idx))).map(|f|f.as_str()).unwrap_or("");
        if regex_literal{output.push_str(&regex::escape(value));}else{output.push_str(value.trim_start_matches('.'));}
    }
    output
}
fn scope_names(name:&str,caps:Option<&Captures<'_>>,_line:&str)->Vec<String>{
    let mut output=String::new();
    let mut rest=name;
    while let Some(at)=rest.find('$'){
        output.push_str(&rest[..at]);
        rest=&rest[at+1..];
        if let Some(braced)=rest.strip_prefix('{'){
            if let Some(end)=braced.find('}'){
                let spec=&braced[..end];
                let (digits,operation)=spec.split_once(":/").map_or((spec,None),|(a,b)|(a,Some(b)));
                if let Ok(index)=digits.parse::<usize>(){
                    let value=caps.and_then(|c|c.get(index)).map(|m|m.as_str()).unwrap_or("").trim_start_matches('.');
                    match operation{
                        None=>output.push_str(value),
                        Some("downcase")=>output.push_str(&value.to_lowercase()),
                        Some("upcase")=>output.push_str(&value.to_uppercase()),
                        _=>output.push('$'), // unsupported scope template: omit invalid scope below
                    }
                    rest=&braced[end+1..];
                    continue;
                }
            }
            output.push('$');
            continue;
        }
        let len=rest.bytes().take_while(u8::is_ascii_digit).count();
        if len==0{output.push('$');continue;}
        if let Ok(index)=rest[..len].parse::<usize>(){
            if let Some(value)=caps.and_then(|c|c.get(index)){output.push_str(value.as_str().trim_start_matches('.'));}
        }
        rest=&rest[len..];
    }
    output.push_str(rest);
    output.split_whitespace().filter(|scope|scope.len()<=256&&!scope.contains('$')).map(str::to_owned).collect()
}
fn emit(tokens:&mut Vec<Token>,range:Range<usize>,scopes:&[String]){
    if range.is_empty(){return;}
    if let Some(last)=tokens.last_mut(){
        if last.range.end==range.start&&last.scopes==scopes{
            last.range.end=range.end;return;
        }
    }
    // A single capture can create many segments. Cap individual appends,
    // not just the scanner loop; finalize_tokens preserves byte coverage.
    if tokens.len()<MAX_TOKENS{tokens.push(Token{range,scopes:scopes.to_vec()});}
}
fn finalize_tokens(tokens:&mut Vec<Token>,length:usize,root_scopes:&[String],budget:&mut Budget){
    let covered=tokens.last().map_or(0,|token|token.range.end);
    if covered<length&&tokens.len()>=MAX_TOKENS {
        // Reserve one slot for the entire remaining plain/base-scope tail.
        // The previous final token's start is a verified UTF-8 boundary.
        tokens.truncate(MAX_TOKENS-1);
        budget.limit("token budget");
    }
    let covered=tokens.last().map_or(0,|token|token.range.end);
    if covered<length{emit(tokens,covered..length,root_scopes);}
}
fn emit_line(tokens:&mut Vec<Token>,range:Range<usize>,offset:usize,actual_len:usize,scopes:&[String]){
    emit(tokens,offset+range.start.min(actual_len)..offset+range.end.min(actual_len),scopes)
}
struct CaptureInterval{
    index:usize,
    span:Range<usize>,
    names:Vec<String>,
    retokenize:Option<RuleId>,
}
struct RetokenizedCapture{
    span:Range<usize>,
    tokens:Vec<Token>,
}
fn exact_captures<'a>(regex:&Regex,line:&'a str,pos:usize,range:&Range<usize>,budget:&mut Budget)->Option<Captures<'a>>{
    // Charge the capture re-query as an additional actual regex operation,
    // not just the earlier candidate search.
    if !budget.search(){return None;}
    match regex.captures_from_pos(line,pos){
        Ok(Some(caps)) if caps.get(0).is_some_and(|whole|whole.start()==range.start&&whole.end()==range.end)=>Some(caps),
        Ok(_)=>{budget.warn("selected regex capture range did not match its selected scan".into());None},
        Err(error)=>{budget.warn(format!("bounded regex capture failed: {error}"));None},
    }
}
fn contains_span(outer:&Range<usize>,inner:&Range<usize>)->bool{
    outer.start<=inner.start&&outer.end>=inner.end
}
impl Engine{
    #[allow(clippy::too_many_arguments)]
    fn emit_captures(
        &mut self, grammar_base:RuleId, tokens:&mut Vec<Token>,base:&[String],
        capture_rules:&BTreeMap<usize,Capture>,caps:Option<&Captures<'_>>,line:&str,
        range:Range<usize>,offset:usize,actual_len:usize,first:bool,budget:&mut Budget,
    ){
        if range.is_empty(){return;}
        let Some(caps)=caps else{emit_line(tokens,range,offset,actual_len,base);return;};
        let mut intervals=Vec::<CaptureInterval>::new();
        let mut edges=BTreeSet::from([range.start,range.end]);
        for (&index,rule) in capture_rules{
            let Some(found)=caps.get(index)else{continue;};
            let start=found.start().max(range.start);
            let end=found.end().min(range.end);
            if start>=end{continue;}
            if !line.is_char_boundary(start)||!line.is_char_boundary(end){
                budget.warn("non-UTF-8 capture range omitted".into());continue;
            }
            let mut names=scope_names(&rule.name,Some(caps),line);
            names.extend(scope_names(&rule.content,Some(caps),line));
            if !names.is_empty()||rule.retokenize.is_some(){
                intervals.push(CaptureInterval{index,span:start..end,names,retokenize:rule.retokenize});
                edges.insert(start);edges.insert(end);
            }
        }
        // Outer scopes precede containing inner scopes. A retokenizing
        // capture consumes its span; captures subsequently nested inside
        // that original match do not recolor content emitted by the
        // capture's own rule. This avoids duplicate scope injection.
        intervals.sort_by_key(|item|(item.span.start,std::cmp::Reverse(item.span.end),item.index));
        let mut nested=Vec::<RetokenizedCapture>::new();
        for (index,item) in intervals.iter().enumerate(){
            let Some(rule)=item.retokenize else{continue;};
            if nested.iter().any(|previous|contains_span(&previous.span,&item.span)){
                continue;
            }
            if nested.iter().any(|previous|previous.span.start<item.span.end&&item.span.start<previous.span.end){
                budget.warn("crossing capture subgrammars cannot be retokenized together".into());
                continue;
            }
            let mut capture_scopes=base.to_vec();
            // Equal spans use capture order; later same-span names cannot
            // retroactively wrap a capture that already emitted its bytes.
            for ancestor in intervals.iter().take(index+1){
                if contains_span(&ancestor.span,&item.span){
                    capture_scopes.extend(ancestor.names.iter().cloned());
                }
            }
            if !budget.enter_capture(item.span.len(),capture_scopes.len()){continue;}
            // Keep all bytes before the match available for lookbehind,
            // truncate exactly at the capture end, and start scanning at
            // the capture's start. No synthetic newline or external body
            // frame; a captured rule stack dies at the capture boundary.
            let prefix=&line[..item.span.end];
            let mut capture_tokens=Vec::new();
            let mut capture_frames=Vec::new();
            self.line(grammar_base,rule,true,&capture_scopes,prefix,actual_len,offset,
                first&&item.span.start==0,item.span.start,&mut capture_frames,&mut capture_tokens,budget);
            let capture_end=offset+item.span.end.min(actual_len);
            let covered=capture_tokens.last().map_or(offset+item.span.start.min(actual_len),|token|token.range.end);
            if covered<capture_end {
                emit(&mut capture_tokens,covered..capture_end,&capture_scopes);
            }
            if !budget.leave_capture(capture_tokens.len()){continue;}
            for token in &capture_tokens{
                edges.insert(token.range.start-offset);
                edges.insert(token.range.end-offset);
            }
            nested.push(RetokenizedCapture{span:item.span.clone(),tokens:capture_tokens});
        }
        let points=edges.into_iter().collect::<Vec<_>>();
        // Sorted, disjoint retokenized ranges; two advancing cursors avoid
        // repeated linear scans over every output token in a capture.
        let mut nested_cursor=0;
        let mut token_cursor=0;
        for pair in points.windows(2){
            let segment=pair[0]..pair[1];
            while nested_cursor<nested.len()&&nested[nested_cursor].span.end<=segment.start{
                nested_cursor+=1;token_cursor=0;
            }
            if let Some(retokenized)=nested.get(nested_cursor){
                if contains_span(&retokenized.span,&segment){
                    let absolute=offset+segment.start..offset+segment.end;
                    while token_cursor<retokenized.tokens.len()&&retokenized.tokens[token_cursor].range.end<=absolute.start{
                        token_cursor+=1;
                    }
                    if let Some(token)=retokenized.tokens.get(token_cursor){
                        if contains_span(&token.range,&absolute){
                            emit_line(tokens,segment,offset,actual_len,&token.scopes);
                            continue;
                        }
                    }
                }
            }
            let mut scopes=base.to_vec();
            for item in &intervals{
                if contains_span(&item.span,&segment){scopes.extend(item.names.iter().cloned());}
            }
            emit_line(tokens,segment,offset,actual_len,&scopes);
        }
    }
}

#[cfg(test)]
mod bound_tests {
    use super::*;
    #[test]
    fn capture_batch_cannot_overshoot_token_limit_and_tail_covers_all(){
        let mut tokens=Vec::new();
        let scope_a=vec!["scope.a".to_owned()];
        let scope_b=vec!["scope.b".to_owned()];
        for i in 0..MAX_TOKENS+37 {
            emit(&mut tokens,i..i+1,if i.is_multiple_of(2){&scope_a}else{&scope_b});
        }
        assert_eq!(tokens.len(),MAX_TOKENS);
        let root=vec!["source.test".to_owned()];
        let mut budget=Budget::new(None);
        finalize_tokens(&mut tokens,MAX_TOKENS+37,&root,&mut budget);
        assert_eq!(tokens.len(),MAX_TOKENS);
        assert_eq!(tokens.last().unwrap().range,MAX_TOKENS-1..MAX_TOKENS+37);
        assert_eq!(tokens.last().unwrap().scopes,root);
        assert_eq!(budget.limited.as_deref(),Some("token budget"));
        assert!(tokens.windows(2).all(|pair|pair[0].range.end==pair[1].range.start));
    }
    #[test]
    fn flattened_context_cache_is_bounded_and_recomputes_correct_rules(){
        let mut engine=Engine::bundled().unwrap();
        let root=engine.ensure_scope("source.css").unwrap();
        for id in 0..MAX_FLATTEN_CACHE {
            engine.flattened.insert((usize::MAX-id,root,false),(Rc::new(vec![]),Rc::new(vec![])));
        }
        let mut budget=Budget::new(None);
        let rules=engine.flatten(root,root,false,&mut budget);
        assert!(!rules.is_empty());
        assert_eq!(engine.flattened.len(),1);
    }
}

#[cfg(test)]
mod capture_tests{
    use super::*;
    use serde_json::json;

    fn synthetic(grammar:Value)->Engine{
        let mut engine=Engine::bundled().unwrap();
        engine.grammar.add("source.synthetic",&grammar).unwrap();
        engine.association.languages.insert("synthetic".into(),Language{
            id:"synthetic".into(),aliases:vec![],scope:Some("source.synthetic".into()),
        });
        engine
    }

    fn coverage(text:&str,output:&Highlight){
        let mut offset=0;
        for token in &output.tokens{
            assert_eq!(token.range.start,offset);
            assert!(token.range.end>offset&&text.is_char_boundary(offset)&&text.is_char_boundary(token.range.end));
            offset=token.range.end;
        }
        assert_eq!(offset,text.len());
    }

    fn scopes_for<'a>(text:&str,output:&'a Highlight,needle:&str)->&'a [String]{
        let start=text.find(needle).unwrap();
        let span=start..start+needle.len();
        &output.tokens.iter().find(|token|contains_span(&token.range,&span)).unwrap().scopes
    }

    #[test]
    fn nested_capture_includes_keep_exact_utf8_scope_order_and_boundaries(){
        let grammar=json!({
            "scopeName":"source.synthetic",
            "patterns":[
                {"match":"(x(é)y)(z)","name":"meta.outer","captures":{
                    "1":{"name":"meta.capture","contentName":"meta.content","patterns":[{"include":"#inner"}]},
                    "2":{"name":"invalid.original.inner"},
                    "3":{"name":"keyword.after"}
                }}
            ],
            "repository":{
                "inner":{"patterns":[
                    {"match":"x","name":"support.x"},
                    {"match":"(é)","name":"string.inner","captures":{
                        "1":{"patterns":[{"match":"é","name":"constant.special.utf8"}]}
                    }},
                    {"match":"y","name":"support.y"}
                ]}
            }
        });
        let mut engine=synthetic(grammar);
        let text="xéyz";
        let output=engine.highlight("synthetic",text);
        coverage(text,&output);
        assert_eq!(output.capture_runs,2);
        assert!(output.warnings.is_empty(),"{:?}",output.warnings);
        assert_eq!(scopes_for(text,&output,"x"),["source.synthetic","meta.outer","meta.capture","meta.content","support.x"]);
        assert_eq!(scopes_for(text,&output,"é"),[
            "source.synthetic","meta.outer","meta.capture","meta.content","string.inner","constant.special.utf8"
        ]);
        assert_eq!(scopes_for(text,&output,"z"),["source.synthetic","meta.outer","keyword.after"]);
        assert!(!output.tokens.iter().flat_map(|token|&token.scopes).any(|scope|scope=="invalid.original.inner"));
    }

    #[test]
    fn begin_end_and_while_captures_retokenize_only_their_own_spans(){
        let grammar=json!({
            "scopeName":"source.synthetic",
            "patterns":[
                {
                    "begin":"^(\\[)","end":"(\\])$","name":"meta.block",
                    "beginCaptures":{"1":{"patterns":[{"match":"\\[","name":"punctuation.begin"}]}},
                    "endCaptures":{"1":{"patterns":[{"match":"\\]","name":"punctuation.end"}]}},
                    "patterns":[{"match":"[a-z]+","name":"string.block"}]
                },
                {
                    "begin":"^(>)","while":"^(>)","name":"meta.quote",
                    "beginCaptures":{"1":{"patterns":[{"match":">","name":"punctuation.quote.begin"}]}},
                    "whileCaptures":{"1":{"patterns":[{"match":">","name":"punctuation.quote.continue"}]}},
                    "patterns":[{"match":"[a-z]+","name":"string.quote"}]
                }
            ]
        });
        let mut engine=synthetic(grammar);
        let text="[one]\n>first\n>second\noutside\n";
        let output=engine.highlight("synthetic",text);
        coverage(text,&output);
        assert_eq!(output.capture_runs,4);
        assert!(output.warnings.is_empty(),"{:?}",output.warnings);
        assert!(scopes_for(text,&output,"[").iter().any(|scope|scope=="punctuation.begin"));
        assert!(scopes_for(text,&output,"]").iter().any(|scope|scope=="punctuation.end"));
        let marker=text.find(">second").unwrap();
        assert!(output.tokens.iter().any(|token|token.range.contains(&marker)&&token.scopes.iter().any(|scope|scope=="punctuation.quote.continue")));
        assert_eq!(scopes_for(text,&output,"outside"),["source.synthetic"]);
    }

    #[test]
    fn recursive_and_crossing_capture_subgrammars_are_diagnosed_and_bounded(){
        let recursive=json!({
            "scopeName":"source.synthetic",
            "patterns":[{"match":"(é)","captures":{"1":{"patterns":[{"include":"$self"}]}}}]
        });
        let mut engine=synthetic(recursive);
        let output=engine.highlight("synthetic","é");
        coverage("é",&output);
        assert_eq!(output.capture_runs,MAX_CAPTURE_DEPTH);
        assert!(output.warnings.iter().any(|warning|warning.contains("capture retokenization nesting bound")));
        assert!(output.searches<MAX_SEARCHES);
        let crossing=json!({
            "scopeName":"source.synthetic",
            "patterns":[{"match":"(?=(ab))a(bc)","captures":{
                "1":{"patterns":[{"match":"ab","name":"support.first"}]},
                "2":{"name":"meta.crossing","patterns":[{"match":"bc","name":"support.second"}]}
            }}]
        });
        let mut engine=synthetic(crossing);
        let output=engine.highlight("synthetic","abc");
        coverage("abc",&output);
        assert_eq!(output.capture_runs,1);
        assert!(output.warnings.iter().any(|warning|warning.contains("crossing capture subgrammars")));
        assert!(scopes_for("abc",&output,"ab").iter().any(|scope|scope=="support.first"));
        assert!(!output.tokens.iter().flat_map(|token|&token.scopes).any(|scope|scope=="support.second"));
    }
}
