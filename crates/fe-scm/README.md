# Source control (Git inspection)

This library is an initial native source-control adapter. It implements the
two-column staged/unstaged status contract and per-file diffs used by Code OSS,
while avoiding its subprocess-based Git integration for these operations.

Reference: local Code OSS checkout `37fc5ba5256`,
`extensions/git/src/git.ts` (`IFileStatus`, `GitStatusParser`,
`getStatus`, `diffIndexWithHEAD`) and `extensions/git/src/test/git.test.ts`
(the distinct untracked paths fixture). The status display and that test's
observable contract are adapted from MIT-licensed Microsoft Code OSS.
See the adjacent original upstream license.

The implementation itself is Rust with a native libgit2 dependency (not a
pure-Rust reimplementation of Git). It does not invoke installed Git or other
programs, run hooks/external diffs, operate on remotes, stage anything, or write
the Git index. SSH and HTTPS transport features are disabled. An explicit
ordinary local repository root is required; parent discovery and linked
worktrees are not supported. No arbitrary workspace commands are executed.
A repository with changed or selected externally filtered paths is declined;
the status is not a promise of external-filter equivalence for unchanged files.

The UI should call status/diff on a background worker, not the frame loop.
Status publishes at most 50,000 changed paths, but native traversal and
allocation can still be large; there is not yet a cancellation/time guarantee.
The selected patch is limited to 2 MiB of output and 8 MiB file-size binary
classification. Large/binary files may be represented only by a change marker.
Patch text is UTF-8 lossily decoded for display; Unix path bytes are preserved.
## Merge Changes

Unmerged paths appear once in the native **Merge Changes** group, rather
than twice under Staged Changes and Changes. The two-letter status and
hover description distinguish Git's seven conflict states (DD, AU, UD,
UA, DU, AA, UU), corresponding to the pinned Code OSS
`extensions/git/src/repository.ts` merge resource group. Select a row to
preview **base (stage 1), current (stage 2), and incoming (stage 3)**
straight from the index. The working file may contain an in-progress
resolution; the preview deliberately does not substitute it for a stage.
Absent, binary, submodule and over-budget versions have explicit markers.
A merge row has no stage/unstage action. Reading it does not resolve a
conflict or change the index or working file.

The panel indexes its display rows when status changes and only lays
out visible rows while scrolling. Patch and merge previews are also
indexed on the Git worker, and the native preview renders only visible
rows. Very long lines receive UTF-8-safe continuation rows to bound text
shaping; **Copy preview** preserves the original preview exactly.
Unified patches support next/previous hunk jumps (including the last
hunk); raw conflict-stage file contents do not get interpreted as
patches. Native status traversal and patch
construction still run on a worker. Interactive three-way editing,
conflict resolution, rename similarity detection, submodule status,
and global extension API compatibility are not implemented.

## Local commit history

Choose **Commit history** in Source Control to inspect the selected
single-root repository's HEAD, including detached HEAD. The panel follows
first parents only: a merge is identified by its parent count, but commits
on its other branches are not separately traversed. Select a commit to
read its hash, author, subject and bounded message. **View commit diff** compares
the selected Git tree to its first parent's tree, or the empty tree for an initial
commit. The result never substitutes today's working file or staged changes.
The same binary and 2 MiB patch limits apply as in local change previews;
submodules are omitted. **Older** and **Newer**
navigate 32-commit pages pinned to object IDs; a concurrent new commit
does not shift a page under the cursor. **Refresh HEAD** explicitly starts
a fresh view. An unborn branch has no history yet. The panel retains one
page of content and up to 64 previous page pointers.

This is a local, read-only subset of the Code OSS Git history provider
(`extensions/git/src/historyProvider.ts` at the revision above), not a
branch graph, file history, history search, checkout or network operation.
Untrusted repository text is rendered as plain text, with bounded previews
and control characters replaced. Commit objects larger than 1 MiB, missing
objects and unsupported repositories report an error; nothing is fetched.

## Native pane presentation

The Changes and local commit-history panes adapt the 22px rows, compact
action affordances, provider labels, hover-only row actions and trailing
resource-group counts from pinned Code OSS
`src/vs/workbench/contrib/scm/browser/{scmViewPane.ts,media/scm.css}`.
The separate resolved `gitDecoration.*ResourceForeground` and `badge.*`
theme colors are used instead of editor-gutter colors. Changed files show
their basename and relative parent, with full paths in tooltips. Resource
groups collapse independently without losing their counts; a large status
list is still virtualized. The commit-message editor and **Review Commit** action support explicit
review and confirmed narrow local branch commits through `fe-scm-write`;
the action remains inactive without staged changes or a message. Empty, failed and
not-yet-loaded statuses remain distinct. The commit list represents only
observed first-parent relationships, not an inferred all-branch graph.

### Native diff editor

A selected staged, unstaged, conflict, or immutable commit preview opens
as a temporary read-only central editor tab, without replacing the
underlying editable working copy. The native layout adapts the original
and modified editor arrangement and changed-region presentation from
`src/vs/editor/browser/widget/diffEditor/{style.css,components/diffEditorEditors.ts}`
and uses resolved Git diff line and gutter theme tokens. Unified patches
can switch between aligned side-by-side and inline displays. Old/new
line numbers derive from actual hunk ranges; changed lines align with
their counterparts, and absent lines remain blank. No fabricated
unchanged file contents are added: these are bounded changed-region
previews. Very wide split lines may be clipped; Inline mode reveals
the full horizontally scrollable preview. Copy preserves the literal
patch. Merge-stage previews stay inline because arbitrary stage content
must not be misinterpreted as diff markup. A reviewed selected hunk
uses the same exact index-bound confirmation workflow in either layout.
