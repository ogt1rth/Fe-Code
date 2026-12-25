# Fe Code syntax service

The Rust engine uses official pinned Tree-sitter grammar and highlighting
queries, with generated native parser dependencies. These provide actual
syntax-aware multiline comments and strings instead of regular-expression
colouring. It is not the Code-OSS TextMate implementation. It does not claim
scope, theme, semantic-token, extension or embedded-language parity.

API: keep one Highlighter per editor; call
`highlight(Language::from_path(path), text)` for cached, ordered UTF-8 byte
ranges. Every byte is covered by one token, even when plain or beyond a budget.
Read `outcome()` to distinguish complete, disabled, limited and unavailable.
Exact source-prefix/length comparisons prevent stale tokens when editing;
changed text is parsed afresh within the budget (not yet incremental parsing).
The whole parsed prefix retains newline context; LF, CRLF, and CR are
recognized, with standalone CR normalized to LF only in the grammar input
so the returned byte offsets remain unchanged. At most 64 KiB, 2,048 lines,
8 KiB per line and 32,768 token spans (plus one plain remainder) are accepted;
lines beyond an over-budget line are also left plain to avoid incorrect
multiline state. There is no claim of deterministic hard wall-time limits;
UI consumers should prefer asynchronous highlighting and avoid flattening a
large rope solely to highlight it. File associations do not inspect disk.

Reference behavior: Code-OSS revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
language contributions from `extensions/rust/package.json`,
`extensions/typescript-basics/package.json`,
`extensions/javascript/package.json`, `extensions/python/package.json`,
`extensions/json/package.json`. Fe maps these common extensions/filename
associations to Rust, TS/TSX, JavaScript, Python, JSON and plain. Case-insensitive
extensions; no settings override, glob/shebang association, dedicated
JSONC/JSONL/snippets mode. JSONC currently gets JSON grammar's comment syntax
support, not a validator. JSX is supported by JavaScript and TSX parsers.

The upstream behavior of skipping overlong lines is described in
`src/vs/editor/common/config/editorConfigurationSchema.ts` and tested in
`src/vs/editor/standalone/test/browser/monarch.test.ts` (#3025). The pilot uses
different conservative byte limits; see budget tests. No upstream grammar
assets were copied. Third-party grammar code comes from pinned MIT crates;
review their exact dependency notices before release.
