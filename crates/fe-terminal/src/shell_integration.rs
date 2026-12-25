//! Bounded inert subset of Code-OSS OSC 633 shell integration. This state
//! never evaluates command text, opens links, changes directories or grants
//! filesystem permissions. Terminal programs can spoof OSC: CWD is only a
//! reported hint, independently reviewed against a selected workspace.
use std::path::{Path, PathBuf};

/// Fixed Fe Code-owned Fish event hooks, used only by a separately approved
/// profile's explicit init-command. No user command text or environment
/// values are captured. No profile file is modified.
pub const FISH_HOOKS: &str = include_str!("shell_integration.fish");
// vte (vt100's no-std parser) can truncate OSC payloads at 1024
// bytes without a truncation flag. Stay strictly below that capacity;
// a truncated long pathname must never become an accepted shorter hint.
const MAX_PROPERTY_BYTES: usize = 1000;
const MAX_PATH_BYTES: usize = MAX_PROPERTY_BYTES - 4;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CommandPhase {
    #[default]
    AwaitingPrompt,
    Prompt,
    Running,
    Finished,
}
#[derive(Default, Debug)]
pub struct ShellIntegration {
    reported_cwd: Option<PathBuf>,
    phase: CommandPhase,
    last_exit: Option<i32>,
    completed: u64,
}
impl ShellIntegration {
    pub fn reported_cwd(&self) -> Option<&Path> { self.reported_cwd.as_deref() }
    pub fn phase(&self) -> CommandPhase { self.phase }
    pub fn last_exit(&self) -> Option<i32> { self.last_exit }
    pub fn completed_commands(&self) -> u64 { self.completed }
    /// Only called with typed OSC parameters from the terminal parser. Reject
    /// unknown commands, extra fields, and overlong/invalid path metadata.
    pub(crate) fn accept(&mut self, params: &[&[u8]]) {
        match params {
            [b"633", b"A" | b"B"] => self.phase = CommandPhase::Prompt,
            [b"633", b"C"] => { self.phase = CommandPhase::Running; self.last_exit = None; }
            [b"633", b"D"] => self.finished(None),
            [b"633", b"D", code] if !code.is_empty() && code.len() <= 3 && code.iter().all(u8::is_ascii_digit) => {
                if let Some(status) = std::str::from_utf8(code).ok().and_then(|s| s.parse::<i32>().ok()).filter(|n| *n <= 255) {
                    self.finished(Some(status));
                }
            }
            [b"633", b"P", property] if property.len() <= MAX_PROPERTY_BYTES => {
                if let Some(path) = property.strip_prefix(b"Cwd=").and_then(decode_cwd) {
                    self.reported_cwd = Some(path);
                }
            }
            _ => {}
        }
    }
    fn finished(&mut self, status: Option<i32>) {
        // An unsolicited finish marker is not a counted command unless a
        // command start was reported in this same explicit session.
        if self.phase == CommandPhase::Running {
            self.completed = self.completed.saturating_add(1);
            self.last_exit = status;
            self.phase = CommandPhase::Finished;
        }
    }
}
fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
/// Code-OSS deserializeVSCodeOscMessage escapes backslash and semicolon
/// with '\\' and '\xNN'. Decode only bounded UTF-8 local path metadata.
fn decode_cwd(chars: &[u8]) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(chars.len().min(MAX_PATH_BYTES));
    let mut i = 0;
    while i < chars.len() {
        let byte = chars[i]; i += 1;
        if byte == b';' { return None; }
        if byte == b'\\' {
            match chars.get(i)? {
                b'\\' => { bytes.push(b'\\'); i += 1; }
                b'x' | b'X' => {
                    let hi = hex(*chars.get(i + 1)?)?;
                    let lo = hex(*chars.get(i + 2)?)?;
                    bytes.push((hi << 4) | lo); i += 3;
                }
                _ => return None,
            }
        } else { bytes.push(byte); }
        if bytes.len() > MAX_PATH_BYTES { return None; }
    }
    let value = String::from_utf8(bytes).ok()?;
    if value.chars().any(|c| c.is_control() || matches!(c, '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')) { return None; }
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}
