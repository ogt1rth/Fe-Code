use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

pub(crate) type RuleId=usize;
const MAX_RULE_DEPTH:usize=96;
const MAX_RULES:usize=100_000;
#[derive(Default,Debug)]
pub(crate) struct Capture {
    pub name: String,
    pub content: String,
    pub retokenize: Option<RuleId>,
}
#[derive(Debug,Default)]
pub(crate) struct Rule {
    pub root:RuleId,
    pub parent:Option<RuleId>,
    pub name:String,
    pub content:String,
    pub include:Option<String>,
    pub matcher:Option<String>,
    pub begin:Option<String>,
    pub end:Option<String>,
    pub while_match:Option<String>,
    pub captures:Rc<BTreeMap<usize,Capture>>,
    pub begin_captures:Rc<BTreeMap<usize,Capture>>,
    pub end_captures:Rc<BTreeMap<usize,Capture>>,
    pub while_captures:Rc<BTreeMap<usize,Capture>>,
    pub patterns:Vec<RuleId>,
    pub repo:HashMap<String,RuleId>,
    pub apply_end_last:bool,
}
#[derive(Debug,Clone)]
pub(crate) struct Injection {
    pub selector:String,
    pub rule:RuleId,
}
#[derive(Default)]
pub(crate) struct Grammars {
    pub rules:Vec<Rule>,
    pub roots:HashMap<String,RuleId>,
    pub scope_by_root:HashMap<RuleId,String>,
    pub injections:HashMap<RuleId,Vec<Injection>>,
    pub diagnostics:Vec<String>,
}
fn string(value:&Value,name:&str)->String{
    value[name].as_str().unwrap_or_default().into()
}
impl Grammars{
    pub fn add(&mut self,scope:&str,value:&Value)->Result<RuleId,String>{
        let root=self.rules.len();
        self.roots.insert(scope.into(),root);
        self.scope_by_root.insert(root,scope.into());
        self.rule(value,None,root,0)?;
        if let Some(injections)=value["injections"].as_object(){
            for (selector,rule) in injections {
                let id=self.rule(rule,Some(root),root,0)?;
                self.injections.entry(root).or_default().push(Injection{selector:selector.into(),rule:id});
            }
        }
        Ok(root)
    }
    fn rule(&mut self,value:&Value,parent:Option<RuleId>,root:RuleId,depth:usize)->Result<RuleId,String>{
        if depth>MAX_RULE_DEPTH||self.rules.len()>=MAX_RULES{return Err("grammar parse budget exceeded".into());}
        let id=self.rules.len();
        self.rules.push(Rule{
            root,parent,
            name:string(value,"name"),content:string(value,"contentName"),
            include:value["include"].as_str().map(str::to_owned),
            matcher:value["match"].as_str().map(str::to_owned),
            begin:value["begin"].as_str().map(str::to_owned),
            end:value["end"].as_str().map(str::to_owned),
            while_match:value["while"].as_str().map(str::to_owned),
            apply_end_last:value["applyEndPatternLast"].as_bool().unwrap_or_else(||value["applyEndPatternLast"].as_i64()==Some(1)),
            ..Default::default()
        });
        if let Some(repo)=value["repository"].as_object() {
            for (name,rule) in repo {
                let child=self.rule(rule,Some(id),root,depth+1)?;
                self.rules[id].repo.insert(name.into(),child);
            }
        }
        if let Some(patterns)=value["patterns"].as_array() {
            for pattern in patterns {
                let child=self.rule(pattern,Some(id),root,depth+1)?;
                self.rules[id].patterns.push(child);
            }
        }
        // Capture objects can contain their own TextMate patterns and
        // repository. Parse those as child rules in their lexical owner,
        // using shared maps for fallback captures rather than duplicating
        // thousands of nested C/C++ patterns.
        let captures=self.capture_map(&value["captures"],id,root,depth+1)?;
        let begin=match value.get("beginCaptures"){
            Some(entries)=>self.capture_map(entries,id,root,depth+1)?,
            None=>captures.clone(),
        };
        let end=match value.get("endCaptures"){
            Some(entries)=>self.capture_map(entries,id,root,depth+1)?,
            None=>captures.clone(),
        };
        let while_caps=match value.get("whileCaptures"){
            Some(entries)=>self.capture_map(entries,id,root,depth+1)?,
            None=>captures.clone(),
        };
        let rule=&mut self.rules[id];
        rule.captures=captures;
        rule.begin_captures=begin;
        rule.end_captures=end;
        rule.while_captures=while_caps;
        Ok(id)
    }
    fn capture_map(&mut self,value:&Value,parent:RuleId,root:RuleId,depth:usize)->Result<Rc<BTreeMap<usize,Capture>>,String>{
        let mut result=BTreeMap::new();
        if let Some(obj)=value.as_object(){
            for (key,val) in obj{
                if let Ok(index)=key.parse::<usize>(){
                    let retokenize=if val.get("patterns").is_some()||val.get("include").is_some(){
                        Some(self.rule(val,Some(parent),root,depth)?)
                    }else{None};
                    result.insert(index,Capture{name:string(val,"name"),content:string(val,"contentName"),retokenize});
                }
            }
        }
        Ok(Rc::new(result))
    }
    pub fn resolve(&self,id:RuleId,include:&str,base:RuleId)->Option<RuleId>{
        if include=="$self"{return Some(self.rules[id].root);}
        if include=="$base"{return Some(base);}
        if let Some(key)=include.strip_prefix('#'){
            let mut cursor=Some(id);
            while let Some(c)=cursor {
                if let Some(id)=self.rules[c].repo.get(key){return Some(*id);}
                cursor=self.rules[c].parent;
            }
            return None;
        }
        let (scope,rule)=include.split_once('#').map_or((include,None),|(a,b)|(a,Some(b)));
        let root=*self.roots.get(scope)?;
        match rule{Some(key)=>self.rules[root].repo.get(key).copied(),None=>Some(root)}
    }
    // Flatten only the active context's direct matching rules and includes.
    // Includes are resolved using their owning lexical repository; a cycle
    // terminates the include chain rather than re-entering indefinitely.
    pub fn flatten(&self,container:RuleId,base:RuleId,as_rule:bool)->(Vec<RuleId>,Vec<String>){
        let mut out=Vec::new();
        let mut diagnostics=Vec::new();
        let mut seen=HashSet::new();
        let mut active=HashSet::new();
        if as_rule {self.flatten_rule(container,base,&mut out,&mut diagnostics,&mut seen,&mut active,0);}
        else{
            for &id in &self.rules[container].patterns{
                self.flatten_rule(id,base,&mut out,&mut diagnostics,&mut seen,&mut active,0);
            }
        }
        (out,diagnostics)
    }
    #[allow(clippy::too_many_arguments)]
    fn flatten_rule(&self,id:RuleId,base:RuleId,out:&mut Vec<RuleId>,diagnostics:&mut Vec<String>,seen:&mut HashSet<RuleId>,active:&mut HashSet<RuleId>,depth:usize){
        if depth>MAX_RULE_DEPTH||out.len()>=8192 {if diagnostics.len()<64 {diagnostics.push("include expansion bound reached".into());} return;}
        if !active.insert(id){return;}
        let rule=&self.rules[id];
        if let Some(include)=&rule.include{
            if let Some(target)=self.resolve(id,include,base){
                self.flatten_rule(target,base,out,diagnostics,seen,active,depth+1);
            }else if diagnostics.len()<64{
                diagnostics.push(format!("unresolved include {include} in {}",self.scope_by_root[&rule.root]));
            }
        }else if rule.matcher.is_some()||rule.begin.is_some(){
            if seen.insert(id){out.push(id);}
        }else{
            for &child in &rule.patterns{
                self.flatten_rule(child,base,out,diagnostics,seen,active,depth+1);
            }
        }
        active.remove(&id);
    }
}
