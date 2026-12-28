"""Keep code-installation measurements separate from the invocation samples."""

import csv
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import test_report
import uploads


def sample(wasm=8, insns=1):
    # All ten components have different fractional weights. This example
    # exercises separate rounding rather than rounding after summation.
    vm = 20336 - 50 + ((6457 * insns) >> 7)
    xdr = wasm + 120
    return dict(dict.fromkeys(uploads.FIELDS, 0), **dict.fromkeys(uploads.WEIGHTS, 1),
                wasm_bytes=wasm, simulation_cpu=100, simulation_memory=51, code_vm_bytes=vm,
                code_xdr_bytes=xdr, simulation_write_bytes=xdr, simulation_code_rent_bytes=xdr + vm,
                simulation_code_rent_ledger_bytes=(xdr + vm) * 4096, ledger_sequence=100,
                live_until_ledger=4195, lifetime_ledgers=4096, simulation_read_write_entries=1,
                simulation_ttl_changes=1, simulation_code_rent_entries=1) | {"n_instructions": insns}


def measured(n=1):
    row = sample(insns=n)
    return row | uploads.sizes(row)


def load_rows(path):
    with path.open() as stream:
        return list(csv.DictReader(stream))


class Uploads(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name)

    def test_projected_totals_use_unrounded_simulated_cpu_on_both_sides(self):
        interval = uploads.explore.cpu_interval
        self.assertEqual(interval(1, -1, 0), ("unmeasured", None, None))
        self.assertEqual(interval(0, 0, 2), ("equal", "0", None))
        self.assertEqual(interval(1, 0, 3), ("never", None, None))
        self.assertEqual(interval(-1, 0, 2), ("always", "0", None))
        self.assertEqual(interval(0, 2, 2), ("through", "0", "0"))
        self.assertEqual(interval(0, -1, 3), ("always", "0", None))
        self.assertEqual(interval(1, 2, 3), ("never", None, None))
        self.assertEqual(interval(8, -4, 3), ("from", "6", None))
        self.assertEqual(interval(-8, 4, 3), ("through", "0", "6"))
        self.assertEqual(interval(-8, 5, 3), ("through", "0", "4"))
        huge = 2**63 + 1
        self.assertEqual(interval(huge, -2, 3), ("from", str((3 * huge + 1) // 2), None))
        for fixed in range(-5, 6):
            for change in range(-5, 6):
                kind, first, last = interval(fixed, change, 3)
                for count in range(18):
                    within = first is not None and count >= int(first) and (
                        last is None or count <= int(last))
                    self.assertEqual(within, 3 * fixed + count * change <= 0,
                                     (fixed, change, kind, first, last, count))

    def test_no_calls_and_distinct_paths_keep_separate_populations(self):
        def module(name):
            return [name, "", "", "", "", 1, {"upload_simulation_cpu": ["10", "20"]}]
        rows = {"modules": [module("a"), module("b")], "calls": [
            ["a", "one", "success", "recording", "success", 2,
             {"simulation_cpu": ["9", "3"], "cpu": ["4000", "0"]}],
            ["a", "two", "rejection", "enforcing", "rejection", 5,
             {"simulation_cpu": ["5", "7"]}],
        ]}
        guests = uploads.explore.projections(rows)
        self.assertEqual(guests["a"]["first_count"], "18")
        self.assertEqual(guests["a"]["samples"], "7")
        self.assertEqual(guests["b"]["at_or_below_rust"], "unmeasured")
        rows["calls"][0][0] = "c"
        with self.assertRaisesRegex(ValueError, "unmatched call"):
            uploads.explore.projections(rows)

    def test_parse_costs_are_rounded_independently(self):
        parts = uploads.sizes(sample())
        self.assertEqual(sum(parts.values()), 20336)
        self.assertEqual(parts["vm_instructions"], 50)
        self.assertEqual(parts["vm_imports"], 806)
        self.assertEqual(parts["vm_functions"], 370)
        self.assertEqual(parts["vm_data_segment_bytes"], 2)

    def test_changed_ledger_memory_size_or_duration_stops_the_run(self):
        for key in ("n_globals", "code_vm_bytes", "code_xdr_bytes", "simulation_write_bytes",
                    "simulation_code_rent_bytes", "simulation_code_rent_ledger_bytes",
                    "ledger_sequence", "live_until_ledger", "lifetime_ledgers",
                    "simulation_events", "simulation_read_write_entries"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                row = sample()
                row[key] += 1
                uploads.sizes(row)

    def test_input_rows_must_be_complete_distinct_and_identical_for_the_same_hash(self):
        path = self.out / "rows.csv"
        expected = {("parity", "counter", side): (None, "a" * 64, 8) for side in uploads.SIDES}
        a, b = (dict(sample(), suite=s, guest=g, side=side, sha256="a" * 64)
                for s, g, side in expected)
        for rows, error in [([a], "incomplete"), ([a, a], "repeated"),
                            ([a, dict(b, sha256="f" * 64)], "changed module"),
                            ([a, dict(b, simulation_cpu=200)], "different costs")]:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                test_report.write(path, list(a), rows)
                uploads.read(path, expected)
        test_report.write(path, list(a), [b, a])
        self.assertEqual(len(uploads.read(path, expected)), 2)

    def test_file_savings_can_increase_parsed_memory_and_rent(self):
        def cost(size, count):
            row = sample(size, count)
            return row | uploads.sizes(row)
        rust = ("parity", "counter", "rust")
        rattle = ("parity", "counter", "rattle")
        current = {rust: cost(96, 1), rattle: cost(80, 2)}
        old = {rust: cost(96, 1), rattle: cost(90, 3)}
        uploads.compare(self.out, current, old)
        rows = {r["metric"]: r for r in load_rows(self.out / "summary.csv")}
        self.assertEqual(rows["wasm_bytes"]["delta"], "-16")
        self.assertEqual(rows["code_vm_bytes"]["delta"], "50")
        self.assertEqual(rows["simulation_code_rent_bytes"]["delta"], "34")
        self.assertEqual(rows["simulation_code_rent_ledger_bytes"]["higher"], "1")
        self.assertEqual(rows["simulation_code_rent_bytes"]["change"], "-61")
        self.assertIn("counter (+34)", (self.out / "report.md").read_text())

    def test_explorer_matches_first_uploads_to_their_calls(self):
        fixture = test_report.Resources()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        before = fixture.compare("prior")
        after = fixture.compare("after", before)
        previous = ("parity", "counter", "rattle")
        _, files = uploads.workload(before)
        now = dict.fromkeys(files, measured())
        old = now | {previous: measured(3)}
        seen = [key for keys in uploads.EXPLORE.values() for key in keys]
        self.assertCountEqual(seen, measured().keys() - uploads.CONTEXT)
        with patch.object(uploads, "record", side_effect=[old, now]):
            uploads.run(after, self.out, before)
        raw = (self.out / "explore.html").read_text().split('id="results">')[1].split("</script>")[0]
        report = json.loads(raw)
        self.assertTrue(report["previous"])
        self.assertIn("upload_code_vm_bytes", report["installation"]["Code rent"])
        data = report["suites"]["parity"]
        self.assertEqual(data["calls"][0][-1]["cpu"][:3], ["150", "112", "112"])
        [entry] = load_rows(self.out / "cpu-crossover.csv")
        self.assertEqual(entry["guest"], "counter")
        self.assertEqual(entry["samples"], "2")
        self.assertEqual(entry["rust_sample_cpu"], "154")
        self.assertEqual(entry["rattle_sample_cpu"], "116")
        self.assertEqual(entry["at_or_below_rust"], "always")
        self.assertEqual(entry["first_count"], "0")
        self.assertEqual(data["projection"]["counter"]["rust_sample_cpu"], "154")
        self.assertIn("cpu-crossover.csv", json.loads(
            (self.out / "manifest.json").read_text())["files"])
        cells = data["modules"][0][-1]
        self.assertEqual(cells["upload_vm_instructions"][:3], ["50", "50", "151"])
        self.assertEqual(cells["upload_n_instructions"][:3], ["1", "1", "3"])
        self.assertEqual(cells["upload_simulation_code_rent_bytes"][:3],
                         ["20464", "20464", "20565"])

    def test_incompatible_or_changed_call_explorer_cannot_be_combined(self):
        fixture = test_report.Resources()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        before = fixture.compare("prior")
        after = fixture.compare("after", before)
        _, files = uploads.workload(after)
        with patch.object(uploads, "record", return_value=dict.fromkeys(files, measured())):
            uploads.run(after, self.out)
        self.assertFalse((self.out / "explore.html").exists())
        self.assertNotIn("explore.html", (self.out / "report.md").read_text())
        self.assertFalse((self.out / "cpu-crossover.csv").exists())
        (before / "explore.html").write_text("different")
        folder = self.out / "changed"
        folder.mkdir()
        with patch.object(uploads, "record", return_value=dict.fromkeys(files, measured())):
            with self.assertRaisesRegex(ValueError, "changed call explorer"):
                uploads.run(before, folder)
        self.assertFalse((folder / "manifest.json").exists())

    def test_check_each_module_against_the_resource_archive_before_measuring(self):
        fixture = test_report.Resources()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        archive = fixture.compare("complete")
        digest, files = uploads.workload(archive)
        self.assertEqual(len(files), 2)
        self.assertEqual(digest, uploads.sha((archive / "manifest.json").read_bytes()))
        with patch.object(uploads, "record", return_value=dict.fromkeys(files, measured())):
            uploads.run(archive, self.out)
            binding = json.loads((self.out / "manifest.json").read_text())
            self.assertEqual(binding["source"], digest)
            self.assertIn("explore.html", binding["files"])
            self.assertIn("Explore first uploads", (self.out / "report.md").read_text())
        module, _, _ = files["parity", "counter", "rattle"]
        module.write_bytes(module.read_bytes() + b"\x00")
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            uploads.workload(archive)


if __name__ == "__main__":
    unittest.main()
