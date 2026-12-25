# fe-selection

Native checked multi-cursor model for Fe Code. It imports no UI or platform input.
All stored endpoints are original UTF-8 byte boundaries (including direction);
scalar conversions and CRLF-interior validation are delegated to fe-buffer.
The first selection is primary. Other selections are creation-ordered, and
normalization removes duplicates and merges overlaps, including touching collapsed
carets but not touching nonempty selections.

- `SelectionSet::new / set / add / retain_primary`: explicit state transitions.
  A set checks the document instance as well as revision and monotonic change
  epoch (including undo+redo). Reopened copies cannot reuse a set. Refresh it from
  checked positions before editing, rather than apply stale edits.
- `select_next / select_previous / select_all`: bounded literal match using
  fe-find, explicit case/whole-word/wrap options, wrap skips already selected
  spans. At a lone caret a first invocation expands the word, then the session
  searches case-sensitive whole words; mixed collapsed selections expand in place.
  Nonmatching explicit selections are preserved rather than inventing a shared query.
- `replace_all / paste_in_document_order / delete_backward / delete_forward`:
  an atomic grouped transaction over one checked old span into the rope; one text
  undo/redo in fe-buffer. Pasted pieces are assigned in document order, preserving
  primary cursor identity even if it was created last in document order.
  Backspace/delete at empty carets removes a whole extended grapheme cluster, including CRLF as one line ending.
  Any newly synthesized CRLF-interior caret is moved past its LF.
  EditReceipt gives source/destination revisions and selections for UI undo-caret
  bookkeeping. Limits are checked before mutation. No file, clipboard or shell I/O.

## Source provenance and scope

Pinned local MIT Code-OSS commit
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:

- `src/vs/editor/common/core/selection.ts`: orientation model.
- `src/vs/editor/common/cursor/cursorCollection.ts`: normalization rules
  (always-merge mode, earliest surviving identity, last addition influences direction).
- `src/vs/editor/contrib/multicursor/browser/multicursor.ts`: selected-word
  expansion, next/previous match, selection ownership, primary retention.
- `src/vs/editor/contrib/multicursor/test/browser/multicursor.test.ts`:
  10 adapted behavioral fixture groups (reverse-order paste #2205, cancel
  primary #8817, multiline and CRLF #23541, touching ranges #6661,
  collapsed-word expansion in one/multiple selections, case-insensitive #20651,
  case/whole-word selection preferences). Tests run against real document edits,
  with original text and expected line/UTF-16 columns translated to zero-based
  checked byte offsets. Additional tests exercise Unicode, stale revisions,
  CRLF synthesis, resource limits, and reference-equivalence randomized groups.

The upstream notice is retained verbatim in LICENSE-Code-OSS.txt. This is a
small Rust behavioral port, not the entire Code-OSS cursor/view model or full
multi-cursor parity. In particular: no rectangular/column selection, cursor
tracking markers across arbitrary external operations, movement on visual rows,
IME composition, grapheme-aware selection expansion, auto-indent or completion action
grouping, editor-specific language word regex, dynamic Find-widget mode, or
merge-disabled behavior. Whole-word expansion uses the default separator set
instead of a configurable language word regex; previous mixed-empty behavior
expands the empty words in place like next. Search uses the bounded global
leftmost nonoverlapping literal matches, not a full model search session;
overlapping matches cannot replace partially selected spans.
Limits: 1,024 cursors; 4 MiB old and new contiguous group spans (including
unchanged gaps), so the existing 16 MiB undo budget can record one group;
16 MiB occurrence document / fe-find 4 KiB query and 10,000 search-hit caps.
Commands beyond these limits report a refusal instead of a partial edit or
unacknowledged fallback. No claims about all large-file cursor performance.
