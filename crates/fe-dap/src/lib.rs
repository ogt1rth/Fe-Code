//! Bounded DAP protocol and selected-session model. Derived from the MIT
//! Code-OSS DebugProtocol/AbstractDebugAdapter/DebugSession contracts
//! (Copyright (c) Microsoft Corporation, docs/parity/CODE-OSS-LICENSE.txt).
//! Independent protocol model and opt-in native macOS/Linux adapter stdio.
//! A separately approved common-native target launch is delegated to the
//! trusted adapter. No attach, evaluation, source opening, shell commands,
//! or adapter autostart from project configuration.
#![forbid(unsafe_code)]
mod protocol;
mod session;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod transport;
mod trust;
mod target;
pub use target::{ApprovedTarget, TargetSelection};

pub use protocol::{
    read_message, write_message, Error as WireError, Message, MAX_BODY, MAX_HEADER,
};
pub use session::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use transport::*;
pub use trust::{AdapterSelection, ApprovedAdapter, TrustError};
