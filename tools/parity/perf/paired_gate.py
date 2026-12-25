#!/usr/bin/env python3
"""Audit a predeclared matched-pairs experiment. Does not launch either IDE."""
import argparse
import hashlib
import json
import math
import re
import statistics
import sys
from pathlib import Path

LIMIT = 8 * 1024 * 1024
HEX = re.compile(r"[a-f0-9]{64}\Z")
COHORT = ("host", "os", "display", "power", "profile", "extensions",
          "environment", "fixture_sha256", "initial_state", "observer", "clock_id")
KINDS = ("component", "desktop-app")
SOURCES = ("generated-example", "instrumented-run")


class Invalid(ValueError):
    pass


def must(condition, msg):
    if not condition:
        raise Invalid(msg)


def pairs_object(items):
    result = {}
    for key, value in items:
        must(key not in result, f"duplicate JSON key: {key}")
        result[key] = value
    return result


def parse(raw):
    def reject(value):
        raise Invalid(f"non-finite JSON number: {value}")
    return json.loads(raw, object_pairs_hook=pairs_object, parse_constant=reject)


def limitread(path):
    with path.open("rb") as f:
        raw = f.read(LIMIT + 1)
    must(len(raw) <= LIMIT, "input exceeds 8 MiB limit")
    return raw


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def whole(v, lo, hi):
    return type(v) is int and lo <= v <= hi


def nonempty(v):
    return isinstance(v, str) and 0 < len(v.strip()) <= 2048


def digest(v):
    return isinstance(v, str) and HEX.fullmatch(v) is not None


def quantile(xs, p):
    # Linear interpolation between ranks, not a confidence interval.
    a = sorted(xs)
    h = (len(a) - 1) * p
    i = int(h)
    return a[i] + (a[min(i + 1, len(a) - 1)] - a[i]) * (h - i)


def audit(plan_path, dataset_path):
    raw = limitread(plan_path)
    p = parse(raw)
    plan_hash = sha(raw)
    d = parse(limitread(dataset_path))
    must(whole(p["format"], 1, 1) and whole(d["format"], 1, 1), "unknown data format")
    must(d["plan_sha256"] == plan_hash, "plan bytes changed since capture")
    must(p["scope"] in KINDS and d["origin"] in SOURCES, "unknown scope/origin")
    must(nonempty(p["scenario"]) and nonempty(p["start"]) and nonempty(p["end"]),
         "declare observable timing boundaries")
    n = p["pair_count"]
    must(whole(n, 10, 256) and n % 2 == 0, "need an even 10–256 complete pairs")
    vmap = p["variants"]
    must(set(vmap) == {"candidate", "reference"} and vmap["candidate"] != vmap["reference"],
         "pin two distinct application or engine build IDs")
    for v in vmap.values():
        must(nonempty(v), "invalid product build pin")
    must(set(p["cohort"]) == set(COHORT), "incomplete matched cohort")
    for k in COHORT:
        must(nonempty(p["cohort"][k]), "empty cohort condition: " + k)
    must(digest(p["cohort"]["fixture_sha256"]) and digest(p["expected_outcome_sha256"]),
         "fixture and independent outcome require SHA-256")
    if p["scope"] == "desktop-app":
        must(p["observation"] == "native-external" and
             p["cohort"]["display"].lower() not in {"none", "headless", "offscreen"},
             "desktop comparisons require a native external observer and display")
    else:
        must(p["observation"] == "component-instrument", "invalid component observer")
    metrics = p["metrics"]
    must(type(metrics) is dict and 0 < len(metrics) <= 16, "declare 1–16 metrics")
    for k, m in metrics.items():
        must(nonempty(k) and nonempty(m["unit"]), "invalid metric")
        must(m["direction"] == "lower" and m["stat"] in ("one", "median", "p95"),
             "only lower-is-better one/median/p95 metrics supported")
        count = m["samples"]
        must(whole(count, 1, 10000), "invalid event/sample count")
        if m["stat"] == "p95":
            must(count >= 100, "at least 100 raw observations per p95 per process")
        if m["stat"] == "one":
            must(count == 1, "one requires one observation")
    rows = d["runs"]
    must(isinstance(rows, list) and len(rows) == 2 * n, "missing/extra run: no dropped trials")
    seen, records = set(), set()
    intervals = {}
    total_bytes = 0
    must(2 * n * sum(m["samples"] for m in metrics.values()) <= 2000000, "sample budget exceeded")
    per = {k: {} for k in metrics}
    # dataset-adjacent receipts have content-addressed names, never caller-selected paths.
    root = dataset_path.parent.resolve()
    e = root / "evidence"
    must(e.is_dir() and not e.is_symlink(), "expected local non-symlink evidence directory")
    for r in rows:
        pair, pos, v = r["pair"], r["position"], r["variant"]
        must(whole(pair, 0, n - 1) and whole(pos, 0, 1), "invalid pair/position")
        expected = ("candidate", "reference") if pair % 2 == 0 else ("reference", "candidate")
        must(v == expected[pos], "run order violates predeclared AB/BA")
        key = (pair, pos)
        must(key not in seen, "duplicate pair/position")
        seen.add(key)
        q = r["receipt_sha256"]
        must(digest(q) and q not in records, "duplicate/invalid receipt")
        records.add(q)
        f = e / (q + ".json")
        must(f.is_file() and not f.is_symlink(), "missing or symlink receipt")
        buf = limitread(f)
        total_bytes += len(buf)
        must(total_bytes <= 64 * 1024 * 1024, "receipt byte budget exceeded")
        must(sha(buf) == q, "receipt checksum mismatch")
        receipt = parse(buf)
        must(whole(receipt["pair"], 0, n - 1) and whole(receipt["position"], 0, 1), "invalid receipt pair/position")
        t0, t1 = receipt["monotonic_ns"]
        must(whole(t0, 0, 2**63-1) and whole(t1, t0 + 1, 2**63-1), "invalid monotonic interval")
        intervals[key] = (t0, t1)
        must(receipt["plan_sha256"] == plan_hash and receipt["origin"] == d["origin"]
             and receipt["build"] == vmap[v] and (receipt["pair"], receipt["position"]) == key
             and receipt["variant"] == v, "receipt is for a different plan/run/build")
        must(receipt["cohort"] == p["cohort"], "unmatched trial environment")
        must(receipt["start"] == p["start"] and receipt["end"] == p["end"] and
             receipt["observation"] == p["observation"], "incomparable observation boundaries")
        must(receipt["outcome_sha256"] == p["expected_outcome_sha256"] and
             receipt["exit"] == "ok", "correctness or process completion gate failed")
        vals = receipt["measurements"]
        must(set(vals) == set(metrics), "missing/extra metric")
        for k, m in metrics.items():
            values = vals[k]
            must(isinstance(values, list) and len(values) == m["samples"], "sample count mismatch")
            must(all(type(x) in (float, int) and 0 < x <= 1e18 and math.isfinite(x) for x in values),
                 "each metric must be finite, positive, and <= 1e18")
            stat = m["stat"]
            agg = (values[0] if stat == "one" else statistics.median(values)
                   if stat == "median" else quantile(values, .95))
            per[k][(pair, v)] = agg
    ordered = [intervals[k] for k in sorted(intervals)]
    must(all(x[1] <= y[0] for x, y in zip(ordered, ordered[1:])),
         "trials overlap or disagree with registered order")
    output = {"scope": p["scope"], "scenario": p["scenario"], "origin": d["origin"],
              "pairs": n, "plan_sha256": plan_hash, "variants": vmap, "metrics": {},
              "claim": ("EXAMPLE ONLY: no product benchmark" if d["origin"] == "generated-example"
                        else "Descriptive matched comparison for this cohort and scenario only; "
                             "instrumentation and protocol provenance require independent review.")}
    for k, m in metrics.items():
        c = [per[k][(i, "candidate")] for i in range(n)]
        ref = [per[k][(i, "reference")] for i in range(n)]
        rs = [b / a for a, b in zip(c, ref)]
        output["metrics"][k] = {"unit": m["unit"], "per_process_stat": m["stat"],
            "candidate_median": statistics.median(c), "reference_median": statistics.median(ref),
            "paired_reference_over_candidate_median": statistics.median(rs),
            "ratio_p10": quantile(rs, .1), "ratio_p90": quantile(rs, .9),
            "candidate_wins": sum(a < b for a, b in zip(c, ref)), "paired_ties": sum(a == b for a, b in zip(c, ref))}
    return output


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("plan", type=Path)
    ap.add_argument("dataset", type=Path)
    args = ap.parse_args()
    try:
        result = audit(args.plan, args.dataset)
        print(json.dumps(result, indent=2, allow_nan=False))
        return 0
    except (OSError, KeyError, TypeError, ValueError, RecursionError, OverflowError) as exc:
        print("INVALID comparison: " + str(exc), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
