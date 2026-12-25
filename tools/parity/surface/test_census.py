import hashlib
import unittest
from census import validated, census

def tree(entries):
    parts=[mode.encode()+b" "+name.encode()+b"\0"+bytes.fromhex(sha) for mode,name,sha in entries]
    b=b"".join(parts)
    return hashlib.sha1(b"tree "+str(len(b)).encode()+b"\0"+b).hexdigest()
def row(path,mode,kind,sha): return {"path":path,"mode":mode,"type":kind,"sha":sha}
A="a"*40
C=tree([("100644","foo",A)])
R=tree([("100644","A",A),("40000","dir",C)])
def sample(): return {"sha":R,"truncated":False,"tree":[row("dir/foo","100644","blob",A), row("dir","040000","tree",C),row("A","100644","blob",A)]}
class Tests(unittest.TestCase):
    def test_valid(self):
        out=census(validated(sample(),R),"example",R); self.assertEqual(out["tracked_non_tree_entries"],2); self.assertEqual(sum(x["entries"] for x in out["groups"]),2)
    def test_missing_leaf(self):
        d=sample();del d["tree"][0]
        with self.assertRaises(ValueError): validated(d,R)
    def test_missing_parent(self):
        d=sample();del d["tree"][1]
        with self.assertRaises(ValueError): validated(d,R)
    def test_changed_mode(self):
        d=sample();d["tree"][0]["mode"]="100755"
        with self.assertRaises(ValueError): validated(d,R)
    def test_duplicate(self):
        d=sample();d["tree"].append(d["tree"][0])
        with self.assertRaises(ValueError): validated(d,R)
    def test_truncated(self):
        d=sample();d["truncated"]=True
        with self.assertRaises(ValueError): validated(d,R)
    def test_wrong_tree(self):
        with self.assertRaises(ValueError): validated(sample(),"f"*40)
    def test_invalid_path(self):
        d=sample();d["tree"][0]["path"]="../outside"
        with self.assertRaises(ValueError): validated(d,R)
if __name__=="__main__": unittest.main()
