//! Framing contract adaptation from Code-OSS
//! src/vs/workbench/contrib/debug/test/node/streamDebugAdapter.test.ts
//! (Copyright (c) Microsoft Corporation, MIT; archived license in docs).
use fe_dap::{read_message, write_message, Message, WireError, MAX_BODY, MAX_HEADER};
use serde_json::json;
use std::io::{BufReader, Cursor};

#[test]
fn utf8_byte_lengths_fragmented_multi_message_stream() {
    let request = Message::Request {
        seq: 1,
        command: "initialize".into(),
        arguments: Some(json!({"adapterID":"test","clientName":"é😀"})),
    };
    let response = Message::Response {
        seq: 1,
        request_seq: 1,
        command: "initialize".into(),
        success: true,
        message: None,
        body: Some(json!({"supportsConfigurationDoneRequest":true})),
    };
    let mut bytes = vec![];
    write_message(&mut bytes, &request).unwrap();
    let header_end = bytes.windows(4).position(|v| v == b"\r\n\r\n").unwrap() + 4;
    let header = String::from_utf8(bytes[..header_end].to_vec()).unwrap();
    assert_eq!(
        header,
        format!("Content-Length: {}\r\n\r\n", bytes.len() - header_end)
    );
    write_message(&mut bytes, &response).unwrap();
    let mut reader = BufReader::with_capacity(1, Cursor::new(bytes));
    assert_eq!(read_message(&mut reader).unwrap(), Some(request));
    assert_eq!(read_message(&mut reader).unwrap(), Some(response));
    assert_eq!(read_message(&mut reader).unwrap(), None);
}
#[test]
fn rejects_malformed_duplicate_oversized_and_truncated_frames() {
    let variants: Vec<Vec<u8>> = vec![
        b"Content-Length: 0\r\n\r\n".to_vec(),
        b"Content-Length: 1\r\ncontent-length: 1\r\n\r\n{}".to_vec(),
        b"Content-Length: 20\r\n\r\n{}".to_vec(),
        b"Content-Length: +1\r\n\r\nx".to_vec(),
        b"X-Header: abc\r\n\r\n{}".to_vec(),
        b"Content-Length: 1\r\n\r\n\xff".to_vec(),
        b"Content-Length: 1\r\n\r\n".to_vec(),
        format!("Content-Length: {}\r\n\r\n", MAX_BODY + 1).into_bytes(),
        vec![b'A'; MAX_HEADER + 1],
    ];
    for bytes in variants {
        assert!(read_message(&mut Cursor::new(bytes)).is_err());
    }
    for payload in [
        r#"{"type":"event","seq":1,"seq":2,"event":"stopped"}"#,
        r#"{"type":"event","seq":0,"event":"stopped"}"#,
        r#"{"type":"event","seq":1,"event":"stopped","body":[]}"#,
        r#"{"jsonrpc":"2.0","method":"initialize","id":1}"#,
        r#"{"type":"response","seq":1,"request_seq":1,"command":"initialize"}"#,
        r#"{"type":"request","seq":1,"command":"bad command"}"#,
    ] {
        let bytes = format!("Content-Length: {}\r\n\r\n{}", payload.len(), payload);
        assert!(read_message(&mut Cursor::new(bytes)).is_err(), "{payload}");
    }
}
#[test]
fn outgoing_oversized_message_never_partially_writes_header() {
    let huge = Message::Event {
        seq: 1,
        event: "output".into(),
        body: Some(json!({"output":"x".repeat(MAX_BODY+1)})),
    };
    let mut out = vec![];
    assert!(matches!(
        write_message(&mut out, &huge),
        Err(WireError::BodyTooLarge)
    ));
    assert!(out.is_empty());
}
