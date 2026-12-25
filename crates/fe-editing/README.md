# Fe Code editing commands

Line indentation/outdent and line-comment actions operate on checked UTF-8
byte selections (conversion to/from Unicode scalar carets provided).
A selection ending at column zero of the subsequent line excludes that line.
Tabs and indentation stops are calculated from leading ASCII spaces/tabs.
Indenting multiple lines skips empty lines; a single selected empty line can
be indented. Comment toggle removes existing leading markers only when all
nonblank selected lines are commented, otherwise aligns inserted markers
at the minimum indentation stop. It supports configurable explicit ASCII
markers, optional separator and empty-line behavior, and Rust/JS/TS/TSX/Python/
JSON built-in markers. CRLF/CR/LF are preserved. Commands assemble a bounded
contiguous replacement and apply it once, so one undo restores all changed
lines. Selection direction and tracked endpoint affinity are retained.

Bracket matching uses a bounded complete fe-syntax tokenization and skips
comment/string/quoted-property/invalid spans in recognized languages. If the
error-tolerant capture stream fails to classify a quote or comment delimiter,
the command conservatively refuses a bracket match and pairing context becomes
unknown; incomplete code is not treated as definitely outside a string. It prefers the bracket
at/before the cursor, then the nearest enclosing or next well-nested pair,
with a conservative no-match for malformed pairs. Beyond the tokenization
budget a known language does not get imaginary matches. Plain text uses raw
basic brackets; unknown semantic/embedded language handling is not provided.

Pairing supports a single character from the built-in language configuration
subset, including wrap selection, contextual auto-close-before for known
code/string/comment regions and quote word guards. Only generated closers
may be overtyped or deleted along with their opener. Per-document tracking
can replay one known forward edit using document history metadata; undo/redo,
missed mutation epochs and unrecorded edits clear markers. Call observe each
input frame and clear markers when changing tabs/performing compound actions.
Unknown syntax context does not auto-insert pairs. Limits: 1 MiB touched bytes,
8192 lines, 16 MiB resulting document, 64 KiB maximum bracket scan, 256 tracked
pairs per document.

Sources: MIT Code-OSS revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
`src/vs/editor/common/commands/shiftCommand.ts`,
`src/vs/editor/contrib/comment/browser/lineCommentCommand.ts`,
`src/vs/editor/contrib/bracketMatching/browser/bracketMatching.ts`,
`src/vs/editor/common/cursor/cursorTypeEditOperations.ts`,
`src/vs/editor/common/languages/supports/characterPair.ts`, and the built-in
language configuration files in extensions/rust, javascript, typescript-basics,
python and json. Tests/code_oss_parity.rs adapts fixture inputs and selections
from the corresponding shiftCommand, lineCommentCommand, bracketMatching and
controller/cursor tests (including #9503, #1120, #183, #1772, #61070, #37315,
#118270); source license retained in LICENSE-Code-OSS.txt.

This subset is not full Monaco behavior: language-specific onEnter rules and
block comments, automatic multi-character pair insertion, semantic/embedded
language qualification, multicursor, decorated range stickiness parity,
grapheme-aware deletion, completion-inserted pair tracking, IME, extension
settings overrides and all global keyboard bindings remain incomplete.

## Whole-line deletion

The bounded Delete Line action in line_operations.rs adapts pinned Code-OSS
src/vs/editor/contrib/linesOperations/browser/linesOperations.ts
(DeleteLinesAction) and its exact original tests in
src/vs/editor/contrib/linesOperations/test/browser/linesOperations.test.ts
(commit 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d; existing MIT notice).
The action accepts checked oriented selections, excludes an ordered
multiline terminal column zero, sorts and merges adjacent/overlapping
logical rows, and preserves the active UTF-16 column on the retained row
(clamping short lines and snapping a half-surrogate to its scalar start).
Deleting the last line removes its preceding terminator, not unrelated
content. The output collapses to document-ordered operation carets; duplicate
carets merge. Nested overlapping raw ranges preserve the complete union.
Mixed LF/CRLF/bare CR are retained outside deleted spans; a newly adjacent
CR and LF can join into one logical CRLF, in which case an interior caret
snaps past LF. The group is validated and committed as one bounded rope
replacement, preserving a single undo step. Source fixtures plus Unicode,
invalid-input, nested, CRLF and undo regressions are in tests/line_operations.rs.

## Copy and move lines

`copy_lines` and `move_lines` implement Up/Down whole-line actions
from the pinned Code-OSS MIT sources
`src/vs/editor/contrib/linesOperations/browser/copyLinesCommand.ts`
and `src/vs/editor/contrib/linesOperations/browser/moveLinesCommand.ts`
and the corresponding `linesOperations.ts` actions. Copy keeps directed
selections on the upper copy for Up and lower copy for Down, including the
excluded terminal-row column-zero boundary. Move rotates the selected
logical rows past one neighboring row, retaining UTF-16 selection columns.
Input/primary order and direction are retained, with identical output
selections deduplicated. Overlapping copy spans duplicate their union only
once; overlapping and adjacent move spans form one block, avoiding conflicting
edits. This explicit grouping is not a complete port of upstream multi-command
collision handling.

Copy uses the touched block's neighboring original terminator, or the document's
preferred newline when there is none. Move preserves positional line endings
while rotating row content. In unusual mixed CR/LF files, a newly inserted or
reordered separator may become CRLF to prevent neighboring empty rows merging
into one logical line. All commands use one bounded rope replacement with
the same limit and undo guarantees as Delete Line.

Move is the non-auto-indent variant (`shouldAutoIndent=false`): no language-
specific indentation, on-enter logic, or reindent strategy is implied. Tests
in `tests/line_operations.rs` adapt exact cases from
`src/vs/editor/contrib/linesOperations/test/browser/copyLinesCommand.test.ts`
and `moveLinesCommand.test.ts` (basic cases and #1322) with additional
multiselection, Unicode, CRLF, no-op, invalid/oversized and seeded mixed-EOL
reference comparisons. Existing LICENSE-Code-OSS.txt retains the source MIT
notice.
