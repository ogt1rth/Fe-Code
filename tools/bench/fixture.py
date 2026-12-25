#!/usr/bin/env python3
"""Generate a disposable, deterministic editor workspace. Refuses existing targets."""
import hashlib
import json
from pathlib import Path
import sys

MARK = "fe_bench_unique_needle"


def make(root: Path) -> dict:
    root.mkdir(mode=0o700, parents=False, exist_ok=False)
    digest = hashlib.sha256()
    count = size = 0

    def put(name, data):
        nonlocal count, size
        p = root / name
        p.parent.mkdir(parents=True, exist_ok=True)
        b = data.encode("utf-8")
        p.write_bytes(b)
        digest.update(name.encode("ascii") + b"\x00" + hashlib.sha256(b).digest())
        count += 1
        size += len(b)

    # This is text only: neither app needs to build, run, install, or trust this project.
    put("start.txt", "Fe Code benchmark v1\n" + "\n".join(f"row {n:04d}: hello λ 世界" for n in range(1024)) + "\n")
    for group in range(8):
        for index in range(32):
            name = f"notes/group_{group}/note_{index:02d}.txt"
            lines = [f"{group}:{index}:{n}: Example line with UTF-8 λ 世界" for n in range(64)]
            if index == 15:
                lines[31] += " " + MARK
            put(name, "\n".join(lines) + "\n")
    return {"fixture": "text-workspace-v1", "files": count, "bytes": size,
            "digest_sha256": digest.hexdigest(), "needle": MARK, "expected_matching_lines": 8}


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python3 tools/bench/fixture.py /path/to/NEW-directory")
    print(json.dumps(make(Path(sys.argv[1])), indent=2))
