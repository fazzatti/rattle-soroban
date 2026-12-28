"""Check pinned SDK estimates independently of cost tracker or report totals."""

import csv
import json
import tempfile
import unittest
from pathlib import Path

import fees
import observations as stats


def counters(**fields):
    return dict.fromkeys(stats.DIRECT, 0) | fields


# Observed SDK 30.1.0 local estimates from access.authorize and leases.code.
# The second call extends code with no direct data write. The first has
# zero disk reads yet pays the entry read rate on both writes.
ACCESS = counters(cpu=339329, memory=1212290, memory_reads=4, writes=2, write_bytes=204,
                  persistent_rent_ledger_bytes=28, persistent_entry_rent_bumps=1,
                  temporary_rent_ledger_bytes=454463928, temporary_entry_rent_bumps=1)
CODE = counters(cpu=241403, memory=1130680, memory_reads=2,
                persistent_rent_ledger_bytes=975949470, persistent_entry_rent_bumps=1)


def pair():
    # Use different known observations to detect mixing sides or using
    # simulation CPU/output bytes in either direct estimate.
    row = dict.fromkeys(stats.columns(stats.METRICS), "0")
    for side, direct, expected in [
        ("rust", ACCESS, [2205291, 238, 3126, 5000, 0, 175, 0, 2543, 2194209]),
        ("rattle", CODE, [9415804, 169, 0, 0, 0, 0, 0, 9415635, 0]),
    ]:
        data = direct | dict(zip(stats.FEES, expected, strict=True))
        row.update({f"{side}_{key}": str(value) for key, value in data.items()})
    row.update(rust_simulation_cpu="700000", rattle_simulation_output_bytes="200")
    return row


class FeeTests(unittest.TestCase):
    def test_both_guests_use_their_own_direct_invocation(self):
        row = pair()
        fees.reconcile(row, "sample")
        # Preserve the sum and still fail on the swapped component.
        row.update(rust_fee_write_entries="3126", rust_fee_disk_read_entries="5000")
        with self.assertRaisesRegex(ValueError, "sample rust fee_disk_read_entries"):
            fees.reconcile(row, "sample")
        row = pair() | {"rattle_fee_total": "9415803"}
        with self.assertRaisesRegex(ValueError, "rattle fee_total"):
            fees.reconcile(row, "sample")

    def test_round_up_each_product_in_its_own_units(self):
        direct = counters(cpu=10001, disk_reads=2, writes=3, disk_read_bytes=1025,
                          write_bytes=2, event_bytes=33,
                          persistent_rent_ledger_bytes=1244161, persistent_entry_rent_bumps=2,
                          temporary_rent_ledger_bytes=4976641, temporary_entry_rent_bumps=3)
        self.assertEqual(fees.estimate(direct), {
            "fee_total": 64644, "fee_instructions": 8, "fee_disk_read_entries": 7815,
            "fee_write_entries": 7500, "fee_disk_read_bytes": 448, "fee_write_bytes": 2,
            "fee_contract_events": 162, "fee_persistent_entry_rent": 17084,
            "fee_temporary_entry_rent": 31625,
        })
        self.assertEqual(fees.estimate(counters(memory_reads=2)), dict.fromkeys(stats.FEES, 0))

    def test_host_limits_and_saturating_multiplication(self):
        cost = fees.estimate(counters(cpu=fees.MAX_I64, writes=1, disk_reads=fees.MAX_U32,
                                     persistent_rent_ledger_bytes=fees.MAX_I64))
        self.assertEqual(cost["fee_instructions"], 922337203685478)
        self.assertEqual(cost["fee_disk_read_entries"], 6713033882085)
        self.assertEqual(cost["fee_persistent_entry_rent"], 7413332719952)
        for args in [{"writes": 2**32}, {"cpu": 2**63}, {"memory": -1}]:
            with self.assertRaisesRegex(ValueError, "outside host counter range"):
                fees.estimate(counters(**args))

    def test_format_five_archives_include_all_three_call_schemas(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = {}
            for name in stats.SUITES:
                path = root / name / stats.sheets(name)[0]
                path.parent.mkdir()
                row = dict.fromkeys(stats.invocation_keys(name), "1") | pair()
                with path.open("w", newline="") as out:
                    writer = csv.DictWriter(out, fieldnames=list(row))
                    writer.writeheader()
                    writer.writerow(row)
                archive[name] = {"files": {path.name: stats.sha(path.read_bytes())}}
            manifest = root / "manifest.json"
            manifest.write_text(json.dumps({"format": 5, "suites": archive}))
            self.assertEqual(fees.verify(root), dict.fromkeys(stats.SUITES, 1))
            path.write_text(path.read_text().replace("9415804", "9415803"))
            with self.assertRaisesRegex(ValueError, "changed input"):
                fees.verify(root)
            with self.assertRaisesRegex(ValueError, "csv:2 .* rattle fee_total"):
                fees.verify_suite(name, path.parent)
            manifest.write_text('{"format": 4}')
            with self.assertRaisesRegex(ValueError, "format 5"):
                fees.verify(root)


if __name__ == "__main__":
    unittest.main()
