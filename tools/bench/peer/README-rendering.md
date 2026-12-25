# Rendering peer experiment: separate from text-buffer benchmark

**No accepted pinned Monaco or VS Code rendering comparison yet.** The earlier genuine [Code-OSS text-buffer](README.md) results are component-only. A browser editor and native egui editor have different rendering pipelines; CPU text/mesh generation, GPU/compositor paint, event-to-present and whole-app readiness must be measured separately.

## Pinned comparator and local blocker

Code-OSS 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d (code-oss-dev 1.152.0) provides a **real** standalone Monaco build target:
- `src/vs/editor/editor.main.ts`, `src/vs/editor/editor.api.ts`, `src/vs/editor/standalone/browser/standaloneEditor.ts`, `test/monaco/monaco.test.ts` (actual headless browser focus/type/undo/multicursor tests).
- `test/monaco/dist/core.html` loads generated core.bundle.js; `test/monaco/webpack.config.js` aliases `out-monaco-editor-core/esm/vs/editor/editor.main.js` and real editor worker plus CSS/fonts. `test/monaco/package.json` declares pinned build/test tools (Playwright, webpack, CSS/file loaders, Vite, Rollup).
- The local reference Git checkout is object-backed and lacks `out-monaco-editor-core`, `out`, `node_modules` and test bundle. Installed VS Code 1.150 is a separate version and its desktop workbench/worker bundle is not a runnable standalone pinned editor. A browser with no real bundle, or a hand-built DOM simulator, cannot provide comparator evidence.
- An isolated cloud host probe found Debian 13 x86_64, nine logical CPUs, ~9.7 GiB RAM and ~58 GiB initial free scratch disk; public Git upstream HEAD matched exact pinned revision. However rustc/cargo were absent and the Chromium command was just a wrapper whose actual `/usr/lib/chromium/chromium` was missing. Check official scoped user-space browser/toolchain availability and normal browser sandbox before any expensive build. Never disable browser sandbox or use user profiles. If unavailable, stop and report. Results from that Linux host would not be Mac performance results.

## Future accepted comparison

On an explicitly authorized spare Linux or macOS host, obtain the exact public upstream commit and official build dependencies in a new bounded scratch directory; build only Monaco editor-core and its real browser harness, record exact Git/lock/toolchain/artifact hashes. Transfer an explicitly reviewed frozen Fe source archive through the private authorized file channel, not a public Git remote. Use same host hardware, renderer settings, dimensions and workload; verify known actual text/selection result before sampling. Cap CPU/disk/time and clean up only own test processes. Do not weaken Chromium/Electron sandbox; if standard headless sandbox fails, the trial is invalid, not a speed win.

Matched component fixture: 4k/40k unique row markers, same UTF-8 data and LF-normalized line endings (Monaco text-model construction can normalize mixed EOL; keep raw mixed-EOL checks in buffer experiment). 900×360 points, same font face/size 12 points and line height 18, same scale, plaintext, line numbers, no wrap/minimap/indentation guide/whitespace overlays, no LSP/syntax/extension tasks. Verify actual DOM visible markers/range/selection for Monaco and equivalent native frame/visible content on Fe. Include middle, long line, last line, repeated seek/scroll, three-row selection, typed Unicode+undo. If available, record two comparable complete-render timings through the renderer/present boundary, scroll frames and input-to-present; separate CPU object construction (HTML/text galleys) from tessellation, raster/paint and compositor. Use raw distributions (at least 3 alternating process pairs, warmup, full OS/render/host provenance). Browser `requestAnimationFrame` and a Rust `ctx.run` or tessellation call are **not equivalent visible frame completion events**; do not divide them to claim a speedup. Fe Code app startup/memory must be compared to complete equivalent installed VS Code app using standard isolated profiles and exact features, not only standalone Monaco.

## Fe-only offscreen paint contract

Separate from prior headless CSV and peer-engine results: actual Fe virtual editor `tools/bench/paint_contract.rs`. Uses real egui text paint shapes and CPU `Context::tessellate` meshes at 4k and 40k mixed-EOL rows; no graphics surface/device/context or native app. Verifies bounded contiguous row markers, bounded mesh geometry and valid indices, three-row selection content and three actual fill rectangles, deterministic focused half-second caret on/off phases and no caret when viewport loses focus; exact original source/clean doc after seeks and selection. Reports separate CPU shape-generation and tessellation durations, shape/visible-row/mesh/vertex/triangle counts, and raw root repaint hint. No GPU pixels, OS event-loop idle/wakeups, compositor, full-app rendering or VS Code win follows from these checks.

One small synthetic test filter when build queue is free (no window):

```sh
CARGO_BUILD_JOBS=1 cargo test --offline --locked -j1 -p fe-code --example engine-sample headless_contract::paint_contract::tests
```

Optional bounded CPU-only observation when owner machine is idle:

```sh
CARGO_BUILD_JOBS=1 nice -n 10 cargo run --offline --release --locked -j1 -p fe-code --example engine-sample -- --headless-render-contract 3 > /tmp/fe-paint-contract.csv
```

Keep this CSV separate from prior `--headless-contract` (shape/line/worker) and peer buffer reports; no direct performance cross-pipeline comparison. Record exact passing source revision, renderer scope, host and sample conditions.

### Bounded real cloud browser probe outcome

The cloud capability check went beyond locating the wrapper: authorized temporary download of official Chrome for Testing stable **159.0.8154.112** Linux x64 archive succeeded (SHA-256 `6b10f4a9d82f26bff4c2ad4884f3ff955245de7cd8c9ec0745eee485fdd2f4eb`); actual x86_64 ELF, dependency inspection reported no missing shared libs. A standard sandboxed headless-only process with a fresh isolated profile, background network/sync/extensions disabled, and a synthetic local data URL failed **before rendering** (exit 134; `process_singleton_posix.cc:297`: `socket() failed: Operation not permitted (1)`; crash handler also reported ptrace not permitted). This is a host execution restriction, not a Monaco or Fe render result. No sandbox-disabling or security weakening was attempted, no Rust/Monaco build or private source transfer was started. The probe's own temporary browser directory (~614 MiB) was removed; no remaining Chrome/crashpad process was observed. A different authorized test environment with normal sandboxed browser capability is required for actual comparison.

The Fe-only test `headless_contract::paint_contract::tests::real_mesh_selection_and_focused_caret_contract` passed (1 test, 0 failures, 11 filtered, 0.11s harness duration) before checkpoint `1c8c75a`. This is correctness evidence for real CPU tessellation and caret/selection shape behavior without creating a window; not a render-speed comparison or GPU proof. Optional large-sample timing not run on the occupied Mac.
