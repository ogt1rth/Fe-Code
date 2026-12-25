use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fmt,
    io::{self, BufRead, Write},
};

const MAX_HEADER: usize = 8192;
const MAX_BODY: usize = 4 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    Header(&'static str),
    BodyTooLarge,
    InvalidMessage(&'static str),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "language transport: {e}"),
            Self::Json(e) => write!(f, "language message JSON: {e}"),
            Self::Header(e) => write!(f, "language message framing: {e}"),
            Self::BodyTooLarge => write!(f, "language message exceeds 4 MiB"),
            Self::InvalidMessage(e) => write!(f, "invalid language message: {e}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<serde_json::Error> for Error {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Integer(i32),
    String(String),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Request {
        id: RequestId,
        method: String,
        params: Option<Value>,
    },
    Notification {
        method: String,
        params: Option<Value>,
    },
    Response {
        /// Null IDs are permitted only for error responses without a valid ID.
        id: Option<RequestId>,
        outcome: Result<Value, RpcError>,
    },
}

impl Message {
    pub fn from_value(value: Value) -> Result<Self, Error> {
        let Value::Object(mut v) = value else {
            return Err(Error::InvalidMessage("expected a JSON object (not a batch)"));
        };
        if v.remove("jsonrpc").as_ref().and_then(Value::as_str) != Some("2.0") {
            return Err(Error::InvalidMessage("expected jsonrpc 2.0"));
        }
        if let Some(method) = v.remove("method") {
            let Value::String(method) = method else {
                return Err(Error::InvalidMessage("expected method name"));
            };
            let params = v.remove("params");
            if method.is_empty()
                || !valid_params(&params)
                || v.contains_key("result")
                || v.contains_key("error")
            {
                return Err(Error::InvalidMessage("invalid method or params"));
            }
            return Ok(if let Some(id) = v.remove("id") {
                Self::Request {
                    id: serde_json::from_value(id)?,
                    method,
                    params,
                }
            } else {
                Self::Notification { method, params }
            });
        }
        if v.contains_key("params") {
            return Err(Error::InvalidMessage("response contains params"));
        }
        let id = v.remove("id").ok_or(Error::InvalidMessage("response without id"))?;
        let id: Option<RequestId> = serde_json::from_value(id)?;
        let outcome = match (v.remove("result"), v.remove("error")) {
            (Some(result), None) if id.is_some() => Ok(result),
            (None, Some(error)) => Err(serde_json::from_value(error)?),
            _ => return Err(Error::InvalidMessage("expected exactly one valid result or error")),
        };
        Ok(Self::Response { id, outcome })
    }

    pub fn to_value(&self) -> Result<Value, Error> {
        let v = match self {
            Self::Request { id, method, params } => {
                if method.is_empty() || !valid_params(params) {
                    return Err(Error::InvalidMessage("invalid method or params"));
                }
                let mut v = json!({"jsonrpc": "2.0", "id": id, "method": method});
                if let Some(p) = params {
                    v["params"] = p.clone();
                }
                v
            }
            Self::Notification { method, params } => {
                if method.is_empty() || !valid_params(params) {
                    return Err(Error::InvalidMessage("invalid method or params"));
                }
                let mut v = json!({"jsonrpc": "2.0", "method": method});
                if let Some(p) = params {
                    v["params"] = p.clone();
                }
                v
            }
            Self::Response { id, outcome } => {
                if id.is_none() && outcome.is_ok() {
                    return Err(Error::InvalidMessage("successful response without id"));
                }
                let mut v = json!({"jsonrpc": "2.0", "id": id});
                match outcome {
                    Ok(result) => v["result"] = result.clone(),
                    Err(error) => v["error"] = serde_json::to_value(error)?,
                }
                v
            }
        };
        Ok(v)
    }
}
fn valid_params(params: &Option<Value>) -> bool {
    params.as_ref().is_none_or(|p| p.is_object() || p.is_array())
}

fn length(header: &[u8]) -> Result<usize, Error> {
    if !header.is_ascii() {
        return Err(Error::Header("non-ASCII header"));
    }
    let header = std::str::from_utf8(header).expect("ASCII");
    let mut content_length = None;
    let mut content_type = false;
    for row in header.split("\r\n") {
        let (key, value) = row
            .split_once(':')
            .ok_or(Error::Header("header has no colon"))?;
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(Error::Header("invalid header key"));
        }
        let value = value.trim_matches([' ', '\t']);
        if value.bytes().any(|b| b < 32 && b != b'\t' || b == 127) {
            return Err(Error::Header("invalid header value"));
        }
        if key.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(Error::Header("duplicate content length"));
            }
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::Header("invalid content length"));
            }
            let n = value.parse::<usize>().map_err(|_| Error::BodyTooLarge)?;
            if n > MAX_BODY {
                return Err(Error::BodyTooLarge);
            }
            if n == 0 {
                return Err(Error::Header("empty body"));
            }
            content_length = Some(n);
        } else if key.eq_ignore_ascii_case("content-type") {
            if content_type {
                return Err(Error::Header("duplicate content type"));
            }
            content_type = true;
            let mut items = value.split(';');
            let media = items.next().unwrap_or("").trim();
            if !media.eq_ignore_ascii_case("application/vscode-jsonrpc") {
                return Err(Error::Header("unsupported content type"));
            }
            let mut seen_charset = false;
            for parameter in items {
                let (name, val) = parameter
                    .split_once('=')
                    .ok_or(Error::Header("invalid content type parameter"))?;
                if name.trim().eq_ignore_ascii_case("charset") {
                    if seen_charset {
                        return Err(Error::Header("duplicate charset"));
                    }
                    seen_charset = true;
                    let val = val.trim().trim_matches('"');
                    if !(val.eq_ignore_ascii_case("utf-8") || val.eq_ignore_ascii_case("utf8")) {
                        return Err(Error::Header("unsupported charset"));
                    }
                }
            }
        }
    }
    content_length.ok_or(Error::Header("missing content length"))
}

/// Reads exactly one UTF-8 LSP frame. Clean EOF before a frame => None.
/// On malformed/truncated input or over-limit input the session should close;
/// attempting to resynchronize an untrusted stream is not supported here.
pub fn read_message(reader: &mut impl BufRead) -> Result<Option<Message>, Error> {
    let mut header = Vec::new();
    let mut byte = [0_u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) if header.is_empty() => return Ok(None),
            Ok(0) => return Err(Error::Header("truncated header")),
            Ok(_) => header.push(byte[0]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        }
        if header.len() > MAX_HEADER {
            return Err(Error::Header("header exceeds 8 KiB"));
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let size = length(&header[..header.len() - 4])?;
    let mut body = vec![0; size];
    reader.read_exact(&mut body)?;
    // Reject non-UTF-8 even if the JSON library might support alternative forms.
    let utf8 = std::str::from_utf8(&body).map_err(|_| Error::Header("body is not UTF-8"))?;
    Ok(Some(Message::from_value(serde_json::from_str(utf8)?)?))
}

/// Writes one complete bounded UTF-8 frame, flushing the transport.
pub fn write_message(writer: &mut impl Write, msg: &Message) -> Result<(), Error> {
    let body = serde_json::to_vec(&msg.to_value()?)?;
    if body.len() > MAX_BODY {
        return Err(Error::BodyTooLarge);
    }
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()?;
    Ok(())
}
