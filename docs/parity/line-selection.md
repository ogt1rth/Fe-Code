# Model-line selection port

The line-number gutter and the `expandLineSelection` command use model-line ranges, not a strip of highlighted pixels. Source anchors in the pinned Code-OSS checkout:

* `src/vs/editor/common/cursor/cursorMoveCommands.ts`: `line` and `expandLineSelection`.
* `src/vs/editor/browser/view/viewController.ts`: the `startedOnLineNumbers` mouse dispatch.
* `src/vs/editor/contrib/lineSelection/browser/lineSelection.ts`: text-input-focus and Ctrl/Cmd+L registration.

The line terminator is part of a non-final selected line. Repeated expansion extends through another model line; dragging upward preserves reverse selection. Selection itself does not edit text or dirty the file. The native widgets store scalar positions; source EOL spelling and Unicode bytes are untouched. Ctrl/Cmd+L currently acts on one selection, not a multi-cursor set. Multi-cursor gutter gestures, offscreen autoscroll and full wrapped-view-line mouse semantics are not claimed. License: [Code-OSS MIT notice](CODE-OSS-LICENSE.txt).

Native egui frame regression: click the actual painted row-2 number in a
three-line file, then repeat in a virtualized 32K-line file. The same action
selects real source bytes in both, and the next Ctrl/Cmd+L extends through
the following row. Neither operation dirties the working copy. This test
synthesizes input inside the renderer; it does not control the OS pointer.
