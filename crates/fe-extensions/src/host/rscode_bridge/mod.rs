//! RSCode-derived fixture transport, deliberately separate from CommonJS.
//! No process, socket, RPC, actual extension, workspace, file or network I/O.
//! Apache 2.0 RSCode dafea1fcdf7d and Code-OSS MIT: see crate notices.
#![forbid(unsafe_code)]

mod frame;
mod handshake;
mod transport;

pub use frame::{FrameError, MAX_READ_CHUNK};
pub use handshake::{
    Approved, Capability, Error as HandshakeError, Review, Selection,
    REFERENCE_HOST_VERSION, REFERENCE_REVISION, STAGE_TIMEOUT, TERMINATE_TIMEOUT,
};
pub use transport::{
    BridgeError, Delivery, FixtureTransport, Snapshot, TransportState,
    MAX_QUEUED_BYTES, MAX_QUEUED_FRAMES,
};
