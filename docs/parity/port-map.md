# Code - OSS → Rust source and regression port map

Reference checkout: `../vscode`, revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`. This is an actual-port plan,
not just a list of features to imitate. Each identifier below is a path in the
pinned Git tree. Read it with `git -C ../vscode show REV:PATH`; keep the clone
unchanged even when its working tree is sparsely materialized or changing.

## Workflow for translating a module

1. Read the original implementation, tests, interfaces and dependencies before
   specifying the Rust API. Record the exact commit and paths. Distinguish
   observable behaviors that must survive from Electron/browser/TypeScript
   implementation details which need replacement.
2. Port a deliberately bounded regression suite first, including the source
   fixture, expected values, negative controls and documented intentional
   changes (e.g. base-one UI position versus base-zero LSP position).
3. Translate the selected behavior into a native module and run the adapted
   tests. A Rust dependency is appropriate where it provides a better tested
   equivalent; record the replacement and prove the contract, rather than a
   line-by-line transliteration of every source file. The initial rope is an
   example: it is not a port of the upstream piece-tree representation.
4. Cite the exact source and test path in the new module/test. Preserve the
   upstream copyright and MIT permission notice on actual translated excerpts
   and retain required component notices separately. The pinned root notice is
   [CODE-OSS-LICENSE.txt](CODE-OSS-LICENSE.txt); ensure it follows copies and
   substantial portions in release packaging. Do not copy product logos,
   bundled commercial services or third-party code without its own license.
   Use a separate local Fe Code history; do not change the reference clone.
5. Record upstream behavior, Fe Code adaptation, exact test result and native
   application verification separately. A mapped path, independently written
   approximation, or ported unit test is **not** a complete compatibility claim.

## Source and test anchors

| Native lane | Source/interface to consult or translate | Regression anchor to adapt |
|---|---|---|
| Indexed editing and undo | `src/vs/editor/common/model/pieceTreeTextBuffer/pieceTreeTextBuffer.ts`, `src/vs/editor/common/model/textModel.ts`, `src/vs/editor/common/model/editStack.ts` | `src/vs/editor/test/common/model/pieceTreeTextBuffer/pieceTreeTextBuffer.test.ts`, `src/vs/editor/test/common/model/editStack.test.ts`, `src/vs/editor/test/common/model/modelEditOperation.test.ts` |
| Offsets and Unicode positions | `src/vs/editor/common/core/text/positionToOffset.ts` | `src/vs/editor/test/common/core/positionOffsetTransformer.test.ts`, `src/vs/editor/test/common/core/cursorColumns.test.ts` |
| Rendering, layout, GPU, viewport | `src/vs/editor/browser/view.ts`, `src/vs/editor/browser/viewParts/editorViewGpu/editorViewGpu.ts`, `src/vs/editor/browser/viewParts/viewLinesGpu/viewLinesGpu.ts` | `src/vs/editor/test/common/viewLayout/viewLineRenderer.test.ts`, `src/vs/editor/test/common/viewLayout/linesLayout.test.ts` |
| Editor tabs, splits, workbench state | `src/vs/workbench/browser/parts/editor/editorPart.ts`, `src/vs/workbench/services/editor/common/editorGroupsService.ts` | `src/vs/workbench/services/editor/test/browser/editorGroupsService.test.ts`, `src/vs/workbench/services/editor/test/browser/editorParts.test.ts` |
| Explorer and file navigation | `src/vs/workbench/contrib/files/browser/explorerService.ts` | `src/vs/workbench/contrib/files/test/browser/explorerService.test.ts` |
| Editor find and replace | `src/vs/editor/common/model/textModelSearch.ts`, `src/vs/editor/contrib/find/browser/findController.ts` | `src/vs/editor/test/common/model/textModelSearch.test.ts`, `src/vs/editor/contrib/find/test/browser/findModel.test.ts`, `src/vs/editor/contrib/find/test/browser/replacePattern.test.ts` |
| Workspace search | `src/vs/workbench/services/search/common/searchService.ts`, `src/vs/workbench/services/search/common/textSearchManager.ts` | `src/vs/workbench/services/search/test/node/textSearchManager.test.ts` |
| Quick inputs, commands, keybindings | `src/vs/platform/quickinput/browser/quickInputController.ts`, `src/vs/platform/keybinding/common/keybindingResolver.ts`, `src/vs/workbench/api/common/extHostCommands.ts` | `src/vs/platform/quickinput/test/browser/quickinput.test.ts`, `src/vs/platform/keybinding/test/common/keybindingResolver.test.ts`, `src/vs/workbench/api/test/browser/extHostCommands.test.ts` |
| Settings and theming | `src/vs/workbench/services/configuration/browser/configurationService.ts`, `src/vs/workbench/services/themes/browser/workbenchThemeService.ts` | `src/vs/workbench/services/configuration/test/browser/configurationService.test.ts`, `src/vs/workbench/services/themes/test/common/workbenchThemeService.test.ts` |
| Language diagnostics, completion | `src/vs/platform/markers/common/markerService.ts`, `src/vs/workbench/api/common/extHostDiagnostics.ts`, `src/vs/workbench/api/browser/mainThreadLanguageFeatures.ts`, `src/vs/editor/contrib/suggest/browser/suggestController.ts` | `src/vs/platform/markers/test/common/markerService.test.ts`, `src/vs/workbench/api/test/browser/extHostDiagnostics.test.ts`, `src/vs/workbench/api/test/browser/extHostLanguageFeatures.test.ts`, `src/vs/editor/contrib/suggest/test/browser/suggestController.test.ts` |
| Source control and diff | `src/vs/workbench/contrib/scm/common/scmService.ts`, `extensions/git/src/repository.ts`, `extensions/git/src/model.ts` | `extensions/git/src/test/git.test.ts`, `extensions/git/src/test/model.test.ts`, `src/vs/editor/test/common/diff/diffComputer.test.ts` |
| Terminal and task execution (trust gate first) | `src/vs/workbench/contrib/terminal/browser/terminalProcessManager.ts`, `src/vs/workbench/contrib/tasks/browser/abstractTaskService.ts` | `src/vs/workbench/contrib/terminal/test/browser/terminalProcessManager.test.ts`, `src/vs/workbench/contrib/tasks/test/common/taskConfiguration.test.ts` |
| Testing and debugging | `src/vs/workbench/contrib/testing/common/testService.ts`, `src/vs/workbench/contrib/debug/browser/debugSession.ts`, `src/vs/workbench/contrib/debug/browser/debugService.ts` | `src/vs/workbench/contrib/testing/test/common/testService.test.ts`, `src/vs/workbench/contrib/debug/test/browser/debugSession.test.ts` |
| Extension compatibility | `src/vscode-dts/vscode.d.ts`, `src/vs/workbench/services/extensions/common/extensionHostManager.ts` | `src/vs/workbench/services/extensions/test/browser/extensionService.test.ts`, `src/vs/workbench/api/test/browser/extHostDocumentsAndEditors.test.ts` |
| Webviews and notebooks | `src/vs/workbench/contrib/webview/browser/webviewService.ts`, `src/vs/workbench/contrib/notebook/browser/services/notebookServiceImpl.ts` | `src/vs/workbench/contrib/webview/test/browser/resourceLoading.test.ts`, `src/vs/workbench/contrib/notebook/test/browser/notebookServiceImpl.test.ts` |
| Workspace trust and recovery | `src/vs/workbench/services/workspaces/common/workspaceTrust.ts`, `src/vs/workbench/services/workingCopy/browser/workingCopyBackupService.ts` | `src/vs/workbench/services/workspaces/test/common/workspaceTrust.test.ts`, `src/vs/workbench/services/workingCopy/test/node/workingCopyBackupService.test.ts` |

## First adapted tests from this lane

`crates/fe-lsp/tests/upstream_port.rs` carries original copyright attribution
and identifies two directly adapted OSS regression scenarios:

- PositionOffsetTransformer `getPosition` / `getOffset`: same ASCII multiline
  test document, adapted to zero-based LSP indexing. The out-of-document
  extrapolation is intentionally rejected for this stricter boundary.
- Marker Service `changeOne override` and `changeOne/All clears`: adapted
  to two isolated Fe Code session stores, preserving another owner/session's
  diagnostic when the first is replaced/cleared. Not an implementation of
  MarkerService's multi-provider query API.

Both adapted tests passed independently alongside 11 original in-process LSP
tests using the copied fe-buffer and fe-lsp Rust source. This proves only the
subset named by those tests, not the full Language Server Protocol, the OSS
TypeScript test suite, or native UI language support.
