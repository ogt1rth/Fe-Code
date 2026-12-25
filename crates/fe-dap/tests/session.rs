//! Controlled in-memory framed adapter fixture. No adapter executable, debug
//! target, shell, process, actual project file or network endpoint is launched.
//! Adapted Code-OSS debugSession continued-event and abstractDebugAdapter
//! response-order contracts; Copyright (c) Microsoft Corporation. MIT.
#![cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use fe_dap::*;
use serde_json::{json, Value};
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static FIXTURE_ID: AtomicU64 = AtomicU64::new(0);
struct DummyFile {
    dir: PathBuf,
    path: PathBuf,
}
impl DummyFile {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "fe-dap-trust-fixture-{}-{}",
            std::process::id(),
            FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join(if cfg!(windows) {
            "dummy-dap.exe"
        } else {
            "dummy-dap"
        });
        let bytes = if cfg!(target_os = "macos") {
            [0xcf, 0xfa, 0xed, 0xfe]
        } else if cfg!(target_os = "linux") {
            [0x7f, b'E', b'L', b'F']
        } else {
            [b'M', b'Z', 0, 0]
        };
        // Just header bytes for selection review tests. Not an executable
        // program, and never passed to a process API.
        fs::write(&path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self { dir, path }
    }
    fn selected(&self) -> AdapterSelection {
        AdapterSelection::inspect_selected(&self.path).unwrap()
    }
    fn approve(&self) -> ApprovedAdapter {
        let s = self.selected();
        let path = s.canonical_path().to_owned();
        s.confirm(&path, true).unwrap()
    }
}
impl Drop for DummyFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.dir);
    }
}

struct Fixture {
    session: Session,
    next: u32,
    now: Instant,
}
impl Fixture {
    fn new() -> Self {
        let dummy = DummyFile::new();
        let session = Session::new(dummy.approve()).unwrap();
        Self {
            session,
            next: 1,
            now: Instant::now(),
        }
    }
    fn send(&mut self, message: Message) -> Update {
        // Both directions serialize and parse real DAP frames in isolation.
        let mut bytes = vec![];
        write_message(&mut bytes, &message).unwrap();
        let incoming = read_message(&mut Cursor::new(bytes)).unwrap().unwrap();
        self.session
            .receive(self.session.id(), incoming, self.now)
            .unwrap()
    }
    fn event(&mut self, event: &str, body: Option<Value>) -> Update {
        let seq = self.next;
        self.next += 1;
        self.send(Message::Event {
            seq,
            event: event.into(),
            body,
        })
    }
    fn respond(&mut self, request: Message, body: Option<Value>) -> Update {
        self.response(request, body, true, None)
    }
    fn response(
        &mut self,
        request: Message,
        body: Option<Value>,
        success: bool,
        message: Option<String>,
    ) -> Update {
        let mut bytes = vec![];
        write_message(&mut bytes, &request).unwrap();
        let Message::Request {
            seq: request_seq,
            command,
            ..
        } = read_message(&mut Cursor::new(bytes)).unwrap().unwrap()
        else {
            panic!("not a request")
        };
        let seq = self.next;
        self.next += 1;
        self.send(Message::Response {
            seq,
            request_seq,
            command,
            success,
            message,
            body,
        })
    }
    fn ready() -> Self {
        let mut f = Self::new();
        let init = f.session.initialize("fixture", f.now).unwrap();
        let Message::Request { arguments, .. } = &init else {
            panic!()
        };
        assert_eq!(
            arguments.as_ref().unwrap()["supportsRunInTerminalRequest"],
            false
        );
        assert_eq!(
            arguments.as_ref().unwrap()["supportsStartDebuggingRequest"],
            false
        );
        assert!(matches!(f.respond(init,Some(json!({"supportsConfigurationDoneRequest":true,"supportsSingleThreadExecutionRequests":true,"supportTerminateDebuggee":true}))),Update::Initialized(_)));
        assert_eq!(f.session.state(), State::AwaitingInitialized);
        let target = DummyFile::new();
        let selection = TargetSelection::inspect_selected(&target.path, &target.dir, vec![]).unwrap();
        let program = selection.executable().to_owned();
        let cwd = selection.directory().to_owned();
        let grant = selection.confirm(f.session.id(), &program, &cwd, &[], true).unwrap();
        let launch = f.session.launch_target(grant, f.now).unwrap();
        assert_eq!(f.session.target_status(), TargetStatus::LaunchPending);
        assert_eq!(f.event("initialized", None), Update::ConfigurationReady);
        assert_eq!(f.session.state(), State::Configuring);
        let cfg = f.session.configuration_done(true, f.now).unwrap();
        assert_eq!(f.respond(cfg, None), Update::Configured);
        assert_eq!(f.respond(launch, None), Update::LaunchAccepted);
        assert_eq!(f.session.target_status(), TargetStatus::Active);
        assert_eq!(f.session.state(), State::Running);
        f
    }
    fn stop(&mut self, thread: u32, all: bool) -> ThreadHandle {
        let Update::Stopped(s) = self.event(
            "stopped",
            Some(json!({"reason":"breakpoint","threadId":thread,"allThreadsStopped":all})),
        ) else {
            panic!()
        };
        s.thread.unwrap()
    }
    fn threads(&mut self) -> Vec<Thread> {
        let req = self.session.threads(self.now).unwrap();
        let Update::Threads { rows, .. } = self.respond(
            req,
            Some(json!({"threads":[{"id":1,"name":"main"},{"id":2,"name":"worker"}]})),
        ) else {
            panic!()
        };
        rows
    }
}
fn source() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\synthetic\a.rs")
    } else {
        PathBuf::from("/synthetic/a.rs")
    }
}
#[test]
fn explicit_selection_separate_approval_and_changed_binary_refusal() {
    let dummy = DummyFile::new();
    assert!(matches!(
        AdapterSelection::inspect_selected(Path::new("relative")),
        Err(TrustError::NotAbsolute)
    ));
    let reviewed = dummy.selected();
    let canonical = reviewed.canonical_path().to_owned();
    assert!(matches!(
        reviewed.confirm(&canonical, false),
        Err(TrustError::Denied)
    ));
    let approved = dummy.approve();
    fs::write(&dummy.path, b"not the same binary").unwrap();
    assert!(Session::new(approved).is_err());
}

#[test]
fn typed_breakpoint_selected_source_and_relocated_external_refusal() {
    let mut f = Fixture::ready();
    let path = source();
    let bp = SourceBreakpoint {
        line: 2,
        column: Some(3),
    };
    assert!(matches!(
        f.session.set_breakpoints(&path, 7, &[bp], f.now),
        Err(Error::NotApproved)
    ));
    assert!(matches!(
        SourceGrant::confirm(f.session.id(), &path, 7, false),
        Err(Error::NotApproved)
    ));
    let grant = SourceGrant::confirm(f.session.id(), &path, 7, true).unwrap();
    let mut other = Fixture::ready();
    assert!(matches!(
        other.session.set_source(grant.clone()),
        Err(Error::NotApproved)
    ));
    f.session.set_source(grant).unwrap();
    assert!(matches!(
        f.session.set_breakpoints(&path, 8, &[bp], f.now),
        Err(Error::NotApproved)
    ));
    let req = f
        .session
        .set_breakpoints(&path, 7, &[bp, bp], f.now)
        .unwrap();
    let Message::Request { arguments, .. } = &req else {
        panic!()
    };
    let args = arguments.as_ref().unwrap();
    assert_eq!(args["source"]["path"], path.to_str().unwrap());
    assert_eq!(args["breakpoints"][0], json!({"line":2,"column":3}));
    let update=f.respond(req,Some(json!({"breakpoints":[{"id":1,"verified":true,"line":3,"column":1},{"id":2,"verified":true,"line":4,"source":{"path":"/external/secret","sourceReference":0}}]})));
    let Update::Breakpoints { rows, revision, .. } = update else {
        panic!()
    };
    assert_eq!(revision, 7);
    assert_eq!(rows[0].location.as_ref().unwrap().line, 3);
    assert!(rows[0]
        .location
        .as_ref()
        .unwrap()
        .is_current(&f.session, &path, 7));
    assert!(rows[1].location.is_none());
    let old = f.session.set_breakpoints(&path, 7, &[bp], f.now).unwrap();
    f.session.clear_source().unwrap();
    assert_eq!(
        f.respond(old, Some(json!({"breakpoints":[{"verified":true}]}))),
        Update::Ignored
    );
    assert!(!rows[0]
        .location
        .as_ref()
        .unwrap()
        .is_current(&f.session, &path, 7));
}

#[test]
fn framed_threads_stack_scopes_variables_and_step_guard() {
    let mut f = Fixture::ready();
    let path = source();
    let grant = SourceGrant::confirm(f.session.id(), &path, 3, true).unwrap();
    f.session.set_source(grant).unwrap();
    let th = f.stop(1, true);
    let threads = f.threads();
    assert!(threads.iter().all(|t| t.stopped));
    let req = f.session.stack_trace(th, 0, 8, f.now).unwrap();
    let Update::Stack{rows,total,..}=f.respond(req,Some(json!({"stackFrames":[
        {"id":4,"name":"run","line":2,"column":3,"source":{"path":path.to_str().unwrap()}},
        {"id":5,"name":"external","line":4,"column":1,"source":{"path":path.to_str().unwrap(),"sourceReference":4}}
    ],"totalFrames":2}))) else{panic!()};
    assert_eq!(total, Some(2));
    assert!(rows[0]
        .location
        .as_ref()
        .unwrap()
        .is_current(&f.session, &path, 3));
    assert!(rows[1].source_unavailable);
    let frame = rows[0].handle;
    let req = f.session.scopes(frame, f.now).unwrap();
    let Update::Scopes{rows,..}=f.respond(req,Some(json!({"scopes":[{"name":"Locals","variablesReference":10,"expensive":false,"namedVariables":2}]})))else{panic!()};
    let vars = rows[0].variables.unwrap();
    let req = f
        .session
        .variables(vars, Some(VariableFilter::Named), 0, 8, f.now)
        .unwrap();
    let Update::Variables{rows,..}=f.respond(req,Some(json!({"variables":[
        {"name":"counter","value":"42","type":"u32","variablesReference":0,"evaluateName":"shady()"},
        {"name":"x","value":"\u{1b}[31m","variablesReference":12,"presentationHint":{"lazy":true}}
    ]})))else{panic!()};
    assert_eq!(rows[0].value, "42");
    assert_eq!(rows[0].type_name.as_deref(), Some("u32"));
    assert_eq!(rows[1].value, "\\u{1b}[31m");
    assert!(rows[1].lazy_unavailable && rows[1].children.is_none());
    assert!(matches!(
        f.session.resume(th, Execution::Next, false, false, f.now),
        Err(Error::NotApproved)
    ));
    let step = f
        .session
        .resume(th, Execution::Next, false, true, f.now)
        .unwrap();
    assert_eq!(f.session.state(), State::Resuming);
    assert!(matches!(
        f.session.scopes(frame, f.now),
        Err(Error::StaleHandle)
    ));
    assert!(matches!(
        f.session.variables(vars, None, 0, 1, f.now),
        Err(Error::StaleHandle)
    ));
    assert!(matches!(
        f.respond(step, None),
        Update::Continued {
            still_stopped: false,
            ..
        }
    ));
    assert_eq!(f.session.state(), State::Running);
    let th2 = f.stop(1, true);
    assert_ne!(th.origin(), th2.origin());
    assert!(matches!(
        f.session.stack_trace(th, 0, 1, f.now),
        Err(Error::StaleHandle)
    ));
}

#[test]
fn partial_continue_preserves_other_thread_and_rejects_old_handles() {
    // Adapted from upstream partial continue retains all-thread stopped state
    // for unaffected threads.
    let mut f = Fixture::ready();
    f.stop(1, true);
    let old = f.threads();
    assert!(old.iter().all(|r| r.stopped));
    assert!(matches!(
        f.event(
            "continued",
            Some(json!({"threadId":1,"allThreadsContinued":false}))
        ),
        Update::Continued {
            still_stopped: true,
            ..
        }
    ));
    let fresh = f.threads();
    assert!(!fresh[0].stopped && fresh[1].stopped);
    assert!(matches!(
        f.session.stack_trace(fresh[0].handle, 0, 1, f.now),
        Err(Error::StaleHandle)
    ));
    assert!(matches!(
        f.session.stack_trace(old[1].handle, 0, 1, f.now),
        Err(Error::StaleHandle)
    ));
    let req = f.session.stack_trace(fresh[1].handle, 0, 1, f.now).unwrap();
    assert!(matches!(
        f.respond(req, Some(json!({"stackFrames":[]}))),
        Update::Stack { .. }
    ));
    let resume = f
        .session
        .resume(fresh[1].handle, Execution::Continue, false, true, f.now)
        .unwrap();
    let _ = f.respond(resume, Some(json!({"allThreadsContinued":true})));
    assert_eq!(f.session.state(), State::Running);
}
#[test]
fn superseded_stop_late_threads_and_continue_ack_cannot_clear_new_stop() {
    // Adapted from debugSession late threads reply and newer stop cleanup tests.
    let mut f = Fixture::ready();
    let first = f.stop(1, true);
    let old = f.session.threads(f.now).unwrap();
    let second = f.stop(2, true);
    assert_ne!(first.origin(), second.origin());
    assert_eq!(
        f.respond(old, Some(json!({"threads":[{"id":1,"name":"old"}]}))),
        Update::Ignored
    );
    let resume = f
        .session
        .resume(second, Execution::Continue, false, true, f.now)
        .unwrap();
    let newer = f.stop(2, true);
    assert_eq!(f.respond(resume, None), Update::Ignored);
    assert_eq!(f.session.state(), State::Stopped);
    assert!(f.session.stack_trace(newer, 0, 1, f.now).is_ok());
}
#[test]
fn reverse_requests_are_refused_and_cross_session_delivery_ignored() {
    let mut f = Fixture::ready();
    let other = Fixture::ready();
    let bogus = Message::Event {
        seq: 99,
        event: "stopped".into(),
        body: Some(json!({"reason":"entry","threadId":1})),
    };
    assert_eq!(
        f.session.receive(other.session.id(), bogus, f.now).unwrap(),
        Update::Ignored
    );
    assert_eq!(f.session.state(), State::Running);
    for command in ["runInTerminal", "startDebugging", "evaluate"] {
        let seq = f.next;
        f.next += 1;
        let update = f.send(Message::Request {
            seq,
            command: command.into(),
            arguments: Some(json!({"args":["never","execute"]})),
        });
        let Update::RefusedReverseRequest { reply, .. } = update else {
            panic!()
        };
        assert!(
            matches!(reply,Message::Response{request_seq,success:false,..} if request_seq==seq)
        );
        assert_eq!(f.session.state(), State::Running);
    }
}
#[test]
fn bounded_queries_timeout_and_invalid_command_fail_closed() {
    let mut f = Fixture::ready();
    let th = f.stop(1, true);
    for _ in 0..MAX_PENDING {
        f.session.stack_trace(th, 0, 1, f.now).unwrap();
    }
    assert!(matches!(
        f.session.stack_trace(th, 0, 1, f.now),
        Err(Error::Limit(_))
    ));
    assert_eq!(f.session.expire(f.now + REQUEST_TIMEOUT).len(), MAX_PENDING);
    assert_eq!(f.session.state(), State::Stopped);
    assert!(matches!(
        f.session.stack_trace(th, 0, MAX_ROWS as u32 + 1, f.now),
        Err(Error::Limit(_))
    ));
    let req = f.session.stack_trace(th, 0, 1, f.now).unwrap();
    let seq = f.next;
    f.next += 1;
    let wrong = Message::Response {
        seq,
        request_seq: req.seq(),
        success: true,
        command: "scopes".into(),
        message: None,
        body: Some(json!({})),
    };
    assert!(f.session.receive(f.session.id(), wrong, f.now).is_err());
    assert_eq!(f.session.state(), State::Failed);
}
#[test]
fn detach_only_explicit_nonterminating_and_execution_timeout_unknown() {
    let mut f = Fixture::ready();
    let th = f.stop(1, true);
    let ack = f
        .session
        .resume(th, Execution::StepOut, false, true, f.now)
        .unwrap();
    let failed = f.response(ack, None, false, Some("notStopped".into()));
    assert!(matches!(
        failed,
        Update::RequestFailed {
            command: "stepOut",
            ..
        }
    ));
    assert_eq!(f.session.state(), State::Stopped);
    let threads = f.threads();
    let _ = f
        .session
        .resume(threads[0].handle, Execution::StepIn, false, true, f.now)
        .unwrap();
    assert!(matches!(
        f.session.expire(f.now + REQUEST_TIMEOUT)[0],
        Update::TimedOut { command: "stepIn" }
    ));
    assert_eq!(f.session.state(), State::Failed);
    let mut f = Fixture::ready();
    assert!(matches!(
        f.session.disconnect(false, f.now),
        Err(Error::NotApproved)
    ));
    let req = f.session.disconnect(true, f.now).unwrap();
    let Message::Request { arguments, .. } = &req else {
        panic!()
    };
    assert_eq!(arguments.as_ref().unwrap()["terminateDebuggee"], false);
    assert_eq!(f.respond(req, None), Update::Closed);
    assert_eq!(f.session.state(), State::Closed);
}
#[test]
fn early_initialization_event_does_not_claim_ready_before_response() {
    let mut f = Fixture::new();
    let req = f.session.initialize("fixture", f.now).unwrap();
    assert_eq!(f.event("initialized", None), Update::Ignored);
    assert_eq!(f.session.state(), State::Initializing);
    assert!(matches!(
        f.respond(req, Some(json!({}))),
        Update::Initialized(_)
    ));
    assert_eq!(f.session.state(), State::Configuring);
    assert!(matches!(
        f.session.configuration_done(true, f.now),
        Err(Error::NotApproved)
    ));
    assert!(matches!(
        f.session.disconnect(true, f.now),
        Err(Error::Unsupported(_))
    ));
    let _ = f.session.threads(f.now).unwrap();
    assert_eq!(f.session.expire(f.now + Duration::from_secs(6)).len(), 1);
}

#[test]
fn reviewed_launch_requires_exact_profile_session_and_preserves_early_stop() {
    let mut f = Fixture::new();
    let init = f.session.initialize("fixture",f.now).unwrap();
    f.respond(init,Some(json!({"supportsConfigurationDoneRequest":true,"supportTerminateDebuggee":true})));
    assert!(matches!(f.session.configuration_done(true,f.now),Err(Error::NotApproved)));
    let target=DummyFile::new();
    let selected=TargetSelection::inspect_selected(&target.path,&target.dir,vec!["argument with spaces".into()]).unwrap();
    let program=selected.executable().to_owned();
    let cwd=selected.directory().to_owned();
    let args=selected.args().to_vec();
    assert!(matches!(selected.confirm(f.session.id(), &program,&cwd,&args,false),Err(Error::NotApproved)));
    let other=Fixture::new();
    let selected=TargetSelection::inspect_selected(&target.path,&target.dir,args.clone()).unwrap();
    let wrong=selected.confirm(other.session.id(),&program,&cwd,&args,true).unwrap();
    assert!(matches!(f.session.launch_target(wrong,f.now),Err(Error::NotApproved)));
    let selected=TargetSelection::inspect_selected(&target.path,&target.dir,args.clone()).unwrap();
    let approved=selected.confirm(f.session.id(),&program,&cwd,&args,true).unwrap();
    let launch=f.session.launch_target(approved,f.now).unwrap();
    let Message::Request { arguments:Some(body),.. }=&launch else {panic!("not a launch request")};
    assert_eq!(body["program"],program.to_str().unwrap());
    assert_eq!(body["cwd"],cwd.to_str().unwrap());
    assert_eq!(body["args"],json!(["argument with spaces"]));
    assert_eq!(body["stopOnEntry"],true);
    assert!(body.get("env").is_none() && body.get("preLaunchTask").is_none());
    assert_eq!(f.session.target_status(),TargetStatus::LaunchPending);
    assert_eq!(f.event("initialized",None),Update::ConfigurationReady);
    assert!(f.session.configuration_ready());
    assert!(matches!(f.session.configuration_done(false,f.now),Err(Error::NotApproved)));
    let config=f.session.configuration_done(true,f.now).unwrap();
    let thread=f.stop(1,true);
    assert!(matches!(f.session.resume(thread,Execution::Continue,false,true,f.now),Err(Error::NotApproved)));
    // Real adapters can report the entry stop before launch/config acks.
    assert_eq!(f.respond(config,None),Update::Configured);
    assert_eq!(f.session.state(),State::Stopped);
    assert_eq!(f.respond(launch,None),Update::LaunchAccepted);
    assert_eq!(f.session.target_status(),TargetStatus::Active);
    assert_eq!(f.session.state(),State::Stopped);
    let stopped=f.threads()[0].handle;
    let request=f.session.resume(stopped,Execution::Continue,false,true,f.now).unwrap();
    f.respond(request,Some(json!({"allThreadsContinued":true})));
    assert_eq!(f.session.state(),State::Running);
    let running=f.threads()[0].handle;
    assert!(matches!(f.session.pause(stopped,true,f.now),Err(Error::StaleHandle)));
    assert!(matches!(f.session.pause(running,false,f.now),Err(Error::NotApproved)));
    let pause=f.session.pause(running,true,f.now).unwrap();
    assert_eq!(f.respond(pause,None),Update::PauseAccepted);
    assert_eq!(f.session.state(),State::Running);
    f.stop(1,true);
    assert_eq!(f.session.state(),State::Stopped);
}

#[test]
fn target_review_rejects_external_binary_variables_changed_identity_and_unreviewed_resume() {
    let mut f=Fixture::new();
    let init=f.session.initialize("fixture",f.now).unwrap();
    f.respond(init,None);
    f.event("initialized",None);
    let reported=f.stop(1,true);
    assert!(matches!(f.session.resume(reported,Execution::Next,false,true,f.now),Err(Error::NotApproved)));
    let target=DummyFile::new();
    let root=DummyFile::new();
    assert!(TargetSelection::inspect_selected(&target.path,&root.dir,vec![]).is_err());
    assert!(TargetSelection::inspect_selected(&target.path,&target.dir,vec!["${command:unsafe}".into()]).is_err());
    let mut f=Fixture::new();
    let init=f.session.initialize("fixture",f.now).unwrap();
    f.respond(init,None);
    let selection=TargetSelection::inspect_selected(&target.path,&target.dir,vec![]).unwrap();
    let program=selection.executable().to_owned();
    let cwd=selection.directory().to_owned();
    let approved=selection.confirm(f.session.id(),&program,&cwd,&[],true).unwrap();
    fs::write(&target.path,b"replacement").unwrap();
    assert!(f.session.launch_target(approved,f.now).is_err());
    assert_eq!(f.session.target_status(),TargetStatus::None);
}

#[test]
fn reviewed_target_output_is_bounded_literal_and_never_creates_handles() {
    let mut disconnected = Fixture::new();
    assert_eq!(disconnected.event("output", Some(json!({"category":"stdout","output":"unapproved"}))), Update::Ignored);
    let mut f = Fixture::ready();
    let before = f.session.origin();
    assert_eq!(f.event("output", Some(json!({"category":"stdout","output":"hello\n\t\u{001b}[31m\u{202e}",
        "source":{"path":"/synthetic/not-approved.c"},"variablesReference":123,"data":{"action":"ignored"}}))),
        Update::Output(OutputChunk {
            channel: OutputChannel::Stdout,
            text:"hello\n\t\\u{1b}[31m\\u{202e}".into(), truncated:false,
        }));
    let Update::Output(chunk) = f.event("output", Some(json!({"category":"stderr","output":format!("{}💡", "a".repeat(MAX_OUTPUT_BYTES-1))}))) else {panic!("missing bounded chunk")};
    assert_eq!(chunk.channel, OutputChannel::Stderr);
    assert_eq!(chunk.text.len(), MAX_OUTPUT_BYTES-1);
    assert!(chunk.truncated);
    let Update::Output(chunk) = f.event("output", Some(json!({"output":"console"}))) else {panic!("missing console chunk")};
    assert_eq!(chunk.channel, OutputChannel::Console);
    assert_eq!(chunk.text,"console");
    assert_eq!(f.event("output", Some(json!({"category":"telemetry","output":"no forwarding"}))), Update::Ignored);
    assert_eq!(f.event("output", Some(json!({"category":"unknown","output":"no forwarding"}))), Update::Ignored);
    assert_eq!(f.session.origin(), before);
    assert_eq!(f.session.pending_count(), 0);
}

#[test]
fn exited_and_terminated_are_distinct_in_both_event_orders() {
    for terminated_first in [false,true] {
        let mut f = Fixture::ready();
        let thread = f.stop(1,true);
        let req = f.session.threads(f.now).unwrap();
        assert!(f.session.is_current(thread.origin()));
        if terminated_first {
            assert_eq!(f.event("terminated",None),Update::Closed);
            assert_eq!(f.session.state(),State::Closed);
            assert_eq!(f.session.target_exit_code(),None);
        }
        assert_eq!(f.event("exited",Some(json!({"exitCode":17}))),Update::TargetExited {code:17});
        assert_eq!(f.session.target_exit_code(),Some(17));
        assert_eq!(f.session.state(),if terminated_first {State::Closed} else {State::TargetExited});
        assert_eq!(f.session.target_status(),TargetStatus::None);
        assert!(!f.session.is_current(thread.origin()));
        assert_eq!(f.session.pending_count(),0);
        assert!(f.session.resume(thread,Execution::Continue,false,true,f.now).is_err());
        assert!(f.session.threads(f.now).is_err());
        assert!(f.session.disconnect(true,f.now).is_err());
        assert_eq!(f.respond(req,Some(json!({"threads":[]}))),Update::Ignored);
        assert_eq!(f.event("stopped",Some(json!({"reason":"breakpoint","threadId":1}))),Update::Ignored);
        assert_eq!(f.event("output",Some(json!({"category":"stdout","output":"trailing\n"}))),
            Update::Output(OutputChunk{channel:OutputChannel::Stdout,text:"trailing\n".into(),truncated:false}));
        if !terminated_first {
            assert_eq!(f.event("terminated",None),Update::Closed);
        }
        assert_eq!(f.session.state(),State::Closed);
        assert_eq!(f.session.target_exit_code(),Some(17));
        assert_eq!(f.event("exited",Some(json!({"exitCode":17}))),Update::Ignored);
    }
}

#[test]
fn target_exit_does_not_claim_adapter_success_or_reopen_after_detach() {
    let mut f = Fixture::ready();
    let disconnect = f.session.disconnect(true,f.now).unwrap();
    assert_eq!(f.event("exited",Some(json!({"exitCode":0}))),Update::Ignored);
    assert_eq!(f.event("output",Some(json!({"category":"stdout","output":"late"}))),Update::Ignored);
    assert_eq!(f.respond(disconnect,None),Update::Closed);
    assert_eq!(f.event("exited",Some(json!({"exitCode":0}))),Update::Ignored);
    assert_eq!(f.session.target_exit_code(),None);
}

#[test]
fn malformed_target_exit_code_fails_closed() {
    for body in [json!({}), json!({"exitCode":1.5}),json!({"exitCode":2147483648_i64})] {
        let mut f = Fixture::ready();
        let result = f.session.receive(f.session.id(),
            Message::Event{seq:f.next,event:"exited".into(),body:Some(body)},f.now);
        assert!(matches!(result,Err(Error::Invalid("target exit code"))));
        assert_eq!(f.session.state(),State::Failed);
        assert_eq!(f.session.target_exit_code(),None);
    }
}
