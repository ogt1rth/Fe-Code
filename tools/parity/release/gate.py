#!/usr/bin/env python3
"""Fail-closed gate for a versioned Code-OSS parity audit; standard library only."""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path, PurePosixPath

HERE = Path(__file__).resolve().parent
PIN = "37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
PLATFORMS = {"macos-x86_64", "macos-arm64", "windows-x86_64", "windows-arm64", "linux-x86_64", "linux-arm64"}
MODES = {"workflow", "visual", "keyboard", "accessibility", "lifecycle", "interoperability", "benchmark"}
HEX40 = re.compile(r"[0-9a-f]{40}")
HEX64 = re.compile(r"[0-9a-f]{64}")
MAX_REPORT = 8 * 1024 * 1024
MAX_ARTIFACT = 64 * 1024 * 1024

def fail(message):
    raise ValueError(message)

def unique_object(pairs):
    obj = {}
    for k, v in pairs:
        if k in obj:
            fail("duplicate JSON key: " + k)
        obj[k] = v
    return obj

def read_json(file):
    if file.stat().st_size > MAX_REPORT:
        fail("report exceeds size limit")
    return json.loads(file.read_text("utf-8"), object_pairs_hook=unique_object,
                      parse_constant=lambda x: fail("nonfinite number: " + x))

def artifact(entry, root):
    if not isinstance(entry, dict) or set(entry) != {"path", "sha256"}:
        fail("expected path and sha256")
    name, digest = entry["path"], entry["sha256"]
    if not isinstance(name, str) or not name or "\\" in name or ":" in name or "\0" in name:
        fail("invalid evidence path")
    rel = PurePosixPath(name)
    if rel.is_absolute() or name != rel.as_posix() or not rel.parts or ".." in rel.parts:
        fail("evidence path must be canonical and relative")
    if not isinstance(digest, str) or not HEX64.fullmatch(digest):
        fail("invalid evidence digest")
    p = root.resolve(strict=True)
    for part in rel.parts:
        p = p / part
        if p.is_symlink():
            fail("symlink not permitted in evidence path")
    if not p.is_file() or not 0 < p.stat().st_size <= MAX_ARTIFACT:
        fail("missing, empty or oversized evidence")
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1024*1024), b""):
            h.update(chunk)
    if h.hexdigest() != digest:
        fail("evidence digest mismatch")
    return rel.as_posix()

def catalog_domains(cat):
    if cat.get("schema") != 1 or cat.get("baseline") != PIN:
        fail("wrong catalog schema or upstream pin")
    domains = {}
    for row in cat["domains"]:
        ident, modes = row["id"], row["modes"]
        if not re.fullmatch(r"[a-z][a-z0-9-]+", ident) or ident in domains:
            fail("invalid or repeated domain")
        if type(modes) is not list or not modes or len(modes) != len(set(modes)) or not set(modes) <= MODES:
            fail("unknown or duplicate required mode for " + ident)
        if not row["acceptance"].strip():
            fail("missing acceptance scenario")
        domains[ident] = row
    if not domains:
        fail("empty catalog")
    return domains

def audit(cat, record, root, candidate, platform):
    domains = catalog_domains(cat)
    if not HEX40.fullmatch(candidate) or candidate == PIN or platform not in PLATFORMS:
        fail("require separate exact Fe commit and supported target gate")
    if record.get("schema") != 1 or record.get("baseline") != PIN or record.get("candidate") != candidate or record.get("platform") != platform:
        fail("receipt has incorrect schema, baseline, candidate or platform")
    # A domain without an independently reviewed inventory is a blocker even if
    # a small number of manually chosen end-to-end scenarios are green.
    inv = record["inventories"]
    receipts = record["comparisons"]
    if not isinstance(inv, dict) or not isinstance(receipts, dict) or set(inv) - set(domains) or set(receipts) - set(domains):
        fail("unknown domain or malformed receipt map")
    rows = []
    for ident, dom in domains.items():
        reasons, checked = [], 0
        case_ids = []
        if ident not in inv:
            reasons.append("no reviewed inventory; includes dynamic and extension-contributed entry points")
        else:
            inv_path = artifact(inv[ident], root)
            source = read_json(root / inv_path)
            if source.get("schema") != 1 or source.get("domain") != ident or source.get("baseline") != PIN or source.get("platform") != platform:
                fail("stale or unrelated inventory for " + ident)
            if source.get("unresolved") != [] or source.get("reviewed_complete") is not True:
                reasons.append("inventory still includes unreviewed/dynamic items")
            if not isinstance(source.get("review_note"), str) or not source["review_note"].strip():
                reasons.append("missing inventory review rationale")
            case_ids = source.get("cases", [])
            if not isinstance(case_ids, list) or not case_ids or len(case_ids) != len(set(case_ids)) or not all(isinstance(c,str) and c.strip() for c in case_ids):
                fail("missing, duplicate or invalid inventory case IDs")
        group = receipts.get(ident,{})
        if not isinstance(group, dict) or set(group) - set(case_ids):
            fail("unlisted case under " + ident)
        for c in case_ids:
            proof = group.get(c,{})
            if not isinstance(proof, dict) or set(proof) - set(dom["modes"]):
                fail("unknown test mode for " + c)
            for mode in dom["modes"]:
                if mode not in proof:
                    reasons.append(f"{c}/{mode}: missing paired result")
                    continue
                report_path = artifact(proof[mode], root)
                result = read_json(root / report_path)
                expect = {"schema":1,"baseline":PIN,"candidate":candidate,"platform":platform,"domain":ident,"case":c,"mode":mode}
                if any(result.get(k)!=v for k,v in expect.items()):
                    fail("stale/misattributed comparison: " + report_path)
                baseline_file = artifact(result["baseline_output"], root)
                fe_file = artifact(result["candidate_output"], root)
                if baseline_file == fe_file:
                    fail("baseline and candidate must be separately captured")
                if not isinstance(result.get("criterion"),str) or not result["criterion"].strip():
                    fail("comparison lacks criterion")
                if result.get("outcome") != "match":
                    reasons.append(f"{c}/{mode}: {result.get('outcome','unknown')}")
                else:
                    checked += 1
        rows.append({"domain":ident,"status":"blocked" if reasons else "reviewable","compared":checked,"blockers":reasons})
    return {"schema":1,"baseline":PIN,"candidate":candidate,"platform":platform,"status":"blocked" if any(r["blockers"] for r in rows) else "reviewable-not-release-approval","domains":rows}

def main(argv=None):
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--receipt",type=Path)
    p.add_argument("--candidate",required=True)
    p.add_argument("--platform",required=True,choices=sorted(PLATFORMS))
    p.add_argument("--json", action="store_true")
    a=p.parse_args(argv)
    try:
        cat=read_json(HERE/"catalog.json")
        record=(read_json(a.receipt) if a.receipt else {"schema":1,"baseline":PIN,"candidate":a.candidate,"platform":a.platform,"inventories":{},"comparisons":{}})
        out=audit(cat,record,a.receipt.parent if a.receipt else HERE,a.candidate,a.platform)
        if a.json:
            print(json.dumps(out,sort_keys=True,indent=2))
        else:
            for r in out["domains"]:
                print(f'{r["status"]:10} {r["domain"]}: {r["compared"]} matched comparisons, {len(r["blockers"])} blockers')
            print(out["status"])
        return 1 if out["status"]=="blocked" else 0
    except (ValueError,TypeError,KeyError,OSError,AttributeError) as e:
        print("invalid parity evidence:",e,file=sys.stderr)
        return 2

if __name__=="__main__":
    raise SystemExit(main())
