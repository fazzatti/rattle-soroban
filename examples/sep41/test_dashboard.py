"""The offline comparison must isolate applied Soroban resource fees."""

import base64
import binascii
import csv
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

import analysis
import dashboard
from test_analysis import capture


def contract(n):
    body = bytes([2 << 3]) + bytes([n]) * 32
    checksum = binascii.crc_hqx(body, 0).to_bytes(2, "little")
    return base64.b32encode(body + checksum).decode()


class DashboardTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        settings = dict(rust=contract(1), rattle=contract(2), sizes=dict(rust=9200, rattle=7300))
        (self.root / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
        self.rows = capture()
        for row in self.rows:
            row["metrics"]["budgetInclusionFee"] = 200
        self.setup = []
        for kind in ("upload", "deploy"):
            for row in self.rows[:2]:
                i = len(self.setup)
                metrics = dict(row["metrics"], resourceFee=300 + i, feeCharged=400 + i,
                               nonRefundableFee=290 + i, refundableFee=10, budgetResourceFee=500)
                self.setup.append(dict(row, method=kind, round=0, ledger=900 + i,
                                       hash=f"{201 + i:064x}", metrics=metrics))

    def render(self):
        for name, rows in (("rows", self.rows), ("setup", self.setup)):
            (self.root / f"{name}.jsonl").write_text(
                "".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
        analysis.summarize(self.root / "rows.jsonl")
        data = dashboard.dashboard_data(self.root)
        dashboard.generate(self.root)
        page = (self.root / "comparison.html").read_bytes()
        self.assertEqual(data["metrics"][0]["key"], "resourceFeeExRent")
        self.assertEqual([m["key"] for m in data["metrics"] if "fee" in m["key"].lower()],
                         ["resourceFeeExRent"])
        # The page stores receipt values positionally. A hidden column could
        # still leak a fee even after its selector and label were removed.
        observed = [row for group in data["rounds"] for pair in group for row in pair]
        observed.extend(row for pair in data["setup"] for row in pair)
        source = {row["hash"]: row["metrics"] for row in self.rows + self.setup}
        self.assertCountEqual([row["hash"] for row in observed], source.keys())
        for row in observed:
            raw = source[row["hash"]]
            expected = [raw["resourceFee"] - raw["rentFee"]]
            expected.extend(raw[m["key"]] for m in data["metrics"][1:])
            self.assertEqual(list(map(int, row["values"])), expected)
        excluded = ("feeCharged", "inclusionFee", "nonRefundableFee", "refundableFee",
                    "rentFee", "budgetResourceFee", "budgetInclusionFee")
        self.assertEqual([key for key in excluded if key.encode() in page], [])
        self.assertNotIn(b'"resourceFee"', page)
        self.assertIn(b"Resource fees excluding rent", page)
        return data, page

    def test_memory_description_uses_the_deployed_bytes(self):
        settings = dashboard.read(self.root / "settings.json")
        settings["hashes"] = {}
        # Valid wasm32 modules with one memory and an empty code section.
        for side, pages in (("rust", 1), ("rattle", 0)):
            data = b"\0asm\1\0\0\0\x05\x03\x01\x00" + bytes([pages]) + b"\x0a\x01\0"
            (self.root / f"{side}.wasm").write_bytes(data)
            settings["sizes"][side] = len(data)
            settings["hashes"][side] = hashlib.sha256(data).hexdigest()
        (self.root / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
        self.assertEqual([c["initialPages"] for c in dashboard.contracts(self.root)], [1, 0])
        (self.root / "rattle.wasm").write_bytes((self.root / "rust.wasm").read_bytes())
        with self.assertRaisesRegex(ValueError, "unexpected rattle Wasm"):
            dashboard.contracts(self.root)

    def test_inclusion_charges_and_bids_do_not_change_the_page(self):
        data, page = self.render()
        old_summary = (self.root / "summary.csv").read_bytes()
        for i, row in enumerate(self.rows + self.setup):
            metrics = row["metrics"]
            # Different movements on each side also catch comparisons of fee deltas.
            inclusion = (1500 if row["side"] == "rust" else 8000) + i
            metrics.update(inclusionFee=inclusion, feeCharged=metrics["resourceFee"] + inclusion,
                           budgetInclusionFee=inclusion + 900, budgetResourceFee=15000 + i)
        changed, new_page = self.render()
        self.assertNotEqual(old_summary, (self.root / "summary.csv").read_bytes())
        self.assertEqual(data, changed)
        self.assertTrue(page == new_page, "inclusion fees or bids changed the offline page")

    def test_resource_charge_changes_the_correct_round_and_call_total(self):
        before, page = self.render()
        # The first Rattle allowance costs four more stroops, within its original bid.
        metrics = self.rows[1]["metrics"]
        for key in ("resourceFee", "refundableFee", "feeCharged"):
            metrics[key] += 4
        after, new_page = self.render()
        self.assertTrue(page != new_page, "applied resource fee change was hidden")
        for data, value, total in ((before, 12, 1200), (after, 16, 1204)):
            first_pair = data["rounds"][0][0]
            self.assertEqual([int(r["values"][0]) for r in first_pair], [17, value])
            fees = data["metrics"][0]["total"]
            self.assertEqual((int(fees["rust"]), int(fees["rattle"])), (1700, total))


    def paired_fixture(self):
        settings = json.loads((self.root / "settings.json").read_text())
        workload, setup, fresh = [], [], []
        for row in self.rows:
            money = dict(row["metrics"])
            renews = row["round"] == 1 and row["method"] in ("balance", "approve", "transfer", "transfer_from")
            money["rentFee"] = 1 if renews else 0
            workload.append(dict(row, metrics=money, contract=settings[row["side"]]))
        for row in workload:
            if row["method"] == "allowance":
                fresh.append(dict(row, hash=f"{600 + len(fresh):064x}", ledger=3000 + len(fresh),
                                  metrics=dict(row["metrics"])))
        for row in self.setup:
            setup.append(dict(row, metrics=dict(row["metrics"])))
        return dict(setup=setup, workload=workload, readback=fresh)

    def render_paired(self, data):
        for name, rows in data.items():
            (self.root / f"{name}.jsonl").write_text(
                "".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
        dashboard.generate(self.root)
        return [(self.root / f).read_bytes() for f in ("comparison.html", "resource-fees.csv")]

    def test_measurement_table_only_adds_observed_counters(self):
        data = self.paired_fixture()
        self.render_paired(data)
        with (self.root / "measurements.csv").open(newline="") as f:
            exported = list(csv.DictReader(f))
        with (self.root / "resource-fees.csv").open(newline="") as f:
            fees = list(csv.DictReader(f))
        self.assertEqual(len(exported), 224)
        evidence = {row["hash"]: row["metrics"] for rows in data.values() for row in rows}
        for row, money in zip(exported, fees, strict=True):
            self.assertEqual(money, {k: row[k] for k in money})
            extra = row.keys() - money.keys()
            values = evidence[row["transactionHash"]]
            self.assertEqual(extra, set(dashboard.COLUMNS[1:]) & values.keys())
            self.assertTrue({"cpu_insn", "mem_byte"} <= extra)
            self.assertTrue(all(int(row[k]) == values[k] for k in extra))

    def test_all_periods_exclude_inclusion_and_rent_and_separate_extra_reads(self):
        data = self.paired_fixture()
        page, download = self.render_paired(data)
        self.assertEqual(len(download.splitlines()), 225)
        self.assertIn(b"Largest share of Rust usage", page)
        self.assertNotIn(b"Mean method change", page)
        source = {row["hash"]: row["metrics"] for rows in data.values() for row in rows}
        for row in csv.DictReader(download.decode().splitlines()):
            actual = source[row["transactionHash"]]
            self.assertEqual(int(row["resourceFeeExRentStroops"]), actual["resourceFee"] - actual["rentFee"])
            self.assertEqual([k for k in row if "fee" in k.lower()], ["resourceFeeExRentStroops"])
        for rounds in (analysis.ROUNDS, analysis.ROUNDS[1:], analysis.ROUNDS[:1]):
            run = dashboard.paired_data(self.root, rounds)
            self.assertEqual(len(run["checks"]), 10)
            self.assertEqual(run["pairs"], 10 * len(rounds))
            self.assertEqual([m["key"] for m in run["metrics"] if "fee" in m["key"].lower()],
                             ["resourceFeeExRent"])
            self.assertEqual(len(run["contracts"]), 2)
            for metric in run["metrics"]:
                self.assertNotIn("mean", metric)
                for side in ("rust", "rattle"):
                    self.assertEqual(int(metric["total"][side]),
                                     sum(int(m[side]) for m in metric["methods"]))
            total = run["metrics"][0]["total"]
            adjustment = 4 if 1 in rounds else 0
            self.assertEqual(int(total["rattle"]), 150 * len(rounds) - adjustment)
            self.assertEqual(int(total["rust"]), 200 * len(rounds) - adjustment)
        for rows in data.values():
            for i, row in enumerate(rows):
                charge = 1000 * (i + 1)
                metrics = row["metrics"]
                metrics.update(feeCharged=metrics["resourceFee"] + charge, inclusionFee=charge,
                               budgetInclusionFee=charge + 20, budgetResourceFee=9000 + i)
        self.assertTrue([page, download] == self.render_paired(data))

        # A network price change must cancel before aggregation, even when
        # it reverses the ordering of the actual amounts charged.
        for rows in data.values():
            for i, row in enumerate(rows):
                extra = (20 if row["side"] == "rust" else 4000) + i
                for key in ("feeCharged", "resourceFee", "refundableFee", "rentFee"):
                    row["metrics"][key] += extra
        self.assertTrue([page, download] == self.render_paired(data))

        # Independent readbacks may affect only their own drilldown.
        for key in ("feeCharged", "resourceFee", "refundableFee"):
            data["readback"][0]["metrics"][key] += 1
        self.assertTrue([page, download] != self.render_paired(data))
        run = dashboard.paired_data(self.root)
        self.assertEqual(run["metrics"][0]["total"]["rust"], "1996")
        self.assertEqual(run["checks"][0][0]["values"][0], "21")

    def test_missing_or_impossible_rent_breakdown_is_rejected(self):
        data = self.paired_fixture()
        data["workload"][-1]["metrics"]["rentFee"] = 100
        with self.assertRaisesRegex(ValueError, "invalid rent"):
            self.render_paired(data)
        for rows in data.values():
            for row in rows:
                del row["metrics"]["rentFee"]
        with self.assertRaisesRegex(ValueError, "missing applied resource fee breakdown"):
            self.render_paired(data)

    def test_mispaired_observations_are_rejected(self):
        data = self.paired_fixture()
        data["workload"][-1]["events"] = ["different"]
        with self.assertRaisesRegex(ValueError, "different events"):
            self.render_paired(data)
        data = self.paired_fixture()
        data["workload"][-1]["side"] = "third"
        with self.assertRaisesRegex(ValueError, "contract mismatch"):
            self.render_paired(data)
        data = self.paired_fixture()
        data["readback"][0]["hash"] = data["setup"][0]["hash"]
        with self.assertRaisesRegex(ValueError, "repeated receipt"):
            self.render_paired(data)


if __name__ == "__main__":
    unittest.main()
