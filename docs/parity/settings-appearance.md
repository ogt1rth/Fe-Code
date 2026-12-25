# Native settings: appearance and filtering

Pinned reference: Code OSS `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
`src/vs/editor/common/config/editorOptions.ts`,
`src/vs/editor/browser/viewParts/currentLineHighlight/currentLineHighlight.ts`,
`src/vs/workbench/browser/workbench.contribution.ts`, and
`src/vs/workbench/contrib/preferences/browser/settingsTreeModels.ts`.
Copyright Microsoft Corporation; see [MIT license](CODE-OSS-LICENSE.txt).

* `editor.renderLineHighlight` (`none`, `gutter`, `line`, `all`; default `line`)
  and `editor.renderLineHighlightOnlyWhenFocus` (default false) drive both small
  and virtual editor row painters. A selection hides content highlighting but
  not an enabled gutter highlight. Editor language overrides are supported.
* `workbench.statusBar.visible` (default true) controls the actual workbench
  panel and its layout reservation. The title-bar checkbox and Settings editor
  change the same typed user setting; a workspace value takes precedence.
* Settings search recognizes the exact ID and trailing-`*` prefix forms of
  `@id:`, including comma-separated, quoted, or repeated lists, and
  `@modified` for the currently selected User or Workspace scope. ID lists use
  union; other search words and the configuration filter use intersection.
  Header and navigation counts use the same predicate as the rows.
* The User tab edits session overrides. Workspace settings remain read-only,
  scoped to the approved owner of the active resource. Viewing and filtering
  never write settings.json. This is not the complete upstream settings schema
  or full settings search syntax; it does not implement auto-save.

## Files: final newline on explicit Save

`files.insertFinalNewline` and `files.trimFinalNewlines` are off by default,
language-overridable, and grouped under **Files**. Behavior follows
`src/vs/workbench/contrib/files/browser/files.contribution.ts` and the final
newline participants in
`src/vs/workbench/contrib/codeEditor/browser/saveParticipants.ts`. Insert
only when the last logical line has a character other than ASCII space/tab;
use the existing model's preferred line ending. Trim trailing empty lines,
not whitespace on nonempty lines; preserve the first actual terminator,
including mixed separators, or leave an all-newline document empty.

These controls affect only explicit Save or Save As. Settings edits do not
write the document or configuration. Source-owner and language resolution do
not borrow preferences from another visible editor or a Save As destination.
The editor prepares bounded exact output before calling the existing guarded
save (original physical identity and expected bytes for overwrite; exclusive
creation for Save As). On failure no newline edit or history entry is made.
On success, one normal undoable edit updates the working copy and its saved
baseline. Virtual documents retain no contiguous mirror after save. No
auto-save, format-on-save, or token-aware whitespace trimming is implied.

## Commonly Used and editor-only zoom

The Commonly Used page intersects the pinned `settingsLayout.ts` list with
FE's working registry, retaining the upstream order. It currently offers
Font Size, Font Family, Word Wrap, Color Theme, Tab Size and Mouse Wheel Zoom. The same
setting shown in a category or under Commonly Used changes the same override;
ordinary filtered searches do not duplicate shared rows. Upstream options
without native behavior are not advertised.

`editor.mouseWheelZoom` is off by default and can be overridden per editor
language. A qualifying wheel gesture over text changes only the session's
editor font and line metrics: Control, or Command on macOS, without Shift or
Alt. Native discrete wheel events step once regardless of device delta;
continuous point gestures latch their initial modifiers and accumulate until
a 50ms break. Native pinch magnification can change the same transient level.
The level is bounded to –5…20 and scales the configured font size and already
computed logical line height by `1 + level × 0.1` before device-pixel alignment.
It does not set global UI scale, edit documents, or rewrite settings.
See `mouseHandler.ts`, `mouseEvent.ts`, `editorZoom.ts`, and `fontInfo.ts`.

[Native OS face resolution, actual font weight, and explicit platform coverage](editor-fonts.md).
