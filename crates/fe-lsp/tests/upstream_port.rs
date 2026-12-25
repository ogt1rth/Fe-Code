// Copyright (c) Microsoft Corporation. All rights reserved.
// Licensed under the MIT License. See docs/parity/CODE-OSS-LICENSE.txt.
//
// Adapted regression scenarios from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d:
// src/vs/editor/test/common/core/positionOffsetTransformer.test.ts
//   getPosition and getOffset (one-based upstream -> zero-based LSP here;
//   out-of-document offsets deliberately rejected instead of extrapolated).
// src/vs/platform/markers/test/common/markerService.test.ts
//   changeOne override and changeOne/All clears (one store per isolated
//   server session here, not the upstream multi-owner MarkerService API).

use fe_buffer::Document;
use fe_lsp::{Diagnostic, DiagnosticStore, Position, PublishDiagnostics, PublishOutcome, Range};

#[test]
fn code_oss_position_offset_transformer_valid_offsets() {
    let text = "123456\nabcdef\nghijkl\nmnopqr";
    let doc = Document::from(text);
    let expected: Vec<_> = (0..4).flat_map(|line| {
        (0..=6).map(move |character| Position { line, character })
    }).collect();
    for (i, position) in expected.into_iter().enumerate() {
        assert_eq!(Position::from_byte(&doc, i).unwrap(), position);
        assert_eq!(position.to_byte(&doc).unwrap(), i);
    }
    assert!(Position::from_byte(&doc, text.len() + 1).is_err());
}

#[test]
fn code_oss_marker_replace_and_clear_preserve_other_owner() {
    let mut first = DiagnosticStore::new();
    let mut second = DiagnosticStore::new();
    let doc = Document::from("a");
    let uri = "file:///path/only.cs";
    let marker = Diagnostic {
        range: Range {
            start: Position { line: 0, character: 0 },
            end: Position { line: 0, character: 1 },
        },
        severity: Some(1),
        code: None,
        source: None,
        message: "fixture".into(),
    };
    let set = |store: &mut DiagnosticStore, markers| {
        assert_eq!(
            store.publish(PublishDiagnostics {
                uri: uri.into(), version: Some(1), diagnostics: markers,
            }, &doc).unwrap(),
            PublishOutcome::Applied
        );
    };
    first.open(uri.into(), 1).unwrap();
    second.open(uri.into(), 1).unwrap();
    set(&mut first, vec![marker.clone()]);
    set(&mut second, vec![marker.clone()]);
    assert_eq!(first.diagnostics(uri).unwrap().len(), 1);
    assert_eq!(second.diagnostics(uri).unwrap().len(), 1);
    set(&mut first, vec![marker.clone(), marker]);
    assert_eq!(first.diagnostics(uri).unwrap().len(), 2);
    assert_eq!(second.diagnostics(uri).unwrap().len(), 1);
    set(&mut first, vec![]);
    assert_eq!(first.diagnostics(uri).unwrap().len(), 0);
    assert_eq!(second.diagnostics(uri).unwrap().len(), 1);
    set(&mut second, vec![]);
    assert_eq!(first.diagnostics(uri).unwrap().len(), 0);
    assert_eq!(second.diagnostics(uri).unwrap().len(), 0);
}
