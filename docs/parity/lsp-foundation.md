# LSP foundation — initial library (historical design)

**Update:** the [current process/diagnostics implementation](../../crates/fe-lsp/README.md) now includes the explicitly approved local process layer described as a future gate below. The native panel handles launch and per-document sharing separately. General third-party interoperability remains unverified.

The native engine now has a protocol boundary, not an enabled language-server
feature. The module does **not** launch, download or discover executables, open
connections, apply edits, or handle server-initiated requests. The UI must not
advertise completion or diagnostic support until an explicitly approved local
server and app-level tests exist.

## Tested contract

- `fe_lsp::read_message` and `write_message` handle one LSP frame at a time
  with an 8 KiB header ceiling, 4 MiB body ceiling, UTF-8 JSON, Content-Length
  validated before body allocation, and explicit EOF vs. malformed input.
  Malformed input closes a future session; no silent stream resynchronization.
- `Message` models one JSON-RPC 2.0 request, notification or response, preserving
  an ID and the distinction between a present null result and missing result.
  Framing does not itself restrict or execute protocol methods. The caller must
  dispatch only approved operations. JSON-RPC batches are not part of this subset.
- `initialize` constructs a minimal initial client request with UTF-16
  position encoding, version-aware push diagnostic capability and no workspace
  edit capability. A future client must inspect the actual server reply, finish
  initialization, synchronize documents, correlate IDs and manage cancellation
  and shutdown.
- `Position` and `Range` use the buffer's checked UTF-16 conversion. An
  invalid line, column, reversed range, half-surrogate or CRLF interior fails;
  Fe Code refuses rather than guessing or silently clamping an edit.
- `DiagnosticStore` is scoped to one server session. Use a strictly increasing
  nonnegative document version per session across opens/edits/reopens/undo,
  independent of the undo history's revision number. Exact URI + version must
  match. The caller passes the corresponding current buffer to validate ranges.
  A new edit clears visible old diagnostics immediately. A matching empty
  notification also clears. Unknown/closed URIs and stale/future versions
  cannot populate another file. Discard a store on session restart.
- Initial diagnostics are intentionally conservative: **unversioned push
  diagnostics are ignored**, because they cannot be attributed to an exact
  document version. Some servers legitimately omit versions; this is a
  documented compatibility gap. Bound stored data to 128 open documents, 512
  diagnostics per document and 256 KiB diagnostic text per document.
- Only static/in-process byte streams drive the tests. No actual language
  server, third-party executable, filesystem workspace, or process lifecycle is
  tested by this module.

## Integration gate: trusted local server

A future launcher must be a separate component. Opening a folder always starts
in restricted mode; it must not run a binary because project settings, a README,
an extension, an executable discovered on PATH, or a server message suggests
it. An explicit action by the user should present the exact canonical local
executable and arguments, which documents and workspace will be sent, and
whether that program could use network or workspace resources. Only after an
explicit approval should a launcher use a direct executable path (never a shell
assembled from workspace config). User-approved executable/configuration and
workspace approval are distinct. Revocation, restart and executable changes
must have clear effects. No silent installation, remote service endpoint,
credential access or download from an extension gallery.

For rollout, start with one independently authored deterministic fake server.
Add test cases for fragmented streams, unexpected server requests, disallowed
workspace edits, cancellation, timeouts, late responses, process termination
and cleanup, unsupported position encodings, resource bounds and server
crashes. Only then bind diagnostic gutter/Problems views and test an approved,
licensed local server against a disposable project. Expand completion, hover,
definition, rename and formatting separately. Never label an unchecked server
or diagnostic stream as working IntelliSense. 

Reference: [LSP 3.17](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/).
