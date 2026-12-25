# Fe Code performance & correctness gates

Status: measurement harness, not a speed claim. A compact workbench with fewer features is not evidence that a fully compatible editor is faster. Reference checkout at kickoff: microsoft/vscode, 37fc5ba5256. Installed VS Code used for any app-to-app trials is a separately versioned binary, **not** necessarily that source revision.

## Reproducible workload

`python3 tools/bench/fixture.py <new-directory>` creates a text-only UTF-8 workspace: 257 files, 723,661 bytes, eight matching lines for `fe_bench_unique_needle`, all in `note_15.txt` in different groups. The manifest content digest is `b8cef15e8f11dcbb63ab3530fc5ec4d0254f84881ad6790f7a2ec7df9ced1dbe` (SHA-256 of ordered relative names plus per-file digests, not a Git commit). Rerun only with a new path. The generator doesn't build or execute project contents. A changed size, count, or digest is a different workload.

Native manual acceptance before interpreting timing: open **the folder**; expand group_0; find the right file by name; text-search for the sentinel; check for eight hits; open a hit; edit, undo, redo, save; reopen the saved file and compare with expected UTF-8 bytes using a disposable copy. Verify unsaved changes are not silently lost on close or external modification. Report which steps were exercised in the native UI; a CLI unit test alone is not a UI pass.

## macOS static-text window/idle trial

Build with `cargo build --release --locked -p fe-code`. With a spare interactive desktop session, run:

```sh
python3 tools/bench/native_compare.py --fe target/release/fe-code --pairs 3 > /tmp/fe-window-trials.json
```

The harness launches real transient foreground windows; it is an explicitly opt-in test on an available desktop, never part of source-release CI. Do not use it while someone is actively typing on that display. No Accessibility injection or screen capture. It prepares a new home/config and VS Code profile/extensions directory per trial; disables user extensions and telemetry; uses the macOS IP network fence by default. The explicit --normal-app-isolation mode retains normal application/Electron isolation and fresh profiles but has no hard network fence; use only with operator authorization, and report the difference. No pre-existing editor is closed. The two editors receive exactly the same UTF-8 file path; the file argument is not a folder-open benchmark. Test sessions terminate after sampling. If a launched application delegates to an unrelated process and exits, the trial fails rather than silently timing the wrong process. A missing compiler, sandbox, interactive WindowServer or suitable binary is a failed prerequisite, not a zero.

- **Window appearance:** elapsed time from launch request to the first observed on-screen layer-0 window belonging to the launched process or a descendant, at least 300 × 160 points. Sampling approximately every 0.1 s plus process enumeration and query overhead. **Not** time until text is visible, interactive or search indexing finished.
- **Idle window RSS:** median of seven summed process-tree RSS samples (KiB), starting three seconds after the first window. Not physical footprint: shared pages may be counted more than once. May include startup work. Does not include WindowServer or GPU memory. No sampled RSS implies no result.
- Alternate app order by pair; use at least three pairs and report individual trials plus median/range. New profile each trial; OS caches **not** cleared. Never call this a cold disk launch; background compilation, indexing and other loads invalidate comparisons. Check both apps actually open the fixture in separately witnessed UI sessions; no claim of interaction latency from a window alone.

## Required before a performance or parity claim

1. Record exact Fe Code commit, dirty state, binary digest, compiler and profile; competitor build, extensions, enabled features and renderer; display mode, power state, workload, sample count, raw trials and failures. Do not compare optimized VS Code against a Rust debug build, or report a debug timing as release.
2. Add larger fixtures for long lines, many short lines, emoji, combining characters, CRLF and large directory fanout. Pair measured editing/search with expected bytes and result counts. Measure typing-to-screen and scroll frame times (p50/p95/p99), search and large-file readiness with the **same visible completion event**. Capture idle and loaded CPU/RSS, measured GPU/frame times, battery and native accessibility/IME. If unavailable mark not run.
3. Compare the same task with comparable features: e.g. LSP, Git, diagnostics and a pinned extension enabled in both only when support exists. Disable or isolate unrelated extensions for a measured base run. No percentage or all-hardware win from a single Mac, or a startup smoke alone.
4. Test release and packaging on real target architectures, gate production status on correctness, recovery and accessibility as well as speed; record results on subsequent changes. Never infer render performance from file throughput or silicon support from compilation.

## Rust operations sample (separate from UI)

Generate a disposable fixture using the command above; run `cargo run --quiet --release --locked -p fe-code --example engine-sample -- /path/to/that-fixture`. The sample rejects unexpected results and prints CSV in microseconds after one warmup. Nine samples cover (a) literal workspace search for the eight expected file/line matches, including filesystem enumeration and text read, (b) reading start.txt into a Document, (c) 1,024 byte-safe inserts, each followed by undo, at indexed line starts in a 48× repetition of the start file. File save, watch events, input handling and rendering are **not included**. The 48× buffer construction/check and CSV emission are outside the edit timer. The checker must recover the original bytes and pristine saved revision. Do not divide a batch time by 1,024 and call it input latency.

## Visual fidelity is a separate gate

Reference is **microsoft/vscode at 37fc5ba5256**, Dark 2026, Modern UI, default density. An installed VS Code copy at another release, Dark Modern's older colors, and a marketing screenshot are not interchangeable baselines. Upstream files: `extensions/theme-defaults/themes/2026-dark.json`; `src/vs/workbench/browser/parts/{activitybar/activitybarPart,statusbar/statusbarPart,editor/editorTabsControl}.ts`; `src/vs/workbench/contrib/modernUI/browser/media`; `src/vs/workbench/browser/media/floatingPanels.css`. Cite reference theme and feature settings when judging differences.

Use a Fe-native app-client capture of a synthetic workspace with a text file open, side bar visible and panel/overlays closed. At default zoom target 1080 × 710 logical pixels, correcting for screenshot backing scale and excluding OS frame shadows. Run `python3 tools/bench/visual_gate.py <client.png>`. It checks dominant surface colors only (editor #121314 and Explorer #191A1B) using two fixed non-edge regions with tolerance; anti-aliasing, text and thin borders do not count as false passes. A pass **does not** establish geometric, typographic, interaction, layout or pixel parity. Do not substitute a hand-drawn screenshot and claim a real comparison.

Compare independently: title/command center 35 logical px, 36px activity buttons spaced 8px apart, 24px icons, outer gutters 4px, 22px Explorer rows, 28px Modern pane headers, 32px modern normal multiple-tab row (29px connected-tabs mode), breadcrumbs 22px, status base 22px with another 6px bottom padding for floating parts. Confirm exact upstream layout feature settings; e.g. frosted glass, connected tabs, compact density, macOS title controls and native text rendering can change apparent results. Resizable sidebar width is not a universal constant. Check Explorer icon placement, tab shape, selected-file highlight, gutter alignment, text baseline, palette focus, file save and search with actual interactions in addition to reference colors. A true screenshot delta needs the same OS, font, source/settings, file, theme, backing scale and viewport with a working reference renderer; this is not established by this test.

The optional visual-gate --connected-tab measurement is specifically the older 29px Code-OSS connected band check, not validation of the source preview's RSCode-derived 32px Fit tab strip. Check actual current App::draw geometry, theme, backing scale and interactions separately.

### Saved baselines

File-backed native tabs retain exact saved contents as persistent rope snapshots, rather than retaining a separate full-file UTF-8 `String`. The snapshot initially shares its tree with the editor; later edits copy affected rope nodes. Save conflict checks and external-change detection compare all original bytes across chunk boundaries, not timestamps or a lossy fingerprint. A large save can still transiently allocate the complete output and original on-disk contents. This is a measured-by-test sharing property, **not** a before/after whole-process RSS result.

## Tool-equivalent terminal and extension performance

The terminal's existing bounded PTY fixtures are correctness tests, not
latency benchmarks. Once split panes and platform profiles pass native input,
use the same explicitly approved disposable process and screen dimensions in
both editors. Record start-to-first-prompt/known marker, input-to-visible
response, fixed progressive output and ANSI/alternate-screen rendering,
resize-to-correct-grid, idle CPU and process-tree RSS. Compare identical
shell/profile and startup files (or the same explicit clean profile), correct
terminal dimensions, scrollback capacity, foreground/background group count,
cursor and visible output; separate subprocess time, transport and renderer
latency. Do not infer xterm-equivalent behavior or speed from byte throughput.

A real extension host adds a second process and its startup/IPC costs. Test
the same supported opt-in fixture API behavior in both products, measure
review/hash time separately from activate-to-command-available, command
round-trip and deactivation/reap. Count the full process tree, not just Rust
editor RSS. Registry download latency depends on service/network/cache and
must be kept separate from extension execution. Use exact same package
version and license under isolated profiles; do not use proprietary
Marketplace access for FE Code (see [registry gates](parity/marketplace.md)).
Do not report faster extension activation until both run equivalent code
with equivalent API behavior and verification enabled.

## Historical component evidence and next measurement

The [public README](../README.md#performance) records checked historical three-peer literal-search medians for the exact older 4f5762b driver against both installed bundled rg executables. Fe wins most small trials and loses every large trial. Individual raw reports from development hosts are not part of the source-only repository. The historical driver requires its exact inputs/preparation, not a new source clone. A new comparison requires a new report tied to its actual source and comparator versions.

See the [workspace search peer protocol](../tools/bench/README-search-peer.md), [text buffer latency](../tools/bench/peer/README.md), [process RSS/CPU](../tools/bench/peer/README-memory.md), and [headless renderer contract](../tools/bench/peer/README-rendering.md). Whole-application feature-equivalent launch-to-edit, CPU/GPU/memory, input/scroll and energy comparisons remain open. Never infer them from component results, an invalid reference renderer or a screenshot.
