import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from gate import PIN, HERE, PLATFORMS, artifact, audit, catalog_domains, read_json

class Evidence(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.fe = 'a'*40
        self.platform = 'macos-x86_64'
        self.cat = {"schema":1,"baseline":PIN,"domains":[{"id":"editor-core","modes":["workflow"],"acceptance":"Edit and undo a selection"}]}
        self.ref = {"schema":1,"baseline":PIN,"candidate":self.fe,"platform":self.platform,"inventories":{},"comparisons":{}}
        self.result = {"schema":1,"baseline":PIN,"candidate":self.fe,"platform":self.platform,"domain":"editor-core","case":"edit.undo","mode":"workflow","outcome":"match","criterion":"Undo restores original bytes and selection","baseline_output":self.write("before.log",b"original\n"),"candidate_output":self.write("after.log",b"original\n")}
        self.inv = {"schema":1,"baseline":PIN,"platform":self.platform,"domain":"editor-core","cases":["edit.undo"],"unresolved":[],"reviewed_complete":True,"review_note":"Synthetic one-case catalog for the test only."}
    def tearDown(self):
        self.tmp.cleanup()
    def write(self, name, data):
        if not isinstance(data,bytes): data=json.dumps(data).encode()
        (self.root/name).write_bytes(data)
        return {"path":name,"sha256":hashlib.sha256(data).hexdigest()}
    def fill(self):
        self.ref["inventories"]["editor-core"]=self.write("inventory.json",self.inv)
        self.ref["comparisons"]["editor-core"]={"edit.undo":{"workflow":self.write("test.json",self.result)}}
    def check(self):
        return audit(self.cat,self.ref,self.root,self.fe,self.platform)
    def test_no_evidence_blocks(self):
        self.assertEqual(self.check()["status"],"blocked")
    def test_invalid_target_rejected(self):
        with self.assertRaises(ValueError): audit(self.cat,self.ref,self.root,self.fe,"all-platforms")
    def test_stale_candidate_receipt(self):
        self.ref["candidate"]="b"*40
        with self.assertRaises(ValueError): self.check()
    def test_stale_upstream_inventory(self):
        self.inv["baseline"]="c"*40
        self.fill()
        with self.assertRaises(ValueError): self.check()
    def test_dynamic_gaps_block(self):
        self.inv["unresolved"]=["dynamic extension contributions"]
        self.fill(); self.assertEqual(self.check()["status"],"blocked")
    def test_missing_review_blocks(self):
        self.inv["reviewed_complete"]=False
        self.fill(); self.assertEqual(self.check()["status"],"blocked")
    def test_mismatch_blocks(self):
        self.result["outcome"]="different"; self.fill(); self.assertEqual(self.check()["status"],"blocked")
    def test_missing_comparison_blocks(self):
        self.fill(); self.ref["comparisons"]={}; self.assertEqual(self.check()["status"],"blocked")
    def test_misattributed_test_rejected(self):
        self.result["platform"]="macos-arm64"; self.fill()
        with self.assertRaises(ValueError): self.check()
    def test_separate_observations_required(self):
        self.result["candidate_output"]=self.result["baseline_output"]
        self.fill()
        with self.assertRaises(ValueError): self.check()
    def test_stale_evidence_digest(self):
        self.fill(); (self.root/"after.log").write_text("changed")
        with self.assertRaises(ValueError): self.check()
    def test_no_path_traversal(self):
        for name in ["../out","/outside","link/../x","./proof","a//b","C:/f", ".", ""]:
            with self.subTest(name=name), self.assertRaises(ValueError): artifact({"path":name,"sha256":"0"*64},self.root)
    def test_no_symlink(self):
        src=self.root/"symlink"; src.symlink_to("after.log")
        with self.assertRaises(ValueError): artifact({"path":"symlink","sha256":self.result["candidate_output"]["sha256"]},self.root)
    def test_duplicate_report_keys(self):
        p=self.root/"malformed.json"; p.write_text('{"cases":[],"cases":["fake"]}')
        with self.assertRaises(ValueError): read_json(p)
    def test_invented_unlisted_case_rejected(self):
        self.fill(); self.ref["comparisons"]["editor-core"]["untracked"]={}
        with self.assertRaises(ValueError): self.check()
    def test_zero_cases_not_complete(self):
        self.inv["cases"]=[]; self.fill()
        with self.assertRaises(ValueError): self.check()
    def test_not_release_approval(self):
        self.fill(); self.assertEqual(self.check()["status"],"reviewable-not-release-approval")
    def test_catalog_covers_independent_domains(self):
        d=catalog_domains(read_json(HERE/"catalog.json"))
        for required in ["other-dynamic-contributions","extension-host","languages-lexical","languages-semantic","debugger","accessibility","cli-platform","multicursor-column","performance","installation-distribution"]:
            self.assertIn(required,d)
        self.assertGreaterEqual(len(d),40)
        self.assertEqual(len(PLATFORMS),6)

if __name__=="__main__": unittest.main()
