import hashlib
import io
import json
import pathlib
import subprocess
import tarfile
import tempfile
import unittest

from crosswalk import GitTree, ReferenceArchive, crosswalk, jsonc

class Tree:
    def __init__(self, objects):
        self.objects = objects
        self.rev = "1" * 40
        self.provenance = {"commit": self.rev}
        self.blobs = {p: hashlib.sha1(b"blob " + str(len(b)).encode() + b"\0" + b).hexdigest() for p, b in objects.items()}
    def manifest(self, p):
        return jsonc(self.objects[p])

def fixture():
    directory = "extensions/example/"
    pkg = {"name":"example","main":"./not-executed.js","activationEvents":["onLanguage:foo"],
        "contributes":{"languages":[{"id":"foo","extensions":[".f"],"configuration":"./cfg.json"},{"id":"qux"}],
            "grammars":[{"language":"foo","scopeName":"source.foo","path":"g.json"}, {"scopeName":"markup.inject","path":"g.json","injectTo":["source.misc"],"embeddedLanguages":{"string.guest":"bar"}}],
            "snippets":[{"language":"foo","path":"s.json"}],"breakpoints":[{"language":"qux"}],
            "htmlLanguageParticipants":[{"languageId":"foo"}]}}
    return Tree({directory+"package.json":json.dumps(pkg).encode(), directory+"cfg.json":b'{}',
                 directory+"g.json":b'{"scopeName":"foo"}', directory+"s.json":b'[]'})

class CrosswalkTests(unittest.TestCase):
    def test_jsonc_preserves_literals(self):
        raw=b'{"url":"https://a//b",/* outside */"x":"quote\\"//", "a": [1,],// end\n}'
        self.assertEqual(jsonc(raw), {"url":"https://a//b","x":'quote"//',"a":[1]})
    def test_counts_and_scope(self):
        r=crosswalk(fixture())
        self.assertEqual(r["summary"]["declared_language_ids"],2)
        self.assertEqual(r["summary"]["all_referenced_ids"],3)
        self.assertEqual(r["summary"]["unique_grammar_assets"],1)
        self.assertEqual(r["summary"]["unassigned_or_injection_grammars"],1)
        self.assertEqual(r["summary"]["language_configuration_ids"],1)
        rows={d["id"]:d for d in r["languages"]}
        self.assertFalse(rows["bar"]["definitions"]);self.assertFalse(rows["qux"]["grammars"])
        self.assertTrue(rows["foo"]["declared_service_participation"]);self.assertFalse(rows["qux"]["debugger_declarations"])
    def test_assets_not_runtime(self):
        up=fixture()
        fe=Tree({"asset/copy":up.objects["extensions/example/g.json"]})
        s=crosswalk(up,fe)
        f=next(r for r in s["languages"] if r["id"]=="foo")
        self.assertEqual(f["grammars"][0]["asset"]["byte_identical_fe_paths"],["asset/copy"])
        self.assertFalse(any(f["supplied_runtime_observations"].values()))
        self.assertEqual(f["definitions"][0]["configuration"]["byte_identical_fe_paths"],[])
        unknown=crosswalk(up)["languages"][-1]
        self.assertEqual(crosswalk(up)["fe_commit"],None)
        self.assertTrue(all(v==[] for v in unknown["supplied_runtime_observations"].values()))
    def test_missing_asset_is_issue(self):
        up=fixture(); del up.blobs["extensions/example/g.json"]
        flags=crosswalk(up)["issues"];self.assertEqual(flags[0]["type"],"unresolved_static_asset")
    def test_unsafe_asset_rejected(self):
        up=fixture()
        for p in ("../other.json","/x","a/../../x","a\\b"):
            d=up.manifest("extensions/example/package.json");d["contributes"]["grammars"][0]["path"]=p
            up.objects["extensions/example/package.json"]=json.dumps(d).encode()
            with self.assertRaises(ValueError): crosswalk(up)
    def test_observations_commit_and_bytes_required(self):
        up=fixture();fe=Tree({"checks/res.json":b'{"fixture":"q"}'})
        o={"language":"foo","capability":"language_service","result":"pass","test":"q:intellisense",
           "evidence_path":"checks/res.json","evidence_git_blob":fe.blobs["checks/res.json"]}
        valid={"fe_commit":fe.rev,"observations":[o]}
        rows=crosswalk(up,fe,valid)["languages"]; self.assertEqual(rows[1]["supplied_runtime_observations"]["language_service"],[o])
        for change in ({"evidence_git_blob":"0"*40},{"evidence_path":"not-found"},{"capability":"superfast"},{"language":"missing"},{"result":"works"},{"test":""}):
            with self.assertRaises(ValueError): crosswalk(up,fe,{**valid,"observations":[{**o,**change}]})
        with self.assertRaises(ValueError): crosswalk(up,fe,{**valid,"fe_commit":"wrong"})
    def test_git_uses_immutable_blobs(self):
        with tempfile.TemporaryDirectory() as d:
            path=pathlib.Path(d);run=lambda *args:subprocess.check_output(["git","-C",d,*args],stderr=subprocess.DEVNULL)
            run("init","-q")
            for n,b in fixture().objects.items():
                f=path/n;f.parent.mkdir(parents=True,exist_ok=True);f.write_bytes(b)
            run("add","extensions");run("-c","user.name=QA","-c","user.email=qa@example.invalid",
                "-c","commit.gpgsign=false","-c","core.hooksPath=/dev/null","commit","-qm","fixture")
            (path/"extensions/example/package.json").write_text("INVALID")
            r=crosswalk(GitTree(d,"HEAD"));self.assertEqual(r["summary"]["declared_language_ids"],2)
            with self.assertRaises(ValueError):GitTree(d,"HEAD","invalid")
    def test_reference_archive_digest_and_no_symlink_traversal(self):
        with tempfile.TemporaryDirectory() as d:
            a=pathlib.Path(d)/"f.gz";up=fixture()
            with tarfile.open(a,"w:gz") as tar:
                for name,raw in up.objects.items():
                    entry=tarfile.TarInfo("vscode-test/"+name);entry.size=len(raw)
                    tar.addfile(entry,io.BytesIO(raw))
                evil=tarfile.TarInfo("vscode-test/extensions/evil/package.json")
                evil.type=tarfile.SYMTYPE;evil.linkname="/never";tar.addfile(evil)
            sha=hashlib.sha256(a.read_bytes()).hexdigest()
            ar=ReferenceArchive(a,"test",sha);self.assertEqual(ar.blobs,up.blobs)
            self.assertEqual(crosswalk(ar)["summary"],crosswalk(up)["summary"])
            with self.assertRaises(ValueError):ReferenceArchive(a,"test","0"*64)
            with self.assertRaises(ValueError):ReferenceArchive(a,"wrong",sha)

if __name__=="__main__":unittest.main()
