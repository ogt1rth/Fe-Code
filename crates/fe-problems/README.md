# Fe Code Problems model

This native library implements a bounded Problems collection for one selected
workspace and one language-server session namespace. It is not a scanner,
language server or background workspace diagnostic provider. It never reads,
opens, resolves, or writes a file and does not execute a command.

The caller selects an already verified workspace root (e.g. the workspace
backend's canonical root), then explicitly tracks a shared, verified
workspace-relative document and exact file URI/version/text. No URI is decoded
into a filesystem path. URI generation percent-encodes path bytes on Unix;
remote, fragment suffix, aliased and unshared URI strings fail exact matching.
Native Windows URI behavior is not verified or implemented here. Lexical scope
alone is not a filesystem boundary; the caller must use its existing no-follow
workspace backend to verify the actual selected file first.

- Track versions are session-wide monotonic, and scope epochs change on reset or
  creation. Same version/text registration is idempotent. Replacing a document's
  tracked version clears old markers; closed/old scopes cannot publish or
  navigate. Store at most 128 snippets of exact current text, up to 512 KiB/file
  and 8 MiB aggregate.
- Use `publish_update` for an LSP notification, checking URI and version before
  validating every range against exact current text; `publish` accepts an
  already verified owner collection from the local application. Malformed,
  stale or oversized updates fail atomically. Empty clears one owner's entries.
- Call `invalidate_if_changed` when an already tracked local buffer changes
  without sending a new version. It discards markers immediately and refuses
  earlier notifications until explicit re-registration. The app must use the
  actual current selected document and not a saved clone for this validation.
- Deduplicate identical resource markers across owners (severity, range,
  message, source and code), keep distinct messages and stable IDs across
  unchanged owner data. Limit eight owners per document, 512 raw diagnostics per
  document, 4096 raw diagnostics overall, 256 KiB owner diagnostic text per
  document and 8 MiB overall; deduplication/display copies are additional but
  bounded by those stored values.
- Groups are ordered by severity then path (position mode uses path and
  range), rows by severity/start/end or by position. Output has one-based line
  and UTF-16 column, preserving original zero-based LSP range. Unknown omitted
  severity is separate rather than silently becoming an error. Pure display
  text is stripped of terminal/bidi control characters; no rich content.
- Filters support exact case-insensitive `@source:foo` OR includes,
  `!@source:foo` override excludes, double-quoted source names, severity mask,
  case-insensitive literal substring across local relative path/message/source/
  code and leading text negation. This subset does not implement glob
  filtering, file-exclude expressions, fuzzy matches, localization collation,
  fragment URI grouping, or related external diagnostic locations.
- Before an explicitly clicked diagnostic, `navigation` requires its live
  document scope, marker ID, selected relative path, actual URI, and exact
  current document. It returns the checked UTF-8 byte range only; it never
  switches tabs, launches URIs, opens unshared files or changes text. Caller
  may cache groups by `revision()`, filter and sort to avoid rebuilding the
  model each paint.

Source contracts adapted from pinned MIT Code - OSS revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:
- `src/vs/workbench/contrib/markers/browser/markersModel.ts` group/resource
  ordering and row sorting, deduplication.
- `src/vs/platform/markers/common/markerService.ts` owner replacement.
- `src/vs/workbench/contrib/markers/browser/markersFilterOptions.ts` exact
  source include/exclude precedence.
- Test adaptations in `tests/upstream.rs` derive from those modules'
  `src/vs/workbench/contrib/markers/test/browser/markersModel.test.ts`,
  `markersFilterOptions.test.ts`, and
  `src/vs/platform/markers/test/common/markerService.test.ts`.

Retain the original [MIT notice](../../docs/parity/CODE-OSS-LICENSE.txt) for
the translated scenarios. These tests cover a scoped subset, not the full
Code - OSS marker service or Problems UI.

Verification: isolated offline build on Intel macOS, using
one low-priority compile job. Nine tests cover source-derived grouping,
owner replacement/dedup, filters, exact displayed/byte positions, stale
revision/URI/scope rejection, work limits, and view revision.
