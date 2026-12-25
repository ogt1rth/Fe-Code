# fe-viewport

Native editor layout primitives, independent of UI and file buffers. A known
fixed-height row geometry gives direct O(1) visible-line/hit-test/scroll calculations,
without a document-sized array or an absolute floating-point pixel position.
This ensures adjacent logical rows remain distinct even near `usize::MAX`.
Layout and drawing should use only `visible_rows(overscan)` and `row_y` at
ordinary viewport sizes. Scrollbar fractions are necessarily approximate for
extremely large row counts; exact endpoints and direct row navigation are retained.

`Viewport` supports the half-open visible row span, completely visible row span,
center row, clipped selections, cursor reveal, zoom and resize. Hit tests outside
the content return None rather than pretending they hit the nearest line.
The empty logical model is legal; an editor may supply a single empty row.

`LineColumns` maps one logical line's grapheme boundaries to approximate
monospace visible columns; tabs reach the next tab stop and hit ties prefer the
earlier boundary. UTF-8 ↔ UTF-16 helpers reject invalid code-unit boundaries.
This is not shaped glyph geometry: proportional fonts, RTL, ligatures and exact
rendered fallback-font positions require renderer integration.

## Code-OSS reference

Source checkout revision: `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`.

- `src/vs/editor/common/viewLayout/linesLayout.ts`:
  `getLineNumberAtOrAfterVerticalOffset`, `getLinesViewportData`.
  The fixed-height specialization uses arithmetic in place of allocation and
  per-line loops. `tests/view_geometry.rs` translates fixed-height offset,
  viewport and full-visibility subcases from
  `src/vs/editor/test/common/viewLayout/linesLayout.test.ts`.
- `src/vs/editor/common/core/cursorColumns.ts`:
  `visibleColumnFromColumn`, `columnFromVisibleColumn`,
  `toStatusbarColumn`, `nextRenderTabStop`. Corresponding test subcases
  come from `src/vs/editor/test/common/core/cursorColumns.test.ts`.
  Adapted Code-OSS's tab stops and nearest-column rules to UTF-8 and Unicode
  grapheme/width tables. Code-OSS's 1-based UTF-16 model columns differ from
  zero-based byte offsets here. Tests verify valid Unicode boundaries.

Source-derived portions retain Microsoft copyright and the upstream MIT notice
in `LICENSE-CODE-OSS.txt`. Wrapped visual lines, view zones, injected text,
variable line heights, folding and scroll-beyond-end are not implemented.
This crate alone is not an integration or rendering-performance result.

Run `cargo test -p fe-viewport` after adding it to the parent Cargo workspace.

## Wrapped-row geometry (RSCode-derived design)

The public `wrapped_rows` module adds pure bounded projected-row mapping,
explicit pending/known counts, measured UTF-16 segment boundaries, and
viewport anchor restoration. It does not itself shape text or enable editor
word wrapping. See [integration and acceptance gates](WRAPPED_ROWS.md) and
retain the exact Apache-2.0 [license](LICENSE-RSCODE.txt) and
[notice](NOTICE-RSCODE.txt) alongside the existing Code-OSS MIT attribution.
