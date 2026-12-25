# Find in Files: named, unsaved working copies

Pinned Code-OSS `src/vs/workbench/services/search/common/searchService.ts` merges open editor matches and does not replace them with stale disk matches for the same resource. FE applies that precedence within its approved native file-workspace scope.

- Submission captures shared rope snapshots with editor ID, document instance/revision, and physical file identity. No file read, full-text copy, editor focus change, or save is required on the UI thread.
- The same bounded background traversal checks nested folder ownership, ignore rules, user globs, cancellation, aggregate scan budget, hit limit and real file identity. If a named dirty file contributes zero matches, its old disk matches stay suppressed.
- Each eligible snapshot is at most 1 MiB; all pinned snapshots total at most 8 MiB. Ineligible/too-large files count as skipped, never as saved-text fallback. More than 256 dirty scoped names refuses the search rather than mixing in stale disk results.
- Publication drops results superseded by a changed/new dirty working copy. Activation rechecks the workspace, editor ID, document instance/revision, path and identity. Refresh Search to refresh a stale result.
- An untitled buffer, an external file without a workspace owner, a missing file not returned by the traversal, and custom resource providers are not included. This is not live incremental search-on-every-edit or a claim that all VS Code Search providers are implemented.
