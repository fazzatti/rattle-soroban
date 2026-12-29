"""Check resource totals and per-metric coverage in a temporary directory."""
from pathlib import Path
import csv
import json
import tempfile
import unittest
from fractions import Fraction
from summary import Comparison, contract_row, summarize


class SummaryTest(unittest.TestCase):
    def test_expensive_calls_and_zero_baselines_contribute_their_whole_cost(self):
        rows = [
            Comparison("small", Fraction(100), Fraction(50)),
            Comparison("large", Fraction(400), Fraction(360)),
        ]
        # Saving 50% on 100 and 10% on 400 saves 90 out of 500.
        self.assertEqual(
            contract_row("budget", rows),
            ["budget", 2, "500", "410", "-90", "-18%", 2, 0, 0, "2/0/0"],
        )
        # A new cost with no individual percentage reduces the total saving.
        rows.append(Comparison("new", Fraction(0), Fraction(10)))
        self.assertEqual(
            contract_row("budget", rows)[4:],
            ["-80", "-16%", 2, 0, 1, "2/0/1"],
        )
        self.assertEqual(contract_row("zero", rows[-1:])[5], "n/a")

    def test_small_percent_savings_can_cover_a_large_percent_loss(self):
        rows = [Comparison("cheap", Fraction(1), Fraction(3)),
                Comparison("expensive", Fraction(999), Fraction(947))]
        self.assertEqual(contract_row("cpu", rows)[2:6], ["1000", "950", "-50", "-5%"])

    def test_call_totals_with_different_method_counts_and_exclusions(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "pairs.tsv").write_text("a\texamples/a.rt\ta.rs\nb\tb.rt\tb.rs\n")
            selected = [(g, m, str(i)) for i, (g, m) in enumerate(
                [("a","first"), ("a","second"), ("b","only"), ("b","omitted")])]
            (root / "rpc-inputs.tsv").write_text("".join("\t".join(s)+"\n" for s in selected))
            rows = [dict(guest=g, method=m, request=q, ledger=17, status="matched",
                         rust=dict(instructions=120, writeBytes=0),
                         rattle=dict(instructions=60 if g == "a" else 120, writeBytes=0))
                    for g, m, q in selected]
            rows[-1]["status"] = "error"
            rows[-1]["rattle"]["instructions"] = 5000
            rows[0]["rust"]["memoryBytes"] = 20
            path = root / "results.jsonl"
            path.write_text("".join(json.dumps(r)+"\n" for r in rows))
            summarize(root)
            report = (root / "report.md").read_text()
            instructions = next(line for line in report.splitlines()
                                if "instructions (RPC budget)" in line and "360" in line)
            self.assertIn("1/1 applications contributed 2/2 methods", report)
            self.assertIn("-50%", report.split("## Application examples")[1].split("## Matched method")[0])
            self.assertIn("| 360 | 240 | -120 | -33.3333333333% |", instructions)
            with (root / "by-contract.csv").open() as f:
                table = list(csv.DictReader(f))
            self.assertTrue(all(r["pairedMethods"] == "0" for r in table if r["metric"] == "memoryBytes"))
            # Stock captures may have a network manifest or predate it. Both
            # retain the legacy labels and allow a one-sided cost field.
            self.assertNotIn("Measurement provenance", report)
            self.assertIn("| memoryBytes | 0 | 1 | 0 | 2 | 0/0/0 |", report)
            self.assertIn("Memory is available only if RPC reports bytes", report)
            previous = [(root / name).read_bytes() for name in ("report.md", "by-contract.csv")]
            (root / "network.json").write_text('{"network": {"protocolVersion": 30}}')
            summarize(root)
            self.assertEqual(previous, [(root / name).read_bytes()
                                        for name in ("report.md", "by-contract.csv")])
            original = path.read_text()
            for bad in [original + original, original.splitlines()[0], original.replace('"request": "1"', '"request": "0"')]:
                path.write_text(bad)
                with self.assertRaises(ValueError):
                    summarize(root)


class PreflightSummaryTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / "network.json").write_text('{"meterSource":"stellar-rpc-preflight-v1"}')
        (self.root / "pairs.tsv").write_text("a\texamples/a.rt\ta.rs\nb\tb.rt\tb.rs\n")
        self.rows = []
        for guest, method, cpu, memory in [
            ("a", "first", (40, 0), (200, 100)),
            ("a", "second", (60, 60), (400, 200)),
            ("b", "only", (110, 110), (100, 150)),
        ]:
            self.rows.append(dict(
                guest=guest, method=method, request=method, ledger=17, status="matched",
                rust=dict(instructions=120, cpuInsns=cpu[0], memoryBytes=memory[0]),
                rattle=dict(instructions=60 if guest == "a" else 120,
                            cpuInsns=cpu[1], memoryBytes=memory[1]),
            ))
        # An excluded result does not provide usable counters for either side.
        self.rows.append(dict(guest="b", method="omitted", request="omitted", status="error"))
        (self.root / "rpc-inputs.tsv").write_text("".join(
            f"{r['guest']}\t{r['method']}\t{r['request']}\n" for r in self.rows))

    def report(self):
        (self.root / "results.jsonl").write_text("".join(json.dumps(r) + "\n" for r in self.rows))
        summarize(self.root)
        return (self.root / "report.md").read_text()

    def test_resource_weights_are_independent_of_each_other_and_of_budgets(self):
        report = self.report()
        self.assertIn("## Measurement provenance", report)
        self.assertIn("stellar-rpc-preflight-v1", report)
        self.assertIn("Stock Stellar RPC omits these counters", report)
        self.assertIn("No measured invocation was submitted or applied", report)
        self.assertNotIn("Memory is available only if RPC reports bytes", report)
        self.assertIn("| instructions (RPC budget) | 2 | 360 | 240 | -120 | -33.3333333333% |", report)
        self.assertIn("| cpuInsns (metered CPU in simulation) | 2 | 210 | 170 | -40 | -19.0476190476% |", report)
        self.assertIn("| memoryBytes (sum of metered peaks) | 2 | 700 | 450 | -250 | -35.7142857143% |", report)
        self.assertIn("| cpuInsns (metered CPU in simulation) | 3 | 0 | 0 | 0 | 1/2/0 |", report)
        with (self.root / "by-contract.csv").open() as f:
            rows = {(r["guest"], r["metric"]): r for r in csv.DictReader(f)}
        self.assertEqual(rows["a", "cpuInsns"]["rattleMean"], "30")
        self.assertEqual(rows["a", "cpuInsns"]["rustTotal"], "100")
        self.assertEqual(rows["a", "cpuInsns"]["rattleTotal"], "60")
        self.assertEqual(rows["a", "cpuInsns"]["totalDelta"], "-40")
        self.assertEqual(rows["a", "memoryBytes"]["pairedMethods"], "2")
        self.assertEqual(rows["b", "memoryBytes"]["rattleResult"], "loss")

    def test_each_matched_side_requires_both_meters_and_its_own_budget(self):
        for side in ("rust", "rattle"):
            values = self.rows[1][side]
            for field in ("cpuInsns", "memoryBytes", "instructions"):
                with self.subTest(side=side, field=field):
                    previous = values.pop(field)
                    with self.assertRaisesRegex(ValueError, f"missing {side}.{field}"):
                        self.report()
                    values[field] = 0.5
                    with self.assertRaisesRegex(ValueError, f"invalid {side}.{field}"):
                        self.report()
                    values[field] = previous
            previous = values["cpuInsns"]
            values["cpuInsns"] = values["instructions"] + 1
            with self.assertRaisesRegex(ValueError, f"{side}.cpuInsns exceeds {side}.instructions"):
                self.report()
            values["cpuInsns"] = previous

    def test_conflicting_counter_values_cannot_overwrite_each_other(self):
        raw = "".join(json.dumps(r) + "\n" for r in self.rows)
        for field in ("cpuInsns", "memoryBytes"):
            with self.subTest(field=field):
                conflict = raw.replace(f'"{field}":', f'"{field}": 1, "{field}":', 1)
                (self.root / "results.jsonl").write_text(conflict)
                with self.assertRaisesRegex(ValueError, f"duplicate JSON key '{field}'"):
                    summarize(self.root)

    def test_invalid_or_conflicting_provenance_does_not_fall_back_to_stock(self):
        for manifest in [
            '{"meterSource":null}',
            '{"meterSource":"other"}',
            '{"meterSource":"stellar-rpc-preflight-v1","meterSource":"other"}',
        ]:
            with self.subTest(manifest=manifest):
                (self.root / "network.json").write_text(manifest)
                with self.assertRaisesRegex(ValueError, "meterSource"):
                    self.report()


if __name__ == "__main__":
    unittest.main()
