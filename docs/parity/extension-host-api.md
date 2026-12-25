# Extension host API compatibility for coding-agent workflows

Reference: the pinned Code-OSS revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d` (Microsoft MIT).
The public contract is `src/vscode-dts/vscode.d.ts`; the runtime routing
reference is `src/vs/workbench/api/common/extHost.api.impl.ts` and its
dedicated services. This is a capability audit and implementation order,
not a statement that a commercial coding-agent extension is compatible.

## What is actually implemented

- Manifest inventory recognizes bounded package identity, engine metadata,
  entry-point flags, activation declarations, dependencies and selected
  declarative contributions (themes, snippets, languages, keybindings).
  Unsupported contribution points are retained as metadata, not silently
  represented as working features. An engine declaration is not a
  compatibility calculation. A real Open VSX package can be installed
  inertly without being supported by FE Code's host.
- Explicit runtime approval binds the exact manifest, captured self-contained
  CommonJS source and selected local native Node fingerprint. The supported
  runtime rejects dependency graphs, unsupported module types, absent
  supported command declarations, native-reserved command IDs and invalid
  literal data. Opening a workspace, inspecting a package or installing
  a VSIX does not execute it. The separate process is **not an OS sandbox**.
  The user's account permissions still apply to approved code.
- Actual supported host APIs: asynchronous `activate`/`deactivate`,
  `Disposable` and `ExtensionContext.subscriptions`, declared
  `commands.registerCommand`, extension-local `commands.executeCommand`,
  and bounded literal no-action `window.showInformationMessage`.
  Native Command Palette rows appear only after the reviewed host actually
  registers a command; dispatch revalidates the current generation and
  registration and never forwards a native workbench command.
- Actual synthetic Node fixtures exercise approval, registration, native
  palette invocation, cancellation, disposal, protocol failures and
  literal attribution protection. No test runs a user's extension or sends
  their code to an external service.

## Source API gaps that affect coding-agent packages

| Stable API area | Pinned implementation reference | Current status / boundary |
| --- | --- | --- |
| Extension activation and package graph | `extHostExtensionService.ts`, `extHost.api.impl.ts` | One explicitly approved CommonJS extension, no dependency activation graph, automatic events, multi-extension runtime, ESM, bundled module tree loading, storage or secrets. |
| Commands | `extHostCommands.ts`; `commands` in vscode.d.ts | Own declared command registration and extension-local dispatch only. Native command dispatch, editor-command edit builders, arbitrary workbench command arguments, command enumeration and contributed menu context resolution are not supported. |
| Active text editor and documents | `extHostDocumentsAndEditors.ts`, `extHostDocuments.ts`, `extHostDocumentData.ts`; `window.activeTextEditor`, `TextDocument`, `TextEditor`, `Uri` | No implicit document inventory, workspace folder disclosure, active document text, URI, selections, events, save or mutations. |
| Configuration | `extHostConfiguration.ts`; `workspace.getConfiguration`, `WorkspaceConfiguration` | No raw settings service, scoped updates, inspect origins, or configuration-change subscriptions. |
| Webview panel/sidebar providers | `extHostWebview.ts`, `extHostWebviewView.ts`, `extHostWebviewPanels.ts`, `extHostWebviewMessaging.ts` | No HTML/script execution, extension-contributed webview views, resource URI mapping, serializer, or message bridge yet. |
| Terminal integration | `extHostTerminalService.ts`, `extHostTerminalShellIntegration.ts`; `window.createTerminal` | The native FE terminal is real, but the extension host is not a terminal API provider. No extension-owned PTY, shell command forwarding, sendText, or terminal events. |
| Editor mutations, language features and workspace edits | `extHost.api.impl.ts`, editor/document services | Native FE editor and LSP features do not imply equivalent vscode API exports. No extension text edits, workspace edit apply, file operations, provider registration or arbitrary resource access. |
| Chat and language models | `extHostChatAgents2.ts`, `extHostLanguageModels.ts`, `extHostLanguageModelTools.ts` | No general extension chat/model-provider API or credential forwarding. The separately reviewed native coding-agent/CLI workflow is not proof that third-party extension APIs work. |

## Explicit, incremental compatibility gates

1. **Read-only manifest compatibility audit.** Report exactly detected
   entry format, dependencies, activation declarations and unsupported
   contribution/API areas before activation; don't load modules, read
   undeclared assets, resolve npm packages or predict success from a
   package name. Static inventory is not a complete behavioral capability
   scan or security guarantee.
2. **One explicitly approved active-editor snapshot.** If the person
   chooses to share, capture only the exact currently open file's URI,
   language ID and bounded model text (not another file, workspace
   enumeration, selection, disk read or remote service). Review its
   identity, byte bound and digest alongside the runtime and commands;
   default is *not shared*. If implemented, expose the immutable snapshot
   via the stable `window.activeTextEditor.document` contract and supported
   read-only `getText()`/URI subset; no editor save/edit, file discovery,
   events or automatic snapshot refresh. The user must explicitly review a
   changed/new snapshot. The existing full-account-permissions runtime
   warning remains necessary; capability omission is not an OS sandbox.
3. **Explicit read-only typed configuration.** Opt in to a visibly
   reviewed immutable whitelist of supported editor settings only, never
   raw workspace/user config, arbitrary extension settings, credentials,
   paths or secrets. The stable `workspace.getConfiguration(section)`
   `get(key, defaultValue)` and `has(key)` subset can read that snapshot;
   refuse unsupported scopes, updates and implicit change subscriptions.
4. **Reviewed real editor/terminal/webview bridges.** Build distinct,
   versioned capabilities with explicit user-permission boundaries. An
   editor mutation should bind the exact current revision/ranges, show a
   real diff, ask for affirmative apply and preserve a single undo;
   no auto-save. Terminal operations should identify an explicitly
   approved owned session and exact reviewed shell/command input; no
   implicit command execution. Webviews need isolated resource
   containment, bounded message contracts and independent permission
   review before any trusted script execution or native workbench action.
   No generic untrusted HTML, arbitrary remote fetch or implicit OS bridge.
5. **Representative independently authored fixtures.** Each increment
   must prove the actual JavaScript API contract, not just presence of a
   function name. Use disposable temporary documents/metadata, exact
   approval and explicit local Node fixtures. Actual user/registry
   extension execution, code disclosure and credential use are not
   automatic test inputs.

A full VS Code-compatible extension host is a substantial additional runtime
and API project. Keep product compatibility statements aligned with
independently verified implemented subsets, and do not claim support for a
specific coding-agent extension based solely on its presence in the catalog.
