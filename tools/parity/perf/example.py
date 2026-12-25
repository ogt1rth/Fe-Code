#!/usr/bin/env python3
"""Generate deliberate fictitious test-only input; never run a product."""
import json
import sys
from pathlib import Path
from paired_gate import COHORT, sha


def put(path, data):
    b = (json.dumps(data, indent=2, sort_keys=True) + "\n").encode()
    path.write_bytes(b)
    return sha(b)


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python3 example.py NEW-OUTPUT-DIRECTORY")
    root = Path(sys.argv[1])
    root.mkdir(mode=0o700, exist_ok=False)
    e = root/"evidence"
    e.mkdir(mode=0o700)
    cohort = {k:"EXAMPLE-ONLY" for k in COHORT}
    cohort["fixture_sha256"] = sha(b"generated-sample")
    plan = {"format":1,"scope":"component","scenario":"DEMO: not a Fe or VS Code measurement",
            "start":"example start","end":"example end","observation":"component-instrument",
            "pair_count":10,"variants":{"candidate":"imaginary-build-a","reference":"imaginary-build-b"},
            "expected_outcome_sha256":sha(b"fixture output"),"cohort":cohort,
            "metrics":{"sample":{"unit":"illustrative-units","direction":"lower","stat":"one","samples":1}}}
    h = put(root/"plan.json",plan)
    data = {"format":1,"origin":"generated-example","plan_sha256":h,"runs":[]}
    for i in range(10):
        for j in range(2):
            v = ("candidate","reference")[(i+j)%2]
            row={"pair":i,"position":j,"variant":v}
            r={**row, "plan_sha256":h, "origin":"generated-example", "build":plan["variants"][v],
               "cohort":cohort,"start":plan["start"],"end":plan["end"],"observation":plan["observation"],
               "monotonic_ns":[100*(2*i+j),100*(2*i+j)+50],"exit":"ok",
               "outcome_sha256":plan["expected_outcome_sha256"],"measurements":{"sample":[100+i+j]}}
            tmp=e/"new"
            q=put(tmp,r)
            tmp.rename(e/(q+".json"))
            data["runs"].append({**row,"receipt_sha256":q})
    put(root/"dataset.json",data)
    print("EXAMPLE ONLY: not a product measurement.")


if __name__ == "__main__":
    main()
