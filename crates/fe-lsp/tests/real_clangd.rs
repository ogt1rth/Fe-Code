//! Opt-in interoperability check against the reviewed Apple clangd executable.
//! Uses the real LocalSession API and an owned disposable C++ file. No project,
//! workspace initialization, includes, shell, compiler invocation, or network
//! request from this test. A native server remains an OS-permissions process,
//! not an application sandbox.
#![cfg(target_os = "macos")]

use fe_buffer::Document;
use fe_lsp::{
    ApprovedServer, LocalSession, Position, QueryKind, QueryReply, ReplyOrigin, SessionEvent,
    SessionState, SyncKind, Timeouts,
};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

fn reviewed_clangd() -> ApprovedServer {
    const APPLE_TOOLCHAINS: &[&str] = &[
        "/Library/Developer/CommandLineTools/usr/bin/clangd",
        "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/clangd",
    ];
    let selected = PathBuf::from(
        std::env::var_os("FE_CODE_TEST_REVIEWED_CLANGD")
            .expect("explicitly review and select an Apple clangd executable first"),
    );
    assert!(
        APPLE_TOOLCHAINS.iter().any(|p| selected == Path::new(p)),
        "expected one of the explicit installed Apple toolchain paths"
    );
    let metadata = fs::symlink_metadata(&selected).expect("selected native tool");
    assert!(
        metadata.is_file(),
        "refuse a symlink or non-regular tool"
    );
    let reviewed = ApprovedServer::from_user_selection(&selected).expect("reviewed native server");
    assert_eq!(reviewed.executable(), selected.as_path(), "canonical path changed");
    reviewed
}

fn event(session: &mut LocalSession, predicate: impl Fn(&SessionEvent) -> bool) -> SessionEvent {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(22) {
        if let Some(event) = session.poll() {
            if predicate(&event) {
                return event;
            }
            if matches!(
                event,
                SessionEvent::Closed { .. }
                    | SessionEvent::Failed(_)
                    | SessionEvent::RequestTimedOut { .. }
            ) {
                panic!("unexpected clangd lifecycle event: {event:?}");
            }
            // Non-query notifications (including unversioned diagnostics) are
            // not evidence for this gate. No server-initiated command executes.
        }
        thread::sleep(Duration::from_millis(2));
    }
    panic!("clangd event deadline; session={:?}", session.state());
}

fn fixture_uri(path: &Path) -> String {
    // Match the app's exact file-URI escaping and canonical path convention.
    use std::os::unix::ffi::OsStrExt;
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut uri = String::from("file://");
    assert!(path.is_absolute());
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(b));
        } else {
            uri.push('%');
            uri.push(char::from(HEX[(b >> 4) as usize]));
            uri.push(char::from(HEX[(b & 15) as usize]));
        }
    }
    uri
}

fn reply(
    session: &mut LocalSession,
    kind: QueryKind,
    uri: &str,
    position: Position,
    doc: &Document,
) -> (ReplyOrigin, QueryReply) {
    let request = session.request(kind, uri, position, doc).expect("clangd query");
    let SessionEvent::Response { origin, outcome, .. } =
        event(session, |event| matches!(event, SessionEvent::Response { id, .. } if *id == request))
    else {
        unreachable!();
    };
    assert_eq!(origin.kind, kind);
    assert_eq!(origin.uri, uri);
    assert!(session.reply_is_current(&origin, doc));
    (origin, outcome.expect("typed clangd response"))
}

#[test]
#[ignore = "opt-in reviewed installed Apple clangd process, synthetic file only"]
fn actual_clangd_hover_definition_references_and_unsaved_sync() {
    // No extension, user repository, compile_commands.json, external header,
    // program build/run, or execution of an arbitrary server-provided action.
    let selected = reviewed_clangd();
    let temp = tempfile::Builder::new()
        .prefix("fe-real-clangd-")
        .tempdir()
        .unwrap();
    let path = temp.path().join("fixture.cpp");
    const VALUE: &str = "fe_fixture_value";
    const SOURCE: &str = "int fe_fixture_value = 7;\nint fe_fixture_use() { /*😀*/ return fe_fixture_value; }\n";
    fs::write(&path, SOURCE).unwrap();
    let path = path.canonicalize().unwrap();
    let uri = fixture_uri(&path);
    let mut doc = Document::from(SOURCE);
    let declaration = SOURCE.find(VALUE).unwrap();
    let usage = SOURCE.rfind(VALUE).unwrap();
    assert_ne!(declaration, usage);

    let mut session = LocalSession::start_with_timeouts(
        selected,
        Timeouts {
            initialize: Duration::from_secs(15),
            request: Duration::from_secs(15),
            shutdown: Duration::from_secs(5),
        },
    )
    .expect("real native clangd start");
    let SessionEvent::Ready(caps) = event(&mut session, |e| matches!(e, SessionEvent::Ready(_)))
    else {
        unreachable!();
    };
    assert!(caps.open_close && caps.sync != SyncKind::None);
    assert!(caps.hover && caps.definition && caps.references);
    assert_eq!(session.state(), SessionState::Ready);
    let first = session.did_open(uri.clone(), "cpp", &doc).unwrap();
    let position = Position::from_byte(&doc, usage + 2).unwrap();
    // Same-line UTF-16 astral character: bytes are not LSP columns.
    assert_eq!(position.line, 1);
    assert_eq!(
        position.character as usize,
        SOURCE.lines().nth(1).unwrap()[..usage + 2 - SOURCE.find('\n').unwrap() - 1]
            .encode_utf16()
            .count()
    );
    let (hover_origin, hover) = reply(&mut session, QueryKind::Hover, &uri, position, &doc);
    let QueryReply::Hover(Some(hover)) = hover else {
        panic!("clangd did not return a hover");
    };
    assert!(hover.contents.contains(VALUE), "hover: {hover:?}");
    assert!(
        hover.contents.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|v| v == "int"),
        "hover lacks the actual initial type: {hover:?}"
    );

    let (definition_origin, definition) =
        reply(&mut session, QueryKind::Definition, &uri, position, &doc);
    let QueryReply::Definition(definition) = definition else {
        panic!("clangd did not return typed definition locations");
    };
    let location = definition.unambiguous_location().expect("one current-file definition");
    let target = session.definition_target(&definition_origin, location, &doc).unwrap();
    assert_eq!(target, declaration..declaration + VALUE.len());
    let (refs_origin, refs) = reply(&mut session, QueryKind::References, &uri, position, &doc);
    let QueryReply::References(refs) = refs else {
        panic!("clangd did not return typed references");
    };
    assert_eq!(refs.blocked_external, 0);
    assert_eq!(refs.invalid_count, 0);
    assert!(!refs.truncated);
    let mut targets = refs.locations.iter()
        .map(|location| session.definition_target(&refs_origin, location, &doc).unwrap().start)
        .collect::<Vec<_>>();
    targets.sort_unstable();
    assert_eq!(targets, [declaration, usage]);

    // Change the type only in the editor, not on disk. Actual hover must
    // reflect the unsaved revision and older responses must be unusable.
    doc.replace_bytes(0..3, "long").unwrap();
    assert!(!session.reply_is_current(&hover_origin, &doc));
    assert!(session.definition_target(&definition_origin, location, &doc).is_err());
    let updated_position = Position::from_byte(&doc, usage + 3).unwrap();
    assert!(session.request(QueryKind::Hover, &uri, updated_position, &doc).is_err());
    let second = session.did_change(&uri, &doc).unwrap();
    assert!(second > first);
    let (_, updated) = reply(&mut session, QueryKind::Hover, &uri, updated_position, &doc);
    let QueryReply::Hover(Some(updated)) = updated else {
        panic!("clangd did not return updated hover");
    };
    assert!(updated.contents.contains(VALUE));
    assert!(
        updated.contents.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|v| v == "long"),
        "real server did not reflect unsaved type change: {updated:?}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), SOURCE);

    session.did_close(&uri).unwrap();
    assert!(session.document_version(&uri).is_none());
    session.shutdown().unwrap();
    assert!(matches!(
        event(&mut session, |e| matches!(e, SessionEvent::Closed { .. })),
        SessionEvent::Closed { success: true }
    ));
}

fn semantic_batch(session:&mut LocalSession,uri:&str,doc:&Document)->fe_lsp::SemanticTokensBatch{
    let id=session.request_semantic_tokens_full(uri,doc).expect("clangd full semantic token query");
    let until=Instant::now()+Duration::from_secs(22);
    loop {
        if let Some(event)=session.poll(){
            assert!(!matches!(event,SessionEvent::Closed{..}|SessionEvent::Failed(_)),"{event:?}");
        }
        if let Some(response)=session.take_semantic_tokens_response(){
            assert_eq!(response.id,id);
            let job=response.outcome.expect("actual clangd full semantic token payload");
            assert!(session.semantic_job_current(&job,uri,doc));
            let batch=job.decode().expect("validated actual clangd full semantic token data");
            assert!(session.semantic_tokens_current(&batch,uri,doc));
            return batch;
        }
        assert!(Instant::now()<until,"clangd semantic request timed out");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "opt-in real reviewed Apple clangd, semantic tokens on synthetic file only"]
fn actual_clangd_full_semantic_tokens_on_current_shared_cpp_source(){
    let selected=reviewed_clangd();
    let temp=tempfile::Builder::new().prefix("fe-real-semantic-clangd-").tempdir().unwrap();
    let path=temp.path().join("semantic.cpp");
    const NAME:&str="fe_semantic_value";
    const SOURCE:&str="const int fe_semantic_value = 7;\nint fe_semantic_use() { /*😀*/ return fe_semantic_value; }\n";
    fs::write(&path,SOURCE).unwrap();
    let path=path.canonicalize().unwrap();
    let uri=fixture_uri(&path);
    let mut doc=Document::from(SOURCE);
    let mut session=LocalSession::start_with_timeouts(selected,Timeouts{
        initialize:Duration::from_secs(15),request:Duration::from_secs(15),shutdown:Duration::from_secs(5)
    }).expect("reviewed native clangd start");
    event(&mut session,|e|matches!(e,SessionEvent::Ready(_)));
    assert!(session.semantic_tokens_legend().is_some(),"{:?}",session.semantic_tokens_unavailable_reason());
    // Print only already validated bounded provider metadata, never the raw
    // InitializeResult or any document/private configuration. Distinguish
    // numeric legend slots from distinct names (clangd has aliases).
    let legend=session.semantic_tokens_legend().unwrap();
    let types=(0u32..256).map_while(|i|legend.token_type(i)).collect::<Vec<_>>();
    let distinct=types.iter().copied().collect::<std::collections::BTreeSet<_>>().len();
    println!("negotiated clangd semantic legend: {} slots, {distinct} distinct type names",types.len());

    assert!(session.request_semantic_tokens_full(&uri,&doc).is_err());
    session.did_open(uri.clone(),"cpp",&doc).unwrap();
    let first=semantic_batch(&mut session,&uri,&doc);
    let ranges=|batch:&fe_lsp::SemanticTokensBatch,text:&str,name:&str|{
        let mut actual=batch.all().iter().filter(|token|&text[token.bytes.clone()]==name)
            .map(|token|(
                token.bytes.start,
                batch.legend().token_type(token.token_type).unwrap_or("").to_owned(),
                batch.legend().token_modifiers(token.modifier_bits).map(str::to_owned).collect::<Vec<_>>()
            )).collect::<Vec<_>>();
        actual.sort_by_key(|entry|entry.0);
        assert_eq!(actual.iter().map(|entry|entry.0).collect::<Vec<_>>(),
            [text.find(name).unwrap(),text.rfind(name).unwrap()]);
        assert!(actual.iter().all(|entry|entry.1=="variable"),"unexpected clangd classification: {actual:?}");
        println!("actual clangd variable token spans/classifications: {actual:?}");
    };
    ranges(&first,SOURCE,NAME);
    let updated=SOURCE.replace(NAME,"fe_semantic_renamed");
    doc.replace_bytes(0..SOURCE.len(),&updated).unwrap();
    assert!(session.request_semantic_tokens_full(&uri,&doc).is_err());
    assert!(!session.semantic_tokens_current(&first,&uri,&doc));
    session.did_change(&uri,&doc).unwrap();
    let second=semantic_batch(&mut session,&uri,&doc);
    ranges(&second,&updated,"fe_semantic_renamed");
    assert!(!session.semantic_tokens_current(&first,&uri,&doc));
    assert_eq!(fs::read_to_string(&path).unwrap(),SOURCE);
    session.did_close(&uri).unwrap();
    assert!(!session.semantic_tokens_current(&second,&uri,&doc));
    session.shutdown().unwrap();
    assert!(matches!(event(&mut session,|e|matches!(e,SessionEvent::Closed{..})),SessionEvent::Closed{success:true}));
}
