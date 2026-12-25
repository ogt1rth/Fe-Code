# fe-workspace

Local file operations for the Ferrous Code workbench. The Intel macOS pilot uses
a directory handle anchored at the chosen workspace. Relative paths are opened
component by component; absolute paths, parent traversal, symbolic links and
special files are not followed. Opening or searching a folder does not execute
project code. This is not a sandbox for running third-party code.

* **Explore:** list one directory at a time, sorted folder-first. Common generated
  folders and VCS metadata are omitted. A directory above 8,192 entries is
  reported, not silently presented as a complete list.
* **Find files:** case-insensitive path substring match (not fuzzy ranking).
  **Find in files:** the native Search view starts with a case-insensitive literal. Match Case, Whole Word and regular expression switches resubmit the active search. The legacy exact-literal API remains case-sensitive. Each non-overlapping
  occurrence has its own one-based line and Unicode scalar column. LF, CRLF and
  standalone CR use the editor's line numbering. Nested
  workspace `.gitignore` files are honored during search. No global Git
  excludes, cross-line matches, workspace replace or indexing service. The Rust regex engine has bounded compilation, supports zero-width hits, and rejects unsupported constructs such as lookaround and backreferences before scanning. Regex whole-word mode requires nonword neighbors on either side of the matched span. Literal whole-word mode adds boundaries only at word-like query edges, so punctuation such as the end of `C++` does not need a boundary.
* **Search details:** include and exclude workspace-relative glob lists such as
  `*.{rs,ts}, ./docs`. A bare name matches at any depth, `./src` starts
  at the selected root, and `.rs` is shorthand for `*.rs`. Matching
  directories include their descendants. Exclusions win and matching
  directories are pruned before listing. Includes never override ignore
  files. Filters are case-sensitive, limited to 2 KiB / 32 patterns per
  field, and cannot open absolute paths, parent folders or other roots.
* **Search cost:** maximum 1 MiB per candidate text file, 64 MiB of candidate
  contents per search, 100,000 visited entries, 48 levels of recursion, 2,048
  results. Ignore files are independently capped at 64 KiB. Binary, non-UTF-8,
  inaccessible and oversized candidates don't silently become hits: inspect
  `skipped`, `cancelled` and `truncated` before presenting coverage.
* **Multi-folder search backend:** accepts up to 64 distinct already-held
  folders. Hits retain their owning folder index; child workspace roots are
  searched independently rather than twice through their parent. The result,
  visit and content budgets are shared by the whole request. Replaced or
  inaccessible folders are reported, never reopened as new authorities.
* **Requests:** keep one `WorkspaceSearch` per open folder. `submit` replaces
  the pending query and cancels the in-flight one; `take_result` returns only
  the latest answer once. Poll on a short UI timer **only while waiting**.
  No thread per keystroke and no blocking join on UI cancellation.
* **Read/write:** UTF-8 only, up to 16 MiB in the backend (the UI may enforce
  a lower limit). Existing files require exact baseline contents. Replacement
  is staged in the same directory, synced, then renamed. macOS ACLs/xattrs
  are copied before publication; permissions, uid and gid are checked.
  Hard-linked, read-only and special-mode files are refused. New-file
  publication never replaces an existing path. Baseline checks are best
  effort against unrelated writers; POSIX rename is not a compare-and-swap.
  No directory fsync or power-loss durability guarantee.
* **External changes:** store the stamp from `read_document`. On focus or on a
  later native file notification, call `check_external` with the **last saved**
  text, not the current editing buffer. An unchanged stamp avoids reading text.
  If only metadata changed, keep the refreshed stamp from `Unchanged`. For
  `Changed` or `Removed`, retain unsaved edits and ask before replacing them.
  This API is a probe, not an OS watcher.
* **Platform:** the Unix backend was exercised on Intel macOS. Other Unix
  targets are not yet certified; the Windows fallback explicitly returns
  Unsupported rather than claiming equivalent file semantics.

Run `cargo test -p fe-workspace` from the parent workspace. Tests use private
temporary directories and do not require modifying an existing checkout.

Filename Quick Open is distinct from literal text search. `WorkspaceSearch::Files` ranks the actual ignored/symlink-safe tree with the Code-OSS-derived fuzzy path scorer. It retains a bounded top-K heap and stops when cancellation or its candidate/score budget applies; a truncated result does not claim exhaustive workspace coverage. Empty input lists workspace candidates without doing fuzzy scoring.
