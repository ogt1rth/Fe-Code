//! Bounded local *fixture* handshake derived from RSCode dafea1fcdf7d
//! (Apache-2.0; native/crates/exthost/src/lib.rs, session.rs) and the
//! Code-OSS MIT extension-host protocol. Consult accompanying notices.
//! No real host execution, permissions, sockets, arbitrary init payload,
//! RPC method implementation, extension activation or data disclosure.

use super::frame::{Frame, FrameType, MAX_PAYLOAD};
use std::{fmt, time::{Duration, Instant}};

pub const REFERENCE_REVISION: &str = "dafea1fcdf7d9282d90fbd74d361bcbfd6827402";
pub const REFERENCE_HOST_VERSION: &str = "1.151.0";
pub const MESSAGE_INITIALIZED: u8 = 1;
pub const MESSAGE_READY: u8 = 2;
pub const MESSAGE_TERMINATE: u8 = 3;
pub const STAGE_TIMEOUT: Duration = Duration::from_secs(30);
pub const TERMINATE_TIMEOUT: Duration = Duration::from_secs(6);

// Shape of RSCode session.rs::init_data, with synthetic sentinel paths,
// no workspace, no extensions/activation events, no actual telemetry IDs,
// and no automatic start. This is NOT a launchable host initialization;
// only a fixture tests encoding/version/consent and message sequencing.
pub const FIXTURE_INIT: &[u8] = br#"{"version":"1.151.0","quality":null,"parentPid":0,"environment":{"isExtensionDevelopmentDebug":false,"appName":"Fe Code fixture","appHost":"desktop","appRoot":{"scheme":"file","authority":"","path":"/fe-code-fixture/no-access","query":"","fragment":""},"appLanguage":"en","isExtensionTelemetryLoggingOnly":false,"appUriScheme":"fe-code-fixture","globalStorageHome":{"scheme":"file","authority":"","path":"/fe-code-fixture/no-access/global","query":"","fragment":""},"workspaceStorageHome":{"scheme":"file","authority":"","path":"/fe-code-fixture/no-access/workspace","query":"","fragment":""},"extensionLogLevel":[]},"workspace":null,"extensions":{"versionId":1,"allExtensions":[],"activationEvents":{},"myExtensions":[]},"telemetryInfo":{"sessionId":"","machineId":"","sqmId":"","devDeviceId":"","firstSessionDate":""},"logLevel":3,"loggers":[],"logsLocation":{"scheme":"file","authority":"","path":"/fe-code-fixture/no-access/logs","query":"","fragment":""},"autoStart":false,"remote":{"isRemote":false,"authority":null,"connectionData":null},"consoleForward":{"includeStack":false,"logNative":false},"uiKind":1}"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    HandshakeFixtureOnly,
    ExtensionExecution,
}

/// Caller-attested comparison metadata. The candidate does not read or
/// validate actual executables. The future transport owner must inspect
/// exact binary and bundle paths/hashes and present reviewed disclosure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub generation: u64,
    pub reference_revision: String,
    pub host_version: String,
    pub runtime_sha256: [u8;32],
    pub host_bundle_sha256: [u8;32],
    pub capability: Capability,
}
pub struct Review(Selection);
pub struct Approved(Selection);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidVersion,
    InvalidIdentity,
    UnsupportedCapability,
    NotApproved,
    Closed,
    Poisoned,
    Deadline,
    ClockRegression,
    Sequence,
    AckBeyondSent,
    UnsupportedFrame,
    UnexpectedHandshake,
    AckMissingForInit,
    InvalidFrame,
    EarlyClose,
    Exhausted,
}
impl fmt::Display for Error {
    fn fmt(&self, f:&mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Extension host fixture handshake: {self:?}")
    }
}
impl std::error::Error for Error {}

impl Review {
    pub fn candidate(selection: Selection) -> Result<Self, Error> {
        if selection.reference_revision != REFERENCE_REVISION || selection.host_version != REFERENCE_HOST_VERSION {
            return Err(Error::InvalidVersion);
        }
        if selection.generation == 0 || selection.runtime_sha256 == [0;32] || selection.host_bundle_sha256 == [0;32] {
            return Err(Error::InvalidIdentity);
        }
        if selection.capability != Capability::HandshakeFixtureOnly {
            return Err(Error::UnsupportedCapability);
        }
        Ok(Self(selection))
    }
    pub fn selection(&self) -> &Selection { &self.0 }
    /// Separate explicit consent for exact displayed identity/capability.
    /// Approval is consumed, not a reusable launch or execution capability.
    pub fn confirm(self, shown:&Selection, explicit:bool) -> Result<Approved,Error> {
        if !explicit || shown != &self.0 { return Err(Error::NotApproved); }
        Ok(Approved(self.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    AwaitReady,
    AwaitInitialized,
    Initialized,
    Terminating,
    Closed,
    Poisoned,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    Ready,
    Initialized,
    AckOrKeepAlive,
    Closed { requested: bool },
    IgnoredGeneration,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Received {
    pub observation: Observation,
    pub outbound: Option<Frame>,
}

/// One exact approved fixture generation, with ordered Regular IDs and ACK
/// coverage. No reconnection, replay, generated RPC, or cross-generation
/// authority. Unknown or unsupported live-generation messages poison the
/// session; old-generation delivery cannot change sequence/ACK/phase.
pub struct Handshake {
    selection: Selection,
    phase: Phase,
    received_id: u32,
    sent_id: u32,
    peer_ack: u32,
    last_tick: Instant,
    deadline: Option<Instant>,
}
impl Handshake {
    pub fn new(approval:Approved,now:Instant)->Result<Self,Error>{
        Ok(Self { selection:approval.0,phase:Phase::AwaitReady,received_id:0,sent_id:0,
            peer_ack:0,last_tick:now,deadline:Some(now.checked_add(STAGE_TIMEOUT).ok_or(Error::Exhausted)?) })
    }
    pub fn generation(&self)->u64{self.selection.generation}
    pub fn phase(&self)->Phase{self.phase}
    pub fn received_id(&self)->u32{self.received_id}
    pub fn sent_id(&self)->u32{self.sent_id}
    pub fn peer_ack(&self)->u32{self.peer_ack}
    pub fn unacknowledged(&self)->u32{self.sent_id-self.peer_ack}
    fn fail<T>(&mut self,err:Error)->Result<T,Error>{
        self.phase=Phase::Poisoned;self.deadline=None;Err(err)
    }
    /// An independent owner must call tick even when no bytes ever arrive.
    /// Pure monotonic-time bookkeeping, no sleep or background thread.
    pub fn tick(&mut self,now:Instant)->Result<(),Error>{
        match self.phase {
            Phase::Closed=>return Err(Error::Closed),
            Phase::Poisoned=>return Err(Error::Poisoned),
            _=>{}
        }
        if now<self.last_tick{return self.fail(Error::ClockRegression);}
        self.last_tick=now;
        if self.deadline.is_some_and(|deadline|now>=deadline){return self.fail(Error::Deadline);}
        Ok(())
    }
    fn regular(&mut self,data:Vec<u8>)->Result<Frame,Error>{
        if data.len()>MAX_PAYLOAD{return Err(Error::InvalidFrame);}
        self.sent_id=self.sent_id.checked_add(1).ok_or(Error::Exhausted)?;
        Ok(Frame {kind:FrameType::Regular,id:self.sent_id,ack:self.received_id,data})
    }
    fn ack(&self)->Frame{
        Frame{kind:FrameType::Ack,id:0,ack:self.received_id,data:vec![]}
    }
    fn receive_current(&mut self,frame:Frame,now:Instant)->Result<Received,Error>{
        if frame.data.len()>MAX_PAYLOAD{return Err(Error::InvalidFrame);}
        if frame.ack>self.sent_id{return Err(Error::AckBeyondSent);}
        // The reference allows zero ("not supplied") and late cumulative
        // ACKs. Neither can move the authoritative ACK frontier backwards.
        self.peer_ack=self.peer_ack.max(frame.ack);
        let event = |observation,outbound|Ok(Received{observation,outbound});
        match frame.kind {
            FrameType::Regular => {
                if self.received_id.checked_add(1)!=Some(frame.id){return Err(Error::Sequence);}
                match self.phase {
                    Phase::AwaitReady if frame.data==[MESSAGE_READY]=>{
                        self.received_id=frame.id;
                        let outbound=self.regular(FIXTURE_INIT.to_vec())?;
                        self.phase=Phase::AwaitInitialized;
                        self.deadline=Some(now.checked_add(STAGE_TIMEOUT).ok_or(Error::Exhausted)?);
                        event(Observation::Ready,Some(outbound))
                    }
                    Phase::AwaitInitialized if frame.data==[MESSAGE_INITIALIZED]=>{
                        // The host must acknowledge the exact init Regular
                        // before we accept its Initialized byte.
                        if self.peer_ack!=self.sent_id{return Err(Error::AckMissingForInit);}
                        self.received_id=frame.id;
                        self.phase=Phase::Initialized;
                        self.deadline=None;
                        event(Observation::Initialized,Some(self.ack()))
                    }
                    _=>Err(Error::UnexpectedHandshake),
                }
            }
            FrameType::Ack|FrameType::KeepAlive if frame.id==0&&frame.data.is_empty()=>{
                event(Observation::AckOrKeepAlive,None)
            }
            FrameType::Disconnect if frame.id==0&&frame.data.is_empty()=>{
                let requested=self.close_observation()?;
                event(Observation::Closed{requested},None)
            }
            FrameType::Ack|FrameType::KeepAlive|FrameType::Disconnect=>Err(Error::InvalidFrame),
            _=>Err(Error::UnsupportedFrame),
        }
    }
    pub fn receive(&mut self,generation:u64,frame:Frame,now:Instant)->Result<Received,Error>{
        if generation!=self.generation(){return Ok(Received{observation:Observation::IgnoredGeneration,outbound:None});}
        self.tick(now)?;
        match self.receive_current(frame,now){
            Ok(result)=>Ok(result),
            Err(error)=>self.fail(error),
        }
    }
    /// No implicit activation or termination request. Only an explicit
    /// current-generation action after the fixture handshake may create the
    /// correctly framed Terminate byte; the owner still must prove cleanup.
    pub fn terminate(&mut self,generation:u64,explicit:bool,now:Instant)->Result<Frame,Error>{
        if !explicit||generation!=self.generation(){return Err(Error::NotApproved);}
        self.tick(now)?;
        if self.phase!=Phase::Initialized{return Err(Error::UnexpectedHandshake);}
        let Some(deadline)=now.checked_add(TERMINATE_TIMEOUT)else{return self.fail(Error::Exhausted);};
        match self.regular(vec![MESSAGE_TERMINATE]){
            Ok(frame)=>{self.phase=Phase::Terminating;self.deadline=Some(deadline);Ok(frame)}
            Err(e)=>self.fail(e),
        }
    }
    fn close_observation(&mut self)->Result<bool,Error>{
        match self.phase {
            Phase::Initialized|Phase::Terminating=>{
                let requested=self.phase==Phase::Terminating;
                self.phase=Phase::Closed;self.deadline=None;Ok(requested)
            }
            _=>Err(Error::EarlyClose),
        }
    }
    /// Called only after the matching frame reader finishes cleanly at EOF.
    /// Closed means the protocol stream ended, not child reaping or proven
    /// extension shutdown. A premature handshake EOF is a fault.
    pub fn eof(&mut self,generation:u64,now:Instant)->Result<Observation,Error>{
        if generation!=self.generation(){return Ok(Observation::IgnoredGeneration);}
        self.tick(now)?;
        match self.close_observation(){
            Ok(requested)=>Ok(Observation::Closed{requested}),
            Err(error)=>self.fail(error),
        }
    }
    pub fn cancel(&mut self,generation:u64){
        if generation==self.generation()&&!matches!(self.phase,Phase::Closed|Phase::Poisoned){
            self.phase=Phase::Closed;self.deadline=None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::frame::{encode_frame,FrameReader};
    fn selection(generation:u64)->Selection{
        Selection{generation,reference_revision:REFERENCE_REVISION.into(),host_version:REFERENCE_HOST_VERSION.into(),
            runtime_sha256:[7;32],host_bundle_sha256:[9;32],capability:Capability::HandshakeFixtureOnly}
    }
    fn regular(id:u32,ack:u32,value:u8)->Frame{Frame{kind:FrameType::Regular,id,ack,data:vec![value]}}
    fn signal(kind:FrameType,ack:u32)->Frame{Frame{kind,id:0,ack,data:vec![]}}
    fn session(now:Instant)->Handshake{
        let review=Review::candidate(selection(5)).unwrap();
        let shown=review.selection().clone();
        Handshake::new(review.confirm(&shown,true).unwrap(),now).unwrap()
    }
    fn initialized(now:Instant)->Handshake{
        let mut s=session(now);
        s.receive(5,regular(1,0,MESSAGE_READY),now).unwrap();
        s.receive(5,regular(2,1,MESSAGE_INITIALIZED),now).unwrap();
        s
    }
    #[test]
    fn separate_explicit_identity_and_capability_review(){
        let mut wrong=selection(5);wrong.host_version="1.152.0".into();
        assert!(matches!(Review::candidate(wrong),Err(Error::InvalidVersion)));
        let mut wrong=selection(5);wrong.reference_revision="main".into();
        assert!(matches!(Review::candidate(wrong),Err(Error::InvalidVersion)));
        let mut wrong=selection(5);wrong.runtime_sha256=[0;32];
        assert!(matches!(Review::candidate(wrong),Err(Error::InvalidIdentity)));
        let mut wrong=selection(5);wrong.capability=Capability::ExtensionExecution;
        assert!(matches!(Review::candidate(wrong),Err(Error::UnsupportedCapability)));
        let mut wrong=selection(5);wrong.host_bundle_sha256=[10;32];
        assert!(matches!(Review::candidate(selection(5)).unwrap().confirm(&wrong,true),Err(Error::NotApproved)));
        assert!(matches!(Review::candidate(selection(5)).unwrap().confirm(&selection(5),false),Err(Error::NotApproved)));
    }
    #[test]
    fn exact_independent_wire_ready_and_initialized_then_reviewed_terminate(){
        let now=Instant::now();let mut s=session(now);let mut reader=FrameReader::default();
        // Independent literal fixture, not generated by our encoder.
        let ready=[1,0,0,0,1,0,0,0,0,0,0,0,1,2];
        let initialized=[1,0,0,0,2,0,0,0,1,0,0,0,1,1];
        assert!(reader.push(&ready[..4]).unwrap().is_empty());
        let frame=reader.push(&ready[4..]).unwrap().pop().unwrap();
        let first=s.receive(5,frame,now).unwrap();
        assert_eq!(first.observation,Observation::Ready);
        let init=first.outbound.unwrap();
        assert_eq!((init.kind,init.id,init.ack),(FrameType::Regular,1,1));
        assert_eq!(init.data,FIXTURE_INIT);
        let text=std::str::from_utf8(&init.data).unwrap();
        assert!(text.contains("\"version\":\"1.151.0\"")&&text.contains("\"autoStart\":false")&&text.contains("\"allExtensions\":[]"));
        assert_eq!(s.unacknowledged(),1);
        let mut encoded=Vec::new();encode_frame(&init,&mut encoded).unwrap();
        assert_eq!(&encoded[..9],&[1,0,0,0,1,0,0,0,1]);
        assert_eq!(&encoded[13..],FIXTURE_INIT);
        let frame=reader.push(&initialized).unwrap().pop().unwrap();
        let done=s.receive(5,frame,now).unwrap();
        assert_eq!(done.observation,Observation::Initialized);
        assert_eq!(done.outbound,Some(signal(FrameType::Ack,2)));
        assert_eq!(s.phase(),Phase::Initialized);
        assert_eq!(s.unacknowledged(),0);
        assert_eq!(s.terminate(5,false,now),Err(Error::NotApproved));
        assert_eq!(s.terminate(4,true,now),Err(Error::NotApproved));
        assert_eq!(s.terminate(5,true,now),Ok(regular(2,2,MESSAGE_TERMINATE)));
        let disconnect=s.receive(5,signal(FrameType::Disconnect,2),now).unwrap();
        assert_eq!(disconnect.observation,Observation::Closed{requested:true});
        assert_eq!(s.phase(),Phase::Closed);
        reader.finish().unwrap();
        assert_eq!(s.tick(now),Err(Error::Closed));
    }
    #[test]
    fn old_generation_or_late_ack_never_mutates_current_frontier(){
        let now=Instant::now();let mut s=session(now);
        let old=s.receive(4,regular(999,999,MESSAGE_READY),now).unwrap();
        assert_eq!(old.observation,Observation::IgnoredGeneration);
        assert_eq!((s.received_id(),s.sent_id(),s.peer_ack()),(0,0,0));
        s.cancel(4);
        assert_eq!(s.phase(),Phase::AwaitReady);
        s.receive(5,regular(1,0,MESSAGE_READY),now).unwrap();
        s.receive(5,signal(FrameType::Ack,1),now).unwrap();
        s.receive(5,signal(FrameType::KeepAlive,0),now).unwrap();
        assert_eq!(s.peer_ack(),1);
        assert_eq!(s.receive(5,regular(2,0,MESSAGE_INITIALIZED),now).unwrap().observation,Observation::Initialized);
        assert_eq!(s.peer_ack(),1);
        assert_eq!(s.eof(4,now),Ok(Observation::IgnoredGeneration));
        assert_eq!(s.phase(),Phase::Initialized);
    }
    #[test]
    fn dropped_duplicate_out_of_order_or_future_ack_is_not_replayed(){
        let now=Instant::now();
        for (f,expected) in [(regular(2,0,MESSAGE_READY),Error::Sequence),
            (regular(1,1,MESSAGE_READY),Error::AckBeyondSent),
            (regular(1,0,MESSAGE_INITIALIZED),Error::UnexpectedHandshake)] {
            let mut s=session(now);
            assert_eq!(s.receive(5,f,now),Err(expected));
            assert_eq!(s.phase(),Phase::Poisoned);
            assert_eq!(s.receive(5,regular(1,0,MESSAGE_READY),now),Err(Error::Poisoned));
        }
        let mut s=session(now);s.receive(5,regular(1,0,MESSAGE_READY),now).unwrap();
        assert_eq!(s.receive(5,regular(1,0,MESSAGE_READY),now),Err(Error::Sequence));
        let mut s=session(now);s.receive(5,regular(1,0,MESSAGE_READY),now).unwrap();
        assert_eq!(s.receive(5,regular(2,0,MESSAGE_INITIALIZED),now),Err(Error::AckMissingForInit));
        let mut s=initialized(now);
        assert_eq!(s.receive(5,signal(FrameType::Ack,2),now),Err(Error::AckBeyondSent));
    }
    #[test]
    fn initialization_never_entitles_rpc_execution_or_reconnection(){
        let now=Instant::now();
        let mut s=initialized(now);
        let rpc=Frame{kind:FrameType::Regular,id:3,ack:1,data:b"fixture-not-routed-rpc".to_vec()};
        assert_eq!(s.receive(5,rpc,now),Err(Error::UnexpectedHandshake));
        for kind in [FrameType::None,FrameType::Control,FrameType::ReplayRequest,FrameType::Pause,FrameType::Resume] {
            let mut s=initialized(now);
            assert_eq!(s.receive(5,signal(kind,1),now),Err(Error::UnsupportedFrame));
        }
        let mut s=initialized(now);
        assert_eq!(s.receive(5,Frame{kind:FrameType::Ack,id:9,ack:1,data:vec![]},now),Err(Error::InvalidFrame));
    }
    #[test]
    fn bounded_deadlines_and_exact_eof_or_cancellation(){
        let now=Instant::now();
        let mut s=session(now);assert_eq!(s.tick(now+STAGE_TIMEOUT),Err(Error::Deadline));
        let mut s=session(now);s.receive(5,regular(1,0,MESSAGE_READY),now).unwrap();
        assert_eq!(s.tick(now+STAGE_TIMEOUT),Err(Error::Deadline));
        let mut s=initialized(now);s.terminate(5,true,now).unwrap();
        assert_eq!(s.tick(now+TERMINATE_TIMEOUT),Err(Error::Deadline));
        let mut s=session(now);assert_eq!(s.eof(5,now),Err(Error::EarlyClose));
        let mut s=initialized(now);assert_eq!(s.eof(5,now),Ok(Observation::Closed{requested:false}));
        let mut s=initialized(now);s.terminate(5,true,now).unwrap();
        assert_eq!(s.eof(5,now),Ok(Observation::Closed{requested:true}));
        let mut s=session(now);s.cancel(5);
        assert_eq!(s.phase(),Phase::Closed);
        assert_eq!(s.receive(5,regular(1,0,MESSAGE_READY),now),Err(Error::Closed));
    }
}
