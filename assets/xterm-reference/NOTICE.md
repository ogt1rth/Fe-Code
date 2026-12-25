# xterm.js terminal rendering reference

Ferrous Code ports the contrast-color and cell-selection algorithm from the
MIT-licensed xterm.js packages referenced by the pinned Code OSS source. No
xterm.js JavaScript is bundled or executed by the native terminal renderer.
The packages were inspected against the exact SHA-512 integrities recorded in
Code OSS commit `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`'s `pnpm-lock.yaml`:

- `@xterm/xterm@6.1.0-beta.337`: `src/common/Color.ts`,
  `src/browser/renderer/shared/RendererUtils.ts`,
  `src/browser/services/ThemeService.ts`.
- `@xterm/addon-webgl@0.20.0-beta.330`: `src/TextureAtlas.ts`,
  `src/CellColorResolver.ts`, `src/Constants.ts`.

See `LICENSE-XTERM.txt` and `LICENSE-ADDON-WEBGL.txt` for the upstream license
and copyright notices. The Rust port lives in `crates/fe-app/src/terminal_panel/`.
