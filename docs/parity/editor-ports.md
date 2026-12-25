# Editor ports

Pinned Code OSS tree: microsoft/vscode at `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`. The supplied repository is read-only. A missing worktree path in a sparse checkout is not missing source: inspect `git show <commit>:<path>`.

- **Status column and next tab stop:** `src/vs/editor/common/core/cursorColumns.ts` (`toStatusbarColumn`, `nextRenderTabStop`) → `crates/fe-app/src/cursor_columns.rs`. Rust casts the widget's cursor to a bounded line prefix of Unicode scalars. A tab advances to the next tab stop; a supplementary Unicode scalar advances one displayed column. The visible status uses the focused file’s configured tab size (four by default). Fixtures based on `src/vs/editor/test/common/core/cursorColumns.test.ts` cover tabs, spaces and supplementary characters at valid scalar positions. This is not a port of proportional layout, every UTF-16 offset, or the full cursor subsystem.
- The native window, GPU renderer integration, viewport and file services are independent Rust implementations. They are not a bundled Monaco/Electron renderer.

See [Code OSS MIT notice](CODE-OSS-LICENSE.txt) for adapted upstream portions.

- The virtual editor uses the same pinned logical tab advance as the small editor before native glyph layout. A horizontally clipped slice carries its true tab-stop context, not an assumed zero column. Bounded cached checkpoints and cancellable work handle unusually long prefixes; while the geometry is unknown, the affected row reports that state rather than placing a caret by guess. Native pointer selection, glyph coloring and caret placement use the returned galley. This does not add visual-line wrapping or bidi parity for large documents.
