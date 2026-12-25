//! Exclusive owner of one in-memory handshake fixture. A future process
//! supervisor must provide truthful writes, deadlines and separate OS
//! cleanup. This type can't connect, launch, or activate anything.
//! Fe Code's original bounded in-memory owner over the RSCode-derived fixture
//! protocol (Artur Rok, dafea1fcdf7d9282d90fbd74d361bcbfd6827402,
//! native/crates/exthost/src/{frame,session}.rs). Apache-2.0 and upstream
//! Code-OSS MIT: see crate LICENSE-RSCODE.txt, NOTICE-RSCODE.txt,
//! LICENSE-CODE-OSS.txt. Fe changes: single bounded queue, explicit receipt
//! and write acknowledgements, no sockets, subprocesses or RPC execution.
use super::{
    frame::{encode_frame, Frame, FrameReader, FrameType},
    handshake::{Approved, Handshake, Observation, Phase},
    FrameError, HandshakeError,
};
use std::{collections::VecDeque, fmt, time::Instant};

pub const MAX_QUEUED_FRAMES: usize = 4;
pub const MAX_QUEUED_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeError {
    Frame(FrameError),
    Handshake(HandshakeError),
    QueueLimit,
    AllocationFailed,
    AckBeforeWrite,
    InvalidWriteProgress,
    TrailingAfterDisconnect,
    Terminal,
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RSCode transport fixture: {self:?}")
    }
}
impl std::error::Error for BridgeError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportState {
    AwaitReady,
    AwaitInitialized,
    Initialized,
    Terminating,
    /// Protocol-level close only. Requested means a local explicit terminate
    /// request was issued, not that it was delivered or a process was reaped.
    Closed { requested: bool },
    Canceled,
    Faulted(BridgeError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Applied,
    IgnoredGeneration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub generation: u64,
    pub state: TransportState,
    pub received_id: u32,
    pub generated_id: u32,
    pub written_id: u32,
    pub peer_ack: u32,
    pub unacknowledged: u32,
    pub queued_frames: usize,
    pub pending_bytes: usize,
    pub buffered_input: usize,
}

struct Queued {
    wire: Vec<u8>,
    offset: usize,
    regular_id: Option<u32>,
}

/// One approved, bounded *fixture* wire generation. No raw outgoing framing,
/// configurable init JSON, application RPC, external I/O or reconnection is
/// exposed. The only accepted Regular messages are the pinned handshake.
/// All matching-generation framing or protocol faults discard the entire
/// pending queue, including any output generated earlier in that same chunk.
/// Never advertise Initialized as API support or actual host execution.
pub struct FixtureTransport {
    reader: FrameReader,
    handshake: Handshake,
    state: TransportState,
    queue: VecDeque<Queued>,
    queued_bytes: usize,
    pending_bytes: usize,
    written_id: u32,
}

impl FixtureTransport {
    pub fn new(approval: Approved, now: Instant) -> Result<Self, BridgeError> {
        Ok(Self {
            reader: FrameReader::default(),
            handshake: Handshake::new(approval, now).map_err(BridgeError::Handshake)?,
            state: TransportState::AwaitReady,
            queue: VecDeque::new(),
            queued_bytes: 0,
            pending_bytes: 0,
            written_id: 0,
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            generation: self.handshake.generation(),
            state: self.state,
            received_id: self.handshake.received_id(),
            generated_id: self.handshake.sent_id(),
            written_id: self.written_id,
            peer_ack: self.handshake.peer_ack(),
            unacknowledged: self.handshake.unacknowledged(),
            queued_frames: self.queue.len(),
            pending_bytes: self.pending_bytes,
            buffered_input: self.reader.buffered_bytes(),
        }
    }

    fn current(&self, generation: u64) -> bool {
        generation == self.handshake.generation()
    }

    fn ensure_active(&self) -> Result<(), BridgeError> {
        match self.state {
            TransportState::Faulted(error) => Err(error),
            TransportState::Closed { .. } | TransportState::Canceled => Err(BridgeError::Terminal),
            _ => Ok(()),
        }
    }

    fn clear_queue(&mut self) {
        self.queue = VecDeque::new();
        self.queued_bytes = 0;
        self.pending_bytes = 0;
    }

    fn fault<T>(&mut self, error: BridgeError) -> Result<T, BridgeError> {
        self.reader.cancel();
        self.handshake.cancel(self.handshake.generation());
        self.clear_queue();
        self.state = TransportState::Faulted(error);
        Err(error)
    }

    fn advance_clock(&mut self, now: Instant) -> Result<(), BridgeError> {
        self.ensure_active()?;
        let result = self.handshake.tick(now);
        result.or_else(|error| self.fault(BridgeError::Handshake(error)))
    }

    fn enqueue(&mut self, frame: Frame) -> Result<(), BridgeError> {
        let bytes = frame.data.len()
            .checked_add(super::frame::HEADER_LENGTH)
            .ok_or(BridgeError::QueueLimit)?;
        if self.queue.len() >= MAX_QUEUED_FRAMES ||
            self.queued_bytes.checked_add(bytes).is_none_or(|n| n > MAX_QUEUED_BYTES)
        {
            return Err(BridgeError::QueueLimit);
        }
        self.queue.try_reserve(1).map_err(|_| BridgeError::AllocationFailed)?;
        let mut wire = Vec::new();
        encode_frame(&frame, &mut wire).map_err(BridgeError::Frame)?;
        self.queued_bytes += wire.len();
        self.pending_bytes += wire.len();
        self.queue.push_back(Queued {
            wire,
            offset: 0,
            regular_id: (frame.kind == FrameType::Regular).then_some(frame.id),
        });
        Ok(())
    }

    /// Tick even when there is no ingress or write progress. An old token
    /// cannot advance this generation's clock or invalidate pending bytes.
    pub fn tick(&mut self, generation: u64, now: Instant) -> Result<Delivery, BridgeError> {
        if !self.current(generation) { return Ok(Delivery::IgnoredGeneration); }
        self.advance_clock(now)?;
        Ok(Delivery::Applied)
    }

    fn observe(&mut self, frame: Frame, now: Instant) -> Result<Option<bool>, BridgeError> {
        // Handshake tracks generated IDs. An ACK for a merely queued or
        // partially consumed frame is invalid, even if that ID exists.
        if frame.ack > self.written_id {
            return Err(BridgeError::AckBeforeWrite);
        }
        let received = self.handshake.receive(self.handshake.generation(), frame, now)
            .map_err(BridgeError::Handshake)?;
        if let Some(outbound) = received.outbound {
            self.enqueue(outbound)?;
        }
        match received.observation {
            Observation::Ready => self.state = TransportState::AwaitInitialized,
            Observation::Initialized => self.state = TransportState::Initialized,
            Observation::AckOrKeepAlive => (),
            Observation::Closed { requested } => return Ok(Some(requested)),
            Observation::IgnoredGeneration => unreachable!("fixed owner generation"),
        }
        Ok(None)
    }

    /// Accept no more than MAX_READ_CHUNK bytes in one call. No decoded
    /// peer frame is exposed to a caller. All matching-generation errors
    /// are terminal; an incomplete prefix is held until more bytes or EOF.
    pub fn ingest(&mut self, generation: u64, bytes: &[u8], now: Instant) -> Result<Delivery, BridgeError> {
        if !self.current(generation) { return Ok(Delivery::IgnoredGeneration); }
        self.advance_clock(now)?;
        let frames = match self.reader.push(bytes) {
            Ok(frames) => frames,
            Err(error) => return self.fault(BridgeError::Frame(error)),
        };
        let mut frames = frames.into_iter();
        while let Some(frame) = frames.next() {
            match self.observe(frame, now) {
                Ok(Some(requested)) => {
                    if frames.len() != 0 || self.reader.buffered_bytes() != 0 {
                        return self.fault(BridgeError::TrailingAfterDisconnect);
                    }
                    if let Err(error) = self.reader.finish() {
                        return self.fault(BridgeError::Frame(error));
                    }
                    self.close(requested);
                    break;
                }
                Ok(None) => (),
                Err(error) => return self.fault(error),
            }
        }
        Ok(Delivery::Applied)
    }

    /// Only the remaining part of the next generated fixture frame. Never
    /// hand out a stale generation's queue. Call advance_write after actual
    /// accepted bytes; do not mark an entire frame consumed on a short write.
    pub fn next_outbound(&self, generation: u64) -> Option<&[u8]> {
        if !self.current(generation) || self.ensure_active().is_err() { return None; }
        self.queue.front().map(|queued| &queued.wire[queued.offset..])
    }

    pub fn advance_write(
        &mut self, generation: u64, count: usize, now: Instant,
    ) -> Result<Delivery, BridgeError> {
        if !self.current(generation) { return Ok(Delivery::IgnoredGeneration); }
        self.advance_clock(now)?;
        let Some(queued) = self.queue.front_mut() else {
            return self.fault(BridgeError::InvalidWriteProgress);
        };
        if count == 0 || count > queued.wire.len() - queued.offset {
            return self.fault(BridgeError::InvalidWriteProgress);
        }
        queued.offset += count;
        self.pending_bytes -= count;
        if queued.offset == queued.wire.len() {
            let queued = self.queue.pop_front().expect("front exists");
            self.queued_bytes -= queued.wire.len();
            if let Some(id) = queued.regular_id {
                debug_assert_eq!(self.written_id.checked_add(1), Some(id));
                self.written_id = id;
            }
        }
        Ok(Delivery::Applied)
    }

    /// Explicit fixture terminate; a request on the wrong phase or denied
    /// explicit consent cannot generate bytes. No other action can emit it.
    pub fn terminate(
        &mut self, generation: u64, explicit: bool, now: Instant,
    ) -> Result<Delivery, BridgeError> {
        if !self.current(generation) { return Ok(Delivery::IgnoredGeneration); }
        self.advance_clock(now)?;
        if !explicit {
            return Err(BridgeError::Handshake(HandshakeError::NotApproved));
        }
        if self.handshake.phase() != Phase::Initialized {
            return Err(BridgeError::Handshake(HandshakeError::UnexpectedHandshake));
        }
        let frame = match self.handshake.terminate(generation, true, now) {
            Ok(frame) => frame,
            Err(error) => return self.fault(BridgeError::Handshake(error)),
        };
        if let Err(error) = self.enqueue(frame) { return self.fault(error); }
        self.state = TransportState::Terminating;
        Ok(Delivery::Applied)
    }

    fn close(&mut self, requested: bool) {
        debug_assert!(self.reader.is_closed());
        self.clear_queue();
        self.state = TransportState::Closed { requested };
    }

    /// EOF is accepted only if the decoder has no partial frame and the
    /// fixture has reached Initialized or Terminating. An EOF after a valid
    /// protocol Disconnect is idempotent; no closed session can be reopened.
    pub fn eof(&mut self, generation: u64, now: Instant) -> Result<Delivery, BridgeError> {
        if !self.current(generation) { return Ok(Delivery::IgnoredGeneration); }
        if matches!(self.state, TransportState::Closed { .. }) { return Ok(Delivery::Applied); }
        self.advance_clock(now)?;
        if let Err(error) = self.reader.finish() {
            debug_assert!(self.reader.is_poisoned());
            return self.fault(BridgeError::Frame(error));
        }
        match self.handshake.eof(generation, now) {
            Ok(Observation::Closed { requested }) => self.close(requested),
            Ok(_) => unreachable!("matching-generation EOF"),
            Err(error) => return self.fault(BridgeError::Handshake(error)),
        }
        Ok(Delivery::Applied)
    }

    /// Nonblocking exact-generation revocation discards buffered input and
    /// all unsent bytes. Never reopen the canceled fixture or mask a fault.
    pub fn cancel(&mut self, generation: u64) -> Delivery {
        if !self.current(generation) { return Delivery::IgnoredGeneration; }
        if self.ensure_active().is_ok() {
            self.reader.cancel();
            self.handshake.cancel(generation);
            self.clear_queue();
            self.state = TransportState::Canceled;
        }
        Delivery::Applied
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{
        handshake::FIXTURE_INIT, Capability, Review, Selection, MAX_READ_CHUNK,
        REFERENCE_HOST_VERSION, REFERENCE_REVISION, STAGE_TIMEOUT, TERMINATE_TIMEOUT,
    };

    const GENERATION: u64 = 19;
    // Independent literal fixture bytes, not generated by the port encoder.
    const READY: [u8; 14] = [1, 0,0,0,1, 0,0,0,0, 0,0,0,1, 2];
    const INITED: [u8; 14] = [1, 0,0,0,2, 0,0,0,1, 0,0,0,1, 1];
    const ACK_INIT: [u8; 13] = [3, 0,0,0,0, 0,0,0,1, 0,0,0,0];
    const ACK_INITED: [u8; 13] = [3, 0,0,0,0, 0,0,0,2, 0,0,0,0];
    const TERMINATE: [u8; 14] = [1, 0,0,0,2, 0,0,0,2, 0,0,0,1, 3];
    const DISCONNECT: [u8; 13] = [5, 0,0,0,0, 0,0,0,2, 0,0,0,0];
    const BAD_HEADER: [u8; 13] = [4, 0,0,0,0, 0,0,0,0, 0,0,0,0];

    fn new(now: Instant) -> FixtureTransport {
        let selection = Selection {
            generation: GENERATION,
            reference_revision: REFERENCE_REVISION.into(),
            host_version: REFERENCE_HOST_VERSION.into(),
            runtime_sha256: [1; 32],
            host_bundle_sha256: [2; 32],
            capability: Capability::HandshakeFixtureOnly,
        };
        let approved = Review::candidate(selection.clone()).unwrap()
            .confirm(&selection, true).unwrap();
        FixtureTransport::new(approved, now).unwrap()
    }

    fn consume_next(t: &mut FixtureTransport, now: Instant) -> Vec<u8> {
        let bytes = t.next_outbound(GENERATION).unwrap().to_vec();
        t.advance_write(GENERATION, bytes.len(), now).unwrap();
        bytes
    }

    fn initialized(now: Instant) -> FixtureTransport {
        let mut t = new(now);
        t.ingest(GENERATION, &READY, now).unwrap();
        consume_next(&mut t, now);
        t.ingest(GENERATION, &INITED, now).unwrap();
        t
    }

    fn assert_cleared(t: &FixtureTransport) {
        let snap = t.snapshot();
        assert_eq!((snap.queued_frames, snap.pending_bytes, snap.buffered_input), (0,0,0));
        assert!(t.next_outbound(GENERATION).is_none());
    }

    #[test]
    fn actual_fixture_owner_ready_partial_writes_exact_termination_and_eof() {
        let now = Instant::now();
        for split in 0..=READY.len() {
            let mut t = new(now);
            t.ingest(GENERATION, &READY[..split], now).unwrap();
            t.ingest(GENERATION, &READY[split..], now).unwrap();
            let snap = t.snapshot();
            assert_eq!(snap.state, TransportState::AwaitInitialized);
            assert_eq!((snap.received_id,snap.generated_id,snap.written_id,snap.peer_ack), (1,1,0,0));
            assert_eq!(snap.queued_frames,1);
            let wire = t.next_outbound(GENERATION).unwrap();
            assert_eq!(&wire[..9], &[1,0,0,0,1,0,0,0,1]);
            assert_eq!(u32::from_be_bytes(wire[9..13].try_into().unwrap()) as usize,FIXTURE_INIT.len());
            assert_eq!(&wire[13..],FIXTURE_INIT);
            let len = wire.len();
            t.advance_write(GENERATION, len - 1, now).unwrap();
            assert_eq!(t.snapshot().written_id,0);
            assert_eq!(t.snapshot().pending_bytes,1);
            t.advance_write(GENERATION, 1, now).unwrap();
            assert_eq!(t.snapshot().written_id,1);
            assert_cleared(&t);
            // Coalesced ACK then Initialized with ACK of same Regular ID.
            let joined = [ACK_INIT.as_slice(), INITED.as_slice()].concat();
            t.ingest(GENERATION, &joined, now).unwrap();
            assert_eq!(t.snapshot().state, TransportState::Initialized);
            assert_eq!(t.snapshot().peer_ack,1);
            assert_eq!(t.snapshot().unacknowledged,0);
            assert_eq!(t.terminate(GENERATION, false, now),
                Err(BridgeError::Handshake(HandshakeError::NotApproved)));
            t.terminate(GENERATION, true, now).unwrap();
            assert_eq!(t.snapshot().state, TransportState::Terminating);
            assert_eq!(t.snapshot().queued_frames,2);
            assert_eq!(consume_next(&mut t,now), ACK_INITED);
            assert_eq!(consume_next(&mut t,now), TERMINATE);
            assert_eq!(t.snapshot().written_id,2);
            t.ingest(GENERATION,&DISCONNECT,now).unwrap();
            assert_eq!(t.snapshot().state,TransportState::Closed{requested:true});
            assert_eq!(t.snapshot().peer_ack,2);
            assert_cleared(&t);
            assert_eq!(t.eof(GENERATION,now),Ok(Delivery::Applied));
            assert_eq!(t.ingest(GENERATION,&READY,now),Err(BridgeError::Terminal));
        }
    }

    #[test]
    fn ack_may_not_cover_generated_but_unsent_or_partially_written_data() {
        let now = Instant::now();
        for partial in [false,true] {
            for input in [ACK_INIT.as_slice(),INITED.as_slice()] {
                let mut t = new(now);
                t.ingest(GENERATION,&READY,now).unwrap();
                if partial { t.advance_write(GENERATION,1,now).unwrap(); }
                assert_eq!(t.ingest(GENERATION,input,now),Err(BridgeError::AckBeforeWrite));
                assert_eq!(t.snapshot().state,TransportState::Faulted(BridgeError::AckBeforeWrite));
                assert_cleared(&t);
            }
        }
    }

    #[test]
    fn mixed_invalid_chunks_fail_closed_without_outbound_prefix() {
        let now = Instant::now();
        let mut t = new(now);
        let input = [READY.as_slice(),BAD_HEADER.as_slice()].concat();
        assert_eq!(t.ingest(GENERATION,&input,now),Err(BridgeError::Frame(FrameError::UnknownType(4))));
        assert_cleared(&t);
        let mut t = new(now);
        // Duplicate validly framed Ready fails at semantic layer after the
        // first frame generated init. The owner must discard that output.
        let input = [READY.as_slice(),READY.as_slice()].concat();
        assert_eq!(t.ingest(GENERATION,&input,now),Err(BridgeError::Handshake(HandshakeError::Sequence)));
        assert_cleared(&t);
        assert_eq!(t.tick(GENERATION,now),Err(BridgeError::Handshake(HandshakeError::Sequence)));
        assert_eq!(t.cancel(GENERATION),Delivery::Applied);
        assert_eq!(t.snapshot().state,TransportState::Faulted(BridgeError::Handshake(HandshakeError::Sequence)));
    }

    #[test]
    fn stale_generation_cannot_write_cancel_advance_clock_or_ingest() {
        let now = Instant::now();
        let mut t = new(now);
        t.ingest(GENERATION,&READY,now).unwrap();
        let before = t.snapshot();
        let stale = GENERATION - 1;
        let after_timeout = now + STAGE_TIMEOUT;
        assert_eq!(t.ingest(stale,&vec![0;MAX_READ_CHUNK+1],after_timeout),Ok(Delivery::IgnoredGeneration));
        assert_eq!(t.advance_write(stale,usize::MAX,after_timeout),Ok(Delivery::IgnoredGeneration));
        assert_eq!(t.tick(stale,after_timeout),Ok(Delivery::IgnoredGeneration));
        assert_eq!(t.terminate(stale,true,after_timeout),Ok(Delivery::IgnoredGeneration));
        assert_eq!(t.eof(stale,after_timeout),Ok(Delivery::IgnoredGeneration));
        assert_eq!(t.cancel(stale),Delivery::IgnoredGeneration);
        assert!(t.next_outbound(stale).is_none());
        assert_eq!(t.snapshot(),before);
        consume_next(&mut t,now);
        t.ingest(GENERATION,&INITED,now).unwrap();
        assert_eq!(t.snapshot().state,TransportState::Initialized);
    }

    #[test]
    fn no_input_deadlines_and_cancel_revoke_pending_buffers() {
        let now = Instant::now();
        let expected = BridgeError::Handshake(HandshakeError::Deadline);
        for ready in [false,true] {
            let mut t = new(now);
            if ready { t.ingest(GENERATION,&READY,now).unwrap(); }
            assert_eq!(t.tick(GENERATION,now+STAGE_TIMEOUT),Err(expected));
            assert_eq!(t.snapshot().state,TransportState::Faulted(expected));
            assert_cleared(&t);
        }
        let mut t = initialized(now);
        t.terminate(GENERATION,true,now).unwrap();
        assert_eq!(t.tick(GENERATION,now+TERMINATE_TIMEOUT),Err(expected));
        assert_cleared(&t);
        let mut t = initialized(now);
        // A partially received header plus pending ACK both are revoked.
        t.ingest(GENERATION,&DISCONNECT[..3],now).unwrap();
        assert_eq!(t.snapshot().buffered_input,3);
        assert_eq!(t.cancel(GENERATION),Delivery::Applied);
        assert_eq!(t.snapshot().state,TransportState::Canceled);
        assert_cleared(&t);
        assert_eq!(t.advance_write(GENERATION,1,now),Err(BridgeError::Terminal));
    }

    #[test]
    fn eof_checks_decoder_then_protocol_and_rejects_disconnect_trailing_data() {
        let now = Instant::now();
        let mut t = new(now);
        assert_eq!(t.eof(GENERATION,now),Err(BridgeError::Handshake(HandshakeError::EarlyClose)));
        assert_cleared(&t);
        let mut t = initialized(now);
        t.ingest(GENERATION,&DISCONNECT[..3],now).unwrap();
        assert_eq!(t.eof(GENERATION,now),Err(BridgeError::Frame(FrameError::Truncated)));
        assert_cleared(&t);
        let mut t = initialized(now);
        t.eof(GENERATION,now).unwrap();
        assert_eq!(t.snapshot().state,TransportState::Closed{requested:false});
        assert_cleared(&t);

        // The real Disconnect on this phase must not acknowledge unsent ID2.
        let no_extra_ack = [5,0,0,0,0,0,0,0,1,0,0,0,0];
        for tail in [&READY[..3],READY.as_slice()] {
            let mut t = initialized(now);
            let bytes = [no_extra_ack.as_slice(),tail].concat();
            assert_eq!(t.ingest(GENERATION,&bytes,now),Err(BridgeError::TrailingAfterDisconnect));
            assert_cleared(&t);
        }
    }

    #[test]
    fn no_raw_rpc_or_replay_and_precise_write_bounds() {
        let now = Instant::now();
        let mut t = initialized(now);
        // Regular ID3 carries JSON-like RPC data. There is no routing.
        let rpc = [1,0,0,0,3,0,0,0,1,0,0,0,2,b'{',b'}'];
        assert_eq!(t.ingest(GENERATION,&rpc,now),Err(BridgeError::Handshake(HandshakeError::UnexpectedHandshake)));
        assert_cleared(&t);
        let mut t = initialized(now);
        let replay = [6,0,0,0,0,0,0,0,1,0,0,0,0];
        assert_eq!(t.ingest(GENERATION,&replay,now),Err(BridgeError::Handshake(HandshakeError::UnsupportedFrame)));
        assert_cleared(&t);
        for count in [0, usize::MAX] {
            let mut t = initialized(now);
            assert_eq!(t.advance_write(GENERATION,count,now),Err(BridgeError::InvalidWriteProgress));
            assert_cleared(&t);
        }
    }

    #[test]
    fn checked_queue_caps_count_and_retained_bytes_including_short_write() {
        let now = Instant::now();
        let mut t = new(now);
        // Exercise the private defensive capacity gate, not a new public
        // arbitrary frame capability. Normal fixture protocol permits at
        // most two outstanding frames via its state/ACK constraints.
        let cap = Frame { kind:FrameType::Ack,id:0,ack:0,data:vec![0;MAX_QUEUED_BYTES-13]};
        t.enqueue(cap).unwrap();
        t.advance_write(GENERATION, MAX_QUEUED_BYTES-1, now).unwrap();
        assert_eq!(t.snapshot().pending_bytes,1);
        let frame = || Frame {kind:FrameType::Ack,id:0,ack:0,data:vec![]};
        assert_eq!(t.enqueue(frame()),Err(BridgeError::QueueLimit));
        t.advance_write(GENERATION,1,now).unwrap();
        for _ in 0..MAX_QUEUED_FRAMES { t.enqueue(frame()).unwrap(); }
        assert_eq!(t.enqueue(frame()),Err(BridgeError::QueueLimit));
    }
}
