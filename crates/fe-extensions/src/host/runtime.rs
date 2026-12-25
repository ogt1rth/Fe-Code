//! Separate, explicitly approved local Node process and bounded worker I/O.
//! A hung or invalid protocol session is revoked and the owned child/group
//! is killed and reaped. This is NOT an OS sandbox: approved JavaScript runs
//! with the user's permissions. Descendants that deliberately escape the
//! child process group are not guaranteed to be contained.
use super::{ApprovedRuntime,Completion,HostCancel,HostCommand,HostError,Stage,protocol,state::HostState};
use serde_json::Value;
use std::{collections::BTreeSet,time::Instant};

#[cfg(any(target_os="macos",target_os="linux"))]
mod native {
    use super::*;
    use std::{
        io::Read,
        os::unix::process::CommandExt,
        process::{Child,Command,Stdio},
        sync::{Arc,Mutex,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,SyncSender,TryRecvError,TrySendError}},
        thread::{self,JoinHandle},
        time::Duration,
    };

    const BOOTSTRAP:&str=include_str!("bootstrap.cjs");
    const STDERR_RETAIN:usize=8192;
    const STDERR_LIMIT:usize=256*1024;
    const POLL:Duration=Duration::from_millis(50);

    enum Event{Reply(Value),Fault(HostError),Eof}

    struct Transport {
        child:Option<Child>,
        writes:Option<SyncSender<Value>>,
        events:Option<Receiver<Event>>,
        threads:Vec<JoinHandle<()>>,
        stderr:Arc<Mutex<Vec<u8>>>,
        overflow:Arc<AtomicBool>,
        _private:tempfile::TempDir,
    }
    impl Transport {
        fn spawn(approved:&ApprovedRuntime,cancel:&HostCancel)->Result<Self,HostError>{
            approved.verify(cancel)?;
            let private=tempfile::Builder::new().prefix("fe-extension-host-").tempdir()?;
            let mut command=Command::new(approved.executable());
            command.args(["-e",BOOTSTRAP]).env_clear().env("HOME",private.path())
                .env("TMPDIR",private.path()).current_dir(private.path())
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
            cancel.check()?; // never start a revoked selection
            let mut child=command.spawn()?;
            let (tx,writes)=mpsc::sync_channel::<Value>(1);
            let (events_tx,events)=mpsc::sync_channel::<Event>(1);
            let stderr=Arc::new(Mutex::new(Vec::new()));
            let overflow=Arc::new(AtomicBool::new(false));
            let stderr_out=stderr.clone();
            let overflow_out=overflow.clone();
            let mut transport=Self{child:Some(child),writes:Some(tx),events:Some(events),threads:Vec::new(),
                stderr,overflow,_private:private};
            // Transport owns the child even if pipe/thread setup below fails.
            child=transport.child.take().expect("owned child");
            let stdin=child.stdin.take();
            let stdout=child.stdout.take();
            let err=child.stderr.take();
            transport.child=Some(child);
            let mut stdin=stdin.ok_or(HostError::Protocol("Missing host stdin"))?;
            let mut stdout=stdout.ok_or(HostError::Protocol("Missing host stdout"))?;
            let mut err=err.ok_or(HostError::Protocol("Missing host stderr"))?;
            let writer_events=events_tx.clone();
            transport.threads.push(thread::Builder::new().name("fe-extension-write".into()).spawn(move||{
                while let Ok(value)=writes.recv(){
                    if let Err(error)=protocol::write_frame(&mut stdin,&value){
                        let _=writer_events.send(Event::Fault(error));break;
                    }
                }
            })?);
            transport.threads.push(thread::Builder::new().name("fe-extension-read".into()).spawn(move||loop{
                let event=match protocol::read_frame(&mut stdout){
                    Ok(Some(value))=>Event::Reply(value),Ok(None)=>Event::Eof,Err(e)=>Event::Fault(e),
                };
                let done=!matches!(&event,Event::Reply(_));
                if events_tx.send(event).is_err()||done{break;}
            })?);
            transport.threads.push(thread::Builder::new().name("fe-extension-stderr".into()).spawn(move||{
                let mut buf=[0u8;4096];
                let mut total=0usize;
                loop{
                    let count=match err.read(&mut buf){Ok(0)=>break,Ok(n)=>n,Err(_)=>break};
                    total=total.saturating_add(count);
                    if total>STDERR_LIMIT{overflow_out.store(true,Ordering::Release);}
                    if let Ok(mut retained)=stderr_out.lock(){
                        let remain=STDERR_RETAIN.saturating_sub(retained.len());
                        retained.extend_from_slice(&buf[..count.min(remain)]);
                    }
                }
            })?);
            Ok(transport)
        }
        fn send(&self,value:Value)->Result<(),HostError>{
            if self.overflow.load(Ordering::Acquire){return Err(HostError::Protocol("Extension stderr byte budget exceeded"));}
            match self.writes.as_ref().ok_or(HostError::WrongState)?.try_send(value){
                Ok(())=>Ok(()),Err(TrySendError::Full(_))=>Err(HostError::Protocol("Host writer is busy")),
                Err(TrySendError::Disconnected(_))=>Err(HostError::Protocol("Host writer disconnected")),
            }
        }
        fn recv(&self,deadline:Instant,cancel:&HostCancel)->Result<Value,HostError>{
            let events=self.events.as_ref().ok_or(HostError::WrongState)?;
            loop {
                cancel.check()?;
                if self.overflow.load(Ordering::Acquire){return Err(HostError::Protocol("Extension stderr byte budget exceeded"));}
                let left=deadline.saturating_duration_since(Instant::now());
                if left.is_zero(){return Err(HostError::TimedOut);}
                match events.recv_timeout(left.min(POLL)){
                    Ok(Event::Reply(value))=>return Ok(value),
                    Ok(Event::Fault(error))=>return Err(error),
                    Ok(Event::Eof)|Err(mpsc::RecvTimeoutError::Disconnected)=>return Err(HostError::Protocol("Host exited before replying")),
                    Err(mpsc::RecvTimeoutError::Timeout)=>continue,
                }
            }
        }
        fn idle(&self)->Result<(),HostError>{
            if self.overflow.load(Ordering::Acquire){return Err(HostError::Protocol("Extension stderr byte budget exceeded"));}
            match self.events.as_ref().ok_or(HostError::WrongState)?.try_recv(){
                Err(TryRecvError::Empty)=>Ok(()),
                Ok(Event::Fault(error))=>Err(error),
                Ok(Event::Reply(_))=>Err(HostError::Protocol("Unsolicited extension reply")),
                Ok(Event::Eof)|Err(TryRecvError::Disconnected)=>Err(HostError::Protocol("Extension host exited")),
            }
        }
        fn shutdown(&mut self){
            self.writes.take();
            self.events.take();
            if let Some(mut child)=self.child.take(){
                // Exact owned unreaped PID is the fresh process-group leader;
                // never look up a process by arbitrary name or scan the system.
                if let Some(pid)=rustix::process::Pid::from_raw(child.id() as i32){
                    let _=rustix::process::kill_process_group(pid,rustix::process::Signal::KILL);
                }
                let _=child.kill();
                let _=child.wait();
            }
            for thread in self.threads.drain(..){
                if thread.is_finished(){let _=thread.join();}
                // A deliberately detached descendant may retain a pipe.
                // Never block the UI forever joining an untrusted process.
            }
        }
        fn stderr(&self)->String{
            self.stderr.lock().map(|v|String::from_utf8_lossy(&v).chars()
                .filter(|c|!c.is_control()||*c=='\n'||*c=='\t').collect()).unwrap_or_default()
        }
    }
    impl Drop for Transport{fn drop(&mut self){self.shutdown();}}

    /// Drive on a non-UI worker. All requests are bounded and serialized.
    /// The explicit approval token is consumed and cannot be reused.
    pub struct HostSession {
        transport:Transport,
        state:HostState,
        cancel:HostCancel,
    }
    impl HostSession {
        pub fn start(approved:ApprovedRuntime,reserved:&BTreeSet<String>)->Result<(Self,Completion),HostError>{
            Self::start_cancelable(approved,reserved,HostCancel::default())
        }
        pub fn start_cancelable(approved:ApprovedRuntime,reserved:&BTreeSet<String>,cancel:HostCancel)->Result<(Self,Completion),HostError>{
            cancel.check()?;
            let state=HostState::new(approved.summary.commands.clone(),reserved)?;
            let mut session=Self{transport:Transport::spawn(&approved,&cancel)?,state,cancel};
            let hello=session.state.hello(Instant::now())?;
            if session.roundtrip(hello)?!=Completion::Ready{return Err(HostError::Protocol("Unexpected host handshake"));}
            let (name,source)=approved.source();
            let activate=session.state.activate(name,source,Instant::now())?;
            let completion=session.roundtrip(activate)?;
            if !matches!(completion,Completion::Activated{..}){return Err(HostError::Protocol("Host did not activate"));}
            Ok((session,completion))
        }
        fn roundtrip(&mut self,request:Value)->Result<Completion,HostError>{
            let result=(||{
                self.cancel.check()?;
                self.transport.send(request)?;
                let deadline=self.state.deadline().ok_or(HostError::WrongState)?;
                let reply=self.transport.recv(deadline,&self.cancel)?;
                self.cancel.check()?;
                self.state.ingest(reply,Instant::now())
            })();
            if result.is_err(){self.state.fault();self.transport.shutdown();}
            result
        }
        pub fn stage(&self)->Stage{self.state.stage()}
        pub fn registered(&self)->Vec<&HostCommand>{self.state.registered()}
        pub fn execute(&mut self,id:&str)->Result<Completion,HostError>{
            let request=self.state.execute(id,Instant::now())?;
            self.roundtrip(request)
        }
        /// Poll while active, even when the extension panel is hidden.
        pub fn poll(&mut self)->Result<(),HostError>{
            if self.state.stage()!=Stage::Active{return Err(HostError::WrongState);}
            let result=self.cancel.check().and_then(|_|self.transport.idle());
            if result.is_err(){self.state.fault();self.transport.shutdown();}
            result
        }
        pub fn stop(mut self)->Result<Completion,HostError>{
            let request=self.state.deactivate(Instant::now())?;
            let result=self.roundtrip(request);
            self.transport.shutdown();
            result
        }
        pub fn abort(&mut self){self.state.fault();self.transport.shutdown();}
        pub fn stderr_text(&self)->String{self.transport.stderr()}
    }
}

#[cfg(any(target_os="macos",target_os="linux"))]
pub use native::HostSession;

#[cfg(not(any(target_os="macos",target_os="linux")))]
pub struct HostSession;
#[cfg(not(any(target_os="macos",target_os="linux")))]
impl HostSession {
    pub fn start(_approved:ApprovedRuntime,_reserved:&BTreeSet<String>)->Result<(Self,Completion),HostError>{
        Err(HostError::Protocol("Extension host is not supported on this platform"))
    }
    pub fn start_cancelable(approved:ApprovedRuntime,reserved:&BTreeSet<String>,cancel:HostCancel)->Result<(Self,Completion),HostError>{cancel.check()?; Self::start(approved,reserved)}
    pub fn stage(&self)->Stage{Stage::Faulted}
    pub fn registered(&self)->Vec<&HostCommand>{vec![]}
    pub fn execute(&mut self,_id:&str)->Result<Completion,HostError>{Err(HostError::WrongState)}
    pub fn poll(&mut self)->Result<(),HostError>{Err(HostError::WrongState)}
    pub fn stop(self)->Result<Completion,HostError>{Err(HostError::WrongState)}
    pub fn abort(&mut self){}
    pub fn stderr_text(&self)->String{String::new()}
}
