"""Synthetic applied-call receipts for the offline SEP-41 report."""

import base64
import binascii
import csv
import json
import tempfile
import unittest
from pathlib import Path

from analysis import summarize


def address(n):
    data = bytes([48]) + bytes([n]) * 32
    return base64.b32encode(data + binascii.crc_hqx(data, 0).to_bytes(2, "little")).decode()


def capture():
    methods = ("allowance", "approve", "balance", "transfer", "transfer_from",
               "burn", "burn_from", "decimals", "name", "symbol")
    rows = []
    for i, method in enumerate(methods):
        for n in range(1, 11):
            for side in ("rust", "rattle"):
                rust = side == "rust"
                resource = 20 if rust else 15
                cpu = (100 if rust else 50) if i < 5 else (400 if rust else 360)
                rows.append(dict(
                    side=side, method=method, round=n, signer=address(n),
                    ledger=1000 + n + (0 if rust else n % 2), hash=f"{len(rows) + 1:064x}",
                    args=[str(n), "owner"], result="AAAAAQ==", events=["first", "second"],
                    extra={"provider": side},
                    metrics=dict(
                        feeCharged=100 + resource, resourceFee=resource, inclusionFee=100,
                        nonRefundableFee=10, refundableFee=resource - 10, rentFee=3,
                        budgetResourceFee=25, cpu_insn=cpu, budgetInstructions=500,
                        mem_byte=100 if rust else 100 + n - 6,
                        read_entry=(2 if rust else 1) if method == "burn" else
                                   int(not rust and method == "symbol"),
                        ledger_read_byte=0, invoke_time_nsecs=2**53 + n,
                    ),
                ))
    return rows


class AnalysisTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.path = self.root / "rows.jsonl"
        self.rows = capture()

    def write(self):
        self.path.write_text("".join(json.dumps(r) + "\n" for r in self.rows), encoding="utf-8")

    def reject(self, reason):
        self.write()
        with self.assertRaisesRegex(ValueError, reason):
            summarize(self.path)
        self.assertEqual([self.path], list(self.root.iterdir()))

    def test_totals_method_weights_paired_differences_and_zero_baselines(self):
        self.write()
        summarize(self.path)
        info = json.loads((self.root / "overview.json").read_text())
        self.assertEqual([info[k] for k in ("methods", "rounds", "pairs", "transactions")],
                         [10, 10, 100, 200])
        self.assertEqual((info["sameLedgerPairs"], info["maxLedgerGap"]), (50, 1))
        totals = info["metrics"]
        self.assertEqual(set(totals), set(self.rows[0]["metrics"]))
        self.assertEqual(totals["feeCharged"]["rustTotal"], 12000)
        self.assertEqual(totals["feeCharged"]["rattleTotal"], 11500)
        self.assertEqual(totals["resourceFee"]["deltaTotal"], -500)
        self.assertEqual(totals["rentFee"]["rattleTotal"], 300)
        self.assertEqual(totals["invoke_time_nsecs"]["rustTotal"], 100 * 2**53 + 550)
        cpu = totals["cpu_insn"]
        self.assertEqual((cpu["rustMean"], cpu["rattleMean"]), (250, 205))
        self.assertEqual((cpu["changePct"], cpu["meanMethodChangePct"]), (-18, -30))
        self.assertEqual(totals["budgetInstructions"]["changePct"], 0)
        memory = totals["mem_byte"]
        self.assertEqual([memory[k] for k in ("lower", "equal", "higher")], [50, 10, 40])
        self.assertEqual([memory[k] for k in ("deltaMin", "deltaMedian", "deltaMax")], [-5, -0.5, 4])
        reads = totals["read_entry"]
        self.assertEqual([reads[k] for k in ("changePct", "meanMethodChangePct")], [0, -50])
        self.assertEqual([reads[k] for k in ("positiveRustMethods", "zeroToZeroMethods",
                                             "zeroToPositiveMethods")], [1, 8, 1])
        self.assertIsNone(totals["ledger_read_byte"]["changePct"])
        self.assertIsNone(totals["ledger_read_byte"]["meanMethodChangePct"])

        with (self.root / "summary.csv").open(newline="", encoding="utf-8") as f:
            stats = {(r["method"], r["metric"]): r for r in csv.DictReader(f)}
        self.assertEqual(len(stats), 11 * len(totals))
        self.assertEqual(stats["all", "feeCharged"]["deltaTotal"], "-500")
        self.assertEqual(stats["burn", "cpu_insn"]["pairs"], "10")
        self.assertEqual(stats["burn", "cpu_insn"]["changePct"], "-10")
        self.assertEqual(stats["symbol", "read_entry"]["changePct"], "")
        self.assertEqual(stats["symbol", "read_entry"]["zeroToPositive"], "10")
        report = (self.root / "report.md").read_text()
        self.assertIn("n/a", report)
        self.assertIn("## Requested budgets", report)
        self.assertIn("invoke_time_nsecs", report.split("## Node timing")[1])
        # Neither round pairing nor the order of the output depends on file order.
        files = [self.root / name for name in ("summary.csv", "report.md", "overview.json")]
        expected = [path.read_bytes() for path in files]
        self.rows.reverse()
        self.write()
        summarize(self.path)
        self.assertEqual(expected, [path.read_bytes() for path in files])

    def test_must_have_one_distinct_transaction_per_method_side_and_round(self):
        last = self.rows.pop()
        self.reject("missing invocation.*symbol.*10.*rattle")
        self.rows.append(last)
        self.rows.append(dict(last, hash="a" * 64))
        self.reject("duplicate invocation")
        self.rows.pop()
        self.rows[0]["hash"] = last["hash"]
        self.reject("duplicate transaction hash")

    def test_pair_identity_and_observations(self):
        for key, value in [
            ("args", ["owner", "1"]), ("signer", address(2)),
            ("result", "AAAAAwAAAAE="), ("events", ["second", "first"]),
        ]:
            with self.subTest(field=key):
                previous = self.rows[0][key]
                self.rows[0][key] = value
                self.reject("allowance round 1 differs in " + key)
                self.rows[0][key] = previous

    def test_rejects_invalid_identities_and_incomplete_receipts(self):
        for key, value, reason in [
            ("method", "__constructor", "unknown method"), ("side", "other", "unknown side"),
            ("round", 0, "invalid round"), ("round", 11, "invalid round"),
            ("round", True, "invalid round"), ("ledger", 0, "invalid ledger"),
            ("hash", "F" * 64, "invalid transaction hash"), ("signer", "G" * 56, "invalid signer"),
            ("args", [1], "invalid args"), ("events", None, "invalid events"),
            ("result", "", "invalid return XDR"), ("result", "AA==", "invalid return XDR"),
            ("result", "AAAAAR==", "invalid return XDR"),
        ]:
            with self.subTest(field=key, value=value):
                previous = self.rows[0][key]
                self.rows[0][key] = value
                self.reject(reason)
                self.rows[0][key] = previous

    def test_missing_and_invalid_meters(self):
        metrics = self.rows[-1]["metrics"]
        for key in ("feeCharged", "resourceFee", "cpu_insn", "mem_byte", "budgetInstructions"):
            with self.subTest(field=key):
                previous = metrics.pop(key)
                self.reject("missing required metric " + key)
                metrics[key] = previous
        for key, value, reason in [
            ("cpu_insn", 501, "CPU exceeds"), ("mem_byte", False, "invalid metric"),
            ("feeCharged", 14, "resourceFee exceeds"), ("budgetResourceFee", 14, "exceeds budget"),
            ("inclusionFee", 101, "feeCharged disagrees"), ("refundableFee", 6, "resourceFee disagrees"),
            ("rentFee", -1, "invalid metric"), ("read_entry", 0.5, "invalid metric"),
        ]:
            with self.subTest(field=key):
                previous = metrics[key]
                metrics[key] = value
                self.reject(reason)
                metrics[key] = previous
        del metrics["read_entry"]
        self.reject("missing metrics.*read_entry")

    def test_duplicate_counter_cannot_mask_a_conflict(self):
        self.write()
        text = self.path.read_text().replace('"cpu_insn":', '"cpu_insn": 1, "cpu_insn":', 1)
        self.path.write_text(text)
        with self.assertRaisesRegex(ValueError, "duplicate JSON field 'cpu_insn'"):
            summarize(self.path)


if __name__ == "__main__":
    unittest.main()
