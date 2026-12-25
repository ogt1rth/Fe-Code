import copy
import io
import json
import unittest

from trace_acceptance import TrialError, verify

ROOT = "/fixture/run"
SOURCE = ROOT + "/probe.c"
MARK = "fe-code-dap-probe:42"


def trial(delayed=False, config=True, entry=False, terminated_first=False):
    """Scripted test data for the checker itself. NEVER product evidence."""
    rows = []
    counts = {"client": 0, "adapter": 0}

    def add(side, **msg):
        counts[side] += 1
        rows.append({"from": side, "message": dict(seq=counts[side], **msg)})
        return counts[side]

    def request(command, **args):
        return add("client", type="request", command=command, arguments=args)

    def response(n, command, **body):
        return add("adapter", type="response", request_seq=n, success=True, command=command, body=body)

    def event(name, **body):
        return add("adapter", type="event", event=name, body=body)

    n = request("initialize", linesStartAt1=True)
    response(n, "initialize", supportsConfigurationDoneRequest=config)
    n2 = request("launch", program=ROOT+"/probe", cwd=ROOT, args=[], stopOnEntry=True, noDebug=False)
    event("initialized")
    n = request("setBreakpoints", source={"path": SOURCE}, breakpoints=[{"line": 5}])
    response(n, "setBreakpoints", breakpoints=[{"id": 71, "verified": not delayed}])
    if config:
        n = request("configurationDone")
        if entry:
            # Fe Code preserves early entry-stop through later acknowledgements.
            event("stopped", reason="entry", threadId=4)
        response(n, "configurationDone")
    elif entry:
        event("stopped", reason="entry", threadId=4)
    response(n2, "launch")
    if entry:
        n = request("stackTrace", threadId=4)
        response(n,"stackTrace", stackFrames=[{"id":2,"line":2,"source":{"path":SOURCE}}])
        n = request("continue",threadId=4)
        response(n,"continue")
    if delayed:
        event("breakpoint", reason="changed", breakpoint={"id": 71, "verified": True, "source": {"path": SOURCE}, "line": 5})
    event("stopped", reason="breakpoint", threadId=6, hitBreakpointIds=[71])
    n = request("stackTrace", threadId=6)
    response(n, "stackTrace", stackFrames=[{"id": 13, "name": "main", "source": {"path": SOURCE}, "line": 5}])
    n = request("continue", threadId=6)
    response(n, "continue")
    event("output", category="stdout", output="fe-code-")
    event("output", category="stdout", output="dap-probe:42\r\n")
    if terminated_first:
        event("terminated")
        event("exited", exitCode=0)
    else:
        event("exited", exitCode=0)
        event("terminated")
    return rows


def checked(rows):
    blob = b"".join(json.dumps(x).encode() + b"\n" for x in rows)
    return verify(io.BytesIO(blob), ROOT, 5)


class Checks(unittest.TestCase):
    def test_good(self):
        for delayed in [True, False]:
            for config in [True, False]:
                for entry in [True, False]:
                    for terminated_first in [True, False]:
                        report = checked(trial(delayed, config, entry, terminated_first))
                        self.assertEqual(report["result"], "pass")
                        self.assertEqual(report["adapter_identity"], "not-attested")
                        self.assertEqual(report["product_entry_point"], "not-attested")

    def test_missing_stages(self):
        base = trial()
        for name in ["initialize", "launch", "setBreakpoints", "configurationDone", "stackTrace", "continue",
                     "initialized", "stopped", "output", "exited", "terminated"]:
            with self.subTest(name=name), self.assertRaises(TrialError):
                checked([row for row in base if row["message"].get("command", row["message"].get("event")) != name])

    def test_contradictions(self):
        # (selector, nested field path, replacement)
        cases = [
            ("launch:req", "arguments.program", "/fixture/other/probe"),
            ("launch:req", "arguments.cwd", "/fixture/other"),
            ("launch:req", "arguments.args", ["wrong"]),
            ("launch:req", "arguments.noDebug", True),
            ("launch:req", "arguments.stopOnEntry", False),
            ("launch:req", "arguments.unexpectedCommand", "not permitted in this fixture"),
            ("launch:resp", "success", False),
            ("launch:resp", "request_seq", 1973),
            ("setBreakpoints:req", "arguments.source.path", "/fixture/no"),
            ("setBreakpoints:req", "arguments.breakpoints", [{"line": 6}]),
            ("setBreakpoints:resp", "body.breakpoints", [{"verified": False}]),
            ("setBreakpoints:resp", "body.breakpoints", [{"verified": True, "line": 6}]),
            ("stopped", "body.reason", "entry"),
            ("stopped", "body.threadId", 0),
            ("stopped", "body.hitBreakpointIds", [88]),
            ("stackTrace:req", "arguments.threadId", 2),
            ("stackTrace:resp", "body.stackFrames", [{"source": {"path": SOURCE}, "line": 4}]),
            ("stackTrace:resp", "body.stackFrames", [{"source": {"path": "/not/probe.c"}, "line": 5}]),
            ("continue:req", "arguments.threadId", 3),
            ("exited", "body.exitCode", True),
            ("exited", "body.exitCode", 1),
            ("output", "body.category", "stderr"),
            ("output", "body.output", "fake prefix "+MARK+"\n"),
            ("output", "body.output", "no marker"),
        ]
        for key, path, value in cases:
            rows = trial()
            for row in rows:
                m = row["message"]
                typ = m["type"]
                sel = m.get("event") if typ == "event" else m["command"] + (":req" if typ == "request" else ":resp")
                if sel == key:
                    node = m
                    fields = path.split(".")
                    for field in fields[:-1]:
                        node = node[field]
                    node[fields[-1]] = value
            with self.subTest(key=key, field=path, value=value), self.assertRaises(TrialError):
                checked(rows)

    def test_unsolicited_reverse_request(self):
        rows = trial()
        rows.append({"from":"adapter", "message":{"seq":8888, "type":"request", "command":"runInTerminal"}})
        with self.assertRaises(TrialError):
            checked(rows)

    def test_duplicate_seq(self):
        rows = trial()
        rows.append(copy.deepcopy(rows[-1]))
        with self.assertRaises(TrialError):
            checked(rows)

    def test_session_started_and_stopped_but_did_not_run(self):
        with self.assertRaises(TrialError):
            checked(trial()[:10])

    def test_unbounded_input_refused(self):
        with self.assertRaises(TrialError):
            verify(io.BytesIO(b" " * 262145), ROOT, 5)

    def test_invalid_json(self):
        with self.assertRaises(TrialError):
            verify(io.BytesIO(b"[\n"), ROOT, 5)

    def test_wrong_fixture_root(self):
        for root in [".", "/", "/fixture/../run"]:
            with self.subTest(root=root), self.assertRaises(TrialError):
                verify(io.BytesIO(b""), root, 5)


if __name__ == "__main__":
    unittest.main()
