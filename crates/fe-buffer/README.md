# Fe Code document core

A Rust rope-backed UTF-8 buffer (Ropey). Public offsets are checked UTF-8 byte
boundaries; zero-based positions are UTF-16 columns. LF, CRLF and standalone CR
are preserved. Undo/redo record bounded edits instead of cloning whole files;
a single edit beyond the history limit is applied but cannot be undone through
this history. A saved revision is distinct from the latest undo branch.

Reference implementation: Code-OSS at revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
`src/vs/editor/common/model/pieceTreeTextBuffer/pieceTreeBase.ts`,
`src/vs/editor/test/common/model/pieceTreeTextBuffer/pieceTreeTextBuffer.test.ts`
(suite "prefix sum for line feed"). The Rust implementation uses a separate
rope algorithm rather than porting the original TS red-black piece tree;
the named upstream test cases are adapted to byte offsets and zero-based
UTF-16 positions in tests/code_oss_parity.rs. Code-OSS license retained in
LICENSE-Code-OSS.txt. This is a focused behavioral test, not broad editor
parity. Mixed line endings, code-point/surrogate validation, and a bounded
virtualized viewport coexist. The interactive previous/next-grapheme APIs take
scalar positions and traverse only the rope leaves needed to find an extended
grapheme boundary, including combining marks, emoji sequences, and CRLF.
Explicit byte/UTF-16 protocol ranges are not silently expanded. This is not
a bidi layout, a multi-cursor transaction layer, or VS Code TextMate integration.

## Checked range conversion

Byte-to-scalar conversion validates the UTF-8 boundary directly in the indexed
rope leaf. Byte range reads copy directly from one leaf when possible and use an
indexed slice otherwise. Logical UTF-16 positions use the starting indexed leaf
for short offsets and the rope's global UTF-16 index for longer offsets, without
materializing the line. Both reject half-surrogates, invalid logical columns and
interior CRLF carets rather than round silently. Raw byte APIs retain their
original scalar-boundary semantics, including the ability to read a single CR
or LF of CRLF.

Related endpoints can use position_range_to_bytes; a short same-line span walks
at most 256 UTF-16 units from the first checked endpoint, then returns the exact
original byte range. Larger/multi-line spans use two indexed conversions.
Short same-leaf spans
use checked ASCII or SIMD UTF-16 indexing via the same pinned str_indices
version already used transitively by Ropey. The indexed line_prefix_chars
iterator avoids a temporary string for caller-supplied scalar prefixes
(e.g. editor status columns). These paths are independently tested on
mixed EOLs, BMP/supplementary scalars, rope-leaf boundaries, out-of-range inputs,
and document edits/undo/redo in tests/range_conversion.rs. They do not imply
constant-time arbitrary range reads or whole-editor performance parity.

## Repeated long-line coordinates

A lazily published, immutable leaf-boundary UTF-16 map can accelerate repeated
position/range queries on one long logical line per Document mutation epoch.
An eligible column is at least 512 UTF-16 units; 32 qualifying requests to that
same line are required before construction. Only 4–256 KiB logical lines are
eligible. A map contains at most 1,024 pairs of cumulative byte/UTF-16 leaf
offsets (16 KiB of indexed-pair storage on 64-bit, typically much less); an
ASCII-only line needs no checkpoint array. No line text is copied. Other
lines, isolated requests, very large lines, or map construction/lookup limits
fall back to the ordinary checked indexed conversion. Concurrent readers use
a OnceLock-published immutable map; initialization is synchronized, published
hits need no mutex. All edits, undo and redo clear the map before mutating the
rope and the epoch is additionally checked. A no-op edit preserves it.

The process-local Document::instance_id is monotonic and nonreused (checked
allocation; exhaustion refuses construction rather than wrapping). It remains
stable across edits, saves and history traversal, and differs for a separately
constructed replacement even if its path/text/revision/epoch agree. Maps are
stored only on their own Document; they cannot transfer between instances.

The 32-request gate deliberately avoids the cold-index rebuild cost on short
edit/read bursts. Scratch paired measurements compared uncached conversion,
an 8-request experimental gate, and the selected conservative 32-request gate
on the same frozen synthetic ranges, including the first construction.
Separate cold-length, short-ASCII, alternating-long-line and repeated
edit/undo checks ensure the benchmark improvement is not the only case
examined. A batch ending just after the gate still pays construction; not
every access pattern can amortize it. See the peer benchmark evidence for
timings and limits; this is
not an all-editor speed guarantee. tests/leaf_utf16.rs independently
checks valid and invalid UTF-16 offsets and short/cross-leaf results, and
cache unit tests exercise concurrency, memory/request bounds, epoch invalidation
and replacement identity.
