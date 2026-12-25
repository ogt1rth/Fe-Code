# Fe Code parity release evidence checker
Upstream behavioral baseline: microsoft/vscode 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d (Code-OSS). The release target is end-user behavior and UI, not Microsoft product branding or automatic rights to hosted/proprietary services.

The catalog defines 44 coarse release-acceptance domains, including a catch-all for dynamic contributions; it is not a claim of 44 total features or a completed inventory. Each domain must be expanded into source-pinned cases and reviewed for dynamic/workspace/extension contributions. Absence of an ID, a high test count, an intersection of registries, similar pixels, an indexed grammar and an untested extension manifest do **not** establish parity. The checker never emits "1:1 parity" or approves release. A private optimized build is not a public release.

From this directory:
    python3 -B -m unittest -v
    python3 -B gate.py --candidate <full-Fe-Code-Git-commit> --platform macos-x86_64
    python3 -B gate.py --candidate <full-Fe-Code-Git-commit> --platform macos-x86_64 --receipt review/receipt.json --json

No receipt = explicit all-blocked result. Exit 1 = valid records with missing/mismatched evidence; exit 2 = malformed data or identity mismatch; exit 0 = only this reviewed catalog on this exact baseline, candidate, and platform is ready for human review. A release decision must further review source, non-extracted/dynamic surfaces, OS/architecture/graphics, accessibility, safety, licensing and packaging. Catalog changes must be reviewed. Platforms are separate. The six native desktop targets come from the pinned desktop build matrix (see ../surface/targets.json); listing a platform is not Fe Code support. Web and remote-host equivalence are separate boundaries, not inferred from desktop tests.

## Evidence shape (JSON)
A receipt contains schema=1, baseline, candidate, platform, inventories keyed by catalog domain, and comparisons keyed by domain then case ID then required mode. Each reference is {"path":"relative/file","sha256":"64 lowercase hex characters"}. Paths reference unchanged files next to the receipt; use a private, frozen evidence directory, not an untrusted or concurrently modified tree.

An inventory file contains schema=1, baseline, platform, domain, nonempty unique cases, reviewed_complete (boolean), review_note, and unresolved (list). A match requires a meaningful completed inventory review and empty unresolved list. A comparison file contains schema=1, baseline, candidate, platform, domain, case, mode, criterion, outcome, baseline_output and candidate_output. The last two are distinct hash-verified capture files; matching contents are allowed. Checks confirm association and integrity, **not** provenance or truth of a supplied rationale or matcher: reviewers must audit the actual independently produced paired measurements or traces. Do not use synthetic self-tests as product evidence.

Keep candidate source frozen and preserve exact baseline/candidate identities. Generate independent actual workflow evidence on the named platform, review incomplete/dynamic inventories, and preserve failures; a source-only preview does not close this complete release gate.
