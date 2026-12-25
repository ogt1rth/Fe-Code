use fe_buffer::{Document, EditError};
use fe_lsp::*;
use serde_json::json;
use std::io::{BufReader, Cursor};

#[test]
fn sequential_round_trip_with_fragmentation() {
    let messages = [
        initialize(RequestId::Integer(1)),
        Message::Notification {
            method: "fixture".into(),
            params: Some(json!({"name": "é 😀"})),
        },
        Message::Response {
            id: Some(RequestId::String("one".into())),
            outcome: Ok(Value::Null),
        },
        Message::Response {
            id: None,
            outcome: Err(RpcError { code: -32700, message: "parse error".into(), data: None }),
        },
    ];
    let mut wire = Vec::new();
    for message in &messages {
        write_message(&mut wire, message).unwrap();
    }
    // Force header/body splits well below the longest header line.
    let mut reader = BufReader::with_capacity(2, Cursor::new(wire));
    for message in messages {
        assert_eq!(read_message(&mut reader).unwrap(), Some(message));
    }
    assert_eq!(read_message(&mut reader).unwrap(), None);
}

use serde_json::Value;

fn from_frame(input: &[u8]) -> Result<Option<Message>, Error> {
    read_message(&mut Cursor::new(input))
}
fn frame(json: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{}", json.len(), json).into_bytes()
}

#[test]
fn body_length_is_utf8_bytes_not_scalar_count() {
    let body = r#"{"jsonrpc":"2.0","method":"fixture","params":{"text":"😀"}}"#;
    let message = from_frame(&frame(body)).unwrap();
    assert_eq!(message.unwrap().to_value().unwrap()["params"]["text"], "😀");
}
#[test]
fn headers_are_case_insensitive_and_support_utf8_alias() {
    let body = r#"{"jsonrpc":"2.0","id":2,"result":null}"#;
    let input = format!("content-length: {}\r\nContent-Type: application/vscode-jsonrpc; charset=utf8\r\n\r\n{body}", body.len());
    assert_eq!(from_frame(input.as_bytes()).unwrap(), Some(Message::Response {
        id: Some(RequestId::Integer(2)), outcome: Ok(Value::Null)
    }));
}
#[test]
fn reject_bad_lengths_before_body_allocation() {
    for bad in [
        "X: 2\r\n\r\n{}",
        "Content-Length: 4\r\nContent-Length: 2\r\n\r\n{}",
        "Content-Length: -1\r\n\r\n",
        "Content-Length: +2\r\n\r\n{}",
        "Content-Length: 0\r\n\r\n",
        "Content-Length: 2\n\n{}",
        "Content-Length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf-16\r\n\r\n{}",
        "Content-Length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf8; charset=utf8\r\n\r\n{}",
    ] {
        assert!(from_frame(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert!(matches!(from_frame(b"Content-Length: 4194305\r\n\r\n"), Err(Error::BodyTooLarge)));
    assert!(matches!(from_frame(b"Content-Length: 999999999999999999999999999999\r\n\r\n"), Err(Error::BodyTooLarge)));
    assert!(matches!(from_frame(&vec![b'a'; 8193]), Err(Error::Header(_))));
}
#[test]
fn distinguishes_clean_eof_and_truncation() {
    assert_eq!(from_frame(b"").unwrap(), None);
    assert!(from_frame(b"Cont").is_err());
    assert!(from_frame(b"Content-Length: 3\r\n\r\n{}").is_err());
    assert!(from_frame(b"Content-Length: 1\r\n\r\n\xff").is_err());
}
#[test]
fn reject_malformed_envelopes() {
    for bad in [
        "[]", "null", "{}", r#"{"jsonrpc":"1.0","method":"x"}"#,
        r#"{"jsonrpc":"2.0","id":null,"method":"x"}"#,
        r#"{"jsonrpc":"2.0","id":3.14,"method":"x"}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"x","params":1}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"x","result":null}"#,
        r#"{"jsonrpc":"2.0","method":"x","error":{"code":0,"message":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":1}"#,
        r#"{"jsonrpc":"2.0","id":1,"result":null,"error":{"code":0,"message":"a"}}"#,
        r#"{"jsonrpc":"2.0","result":null}"#,
        r#"{"jsonrpc":"2.0","id":null,"result":null}"#,
    ] {
        assert!(from_frame(&frame(bad)).is_err(), "{bad}");
    }
}
#[test]
fn validation_precedes_outbound_writes() {
    let mut output = Vec::new();
    let invalid = Message::Response { id: None, outcome: Ok(Value::Null) };
    assert!(write_message(&mut output, &invalid).is_err());
    assert!(output.is_empty());
    let oversized = Message::Notification { method: "fixture".into(), params: Some(json!(["a".repeat(4*1024*1024)])) };
    assert!(matches!(write_message(&mut output, &oversized), Err(Error::BodyTooLarge)));
    assert!(output.is_empty());
}
#[test]
fn utf16_positions_and_crlf_checked_through_buffer() {
    let doc = Document::from("a😀é\r\nβ");
    let p = |line, character| Position { line, character };
    assert_eq!(p(0, 3).to_byte(&doc), Ok(5));
    assert_eq!(p(0, 2).to_byte(&doc), Err(EditError::InsideCodepoint));
    assert_eq!(p(1, 0).to_byte(&doc), Ok(9));
    assert_eq!(Position::from_byte(&doc, 7), Ok(p(0,4)));
    assert_eq!(Position::from_byte(&doc, 8), Err(EditError::InsideLineEnding));
    assert!(p(1, 999).to_byte(&doc).is_err());
    assert!(Range { start: p(1,0), end: p(0,0) }.to_bytes(&doc).is_err());
    assert_eq!(Range { start: p(0,1), end: p(0,3) }.to_bytes(&doc), Ok(1..5));
}

fn issue() -> Diagnostic {
    Diagnostic {
        range: Range { start: Position { line: 0, character: 0 }, end: Position { line: 0, character: 1 } },
        severity: Some(2), code: Some(DiagnosticCode::Integer(7)), source: Some("fixture".into()), message: "Example issue".into(),
    }
}
const URI: &str = "file:///fixture";
fn update(version: Option<i32>, diagnostics: Vec<Diagnostic>) -> PublishDiagnostics {
    PublishDiagnostics { uri: URI.into(), version, diagnostics }
}

#[test]
fn isolated_fake_server_notifications_match_only_open_document_version() {
    let mut store = DiagnosticStore::new();
    let doc = Document::from("a");
    store.open(URI.into(), 1).unwrap();

    // These bytes stand in for an isolated server; no subprocess or network.
    let mut wire = Vec::new();
    for event in [update(Some(1), vec![issue()]), update(Some(1), vec![]), update(Some(1), vec![issue()])] {
        write_message(&mut wire, &Message::Notification {
            method: "textDocument/publishDiagnostics".into(), params: Some(serde_json::to_value(event).unwrap())
        }).unwrap();
    }
    let mut reader = Cursor::new(wire);
    for expected in [1, 0] {
        let Some(Message::Notification { method, params: Some(params) }) = read_message(&mut reader).unwrap() else { panic!("unexpected frame") };
        assert_eq!(method, "textDocument/publishDiagnostics");
        assert_eq!(store.publish(serde_json::from_value(params).unwrap(), &doc), Ok(PublishOutcome::Applied));
        assert_eq!(store.diagnostics(URI).unwrap().len(), expected);
    }
    store.change(URI, 2).unwrap();
    let Some(Message::Notification { params: Some(params), .. }) = read_message(&mut reader).unwrap() else { panic!("unexpected frame") };
    assert_eq!(store.publish(serde_json::from_value(params).unwrap(), &doc), Ok(PublishOutcome::IgnoredStaleOrFuture));
    assert!(store.diagnostics(URI).unwrap().is_empty());
    assert_eq!(store.publish(update(Some(3), vec![issue()]), &doc), Ok(PublishOutcome::IgnoredStaleOrFuture));
    assert_eq!(store.publish(update(None, vec![issue()]), &doc), Ok(PublishOutcome::IgnoredUnversioned));
    store.close(URI);
    assert_eq!(store.publish(update(Some(2), vec![issue()]), &doc), Ok(PublishOutcome::IgnoredClosed));
    store.open(URI.into(), 3).unwrap();
    assert_eq!(store.publish(update(Some(2), vec![issue()]), &doc), Ok(PublishOutcome::IgnoredStaleOrFuture));
    assert_eq!(store.publish(update(Some(3), vec![issue()]), &doc), Ok(PublishOutcome::Applied));
}
#[test]
fn invalid_update_cannot_replace_good_diagnostics() {
    let mut store = DiagnosticStore::new();
    let doc = Document::from("a");
    store.open(URI.into(), 1).unwrap();
    store.publish(update(Some(1), vec![issue()]), &doc).unwrap();
    let mut bad = issue();
    bad.range.end.character = 100;
    assert_eq!(store.publish(update(Some(1), vec![bad]), &doc), Err(StoreError::InvalidDiagnostic));
    assert_eq!(store.diagnostics(URI).unwrap(), &[issue()]);
    assert_eq!(store.publish(update(Some(1), vec![issue(); 513]), &doc), Err(StoreError::LimitExceeded));
    let mut big = issue();
    big.message = "x".repeat(256*1024+1);
    assert_eq!(store.publish(update(Some(1), vec![big]), &doc), Err(StoreError::LimitExceeded));
    assert_eq!(store.diagnostics(URI).unwrap(), &[issue()]);
}
#[test]
fn document_limit_and_version_monotonicity() {
    let mut store = DiagnosticStore::new();
    for n in 0..128 {
        store.open(format!("file:///{n}"), n).unwrap();
    }
    assert_eq!(store.open("file:///overflow".into(), 128), Err(StoreError::LimitExceeded));
    assert!(store.close("file:///0"));
    assert_eq!(store.open("file:///0".into(), 0), Err(StoreError::NonMonotonicVersion));
    assert_eq!(store.open("not a uri".into(), 128), Err(StoreError::InvalidUri));
    store.open("file:///0".into(), 128).unwrap();
    assert_eq!(store.version("file:///0"), Some(128));
    assert_eq!(store.change("file:///0", 127), Err(StoreError::NonMonotonicVersion));
}
