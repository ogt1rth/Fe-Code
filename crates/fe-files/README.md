# fe-files

Explicit selected-workspace explorer mutations. One user-selected root
directory, relative paths only. On the validated Intel macOS backend, each
parent component is opened descriptor-relative without following links. The
root identity is rechecked before mutation; renamed/replaced roots need reopening.

## Identity-bound Explorer confirmation

Use `FileOps::open_expected(absolute_path, (dev, ino))` with identity obtained
from the already-open selected workspace directory capability, **not** the
current pathname after a dialog opens. This variant walks the original absolute
path without following symlink ancestors or a final symlink, compares the
opened FD identity, retains the FD, and revalidates the original path before
each subsequent operation. It also requires exact stored spelling for existing
descendant components/source names (bounded directory-name checks) and
refuses linked regular-file source aliases. Neither an ordinary nor expected
root may itself be within a version-control metadata or transaction staging
directory (ASCII case-conservative components). The legacy `open` API remains
available for an explicit ordinary path selection, not for recapturing a
replaced approved root.

The GUI's retained mutation scope captures the exact source device/inode and
parent for Rename before final confirmation via `inspect_existing` and
`parent_identity`. `rename_expected` checks those and the selected destination
parent identity against the actual opened descriptors. `create_file_expected`
and `create_dir_expected` likewise bind the previously inspected destination
parent. No overwrite fallback. A root, source, or parent substituted after
selection/planning is refused; publication also rechecks parent/source
identities. The GUI must still verify the selected approval generation,
deepest approved-root ownership and open-working-copy conflicts.

`conservative_path_key` is a Unicode-normalized lower-case component key
used only to **refuse** ambiguous aliases during scope/open-document conflict
preflight. It is not a promise of filesystem equality or full platform
collation. Some distinct names on a case-sensitive volume may intentionally
be declined. Actual backend checks use no-follow descriptors and native
no-replace behavior, not this string key as authorization.

## Supported operations

- `create_file(path,text)`: UTF-8 text, at most 16 MiB, no embedded NUL.
  Publishes an exclusive, same-parent staged file via native no-replace rename.
  It syncs bytes before publication and cleans up its own staging file on a
  failed publication. This does not promise power-loss directory durability.
- `create_dir(path)`: exactly one directory under an existing parent.
- `rename(from,to)` or `move_path(from,to)`: existing regular file or directory,
  existing destination parent, **no overwrite**. Moves use native
  `renameat_with(NOREPLACE)`; no delete-and-replace or cross-volume copy
  fallback. No traversal through symbolic links or mounted child volumes;
  moving a regular directory does not follow any links inside it. Root
  and VCS metadata mutation paths are refused. Same valid path is a no-op.
  ASCII case-only spelling changes on the tested case-insensitive APFS
  volume use the same exclusive native rename, after verifying exactly one
  actual spelling and matching source identity. A distinct stored target
  (including a hardlink) remains a conflict. No plain-rename fallback.
  The spelling scan is bounded; broader case-folding/normalization is not claimed.
- The returned `Change` contains the type, source/destination and whether
  anything changed; `affected_parents` lists the tree directories to refresh
  once each, and `retarget` maps an open document's relative path to its new
  location (including descendants of moved directories).
- New files/directories use private permissions (0600/0700 before umask).
  The application remains responsible for showing and confirming explicit
  operations and preserving dirty editor buffers.

**System Trash, permanent deletion, cross-workspace moves, multiple-file atomic
transactions and copy are not enabled.** See TRASH-DESIGN.md for the explicit
unsupported API and fake-only provider contract. In particular, no permanent-delete fallback is
exposed. A GUI must not present these capabilities as working. This is a safe
user-facing subset, not an isolation boundary against an adversarial process
concurrently exchanging workspace entries at syscall granularity. The backend
rechecks parent/source identities before publishing and refuses destinations
that appear concurrently. Linux/Android share candidate native primitives but
have not been independently exercised. Windows and other platforms return
Unsupported.

## Source provenance

The contracts are derived from the user-provided Code-OSS clone at
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`.

- `src/vs/platform/files/common/fileService.ts`: `createFile` validation and
  create event, `doMoveCopy` exact-path no-op, provider validation and overwrite
  check. This local implementation intentionally narrows the upstream
  functionality: missing target parents are rejected instead of mkdirp,
  overwrite is never accepted, and regular directory moves are native
  exclusive same-volume renames rather than cross-provider application-level
  copies.
- `src/vs/workbench/contrib/files/browser/fileActions.ts`:
  `validateFileName`/rename handler collision policy. Delete/trash are explicitly
  deferred instead of translating destructive behavior without a confirmation UI.
- `src/vs/platform/files/test/browser/fileService.test.ts`: adapted test
  cases “still requires overwrite permission” and “does not replace the target
  when the source is missing”; added real-filesystem concurrency/no-replace,
  path containment and root-identity cases.
- `src/vs/workbench/contrib/files/test/browser/explorerService.test.ts`:
  adapted descendant reachability and parent invalidation expectation from
  “preserves folder descendants, renames and recursive nesting refreshes”.

The source-derived descriptions/test expectations retain the Microsoft
copyright and upstream MIT notice (`LICENSE-CODE-OSS.txt`). These tests do not
verify the Explorer renderer, dialog flow, event delivery or dirty-tab relinking
in the application. All native operation tests use disposable temp fixtures.

Run `cargo test -p fe-files -j 2` once the crate is registered in the workspace.


## Read-only Explorer sorting

`ExplorerSort::compare` takes two borrowed `ExplorerEntry` names, directory
flags, optional nesting flag and optional caller-supplied modified timestamp.
It performs no metadata or filesystem reads. Default policy folders first;
also files-first, mixed, type, folders/nests/files, modified recent-first,
and reverse. Type treats dotfiles as names rather than extension groups.
Natural numeric runs compare without integer parsing (including huge digit
runs); equivalent runs are disambiguated shorter-first. Upper/lower modes
group initial cased names, with uncased names first; Unicode mode compares
UTF-16 units like JavaScript. The natural comparator is a deterministic
locale-independent approximation, **not** complete `Intl.Collator` behavior.
Invalid UTF-8 names sort distinctly rather than sharing a lossy display key.
Missing modified timestamps sort after known timestamps.

Derived from `src/vs/workbench/contrib/files/browser/views/explorerViewer.ts`
(`FileSorter.compare`), `src/vs/base/common/comparers.ts` and
`src/vs/base/test/browser/comparers.test.ts`. Translated numeric, leading-zero,
dotfile, extension, Unicode and case-grouping cases plus strict ordering
regressions. Workspace roots themselves are not sorted by this sibling-entry
helper. Rendering and settings wiring remain the application's responsibility.

## Additional working-copy and multi-root constraints

The app's isolated `multiroot_mutation.rs` uses the expected-root capability
for ordinary and approved multi-root mutation dialogs. It refuses crossing or
moving approved nested-root boundaries without probing the other roots,
rejects a destination overlapping a live working copy even if its disk file
has disappeared, and returns precise paths to retarget only after successful
IO. Dirty source copies are not read/replaced by the filesystem planner.
This models source-derived dirty-file move/no-overwrite expectations from
`src/vs/workbench/services/workingCopy/test/browser/workingCopyFileService.test.ts`
("move - dirty file", "move - dirty file (target exists and is dirty)") and
`src/vs/platform/workspace/test/common/workspace.test.ts` (closest nested root).
These are explicitly selected one-root operations, not cross-root moves.
Metadata identities and before/after rechecks do not guarantee isolation
against hostile concurrent directory exchanges between kernel calls; native
no-replace publication still prevents target overwrite. No actual user
workspace or OS Trash is touched by these tests.
