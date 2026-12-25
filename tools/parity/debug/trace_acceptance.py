#!/usr/bin/env python3
"""Verify only the bounded breakpoint/continue trace of the Fe Code synthetic DAP trial.

No launch, attach, file fetch, socket, dependency or debuggee access. A passing trace
is a protocol result, NOT proof of real adapter provenance or Fe Code UI wiring.
"""
import argparse
import json
import os
import sys

MAX_RECORDS = 8192
MAX_RECORD = 262144
MAX_TOTAL = 8 * 1024 * 1024
MARK = "fe-code-dap-probe:42"


class TrialError(ValueError):
    pass


def check(ok, message):
    if not ok:
        raise TrialError(message)


def integer(value):
    return type(value) is int


def obj(value):
    check(isinstance(value, dict), "message field is not an object")
    return value


def array(value):
    check(isinstance(value, list), "message field is not an array")
    return value


def path_match(value, expected):
    # Match strings, never touch the filesystem. Reject '..' aliases.
    return isinstance(value, str) and os.path.isabs(value) and ".." not in value.split(os.sep) and os.path.normpath(value) == expected


def records(stream):
    total = 0
    for i in range(1, MAX_RECORDS + 2):
        raw = stream.readline(MAX_RECORD + 1)
        if not raw:
            return
        total += len(raw)
        check(i <= MAX_RECORDS and len(raw) <= MAX_RECORD and total <= MAX_TOTAL, "trace exceeds fixture bounds")
        try:
            yield obj(json.loads(raw))
        except (UnicodeError, json.JSONDecodeError, RecursionError):
            raise TrialError("malformed trace record") from None


def verify(stream, root, break_line):
    check(os.path.isabs(root) and ".." not in root.split(os.sep), "fixture root must be absolute")
    root = os.path.normpath(root)
    check(root != os.sep, "fixture root must not be filesystem root")
    check(integer(break_line) and break_line > 0, "invalid fixture line")
    source = os.path.join(root, "probe.c")
    program = os.path.join(root, "probe")
    seen_seq = {"client": set(), "adapter": set()}
    pending = {}
    flags = set()
    break_ids = set()
    stop_thread = None
    entry_thread = None
    output_tail = ""
    output_oversize = False
    n = 0
    # This strict fixture speaks no variable-setting, interpreter, reverse launch,
    # remote, terminal or workspace-start requests. It is NOT a full DAP validator.
    allowed = {"initialize", "launch", "setBreakpoints", "configurationDone", "threads", "stackTrace",
               "scopes", "variables", "continue", "disconnect", "setExceptionBreakpoints"}
    for row in records(stream):
        n += 1
        side = row.get("from")
        check(side in ("client", "adapter"), "invalid trace direction")
        m = obj(row.get("message"))
        typ, seq = m.get("type"), m.get("seq")
        check(integer(seq) and seq >= 0 and seq not in seen_seq[side], "bad or duplicate sequence number")
        seen_seq[side].add(seq)
        if typ == "request":
            check(side == "client", "unexpected reverse request")
            cmd = m.get("command")
            check(cmd in allowed, "not a supported fixture request")
            a = obj(m.get("arguments", {}))
            purpose = None
            if cmd == "initialize":
                check(not flags and not pending, "unexpected initialize")
                check(a.get("linesStartAt1", True) is True, "fixture requires one-based lines")
                flags.add("init-request")
            else:
                check("init-ok" in flags, "request before adapter capabilities")
            if cmd == "launch":
                check("launch-request" not in flags, "multiple launch requests")
                check(path_match(a.get("program"), program) and path_match(a.get("cwd"), root), "wrong fixture launch")
                check(set(a) <= {"program", "cwd", "args", "noDebug", "stopOnEntry"}, "unexpected launch configuration fields")
                check(a.get("args") == [] and a.get("noDebug") is False and a.get("stopOnEntry") is True,
                      "unexpected Fe Code common-native launch options")
                flags.add("launch-request")
            if cmd == "setBreakpoints":
                check("ready" in flags and path_match(obj(a.get("source")).get("path"), source),
                      "wrong breakpoint source or configuration timing")
                points = array(a.get("breakpoints"))
                check(len(points) == 1 and obj(points[0]).get("line") == break_line, "wrong requested breakpoint")
                check("break-request" not in flags, "fixture expected a single source breakpoint update")
                flags.add("break-request")
            if cmd == "configurationDone":
                check("break-request" in flags and "config-supported" in flags, "unexpected configurationDone")
                flags.add("config-request")
            if cmd == "stackTrace":
                check(integer(a.get("threadId")), "missing stack thread")
                if "stopped" in flags:
                    check(a["threadId"] == stop_thread and "continue-request" not in flags, "stack for wrong or running thread")
                    purpose = "breakpoint"
                else:
                    check(entry_thread == a["threadId"] and "entry-continue" not in flags, "stack before entry stop")
                    purpose = "entry"
            if cmd == "continue":
                check(integer(a.get("threadId")), "missing continue thread")
                check("launch-ok" in flags and ("config-supported" not in flags or "config-ok" in flags),
                      "continue before launch/configuration acknowledgement")
                if "stopped" in flags:
                    check("frame" in flags and "verified" in flags and a["threadId"] == stop_thread
                          and "continue-request" not in flags,
                          "continue before verified breakpoint and matching stack")
                    purpose = "breakpoint"
                    flags.add("continue-request")
                else:
                    check(entry_thread == a["threadId"] and "entry-continue" not in flags,
                          "continue before entry stop")
                    purpose = "entry"
                    flags.add("entry-continue")
            pending[seq] = (cmd, purpose)
        elif typ == "response":
            check(side == "adapter", "unexpected client response")
            rq = m.get("request_seq")
            check(integer(rq) and rq in pending, "response without matching request")
            cmd, purpose = pending.pop(rq)
            check(m.get("command") == cmd and m.get("success") is True, "response mismatch or failure")
            b = obj(m.get("body", {}))
            if cmd == "initialize":
                flags.add("init-ok")
                if b.get("supportsConfigurationDoneRequest") is True:
                    flags.add("config-supported")
            if cmd == "launch":
                flags.add("launch-ok")
            if cmd == "configurationDone":
                flags.add("config-ok")
            if cmd == "setBreakpoints":
                points = array(b.get("breakpoints"))
                check(len(points) == 1, "missing breakpoint acknowledgement")
                bp = obj(points[0])
                # DAP source and line are optional on a response. If omitted, use
                # the correlated setBreakpoints request. Reject redirected positions.
                if "source" in bp:
                    check(path_match(obj(bp["source"]).get("path"), source), "adapter redirected breakpoint source")
                check(bp.get("line", break_line) == break_line, "adapter moved breakpoint off target")
                if integer(bp.get("id")):
                    break_ids.add(bp["id"])
                if bp.get("verified") is True:
                    flags.add("verified")
                flags.add("break-ok")
            if cmd == "stackTrace":
                frames = array(b.get("stackFrames"))
                # Must be the top frame at the separator, not an arbitrary matching caller.
                if frames and purpose == "breakpoint":
                    f = obj(frames[0])
                    if path_match(obj(f.get("source", {})).get("path"), source) and f.get("line") == break_line:
                        flags.add("frame")
            if cmd == "continue":
                flags.add("continue-ok" if purpose == "breakpoint" else "entry-continue-ok")
        elif typ == "event":
            check(side == "adapter", "unexpected client event")
            e, b = m.get("event"), obj(m.get("body", {}))
            if e == "initialized":
                check("init-ok" in flags, "configuration event before capabilities")
                flags.add("ready")
            elif e == "breakpoint":
                bp = obj(b.get("breakpoint", {}))
                if bp.get("id") in break_ids:
                    if "source" in bp:
                        check(path_match(obj(bp["source"]).get("path"), source), "adapter changed breakpoint source")
                    check(bp.get("line", break_line) == break_line, "adapter changed breakpoint line")
                    if b.get("reason") != "removed" and bp.get("verified") is True:
                        flags.add("verified")
                    else:
                        flags.discard("verified")
            elif e == "stopped":
                check("launch-request" in flags and "break-request" in flags, "unexpected stop before launch/configuration")
                check(integer(b.get("threadId")) and b["threadId"] > 0, "expected stopped thread")
                check("stopped" not in flags, "unexpected second breakpoint stop")
                if b.get("reason") == "entry":
                    check(entry_thread is None, "unexpected second entry stop")
                    entry_thread = b["threadId"]
                else:
                    check(b.get("reason") == "breakpoint", "expected breakpoint stop")
                    check(entry_thread is None or "entry-continue" in flags, "breakpoint without continuing entry")
                    if "hitBreakpointIds" in b and break_ids:
                        check(bool(set(array(b["hitBreakpointIds"])) & break_ids), "wrong breakpoint hit")
                    stop_thread = b["threadId"]
                    flags.add("stopped")
            elif e == "output" and b.get("category") == "stdout" and "continue-request" in flags:
                part = b.get("output")
                check(isinstance(part, str), "malformed output event")
                # No raw output leaves this process, and the retained tail is bounded.
                for j, piece in enumerate(part.split("\n")):
                    if j:
                        if not output_oversize and output_tail in (MARK, MARK + "\r"):
                            flags.add("marker")
                        output_tail, output_oversize = "", False
                    if not output_oversize:
                        if len(output_tail) + len(piece) > len(MARK) + 1:
                            output_tail, output_oversize = "", True
                        else:
                            output_tail += piece
            elif e == "exited":
                check("continue-request" in flags and integer(b.get("exitCode")) and b["exitCode"] == 0,
                      "target did not exit cleanly after continue")
                flags.add("exit")
            elif e == "terminated":
                check("continue-request" in flags, "session terminated before continue")
                flags.add("terminated")
        else:
            raise TrialError("unknown DAP message type")
    required = {"init-ok", "launch-ok", "ready", "break-ok", "verified", "stopped", "frame", "continue-ok", "marker", "exit", "terminated"}
    if "config-supported" in flags:
        required.add("config-ok")
    if entry_thread is not None:
        required.add("entry-continue-ok")
    missing = sorted(required - flags)
    check(not missing, "missing evidence: " + ", ".join(missing))
    check(not pending, "trace ended with unacknowledged request")
    return {"result": "pass", "evidence": "protocol-trace-only", "messages": n,
            "target_exit": 0, "breakpoint_line": break_line,
            "adapter_identity": "not-attested", "product_entry_point": "not-attested"}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", required=True, help="absolute synthetic fixture root, compared as text")
    p.add_argument("--line", type=int, default=5)
    args = p.parse_args()
    try:
        print(json.dumps(verify(sys.stdin.buffer, args.root, args.line), sort_keys=True))
    except (TrialError, TypeError, KeyError) as e:
        # Do not echo any captured user/adapter text or paths.
        print("FAIL: " + (str(e) if isinstance(e, TrialError) else "malformed field type"), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
