# Shared edit history and line commands

Source revision: Code - OSS 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d (the pinned local reference).
Relevant files: `src/vs/editor/browser/editorExtensions.ts` (Undo and Redo),
`src/vs/editor/contrib/linesOperations/browser/{linesOperations,copyLinesCommand,moveLinesCommand}.ts`,
and `src/vs/editor/common/model/pieceTreeTextBuffer/pieceTreeTextBufferBuilder.ts`.
The translated command fixtures and MIT notice are in `crates/fe-editing` and `docs/parity/CODE-OSS-LICENSE.txt`.

The editable text is stored in one `fe_buffer::Document` per working copy. For small files, the native text widget still needs a contiguous UTF-8 mirror. During a widget input batch, `widget_edit.rs` records the unchanged prefix and suffix and updates only that mirror. After the widget returns, it applies the narrow combined replacement to the canonical document as *one* undo entry. Deleting the selected text and inserting pasted text are not two independent undo stops. Idle frames don't diff or copy the document in this adapter. The widget's own whole-string history is cleared, not consulted for document Undo/Redo; the toolkit can still allocate temporary text while drawing. This is not proof of lower total application memory or full Monaco input parity.

The Rust input driver records the directed scalar selection around an edit and restores it through the canonical undo command. Undo/redo of programmatically invoked operations does not write a file unless Save is separately requested. The underlying history is bounded; this is not infinite undo, persistent undo or full typing-time coalescing parity.

Line operations route through the command resolver and act on current selections, not the system keyboard. Delete Line (Shift+Cmd/Ctrl+K), Move Line Up/Down (Alt+Up/Down), and Copy Line Up/Down (Shift+Alt+Up/Down; add Ctrl on Linux) use the pinned action identifiers. Copy and move preserve actual byte content, Unicode and line separators, and group their affected selections into one undo operation. Language-specific reindentation during movement is not implemented. A regular file supports multiple occurrence selections; large editable files currently support the primary selection.

The LF/CRLF status indicator describes the working copy's preferred **new** line separator. It uses the pinned factory's rule: CR or CRLF on more than half the physical line endings selects CRLF, otherwise LF; no endings uses the platform default. Existing mixed separators are preserved on open; Fe Code does not silently normalize a whole document. Ordinary small-file widget input normalizes only the inserted payload to this preference and rejects mutations that would split a CRLF pair. LF-only, CR-only, and mixed source bytes outside the edit survive untouched. A large virtual editor uses the preference for Enter; further input parity, whole-file EOL conversion commands and per-file overrides remain separate work.

Both the regular and virtual editor stage a bounded, underlined IME preedit and expose a caret rectangle without changing the saved model. An accepted commit is a normal canonical edit. Synthetic egui tests cover Japanese/Indic input, the macOS Disabled→Commit→Disabled sequence and a single Undo. The display is an anchored mark, not full preedit line reflow. Physical keyboards and candidate windows have not been verified. Linux native IME is not supported by this pinned egui-winit backend.

For the regular layout, a lone CR projects to a single LF *in the galley only*. Scalar/byte indices and style ranges stay aligned; Copy/Cut use the original text bytes. The actual regular text painter can draw distinct views of a shared working copy with one input owner per frame. The extra view is passive and cannot edit, copy or consume a second keyboard batch. This surface contract alone is **not** the full live split editor workflow.

An immutable older private kit is not retroactively updated by these source changes. Use the release ledger and source revision for actual verification evidence.
