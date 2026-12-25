#!/usr/bin/env python3
"""Reconstruct pinned Git trees, then inventory every tracked file exactly once. No dependencies."""
import argparse
import hashlib
import json
import re
import subprocess
from collections import Counter, defaultdict
from pathlib import Path, PurePosixPath
PIN = "37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
TREE = "e0f755e2aee336196145225f756bd031fcbe97b7"
HEX40 = re.compile(r"[a-f0-9]{40}")
MODES = {"040000":"tree","100644":"blob","100755":"blob","120000":"blob","160000":"commit"}
TARGETS = {
    "src/vs/editor/contrib": "editor-contribution",
    "src/vs/workbench/contrib":"workbench-contribution",
    "src/vs/workbench/services":"workbench-service",
    "src/vs/platform":"platform-module",
    "src/vs/sessions/contrib":"sessions-contribution",
    "src/vs/sessions/services":"sessions-service",
    "src/vs/workbench/api":"extension-api",
    "extensions":"extension-source",
    "src/vs/editor":"editor-infrastructure",
    "src/vs/workbench":"workbench-infrastructure",
    "src/vs/sessions":"sessions-infrastructure",
    "src/vs/base":"base-infrastructure",
    "src/vs/code":"desktop-web-shell",
    "src/vs/server":"server-infrastructure",
    "src/vscode-dts":"api-declarations",
}
def validated(data, tree_pin=TREE):
    if data.get("truncated") is not False or data.get("sha")!=tree_pin:
        raise ValueError("truncated or unexpected top tree")
    nodes = {}
    kids = defaultdict(list)
    for r in data["tree"]:
        p, mode, kind, oid = (r[k] for k in ("path","mode","type","sha"))
        if not isinstance(p,str) or not p or p.startswith("/") or "\0" in p or not all(s not in ["",".",".."] for s in p.split("/")) or p in nodes:
            raise ValueError("invalid/duplicate Git path")
        if mode not in MODES or MODES[mode]!=kind or not HEX40.fullmatch(oid):
            raise ValueError("invalid mode, type or oid at "+p)
        nodes[p]=(mode,kind,oid)
        parent,_,base=p.rpartition("/")
        kids[parent].append((base,mode,kind,oid))
    for group in kids:
        if group and (group not in nodes or nodes[group][1]!="tree"):
            raise ValueError("missing tree parent: "+group)
    # Reconstruct every tree including root. Git compares directories like "name/".
    for group, expected in [("",tree_pin)]+[(p,oid) for p,(mode,kind,oid) in nodes.items() if kind=="tree"]:
        children=sorted(kids.get(group,[]),key=lambda row:row[0].encode()+ (b"/" if row[2]=="tree" else b""))
        body=b"".join(m.lstrip("0").encode()+b" "+n.encode()+b"\0"+bytes.fromhex(h) for n,m,k,h in children)
        got=hashlib.sha1(b"tree "+str(len(body)).encode()+b"\0"+body).hexdigest()
        if got!=expected:
            raise ValueError("incomplete or altered tree: "+(group or "<root>"))
    return nodes

def bucket(p,nodes):
    for root, category in TARGETS.items():
        prefix=root+"/"
        if p.startswith(prefix):
            remainder=p[len(prefix):]
            if "/" not in remainder:
                return category,root+" [direct files]",root
            stem=prefix+remainder.split("/")[0]
            return category,stem,stem
    if p.startswith("src/vs/"):
        return "unclassified-vs-source","src/vs [other]","src/vs"
    first=p.split("/")[0]
    if "/" in p: return "other-tracked-root",first,first
    return "root-files","[repository root files]",""

def census(nodes,pin=PIN,tree=TREE):
    out={}
    for p,(mode,kind,oid) in nodes.items():
        if kind=="tree": continue
        category,name,anchor=bucket(p,nodes)
        entry=out.setdefault((category,name),{"category":category,"surface":name,"tree_anchor":anchor or ".","tree_oid":nodes[anchor][2] if anchor else tree,"entries":0,"test_named_entries":0,"state":"unreviewed"})
        entry["entries"]+=1
        if any(part in {"test","tests","__tests__"} for part in p.split("/")) or p.endswith((".test.ts",".test.js",".test.tsx",".spec.ts",".spec.js")): entry["test_named_entries"]+=1
    groups = sorted(out.values(),key=lambda r:(r["category"],r["surface"]))
    count = sum(1 for _,kind,_ in nodes.values() if kind!="tree")
    assert sum(x["entries"] for x in groups)==count
    return {"schema":1,"commit":pin,"tree":tree,"tracked_non_tree_entries":count,"git_tree_entries":len(nodes)-count,"groups":groups,"status":"discovery-only-unreviewed","notes":["Counts are tracked Git entries, not features, test totals or implementation coverage.","Every non-tree entry has exactly one source group, including unknown roots, test infrastructure and docs.","Each group requires triage against runtime behavior and inventories; proprietary distribution differences are not silently excluded."]}

def from_git(path):
    p = subprocess.run(["git","-C",str(path),"rev-parse","--verify",PIN+"^{tree}"],capture_output=True,check=True)
    if p.stdout.decode().strip()!=TREE: raise ValueError("local pin/tree mismatch")
    raw = subprocess.run(["git","-C",str(path),"ls-tree","-rtz","--full-tree",PIN],capture_output=True,check=True).stdout
    rows=[]
    for entry in raw.split(b"\0"):
        if not entry:continue
        meta,name=entry.split(b"\t",1)
        mode,kind,oid=meta.decode().split()
        rows.append({"mode":mode,"type":kind,"sha":oid,"path":name.decode("utf-8")})
    return {"sha":TREE,"truncated":False,"tree":rows}

def main():
    arg=argparse.ArgumentParser(description=__doc__); group=arg.add_mutually_exclusive_group(required=True)
    group.add_argument("--git",type=Path);group.add_argument("--github-tree",type=Path); a=arg.parse_args()
    data=from_git(a.git) if a.git else json.loads(a.github_tree.read_text())
    print(json.dumps(census(validated(data)),sort_keys=True,indent=2))
if __name__=="__main__": main()
