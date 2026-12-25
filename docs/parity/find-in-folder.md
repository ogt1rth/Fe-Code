# Explorer: Find in Folder

Source: pinned Code-OSS `searchActionsFind.ts`, `searchView.ts` and `queryBuilder.resolveResourcesForSearchIncludes` (MIT).

Right-click an Explorer directory or workspace root and choose **Find in Folder...**. The Search view focuses the query and shows the include field for nonempty selections. An existing selection can seed the query; case/word/regex and exclusion options are retained. An inactive multi-root choice does not activate that folder for tasks, terminals, file mutations or Quick Open.

The include field shows a source-compatible escaped label: `./relative` in a single folder, `./workspace-name/relative` in a uniquely named multi-root folder and an absolute display label for duplicate workspace names. The label alone is never a path permission. The original directory descriptor is the actual base for descendant listings, ignore rules, identity probes and file reads. Its name and exact workspace approval are checked before/after the bounded traversal and when opening a result or reviewing replacement. A rename-and-restore race cannot redirect those reads to a replacement directory. Sibling subtrees, unapproved directories and separately owned nested roots are not searched. Existing ignore files, user excludes, depth/read/hit caps, and named dirty-model precedence still apply. If the folder moves or is replaced, choose it again; refreshing never broadens the old scope. Explicitly editing the include field starts a new ordinary glob search.

Scoped differences: this is a single selected directory; multi-selection, external folders, Search Editor mode and the upstream folder keyboard shortcut are not implemented here.
