//! Bounded local LSP primitives and an explicitly selected native executable
//! session. No automatic server discovery, shell launch, or server-driven edits.
#![forbid(unsafe_code)]
mod diagnostics;
mod protocol;
mod session;
mod query;
mod semantic;
pub use semantic::{Batch as SemanticTokensBatch, DecodeJob as SemanticTokensDecodeJob, Failure as SemanticTokensFailure, Legend as SemanticTokensLegend, Response as SemanticTokensResponse, Token as SemanticToken, decode_full as decode_full_semantic_tokens};
pub use query::{PeekExcerpt,PeekLine,NavigationCapabilities,NavigationProvider,AtomicFormat,FormatLocation,FormatOptions,FormatPlan,FormatSide,AtomicFix,FixActions,FixItem,FixLocation,AtomicRename,PreparedName,RenameEdits,RenameLocation,RenameTarget,parse_prepared_rename,parse_workspace_rename,valid_rename_name,Parameter,Signature,SignatureHelp,CompletionBlock,CompletionDisplay,CompletionEdit,CompletionItem,DefinitionDisplay,DefinitionLocation,DocumentSymbol,DocumentSymbolDisplay,HoverDisplay,QueryFailure,QueryReply,ReplyOrigin};
pub use session::{ApprovedServer, LocalSession, QueryKind, ServerCapabilities, SessionError, SessionEvent, SessionState, SyncKind, Timeouts};

pub use diagnostics::{
    Diagnostic, DiagnosticCode, DiagnosticStore, Position, PublishDiagnostics, PublishOutcome,
    Range, StoreError,
};
pub use protocol::{read_message, write_message, Error, Message, RequestId, RpcError};

/// In-process identity for the exact immutable text state of a live editor.
/// A replacement buffer never inherits an approval, even if the path and all
/// bytes match. Undo returns to a previous revision of the *same* buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedRevision {
    instance: u64,
    revision: u64,
}

impl SharedRevision {
    pub fn of(doc: &fe_buffer::Document) -> Self {
        Self { instance: doc.instance_id(), revision: doc.revision() }
    }
}

/// Request ID reuse between server sessions is a transport responsibility.
/// Only the mandatory UTF-16 position encoding is advertised in this phase.
pub fn initialize(id: RequestId) -> Message {
    Message::Request {
        id,
        method: "initialize".into(),
        params: Some(serde_json::json!({
            "processId": null,
            "rootUri": null,
            "capabilities": {
                "general": {"positionEncodings": ["utf-16"]},
                "textDocument": {
                    "semanticTokens": semantic::client_capabilities(),
                    "publishDiagnostics": {"versionSupport": true},
                    "hover": {"contentFormat": ["plaintext"]},
                    "completion": {"completionItem": {
                        "snippetSupport": false,
                        "commitCharactersSupport": false,
                        "documentationFormat": ["plaintext"],
                        "insertReplaceSupport": false
                    }},
                    "definition": {"linkSupport": true},
                    "declaration": {"linkSupport":true},
                    "typeDefinition": {"linkSupport":true},
                    "implementation": {"linkSupport":true},
                    "formatting":{"dynamicRegistration":false},
                    "codeAction":{"dynamicRegistration":false,"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix"]}},"isPreferredSupport":true,"disabledSupport":true},
                    "rename": {"prepareSupport":true,"honorsChangeAnnotations":false},
                    "signatureHelp": {"contextSupport":true,"signatureInformation":{"documentationFormat":["plaintext"],"parameterInformation":{"labelOffsetSupport":true},"activeParameterSupport":true}},
                    "references": {},
                    "documentSymbol": {"hierarchicalDocumentSymbolSupport":true,
                        "symbolKind":{"valueSet":[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26]}}
                },
                "workspace": {"applyEdit": false,"workspaceEdit":{"documentChanges":true,"resourceOperations":[]}}
            },
            "clientInfo": {"name": "Fe Code", "version": env!("CARGO_PKG_VERSION")}
        })),
    }
}
