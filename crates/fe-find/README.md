# Fe Code Find / Replace

This library implements a bounded native subset of the behavior from pinned
Microsoft Code OSS revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:

- `src/vs/editor/contrib/find/browser/findModel.ts` (selection-only Replace,
  navigation/wrap, static literal versus parsed regex replacement)
- `src/vs/editor/contrib/find/browser/replacePattern.ts` (escape and capture
  parsing, two-digit fallback, unmatched captures, case modifiers)
- `src/vs/editor/contrib/find/browser/replaceAllCommand.ts` (ascending edits,
  merging touching ranges)
- `src/vs/editor/common/model/textModelSearch.ts` (multiline pattern detection,
  LF normalization, whole-word boundary rules, zero-width progression)
- `src/vs/editor/common/core/wordHelper.ts` (default separators)
- `src/vs/editor/contrib/find/test/browser/replacePattern.test.ts` (adapted
  replacement regression expectations).

The original MIT notice is retained as `UPSTREAM-LICENSE.txt`. The native
engine uses Rust's bounded-memory `regex` crate, not JavaScript RegExp.
Look-around, backreferences in the search expression, and other unsupported
syntax return an explicit error. Rust regex Unicode character-class and
case-folding semantics are not identical to every ECMAScript regex; no
claim of complete regex-dialect equivalence is made.

## API

Compile `Finder::new(pattern, Options)` and call `find_all`,
`find_next`, `find_previous` or `replace_one` / `replace_all`
on a supplied immutable string. Options select regex/literal, match case,
whole word and wrap. A match contains original UTF-8 byte, Unicode scalar,
and UTF-16 offsets. CRLF searches are mapped back to the original bytes.
Regex multiline detection follows Code OSS's explicit newline/escape
heuristic, otherwise matching is line-by-line.

The editor's asynchronous match count captures an immutable rope snapshot
without flattening text on the UI thread. The worker may call
`find_all_cancellable` to abandon an obsolete query between regex traversal
steps. Cancellation returns an error rather than a misleading partial list.
A single regex call, offset conversion, or EOL normalization pass is not
forcibly interrupted; the existing text and regex limits still apply.
Complete cached results support indexed match navigation without rescanning.

Regex replacements support `\\n`, `\\t`, `\\\\`, `$$`, `$0`, `$&`, `$1` through
`$99`, and `\\u`, `\\U`, `\\l`, `\\L` on capture substitutions.
Nonregex replacements are literal. Unsupported replacement tokens remain
literal as in the adapted parser; named capture expansion and preserve-case
mode are not implemented. Case transformation consumes Unicode scalars
rather than UTF-16 code units. Existing EOL bytes remain unchanged except
where explicitly replaced; inserted newlines conform to a uniformly CRLF
or CR source.

Replace All is a complete inert plan or an error. It does not touch a
filesystem or execute commands. Match counts and edited ranges are recorded
separately because touching edits merge. The plan guards against stale
input via length and non-cryptographic hash; document callers must also
compare the editor revision. Caller owns undo/history transaction.

## Bounds and limits

- Pattern 4 KiB, document 16 MiB, compiled regex and DFA size 2 MiB each,
  nesting limit 64, at most 100 capture slots.
- At most 100,000 candidate matches per scan. Result listing contains at
  most 10,000 matches and an explicit truncated flag. Replace All rejects
  more than 10,000 matches rather than applying partially.
- Replacement pattern 64 KiB, output/edit plan bounded to 32 MiB.
- No hard wall-clock guarantee or mid-scan cancellation. A UI should
  offload counts from its frame loop; navigating/committing scans the
  bounded current snapshot. Search scopes, custom word separators,
  highlighting layers and exact ECMAScript parity are future work.

## Native widget integration

The companion `crates/fe-app/src/find_panel.rs` adapts the pinned Code OSS
`src/vs/editor/contrib/find/browser/{findWidget.ts,findWidget.css}`
controls and the `2026-dark.json` widget colors. It supplies real match case,
whole word, regex, previous/next and replace controls, counts cached by
tab/revision/query/options, and one background count worker at a time.
Only explicit replace actions edit the buffer. The app groups Replace All
into one enclosing buffer splice and refuses any splice larger than the
current buffer's 16 MiB undo allocation; this preserves a single undo step
without implementing arbitrary multi-edit rope transactions. Virtual large
files keep their rope-only representation, while a small editor mirror is
resynchronized after a changed splice. The current widget is integrated into
the native editor's panel flow, not a fully ported Monaco overlay.
