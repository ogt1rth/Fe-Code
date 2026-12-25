#!/usr/bin/env python3
"""Reconcile every pinned Git discovery group before a parity review is accepted."""
import argparse
import json
import re
import sys
from pathlib import Path
from census import PIN,TREE
HERE=Path(__file__).resolve().parent
def load(p):
    def unique(pairs):
        d={}
        for k,v in pairs:
            if k in d: raise ValueError("duplicate JSON key")
            d[k]=v
        return d
    return json.loads(p.read_bytes(),object_pairs_hook=unique)
def inventory(surfaces, catalog, review):
    if surfaces.get("commit")!=PIN or surfaces.get("tree")!=TREE or catalog.get("baseline")!=PIN or review.get("baseline")!=PIN or review.get("tree")!=TREE:
        raise ValueError("incorrect baseline revision")
    expected={(row["category"]+"|"+row["surface"]):row for row in surfaces["groups"]}
    if len(expected)!=len(surfaces["groups"]) or not expected: raise ValueError("unknown/duplicate discovery group")
    domains={row["id"] for row in catalog["domains"]}
    actual=review["groups"]
    if not isinstance(actual,dict) or not set(actual)<=expected.keys():
        raise ValueError("review contains unknown discovery groups")
    unresolved=[]
    for key,source in expected.items():
        if key not in actual:
            unresolved.append([key,"not reviewed"]); continue
        row=actual[key]
        if row.get("tree_oid")!=source["tree_oid"]:
            raise ValueError("stale source-group identity: "+key)
        if not isinstance(row.get("rationale"),str) or not row["rationale"].strip():
            unresolved.append([key,"missing review rationale"]);continue
        if row.get("status")!="mapped":
            # Non-user-facing code remains tracked in a domain; no silent exclusions.
            unresolved.append([key,"not mapped to an acceptance inventory"]);continue
        refs=row.get("domains")
        if not isinstance(refs,list) or not refs or not all(isinstance(v,str) for v in refs) or len(refs)!=len(set(refs)) or not set(refs)<=domains:
            raise ValueError("missing/unknown acceptance domain: "+key)
    return {"schema":1,"baseline":PIN,"git_tree":TREE,"groups_total":len(expected),"groups_mapped":len(expected)-len(unresolved),"unresolved_groups":unresolved,"status":"blocked" if unresolved else "ready-for-inventory-review-not-parity"}
def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--review",type=Path);p.add_argument("--json",action="store_true");a=p.parse_args()
    try:
        s=load(HERE/"pinned-surfaces.json"); c=load(HERE.parent/"release/catalog.json")
        r=load(a.review) if a.review else {"baseline":PIN,"tree":TREE,"groups":{}}
        out=inventory(s,c,r)
        print(json.dumps(out,sort_keys=True,indent=2) if a.json else f'{out["groups_mapped"]}/{out["groups_total"]} source groups mapped: {out["status"]}')
        return 1 if out["status"]=="blocked" else 0
    except (OSError,ValueError,TypeError,KeyError,AttributeError) as e:
        print("invalid inventory reconciliation:",e,file=sys.stderr); return 2
if __name__=="__main__":raise SystemExit(main())
