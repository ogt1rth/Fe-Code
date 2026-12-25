# Fe Code: current-document Outline
An actual local Tree-sitter syntax provider for the currently selected editable
buffer: no network, shell, editor-extension host, filesystem traversal, opened
files, or source execution. It uses the same grammar versions and language IDs
as `fe-syntax`; the highlighting crate's private Tree-sitter highlighter does
not expose its tree, so this bounded parse is separate and only requested on
buffer/document/language changes, not each paint. Inputs over 64 KiB have no
outline. A parse uses cooperative cancellation and a 120 ms deadline;
traversal also caps visited nodes (32,768), tree depth (256), symbols (1,024)
and individual source label length (512 bytes). Limits and parser recovery are
reported explicitly; no guessed placeholders for unsupported symbols.

Supported syntax subset:
- Rust modules, named structs/unions and fields, enums and variants, traits,
  impl blocks and methods, named functions/declarations, constants/statics,
  type aliases, and named macro definitions.
- JavaScript/TypeScript/TSX named functions/classes/methods, class fields,
  interfaces/type aliases/enums/namespaces, identifier variable declarations,
  named arrow/function/class bindings and nested named object properties.
- Python named classes/functions/methods/decorated definitions, simple
  module/class assignments and type aliases.
- JSON object keys nested by containment (literal quoted spellings, not decoded).
  The JSON grammar may recover around JSON-with-comments syntax.
- Plaintext/other grammars are unsupported. Not every syntactic construct is
  recognized: e.g. anonymous expressions, dynamic member names, arbitrary
  destructuring, local variable declarations, semantic extension symbols and
  cross-file or workspace symbols are outside this subset.

A snapshot is scoped to path, language, document revision, mutation epoch,
length, and complete exact input bytes. It does not read the path. Input
captures only bounded text and can be sent to a worker. Results are in source
order, with unique per-parse IDs, parent/depth, full enclosing range and
separate identifier/key range. Offsets are half-open UTF-8 bytes and zero-based
logical-line/UTF-16 columns exactly as `fe-buffer` converts them (LF, CRLF,
standalone CR). Control/bidi formatting characters in display labels are
escaped without changing the underlying selection bytes. Duplicate names
remain distinct. The navigation method refuses a result from another parse,
another path or language, an edited or undone revision, and an unrelated
same-epoch buffer with differing bytes; it returns the checked name range,
never opens a file. A cancelled worker publishes no rows.

## Source-derived behavior and attribution
Pinned local MIT Code-OSS revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:
- `src/vs/editor/common/languages.ts`: `DocumentSymbol` kind/name/full
  range/selection range/children contract.
- `src/vs/editor/contrib/documentSymbols/browser/outlineModel.ts`:
  distinct IDs for colliding names, hierarchical containment, deepest
  enclosing symbol, cancellation and model-revision-scoped caching.
- `src/vs/editor/contrib/documentSymbols/test/browser/outlineModel.test.ts`:
  cache vs new version, cancelled reply must build no outline tests
  adapted to local current-buffer snapshots. These are not an assertion of
  the full upstream extension-provider cache implementation.
- `src/vs/workbench/contrib/outline/browser/outlinePane.ts`:
  selecting a symbol reveals its declaration selection; optional follow
  cursor is distinct from selecting an outline symbol.
- `src/vs/workbench/contrib/outline/browser/outlineViewState.ts`:
  default source position order.
- `src/vs/workbench/contrib/outline/browser/outline.contribution.ts`:
  Outline as collapsible Explorer view, initial view collapsed.
- `src/vs/base/common/codiconsLibrary.ts`: symbol icon names/mappings for
  native presentation; Codicons license handled by application's assets.

Copyright (c) Microsoft Corporation. All rights reserved. MIT license text
preserved at `docs/parity/CODE-OSS-LICENSE.txt`.
Rust grammar extraction, resource budgets and strict local navigation are
Fe Code implementations on that observable contract; not a port of the full
extension-host symbol providers, full outline filters/sort/accessibility,
marker decorations, workspace persistence, or breadcrumbs.
