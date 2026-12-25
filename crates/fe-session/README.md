# fe-session

Fe Code's local session **metadata** only. The v2 JSON record retains
legacy v1 layout sizing/visibility, recent workspace MRU and flat open-tab
state, and adds an exclusive split workspace alternative. Existing valid v1
records are migrated in memory; no disk write occurs until explicit Save.

A split record stores one row per unique saved canonical file: workspace-
relative path, descriptor-derived device/inode, byte length, native renderer
mode, and SHA-256 of the reviewed clean disk text. It stores a bounded binary
horizontal/vertical layout and split ratios, group/tab order, active/MRU
indices, per-view directed Unicode scalar selection, logical and fractional
scroll, and horizontal origin in the renderer's own units (UI points for
small native views, integer scalar columns for virtual views). Multiple views
reference one canonical copy-table index. Live process IDs, source contents,
unsaved buffers, terminal history, environment variables, extensions,
credentials and consent are never persisted.

Split limits: 16 groups, 256 views, 100 unique files, 16 MiB per file and
32 MiB across the source revisions being checked. JSON remains at most
512 KiB, per-path UTF-8 at most 4 KiB. Strict validation rejects nonfinite or
out-of-range scroll/dimensions, unknown fields, duplicate paths/physical
identities, orphan copies, malformed split trees and MRU/reference indexes.

The app's explicit split Save/Restore actions stage bounded reads and
fingerprints on one worker, using the already-selected descriptor-owned
single workspace with exact saved physical root identity. Restore verifies
the saved file identities/size/fingerprint and rebuilds fresh native views
over unique staged working copies. UI checks unchanged copy epochs/group
state and final descriptor revisions before committing. Changed source,
dirty copies, missing/unsafe files, unsupported multi-root state, stale group
state or a replaced root refuse the entire split operation. No automatic
restore. Legacy flat restore retains its explicitly requested current-disk
read/skip behavior.

`SessionStore::open(existing_app_data_dir)` expects an app-owned directory
already created by the caller. Only its literal session.json is touched.
The data crate never opens a saved workspace or any saved file paths; calls
to restore_plan(true) and split_restore_plan(true) return validated metadata
only, and false returns None. Approval must come from the caller's explicit
action each time. Both the requested and existing record are validated before
atomic publication; corrupt/unknown versions are preserved.

The ordinary SHA-256 implementation is the pinned RustCrypto sha2 0.10.9
crate (MIT OR Apache-2.0, Cargo manifest and LICENSE-MIT/LICENSE-APACHE in its
registry release). The application only hashes bounded user-selected clean
file bytes for integrity comparison. This is not authentication, encryption,
or authority to read persisted paths.

The tested Intel macOS backend opens descriptor-relative no-follow
app-data files with regular-file, private mode and single-link checks. It
stages a 0600 file in the same directory, syncs bytes and atomically publishes;
initial publication refuses concurrent creation and updates perform a best-effort
version stamp check. Clones of a store share an in-process mutex. This is
not a multi-process transactional database or protection against a hostile
process exchanging entries between syscalls. No power-loss directory-fsync
guarantee. Clearing the recent metadata and saving updates the record; it is
not secure erase. Linux/Android candidate backend uses the same no-follow/
no-replace primitives but is untested there. Other platforms explicitly
return Unsupported. The app-data directory must not be group/other writable.

## Code-OSS source provenance

Read-only clone revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`.
Source-derived concepts and test expectations retain the Microsoft copyright
and upstream MIT license notice (`LICENSE-CODE-OSS.txt`).

- `src/vs/platform/workspaces/electron-main/workspacesHistoryMainService.ts`:
  bounded recent-workspace list, most-recent promotion/dedup, clear history.
  This port chooses a smaller 50-workspace-only cap and stores no unrelated
  recently opened files.
- `src/vs/platform/workspaces/test/node/workspacesHistoryStorage.test.ts`:
  recent-state persistence roundtrip expectation; the port tests only its
  new versioned native schema and refuses unsupported formats.
- `src/vs/workbench/browser/parts/editor/editorPart.ts`:
  saveState/loadState/createState and serializedGrid, activeGroup and
  mostRecentActiveGroups. Port retains equivalent bounded binary orientation,
  ratios, visual leaves and group MRU using fresh local IDs, not the upstream
  serialized grid wire format.
- `src/vs/workbench/common/editor/editorGroupModel.ts` and
  `src/vs/workbench/test/browser/parts/editor/editorGroupModel.test.ts`:
  group serialization reestablishes serializable editors, sequential tab
  order and most-recently-active member. V2 references a single canonical
  saved copy from each group, preserves scalar selection/scroll and exact
  active/MRU metadata, and omits upstream extension editor serializers.
- `src/vs/workbench/browser/layout.ts`: initialization size keys and
  runtime part visibility/positions use the existing `fe-ui-layout` adaptation.

Run `cargo test --offline --locked -p fe-session -j 1`. Tests use
only synthetic temporary directories; they do not establish GUI restore
behavior, workspace trust handling, or platform coverage beyond Intel macOS.
