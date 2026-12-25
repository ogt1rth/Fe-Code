"""No-build synthetic validator tests. Do not launch any peer binary."""
import itertools
import unittest

import search_three_way as w


def generated():
    plan = w.schedule()["large"]
    oracle={q:{"matches":i, "match_sha256":str(i)*64} for i,q in enumerate(w.QUERIES)}
    t=[]
    for case in plan["queries"]:
        for block in case["blocks"]:
            for pos,impl in enumerate(block["order"]):
                t.append({"query":case["query"],"pair":block["pair"],"warmup":block["warmup"],
                          "position":pos,"implementation":impl,**oracle[case["query"]],
                          "elapsed_ns":1_000_000*(w.PEERS.index(impl)+1)})
    c=[]
    for block in plan["cancellations"]:
        for pos,impl in enumerate(block["order"]):
            c.append({"requested_delay_ns":block["delay_ms"]*1_000_000,"pair":block["pair"],
                      "position":pos,"implementation":impl,"outcome":"cancelled","cancel_lag_ns":1,
                      "worker_started_ns":0,"spawn_ns":0,"signal_after_ns":10,"completion_observed_ns":11})
    return {"threads":"auto","trials":t,"cancellations":c},plan,oracle


class ProtocolTest(unittest.TestCase):
    def test_orders_balanced_and_repeatable(self):
        s=w.schedule()
        self.assertEqual(s,w.schedule())
        orders=[tuple(b["order"]) for c in s.values() for q in c["queries"] for b in q["blocks"] if not b["warmup"]]
        self.assertEqual(len(orders),30)
        for perm in itertools.permutations(w.PEERS):
            self.assertEqual(orders.count(perm),5)

    def test_exact_generated_rows(self):
        a,p,o=generated()
        t,c=w.validate_records(a,p,o)
        self.assertEqual((len(t),len(c)),(54,30))
        q,cancel=w.summary(t,c)
        self.assertEqual(q[0]["paired_reference_over_fe_median"],{w.PEERS[1]:2,w.PEERS[2]:3})
        self.assertEqual(len(cancel),6)
        self.assertTrue(all(r["fe_wins"]=={w.PEERS[1]:5,w.PEERS[2]:5} for r in q))

    def bad(self,modify):
        a,p,o=generated()
        modify(a)
        with self.assertRaises(ValueError):
            w.validate_records(a,p,o)

    def test_missing_row(self):
        self.bad(lambda a:a["trials"].pop())

    def test_wrong_oracle(self):
        self.bad(lambda a:a["trials"][0].update(match_sha256="wrong"))

    def test_wrong_order(self):
        self.bad(lambda a:a["trials"].reverse())

    def test_duplicate_peer(self):
        self.bad(lambda a:a["trials"][0].update(implementation=a["trials"][1]["implementation"]))

    def test_zero_or_boolean_timing(self):
        self.bad(lambda a:a["trials"][0].update(elapsed_ns=0))
        self.bad(lambda a:a["trials"][0].update(elapsed_ns=True))

    def test_missing_cancellation(self):
        self.bad(lambda a:a["cancellations"].pop())

    def test_inconsistent_cancellation(self):
        self.bad(lambda a:a["cancellations"][0].update(outcome="completed_before_signal"))
        self.bad(lambda a:a["cancellations"][0].update(cancel_lag_ns=-1))

    def test_invalid_source_prefix(self):
        with self.assertRaises(ValueError):w.adapter(b"fn main(){\n}")

if __name__=="__main__":
    unittest.main()
