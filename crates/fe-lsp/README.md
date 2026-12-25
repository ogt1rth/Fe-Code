# Local language-server session

The original wire/diagnostic layer is now connected to an explicitly selected
native LSP executable. This is **not full VS Code language parity**. Real
third-party server compatibility, native UI entry-point tests, project-wide
language features, server installation, and integration with external workspace
configuration are still separate checks.

## Trust and document scope

- Only construct ApprovedServer after the user explicitly selects and reviews a
  trusted native executable. It resolves an absolute path, rejects scripts and
  nonregular/nonexecutable inputs, checks a native executable header, then
  revalidates file identity/metadata before launch. This check is not a signature,
  malware scan, or guarantee against a path race.
- No shell, PATH lookup, argument injection, registry download, or workspace
  settings based launch. The native child starts with cleared inherited
  environment, private temporary working directory, piped stdio and no root URI.
  No documents or workspace root are sent at initialization.
- The selected executable itself still runs with the user's OS permissions.
  It can use network, files, or spawn other processes. Fe Code does not assert
  sandbox confinement or kill unrelated/descendant processes; it supervises
  and reaps the exact direct child it started.
- did_open and did_change transmit document text plus its URI when invoked.
  Caller must first obtain explicit approval for that document/revision. The
  app-side panel uses separate Launch, Share, and Send latest revision actions;
  hiding, opening or switching tabs never transmits text automatically.
- No inbound server request is executed: workspace edits, registration,
  configuration, arbitrary tool or command requests are rejected. Outgoing
  queries are limited to advertised hover, definition, completion, references,
  and document symbols; the app does not automatically apply their content.

## Resource and lifecycle limits

- 8 KiB header, 4 MiB UTF-8 frame; eight queued inbound messages and eight
  serialized outbound frames. A full inbox or invalid stream fails closed.
  Outbox saturation returns an error rather than blocking paint.
- 512 KiB per shared document, 8 MiB aggregate current document text;
  diagnostic store also enforces its separate document/row/text ceilings.
- Full synchronization sends the document text. Incremental synchronization
  trims the common prefix and suffix and sends one UTF-16 range against the
  last queued document, preserving Unicode scalars and CRLF boundaries.
  Multiple edits between updates share one replacement. Session versions are globally
  increasing independent of buffer undo revisions. Exact synchronized text
  is retained for incremental diffs; a local buffer identity/revision guards
  replies. A replacement buffer at the same path with identical bytes needs
  explicit synchronization and a fresh LSP version. The panel and Problems
  model do not retain separate whole-text copies for this check. Unversioned
  diagnostics are ignored.
- Initialize and shutdown have independent supervisor deadlines; request
  timeouts cancel a pending request and discard late replies. Child exit and
  pipe errors close the session. Drop asynchronously requests cancellation.
  Server subprocess stdout is parsed off-thread; API calls should still be
  made from a controlled UI/service loop rather than on every keystroke.
- Supported scopes are intentionally conservative: no workspace import,
  external commands, arbitrary backend calls, dynamic registration, pull
  diagnostics or alternate position encodings.

## Reproducible controlled tests

```sh
cargo test -p fe-lsp --features fixture-server --locked --jobs 2
```

The feature-gated synthetic native fixture binary is only built for this
explicit test configuration. It does not run a third-party server or project
commands. Four process tests exercise selection/revalidation, real stdio
initialize/initialized, incremental sync and diagnostics, stale-version
filtering, rejected server requests, hover response, request timeout,
server exit, an initialization timeout independently of UI polling, and
graceful shutdown. Thirteen earlier wire/diagnostic tests cover Unicode,
frames/limits and source-derived regression scenarios. All seventeen passed in
an isolated offline build on the current Intel macOS environment. This is not
evidence of actual rust-analyzer or another third-party server working.

Reference: [LSP 3.17](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/).

## Typed current-document replies

`SessionEvent::Response` now includes the exact `ReplyOrigin` (URI, LSP
version, request position and query kind), with `QueryReply` instead of
arbitrary raw JSON. `reply_is_current` validates the exact synchronized text
before showing or using a reply. Completion edits and definitions also carry a
private original context binding, so an older proposal cannot be relabeled
with another version or caret.

- Hover: bounded plain literal display text, including MarkupContent and
  MarkedString arrays; no active links, HTML, command URIs or markdown
  interpretation. Optional range is checked against UTF-16 and request position.
- Completion: ordinary arrays/lists, up to 256 display entries and 512 KiB
  aggregate display/proposal text; plain, bounded, single-line replacement
  whose range contains the request caret. Items with commands, additional
  edits, snippets, insert/replace alternatives or complex list defaults are
  display-only with a reason. No resolve request or commit-character automation.
  An omitted text edit proposes plain insertion at the exact query position.
  A proposal must be accepted by an explicit user action through the editor's
  ordinary undoable operation; the library never edits a buffer.
- Definition and references: at most 128 location entries, valid ranges in
  exactly the shared URI only; no external URI or unshared-file path is returned
  as a navigation target. Definitions accept LocationLink selections contained in
  their target range; references accept ordinary Location arrays only. Use
  **References** in Language Services after explicitly sharing the current file.
- **Document Symbols** requests the shared document's server-provided outline,
  without a position or workspace URI in its request. The panel shows nested
  names in server order, or flat SymbolInformation results from older servers.
  A click selects the symbol's validated UTF-16 name range in the original
  revision. The client visits at most 256 nodes, up to depth 16 (root is zero),
  with 64 KiB total name text. Invalid names/ranges and external locations are
  omitted; reaching a bound is visible. This is opt-in LSP navigation, not
  automatic project-wide indexing or replacement of the local syntax outline.
- The app-side panel independently checks path, exact current buffer text,
  URI/version and caret before showing results. Its action carries another
  snapshot/caret guard for the editor to recheck before applying selection or
  edit. Sending a changed revision remains a separate explicit action.

Source contracts consulted in the pinned Code - OSS revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:
`src/vs/editor/common/languages.ts` Hover/CompletionItem/Location/LocationLink,
especially the single-line completion range containing the request position;
`src/vs/editor/contrib/suggest/browser/suggestModel.ts` and
`src/vs/editor/contrib/gotoSymbol/browser/goToCommands.ts`. These are
source-informed original wire adapters, not a complete port of their models.
Existing attributed upstream regression translations remain under the original
[MIT notice](../../docs/parity/CODE-OSS-LICENSE.txt).

An earlier isolated offline fixture run covered **22 tests**, including five actual native
fixture child lifecycle cases, four typed parser limit/range/URI cases and
thirteen prior protocol/diagnostic tests. The typed fixture sends real completion
and definition responses including denied command/additional edits/snippets,
invalid ranges, unshared URI targets, and a delayed response arriving after a
new document version. No third-party server was tested.


### Editor navigation smoke (explicit opt-in)

In the focused native editor, **F12** requests Definition and **Shift+F12**
requests References, using only the already approved local server and shared
revision. A sole valid same-document result selects its range directly. A
partial, ambiguous or filtered result stays in the Language Services picker.
A command without an approved server or current share only explains what is
needed; it never starts a process or sends a file automatically.

To exercise headless egui key dispatch, native fixture stdio and the actual
focused editor selection together on macOS/Linux, from the repository root:

```sh
cargo build --offline --locked -j1 -p fe-lsp --features fixture-server --bin fe-lsp-fixture
FE_CODE_TEST_LSP_FIXTURE="$PWD/target/debug/fe-lsp-fixture" cargo test --offline --locked -j1 -p fe-code --bin fe-code actual_f12_and_shift_f12_route_approved_stdio_responses -- --ignored
```

The opt-in gate runs only the supplied synthetic fixture. It does not test
third-party servers, physical keyboard input or an installed desktop build.


**Ctrl+Space** explicitly requests completions for the current shared revision.
With a visible editor caret, the keyboard command opens an in-editor Suggest
widget anchored to that exact view, document revision and rendered caret, not
the screen center or the mouse. It uses the pinned Code-OSS 430-point default
width, up to 12 rows at editor line height, theme colors, Codicon kinds and
high-contrast borders. In short panes it shrinks and chooses the available
side above or below. Use Up/Down to select an allowed proposal, Enter to apply
one undoable edit, or Escape to dismiss. Ordinary typing dismisses the widget;
it does not automatically transmit changes or trigger more requests. The
explicit Language Services panel retains its separate manual result display.
No inline ghost-text suggestions, auto-trigger, or pixel-identical rendering
claim is implied.
On macOS the OS may reserve Control+Space; **Trigger Suggest** in the Command
Palette invokes the same command. The additional opt-in test is
`actual_ctrl_space_enter_undo_escape_and_focus_ownership` (run with the fixture
variable and `-- --ignored` as above).

### Native Show or Focus Hover

On macOS press **Cmd+K, Cmd+I** (Ctrl+K, Ctrl+I on other platforms) with
the editor focused. The first invocation shows read-only provider prose and
current diagnostics at the actual rendered caret. The second focuses the
same visible hover without resending the request. Use arrows/Page Up/Page
Down/Home/End to scroll, or Escape to return to the editor. A diagnostic
can be shown without a hover provider if it was already published for the
exact explicitly shared version.

Hover never launches a server, synchronizes text, follows links, renders
active HTML, edits a buffer or requests data merely because the mouse moved.
Exact widget, document instance, version, edit epoch and caret are checked
again before painting. The compact projection shows up to four matching
markers; full diagnostic text remains in Problems. Pointer-triggered hover,
resizing and rich Markdown presentation remain unimplemented.

### Explicit signature help

**Cmd+Shift+Space** (Ctrl+Shift+Space on other platforms) invokes
`textDocument/signatureHelp` only for an approved provider and current
explicitly shared document. Native parameter hints anchor at the elected
editor view’s current caret. Up/Down or the overload arrows switch between
already-received signatures without a server round trip; Escape dismisses.
The active parameter is highlighted using checked UTF-16 label offsets or
an ordered, literal parameter-name match. Documentation is noninteractive
plain text. No trigger-character listener or implicit document sync is
installed. Bounded input rejects malformed offsets, split surrogate pairs
and oversized responses rather than drawing guessed ranges.

### Current-file problem navigation

Alt+F8 / Shift+Alt+F8 walk current errors, warnings and information markers
for the explicitly shared file. Navigation is local: no query, automatic
share, external path or edit. The originating view, file, document instance,
edit epoch, LSP version and accepted diagnostic-publication generation must
still match, including if the server replaces diagnostics at the same
version. The small native editor inserts a real zone after the target logical
line, shifting later glyphs and caret hit testing without adding document
characters or changing undo history. Esc closes the zone. The virtual large
file editor provides the same checked navigation and status but does not
yet insert a view zone. Global cross-file F8 traversal is not implemented.

### F2 Rename Symbol (single shared document)

With an approved server that supports **prepareRename**, share the current
revision deliberately. Press F2 in the editor, type the new name, and press
Enter to request a preview. Nothing has been edited yet. Review the old/new
names and locations, then choose **Apply** or press Cmd/Ctrl+Enter. The edit
is a single in-memory undo step. Escape cancels; the file is never saved
automatically.

Only a complete response targeting that one document is supported: no
create, delete, or rename-file operations, external URIs, annotations,
overlapping spans, names other than the approved old/new pair, or stale
document versions. An unsupported operation refuses the **entire** proposal.
The preview limit is 256 edits, 256 UTF-8 bytes per name, and a 512 KiB
changed span. No server is installed, discovered, or launched by F2.

### Quick Fix (current diagnostic, explicit preview)

Cmd/Ctrl+Period requests the `quickfix` family **only** for already accepted
diagnostics at the caret in the manually shared, current document. Use the
arrow keys or mouse to choose an alternative. An unavailable entry explains
why: commands, actions requiring resolution, annotated/resource/external
operations and stale versions are never partly executed. Enter opens the
complete before/after preview. Only **Apply** or Cmd/Ctrl+Enter commits one
undoable buffer edit; it never saves. Even a same-version diagnostic
republication or an edit followed by undo invalidates an earlier review.

The subset is bounded: at most 16 overlapping diagnostics, 32 actions, 32
edits per alternative, 4 KiB on either side of one edit, 64 KiB total
preview text and a 128 KiB compact edit span. Code actions that require
provider-specific opaque diagnostic data are not currently supported.

### Format Document (manual, approved local provider)

Shift+Alt+F on macOS/Windows, or Ctrl+Shift+I on Linux, sends one
`textDocument/formatting` request for the explicitly shared current document.
Its options are the editor's tab size and insert-spaces setting. The native
review shows the complete changed regions, with escaped tabs and line endings.
Unchanged edges of a whole-document replacement are excluded from the preview,
including at UTF-16, UTF-8 and CRLF boundaries. Review rows are virtualized.
Only **Apply formatting** or Cmd/Ctrl+Enter mutates the buffer, as one undoable
edit. Escape cancels. Changing the buffer, view, editor options, or provider
invalidates the review; nothing is saved or synchronized automatically.

Limits: 256 nonoverlapping plain text edits, 512 KiB source/formatted text,
8,192 preview rows and 4 KiB per changed physical line. Unsupported or
out-of-bounds material rejects the entire response. No range-formatting,
on-type formatting, format-on-save, or formatter discovery is implied.

### Declaration, type definition and implementation

**Go to Implementations** (Cmd/Ctrl+F12), **Go to Type Definition** and
**Go to Declaration** (Command Palette) query their own LSP capability
and method, not a definition fallback. For a single valid same-document
Location or LocationLink, the editor selects the precise target.
Mixed, ambiguous or unsupported responses open the same-document review
rather than silently choosing a local row. External targets never cause a
file open, workspace read or additional document upload.

### Peek Definition

Alt+F12 on macOS/Windows (Ctrl+Shift+F10 on Linux) previews same-document
definitions without moving the invoking caret or opening a workbench panel.
The small-file editor inserts an 18-row view zone in that editor group only.
The large-file editor uses a clipped overlay in its own viewport, not an
in-flow gap. Choose another local occurrence with the list or Up/Down;
Enter or **Open selected location** navigates explicitly; Escape cancels.
A split showing the same file never borrows another view's preview.

Source excerpts show at most 7 logical lines and 160 Unicode scalars per
line, centered on the verified selection. Ellipses mark clipped line edges.
Locations are bound to their originating session and edit epoch; a
same-version buffer from a different process or an edit followed by undo
does not validate a previous location. Unshared targets are never opened.

### Peek References and Go to References

**Peek References** (Command Palette) keeps even a single valid local result in
the invoking editor's preview. **Go to References** (Shift+F12) selects one
complete local result directly. With exactly two distinct verified locations,
it asks the same provider once for uses without declarations; it only jumps if
the complete answer identifies one of those original locations. An incomplete,
unrelated or failed second answer preserves the original chooser. Mixed answers
never auto-jump, and external-only results never open a file or the bottom panel.
The results tree shows bounded source lines with the actual match highlighted;
row previews are cached lazily as the user scrolls.

## Full semantic tokens (transport and model gate)

This source integrates LSP relative full semantic token decoding with the
actual reviewed LocalSession; it does **not** claim editor semantic coloring
or full provider support until native integration and tests pass. The new
lane leaves interactive QueryKind/SessionEvent types unchanged.

* Source-derived from Code-OSS
  `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:
  `src/vs/editor/common/services/semanticTokensProviderStyling.ts`
  (`63a7409c4a2849211b1d581a7513327adf699e5d`),
  `semanticTokensDto.ts` (`4fd9cc888590e0cfc3097d1d0e563587eab03ec5`),
  `src/vs/editor/contrib/semanticTokens/browser/documentSemanticTokens.ts`
  (`3224aa7b78faaf9eeda0a0632dbc0d4a5eeedd27`).
  RSCode `dafea1fcdf7d9282d90fbd74d361bcbfd6827402`,
  `native/crates/app/src/semantic_tokens/provider_styling.rs`
  (`c5757287ff5ada6c8cb7e510637fd87a81b08bfa`),
  `model_tokens.rs` (`65d90158ecf2c3800910fad5af9acbca7b0a0ecf`),
  `native/crates/app/src/workbench/semantic_tokens.rs`
  (`ee3a5b6d90977ea4e78dfc88733620937ca1de2d`).
  Preserve `LICENSE-RSCode-Apache-2.0.txt`, `UPSTREAM-LICENSE-RSCode-NOTICE.txt`
  and `UPSTREAM-LICENSE-Code-OSS-MIT.txt`. The original Fe implementation
  changes RSCode's binary extension-host DTO to LSP JSON full data, rejects
  malformed whole results, and conservatively does not move semantic spans
  through arbitrary edits.
* Advertises relative full only, no overlap/multiline/dynamic registration.
  Malformed optional semantic provider capabilities disable that provider
  only. Typed negotiated legend, 256 type slots, 31 modifiers, bounded
  conservative identifiers; unknown valid style names remain literal.
  Retain repeated type labels at their original numeric indices: native
  clangd maps multiple internal classifications to the same LSP type
  name. Never deduplicate the indexed legend. Modifier names remain unique
  in this conservative implementation. Evidence: LSP 3.17 SemanticTokensLegend
  and official LLVM clangd `ClangdLSPServer.cpp::semanticTokenTypes` /
  `SemanticHighlighting.cpp::toSemanticTokenType` (2026-12-26).
  No delta/range result support or provider execution from responses.
* Up to 32,768 tuples, 512 KiB current source, strict LSP uinteger JSON
  scalar values, checked monotonic UTF-16 deltas to UTF-8 byte ranges; no
  intermediate CRLF or surrogate positions, crossing/zero-length ranges,
  unknown type/modifier indices or wraparound. Monotonic cursor consumes
  source at most linearly; no per-token scan of preceding source. Any
  malformed tuple refuses the entire semantic result.
* `request_semantic_tokens_full(uri,doc)` requires exact already explicitly
  shared file URI, version, document revision and local edit epoch; no
  implicit didOpen/didChange or workspace URI. No position in full request.
  Replaces only the dedicated single pending semantic request, not hover,
  rename, completion or other interactive pending requests. `poll()`
  continues ordinary transport pumping; after each call take the independent
  bounded `take_semantic_tokens_response()`, even if poll returned no
  interactive event. The owner must continue polling while waiting.
* `SemanticTokensDecodeJob::decode` takes actual full result on the
  bounded background worker, not paint. Check `semantic_job_current`
  before dispatch and `semantic_tokens_current` at publication and use
  (private session/legend/latest receipt, URI/version and SharedRevision/
  edit epoch). No old response or replacement buffer is accepted. On
  request replacement/cancel/close/change/restart or timeout, old receipts
  are invalidated and caller must drop semantic overlay; lexical remains.
  Revocation uses local cancellation even if cancellation queue is full.
  Successful empty result explicitly contains no semantic tokens.
* The app still owns renderer, style cache, actual theme settings, and
  view identity. Resolve validated legend type/modifier names through
  native `fe-theme` explicit semantic selectors; intersect sorted visible
  ranges with lexical styles per property, preserving absent properties
  and explicit false style flags. Never fabricate renderer support from
  a returned array or the existing theme metadata alone.

In addition to pure decoder tests, a controlled stdio fixture exercises
actual current share, simultaneous hover, full response shape,
stale/cancelled/timeout/same-path-reopen guards, unsaved edit/reapproval,
UTF-16 mapping and malformed typed result handling. Run with
`cargo test --offline --locked -j1 -p fe-lsp --features fixture-server` when
the integration lead's compile slot is free.

Optional separate Apple Clangd gate (explicit reviewed installed toolchain,
one disposable file as in current real_clangd.rs, no user project code):
```sh
FE_CODE_TEST_REVIEWED_CLANGD=/Library/Developer/CommandLineTools/usr/bin/clangd \
cargo test --offline --locked -j1 -p fe-lsp --test real_clangd \
    actual_clangd_full_semantic_tokens_on_current_shared_cpp_source -- --ignored --nocapture
```
The native binary is not sandboxed. This is an opt-in proposed actual server
gate, not a recorded passing run; it does not prove editor paint parity.
