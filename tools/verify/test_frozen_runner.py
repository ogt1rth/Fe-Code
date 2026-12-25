"""The verifier must finish reading its own script before running a gate.

Uses disposable files and deterministic stand-in compiler commands to exercise
the shell driver only. These test results are not editor or Rust test evidence.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest


class FrozenRunner(unittest.TestCase):
    def test_changing_live_script_does_not_change_underway_commands(self):
        runner = Path(__file__).with_name("frozen-check.sh")
        with tempfile.TemporaryDirectory(prefix="fe-runner-test-") as tmp:
            root = Path(tmp)
            tool = root / "tools/verify/frozen-check.sh"
            tool.parent.mkdir(parents=True)
            shutil.copy2(runner, tool)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            subprocess.run(["git", "add", "--", "tools/verify/frozen-check.sh"], cwd=root, check=True)
            subprocess.run(["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                            "-c", "commit.gpgsign=false", "commit", "-qm", "fixture"],
                           cwd=root, check=True)
            chain = root / "fixture-bin"
            chain.mkdir()
            # Wait only in the workspace check so we can replace the live
            # runner while the original shell process is inside its first gate.
            (chain / "cargo").write_text("""#!/bin/sh
set -eu
if [ "$1" = "-V" ]; then echo fixture-cargo; exit 0; fi
case "$*" in
  *"test --offline --locked --workspace"*) touch "$SYNC/started"
    while [ ! -f "$SYNC/continue" ]; do sleep .02; done ;;
esac
printf '%s\\n' "$*" >> "$SYNC/invocations"
echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'
""")
            (chain / "rustc").write_text("#!/bin/sh\necho fixture-rustc\n")
            for f in chain.iterdir():
                f.chmod(0o700)
            env = dict(os.environ, PATH=str(chain) + os.pathsep + os.environ["PATH"], SYNC=str(root),
                       FE_CODE_GRAMMAR_BACKEND="portable", GIT_CONFIG_GLOBAL=os.devnull,
                       GIT_CONFIG_NOSYSTEM="1")
            with subprocess.Popen(["sh", str(tool), "HEAD"], cwd=root, env=env,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as proc:
                try:
                    until = time.monotonic() + 8
                    while not (root / "started").exists() and time.monotonic() < until:
                        if proc.poll() is not None:
                            self.fail(proc.stdout.read())
                        time.sleep(.02)
                    self.assertTrue((root / "started").exists(), "fixture command did not begin")
                    tool.write_text("#!/bin/sh\n" + "# incompatible new script layout\n" * 800
                                    + "echo LIVE_REPLACEMENT_MUST_NOT_RUN; exit 55\n")
                    (root / "continue").touch()
                    output, _ = proc.communicate(timeout=10)
                    self.assertEqual(proc.returncode, 0, output)
                    self.assertNotIn("LIVE_REPLACEMENT_MUST_NOT_RUN", output)
                finally:
                    (root / "continue").touch()
                    if proc.poll() is None:
                        proc.kill()
            report, = (root / "target/verification-reports").glob("check-*")
            checks = [line for line in (report / "result.txt").read_text().splitlines() if line.endswith(": PASS")]
            self.assertEqual(checks, [f"{s}: PASS" for s in
                ("workspace-tests", "viewport-contract", "lsp-child-fixture", "dap-child-fixture", "strict-clippy")])
            self.assertEqual(len((root / "invocations").read_text().splitlines()), 5)
            self.assertFalse((root / "target/frozen-verification/verify.lock").exists())
            self.assertNotEqual(tool.read_bytes(), (report / "source/tools/verify/frozen-check.sh").read_bytes())


if __name__ == "__main__":
    unittest.main()
