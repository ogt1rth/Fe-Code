//! Only presentation events are exposed. Never execute returned commands,
//! links, patches, tool arguments, protocol requests, or reasoning fields.
use serde_json::Value;
use crate::{TaskMode,workspace_mode};
use std::path::{Path,PathBuf};
const MAX_ENTRIES:usize=96;
const MAX_TEXT:usize=8192;
pub(crate) const MAX_LINE:usize=128*1024;
const MAX_TOTAL:usize=192*1024;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum Kind{Answer,Command,Tool,Notice,Change,Error}
#[derive(Clone,Debug,PartialEq,Eq)]pub struct Entry{pub kind:Kind,pub text:String}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum Status{Starting,Running,Completed,Failed,Cancelled}
impl Status{pub fn active(self)->bool{matches!(self,Self::Starting|Self::Running)}}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Snapshot{pub status:Status,pub entries:Vec<Entry>,pub omitted:bool,pub revision:u64, pub provider_error:bool, pub completed_turn:bool, bytes:usize, ids:Vec<String>,mode:TaskMode,root:PathBuf}
impl Snapshot{
    #[cfg(test)]fn new()->Self{Self::for_task(TaskMode::Ask,Path::new("/"))}
    pub(crate) fn for_task(mode:TaskMode,root:&Path)->Self{Self{status:Status::Starting,entries:vec![],omitted:false,revision:0,provider_error:false,completed_turn:false,bytes:0,ids:vec![],mode,root:root.into()}}
    pub(crate) fn status(&mut self,s:Status){if self.status!=s{self.status=s;self.revision+=1;}}
    pub(crate) fn push(&mut self,id:&str,kind:Kind,text:&str){
        let text=bounded(text);
        if !id.is_empty(){if let Some(i)=self.ids.iter().position(|v|v==id){
            if self.entries[i].kind!=kind{return;}
            if self.entries[i].text==text{return;}
            let old=self.entries[i].text.len();
            if self.bytes.saturating_sub(old)+text.len()>MAX_TOTAL{self.omitted=true;self.revision+=1;return;}
            self.entries[i].text=text;self.bytes=self.bytes-old+self.entries[i].text.len();self.revision+=1;return;
        }}
        if self.entries.len()>=MAX_ENTRIES||self.bytes+text.len()>MAX_TOTAL{if !self.omitted{self.omitted=true;self.revision+=1;}return;}
        self.bytes+=text.len();self.ids.push(bounded(id));self.entries.push(Entry{kind,text});self.revision+=1;
    }
    pub(crate) fn hidden(&mut self){if !self.omitted {self.omitted=true;self.revision+=1;}}
    /// The known Codex exec JSONL item shapes are deliberately whitelisted.
    /// A file_change in Ask violates the read-only contract. Agent mode
    /// shows scoped provider-reported paths, never applies provider text.
    pub(crate) fn event(&mut self,bytes:&[u8])->bool{
        let Ok(v)=serde_json::from_slice::<Value>(bytes)else{self.hidden();return true;};
        match v.get("type").and_then(Value::as_str){
            Some("thread.started"|"turn.started")=>self.status(Status::Running),
            Some("turn.completed")=>{self.completed_turn=true;}
            Some("turn.failed"|"error")=>{self.provider_error=true;self.push("",Kind::Error,"Provider reported a failed request. Verify the installed CLI's authentication, availability and local policy outside Fe Code.");}
            Some("item.started"|"item.updated"|"item.completed")=>{
                let Some(item)=v.get("item")else{return true;};
                let Some(id)=item.get("id").and_then(Value::as_str).filter(|s|!s.is_empty()&&s.len()<=256)else{self.hidden();return true;};
                match item.get("type").and_then(Value::as_str){
                    Some("agent_message")=>{if let Some(s)=item.get("text").and_then(Value::as_str){self.push(id,Kind::Answer,s);}},
                    Some("command_execution")=>{
                        let cmd=item.get("command").and_then(Value::as_str).unwrap_or("Command");let state=match item.get("status").and_then(Value::as_str){Some("completed")=>"Completed",Some("failed")=>"Failed",_=>"Running"};
                        self.push(id,Kind::Command,&format!("{state} · {}",bounded(cmd)));
                    }
                    Some("mcp_tool_call")=>self.push(id,Kind::Tool,"Provider tool call (arguments and results not embedded)"),
                    Some("web_search")=>self.push(id,Kind::Tool,"Provider reported a web search"),
                    Some("todo_list")=>self.push(id,Kind::Notice,"Provider updated task progress"),
                    Some("reasoning")=>{}, // private reasoning is never rendered
                    Some("file_change")=>{
                        if self.mode==TaskMode::Ask{
                            self.provider_error=true;self.push("",Kind::Error,"Provider reported a file change during read-only Ask. Stopping the task. No change was applied by Fe Code.");return false;
                        }
                        match workspace_mode::file_change_summary(item,&self.root){
                            Ok(summary)=>self.push(id,Kind::Change,&summary),
                            Err(())=>{self.provider_error=true;self.push("",Kind::Error,"Provider reported an out-of-scope or malformed file change. Stopping. Review actual disk changes in Source Control.");return false;}
                        }
                    }
                    _=>{},
                }
            }
            _=>{},
        }true
    }
}
fn bounded(s:&str)->String{
    let mut text=String::new();for ch in s.chars(){
        let ch=if ch.is_control()&&!matches!(ch,'\t'|'\n'){continue;}else{ch};
        if text.len()+ch.len_utf8()>MAX_TEXT-3{text.push('…');break;}text.push(ch);
    }text
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn merges_items_in_place_ignores_reasoning_and_executes_nothing(){
        let mut s=Snapshot::new();
        assert!(s.event(br#"{"type":"item.started","item":{"id":"1","type":"command_execution","command":"cat src/main.rs","status":"in_progress"}}"#));
        assert!(s.event(br#"{"type":"item.completed","item":{"id":"1","type":"command_execution","command":"cat src/main.rs","status":"completed","aggregated_output":"private"}} "#));
        assert!(s.event(br#"{"type":"item.completed","item":{"id":"2","type":"reasoning","text":"hidden"}}"#));
        assert!(s.event(br#"{"type":"item.completed","item":{"id":"3","type":"agent_message","text":"Use `Result`\n[link](command:remove)"}}"#));
        assert_eq!(s.entries.len(),2);assert!(s.entries[0].text.starts_with("Completed"));assert!(s.entries[1].text.contains("command:remove"));
        assert!(!s.event(br#"{"type":"item.completed","item":{"id":"4","type":"file_change","changes":[]}}"#));assert!(s.provider_error);
    }
    #[test]fn bounded_utf8_and_total_ignores_malformed_lines(){
        let mut s=Snapshot::new();assert!(s.event(b"not a json event"));assert!(s.omitted);
        let big="🐢".repeat(9999);for i in 0..99{s.push(&i.to_string(),Kind::Answer,&big);}
        assert!(s.bytes<=MAX_TOTAL&&s.entries.len()<=MAX_ENTRIES);assert!(s.entries.iter().all(|e|e.text.len()<=MAX_TEXT));
    }
}
