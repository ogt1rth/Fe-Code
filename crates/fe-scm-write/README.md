# Explicit local Git index actions

This is a deliberately narrow companion to `fe-scm`'s read-only status.
The UI captures an ordinary selected root and its existing .git directory
identity, then calls `FileTarget::capture` for the one visible selected
regular file before displaying final confirmation. Capture uses native
metadata only, without reading file contents or taking an index lock.
Only after confirmation it calls `stage_target(root, path, true, &target)`
or `unstage_target(...)`. The original root, .git directory, exact relative
file path and selected file version are bound to this target. An edit or
replacement after target capture requires selecting the file again.

`RootIdentity` and `stage_expected` / `unstage_expected` additionally let a
caller supply an already-approved physical directory identity from an
external workspace model. Never recapture a substituted root path to
satisfy such a check. Legacy `stage` / `unstage` are direct one-file APIs
without a prior selection token, not the native UI confirmation route.
A false confirmation returns before filesystem access. All these operations
belong off the UI thread; refresh status only against the same repository
identity afterward.

The multi-root native UI currently disables Git status, diff and index
actions rather than reopen an approved root via path-only libgit2 reads.
The ordinary local single-root UI revalidates the selected root and .git
directory before and after read-only status/diff. This is best-effort
replacement detection, not an approved descriptor-based read capability
or a guarantee against malicious mid-call path substitution.

Stage saves **the current saved disk bytes** to the selected index entry,
not an unsaved editor buffer. Unstage restores only that index entry's
HEAD blob/mode, or removes a newly added entry from the index. Neither
operation changes a worktree file, checkout, HEAD, commit, refs, remotes,
credentials, hooks or network. It does not run Git, scripts, extension
code or external filtering/transformation programs. Only ordinary existing
regular files are supported: deleted paths, patch hunks, rename groups,
symlinks, submodules and staging whole directories are not implemented.

## Publication and limitations

* Explicit root; no parent project discovery. Metadata and requested
  file components are opened with Unix descriptor-relative nofollow
  operations; exact recorded spellings and conservative normalized
  index collisions are checked. Expected root identity paths are traversed
  with nofollow for every ancestor. Root and .git identity, and when supplied
  the exact selected file version, are checked before index lock acquisition.
  Root and metadata identities and the stable file snapshot are rechecked
  before publication. Reject hardlinks, special nodes
  and cross-device paths. This is not a protection boundary against a
  malicious process concurrently swapping filesystem ancestry at
  syscall granularity: the selected repository must be trusted.
* The adapter accepts the conventional Git index lock before reading
  the original index. An existing lock is never removed. libgit2
  mutates a private temporary index copy, never the repository's
  index directly. The original bytes and metadata, selected file,
  config and HEAD are checked before descriptor-relative atomic
  index publication. It will not overwrite an index changed by
  a cooperating Git operation. No automatic lock recovery.
* Git SHA-1 object identifiers are calculated using libgit2. Any new
  blob is compressed in Git loose-object format, synced and installed
  with a native exclusive rename inside the opened object directory.
  Existing blob contents are verified before reuse. If a later index
  step fails, an unreferenced content-addressed object may remain,
  as with Git itself; the index is not published on that failure.
  Directory sync is best effort after successful publication.
* Only ordinary local SHA-1 repositories with an existing HEAD and
  index, no conflicts, no concurrent merge/rebase/sequencer state,
  no linked or separate gitdirs, shared/alternate object stores,
  sparse/split index, intent-to-add, or assume-unchanged entries.
  Native libgit2 SHA-1 parsing and serialization may rewrite
  optional index cache/acceleration extensions; selected ordinary
  entry IDs/modes and unrelated entries are the supported contract.
* Only conservative ordinary local config is supported. Includes,
  filter/external transforms, worktree redirects, non-default
  repository formats, special sections, multiline/escaped config,
  configured ignore/attribute paths and autocrlf are declined.
  A detached index copy is used for libgit2's ignore and attribute
  lookup; selected path content transformations are refused rather
  than omitted silently. System and user-specific Git configuration
  is **not** a promised equivalence: the mutation adapter supplies
  verified local configuration, never imports credentials or follows
  arbitrary config include paths. The UI requires an explicit
  selected path from the read-only status display; ignored untracked
  paths are additionally refused using the verified configuration.
  Never expose a "stage all" or forced staging action via this API.
* Bounded selected file (16 MiB), index (64 MiB), local rules/config
  (1 MiB each), path depth, directory spelling and metadata scan;
  object/ref traversal validation stops after 250,000 metadata
  nodes. Read-only libgit2 reference/object lookup is path-based
  and native object decompression is not a sandbox against corrupt
  malicious repositories. There is not yet a cancellation/deadline
  guarantee. APFS exact spelling tested on Intel macOS; Linux build
  and other filesystems remain unverified; unsupported platforms
  return explicit errors.
* No personal/user repository mutations were used in development;
  test fixtures are disposable synthetic repositories.

## Pinned Code OSS references

Observable per-file movement between Working Tree/Untracked and Index
groups follows Microsoft Code OSS checkout `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:
`extensions/git/src/repository.ts` `Repository.add` (selected resources
move to the Index group) and `Repository.revert` (selected Index
resources are reset against HEAD). `extensions/git/src/git.ts`
`add` and `revert` express the underlying selected-path Git
operations. This narrower Rust adapter uses libgit2 instead of those
subprocess commands. The original MIT notice is shipped adjacent in
`UPSTREAM-LICENSE.txt`. No claim of full Git extension parity.

## Exact one-hunk staging

An ordinary tracked UTF-8 file with no NUL bytes or mode change can
offer **Review stage hunk** in its unstaged native diff. The review
re-reads descriptor-bound snapshots using the same restricted Git
configuration and attribute validation as full-file staging, without
taking an actual index lock. It compares the independently generated
hunk against the previously displayed literal diff and shows the exact
hunk in a separate confirmation window. **Stage this hunk** requires
that confirmation and an opaque target matching the original root,
Git directory, selected file, full index and config snapshots, HEAD,
worktree blob and computed result blob. Any mismatch rejects the
action; recent unrelated index changes are never overwritten.

The selected range is generated from libgit2 index-to-worktree hunk line
coordinates and applied as a byte-range splice into the **indexed**
blob, preserving other hunks and previously staged content. The normal
verified loose-object publication and atomic single-index-entry
transaction then runs. No working file, HEAD, refs, hooks or unrelated
entries are modified by hunk staging. This deliberately rejects new or untracked files,
mode-only changes, transformed content, binary files, unresolved
conflicts, and over-budget text (1 MiB per side, 1,024 hunks and 64 KiB
selected hunk preview). The symmetric **Review unstage hunk** action reads the literal staged
HEAD→index diff and reverses only that selected range into the indexed
blob. Direction is part of the opaque review token; a staged-hunk
review cannot authorize staging or vice versa. Working-file bytes,
HEAD, other staged hunks and unrelated entries remain untouched.
Selected-line splitting and discard are not implemented.


## Reviewed local commit

An eligible staged repository can compose a message and choose **Review
Commit**. The independent read-only review verifies a nonempty staged
tree, exact index/config/HEAD/loose branch versions, ordinary tracked
blob modes and exact visible changed path list, local configured
`user.name` and `user.email`, and the message (a final newline is added
if absent). It generates the tree only in a private scratch object
database with the selected ordinary object store as a read-only
alternate. It does not write the real index, branch or objects.

The foreground **Create local commit** confirmation binds all of those
snapshots and the tree object ID. Publication acquires owned native
index, symbolic HEAD and existing loose local branch locks, checks
all exact reviewed versions again, generates an unsigned one-parent
commit in the scratch ODB, and publishes verified immutable tree and
commit objects descriptor-relatively. The final compare-and-swap is an
atomic rename of the verified owned branch lock. The real index,
symbolic HEAD and working files are never rewritten. No hooks or
network transport run. Standard existing ordinary HEAD/branch reflogs
are validated and locked in advance and receive their commit entries;
if an exceptional post-ref reflog publication fails, the result reports
the actual committed object ID and a reflog warning, not an alleged
uncommitted failure that could encourage a duplicate retry. As usual,
an interrupted pre-ref step can leave unreachable content-addressed
objects. The repository must be trusted, not a malicious concurrent
filesystem race sandbox.

Scope is intentionally narrow: existing loose local SHA-1 branch,
ordinary stage-zero regular index entries, explicit repository-local
author name and email; no missing required reflogs, active commit/ref
hooks, signing identity/config, linked/alternate repositories, unborn,
detached HEAD, conflicts, sparse/extended index or other concurrent
Git operations. Limits include 8 KiB message, 1,024 staged paths,
250,000 ordinary index entries and 16 MiB per existing reflog. Global
Git identity/config is not implicitly read or applied. No amend,
sign, reset, stage-all, commit-and-push or remote operations.
