//! Actual local stdio lifecycle tests using only this crate's compiled
//! feature-gated fixture. No real adapter/debug target, shell, user file,
//! network endpoint or project configuration is launched/accessed.
#![cfg(all(
    feature = "fixture-adapter",
    any(target_os = "macos", target_os = "linux")
))]
use fe_dap::*;
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn approval() -> ApprovedAdapter {
    let reviewed =
        AdapterSelection::inspect_selected(Path::new(env!("CARGO_BIN_EXE_fe-dap-fixture")))
            .unwrap();
    let canonical = reviewed.canonical_path().to_owned();
    reviewed.confirm(&canonical, true).unwrap()
}
fn timing() -> Timeouts {
    Timeouts {
        initialize: Duration::from_secs(12),
        request: Duration::from_secs(2),
        shutdown: Duration::from_secs(1),
    }
}
fn start(mode: &str, timeouts: Timeouts) -> LocalDebugSession {
    LocalDebugSession::start(approval(), mode, true, timeouts).unwrap()
}
fn wait_snapshot(
    observer: &StatusObserver,
    predicate: impl Fn(&StatusSnapshot) -> bool,
) -> StatusSnapshot {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        let s = observer.snapshot();
        if predicate(&s) {
            return s;
        }
        assert!(
            Instant::now() < until,
            "debug adapter state timed out: {s:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}
fn await_update(session: &LocalDebugSession, predicate: impl Fn(&Update) -> bool) -> Update {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        while let Some(event) = session.try_event() {
            if let Event::Update(update) = event {
                if predicate(&update) {
                    return update;
                }
            }
        }
        let s = session.snapshot();
        assert!(!s.phase.terminal(), "adapter unexpectedly terminal: {s:?}");
        assert!(Instant::now() < until, "expected update timed out: {s:?}");
        thread::sleep(Duration::from_millis(5));
    }
}
fn submit(s: &LocalDebugSession, action: Action) {
    s.submit(action).unwrap();
}
fn configured(s: &LocalDebugSession) {
    await_update(s, |u| matches!(u, Update::ConfigurationReady));
    assert_eq!(s.snapshot().state, State::Configuring);
}
fn submit_reviewed_fixture_target(s: &LocalDebugSession) -> tempfile::TempDir {
    use std::{fs, io::Read, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("synthetic-target");
    let mut magic = [0;4];
    fs::File::open(std::env::current_exe().unwrap()).unwrap().read_exact(&mut magic).unwrap();
    // Header-only file is never runnable. The fixed fixture recognizes the
    // reviewed launch arguments and simulates protocol state.
    fs::write(&program, magic).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let selection = TargetSelection::inspect_selected(&program, dir.path(), vec!["literal arg".into()]).unwrap();
    let shown = selection.executable().to_owned();
    let cwd = selection.directory().to_owned();
    let args = selection.args().to_vec();
    submit(s, Action::LaunchTarget(selection.confirm(s.id(), &shown, &cwd, &args, true).unwrap()));
    dir
}
fn reviewed_fixture_target(s: &LocalDebugSession) {
    let _dir = submit_reviewed_fixture_target(s);
    await_update(s, |u| matches!(u, Update::LaunchAccepted));
}
fn stopped(s: &LocalDebugSession) -> Stopped {
    let Update::Stopped(stop) = await_update(s, |u| matches!(u, Update::Stopped(_))) else {
        unreachable!()
    };
    assert!(s.origin_is_current(stop.origin));
    stop
}
fn disconnect(s: &LocalDebugSession) -> StatusSnapshot {
    submit(
        s,
        Action::Disconnect {
            explicitly_requested: true,
        },
    );
    wait_snapshot(&s.observer(), |p| p.phase.terminal())
}

#[test]
fn explicit_start_and_real_stdio_happy_path() {
    assert!(matches!(
        LocalDebugSession::start(approval(), "fixture", false, timing()),
        Err(TransportError::Denied)
    ));
    let s = start("fixture", timing());
    configured(&s);
    let source = Path::new("/synthetic/not-opened.rs");
    let grant = SourceGrant::confirm(s.id(), source, 5, true).unwrap();
    submit(&s, Action::SetSource(grant));
    submit(
        &s,
        Action::SetBreakpoints {
            path: source.to_owned(),
            revision: 5,
            breakpoints: vec![SourceBreakpoint {
                line: 2,
                column: Some(1),
            }],
        },
    );
    let Update::Breakpoints { rows, .. } =
        await_update(&s, |u| matches!(u, Update::Breakpoints { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rows.len(), 1);
    assert!(rows[0].verified);
    reviewed_fixture_target(&s);
    submit(&s, Action::ConfigurationDone { explicitly_requested: true });
    let stop = stopped(&s);
    let thread = stop.thread.unwrap();
    let stack = Action::Stack {
        thread,
        start: 0,
        levels: 4,
    };
    submit(&s, stack);
    let Update::Stack { rows, .. } = await_update(&s, |u| matches!(u, Update::Stack { .. })) else {
        unreachable!()
    };
    assert_eq!(rows[0].name, "synthetic_frame");
    assert!(s.location_is_current(rows[0].location.as_ref().unwrap(), source, 5));
    let frame = rows[0].handle;
    let location = rows[0].location.clone().unwrap();
    submit(&s, Action::Scopes(frame));
    let Update::Scopes { rows, .. } = await_update(&s, |u| matches!(u, Update::Scopes { .. }))
    else {
        unreachable!()
    };
    submit(
        &s,
        Action::Variables {
            reference: rows[0].variables.unwrap(),
            filter: None,
            start: 0,
            count: 4,
        },
    );
    let Update::Variables { rows, .. } =
        await_update(&s, |u| matches!(u, Update::Variables { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rows[0].value, "42");
    assert!(matches!(
        s.submit(Action::Resume {
            thread,
            action: Execution::Next,
            single_thread: false,
            explicitly_requested: false
        }),
        Err(TransportError::Denied)
    ));
    submit(
        &s,
        Action::Resume {
            thread,
            action: Execution::Next,
            single_thread: false,
            explicitly_requested: true,
        },
    );
    let newer = stopped(&s);
    assert_ne!(newer.origin, stop.origin);
    assert!(!s.location_is_current(&location, source, 5));
    submit(&s, Action::Scopes(frame));
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        if matches!(
            s.try_event(),
            Some(Event::ActionRejected {
                command: "scopes",
                ..
            })
        ) {
            break;
        }
        assert!(
            Instant::now() < until,
            "stale frame permitted or no rejection"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let done = disconnect(&s);
    assert_eq!(done.phase, Phase::Exited, "{done:?}");
    assert!(done.started && done.reaped);
    assert!(done.exit.unwrap().success);
    assert_eq!(done.state, State::Closed);
}

#[test]
fn reverse_terminal_request_is_refused_over_real_pipe() {
    let s = start("reverse", timing());
    configured(&s);
    reviewed_fixture_target(&s);
    submit(&s, Action::ConfigurationDone { explicitly_requested: true });
    let Update::RefusedReverseRequest { reply, .. } =
        await_update(&s, |u| matches!(u, Update::RefusedReverseRequest { .. }))
    else {
        unreachable!()
    };
    assert!(matches!(reply, Message::Response { success: false, .. }));
    // Fixture sends this stop only after reading the actual denial frame.
    assert_eq!(stopped(&s).reason, "reverse denied");
    let done = disconnect(&s);
    assert_eq!(done.phase, Phase::Exited);
    assert!(done.reaped);
}

#[test]
fn initialization_deadline_reaps_without_polling_events() {
    let s = start(
        "stall-init",
        Timeouts {
            initialize: Duration::from_millis(250),
            ..timing()
        },
    );
    let done = wait_snapshot(&s.observer(), |p| p.phase.terminal());
    assert_eq!(done.phase, Phase::Failed, "{done:?}");
    assert!(done.started && done.reaped);
    assert!(done.failure.unwrap().contains("timed out"));
}
#[test]
fn crash_and_bad_frame_fail_closed_and_reap() {
    for mode in ["crash", "bad-frame"] {
        let s = start(mode, timing());
        let done = wait_snapshot(&s.observer(), |p| p.phase.terminal());
        assert_eq!(done.phase, Phase::Failed, "{mode}: {done:?}");
        assert!(done.started && done.reaped, "{mode}: {done:?}");
        assert!(done.failure.is_some());
        assert!(!done.exit.unwrap().success);
    }
}
#[test]
fn update_queue_overflow_reaps_without_consumer() {
    let s = start("flood", timing());
    // Do not consume even one event. The worker must stop at the hard limit.
    let done = wait_snapshot(&s.observer(), |s| s.phase.terminal());
    assert_eq!(done.phase, Phase::Failed, "{done:?}");
    assert!(done.reaped);
    let error = done.failure.unwrap();
    assert!(
        error.contains("queue overflow") || error.contains("too many frames"),
        "{error}"
    );
}
#[test]
fn stalled_noncritical_request_times_out_and_detach_succeeds() {
    let s = start(
        "stall-request",
        Timeouts {
            request: Duration::from_millis(250),
            ..timing()
        },
    );
    configured(&s);
    reviewed_fixture_target(&s);
    submit(&s, Action::ConfigurationDone { explicitly_requested: true });
    stopped(&s);
    submit(&s, Action::Threads);
    assert_eq!(
        await_update(&s, |u| matches!(u, Update::TimedOut { command: "threads" })),
        Update::TimedOut { command: "threads" }
    );
    assert_eq!(s.snapshot().state, State::Stopped);
    let done = disconnect(&s);
    assert_eq!(done.phase, Phase::Exited, "{done:?}");
    assert!(done.reaped);
}
#[test]
fn acknowledged_disconnect_that_never_exits_is_reaped() {
    let s = start(
        "ignore-disconnect",
        Timeouts {
            shutdown: Duration::from_secs(1),
            ..timing()
        },
    );
    configured(&s);
    submit(
        &s,
        Action::Disconnect {
            explicitly_requested: true,
        },
    );
    assert_eq!(
        await_update(&s, |u| matches!(u, Update::Closed)),
        Update::Closed
    );
    let done = wait_snapshot(&s.observer(), |p| p.phase.terminal());
    assert_eq!(done.phase, Phase::Failed, "{done:?}");
    assert!(done.reaped);
    assert!(done.failure.unwrap().contains("disconnect deadline"));
}
#[test]
fn dropping_handle_reaps_exact_child_without_ui_polling() {
    let s = start("fixture", timing());
    configured(&s);
    let observer = s.observer();
    drop(s);
    let done = wait_snapshot(&observer, |p| p.phase.terminal());
    assert_eq!(done.phase, Phase::Aborted, "{done:?}");
    assert!(done.started && done.reaped);
}
#[test]
fn initialized_adapter_waiting_for_target_stays_unsupported_not_auto_launched() {
    let s = start(
        "awaiting-target",
        Timeouts {
            initialize: Duration::from_millis(500),
            ..timing()
        },
    );
    await_update(&s, |u| matches!(u, Update::Initialized(_)));
    assert_eq!(s.snapshot().state, State::AwaitingInitialized);
    thread::sleep(Duration::from_millis(650));
    assert_eq!(s.snapshot().state, State::AwaitingInitialized);
    assert_eq!(s.snapshot().phase, Phase::Active);
    let done = disconnect(&s);
    assert_eq!(done.phase, Phase::Exited, "{done:?}");
    assert!(done.reaped);
}

#[test]
fn typed_delayed_launch_configuration_and_pause_follow_exact_reviewed_target() {
    use std::{fs,io::Read,os::unix::fs::PermissionsExt};
    let s=start("launch-target",timing());
    wait_snapshot(&s.observer(),|snap|snap.state==State::AwaitingInitialized);
    assert_eq!(s.snapshot().target,TargetStatus::None);
    let dir=tempfile::tempdir().unwrap();
    let program=dir.path().join("header-only-target");
    let mut magic=[0;4];
    fs::File::open(std::env::current_exe().unwrap()).unwrap().read_exact(&mut magic).unwrap();
    fs::write(&program,magic).unwrap();
    fs::set_permissions(&program,fs::Permissions::from_mode(0o700)).unwrap();
    let selection=TargetSelection::inspect_selected(&program,dir.path(),vec!["literal argument".into()]).unwrap();
    let shown=selection.executable().to_owned();
    let cwd=selection.directory().to_owned();
    let args=selection.args().to_vec();
    submit(&s,Action::LaunchTarget(selection.confirm(s.id(),&shown,&cwd,&args,true).unwrap()));
    configured(&s);
    assert_eq!(s.snapshot().target,TargetStatus::LaunchPending);
    assert!(s.snapshot().configuration_ready);
    assert!(matches!(s.submit(Action::ConfigurationDone { explicitly_requested:false }),Err(TransportError::Denied)));
    submit(&s,Action::ConfigurationDone { explicitly_requested:true });
    let stop=stopped(&s);
    // Fixture publishes stop before configuration and launch acknowledgments.
    wait_snapshot(&s.observer(),|snap|snap.target==TargetStatus::Active);
    assert_eq!(s.snapshot().state,State::Stopped);
    submit(&s,Action::Resume { thread:stop.thread.unwrap(),action:Execution::Next,single_thread:false,explicitly_requested:true });
    let stepped=stopped(&s);
    assert_ne!(stepped.origin,stop.origin);
    submit(&s,Action::Resume { thread:stepped.thread.unwrap(),action:Execution::Continue,single_thread:false,explicitly_requested:true });
    wait_snapshot(&s.observer(),|snap|snap.state==State::Running);
    submit(&s,Action::Threads);
    let Update::Threads {rows,..}=await_update(&s,|u|matches!(u,Update::Threads{..})) else {unreachable!()};
    let running=rows[0].handle;
    assert!(!rows[0].stopped);
    assert!(matches!(s.submit(Action::Pause {thread:running,explicitly_requested:false}),Err(TransportError::Denied)));
    submit(&s,Action::Pause {thread:running,explicitly_requested:true});
    assert_eq!(stopped(&s).reason,"pause");
    let done=disconnect(&s);
    assert!(done.started && done.reaped);
    assert_eq!(done.target,TargetStatus::None);
}

#[test]
fn output_and_target_exit_survive_synthetic_adapter_termination_order() {
    for mode in ["output-exit","output-terminated-first","output-no-termination"] {
        let s = start(mode, timing());
        wait_snapshot(&s.observer(), |snap| snap.state == State::AwaitingInitialized);
        let _dir = submit_reviewed_fixture_target(&s);
        configured(&s);
        submit(&s, Action::ConfigurationDone { explicitly_requested: true });
        let stop = stopped(&s);
        wait_snapshot(&s.observer(), |snap| snap.target == TargetStatus::Active);
        submit(&s, Action::Resume { thread: stop.thread.unwrap(), action: Execution::Continue,
            single_thread:false, explicitly_requested:true });
        let done = wait_snapshot(&s.observer(), |snap| snap.phase.terminal());
        // Terminal snapshots follow delivery attempts; drain after the child
        // is reaped so fast process exit cannot race our test observer.
        let mut output = Vec::new();
        while let Some(event) = s.try_event() {
            if let Event::Update(update @ (Update::Output(_) | Update::TargetExited {..})) = event {
                output.push(update);
            }
        }
        assert_eq!(output,vec![
            Update::Output(OutputChunk {channel:OutputChannel::Stdout,
                text:"synthetic target output\n".into(), truncated:false}),
            Update::TargetExited {code:17},
            Update::Output(OutputChunk {channel:OutputChannel::Stderr,
                text:"synthetic trailing output\n".into(), truncated:false}),
        ]);
        assert!(done.started && done.reaped);
        assert_eq!(done.target_exit_code,Some(17));
        assert_eq!(done.target,TargetStatus::None);
        assert_eq!(done.phase,if mode == "output-no-termination" {Phase::Failed} else {Phase::Exited}, "{done:?}");
        if mode != "output-no-termination" {
            assert_eq!(done.exit.unwrap().code,Some(0));
        }
    }
}
