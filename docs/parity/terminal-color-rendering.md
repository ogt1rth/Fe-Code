# Terminal cell display-color parity

The native terminal stores the original VT cells (default/ANSI/indexed/RGB,
attributes, cursor/mouse modes) in `fe-terminal`. Display-color adjustment is
limited to the workbench painter; it must never change the source cell data,
clipboard text, or input bytes. The registry colors remain those bundled from
Code OSS.

## Exact reference and boundary

Pinned Code OSS commit `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d` uses
`@xterm/xterm@6.1.0-beta.337` and
`@xterm/addon-webgl@0.20.0-beta.330` in `pnpm-lock.yaml`. Both MIT package
archives were checked against the exact SHA-512 lock integrities before reading
`Color.ts`, `RendererUtils.ts`, `ThemeService.ts`, `TextureAtlas.ts`, and
`CellColorResolver.ts`. Source notices are retained in `assets/xterm-reference/`.
No JavaScript package is a build/runtime dependency of the native renderer.

- Source default ANSI16 palette and complete indexed/truecolor values are
  preserved; inverse resolves before foreground bold-to-bright conversion.
- Actual display color uses the xterm relative-luminance algorithm and exact
  10% rounded channel increments/decrements at the pinned default ratio 4.5.
  Dim cells use the source half-ratio and reduced opacity only when no
  override is needed. Selected cells clear dim before contrast correction.
- Box/block and the exact source Powerline ranges remain decorative colors;
  they are excluded from contrast changes. Glyph rasterization itself is not
  a port of xterm's full custom glyph atlas or font fallback.
- Ordinary selected cells use the active/inactive default selection color;
  explicit/inverse cell backgrounds blend that opaque selection at `0x80`,
  and special decorative glyph foregrounds blend as background colors.
  Cursor and cursor-accent alpha tokens are blended onto the terminal bg as
  in the source theme service.
- A lazy bounded 4096-entry direct-mapped RGB/dim correction cache is owned by
  the terminal panel. Collisions recompute rather than reuse wrong colors;
  distinct themes and actual cell overrides use distinct resolved RGB keys.
  Cell style evaluation borrows the workbench palette instead of copying it
  for every cell.

This is a source-parity default color policy, not a claim that font shaping,
terminal settings (`minimumContrastRatio` overrides), ligatures, VT query
responses, geometry, shell integration, scrollback, startup or overall
renderer latency are all equivalent to xterm/VS Code.

## Tests and measurement

`terminal_panel::contrast::tests` uses independent exact reference vectors
from the reviewed upstream JS pure color functions, checks the decorative
character ranges, and exercises bounded correctness over 20,000 truecolor
values. `terminal_panel::render::tests` exercises actual parsed cells, native
painted foreground/background shapes, selection, cursor and dim behavior.

An informational ignored fixture,
`repeated_terminal_color_hot_path_measurement`, compares the same native
algorithm without a cache and with the warmed bounded cache using 460,800
repeated cell-color operations. An unoptimized local preflight observed
approximately 266 ms uncached and 186 ms warmed, with 30 initial misses and
no additional misses across the measured repeated palette. This is only an
isolated color hot-path observation, not production build performance or a
comparison against VS Code. Follow the separate tool-equivalent measurement
contract in `docs/performance.md` for renderer/PTY latency evidence.
