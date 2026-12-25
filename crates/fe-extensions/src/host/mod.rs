//! Explicit local CommonJS runtime boundary. The workbench never starts a
//! host merely because an extension/workspace was inspected. A separate
//! approved executable and immutable approved entry snapshot are required.
//! Process separation is not an OS security sandbox.
//!
//! Port intent: pinned Code-OSS extHostExtensionService.ts, extHostCommands.ts
//! and extHost.api.impl.ts (Microsoft MIT, crate LICENSE-CODE-OSS.txt).
mod protocol;
mod state;
mod approval;
mod runtime;
/// Pure, opt-in RSCode wire compatibility fixtures; never launches a host.
pub mod rscode_bridge;
pub use runtime::HostSession;
pub use approval::{ApprovedRuntime,ReviewSummary,RuntimeReview};
pub use state::{Completion,Stage};
use std::{fmt, io, sync::{Arc, atomic::{AtomicBool, Ordering}}};

pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const MAX_ENTRY_BYTES: usize = 128 * 1024;
pub const MAX_COMMANDS: usize = 64;
pub const MAX_MESSAGES: usize = 32;
pub const MAX_MESSAGE_BYTES: usize = 4096;
pub const MAX_COMMAND_ID_BYTES: usize = 160;
pub const MAX_COMMAND_TITLE_BYTES: usize = 256;
pub const PROTOCOL_VERSION: u64 = 1;

#[derive(Debug)]
pub enum HostError {
    Io(io::Error),
    Protocol(&'static str),
    WrongState,
    NotApproved,
    TimedOut,
    Canceled,
    Remote(String),
}
impl fmt::Display for HostError {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        match self {
            Self::Io(e)=>write!(f,"Extension host I/O: {e}"),
            Self::Protocol(e)=>write!(f,"Extension host protocol: {e}"),
            Self::WrongState=>f.write_str("Extension host operation is not valid in this state"),
            Self::NotApproved=>f.write_str("Explicit extension/runtime approval is required"),
            Self::TimedOut=>f.write_str("Extension host request timed out"),
            Self::Canceled=>f.write_str("Extension host operation canceled"),
            Self::Remote(e)=>write!(f,"Extension failed: {e}"),
        }
    }
}
impl std::error::Error for HostError {}
impl From<io::Error> for HostError { fn from(value:io::Error)->Self{Self::Io(value)} }

/// One-way cancellation capability for one review/host generation. A UI
/// may revoke a pending review, activation or command from another thread;
/// a canceled token is never reset or reused for a new session.
#[derive(Clone,Debug,Default)]
pub struct HostCancel(Arc<AtomicBool>);
impl HostCancel {
    pub fn cancel(&self){self.0.store(true,Ordering::Release);}
    pub fn is_canceled(&self)->bool{self.0.load(Ordering::Acquire)}
    pub(super) fn check(&self)->Result<(),HostError>{
        if self.is_canceled(){Err(HostError::Canceled)}else{Ok(())}
    }
}

/// Literal, inert command declaration from the reviewed package. Runtime
/// registration is constrained to this exact set and native IDs are reserved.
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct HostCommand {
    pub id: String,
    pub title: String,
}

fn valid_command_id(id:&str)->bool {
    !id.is_empty() && id.len()<=MAX_COMMAND_ID_BYTES &&
        id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
/// Preserve ordinary RTL language text, but refuse invisible directional
/// formatting characters that can reorder a command's workbench attribution.
fn bounded_text(value:&str,max:usize)->bool {
    value.len()<=max && !value.chars().any(|c|
        (c.is_control() && c!='\n' && c!='\t') ||
        matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{206f}'))
}
