//! PersistentProtocol framing adapted from Apache-2.0 RSCode dafea1fcdf7d,
//! native/crates/exthost/src/frame.rs (Copyright Artur Rok); upstream
//! Code-OSS ipc.net.ts, Microsoft MIT. See LICENSE-RSCODE.txt,
//! NOTICE-RSCODE.txt, LICENSE-CODE-OSS.txt.
//!
//! Fe changes: checked outgoing length, bounded incremental reader, strict
//! local stream poisoning rather than upstream resynchronization/replay.
//! No transport or I/O. All multibyte fields are unsigned big-endian.

use std::fmt;

pub const HEADER_LENGTH: usize = 13;
pub const MAX_PAYLOAD: usize = 1024 * 1024;
pub const MAX_READ_CHUNK: usize = 64 * 1024;
pub const MAX_FRAMES_PER_PUSH: usize = 256;
pub const MAX_ENCODED_BATCH: usize =
    MAX_PAYLOAD + MAX_READ_CHUNK + HEADER_LENGTH * MAX_FRAMES_PER_PUSH;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameType {
    None = 0,
    Regular = 1,
    Control = 2,
    Ack = 3,
    Disconnect = 5,
    ReplayRequest = 6,
    Pause = 7,
    Resume = 8,
    KeepAlive = 9,
}

impl FrameType {
    pub fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::Regular,
            2 => Self::Control,
            3 => Self::Ack,
            5 => Self::Disconnect,
            6 => Self::ReplayRequest,
            7 => Self::Pause,
            8 => Self::Resume,
            9 => Self::KeepAlive,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: FrameType,
    pub id: u32,
    pub ack: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    UnknownType(u8),
    PayloadLimit,
    InputChunkLimit,
    FrameCountLimit,
    OutputBatchLimit,
    AllocationFailed,
    Truncated,
    Closed,
    Poisoned,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Extension host frame: {self:?}")
    }
}
impl std::error::Error for FrameError {}

/// Encode exactly one bounded frame. An error leaves the output length and
/// contents unchanged: never emit a partially validated wire header.
pub fn encode_frame(frame: &Frame, out: &mut Vec<u8>) -> Result<(), FrameError> {
    if frame.data.len() > MAX_PAYLOAD {
        return Err(FrameError::PayloadLimit);
    }
    let length = u32::try_from(frame.data.len()).map_err(|_| FrameError::PayloadLimit)?;
    let frame_len = HEADER_LENGTH
        .checked_add(frame.data.len())
        .ok_or(FrameError::PayloadLimit)?;
    if out.len().checked_add(frame_len).is_none_or(|n| n > MAX_ENCODED_BATCH) {
        return Err(FrameError::OutputBatchLimit);
    }
    out.try_reserve_exact(frame_len).map_err(|_| FrameError::AllocationFailed)?;
    out.push(frame.kind as u8);
    out.extend_from_slice(&frame.id.to_be_bytes());
    out.extend_from_slice(&frame.ack.to_be_bytes());
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&frame.data);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReaderState { Open, Closed, Poisoned }

#[derive(Debug, Clone, Copy)]
struct Header { kind: FrameType, id: u32, ack: u32, length: usize }

/// Consume a bounded read chunk and return complete frames. At most one
/// incomplete header/body remains between calls. Every byte is copied once
/// into its destination; no front-drain rescans, repeated unbounded growing
/// buffer or guessed resynchronization. A malformed chunk is atomic (no
/// completed prefix returned) and permanently poisons this reader.
#[derive(Debug)]
pub struct FrameReader {
    state: ReaderState,
    header: [u8; HEADER_LENGTH],
    header_used: usize,
    parsed: Option<Header>,
    body: Vec<u8>,
}

impl Default for FrameReader {
    fn default() -> Self {
        Self { state: ReaderState::Open, header: [0; HEADER_LENGTH],
            header_used: 0, parsed: None, body: Vec::new() }
    }
}

impl FrameReader {
    pub fn is_closed(&self) -> bool { self.state == ReaderState::Closed }
    pub fn is_poisoned(&self) -> bool { self.state == ReaderState::Poisoned }
    pub fn buffered_bytes(&self) -> usize { self.header_used + self.body.len() }

    fn require_open(&self) -> Result<(), FrameError> {
        match self.state {
            ReaderState::Open => Ok(()),
            ReaderState::Closed => Err(FrameError::Closed),
            ReaderState::Poisoned => Err(FrameError::Poisoned),
        }
    }
    fn discard(&mut self, state: ReaderState) {
        self.state = state;
        self.header.fill(0);
        self.header_used = 0;
        self.parsed = None;
        self.body = Vec::new();
    }
    fn parse_header(&self) -> Result<Header, FrameError> {
        let kind = FrameType::from_u8(self.header[0])
            .ok_or(FrameError::UnknownType(self.header[0]))?;
        // Fixed-width indices of our own 13-byte array.
        let id = u32::from_be_bytes(self.header[1..5].try_into().expect("4 bytes"));
        let ack = u32::from_be_bytes(self.header[5..9].try_into().expect("4 bytes"));
        let wire_length = u32::from_be_bytes(self.header[9..13].try_into().expect("4 bytes"));
        let length = usize::try_from(wire_length).map_err(|_| FrameError::PayloadLimit)?;
        if length > MAX_PAYLOAD {
            return Err(FrameError::PayloadLimit);
        }
        Ok(Header { kind, id, ack, length })
    }
    fn push_inner(&mut self, mut chunk: &[u8]) -> Result<Vec<Frame>, FrameError> {
        if chunk.len() > MAX_READ_CHUNK {
            return Err(FrameError::InputChunkLimit);
        }
        let mut out = Vec::new();
        while !chunk.is_empty() {
            if self.parsed.is_none() {
                let take = chunk.len().min(HEADER_LENGTH - self.header_used);
                self.header[self.header_used..self.header_used + take].copy_from_slice(&chunk[..take]);
                self.header_used += take;
                chunk = &chunk[take..];
                if self.header_used != HEADER_LENGTH {
                    break;
                }
                // Reject unknown types and excessive declared lengths before
                // any body allocation. A zero-length frame completes now.
                let parsed = self.parse_header()?;
                self.body.try_reserve_exact(parsed.length).map_err(|_| FrameError::AllocationFailed)?;
                self.parsed = Some(parsed);
            }

            let parsed = self.parsed.expect("complete header");
            let take = chunk.len().min(parsed.length - self.body.len());
            self.body.extend_from_slice(&chunk[..take]);
            chunk = &chunk[take..];
            if self.body.len() != parsed.length {
                break;
            }
            if out.len() >= MAX_FRAMES_PER_PUSH {
                return Err(FrameError::FrameCountLimit);
            }
            out.try_reserve(1).map_err(|_| FrameError::AllocationFailed)?;
            out.push(Frame { kind: parsed.kind, id: parsed.id, ack: parsed.ack,
                data: std::mem::take(&mut self.body) });
            self.parsed = None;
            self.header_used = 0;
        }
        Ok(out)
    }
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Frame>, FrameError> {
        self.require_open()?;
        match self.push_inner(chunk) {
            Ok(frames) => Ok(frames),
            Err(error) => { self.discard(ReaderState::Poisoned); Err(error) }
        }
    }
    /// Called on exact transport EOF. A partial frame is a fault, never a
    /// valid close. There is no reopening or cross-generation state reuse.
    pub fn finish(&mut self) -> Result<(), FrameError> {
        self.require_open()?;
        if self.header_used != 0 || self.parsed.is_some() {
            self.discard(ReaderState::Poisoned);
            Err(FrameError::Truncated)
        } else {
            self.discard(ReaderState::Closed);
            Ok(())
        }
    }
    /// Explicit owner cancellation discards buffered data without interpreting
    /// another byte. A poisoned stream remains poisoned.
    pub fn cancel(&mut self) {
        if self.state == ReaderState::Open { self.discard(ReaderState::Closed); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(kind: FrameType, id: u32, ack: u32, data: &[u8]) -> Frame {
        Frame { kind, id, ack, data: data.to_vec() }
    }
    #[test]
    fn exact_wire_bytes_and_all_split_boundaries() {
        let f = frame(FrameType::Regular, 0x0102_0304, 0x0506_0708, b"hello");
        let mut bytes = vec![];
        encode_frame(&f, &mut bytes).unwrap();
        assert_eq!(&bytes[..HEADER_LENGTH], &[1, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 5]);
        let keep = frame(FrameType::KeepAlive, 0, 0, b"");
        encode_frame(&keep, &mut bytes).unwrap();
        for split in 0..=bytes.len() {
            let mut reader = FrameReader::default();
            let mut decoded = reader.push(&bytes[..split]).unwrap();
            decoded.extend(reader.push(&bytes[split..]).unwrap());
            assert_eq!(decoded, vec![f.clone(), keep.clone()]);
            assert_eq!(reader.buffered_bytes(), 0);
            reader.finish().unwrap();
            assert!(reader.is_closed());
            assert_eq!(reader.push(b""), Err(FrameError::Closed));
        }
    }
    #[test]
    fn bytewise_and_maximum_payload_fragmentation() {
        let f = Frame { kind: FrameType::Regular, id: 1, ack: 0, data: vec![0x7f; MAX_PAYLOAD] };
        let mut bytes = vec![];
        encode_frame(&f, &mut bytes).unwrap();
        let mut reader = FrameReader::default();
        for b in &bytes[..HEADER_LENGTH] {
            assert!(reader.push(&[*b]).unwrap().is_empty());
        }
        let mut decoded = Vec::new();
        for chunk in bytes[HEADER_LENGTH..].chunks(MAX_READ_CHUNK - 7) {
            decoded.extend(reader.push(chunk).unwrap());
            assert!(reader.buffered_bytes() <= HEADER_LENGTH + MAX_PAYLOAD);
        }
        assert_eq!(decoded, vec![f]);
        assert_eq!(reader.buffered_bytes(), 0);
    }
    #[test]
    fn known_type_values_and_unknown_type_poison_no_resync() {
        for kind in [FrameType::None,FrameType::Regular,FrameType::Control,FrameType::Ack,
            FrameType::Disconnect,FrameType::ReplayRequest,FrameType::Pause,FrameType::Resume,FrameType::KeepAlive] {
            assert_eq!(FrameType::from_u8(kind as u8),Some(kind));
        }
        let good = frame(FrameType::Regular,1,0,b"ok");
        let mut bytes = vec![];
        encode_frame(&good, &mut bytes).unwrap();
        bytes.extend_from_slice(&[4,0,0,0,0,0,0,0,0,0xff,0xff,0xff,0xff]);
        encode_frame(&good, &mut bytes).unwrap();
        let mut reader = FrameReader::default();
        assert_eq!(reader.push(&bytes),Err(FrameError::UnknownType(4)));
        assert!(reader.is_poisoned() && reader.buffered_bytes()==0);
        assert_eq!(reader.push(&bytes),Err(FrameError::Poisoned));
        reader.cancel();
        assert!(reader.is_poisoned());
    }
    #[test]
    fn declared_oversize_and_unbounded_chunk_refused_before_body() {
        let mut reader = FrameReader::default();
        assert_eq!(reader.push(&[1,0,0,0,1,0,0,0,0,0xff,0xff,0xff,0xff]), Err(FrameError::PayloadLimit));
        assert_eq!(reader.buffered_bytes(),0);
        let mut other = FrameReader::default();
        assert_eq!(other.push(&vec![0;MAX_READ_CHUNK+1]),Err(FrameError::InputChunkLimit));
    }
    #[test]
    fn excessive_empty_frames_and_truncated_eof_fail_closed() {
        let f = frame(FrameType::Ack,0,0,b"");
        let mut bytes = Vec::new();
        for _ in 0..=MAX_FRAMES_PER_PUSH { encode_frame(&f,&mut bytes).unwrap(); }
        let mut reader = FrameReader::default();
        assert_eq!(reader.push(&bytes),Err(FrameError::FrameCountLimit));
        let mut bytes = Vec::new();
        encode_frame(&frame(FrameType::Regular,1,0,b"test"),&mut bytes).unwrap();
        for split in 1..bytes.len() {
            let mut reader = FrameReader::default();
            assert!(reader.push(&bytes[..split]).unwrap().is_empty());
            assert_eq!(reader.finish(),Err(FrameError::Truncated));
            assert!(reader.is_poisoned());
        }
        let mut reader = FrameReader::default();
        reader.push(&bytes[..2]).unwrap();
        reader.cancel();
        assert!(reader.is_closed() && reader.buffered_bytes()==0);
    }
    #[test]
    fn encoding_limits_leave_previous_bytes_untouched() {
        let mut out = b"prior".to_vec();
        let invalid = Frame { kind:FrameType::Regular,id:1,ack:0,data:vec![0;MAX_PAYLOAD+1] };
        assert_eq!(encode_frame(&invalid,&mut out),Err(FrameError::PayloadLimit));
        assert_eq!(out,b"prior");
        let mut full = vec![42;MAX_ENCODED_BATCH-HEADER_LENGTH+1];
        let before = full.clone();
        assert_eq!(encode_frame(&frame(FrameType::Ack,0,0,b""),&mut full),Err(FrameError::OutputBatchLimit));
        assert_eq!(full,before);
    }
}
