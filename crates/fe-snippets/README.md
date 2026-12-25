# Native Fe Code snippets (explicit local catalog)

This crate adapts the following MIT-licensed Microsoft Code OSS sources from
the pinned checkout revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:

- `src/vs/workbench/contrib/snippets/browser/snippetsFile.ts`: JSONC entry
  structure, one-level groups, string/array prefix and body, scoped language
  selection, default scope precedence, dotted language fallback.
- `src/vs/workbench/contrib/snippets/browser/snippetCompletionProvider.ts`:
  case-insensitive prefix and ordered-character completion concept.
- `src/vs/editor/contrib/snippet/browser/snippetParser.ts`: literal escapes,
  numeric/complex placeholders, escaped choices, first nonempty default
  inheritance and positive tabstop order followed by final index zero.
- `src/vs/editor/contrib/snippet/test/browser/snippetParser.test.ts`:
  adapted repeated placeholder/default/choice/order expectations.
- `src/vs/workbench/contrib/snippets/test/browser/snippetFile.test.ts`:
  adapted language scope and dotted fallback expectations.

The original upstream copyright and MIT license are in
`UPSTREAM-LICENSE.txt`. Parsing, bounded expansion, and range calculations
are independent native Rust implementations.

## Use

- `Catalog::parse_jsonc(text, default_scopes)`: supply an explicitly chosen
  JSONC string. Does not read any profile or workspace file.
- `catalog.suggest(language, query)`: exact prefix, starts-with, then
  ordered abbreviation matches. Missing scope is global. File templates
  appear only in `suggest_file_templates`. These are picker suggestions,
  not edits saved into a working file or automatic insertion triggers.
- `snippet.expand()` / `expand(template)`: return expanded text and groups
  of tabstop spans. The group contains every repeated occurrence, including
  nested defaults and choices. Spans include UTF-8 byte, Unicode scalar,
  and UTF-16 ranges. Positive indices sort numerically; generated/explicit
  index zero is last.
- `Expansion::plan_insert(document, explicit_byte_range)`: return an
  inert replacement and document-relative tabstop ranges. Valid UTF-8
  boundaries are required; splitting CRLF is rejected. Inserted LF lines
  follow a uniformly CRLF/CR document. The editor must compare its
  current revision and apply the explicit plan in its own undo transaction.
- `TabstopSession` exposes current/next/previous metadata, no automatic
  document mutation. Live mirrored edits, selection tracking after
  arbitrary edits, indentation adjustment, choice UI and snippet history
  remain integration work.

All named variables (including clipboard, selection, current file, date,
environment and unknown variable names), transforms, and path-scoped
include/exclude entries are explicitly unsupported. Unsupported or malformed
catalog entries are omitted with a diagnostic, not silently run or
inserted. Shell/code-looking text is only inert string content. The only filesystem access is through the explicitly selected local catalog
reader. There is no network request, command execution, or automatic user
profile discovery in this crate.

Limits: 512 catalog entries, 32 prefixes/scopes per entry, 64 KiB template,
256 KiB expanded snippet, 32 recursive depth, 4096 parsed nodes, 2048
expanded placeholder occurrences, 64 choices, 256 suggestions, 16 MiB
document. Invalid or recursive snippets reject rather than attempting every
upstream malformed-input recovery behavior. Completion anchoring/ranking is
a local picker subset, not Code OSS's contextual completion engine parity.

## Actual source catalogs and native picker

`Catalog::bundled()` uses all 15 pinned desktop Code-OSS snippet catalog
paths covering all 17 contributed language IDs: Batch, CoffeeScript, C, C#,
C++, F#, Groovy, HTML, Java, JavaScript/React, Markdown, PHP, Swift,
TypeScript/React and Visual Basic. Their original MIT-declared extension
manifests, filenames and SHA-256 digests are preserved under `upstream/`.
The separate `fe-textmate/upstream` tree preserves matching Code-OSS
third-party notices and component registrations (including TextMate
contributors). Those notices and original MIT attribution must accompany
redistribution. The older seven-catalog gate contained 56 supported and
48 excluded entries. The wider catalog is still subject to the same
unsupported-entry diagnostics, not blanket compatibility. `Catalog::load_file()` additionally reads a bounded,
explicitly selected UTF-8 regular file; it never scans the user's profile.
On Unix, the final file is opened with no-follow/nonblocking flags and
verified regular before reading. No network, command execution, file writes,
or automatic profile discovery occurs.

The native Insert Snippet panel binds the chosen editor revision and scalar
selection, requires an explicit selection of an available entry, supports an
explicit file-import dialog, and performs the replacement as one undoable
edit. Tab/Shift+Tab select placeholder groups, tracking net edits within the
active primary span against a persistent rope snapshot and cancelling on
unrelated/stale edits. File templates require a selected whole document.
Live mirrored edits and choice menus are not implemented; first defaults and
choice metadata are preserved by expansion. The local picker supports
language filtering, not full IntelliSense, dynamic variables or transforms.
