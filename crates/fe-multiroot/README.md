# Local multi-root workspace model

This crate models **explicitly approved** local folders from a user-selected
`.code-workspace` file. It is a foundation for an eventual multi-root
Explorer and command routing; the existing single-root workbench is not
automatically replaced by registering this crate.

## Preview and approval

* `WorkspaceDraft::load(path)` reads exactly the selected absolute workspace
  file, up to 512 KiB. Its existing parent is canonicalized because it is
  the user's selected file location; the final file must be regular and
  opened without following a symlink. The UTF-8 snapshot is validated with
  the existing Fe Code JSONC parser (including comments, BOM, trailing
  commas). `WorkspaceDraft::parse(path, text)` is entirely filesystem-free.
* Only the `folders` array (maximum 64 declarations) is interpreted.
  Each candidate has opaque draft-bound ID, manifest index, raw path or
  URI, lexically normalized proposed absolute path, optional cosmetic
  alias, and display name. Invalid/unsupported entries and duplicate
  normalized paths are diagnosed; the first valid declaration wins.
  Relative paths are resolved from the selected manifest's parent,
  including explicit sibling paths. There is no tilde, environment,
  variable, shell, task, or extension expansion.
* Present the name **and complete proposed path** for each candidate, plus
  diagnostics, before asking the person to select folders. The application
  must pass only the selected IDs to `draft.activate(approved_ids)`.
  Do not call it with every candidate automatically, including during
  startup/session restoration. An empty selection opens no root.
  Aliases are not unique identifiers or an authority to open anything.
  Draft IDs are process-local and cannot be reused on another preview.
* No configured folder is probed, canonicalized, enumerated or opened
  during parsing. Only after approval does activation traverse each
  approved absolute directory with nofollow descriptors. A symlinked
  ancestor or final component is refused; ask the person to explicitly
  select its canonical directory instead. The filesystem root is
  refused as overbroad; absolute external/sibling directories require
  the same explicit per-folder approval as all other candidates.
  The canonical directory path and device/inode identity are verified
  and held with an open directory descriptor. An unavailable selected
  folder fails that activation, without silently activating a partial set.
* Roots appear in manifest order, not click order; duplicate physical
  directory identities are coalesced, first approved wins, with a
  diagnostic. Nested distinct roots are accepted. A new activation has
  fresh root IDs, even for the same physical directory.

The immutable preview is a snapshot; changing the file later does not
silently approve new declarations. Settings, tasks, launch configs,
extension recommendations, executable commands, and unknown fields
are discarded by this model. No workspace file is written or executed.

## Resource routing

`workspace.resource(root_id, relative)` creates an explicitly rooted resource
without IO. Empty relative path means the root itself. Absolute paths,
dot/parent traversal, duplicate separators, control characters, ambiguous
UTF-8 paths and unsupported separators are rejected.

`workspace.locate_absolute(path)` and `locate_uri(uri)` perform **lexical**
component-wise membership over canonical root paths; unapproved paths
return no match and are not accessed. Nested folders use the longest
approved path prefix. This is an exact path-spelling comparison, not a
full platform-specific case/collation implementation. The descriptor
identity dedup at activation covers filesystem aliases such as a case
alias on case-insensitive APFS. `resource_uri(resource)` emits a local
percent-encoded file URI. Only absolute `file://` URIs with empty or
localhost authority are supported (no SSH/UNC/remote scheme). Encoded
separators, NUL and malformed escapes are refused. Resource lookup ignores
query/fragment, while folder declarations with query/fragment are invalid.

`workspace.check_existing(resource)` revalidates the approved root's
identity, opens each existing resource component without following
symlinks, rejects cross-volume descendants/special nodes, and checks
the final opened identity again. It returns file/directory classification;
no file contents are read. A renamed/replaced root requires a new
explicit approval. A lexical location or successful classification is
**not** an unrestricted path-opening authorization. An actual editor
IO operation must still use a root-confined adapter and check the root
identity at the operation boundary. These best-effort rechecks are not
a sandbox against hostile concurrent ancestry mutation.

The implemented native backend is Unix; macOS Intel APFS is the tested
platform. Windows and remote workspace authorities remain unsupported.
No global workspace search, automatic discovery/restore, task or
extension execution, file content loading, or multi-root settings merge
is performed.

## Code OSS reference and attribution

Derived observed contracts from the pinned local Microsoft Code OSS
checkout `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:

* `src/vs/platform/workspaces/common/workspaces.ts`, `toWorkspaceFolders`:
  resolve relative declarations from the configuration parent, keep
  original declarations, first duplicate wins, default basename or
  explicit alias. Remote URI support is intentionally narrower here.
* `src/vs/platform/workspace/common/workspace.ts`, `Workspace.getFolder`,
  `WorkspaceFolder.toResource`: closest nested workspace folder and
  root-relative resource semantics. The Rust model rejects escaping
  relative resources and adds explicit approval and native identity checks.
* `src/vs/platform/workspace/test/common/workspace.test.ts`:
  exact/subfolder/closest/outside membership, query-independent membership,
  relative/absolute order, aliases, duplicate and invalid entries.
* `src/vs/platform/workspaces/test/common/workspaces.test.ts`:
  workspace file extension and optional string name validation.

The original MIT notice is provided in `UPSTREAM-LICENSE.txt`.
No upstream client or extension was executed, and tests use only
synthetic temporary folders.
