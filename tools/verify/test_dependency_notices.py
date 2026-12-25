import importlib.util
import os
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("notices", Path(__file__).with_name("dependency-notices.py"))
notices = importlib.util.module_from_spec(spec)
spec.loader.exec_module(notices)


class ReportTests(unittest.TestCase):
    def test_notice_scope_and_absolute_traversal_rejection(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            crate = base / "crate"; crate.mkdir()
            (base / "secret.txt").write_text("not part of package")
            (crate / "LICENSE").write_text("synthetic license")
            (crate / "licenses").mkdir()
            (crate / "licenses" / "MIT.txt").write_text("another synthetic notice")
            os.symlink(base / "secret.txt", crate / "NOTICE-link")
            self.assertIsNone(notices.bounded(crate, "../secret.txt"))
            self.assertIsNone(notices.bounded(crate, str(base / "secret.txt")))
            rows = notices.notices({"manifest_path": str(crate / "Cargo.toml"), "license_file": "../secret.txt"})
            self.assertEqual([r["path"] for r in rows], ["LICENSE", "licenses/MIT.txt"])
            self.assertTrue(all(len(r["sha256"]) == 64 for r in rows))

    def test_dev_inactive_and_workspace_excluded_proc_macro_reclassified(self):
        with tempfile.TemporaryDirectory() as tmp:
            def pkg(name, kind="lib"):
                return {"id":name,"name":name,"version":"1.0.0","targets":[{"kind":[kind]}],
                        "source":"registry+example", "manifest_path":str(Path(tmp)/"Cargo.toml"),
                        "license":"MIT","license_file":None}
            def edges(*pairs):
                return [{"pkg":n,"dep_kinds":[{"kind":k}]} for n,k in pairs]
            names=["fe-code","lib","macro","build","dev","inactive"]
            m={"packages":[pkg(n,"proc-macro" if n=="macro" else "lib") for n in names],
               "workspace_members":["fe-code"],
               "resolve":{"nodes":[{"id":n,"deps":edges(("lib",None),("macro",None),("dev","dev"),("inactive",None)) if n=="fe-code" else
                                     edges(("build",None)) if n=="macro" else []} for n in names]}}
            active={(n,"1.0.0") for n in names if n!="inactive"}
            self.assertEqual({r["name"]:r["usage"] for r in notices.inventory(m,active)},
                             {"lib":["normal"],"macro":["build"],"build":["build"]})


if __name__ == "__main__":
    unittest.main()
