"""Negative controls for the independent verifier. No RPC calls or CLI needed."""

import unittest
from copy import deepcopy

from artifacts import parts
from receipt_xdr import COUNTERS, fees, measured
from receipts import Ledger, check_events, horizon, source_auth
from test_analysis import address
from token_model import ISSUE, addr, amount, trial


class ReceiptChecks(unittest.TestCase):
    def setUp(self):
        self.cfg = {"owner": address(1), "recipient": address(2), "spender": address(3),
                    "expiry": 1_000_000, "rattle": "a", "rust": "b"}
        self.plan = list(trial(self.cfg))

    def test_independent_model_and_role_order(self):
        self.assertEqual(len(self.plan), 200)
        self.assertEqual(self.plan[0].result, amount(ISSUE))
        self.assertEqual(self.plan[20].result, amount(ISSUE - 18_000_004))
        owner, recipient = self.cfg["owner"], self.cfg["recipient"]
        outgoing = [s for s in self.plan if s.method == "transfer" and s.side == "rust"]
        self.assertEqual(sum(s.args[1]["address"].startswith("M") for s in outgoing), 5)
        self.assertEqual(outgoing[1].events[0]["topics"][1:], [addr(owner), addr(recipient)])
        last = next(s for s in self.plan if s.turn == 10 and s.method == "burn_from")
        self.assertEqual(last.signer, self.cfg["spender"])
        self.assertEqual(last.writes["owner"], amount(ISSUE - 180_000_220))
        self.assertEqual(last.writes["approval"]["map"][0]["val"], amount(43_999_990))

    def test_wide_pairs_are_separate_from_the_standard_workload(self):
        stress = list(trial(self.cfg, wide=True))
        self.assertEqual(len(stress), len(self.plan))
        self.assertEqual(self.plan, list(trial(self.cfg)))
        for row, ordinary in zip(stress, self.plan, strict=True):
            self.assertEqual((row.slug, row.signer), (ordinary.slug, ordinary.signer))
            if row.method == "approve":
                self.assertEqual(row.args[2], amount(2**127 - row.turn))
            if row.method == "allowance":
                self.assertEqual(row.result, amount(2**127 - row.turn))
            if row.method == "transfer" and row.turn == 2:
                self.assertEqual(row.events[0]["data"]["map"][1]["val"], {"u64": str(2**64 - 1)})
            if row.method == "burn_from":
                remaining = 2**127 - row.turn - 6_000_000 - 2 * row.turn
                self.assertEqual(row.writes["approval"]["map"][0]["val"], amount(remaining))

    def test_initial_page_count_is_decoded_and_bounded(self):
        prefix = b"\0asm\x01\0\0\0"
        code = bytes([10, 4, 1, 2, 0, 11])
        for initial in [0, 1]:
            data = prefix + bytes([5, 3, 1, 0, initial]) + code
            self.assertEqual(parts(data)[1:], (4, initial))
        for descriptor in [[], [0], [1, 0, 2], [2, 0, 0, 0, 1], [1, 4, 0]]:
            with self.assertRaises(ValueError):
                parts(prefix + bytes([5, len(descriptor), *descriptor]) + code)

    def test_no_missing_or_duplicate_meters_or_guest_imitation(self):
        rows = [{"in_successful_contract_call": True, "event": {
            "contract_id": None, "type": "diagnostic",
            "body": {"v0": {"topics": [{"symbol": "core_metrics"}, {"symbol": key}],
                            "data": {"u64": "7"}}}}} for key in sorted(COUNTERS)]
        self.assertEqual(measured(rows)["mem_byte"], 7)
        with self.assertRaises(ValueError):
            measured(rows + [rows[0]])
        with self.assertRaises(ValueError):
            measured(rows[:-1])
        rows[-1]["event"]["contract_id"] = "token"
        with self.assertRaises(ValueError):
            measured(rows)

    def test_rent_is_part_of_the_net_refundable_charge(self):
        tx = {"fee": 2000, "ext": {"v1": {"resource_fee": "1000"}}}
        detail = {"total_non_refundable_resource_fee_charged": "21",
                  "total_refundable_resource_fee_charged": "34", "rent_fee_charged": "29"}
        parts = fees(155, detail, tx)
        self.assertEqual(parts["resourceFee"], 55)
        self.assertEqual(parts["inclusionFee"], 100)
        with self.assertRaises(ValueError):
            fees(1056, detail, tx)
        detail["rent_fee_charged"] = "35"
        with self.assertRaises(ValueError):
            fees(155, detail, tx)

    def test_an_event_from_the_other_contract_does_not_match(self):
        approve = self.plan[2]
        events = [{"type": "contract", "ext": "v0", "contract_id": "b",
                   "body": {"v0": deepcopy(approve.events[0])}}]
        self.assertTrue(check_events(events, self.cfg, approve.side, approve.events))
        with self.assertRaises(ValueError):
            check_events(events, self.cfg, "rattle", approve.events)
        events[0]["body"]["v0"]["data"] = amount(50_000_001)
        with self.assertRaises(ValueError):
            check_events(events, self.cfg, approve.side, approve.events)
        with self.assertRaises(ValueError):
            source_auth([], {"contract_fn": {}})

    def test_wrong_previous_storage_value(self):
        ledger = Ledger(self.cfg, {}, "rust")
        ledger.values["owner"] = amount(ISSUE)
        changes = [{"state": {"data": ledger.entry("owner", amount(ISSUE + 1))}},
                   {"updated": {"data": ledger.entry("owner", amount(ISSUE - 2))}}]
        with self.assertRaises(ValueError):
            ledger.diff(changes, {"owner": amount(ISSUE - 2)}, {})
        self.assertEqual(ledger.values["owner"], amount(ISSUE))

    def test_horizon_checks_actual_fee_and_ceiling(self):
        row = {"hash": "a", "signer": "owner", "sequence": 3, "ledger": 5, "createdAt": 0,
               "metrics": {"feeCharged": 1001, "budgetInclusionFee": 1000, "budgetResourceFee": 20}}
        tx = {"hash": "a", "source_account": "owner", "source_account_sequence": "3", "ledger": 5,
              "created_at": "1970-01-01T00:00:00Z", "fee_charged": "1001", "max_fee": "1020",
              "operation_count": 1, "successful": True}
        horizon([row], {"a": tx})
        for key in ("max_fee", "fee_charged", "source_account_sequence"):
            with self.assertRaises(ValueError):
                horizon([row], {"a": {**tx, key: "99"}})


if __name__ == "__main__":
    unittest.main()
