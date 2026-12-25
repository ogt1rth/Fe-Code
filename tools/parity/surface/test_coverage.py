import unittest
from census import PIN,TREE
from coverage import inventory
class Reconcile(unittest.TestCase):
    def setUp(self):
        self.s={"commit":PIN,"tree":TREE,"groups":[{"category":"editor","surface":"source","tree_oid":"a"*40}]}
        self.c={"baseline":PIN,"domains":[{"id":"editor-core"}]}
        self.r={"baseline":PIN,"tree":TREE,"groups":{}}
        self.rec={"tree_oid":"a"*40,"domains":["editor-core"],"status":"mapped","rationale":"Synthetic, install only under test."}
    def run_check(self):return inventory(self.s,self.c,self.r)
    def test_missing(self):self.assertEqual(self.run_check()["status"],"blocked")
    def test_nonsilent(self):
        self.r["groups"]["editor|source"]={**self.rec,"status":"ignored"};self.assertEqual(self.run_check()["status"],"blocked")
    def test_bad_target(self):
        self.r["groups"]["editor|source"]={**self.rec,"domains":["magic-coverage"]}
        with self.assertRaises(ValueError):self.run_check()
    def test_old_tree(self):
        self.r["groups"]["editor|source"]={**self.rec,"tree_oid":"b"*40}
        with self.assertRaises(ValueError):self.run_check()
    def test_positive_not_parity(self):
        self.r["groups"]["editor|source"]=self.rec;self.assertEqual(self.run_check()["status"],"ready-for-inventory-review-not-parity")
    def test_unexpected_surface(self):
        self.r["groups"]["extra|source"]=self.rec
        with self.assertRaises(ValueError):self.run_check()
