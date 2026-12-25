# Fe Code editor groups (metadata model)

An independent Rust backend for native split editor groups and multiple views
of one shared editable working copy. **This crate alone does not render panes
or implement shared editing in the native application.** It contains no
buffer text, IO, unserialized process/extension machinery or implicit
permission: every path is an identity supplied by the already scoped caller.

## Observable behavior
- Globally unique, process-lifetime non-reused typed `GroupId`, `TabId`,
  `WorkingCopyId` and `SplitId`. A root group always exists.
- Visual binary split grid: left/right or above/below, first child ratio
  100–900 per-mille, DFS order. Split empty, with the active tab reference, or
  all existing references. Upstream group view starts with right/below
  orientation based on user actions; this model accepts explicit direction.
- Per-group ordered tabs, one active tab, MRU, active group and group MRU.
  Unspecified opening position is immediately right of the active tab;
  inactive openings do not steal focus (an empty group obtains its own active
  tab). Closing the active tab picks the most recently active surviving one.
- One working-copy resource key per caller-verified canonical absolute path.
  Distinct untitled creations receive distinct IDs. Reopening the same
  resource in a group reuses its tab; copying to another group creates only a
  tab reference, not the copy. Move preserves the reference identity unless
  the destination already has the same copy, in which case it reuses that
  destination tab. Metadata never needs to close and reopen a buffer for a
  transfer. Explicitly closing a non-final reference does not release it.
- Normal group removal merges editors into the MRU other group, preserving all
  working copies (same-copy views deduplicate). Explicit close-group instead
  closes every listed tab subject to final-reference checks; the root is
  retained if it is the only group.
- Dirty close guard: preflight every final reference via the caller's
  live authoritative `WorkingCopyState {dirty,epoch}`. Missing state fails
  closed; unapproved dirty revision returns `Error::NeedsDiscard` for the
  exact copy ID and epoch. All batch effects remain unchanged if any copy is
  blocked, and stale approvals cannot alias a changed revision or new model.
  After a confirmed save/discard action, the caller rechecks current state
  synchronously and invokes close again. Only the successful receipt's
  `released_copies` can be disposed. No text (including dirty text) is touched
  by this crate.
- One metadata key is rebound on verified Save As/rename, keeping all tab refs.
  Preflight conflicts with already-open destination keys before attempting IO.
- Max 16 groups, 256 tab refs, 256 unique copies, 4 KiB path keys; bounded
  batch-close parameters. Failed limits do not change model state.
  `validate()` audits group/layout/MRU/copy/reference invariants.

## Source map and attribution

Pinned local MIT Code-OSS revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:

- `src/vs/workbench/common/editor/editorGroupModel.ts`: open editor,
  specific index/default right insertion, inactive/active order, same-input
  matching, set active, move/clamp, close and MRU successor. `Group` is a
  deliberately smaller pinned-tab-only Rust model of these contracts.
- `src/vs/workbench/browser/parts/editor/editorGroupView.ts`: copy/move
  between groups, should-confirm-close only when no matching editor is open
  in another group, real dirty close confirmation and veto if still dirty.
  Rust model adds strict synchronous, revision-bound batch close guards; it
  never launches save dialogs or calls an extension handler.
- `src/vs/workbench/browser/parts/editor/editorPart.ts`: group add/
  orientation/layout, active/MRU groups, remove last root refused, remove
  group with editors merges into an MRU group. Fe Code uses a bounded binary
  split tree (not the full upstream GridView layout engine).
- `src/vs/workbench/test/browser/parts/editor/editorGroupModel.test.ts`:
  adapted observable tests: “Multiple Editors - Pinned and Not Active”,
  “Multiple Editors - closing picks next from MRU list”, “Multiple Editors -
  move editor”, “Multiple Editors - move editor across groups”, “Multiple
  Editors - move editor across groups (input already exists in group 1)”.
  Additional synthetic tests cover shared dirty refs, revision/close guards,
  atomic group/close actions, path rebinding, capacities, non-reused IDs,
  and a deterministic sequence of mixed operations.

Copyright (c) Microsoft Corporation. All rights reserved. MIT license
preserved at `docs/parity/CODE-OSS-LICENSE.txt`. This is native Rust behavior
adaptation from the listed source, not a claim to have ported the entire
Code-OSS group part, UI or provider ecosystem.

## Integration contract (required before exposing live splits)

Current native App has a `Vec<Tab>` in which each Tab owns a `Model`
(`Document`, contiguous small-file mirror, and large-file view state),
saved baseline and disk-change state. Blindly cloning that Tab for a split
is incorrect: two independently dirty copies could overwrite one another.
Follow this migration sequence instead:

1. Maintain a single actual working-copy map keyed by **WorkingCopyId**.
   Move path, Document, contiguous mirror, save baseline, disk state,
   and document-level undo into that entry. Keep cursor/selection, scroll,
   large-file viewport, focus, snippets/multicursor and view-local caches
   keyed separately by **TabId** (especially the current `Model.view`
   virtual-editor state). Use a distinct widget ID per tab and group.
   Derive current copy ID from active group/tab; no current index may imply
   independent buffer identity. Do not clone the Document or Model for a split.
2. For an already scoped open, resolve canonical identity via the existing
   workspace capability and check `file_copy` before reading. If no existing
   copy, stage the validated file contents before `open_file`. Insert an
   actual working copy only for `created_copy: true`; insert a view only for
   `created_tab: true`. New untitled is always a new copy. Case-fold aliases,
   symlinks and hard-link identity, external changes and actual file
   capabilities are the caller's responsibility, not guessed here using
   string normalization. Actual buffer store missing for an existing copy
   must be a clear internal error, never an implicit second open.
3. Render `layout()` recursively (bounded groups, ratios); each leaf selects
   its own active tab. Open/copy/move through the model. A copy allocates
   only view state, a same-group re-open reuses it; `removed_duplicate`
   removes solely that old **view** state. View selections/cursors must stay
   valid after another view edits the same shared Document. Track the
   copy's change epoch and revalidate or remap stale ranges on every edit,
   including undo/redo. Only the focused group's view can execute an editor
   command. Keep asynchronous language/search/outline navigation scoped
   to the exact selected view/copy/revision before applying. This model has
   no actual view-state remapper.
4. On Close, use `close_tab`, batch `close_tabs` or explicit `close_group`.
   Pass a live single-owner buffer state callback, not tab-local dirty flags.
   It reads actual `Document::is_dirty` and monotonic mutation epoch, with
   an additional replacement generation when a new model replaces an old
   one. On a veto show exactly the needed dirty documents. Save using the
   existing guarded save path then re-read state; if it remains dirty, do
   not close. Discard only with user confirmation for the exact returned
   tokens; no implicit approvals from move/copy/split or dismissal. Apply
   result and release only `receipt.released_copies` while disposing the
   listed tab view states. No actual document may be dropped before this
   final synchronous successful receipt. External async actions cannot
   change the store between the state callback and disposing the receipt.
5. Before Save As/rename, check `can_bind_file(copy, verified_target)`
   and existing scoped no-overwrite/expected-baseline rules. After success
   and in the same owner-thread transaction, invoke
   `bind_file_after_save`; all refs see the updated resource and shared
   baseline. Model does not authorize or perform an IO operation.
6. Existing `fe-session` persists one unique workspace-relative tab path
   and active index. Do not pretend this serializes grid state or dirty
   buffers. Future versioned metadata needs copies/resources + group refs +
   layout + per-view safe positions; no file auto-open/import without
   established explicit workspace restore consent.

GUI acceptance gates (not yet claimed by this backend): synthetic temporary
file opened in one group, split active, edit in the other, verify both show
identical shared text/undo/save state without duplicating model; independently
scroll/select each; close one reference of the dirty file without prompting,
last close must prompt, cancellation retains dirty content, stale discard
refuses after an edit, save then last close releases once. Validate cross
group moves/dedup, group merge/removal, directional split/resize, and restore
scope. Test only explicitly selected synthetic files; no third-party program
launch. Measure one vs two visible views with a shared large buffer before
claiming memory/performance gains.

Current omissions: preview replacement, sticky/pinned distinction (all
references retained), group locking, multi-selection of tabs, drag-and-drop,
grid geometry constraints, arbitrary group move/maximize, custom editor
inputs/side-by-side compare, group session persistence and actual GUI
integration. No full Code-OSS parity or performance claim.
