//! DAP frames use Content-Length byte counts and UTF-8 JSON rather than
//! LSP's JSON-RPC envelope. On invalid/truncated input, stop the connection;
//! no speculative resynchronization.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fmt,
    io::{self, BufRead, Write},
};

pub const MAX_HEADER: usize = 8 * 1024;
pub const MAX_BODY: usize = 1024 * 1024;
pub(crate) const MAX_SEQ: u32 = i32::MAX as u32;
#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    Invalid(&'static str),
    BodyTooLarge,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "Debug transport: {e}"),
            Self::Json(e) => write!(f, "Debug JSON: {e}"),
            Self::Invalid(e) => write!(f, "Invalid DAP message: {e}"),
            Self::BodyTooLarge => f.write_str("DAP body exceeds 1 MiB"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Message {
    Request {
        seq: u32,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arguments: Option<Value>,
    },
    Response {
        seq: u32,
        request_seq: u32,
        command: String,
        success: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<Value>,
    },
    Event {
        seq: u32,
        event: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<Value>,
    },
}
impl Message {
    pub fn seq(&self) -> u32 {
        match self {
            Self::Request { seq, .. } | Self::Response { seq, .. } | Self::Event { seq, .. } => {
                *seq
            }
        }
    }
    pub(crate) fn validate(&self) -> Result<(), Error> {
        fn name(s: &str) -> bool {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'/'))
        }
        fn object(v: &Option<Value>) -> bool {
            v.as_ref().is_none_or(Value::is_object)
        }
        if self.seq() == 0 || self.seq() > MAX_SEQ {
            return Err(Error::Invalid("sequence outside 1..=2^31-1"));
        }
        let ok = match self {
            Self::Request {
                command, arguments, ..
            } => name(command) && object(arguments),
            Self::Response {
                request_seq,
                command,
                message,
                body,
                ..
            } => {
                (1..=MAX_SEQ).contains(request_seq)
                    && name(command)
                    && message.as_ref().is_none_or(|s| s.len() <= 4096)
                    && object(body)
            }
            Self::Event { event, body, .. } => name(event) && object(body),
        };
        if !ok {
            return Err(Error::Invalid("invalid envelope fields"));
        }
        Ok(())
    }
}
pub(crate) fn length(header: &[u8]) -> Result<usize, Error> {
    if !header.is_ascii() {
        return Err(Error::Invalid("header is not ASCII"));
    }
    let header = std::str::from_utf8(header).expect("ASCII header");
    let mut length = None;
    for line in header.split("\r\n") {
        let Some((key, val)) = line.split_once(':') else {
            return Err(Error::Invalid("invalid header row"));
        };
        let val = val.trim_matches([' ', '\t']);
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || val.bytes().any(|b| (b < 32 && b != b'\t') || b == 127)
        {
            return Err(Error::Invalid("invalid header field"));
        }
        if key.eq_ignore_ascii_case("content-length") {
            if length.is_some() || val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::Invalid("duplicate or malformed Content-Length"));
            }
            let n = val.parse::<usize>().map_err(|_| Error::BodyTooLarge)?;
            if n == 0 {
                return Err(Error::Invalid("empty body"));
            }
            if n > MAX_BODY {
                return Err(Error::BodyTooLarge);
            }
            length = Some(n);
        }
    }
    length.ok_or(Error::Invalid("missing Content-Length"))
}
pub fn read_message(reader: &mut impl BufRead) -> Result<Option<Message>, Error> {
    let mut header = Vec::with_capacity(64);
    let mut byte = [0];
    loop {
        match reader.read(&mut byte) {
            Ok(0) if header.is_empty() => return Ok(None),
            Ok(0) => return Err(Error::Invalid("truncated header")),
            Ok(_) => header.push(byte[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
        if header.len() > MAX_HEADER {
            return Err(Error::Invalid("oversized header"));
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let size = length(&header[..header.len() - 4])?;
    let mut body = vec![0; size];
    reader.read_exact(&mut body)?;
    decode_body(&body).map(Some)
}
pub(crate) fn decode_body(body: &[u8]) -> Result<Message, Error> {
    if body.len() > MAX_BODY {
        return Err(Error::BodyTooLarge);
    }
    let text = std::str::from_utf8(body).map_err(|_| Error::Invalid("body is not UTF-8"))?;
    let message: Message = serde_json::from_str(text)?;
    message.validate()?;
    Ok(message)
}
struct BoundedBody(Vec<u8>);
impl Write for BoundedBody {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.len() > MAX_BODY - self.0.len() {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "DAP body too large",
            ));
        }
        self.0.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub fn write_message(writer: &mut impl Write, message: &Message) -> Result<(), Error> {
    message.validate()?;
    let mut body = BoundedBody(Vec::new());
    serde_json::to_writer(&mut body, message).map_err(|e| {
        if e.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
            Error::BodyTooLarge
        } else {
            e.into()
        }
    })?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.0.len())?;
    writer.write_all(&body.0)?;
    writer.flush()?;
    Ok(())
}
