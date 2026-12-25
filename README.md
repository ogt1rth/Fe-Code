<p align="center">
  <img src="assets/Ferrous-Code-Logo-Original.svg" width="108" alt="Fe Code logo">
</p>

<h1 align="center">Fe Code</h1>
<p align="center"><strong>A native Rust-based alternative to Visual Studio Code</strong></p>
<p align="center">Familiar workflows. A native workbench. Performance measured, not promised.</p>

<p align="center">
  <a href="https://github.com/ogt1rth/Fe-Code/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/ogt1rth/Fe-Code?style=social"></a>
  <a href="https://github.com/ogt1rth/Fe-Code/actions/workflows/ci.yml"><img alt="Build and test" src="https://github.com/ogt1rth/Fe-Code/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/ogt1rth/Fe-Code/issues"><img alt="GitHub issues" src="https://img.shields.io/github/issues/ogt1rth/Fe-Code"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-works">Features</a> ·
  <a href="#performance">Performance</a> ·
  <a href="TODO.md">Roadmap</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

Fe Code is an independent, native Rust editor built around a rope-backed text
engine, GPU-capable egui/Glow workbench, and familiar Code-OSS workflows.
It incorporates source-derived behavior from Code-OSS and selected native UI
geometry from RSCode without using an Electron or WebView application shell.

**Status: developer preview / limited MVP.** This is a real editor with tested
local workflows, not a complete VS Code replacement or a claim of full extension
compatibility. The verified baseline is Intel macOS. Native validation on Apple
Silicon, Linux and Windows remains open. There is no signed public installer yet.
The [CI workflow](.github/workflows/ci.yml) configures complete portable-grammar
app builds/tests on macOS Intel and Apple Silicon, with a separate experimental
Windows **core-engine-only** matrix job (not a full Windows app build).
These are configured, not established platform guarantees.

<p align="center">
  <img src="assets/screenshots/editor-58be2ab.png" width="960" alt="Actual Fe Code native editor, showing a disposable Rust demo workspace with Explorer, syntax highlighting, line numbers and the minimap.">
</p>
<p align="center"><sub>Actual native client capture of the synthetic demo from development revision <code>58be2ab60fbf1c2deb1bedd779223b7320883b43</code> (2160 × 1420 physical pixels). This is an earlier renderer checkpoint, not a mockup or an exact screenshot of the latest source.</sub></p>

## What works

| Area | Implemented local workflows |
| --- | --- |
| **Editor** | UTF-8 text, rope-backed edits and bounded undo/redo, Unicode-aware navigation, split views with one canonical working copy, conflict-checked save, Find/Replace, minimap and syntax highlighting. Files at or above 64 KiB use an editable virtual viewport; interactive text files are limited to 16 MiB. |
| **Workbench** | Explorer, filename Quick Open, Command Palette, Go to Line, current-document symbols, source-derived native title and connected Fit tabs, independent group focus/scroll, tab drag/reorder/copy, and reviewed dirty close. |
| **Workspace** | Local folder and file operations, explicitly approved multi-root workspace preview, bounded workspace search and reviewed replacement, typed settings, bundled color themes, and clean saved-session layout metadata. |
| **Terminal & tasks** | Native Unix PTY tabs and splits, bounded ANSI rendering, selection/clipboard, reviewed process tasks and fresh review on rerun. A deliberate ordinary default terminal action starts a validated local login shell; alternate profiles and tasks require exact review. |
| **Source control** | Local Git status, inline/split diff, history, reviewed hunk stage/unstage, reviewed local commits, and buffer-only conflict resolution with undo. |
| **Languages** | Six Tree-sitter modes (Rust, JavaScript, TypeScript, TSX, Python, JSON), pinned TextMate grammar coverage with explicit budgets/fallback, bundled snippets, and opt-in local LSP tools with revision-checked responses. |
| **Extensions** | Public Open VSX metadata browsing, exact-version VSIX review/install, declarative contribution inspection and selected imports. A limited reviewed CommonJS host is separately exercised with controlled Node fixtures. No Microsoft Marketplace or general extension API compatibility. |

Fe Code keeps a clear boundary between viewing, editing and running code:
opening a project does not automatically execute a shell, task, language server
or extension. Explicitly selected native processes run with the user's OS
permissions. They are not sandboxed merely by being reviewed. The implemented
workbench does not silently overwrite dirty buffers or apply stale provider
edits.

Not yet: Save All/Auto Save, pinned/preview/wrapped tab strips, complete
Monaco-style editing (including virtual large-file wrap in this verified
baseline), general LSP/extension/provider interoperability, real debuggee and
test discovery certification, remote workspaces, notebooks, signed installers
or comprehensive accessibility and platform validation. See [TODO](TODO.md).

## Quick start

The exact verified development configuration uses Rust **1.94.0**, macOS
x86_64, a native linker and the locked crate dependencies. Install the normal
macOS command-line developer tools if they are not already available.

```sh
git clone https://github.com/ogt1rth/Fe-Code.git
cd Fe-Code
rustup toolchain install 1.94.0 --component clippy

# Resolve locked dependencies once, then build the portable grammar variant.
cargo +1.94.0 fetch --locked
cargo +1.94.0 build --locked --release -p fe-code --bin fe-code

# Open a fresh disposable example workspace.
./target/release/fe-code --demo

# Or open your own explicitly selected local folder.
./target/release/fe-code /path/to/folder
```

The portable grammar backend is the default. The specific verified
native-static configuration additionally requires Oniguruma **6.9.10**
with a linkable static library, its matching upstream permission notice,
and pkg-config. Once provisioned:

```sh
pkg-config --exact-version=6.9.10 oniguruma
cargo +1.94.0 build --offline --locked --release -p fe-code --bin fe-code \
  --features native-grammar-static
```

For a local unsigned Finder-launchable macOS bundle from an exact tested
Git revision:

```sh
RUSTUP_TOOLCHAIN=1.94.0 FE_CODE_GRAMMAR_BACKEND=native-static \
  tools/package/macos-dev.sh release "$(git rev-parse HEAD)"
```

The package script archives committed source, builds from that snapshot,
checks the executable and resources, and prints the local .app location.
It does not install, sign, notarize, launch or publish an application.
Use the portable backend when the exact static dependency is unavailable;
do not treat a build on another OS as tested platform support.

### Useful shortcuts (macOS)

| Shortcut | Action |
| --- | --- |
| ⌘P | Find a file in the active folder |
| ⇧⌘P | Command Palette |
| ⌘S | Save current working copy |
| ⌘F / ⌥⌘F | Find / Replace in editor |
| ⇧⌘F | Workspace Search |
| ⌘\ | Split editor |
| ⌘1 / ⌘2 | Focus editor group |
| Ctrl+G | Go to Line or Column |
| ⌘K, ⌘T | Color Theme picker |

## Architecture

The workbench is native Rust, using eframe/egui with Glow for rendering.
The core is split into focused crates so it can be tested without opening a
window.

- fe-buffer, fe-viewport and fe-editing: rope, indexed positions, small and
  virtual editor surfaces, canonical undo and editor operations.
- fe-workspace, fe-files, fe-watch and fe-find: bounded local file operations,
  disk identity, conflict checks, search and reviewed changes.
- fe-editor-groups, fe-settings, fe-theme and fe-keybindings: native workbench
  state, shared working copies, settings and input routing.
- fe-lsp, fe-dap, fe-terminal, fe-scm, fe-extensions and fe-marketplace:
  separately bounded local/tooling services.

A native renderer is a design choice, not proof that every workflow is
faster. We compare equivalent workloads and record regressions rather than
hide them.

## Performance

Historical, checked **workspace literal-search component** measurements
on Intel macOS: exact Fe revision `4f5762b` and the actual bundled ripgrep
executables from installed VS Code and RSCode 1.150.0. Five rotated measured
triplets per query over identical generated corpora (approximately 1.18 MB and
50.33 MB). All result records and corpus bytes were independently checked.

Median wall time in milliseconds (lower is better):

| Fixture / query | Fe | VS Code rg | RSCode rg |
| --- | ---: | ---: | ---: |
| Small / rare | 17.578 | 18.645 | 18.943 |
| Small / dense | 16.813 | 18.749 | 18.591 |
| Small / absent | 16.294 | 18.838 | 17.872 |
| Large / rare | 99.564 | 29.911 | 27.511 |
| Large / dense | 116.272 | 63.099 | 59.526 |
| Large / absent | 82.177 | 30.770 | 28.844 |

Fe won 14 of 15 small trials against VS Code rg and 15 of 15 against
RSCode rg, but lost every large trial against both, approximately 1.84–3.62×
slower by the recorded medians. These are search-backend process timings,
not whole-IDE startup, rendering, energy or memory comparisons, and they are
not measurements of the current source revision. No fastest-IDE claim.

The separate verified optimized Intel development bundle had a 32,595,680-byte
executable and 33,886,981-byte total application files. That is artifact disk
size, not runtime memory. See the [search comparison driver](tools/bench/search_three_way.py)
and [performance protocol](docs/performance.md).

## Verification

Source baseline `eb5555b9caebec3f678b6a91d6cb4fcba95d3cf5`
passed an exact frozen, offline, native-static gate:

- **1,216 workspace tests passed**, including **532 native app tests**;
  zero failures, 27 explicitly ignored (21 in the app).
- 61 headless viewport checks, 58 LSP and 30 DAP controlled-fixture checks;
  these additional suites overlap the workspace count and must not be added.
- Strict all-target Clippy passed with warnings denied.
- An independently checked optimized Intel package passed the same
  532 native app tests in release profile, 21 explicit opt-ins ignored.

This is historical local baseline evidence, not a GitHub Actions result or a
guarantee for subsequent source revisions. No physical input, every language
provider, every platform or full GPU/OS behavior is certified.

Run the full background gate on the exact committed source:

```sh
# Use the default portable backend for ordinary local/CI checks.
RUSTUP_TOOLCHAIN=1.94.0 tools/verify/frozen-check.sh "$(git rev-parse HEAD)"

# Reproduce the checked native-static configuration when provisioned.
RUSTUP_TOOLCHAIN=1.94.0 FE_CODE_GRAMMAR_BACKEND=native-static \
  tools/verify/frozen-check.sh "$(git rev-parse HEAD)"
```

The offline gate uses an immutable source export and one compiler job. It
does not open a desktop window, read a user workspace, or activate external
extensions or accounts. Initial locked dependencies must already be
available. Controlled opt-in native fixtures are described in their relevant
crate READMEs and are not silently run as part of default tests.

## Contributing

We welcome reproducible bug reports, focused Rust changes, source-derived
behavior tests and performance measurements with correctness oracles.
See [CONTRIBUTING.md](CONTRIBUTING.md) and the [roadmap](TODO.md).
A ⭐ helps others discover and support Fe Code.

## Star History

<a href="https://www.star-history.com/?type=date&amp;repos=ogt1rth%2FFe-Code">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=ogt1rth/Fe-Code&amp;type=date&amp;theme=dark&amp;legend=top-left" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=ogt1rth/Fe-Code&amp;type=date&amp;legend=top-left" />
    <img alt="Star History chart for Fe Code" src="https://api.star-history.com/chart?repos=ogt1rth/Fe-Code&amp;type=date&amp;legend=top-left" />
  </picture>
</a>

Live GitHub star history, rendered by [Star History](https://www.star-history.com/).
The graph may initially be empty until the repository receives stars. If the
live image is unavailable, see the [dated initial snapshot](assets/community/star-history.svg).

## Attribution and licensing

Fe Code is an independent project, not a Microsoft, VS Code or RSCode
distribution. Code-OSS pinned reference: `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`
(MIT). RSCode pinned reference: `dafea1fcdf7d9282d90fbd74d361bcbfd6827402`
(Apache-2.0 with retained notices). The workbench translates selected UI and
behavior into its native Rust renderer; it does not claim to ship RSCode's
whole GPUI toolkit or extension host.

See [LICENSE](LICENSE) for the first-party Apache-2.0 software terms,
[NOTICE](NOTICE), [third-party notices](THIRD_PARTY_NOTICES.md) and
[source provenance](SOURCE_PROVENANCE.md). Branding artwork is licensed
separately as documented in [branding](docs/branding.md). The
[Code-OSS MIT notice](docs/parity/CODE-OSS-LICENSE.txt),
[RSCode provenance and notices](docs/parity/rscode-reference/README.md),
[Codicons](assets/codicons/NOTICE.md), [Seti](assets/seti/NOTICE.md),
[xterm reference notices](assets/xterm-reference/NOTICE.md), and per-crate
licenses remain applicable to their respective incorporated material.
Third-party components retain their own terms.
