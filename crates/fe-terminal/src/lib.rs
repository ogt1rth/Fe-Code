//! In-memory terminal screen plus optional explicitly user-started Unix PTY.
//! A terminal model is inert; neither creating one nor opening a workspace
//! starts a process. Only the trusted user launch entry point can start a shell.
#![deny(unsafe_op_in_unsafe_fn)]
use std::{fmt, num::NonZeroU16};

mod groups;
pub use groups::{TerminalGroup, TerminalGroupId, MAX_GROUP_PANES};
mod tabs;
mod profile;
mod protocol;
mod shell_integration;
pub use shell_integration::{CommandPhase, ShellIntegration};
pub use profile::{ProfileSource, ShellKind, ShellLaunch, ShellMode, ShellProfile, ShellProfiles};
mod task;
pub use task::{StartedTask, TaskCatalog, TaskEntry, TaskPlan, TaskRepeat};
pub use tabs::{TerminalId, TerminalTab, TerminalTabs, MAX_TERMINAL_TABS};

#[cfg(unix)]
mod session;
#[cfg(unix)]
pub use session::TerminalSession;
#[cfg(not(unix))]
mod unsupported;
#[cfg(not(unix))]
pub use unsupported::TerminalSession;

mod input;
pub use input::{KeyModifiers, PastePlan, PasteReview, SpecialKey};
mod mouse;
pub use mouse::{MouseAction, MouseButton, MouseEvent, MouseProtocolEncoding, MouseProtocolMode};
mod selection;
pub use selection::{CellBoundary, TextSelection};
mod history;
pub use history::{HistoryRow, HistorySnapshot};

pub const MAX_ROWS: u16 = 120;
pub const MAX_COLS: u16 = 240;
pub const SCROLLBACK_ROWS: usize = 512;
pub const MAX_INPUT_BYTES: usize = 8 * 1024;
const MAX_MODEL_FEED_BYTES: usize = 256 * 1024;
// Parallel cargo tests exercise many independent owned PTYs. Serialize
// fixture *scenarios*, never individual sessions, so multi-tab scenarios
// still use the real unchanged process-wide production capacity.
#[cfg(test)]
pub(crate) fn pty_fixture_guard() -> std::sync::MutexGuard<'static,()> {
    static SCENARIO: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SCENARIO.lock().unwrap_or_else(|poison| poison.into_inner())
}


#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidSize,
    Denied,
    Unsupported,
    InvalidDirectory,
    InvalidInput,
    /// Nonblocking PTY input queue is full.
    Busy,
    /// The process-wide child permit budget has been exhausted.
    SessionCapacity,
    /// The collection retains too many terminal tabs or has no fresh ID.
    TabCapacity,
    /// The selected group cannot accept the requested split.
    SplitUnavailable,
    Closed,
    System(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSize => f.write_str("terminal dimensions are outside supported limits"),
            Self::Denied => f.write_str("terminal launch was not explicitly approved"),
            Self::Unsupported => f.write_str("local PTY unavailable on this platform"),
            Self::InvalidDirectory => f.write_str("expected an existing directory"),
            Self::InvalidInput => f.write_str("unsupported or oversized terminal input"),
            Self::Busy => f.write_str("terminal input queue is full; retry when ready"),
            Self::SessionCapacity => write!(f, "terminal session limit reached ({MAX_TERMINAL_TABS} active or starting); retry after a terminal finishes"),
            Self::TabCapacity => write!(f, "terminal tab limit reached ({MAX_TERMINAL_TABS} retained tabs); dismiss a finished terminal first"),
            Self::SplitUnavailable => f.write_str("terminal split unavailable; select a terminal with space for another pane"),
            Self::Closed => f.write_str("terminal input session is closed"),
            Self::System(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchConsent {
    Confirmed,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStatus {
    Running,
    Draining,
    Closing,
    Exited { code: u32, signal: Option<String> },
    Closed { code: u32, signal: Option<String> },
    Failed(String),
}
impl SessionStatus {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }
    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            Self::Exited { .. } | Self::Closed { .. } | Self::Failed(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSize {
    rows: NonZeroU16,
    cols: NonZeroU16,
}
impl Default for TerminalSize {
    fn default() -> Self {
        Self::new(24, 80).expect("valid default")
    }
}
impl TerminalSize {
    pub fn new(rows: u16, cols: u16) -> Result<Self, Error> {
        if rows > MAX_ROWS || cols > MAX_COLS {
            return Err(Error::InvalidSize);
        }
        Ok(Self {
            rows: NonZeroU16::new(rows).ok_or(Error::InvalidSize)?,
            cols: NonZeroU16::new(cols).ok_or(Error::InvalidSize)?,
        })
    }
    pub fn rows(self) -> u16 {
        self.rows.get()
    }
    pub fn cols(self) -> u16 {
        self.cols.get()
    }
}

pub use vt100::{Color, CursorStyle};
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub foreground: Color,
    pub background: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub wide: bool,
    pub continuation: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewport {
    pub rows: u16,
    pub cols: u16,
    pub cells: Vec<Cell>,
    /// Cursor is hidden while viewing scrollback, when the child requests it,
    /// or if the emulator reports a cursor outside the visible grid.
    pub cursor: Option<(u16, u16)>,
    /// Application-requested DECSCUSR style, or the workbench default.
    pub cursor_style: CursorStyle,
    pub scrollback_offset: usize,
    pub scrollback_len: usize,
    pub alternate_screen: bool,
    pub generation: u64,
    /// True if the visible physical row soft-wraps into the next row.
    pub wrapped_rows: Vec<bool>,
}
impl Viewport {
    pub fn row(&self, index: u16) -> Option<&[Cell]> {
        if index >= self.rows {
            return None;
        }
        let start = index as usize * self.cols as usize;
        self.cells.get(start..start + self.cols as usize)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKey {
    Character(char),
    Control(char),
    Alt(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    CtrlUp,
    CtrlDown,
    CtrlLeft,
    CtrlRight,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    F(u8),
    Modified(SpecialKey, KeyModifiers),
}
pub struct TerminalModel {
    // Typed callbacks permit only bounded terminal replies and opt-in inert
    // shell metadata. OS clipboard/window/title/bell requests remain inert.
    parser: vt100::Parser<protocol::Protocol>,
    size: TerminalSize,
    generation: u64,
}
impl Default for TerminalModel {
    fn default() -> Self {
        Self::new(TerminalSize::default())
    }
}
impl TerminalModel {
    pub fn new(size: TerminalSize) -> Self {
        Self {
            parser: vt100::Parser::new_with_callbacks(size.rows, size.cols, SCROLLBACK_ROWS, protocol::Protocol::default()),
            size,
            generation: 0,
        }
    }
    pub fn size(&self) -> TerminalSize {
        self.size
    }
    /// Process one bounded incoming chunk, preserving parser state across
    /// arbitrary UTF-8 and control-sequence packet boundaries.
    pub fn process(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > MAX_MODEL_FEED_BYTES {
            return Err(Error::InvalidInput);
        }
        self.parser.process(bytes);
        if !bytes.is_empty() { self.generation = self.generation.wrapping_add(1); }
        Ok(())
    }
    pub(crate) fn take_replies(&mut self) -> Vec<u8> { self.parser.callbacks_mut().take_replies() }
    pub(crate) fn restore_replies(&mut self, bytes: Vec<u8>) { self.parser.callbacks_mut().restore_replies(bytes); }
    pub(crate) fn enable_integration(&mut self) { self.parser.callbacks_mut().integration = Some(ShellIntegration::default()); }
    pub fn integration(&self) -> Option<&ShellIntegration> { self.parser.callbacks().integration.as_ref() }
    pub fn resize(&mut self, size: TerminalSize) {
        if size != self.size {
            self.parser.set_size(size.rows, size.cols);
            self.size = size;
            self.generation = self.generation.wrapping_add(1);
        }
    }
    pub fn contents(&self) -> String {
        self.parser.screen().contents()
    }
    pub fn scrollback_len(&self) -> usize {
        self.parser.screen().scrollback_len()
    }
    pub fn scrollback_offset(&self) -> usize {
        self.parser.screen().scrollback()
    }
    pub fn set_scrollback(&mut self, offset: usize) {
        let before = self.scrollback_offset();
        self.parser.screen_mut().set_scrollback(offset);
        if self.scrollback_offset() != before { self.generation = self.generation.wrapping_add(1); }
    }
    pub fn application_cursor(&self) -> bool {
        self.parser.screen().application_cursor()
    }
    pub fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }
    pub fn viewport(&self) -> Viewport {
        let screen = self.parser.screen();
        let rows = self.size.rows();
        let cols = self.size.cols();
        let mut cells = Vec::with_capacity(rows as usize * cols as usize);
        for row in 0..rows {
            for col in 0..cols {
                cells.push(
                    screen
                        .cell(row, col)
                        .map_or_else(Cell::default, |cell| Cell {
                            text: cell.contents().to_owned(),
                            foreground: cell.fgcolor(),
                            background: cell.bgcolor(),
                            bold: cell.bold(),
                            dim: cell.dim(),
                            italic: cell.italic(),
                            underline: cell.underline(),
                            inverse: cell.inverse(),
                            wide: cell.is_wide(),
                            continuation: cell.is_wide_continuation(),
                        }),
                );
            }
        }
        let cursor = screen.cursor_position();
        Viewport {
            rows,
            cols,
            cells,
            cursor: (!screen.hide_cursor()
                && screen.scrollback() == 0
                && cursor.0 < rows
                && cursor.1 < cols)
                .then_some(cursor),
            cursor_style: screen.cursor_style(),
            scrollback_offset: screen.scrollback(),
            scrollback_len: screen.scrollback_len(),
            alternate_screen: screen.alternate_screen(),
            generation: self.generation,
            wrapped_rows: (0..rows).map(|row| screen.row_wrapped(row)).collect(),
        }
    }
    /// Input bytes from a single explicit keyboard event, not a program/script.
    pub fn key_bytes(&self, key: TerminalKey) -> Result<Vec<u8>, Error> {
        use TerminalKey::*;
        let app = self.application_cursor();
        let bytes: &[u8] = match key {
            Character(c) | Alt(c) => {
                if c.is_control() {
                    return Err(Error::InvalidInput);
                }
                let mut encoded = [0; 4];
                let s = c.encode_utf8(&mut encoded);
                let mut out = Vec::with_capacity(s.len() + 1);
                if matches!(key, Alt(_)) {
                    out.push(0x1b);
                }
                out.extend_from_slice(s.as_bytes());
                return Ok(out);
            }
            Control(c) => return Ok(vec![input::control_byte(c)?]),
            Modified(key, modifiers) => return input::modified_bytes(key, modifiers, app),
            Enter => b"\r",
            Tab => b"\t",
            Backspace => b"\x7f",
            Escape => b"\x1b",
            Up if app => b"\x1bOA",
            Down if app => b"\x1bOB",
            Right if app => b"\x1bOC",
            Left if app => b"\x1bOD",
            Home if app => b"\x1bOH",
            End if app => b"\x1bOF",
            Up => b"\x1b[A",
            Down => b"\x1b[B",
            Right => b"\x1b[C",
            Left => b"\x1b[D",
            CtrlUp => b"\x1b[1;5A",
            CtrlDown => b"\x1b[1;5B",
            CtrlRight => b"\x1b[1;5C",
            CtrlLeft => b"\x1b[1;5D",
            Home => b"\x1b[H",
            End => b"\x1b[F",
            Insert => b"\x1b[2~",
            Delete => b"\x1b[3~",
            PageUp => b"\x1b[5~",
            PageDown => b"\x1b[6~",
            F(1) => b"\x1bOP",
            F(2) => b"\x1bOQ",
            F(3) => b"\x1bOR",
            F(4) => b"\x1bOS",
            F(5) => b"\x1b[15~",
            F(6) => b"\x1b[17~",
            F(7) => b"\x1b[18~",
            F(8) => b"\x1b[19~",
            F(9) => b"\x1b[20~",
            F(10) => b"\x1b[21~",
            F(11) => b"\x1b[23~",
            F(12) => b"\x1b[24~",
            F(_) => return Err(Error::InvalidInput),
        };
        Ok(bytes.to_vec())
    }
    /// This pilot deliberately refuses embedded controls and newlines in pasted
    /// text. The user can explicitly press Enter; no implicit submission.
    pub fn text_bytes(&self, text: &str, paste: bool) -> Result<Vec<u8>, Error> {
        if text.len() > MAX_INPUT_BYTES - 12 || text.chars().any(char::is_control) {
            return Err(Error::InvalidInput);
        }
        if text.is_empty() {
            return Ok(vec![]);
        }
        if paste && self.bracketed_paste() {
            let mut bytes = Vec::with_capacity(text.len() + 12);
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend_from_slice(text.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
            Ok(bytes)
        } else {
            Ok(text.as_bytes().to_vec())
        }
    }
}
