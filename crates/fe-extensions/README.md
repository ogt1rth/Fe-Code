# Explicit extension inventory and opt-in snippet catalogs

Inspecting an explicitly selected, absolute, canonical (no symlink components) `package.json` reads only that manifest. The supported asset capabilities are separately selected snippet and color theme declarations. It does not scan extension directories, installed VS Code profiles, caches, home directories, marketplaces, dependencies, or arbitrary assets. It never installs or executes code. An extension which declares `main`, `browser`, activation events, or scripts can be inventoried, but those fields are inert. Manifest inspection does not start an extension host; see the separately approved CommonJS subset and RSCode fixture transport below. There is no claim of full VSIX/API compatibility.

```rust,ignore
let inventory = fe_extensions::Registry::load(&[selected_package_json])?;
for (pkg, theme) in inventory.themes() {
    println!("{} declares {:?} (not loaded)", pkg.manifest.id, theme.base);
}
```

Metadata registry: color-theme declarations (base/id/label/path); languages (ID, associations, aliases, raw first-line pattern, configuration/icon references); keybinding object or array (command ID and raw key/when/OS overrides; argument *presence* only); scoped/global snippets reference. Unknown contribution point names are shown as unsupported; no corresponding content is loaded. A path is lexical metadata only, not proof of existence or asset containment if filesystem state later changes. The consumer must not join & read/execute these paths without a separately reviewed anchored asset reader. Invalid record diagnostics reject individual recognized entries; invalid package metadata, excessive count/size, duplicates reject the selected batch. Registry retains origin of each declaration; it does not merge conflicting language IDs, activate commands, compile regex/glob expressions, resolve keybindings, activate themes on inspection, load snippets implicitly or resolve dependencies.

Limits: 512 KiB per strict JSON manifest, 8 MiB combined, 64 explicit package paths, 1,024 contribution declarations/manifest, 256 entries per string-array, 4 KiB per retained string, default serde_json nesting limit. Only regular files read by anchored directory descriptors + no-follow flags on Apple/Linux/Android. Other platforms fail closed. Contributions require portable relative paths: reject parent traversal, empty segments, absolute/drive/UNC/URI paths, backslashes, percent-encoded characters, trailing ambiguous spaces/dots; permit leading `./`. No automatic fallback to paths from filesystem links. No arbitrary extension-derived errors used as instructions.

## Native local inventory view

The sidebar adapts the pinned Code OSS `extensionsViewlet.css` structure:
28px search input, compact section headers/counts, a 62px identity row with
generic Codicon and flat contextual actions. The local-manifest filter searches
only the explicitly inspected manifest.
The separate Open VSX catalog in FE Code uses the `fe-marketplace` crate
for real public search/details and reviewed inert VSIX installation. The
catalog loads automatically when the Extensions view is deliberately opened
and uses bounded search-as-you-type, not default Explorer startup network.
It does not access Microsoft's proprietary marketplace or scan another
editor's installed profile. See docs/parity/marketplace.md.

## Try a declarative extension snippet

1. In **Extensions**, inspect a local extension's `package.json`, then expand **Snippet catalogs**. Inspection does not load any catalog.
2. **Import** one declaration. A background worker opens that exact relative JSON, JSONC or `.code-snippets` data file (at most 512 KiB), rooted at the *held* package directory. It rejects links, replaced package directories, nonregular files and invalid UTF-8. Parsing uses the manifest language as the default scope; an unscoped catalog preserves per-entry scope or global visibility.
3. In the Command Palette, choose **Insert Snippet**, search by prefix and select a result. Import alone does not change any buffer. Insertion is undoable. The last successful import is session-local and replaces the previously imported catalog, not bundled snippets. A failed import preserves the prior catalog. **Unload** in Insert Snippet drops the imported copy.

The inspected manifest is a snapshot, not a signature or a file-content guarantee. Catalog contents are read on explicit import and kept in memory; edits on disk are not followed automatically. This is data-only support, not an extension runtime, multi-extension install manager, or support for snippet variables and transforms.

## Try an extension navigation shortcut

Expand **Keybindings** for an inspected manifest. **Use shortcut** opts into one declared platform-specific binding for an existing native navigation command: Go to Line/Symbol, Quick Open, bracket jump, tab/group focus, Explorer, Search, Find or Problems. It never registers an extension command. Import does not execute anything. The control reports rejected conditions, key sequences or collisions without changing the previous shortcut.

FE Code requires a visible, focused editor and no Quick Open picker on top of any supported boolean `when` condition. Unsupported context keys, arguments, removal/bubble commands, bare typing, and collisions with a built-in shortcut or its prefix are rejected. Use one or two modified ASCII letters/digits: Cmd plus Ctrl/Option/Shift on Mac, Ctrl+Shift with no Alt or Meta elsewhere. Only the most recently selected binding is imported for this session; original native shortcuts remain. **Restore default shortcuts** removes it and resets any pending chord.

## Bounded declared theme source capability

`Registry::theme_source(package, index)` creates an inert token for one
manifest-declared color theme. Only a separate user-authorized resolution
should call `ThemeSource::resolve`. The loader reads that exact JSON entry
and relative, checked JSON includes; it shares the original directory descriptor,
rejects replaced roots, symlink components, oversized or changed files, and
caps reads at 512 KiB/file and 1 MiB total. Parent traversal, external URLs,
legacy TextMate files and external token-color paths are unsupported. The
manifest's uiTheme selects the actual Dark/Light/High Contrast kind. Stable
source ID is namespaced by package and path; each app acceptance needs a fresh
`fe_theme::ThemeSnapshot` generation even when those names match.

In the native Extensions sidebar, the explicit Color Themes Import action
resolves the selected data asynchronously and registers one local option in
the Color Theme picker. Selection is separate; failed import preserves the
previous local option. Merely inspecting a manifest reads none of these assets. Resolution is a
declarative data operation, not an extension install/activation or proof
of all VS Code theme semantics. No unrelated file is scanned.

## Code-OSS source contracts

Reference revision: `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`, Microsoft MIT (see LICENSE-CODE-OSS.txt).

- `src/vs/platform/extensions/common/extensionValidator.ts` — required name/version/engines.vscode, optional publisher/entry-point flags, semantic extension version. Engine declaration retained **without** compatibility calculation. 
- `src/vs/platform/extensions/common/extensions.ts` and `src/vs/platform/extensionManagement/common/extensionManagementUtil.ts` — missing publisher placeholder and case-insensitive extension identity (limited to safe ASCII identity components).
- `src/vs/workbench/services/themes/common/themeExtensionPoints.ts` — four theme base types; path and uiTheme required, optional labels and IDs.
- `src/vs/workbench/services/language/common/languageService.ts` — required ID, typed optional aliases/associations/configuration/icon; retained patterns are not compiled.
- `src/vs/workbench/services/keybinding/browser/keybindingService.ts` — collection or singleton declaration, command ID, raw keys/when, platform overrides. Empty platform override means no binding in this inventory only. Only the explicitly opted-in native navigation subset below can be used. Fe Code does not preserve arbitrary command arguments.
- `src/vs/workbench/contrib/snippets/browser/snippetsService.ts` — language-less snippets require .code-snippets; registered language check available as unresolved metadata, including caller-supplied known language IDs.

The Rust tests are adapted synthetic cases of these contracts, not the upstream TS test suite. Strict portable path, ASCII names, retained string limits, and no implicit asset reads deliberately narrow upstream behavior. No built-in extension manifests/assets are copied from the reference checkout, only MIT notice.

## Opt-in CommonJS host foundation

This is a separate-process compatibility subset, not the VS Code extension
host or a security sandbox. A caller must explicitly review a selected local
manifest and **absolute** native Node executable, display package/version,
exact entry/executable paths, SHA-256 fingerprints and declared command IDs,
and obtain a separate affirmative decision. There is no PATH lookup,
automatic activation, npm dependency installation or user-profile scan in
the host. The separate reviewed FE Code VSIX installer never activates code.

The current public backend supports one self-contained CommonJS .js/.cjs
entry with an explicit array of declared commands, no runtime package
dependencies, and a 128 KiB entry limit. Manifest and entry are read through
the held package directory; links and changed bytes fail approval. Verify
the selected native executable and source fingerprints again just before
launch. The reviewed executable is still launched by pathname: the immediate
fingerprint/stamp check narrows, but does not eliminate, a same-account
filesystem replacement race between verification and process creation. The
workbench sends the captured approved source text, never loads a mutable
original entry in Node. A separate process inherits no ordinary app
environment and uses a private temporary HOME/cwd, but the approved code still
runs with the account's OS permissions; this does **not** protect account
files, network, or deliberately escaped descendants from trusted code.

The independent CommonJS adapter supports `require("vscode")`,
`commands.registerCommand`, extension-local `commands.executeCommand`,
`Disposable`, `context.subscriptions`, optional async activate/deactivate,
and literal no-action `window.showInformationMessage`. Unsupported module
imports and APIs fail explicitly. Only predeclared nonreserved command IDs
may register; native commands are never forwarded. User invocations are
parameterless and can return only bounded literal primitives or errors.
No editor/workspace buffers, secrets, native command execution or business
services are exposed by these API stubs.

Rust controls a version/session/request-stamped, 256 KiB framed JSON protocol,
one active host/one operation in flight per session, 64 command registrations,
bounded literal display messages, a five-second operation deadline, and
owned child/group cleanup on timeout, malformed/unsolicited reply, or stop.
Native process launch is currently gated to macOS/Linux. A one-way cancellation token revokes review, verification, launch or a pending
operation; cancellation is checked during executable hashing and while waiting
on the protocol. The supervisor must poll while active and keep blocking host
work off the UI thread.

In **Extensions**, inspect one local manifest, expand **Extension Host** and
choose the exact Node executable using **Review selected Node runtime…**.
Review displays both source and executable fingerprints, paths, declared
commands and the full-account-permissions warning. **Activate reviewed code**
is a separate explicit action. The background worker owns the host, lists only
actual registered commands, supports **Run**, **Stop extension** (deactivate and
dispose), and **Abort** (revoke a pending or idle session). The local sidebar
shows bounded literal output and results. Closing the app cancels the worker.
Neither inspecting a manifest nor opening the Extensions sidebar starts code.
After an explicitly activated host registers a supported declared command,
the ordinary native Command Palette also offers its literal title, clearly
attributed to the extension with its command ID. The runtime generation and
registration are revalidated on dispatch, and a changed catalog suppresses
the stale keyboard/pointer acceptance frame rather than running a shifted
native action. Commands disappear while busy, after Stop/Abort, or when the
host fails. No native action or extension activation is inferred from a
catalog label; results/notices are bounded literal status/output text.

Provenance: Code-OSS pinned revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
`src/vs/workbench/api/common/extHostExtensionService.ts`,
`extHostCommands.ts`, `extHost.api.impl.ts`,
`src/vs/workbench/api/node/extHostExtensionService.ts`.
Tests use independently authored synthetic fixtures, not installed user
extensions. The ignored real Node tests require an explicitly supplied
existing runtime:
`FE_CODE_TEST_NODE=/absolute/path/to/node cargo test --locked --offline -p fe-extensions --test host_fixture -- --ignored`.
Do not run unknown or user extension code merely to test this backend.

## RSCode-derived fixture transport (not an extension host)

`host::rscode_bridge::FixtureTransport` joins the pinned 13-byte PersistentProtocol
reader and synthetic handshake into a single generation owner. It starts only
from an explicit identity/capability review token (`HandshakeFixtureOnly`),
with exact RSCode revision `dafea1fcdf7d9282d90fbd74d361bcbfd6827402` and
reference host version **1.151.0**. SHA-256 values in this review are caller
fixture metadata, not verified executable/bundle fingerprints. Fe's own
Code-OSS 1.152.0 baseline is not assumed protocol-compatible.

This module performs no file, socket, network, process, workspace, activation
or RPC operations and adds no UI/automatic startup. Its only Regular output
is the fixed synthetic no-workspace, no-extensions, no-autostart init JSON
and an explicitly requested fixture Terminate byte. It does not execute
extensions, read user source, fetch a real host or enable a marketplace.

An exclusive owner feeds at most 64 KiB per read, with 1 MiB fixed payload
ceiling, at most 256 decoded frames/read and one retained partial frame.
The outgoing FIFO caps four frames and 8 KiB of retained encoded bytes
(including partially consumed buffers). The caller must tick independently
of reads/writes and report truthful byte progress; Regular ID acknowledgement
cannot outrun completely consumed frames. Unknown/malformed input, illegal
sequence/ACK, post-handshake RPC, trailing bytes after Disconnect, partial
EOF and deadlines fail closed, discard pending buffer/queue and cannot
reopen. Old generation events cannot consume bytes, cancel or advance
the clock. A valid protocol close is not OS process shutdown. Cancellation
only revokes this in-memory generation; there is no child process to reap.

Source: RSCode `native/crates/exthost/src/frame.rs` (wire layout and message
kinds), `lib.rs` and `session.rs` (handshake sequence and init data), exact
pin above; adapted for validated limits, cancellation and fixture-only
policy. RSCode Apache-2.0 with `LICENSE-RSCODE.txt`, `NOTICE-RSCODE.txt`
(Copyright Artur Rok); upstream Code-OSS `src/vs/base/parts/ipc/common/ipc.net.ts`
Microsoft MIT, `LICENSE-CODE-OSS.txt`. Real integration requires separately
pinned lawful host source/dependency/build provenance, exact executable and
bundle identity review, transport and subprocess isolation/cleanup,
per-capability RPC routes, and actual benign synthetic fixtures. Those
are missing, not implied by tests of the framing or handshake.
