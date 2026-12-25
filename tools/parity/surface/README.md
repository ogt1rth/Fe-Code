# Exact source-surface census

Baseline: microsoft/vscode `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`, root tree `e0f755e2aee336196145225f756bd031fcbe97b7`.

Run `python3 -B census.py --git /path/to/vscode` against the read-only source clone; it reads complete Git objects, not just a sparse checkout. Alternatively use an official, nontruncated recursive Git tree with `--github-tree`. The checker reconstructs every directory object bottom-up from its entries and compares every Git tree identifier, including the pinned root. Missing a single entry or altering a tracked file mode invalidates the result. It verifies the directory structure and referenced object identifiers, not each blob's contents on disk. `pinned-surfaces.json` is the full discovery-only result from the original tree. To repeat the verification, write regenerated output somewhere new and compare its hash; do not override the baseline.

The 21,763 tracked non-directory entries and 4,742 subtrees are grouped into 575 deterministic, disjoint discovery buckets, including data, tests, docs and infrastructure. There are 107 workbench contribution buckets, 60 editor contribution buckets and 41 Sessions contribution buckets. These are neither feature totals nor progress counters. The residue is explicit, including the other traced source/root directories. This intentionally forces reviewers to account for surfaces such as accessibility, notebook execution, remote sessions and MCP that may not be obvious from a native screenshot.

`coverage.py` requires each discovery bucket to be reconciled (or held pending) against a release domain. It does not allow a generic skip. To test local setup: run `python3 -B -m unittest -v` from this folder, then `python3 -B coverage.py`. Exit 1 with no supplied review is the **expected** default; all 575 groups are unreviewed by this new gate. This does not mean all existing Fe Code features are absent. To submit a review, use `--review receipt.json` (schema below). Buckets that are purely documentation must still explain the disposition, linked to an appropriate validation domain; multiple buckets can map to the same domain. Expected domain names come from the adjacent release catalog.

    {"baseline":"<pinned commit>","tree":"<pinned root tree>",
     "groups":{"<category>|<surface>":{
       "tree_oid":"<pinned anchor tree>","status":"mapped",
       "domains":["editor-core"],"rationale":"<document which source paths, registry results or user workflows were reviewed>"}}}

When all groups are mapped, the structural review can begin; no behavior was verified by a mapping. Combine this result with the distinct per-case runtime/visual/platform release gate in `../release/`. No blanket claims about "all support", Microsoft-hosted services or 1:1 behavior should follow from either discovery count.

`targets.json` traces the public desktop, web and remote build matrix directly to source line ranges and verified Git blob identifiers. In particular, upstream defines six desktop platform/architecture combinations; desktop on Linux x64, Linux ARM, Windows x64, Windows ARM, Intel Mac and Apple Silicon are independent acceptance gates. Web/remote-host compatibility is a separate observable boundary.
