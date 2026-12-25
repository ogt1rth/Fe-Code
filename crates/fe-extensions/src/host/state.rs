//! One approved session, one pending operation, and a bounded registry of
//! declared extension commands. No native command dispatch from this model.
use super::{protocol::{self,Operation}, HostCommand, HostError, MAX_COMMANDS,
    MAX_COMMAND_TITLE_BYTES, MAX_ENTRY_BYTES, MAX_MESSAGES, MAX_MESSAGE_BYTES,
    PROTOCOL_VERSION, valid_command_id, bounded_text};
use serde_json::{Value,json};
use std::{
    collections::{BTreeMap,BTreeSet},
    sync::atomic::{AtomicU64,Ordering},
    time::{Duration,Instant},
};

const DEADLINE:Duration=Duration::from_secs(5);
static NEXT_SESSION:AtomicU64=AtomicU64::new(1);

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Stage { New, Ready, Active, Closed, Faulted }
#[derive(Debug,PartialEq)]
pub enum Completion {
    Ready,
    Activated { messages:Vec<String> },
    Executed { value:Value, messages:Vec<String> },
    CommandFailed { error:String, messages:Vec<String> },
    Deactivated { disposed:u64, messages:Vec<String> },
}
struct Pending { id:u32, op:Operation, started:Instant }
pub(super) struct HostState {
    session:u64,
    stage:Stage,
    next_id:u32,
    pending:Option<Pending>,
    declared:BTreeMap<String,HostCommand>,
    registered:BTreeSet<String>,
}

impl HostState {
    pub(super) fn new(commands:Vec<HostCommand>,reserved:&BTreeSet<String>)->Result<Self,HostError>{
        if commands.len()>MAX_COMMANDS{return Err(HostError::Protocol("Too many declared commands"));}
        let mut declared=BTreeMap::new();
        for cmd in commands {
            if !valid_command_id(&cmd.id) || cmd.title.trim().is_empty() ||
                !bounded_text(&cmd.title,MAX_COMMAND_TITLE_BYTES) || cmd.title.chars().any(char::is_control) || reserved.contains(&cmd.id) ||
                declared.insert(cmd.id.clone(),cmd).is_some() {
                return Err(HostError::Protocol("Invalid, duplicate or native-reserved command declaration"));
            }
        }
        let session=NEXT_SESSION.fetch_update(Ordering::Relaxed,Ordering::Relaxed,|n|n.checked_add(1))
            .map_err(|_|HostError::Protocol("Session identities exhausted"))?;
        Ok(Self{session,stage:Stage::New,next_id:1,pending:None,declared,registered:BTreeSet::new()})
    }
    pub(super) fn stage(&self)->Stage{self.stage}
    pub(super) fn registered(&self)->Vec<&HostCommand>{
        self.registered.iter().filter_map(|id|self.declared.get(id)).collect()
    }
    pub(super) fn deadline(&self)->Option<Instant>{self.pending.as_ref().map(|p|p.started+DEADLINE)}
    pub(super) fn tick(&mut self,now:Instant)->Result<(),HostError>{
        if self.deadline().is_some_and(|deadline|now>=deadline) {
            self.fault();return Err(HostError::TimedOut);
        }
        Ok(())
    }
    pub(super) fn fault(&mut self){
        self.stage=Stage::Faulted;
        self.pending=None;
        self.registered.clear();
    }
    fn begin(&mut self,stage:Stage,op:Operation,payload:Value,now:Instant)->Result<Value,HostError>{
        if self.stage!=stage || self.pending.is_some(){return Err(HostError::WrongState);}
        let id=self.next_id;
        let next=id.checked_add(1).ok_or(HostError::Protocol("Request identities exhausted"))?;
        let value=protocol::request(self.session,id,op,payload);
        protocol::encode(&value)?; // validate frame budget before state changes
        self.next_id=next;
        self.pending=Some(Pending{id,op,started:now});
        Ok(value)
    }
    pub(super) fn hello(&mut self,now:Instant)->Result<Value,HostError>{
        self.begin(Stage::New,Operation::Hello,json!({}),now)
    }
    /// The runtime driver supplies only an approved immutable entry snapshot.
    /// State does not launch anything or read an entry file.
    pub(super) fn activate(&mut self,filename:&str,source:&str,now:Instant)->Result<Value,HostError>{
        if filename.is_empty() || !bounded_text(filename,4096) || source.len()>MAX_ENTRY_BYTES {
            return Err(HostError::Protocol("Invalid bounded approved entry"));
        }
        let commands=self.declared.keys().cloned().collect::<Vec<_>>();
        self.begin(Stage::Ready,Operation::Activate,json!({"filename":filename,"source":source,"commands":commands}),now)
    }
    pub(super) fn execute(&mut self,id:&str,now:Instant)->Result<Value,HostError>{
        if !self.registered.contains(id){return Err(HostError::NotApproved);}
        self.begin(Stage::Active,Operation::Execute,json!({"command":id}),now)
    }
    pub(super) fn deactivate(&mut self,now:Instant)->Result<Value,HostError>{
        self.begin(Stage::Active,Operation::Deactivate,json!({}),now)
    }
    pub(super) fn ingest(&mut self,value:Value,now:Instant)->Result<Completion,HostError>{
        self.tick(now)?;
        let result=self.consume(value);
        if result.is_err(){self.fault();}
        result
    }
    fn consume(&mut self,value:Value)->Result<Completion,HostError>{
        let pending=self.pending.take().ok_or(HostError::Protocol("Unsolicited reply"))?;
        let reply=protocol::reply(value,self.session,pending.id)?;
        let payload=reply.payload.as_object().ok_or(HostError::Protocol("Expected payload object"))?;
        match pending.op {
            Operation::Hello=>{
                if !reply.ok || payload.len()!=2 || payload.get("runtime").and_then(Value::as_str)!=Some("node")
                    || payload.get("protocol").and_then(Value::as_u64)!=Some(PROTOCOL_VERSION) {
                    return Err(HostError::Protocol("Host handshake failed"));
                }
                self.stage=Stage::Ready;
                Ok(Completion::Ready)
            }
            Operation::Activate=>{
                if !reply.ok { return Err(HostError::Remote(message(payload.get("error"))?)); }
                if payload.len()!=2{return Err(HostError::Protocol("Unexpected activation fields"));}
                let registered=self.registrations(payload.get("registered"))?;
                let messages=messages(payload.get("messages"))?;
                self.registered=registered;
                self.stage=Stage::Active;
                Ok(Completion::Activated{messages})
            }
            Operation::Execute=>{
                if payload.len()!=3{return Err(HostError::Protocol("Unexpected command fields"));}
                let registered=self.registrations(payload.get("registered"))?;
                let messages=messages(payload.get("messages"))?;
                let completion=if reply.ok {
                    let value=payload.get("value").ok_or(HostError::Protocol("Missing command value"))?;
                    if !matches!(value,Value::Null|Value::Bool(_)|Value::Number(_)|Value::String(_))
                        || value.as_str().is_some_and(|s|!bounded_text(s,MAX_MESSAGE_BYTES)) {
                        return Err(HostError::Protocol("Unsupported command result type or size"));
                    }
                    Completion::Executed{value:value.clone(),messages}
                }else{
                    Completion::CommandFailed{error:message(payload.get("error"))?,messages}
                };
                self.registered=registered;
                Ok(completion)
            }
            Operation::Deactivate=>{
                if !reply.ok || payload.len()!=2{return Err(HostError::Protocol("Invalid deactivation reply"));}
                let disposed=payload.get("disposed").and_then(Value::as_u64).filter(|n|*n<=MAX_COMMANDS as u64)
                    .ok_or(HostError::Protocol("Invalid subscription disposal count"))?;
                let messages=messages(payload.get("messages"))?;
                self.stage=Stage::Closed;
                self.registered.clear();
                Ok(Completion::Deactivated{disposed,messages})
            }
        }
    }
    fn registrations(&self,value:Option<&Value>)->Result<BTreeSet<String>,HostError>{
        let list=value.and_then(Value::as_array).ok_or(HostError::Protocol("Missing registrations array"))?;
        if list.len()>MAX_COMMANDS{return Err(HostError::Protocol("Registration count limit exceeded"));}
        let mut ids=BTreeSet::new();
        for v in list {
            let id=v.as_str().filter(|id|self.declared.contains_key(*id)).ok_or(HostError::Protocol("Unapproved command registration"))?;
            if !ids.insert(id.to_owned()){return Err(HostError::Protocol("Duplicate command registration"));}
        }
        Ok(ids)
    }
}
fn message(value:Option<&Value>)->Result<String,HostError>{
    let s=value.and_then(Value::as_str).filter(|s|bounded_text(s,MAX_MESSAGE_BYTES))
        .ok_or(HostError::Protocol("Invalid bounded host message"))?;
    Ok(s.to_owned())
}
fn messages(value:Option<&Value>)->Result<Vec<String>,HostError>{
    let items=value.and_then(Value::as_array).ok_or(HostError::Protocol("Missing host messages"))?;
    if items.len()>MAX_MESSAGES{return Err(HostError::Protocol("Host message count limit exceeded"));}
    items.iter().map(|item|message(Some(item))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture()->HostState {
        HostState::new(vec![HostCommand{id:"fixture.hello".into(),title:"Hello".into()}],&BTreeSet::from(["workbench.action.files.save".into()])).unwrap()
    }
    fn respond(req:&Value,ok:bool,payload:Value)->Value {
        json!({"version":1,"session":req["session"],"id":req["id"],"ok":ok,"payload":payload})
    }
    fn to_active(state:&mut HostState,at:Instant){
        let hello=state.hello(at).unwrap();
        state.ingest(respond(&hello,true,json!({"runtime":"node","protocol":1})),at).unwrap();
        let activate=state.activate("entry.js","exports.activate=()=>{}",at).unwrap();
        state.ingest(respond(&activate,true,json!({"registered":["fixture.hello"],"messages":[]})),at).unwrap();
    }
    #[test]
    fn activation_command_disposal_sequence_is_explicit_and_parameterless(){
        let mut state=fixture();
        let now=Instant::now();
        assert_eq!(state.stage(),Stage::New);
        assert!(matches!(state.execute("fixture.hello",now),Err(HostError::NotApproved)));
        to_active(&mut state,now);
        assert_eq!(state.registered()[0].id,"fixture.hello");
        assert!(matches!(state.execute("workbench.action.files.save",now),Err(HostError::NotApproved)));
        let request=state.execute("fixture.hello",now).unwrap();
        assert_eq!(request["payload"],json!({"command":"fixture.hello"}));
        assert!(matches!(state.execute("fixture.hello",now),Err(HostError::WrongState)));
        assert_eq!(state.ingest(respond(&request,true,json!({"registered":[],"messages":["hello"],"value":"done"})),now).unwrap(),
            Completion::Executed{value:json!("done"),messages:vec!["hello".into()]});
        assert!(state.registered().is_empty());
        let stop=state.deactivate(now).unwrap();
        assert_eq!(state.ingest(respond(&stop,true,json!({"disposed":1,"messages":[]})),now).unwrap(),Completion::Deactivated{disposed:1,messages:vec![]});
        assert_eq!(state.stage(),Stage::Closed);
    }
    #[test]
    fn directional_formatting_cannot_spoof_literal_command_attribution_or_protocol_output(){
        for control in ['\u{061c}','\u{200e}','\u{200f}','\u{202e}','\u{2067}','\u{206f}']{
            assert!(HostState::new(vec![HostCommand{id:"fixture.hidden".into(),title:format!("Hello{control}Native")}],&BTreeSet::new()).is_err());
        }
        // Natural RTL language text is still valid; only formatting controls
        // capable of moving the trusted prefix outside its visual context fail.
        assert!(HostState::new(vec![HostCommand{id:"fixture.rtl".into(),title:"مرحبا שלום".into()}],&BTreeSet::new()).is_ok());
        for (ok,payload) in [
            (true,json!({"registered":["fixture.hello"],"messages":["notice\u{202e}spoof"],"value":null})),
            (true,json!({"registered":["fixture.hello"],"messages":[],"value":"result\u{2066}spoof"})),
            (false,json!({"registered":["fixture.hello"],"messages":[],"error":"error\u{061c}spoof"})),
        ]{
            let mut state=fixture();let now=Instant::now();to_active(&mut state,now);
            let request=state.execute("fixture.hello",now).unwrap();
            assert!(state.ingest(respond(&request,ok,payload),now).is_err());
            assert_eq!(state.stage(),Stage::Faulted);
            assert!(state.registered().is_empty());
        }
    }
    #[test]
    fn wrong_session_unknown_registration_and_timeout_fail_closed(){
        for bad in ["unknown.command","workbench.action.files.save"] {
            let mut state=fixture(); let now=Instant::now();
            let hello=state.hello(now).unwrap();
            state.ingest(respond(&hello,true,json!({"runtime":"node","protocol":1})),now).unwrap();
            let activate=state.activate("entry.js","{}",now).unwrap();
            assert!(state.ingest(respond(&activate,true,json!({"registered":[bad],"messages":[]})),now).is_err());
            assert_eq!(state.stage(),Stage::Faulted);
            assert!(state.registered().is_empty());
        }
        let mut state=fixture();let now=Instant::now();to_active(&mut state,now);
        let request=state.execute("fixture.hello",now).unwrap();
        let mut stale=respond(&request,true,json!({"registered":["fixture.hello"],"messages":[],"value":null}));
        stale["session"]=json!("wrong");
        assert!(state.ingest(stale,now).is_err());
        assert!(state.registered().is_empty());
        let mut timed=fixture();
        timed.hello(now).unwrap();
        assert!(matches!(timed.tick(now+DEADLINE),Err(HostError::TimedOut)));
        assert_eq!(timed.stage(),Stage::Faulted);
    }
}
