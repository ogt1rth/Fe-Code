import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from paired_gate import COHORT, Invalid, audit, sha

def put(p, x):
    data = (json.dumps(x, sort_keys=True, ensure_ascii=False) + "\n").encode()
    p.write_bytes(data)
    return sha(data)

class GateTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / 'evidence').mkdir()
        self.p = self.root / 'plan.json'
        self.d = self.root / 'dataset.json'
        self.plan = {"format":1,"scenario":"synthetic fixture, never a real run","scope":"component",
          "cohort": {k: "controlled-test" for k in COHORT},
          "variants":{"candidate":"example-fe-abc","reference":"example-code-xyz"},
          "pair_count":10,"start":"operation start","end":"result ready",
          "observation":"component-instrument", "expected_outcome_sha256": sha(b"expected"),
          "metrics":{"ticks":{"unit":"fixture-units","direction":"lower","stat":"one","samples":1}}}
        self.plan["cohort"]["fixture_sha256"] = sha(b"fixture")
        self.regen()

    def regen(self):
        self.h = put(self.p,self.plan)
        self.dataset = {"format":1,"plan_sha256":self.h,"origin":"generated-example","runs":[]}
        for i in range(self.plan["pair_count"]):
            for j in range(2):
                who = ("candidate","reference")[(i+j)%2]
                r = {"plan_sha256":self.h,"origin":"generated-example","build":self.plan["variants"][who],
                     "pair":i,"position":j,"variant":who,"cohort":copy.deepcopy(self.plan["cohort"]),
                     "start":self.plan["start"],"end":self.plan["end"],"observation":self.plan["observation"],
                     "monotonic_ns":[100*(2*i+j),100*(2*i+j)+80],"exit":"ok",
                     "outcome_sha256":self.plan["expected_outcome_sha256"],
                     "measurements":{"ticks":[(1 if who=="candidate" else 2)*(i+1)]}}
                row = {"pair":i,"position":j,"variant":who}
                self.receipt(row,r); self.dataset["runs"].append(row)
        put(self.d,self.dataset)

    def receipt(self,row,r):
        path = self.root / "evidence" / "new"
        h=put(path,r)
        path.replace(path.with_name(h+".json"))
        row["receipt_sha256"]=h

    def mutate(self,fn):
        row=self.dataset["runs"][0]
        r=json.loads((self.root/"evidence"/(row["receipt_sha256"]+".json")).read_text())
        fn(r);self.receipt(row,r)
        put(self.d,self.dataset)

    def bad(self,rx):
        with self.assertRaisesRegex((ValueError, OSError),rx): audit(self.p,self.d)

    def test_valid_public_cli_and_scope(self):
        p=subprocess.run([sys.executable,str(Path(__file__).with_name("paired_gate.py")),str(self.p),str(self.d)],capture_output=True,check=True)
        s=json.loads(p.stdout)
        self.assertEqual(s["metrics"]["ticks"]["paired_reference_over_candidate_median"],2)
        self.assertEqual(s["metrics"]["ticks"]["candidate_wins"],10)
        self.assertEqual(s["scope"],"component")
        self.assertIn("no product benchmark",s["claim"])

    def test_changed_plan(self):
        self.p.write_bytes(self.p.read_bytes()+b"\n")
        self.bad("plan bytes")
    def test_missing_run(self):
        self.dataset["runs"].pop();put(self.d,self.dataset);self.bad("missing/extra")
    def test_duplicate_run(self):
        self.dataset["runs"][1]=self.dataset["runs"][0];put(self.d,self.dataset);self.bad("duplicate")
    def test_order(self):
        self.dataset["runs"][0]["position"]=1;put(self.d,self.dataset);self.bad("AB/BA")
    def test_overlap(self):
        self.mutate(lambda r:r.update(monotonic_ns=[1,111]));self.bad("overlap")
    def test_wrong_output(self):
        self.mutate(lambda r:r.update(outcome_sha256=sha(b"wrong")));self.bad("correctness")
    def test_app_labeled_offscreen(self):
        self.plan.update(scope="desktop-app",observation="native-external")
        self.plan["cohort"]["display"]="offscreen"
        self.regen();self.bad("native external")
    def test_clock_or_machine_mismatch(self):
        self.mutate(lambda r:r["cohort"].update(host="different machine"));self.bad("environment")
    def test_wrong_endpoint(self):
        self.mutate(lambda r:r.update(end="command dispatched"));self.bad("boundaries")
    def test_wrong_build(self):
        self.mutate(lambda r:r.update(build="debug-build"));self.bad("different plan/run/build")
    def test_missing_metric(self):
        self.mutate(lambda r:r.update(measurements={}));self.bad("missing/extra metric")
    def test_small_p95(self):
        self.plan["metrics"]["ticks"].update(stat="p95",samples=99);self.regen();self.bad("at least 100")
    def test_invalid_value(self):
        self.mutate(lambda r:r.update(measurements={"ticks":[True]}));self.bad("finite")
    def test_receipt_checksum(self):
        row=self.dataset["runs"][0]
        with (self.root/"evidence"/(row["receipt_sha256"]+".json")).open("ab") as f: f.write(b"\n")
        self.bad("checksum")
    def test_no_rectifying_missing_samples(self):
        self.mutate(lambda r:r.update(measurements={"ticks":[1,1]}));self.bad("sample count")
    def test_fail_closed_cli(self):
        self.mutate(lambda r:r.update(exit="timeout"))
        p=subprocess.run([sys.executable,str(Path(__file__).with_name("paired_gate.py")),str(self.p),str(self.d)],capture_output=True)
        self.assertEqual(p.returncode,2);self.assertIn(b"INVALID",p.stderr);self.assertEqual(p.stdout,b"")
    def test_symlinked_receipt(self):
        row=self.dataset["runs"][0]
        f=self.root/"evidence"/(row["receipt_sha256"]+".json")
        elsewhere=self.root/"other";f.rename(elsewhere);f.symlink_to(elsewhere)
        self.bad("symlink")
    def test_duplicate_json_key(self):
        self.d.write_text('{"format":1,"format":2}')
        self.bad("duplicate JSON key")
    def test_mixed_origin(self):
        self.dataset["origin"]="instrumented-run";put(self.d,self.dataset);self.bad("different plan/run/build")

if __name__ == "__main__":
    unittest.main()
