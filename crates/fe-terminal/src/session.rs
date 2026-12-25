//! Unix PTY backend. No implicit writer drop newline (portable-pty's standard
//! writer sends newline+EOF on drop, which could submit a partially typed
//! command). Use owned duplicates of the master descriptor instead.
use crate::{
    Error, LaunchConsent, SessionStatus, TerminalKey, TerminalModel, TerminalSize, MAX_INPUT_BYTES,
};
use nix::fcntl::{fcntl, FcntlArg, OFlag};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    os::fd::BorrowedFd,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
const CHUNK_BYTES: usize = 4096;
const OUTPUT_CAPACITY: usize = 64;
const INPUT_CAPACITY: usize = 16;
use crate::tabs::POLL_CHUNKS;
const MAX_SESSIONS: usize = crate::MAX_TERMINAL_TABS;
const IO_RETRY: Duration = Duration::from_millis(8);
const CHILD_POLL: Duration = Duration::from_millis(20);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

static ACTIVE: AtomicUsize = AtomicUsize::new(0);
struct Permit;
impl Permit {
    fn acquire() -> Result<Self, Error> {
        ACTIVE
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_SESSIONS).then_some(n + 1)
            })
            .map(|_| Self)
            .map_err(|_| Error::SessionCapacity)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

fn system(e: impl std::fmt::Display) -> Error {
    Error::System(e.to_string())
}
fn size_spec(size: TerminalSize) -> PtySize {
    PtySize {
        rows: size.rows(),
        cols: size.cols(),
        pixel_width: 0,
        pixel_height: 0,
    }
}
fn checked_cwd(path: &Path) -> Result<PathBuf, Error> {
    let cwd = path.canonicalize().map_err(|_| Error::InvalidDirectory)?;
    if !cwd.is_dir() {
        return Err(Error::InvalidDirectory);
    }
    Ok(cwd)
}

/// Explicit local user terminal; no task/extension launch or shell recovery.
/// This profile intentionally excludes inherited tokens, startup scripts,
/// configured prompt commands and automatic history saving.
fn shell_command(cwd: &Path, consent: LaunchConsent) -> Result<CommandBuilder, Error> {
    if consent != LaunchConsent::Confirmed {
        return Err(Error::Denied);
    }
    let cwd = checked_cwd(cwd)?;
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = cwd;
        Err(Error::Unsupported)
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let mut cmd = CommandBuilder::new("/bin/bash");
        cmd.args(["--noprofile", "--norc", "-i"]);
        cmd.cwd(cwd);
        cmd.env_clear();
        cmd.env(
            "PATH",
            "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        );
        cmd.env("TERM", "xterm-256color");
        cmd.env("SHELL", "/bin/bash");
        cmd.env("PS1", "fe$ ");
        cmd.env("HISTFILE", "/dev/null");
        cmd.env("INPUTRC", "/dev/null");
        if let Some(home) = std::env::var_os("HOME") {
            cmd.env("HOME", home);
        }
        if let Some(lang) = std::env::var_os("LANG") {
            cmd.env("LANG", lang);
        }
        Ok(cmd)
    }
}
#[derive(Debug)]
enum Output {
    Bytes(Vec<u8>),
    End(Option<String>),
}

fn output_send(sender: &SyncSender<Output>, mut item: Output, stop: &AtomicBool) -> bool {
    while !stop.load(Ordering::Acquire) {
        match sender.try_send(item) {
            Ok(()) => return true,
            Err(TrySendError::Full(returned)) => {
                item = returned;
                thread::sleep(IO_RETRY);
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
    false
}
fn read_loop(mut reader: File, sender: SyncSender<Output>, stop: Arc<AtomicBool>) {
    let mut buffer = [0u8; CHUNK_BYTES];
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        match reader.read(&mut buffer) {
            Ok(0) => {
                output_send(&sender, Output::End(None), &stop);
                break;
            }
            Ok(n) => {
                if !output_send(&sender, Output::Bytes(buffer[..n].to_vec()), &stop) {
                    break;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(IO_RETRY),
            // A closed slave can yield EIO on Unix rather than EOF.
            Err(e) if e.raw_os_error() == Some(nix::libc::EIO) => {
                output_send(&sender, Output::End(None), &stop);
                break;
            }
            Err(e) => {
                output_send(&sender, Output::End(Some(e.to_string())), &stop);
                break;
            }
        }
    }
}
fn write_loop(
    mut writer: File,
    receiver: Receiver<Vec<u8>>,
    errors: mpsc::Sender<String>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Acquire) {
        let bytes = match receiver.recv_timeout(IO_RETRY) {
            Ok(bytes) => bytes,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        let mut offset = 0;
        while offset < bytes.len() {
            if stop.load(Ordering::Acquire) {
                return;
            }
            match writer.write(&bytes[offset..]) {
                Ok(0) => {
                    let _ = errors.send("terminal write returned zero bytes".into());
                    return;
                }
                Ok(n) => offset += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(IO_RETRY),
                Err(e) => {
                    let _ = errors.send(e.to_string());
                    return;
                }
            }
        }
    }
}

struct OwnedChild {
    child: Box<dyn Child + Send + Sync>,
    reaped: bool,
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if !self.reaped {
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
        }
    }
}
#[derive(Debug, Clone)]
struct ChildExit {
    code: u32,
    signal: Option<String>,
}
fn watch_child(
    mut child: OwnedChild,
    stop: Arc<AtomicBool>,
    result: mpsc::Sender<Result<ChildExit, String>>,
    permit: Permit,
) {
    let status = loop {
        match child.child.try_wait() {
            Ok(Some(exit)) => break Ok(exit),
            Ok(None) => {}
            Err(e) => break Err(e),
        }
        if stop.load(Ordering::Acquire) {
            if let Err(err) = child.child.kill() {
                match child.child.try_wait() {
                    Ok(Some(exit)) => break Ok(exit),
                    _ => break Err(err),
                }
            }
            break child.child.wait();
        }
        thread::sleep(CHILD_POLL);
    };
    child.reaped = status.is_ok();
    let status = status
        .map(|exit| ChildExit {
            code: exit.exit_code(),
            signal: exit.signal().map(str::to_owned),
        })
        .map_err(|e| e.to_string());
    drop(child); // cleanup completed or attempted before publishing the final status
    // Observe completion only after the exact child has released its slot.
    // A retained finished tab must not briefly prevent an immediate new PTY.
    drop(permit);
    let _ = result.send(status);
}

/// Single local interactive PTY. All read/write IO and child termination run on
/// background threads. The UI polls bounded chunks, never waits for child exit.
pub struct TerminalSession {
    model: TerminalModel,
    status: SessionStatus,
    master: Option<Box<dyn MasterPty + Send>>,
    input: Option<SyncSender<Vec<u8>>>,
    output: Receiver<Output>,
    exit_result: Receiver<Result<ChildExit, String>>,
    write_errors: Receiver<String>,
    stop: Arc<AtomicBool>,
    close_requested: bool,
    reader_done: bool,
    exit: Option<Result<ChildExit, String>>,
    drain_deadline: Option<Instant>,
    failure: Option<String>,
}
impl TerminalSession {
    /// Call only in response to an expressly confirmed local terminal request;
    /// not from workspace open, app startup, or automatic task discovery.
    pub fn start_user_shell(
        cwd: &Path,
        size: TerminalSize,
        consent: LaunchConsent,
    ) -> Result<Self, Error> {
        let cmd = shell_command(cwd, consent)?;
        Self::start_child(cmd, size)
    }
    /// Start only after an exact native shell, login/clean mode, working
    /// folder and environment review. This executes login scripts only for
    /// the separately selected login profile.
    pub fn start_profile(plan: &crate::ShellLaunch, size: TerminalSize, consent: LaunchConsent) -> Result<Self, Error> {
        if consent != LaunchConsent::Confirmed { return Err(Error::Denied); }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let mut cmd=CommandBuilder::new(plan.profile().executable());
            cmd.args(plan.args());
            cmd.cwd(plan.directory());
            cmd.env_clear();
            for (key,value) in plan.environment(){cmd.env(key,value);}
            let mut session=Self::start_child_checked(cmd,size,||plan.recheck())?;
            if plan.integration_enabled(){session.model.enable_integration();}
            Ok(session)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        { let _=(plan,size); Err(Error::Unsupported) }
    }
    fn start_child(cmd: CommandBuilder, size: TerminalSize) -> Result<Self, Error> {
        Self::start_child_checked(cmd, size, || Ok(()))
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn start_reviewed_task(plan: &crate::TaskPlan, size: TerminalSize, cancelled: &AtomicBool) -> Result<Self, Error> {
        let mut cmd = CommandBuilder::new(plan.executable());
        cmd.args(plan.args());
        cmd.cwd(plan.directory());
        cmd.env_clear();
        cmd.env("PATH", "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin");
        cmd.env("TERM", "xterm-256color");
        // portable-pty's Unix builder can fall back to HOME if cwd
        // disappears. The clean task profile makes HOME the exact reviewed
        // workspace path, NEVER the actual account home.
        cmd.env("HOME", plan.directory());
        cmd.env("SHELL", "/bin/sh");
        Self::start_child_checked(cmd, size, || plan.recheck(cancelled))
    }
    fn start_child_checked(cmd: CommandBuilder, size: TerminalSize, check: impl FnOnce() -> Result<(), Error>) -> Result<Self, Error> {
        let permit = Permit::acquire()?;
        let pair = native_pty_system()
            .openpty(size_spec(size))
            .map_err(system)?;
        let fd = pair.master.as_raw_fd().ok_or(Error::Unsupported)?;
        let flags = OFlag::from_bits_truncate(fcntl(fd, FcntlArg::F_GETFL).map_err(system)?);
        fcntl(fd, FcntlArg::F_SETFL(flags | OFlag::O_NONBLOCK)).map_err(system)?;
        // SAFETY: the descriptor is owned by pair.master, which stays alive
        // through both calls. We borrow it only to obtain independent CLOEXEC
        // owned duplicates; no ownership of the original descriptor transfers.
        let (reader, writer) = unsafe {
            let borrowed = BorrowedFd::borrow_raw(fd);
            (
                File::from(borrowed.try_clone_to_owned().map_err(system)?),
                File::from(borrowed.try_clone_to_owned().map_err(system)?),
            )
        };
        // portable-pty can fall back to HOME if the requested cwd vanished.
        // Revalidate immediately before spawn rather than intentionally falling back.
        if let Some(cwd) = cmd.get_cwd() {
            if !Path::new(cwd).is_dir() {
                return Err(Error::InvalidDirectory);
            }
        }
        check()?;
        let child = OwnedChild {
            child: pair.slave.spawn_command(cmd).map_err(system)?,
            reaped: false,
        };
        drop(pair.slave);
        let stop = Arc::new(AtomicBool::new(false));
        let (exit_tx, exit_result) = mpsc::channel();
        let watch_stop = stop.clone();
        // If creation fails, the closure's OwnedChild guard kills/reaps child.
        thread::Builder::new()
            .name("fe-pty-child".into())
            .spawn(move || watch_child(child, watch_stop, exit_tx, permit))
            .map_err(system)?;
        let (output_tx, output) = mpsc::sync_channel(OUTPUT_CAPACITY);
        let (input, input_rx) = mpsc::sync_channel(INPUT_CAPACITY);
        let (err_tx, write_errors) = mpsc::channel();
        let read_stop = stop.clone();
        let write_stop = stop.clone();
        if let Err(e) = thread::Builder::new()
            .name("fe-pty-read".into())
            .spawn(move || read_loop(reader, output_tx, read_stop))
        {
            stop.store(true, Ordering::Release);
            return Err(system(e));
        }
        if let Err(e) = thread::Builder::new()
            .name("fe-pty-write".into())
            .spawn(move || write_loop(writer, input_rx, err_tx, write_stop))
        {
            stop.store(true, Ordering::Release);
            return Err(system(e));
        }
        Ok(Self {
            model: TerminalModel::new(size),
            status: SessionStatus::Running,
            master: Some(pair.master),
            input: Some(input),
            output,
            exit_result,
            write_errors,
            stop,
            close_requested: false,
            reader_done: false,
            exit: None,
            drain_deadline: None,
            failure: None,
        })
    }
    pub fn model(&self) -> &TerminalModel {
        &self.model
    }
    pub fn integration(&self)->Option<&crate::ShellIntegration>{self.model.integration()}
    pub fn status(&self) -> &SessionStatus {
        &self.status
    }
    pub fn set_scrollback(&mut self, offset: usize) {
        self.model.set_scrollback(offset);
    }
    pub fn resize(&mut self, size: TerminalSize) -> Result<(), Error> {
        if self.status != SessionStatus::Running {
            return Err(Error::Closed);
        }
        if size == self.model.size() {
            return Ok(());
        }
        self.master
            .as_ref()
            .ok_or(Error::Closed)?
            .resize(size_spec(size))
            .map_err(system)?;
        self.model.resize(size);
        Ok(())
    }
    pub fn send_key(&mut self, key: TerminalKey) -> Result<(), Error> {
        let bytes = self.model.key_bytes(key)?;
        self.queue(bytes)
    }
    pub fn send_text(&mut self, text: &str) -> Result<(), Error> {
        let bytes = self.model.text_bytes(text, false)?;
        self.queue(bytes)
    }
    pub fn paste_text(&mut self, text: &str) -> Result<(), Error> {
        let bytes = self.model.text_bytes(text, true)?;
        self.queue(bytes)
    }
    pub fn paste_reviewed(&mut self, review: &crate::PasteReview, one_line: bool) -> Result<(), Error> {
        let bytes = self.model.reviewed_paste_bytes(review, one_line)?;
        self.queue(bytes)
    }
    pub fn send_mouse(&mut self, event: crate::MouseEvent) -> Result<(), Error> {
        if !self.status().is_running() { return Err(Error::Closed); }
        if let Some(bytes) = self.model.mouse_bytes(event)? { self.queue(bytes) } else { Ok(()) }
    }
    fn queue(&mut self, bytes: Vec<u8>) -> Result<(), Error> {
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(Error::InvalidInput);
        }
        let input = self.input.as_ref().ok_or(Error::Closed)?;
        if bytes.is_empty() {
            return Ok(());
        }
        match input.try_send(bytes) {
            Ok(()) => {
                self.model.set_scrollback(0);
                Ok(())
            }
            Err(TrySendError::Full(_)) => Err(Error::Busy),
            Err(TrySendError::Disconnected(_)) => Err(Error::Closed),
        }
    }
    fn interrupt(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.master.take();
        self.input.take();
    }
    pub fn close(&mut self) {
        if self.status.is_finished() {
            return;
        }
        self.close_requested = true;
        self.status = SessionStatus::Closing;
        self.interrupt();
    }
    /// Drain at most 64 KiB per call. Returns true on state or display changes.
    /// Poll while Running/Draining/Closing using a UI timer; stop after terminal state.
    pub fn poll(&mut self) -> bool {
        self.poll_chunks(POLL_CHUNKS)
    }
    pub(crate) fn poll_chunks(&mut self, chunks: usize) -> bool {
        if self.status.is_finished() {
            return false;
        }
        let before = self.status.clone();
        let mut changed = false;
        if self.exit.is_none() {
            let result = match self.exit_result.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("terminal child watcher stopped".into()))
                }
            };
            if let Some(result) = result {
                self.exit = Some(result);
                self.input.take();
                self.drain_deadline = Some(Instant::now() + DRAIN_TIMEOUT);
                if !self.close_requested {
                    self.status = SessionStatus::Draining;
                }
            }
        }
        for _ in 0..chunks {
            match self.output.try_recv() {
                Ok(Output::Bytes(bytes)) => {
                    if let Err(e) = self.model.process(&bytes) {
                        self.failure = Some(e.to_string());
                        self.interrupt();
                    }
                    changed = true;
                }
                Ok(Output::End(error)) => {
                    self.reader_done = true;
                    if self.exit.is_none() && !self.close_requested {
                        if let Some(error) = error {
                            self.failure = Some(error);
                            self.interrupt();
                        }
                    }
                    break;
                }
                Err(TryRecvError::Disconnected) => {
                    self.reader_done = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        // Typed device/status replies may only return to the same owned PTY.
        // No automatic user input/scrollback changes. A full input channel
        // retains this bounded batch for the next poll rather than blocking.
        let replies=self.model.take_replies();
        if !replies.is_empty()&&self.status==SessionStatus::Running {
            if let Some(input)=self.input.as_ref() {
                if let Err(TrySendError::Full(bytes))=input.try_send(replies){self.model.restore_replies(bytes);}
            }
        }
        if let Ok(error) = self.write_errors.try_recv() {
            if self.exit.is_none() && !self.close_requested {
                self.failure = Some(error);
                self.interrupt();
            }
        }
        if self.failure.is_some() && self.exit.is_none() {
            self.status = SessionStatus::Closing;
        }
        if self.exit.is_some()
            && (self.reader_done
                || self.close_requested
                || self.failure.is_some()
                || self
                    .drain_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline))
        {
            let result = self.exit.take().expect("known child result");
            self.interrupt();
            self.status = match (self.failure.take(), result) {
                (Some(err), _) | (_, Err(err)) => SessionStatus::Failed(err),
                (_, Ok(exit)) if self.close_requested => SessionStatus::Closed {
                    code: exit.code,
                    signal: exit.signal,
                },
                (_, Ok(exit)) => SessionStatus::Exited {
                    code: exit.code,
                    signal: exit.signal,
                },
            };
        }
        changed || before != self.status
    }
}
impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.interrupt();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, TerminalKey};
    use std::io::{BufRead, IsTerminal};
    const FIXTURE_ENV: &str = "FE_PTY_FIXED_FIXTURE_CHILD";

    // This test is a fixed synthetic subprocess only when explicitly launched
    // by the other test. Never launches or invokes a user shell or program.
    #[test]
    fn pty_fixture_child() {
        if std::env::var(FIXTURE_ENV).as_deref() != Ok("1") {
            return;
        }
        assert!(std::io::stdin().is_terminal());
        assert!(std::io::stdout().is_terminal());
        print!("\x1b[31mPTY_READY\x1b[0m\r\n");
        std::io::stdout().flush().unwrap();
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "PING");
        if let Some(marker) = std::env::var_os("FE_PTY_FIXED_FIXTURE_MARKER") {
            std::fs::write(marker, b"submitted").unwrap();
        }
        print!("\x1b[32mPTY_PONG\x1b[0m\r\n");
        std::io::stdout().flush().unwrap();
    }
    fn fixture_cmd() -> CommandBuilder {
        let exe = std::env::current_exe().unwrap();
        let mut cmd = CommandBuilder::new(exe);
        cmd.args([
            "--exact",
            "session::tests::pty_fixture_child",
            "--nocapture",
        ]);
        cmd.env_clear();
        cmd.env(FIXTURE_ENV, "1");
        cmd.cwd("/tmp");
        cmd
    }
    fn wait_for(s: &mut TerminalSession, condition: impl Fn(&TerminalSession) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            s.poll();
            if condition(s) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timeout: {:?} screen: {:?}",
                s.status(),
                s.model().contents()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn exact_launch_limits_are_distinct_from_input_backpressure() {
        assert_eq!(MAX_SESSIONS, 8, "production running/starting child cap");
        assert_eq!(Error::Busy.to_string(), "terminal input queue is full; retry when ready");
        assert_eq!(Error::SessionCapacity.to_string(),
            "terminal session limit reached (8 active or starting); retry after a terminal finishes");
        assert_eq!(Error::TabCapacity.to_string(),
            "terminal tab limit reached (8 retained tabs); dismiss a finished terminal first");
        assert_eq!(Error::SplitUnavailable.to_string(),
            "terminal split unavailable; select a terminal with space for another pane");
    }

    #[test]
    fn saturated_child_cap_allows_immediate_reopen_after_observed_completion() {
        let _scenario = crate::pty_fixture_guard();
        assert_eq!(ACTIVE.load(Ordering::Acquire), 0);
        // Occupy seven real production permit slots without needing seven
        // additional child processes. The eighth is a real controlled PTY.
        let held: Vec<_> = (1..MAX_SESSIONS).map(|_| Permit::acquire().unwrap()).collect();
        let mut first = TerminalSession::start_child(fixture_cmd(), TerminalSize::default()).unwrap();
        wait_for(&mut first, |s| s.model().contents().contains("PTY_READY"));
        assert_eq!(ACTIVE.load(Ordering::Acquire), MAX_SESSIONS);
        assert!(matches!(Permit::acquire(), Err(Error::SessionCapacity)));
        assert!(matches!(
            TerminalSession::start_child_checked(fixture_cmd(), TerminalSize::default(), || {
                panic!("capacity refusal must precede child launch/recheck")
            }),
            Err(Error::SessionCapacity)
        ));
        first.send_text("PING").unwrap();
        first.send_key(TerminalKey::Enter).unwrap();
        wait_for(&mut first, |s| s.status().is_finished());
        assert_eq!(first.status(), &SessionStatus::Exited { code: 0, signal: None });
        assert!(first.model().contents().contains("PTY_PONG"));
        // Keep the completed session and all seven permits alive. There is
        // no retry/sleep between observing completion and the next launch.
        assert_eq!(ACTIVE.load(Ordering::Acquire), held.len());
        let mut reopened = TerminalSession::start_child(fixture_cmd(), TerminalSize::default()).unwrap();
        wait_for(&mut reopened, |s| s.model().contents().contains("PTY_READY"));
        assert_eq!(ACTIVE.load(Ordering::Acquire), MAX_SESSIONS);
        assert!(matches!(Permit::acquire(), Err(Error::SessionCapacity)));
        assert!(first.status().is_finished(), "retained output has independent ownership");
        reopened.close();
        wait_for(&mut reopened, |s| s.status().is_finished());
        assert!(matches!(reopened.status(), SessionStatus::Closed { .. }));
        assert_eq!(ACTIVE.load(Ordering::Acquire), held.len());
        drop(held);
        assert_eq!(ACTIVE.load(Ordering::Acquire), 0);
    }

    #[test]
    fn real_pty_fixed_echo_resize_and_exit() {
        let _scenario = crate::pty_fixture_guard();
        let mut s = TerminalSession::start_child(fixture_cmd(), TerminalSize::new(12, 60).unwrap())
            .unwrap();
        wait_for(&mut s, |s| s.model().contents().contains("PTY_READY"));
        let vp = s.model().viewport();
        assert!(vp
            .cells
            .iter()
            .any(|c| c.text == "P" && c.foreground == Color::Idx(1)));
        let size = TerminalSize::new(18, 90).unwrap();
        s.resize(size).unwrap();
        let real_size = s.master.as_ref().unwrap().get_size().unwrap();
        assert_eq!((real_size.rows, real_size.cols), (18, 90));
        s.send_text("PING").unwrap();
        s.send_key(TerminalKey::Enter).unwrap();
        wait_for(&mut s, |s| s.status().is_finished());
        assert_eq!(
            s.status(),
            &SessionStatus::Exited {
                code: 0,
                signal: None
            }
        );
        assert!(s.model().contents().contains("PTY_PONG"));
        assert!(s
            .model()
            .viewport()
            .cells
            .iter()
            .any(|c| c.text == "P" && c.foreground == Color::Idx(2)));
        assert_eq!(s.send_text("ignored"), Err(Error::Closed));
    }
    #[test]
    fn actual_control_c_interrupts_fixed_pty_reader_without_submitting_input() {
        let _scenario = crate::pty_fixture_guard();
        let marker_dir = tempfile::tempdir().unwrap();
        let marker = marker_dir.path().join("submitted");
        let mut cmd = fixture_cmd();
        cmd.env("FE_PTY_FIXED_FIXTURE_MARKER", marker.as_os_str());
        let mut session = TerminalSession::start_child(cmd, TerminalSize::default()).unwrap();
        wait_for(&mut session, |s| s.model().contents().contains("PTY_READY"));
        session.send_key(TerminalKey::Control('c')).unwrap();
        wait_for(&mut session, |s| s.status().is_finished());
        assert!(matches!(session.status(), SessionStatus::Exited { code, signal } if *code != 0 || signal.is_some()),
            "Ctrl+C did not interrupt fixture: {:?}", session.status());
        assert!(!marker.exists(), "interrupt must not submit the fixture line");
        assert!(!session.model().contents().contains("PTY_PONG"));
    }

    #[test]
    fn reviewed_one_line_paste_enters_fixed_pty_but_never_submits_until_explicit_enter() {
        let _scenario = crate::pty_fixture_guard();
        let marker_dir = tempfile::tempdir().unwrap();
        let marker = marker_dir.path().join("submitted");
        let mut cmd = fixture_cmd();
        cmd.env("FE_PTY_FIXED_FIXTURE_MARKER", marker.as_os_str());
        let mut session = TerminalSession::start_child(cmd, TerminalSize::default()).unwrap();
        wait_for(&mut session, |s| s.model().contents().contains("PTY_READY"));
        let crate::PastePlan::Review(review) = session.model().plan_paste("PI\nNG").unwrap() else {
            panic!("multiline clipboard must produce explicit review");
        };
        session.paste_reviewed(&review, true).unwrap();
        wait_for(&mut session, |s| s.model().contents().contains("PING"));
        assert!(!marker.exists(), "reviewed paste must not send a final Enter");
        assert!(session.status().is_running());
        session.send_key(TerminalKey::Enter).unwrap();
        wait_for(&mut session, |s| s.status().is_finished());
        assert_eq!(std::fs::read(marker).unwrap(), b"submitted");
        assert!(session.model().contents().contains("PTY_PONG"));
    }

    #[test]
    fn terminal_tabs_route_input_and_stop_by_stable_id() {
        let _scenario = crate::pty_fixture_guard();
        use crate::TerminalTabs;
        let mut tabs = TerminalTabs::default();
        let size = TerminalSize::new(12, 70).unwrap();
        let fixture_dir = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let other_dir = std::fs::canonicalize("/").unwrap();
        let mut start = |dir: &Path| {
            let mut cmd = fixture_cmd();
            cmd.cwd(dir);
            tabs.open_with(dir, || TerminalSession::start_child(cmd, size)).unwrap()
        };
        let first = start(&fixture_dir);
        let second = start(&other_dir);
        assert_ne!(first, second);
        assert_eq!(tabs.active().unwrap().id(), second);
        assert_eq!(tabs.active().unwrap().directory(), other_dir);
        let wait = |tabs: &mut TerminalTabs, predicate: &dyn Fn(&TerminalTabs) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !predicate(tabs) {
                tabs.poll();
                assert!(Instant::now() < deadline, "PTY tab poll timed out");
                thread::sleep(Duration::from_millis(8));
            }
        };
        wait(&mut tabs, &|tabs| tabs.all().iter().all(|t| t.session().model().contents().contains("PTY_READY")));
        assert!(!tabs.dismiss_finished(first));
        // A stop prompt targeting the inactive shell must not kill either.
        assert!(!tabs.stop_selected(first));
        assert!(tabs.select(first));
        assert_eq!(tabs.active().unwrap().directory(), fixture_dir);
        tabs.active_session_mut().unwrap().send_text("PING").unwrap();
        tabs.active_session_mut().unwrap().send_key(TerminalKey::Enter).unwrap();
        // Hidden output is drained without focusing that tab.
        assert!(tabs.select(second));
        wait(&mut tabs, &|tabs| tabs.all()[0].session().status().is_finished());
        assert!(tabs.all()[0].session().model().contents().contains("PTY_PONG"));
        assert!(tabs.active().unwrap().session().status().is_running());
        assert!(!tabs.active().unwrap().session().model().contents().contains("PTY_PONG"));
        assert!(tabs.dismiss_finished(first));
        assert_eq!(tabs.active().unwrap().id(), second);
        assert!(!tabs.select(first));
        assert!(!tabs.stop_selected(first));
        assert!(tabs.stop_selected(second));
        wait(&mut tabs, &|tabs| tabs.live_count() == 0);
        assert!(matches!(tabs.active().unwrap().session().status(), SessionStatus::Closed { .. }));
        assert!(tabs.dismiss_finished(second));
        assert!(tabs.active().is_none());
    }

    #[test]
    fn exited_tabs_are_retained_bounded_and_choose_adjacent_on_dismiss() {
        let _scenario = crate::pty_fixture_guard();
        use crate::{TerminalTabs, MAX_TERMINAL_TABS};
        let mut tabs = TerminalTabs::default();
        let dir = Path::new("/tmp");
        let mut ids = Vec::new();
        for _ in 0..MAX_TERMINAL_TABS {
            let id = tabs.open_with(dir, || TerminalSession::start_child(fixture_cmd(), TerminalSize::default())).unwrap();
            ids.push(id);
            let session = tabs.active_session_mut().unwrap();
            wait_for(session, |s| s.model().contents().contains("PTY_READY"));
            session.close();
            wait_for(session, |s| s.status().is_finished());
        }
        assert_eq!(tabs.live_count(), 0);
        assert!(!tabs.has_room());
        assert_eq!(tabs.open_with(dir, || panic!("tab limit must precede any launch")), Err(Error::TabCapacity));
        tabs.select(ids[2]);
        assert!(tabs.dismiss_finished(ids[2]));
        assert_eq!(tabs.active().unwrap().id(), ids[3]);
        assert!(tabs.has_room());
        // A failed start preserves the selection and tab collection.
        assert_eq!(tabs.open_with(dir, || Err(Error::InvalidDirectory)), Err(Error::InvalidDirectory));
        assert_eq!(tabs.active().unwrap().id(), ids[3]);
        tabs.select(*ids.last().unwrap());
        assert!(tabs.dismiss_finished(*ids.last().unwrap()));
        assert_eq!(tabs.active().unwrap().id(), ids[ids.len()-2]);
    }

    #[test]
    fn close_does_not_submit_pending_text() {
        let _scenario = crate::pty_fixture_guard();
        // A marker proves that closing never submitted the line, even if output
        // would otherwise be discarded by closing before the PONG was rendered.
        let dir = std::env::temp_dir().join(format!(
            "fe-pty-fixture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let marker = dir.join("submitted");
        let mut cmd = fixture_cmd();
        cmd.env("FE_PTY_FIXED_FIXTURE_MARKER", &marker);
        let mut s = TerminalSession::start_child(cmd, TerminalSize::new(12, 60).unwrap()).unwrap();
        wait_for(&mut s, |s| s.model().contents().contains("PTY_READY"));
        s.send_text("PING").unwrap();
        wait_for(&mut s, |s| s.model().contents().contains("PING"));
        s.close();
        wait_for(&mut s, |s| s.status().is_finished());
        assert!(matches!(s.status(), SessionStatus::Closed { .. }));
        assert!(!s.model().contents().contains("PTY_PONG"));
        assert!(!marker.exists(), "stopping submitted an unconfirmed line");
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn workspace_trust_denial_does_not_prepare_or_start_process() {
        // Adapted from Code-OSS terminalInstance.test.ts trust denial case:
        // deny before even touching the supplied working directory.
        assert!(matches!(
            TerminalSession::start_user_shell(
                Path::new("/not-a-real-directory"),
                TerminalSize::default(),
                LaunchConsent::Denied
            ),
            Err(Error::Denied)
        ));
        assert!(matches!(
            TerminalSession::start_user_shell(
                Path::new("/not-a-real-directory"),
                TerminalSize::default(),
                LaunchConsent::Confirmed
            ),
            Err(Error::InvalidDirectory)
        ));
    }
    #[test]
    fn shell_profile_is_inert_until_explicit_launch() {
        let cmd = shell_command(Path::new("/tmp"), LaunchConsent::Confirmed).unwrap();
        assert_eq!(
            cmd.get_argv()
                .iter()
                .map(|v| v.to_str().unwrap())
                .collect::<Vec<_>>(),
            ["/bin/bash", "--noprofile", "--norc", "-i"]
        );
        for key in [
            "BASH_ENV",
            "ENV",
            "PROMPT_COMMAND",
            "ZDOTDIR",
            "SSH_AUTH_SOCK",
        ] {
            assert!(cmd.get_env(key).is_none());
        }
        assert_eq!(cmd.get_env("HISTFILE").unwrap(), "/dev/null");
        assert_eq!(cmd.get_env("INPUTRC").unwrap(), "/dev/null");
    }
}
