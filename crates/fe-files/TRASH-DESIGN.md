# System Trash is explicitly unsupported in this build

Fe Code does not permanently delete files, move them to a hidden project-local
trash directory, or fall back to recursive deletion.

A project-local trash directory is **not** a suitable default: it can expose
deleted file contents through other editors, Git add/commit, backups, or
workspace transfer, even if Fe Code hides it in the Explorer. No such folder,
marker or receipt writer ships in this crate.

## Future provider boundary

Source reference: pinned Code-OSS `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
`src/vs/workbench/contrib/files/browser/fileActions.ts` (`deleteFiles`,
dirty working-copy checks, explicit confirmation and useTrash flag);
`src/vs/platform/files/common/fileService.ts` (Trash provider capability and
operation validation). Microsoft upstream MIT notice in LICENSE-CODE-OSS.txt.
Fe Code intentionally rejects the upstream permanent-delete fallback if a Trash
operation fails.

1. A user explicitly selects a relative workspace path and confirms a **Move
   to System Trash** action; no automatic or background deletion.
2. The application checks every dirty open document, including descendants of
   a selected folder, and refuses while unsaved edits exist. Keep the dirty
   buffers intact if the provider fails.
3. The filesystem layer validates an existing selected-root regular file/
   directory using descriptor-relative no-follow parent traversal and source
   identity. Refuse root, links, special files, cross-volume and VCS targets.
4. A platform-native provider should promise recoverability in the OS Trash,
   report a checked outcome and never silently fall back to permanent delete.
   Restore needs explicit confirmation and no-overwrite semantics at the
   original path. Treat any ambiguous provider failure as "refresh/check
   location", not authorization to retry or delete.
5. macOS has a Foundation `NSFileManager trashItemAtURL:resultingItemURL:error:`
   API, but its path/URL-based invocation does not inherit this crate's
   descriptor-atomic no-follow rename guarantee when a workspace ancestor
   changes concurrently. Native restore behavior and recovery on supported
   volumes have not been verified. Do not turn on this capability merely
   because the binding compiles. A safer alternative would use a deliberately
   consented app-private **external** same-volume recoverable move service
   with scoped descriptors, collision-proof publication, crash-recoverable
   receipts and explicit restore; no such service is implemented.
6. Do not access or exercise the user's actual Trash or use their project files
   as test fixtures.

`FileOps::system_trash_available()` returns false.
`move_to_system_trash` refuses an unconfirmed request and returns Unsupported
for a confirmed valid path without changing files. The internal test-only
fake provider uses descriptor-relative no-replace moves within disposable
synthetic fixtures; tests cover confirmation, containment/refusal, fake
failure preserving data, and recoverable restore with destination conflict.
These tests verify the narrow proposed contract, not a real OS Trash API or
production trash availability.
