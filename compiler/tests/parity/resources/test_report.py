"""Regression checks for resource aggregation, pairing and report snapshots."""

import csv
import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import observations as stats
import report


def write(path, fields, rows):
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=fields, restval=0)
        writer.writeheader()
        writer.writerows(rows)


def invocation(method, sample, rust, rattle):
    return {
        "guest": "counter", "method": method, "success": "true",
        "request_sha256": stats.sha(sample.encode()),
        "ledger_sha256": stats.sha(b"ledger:" + sample.encode()),
        "auth_mode": "recording", "simulation_success": "true",
        "rust_cpu": rust, "rattle_cpu": rattle,
        "rust_simulation_cpu": rust + 2, "rattle_simulation_cpu": rattle + 2,
        # Two rounded components trade a stroop in opposite directions.
        "rust_writes": 1, "rattle_writes": 1,
        "rust_disk_reads": 1, "rattle_disk_reads": 1,
        "rust_write_bytes": 5, "rattle_write_bytes": 6,
        "rust_disk_read_bytes": 3, "rattle_disk_read_bytes": 2,
        "rust_fee_total": 5634, "rattle_fee_total": 5634,
        "rust_fee_instructions": 1, "rattle_fee_instructions": 1,
        "rust_fee_disk_read_entries": 3126, "rattle_fee_disk_read_entries": 3126,
        "rust_fee_write_entries": 2500, "rattle_fee_write_entries": 2500,
        "rust_fee_disk_read_bytes": 2, "rattle_fee_disk_read_bytes": 1,
        "rust_fee_write_bytes": 5, "rattle_fee_write_bytes": 6,
    }


def charge(key, cpu, candidate):
    return {
        "guest": "counter", "method": "inc", "success": "true",
        "auth_mode": "recording", "simulation_success": "true",
        "cost_type": key, "calls": 2, "rust_cpu": cpu, "rattle_cpu": candidate,
        "rust_iterations": int(cpu != 0), "rattle_iterations": int(candidate != 0),
    }


class Resources(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.path = self.root / stats.SUITES["parity"]
        wasm = b"\0asm\x01\0\0\0"
        self.paths = stats.module_paths("parity", "counter")
        for file in self.paths:
            dest = self.path / file
            dest.parent.mkdir(parents=True)
            dest.write_bytes(wasm)
        hashes = [f"{stats.sha(wasm)}  {path}" for path in self.paths]
        (self.path / "sha256.txt").write_text("\n".join(hashes) + "\n")
        write(self.path / "sizes.csv", ["guest", "rust_bytes", "rattle_bytes"],
              [{"guest": "counter", "rust_bytes": 8, "rattle_bytes": 8}])
        (self.path / "compiler.sha256").write_text(stats.sha(b"v0"))
        self.children = []
        self.calls = [invocation("inc", "a", 100, 60), invocation("inc", "b", 50, 52)]
        self.costs = [charge("WasmInsnExec", 154, 99), charge("DispatchHostFunction", 0, 17)]
        self.save()

    def save(self):
        for row in self.calls:
            for side in stats.SIDES:
                for unit in ("cpu", "memory"):
                    row[side + "_sdk_" + unit] = row.get(side + "_" + unit, 0)
        keys = ["guest", "method", "success", "request_sha256"]
        simulation = ["auth_mode", "simulation_success"]
        write(self.path / "invocations.csv", keys + ["ledger_sha256"] + simulation + stats.columns(stats.METRICS),
              self.calls)
        write(self.path / "subcalls.csv", keys + ["invocation", "path", "callee"]
              + stats.columns(stats.DIRECT), self.children)
        path = ["guest", "method", "success"] + simulation
        direct = {}
        for row in self.calls:
            group = tuple(row[k] for k in path)
            item = direct.setdefault(group, dict(zip(path, group), meter="sdk",
                                           cost_type="WasmInsnExec", calls=0))
            item["calls"] += 1
            for side in stats.SIDES:
                for key in ("cpu", "memory"):
                    name = side + "_" + key
                    item[name] = item.get(name, 0) + row.get(name, 0)
                item[side + "_iterations"] = 1
        self.direct = list(direct.values())
        self.save_profiles()

    def save_profiles(self):
        keys = ["guest", "method", "success", "auth_mode", "simulation_success",
                "meter", "cost_type", "calls"]
        rows = self.direct + [dict(row, meter="simulation") for row in self.costs]
        write(self.path / "costs.csv", keys + stats.columns(stats.COSTS), rows)

    def suite(self):
        return report.Suite("parity", self.path)

    def compare(self, name, before=None):
        directory = self.root / name
        directory.mkdir()
        report.run(self.root, directory, ["parity"], before)
        return directory

    def test_shared_delegate_is_bound_to_both_measurements(self):
        # Exercise the real archive and comparison paths on an account fixture.
        for item in self.path.rglob("*"):
            if item.name.endswith((".csv", ".txt")):
                item.write_text(item.read_text().replace("counter", "account"))
        for path in self.paths:
            (self.path / path).rename(self.path / path.replace("counter", "account"))
        with self.assertRaisesRegex(ValueError, "missing shared Rust delegate"):
            self.compare("missing")
        support = self.path / "support"
        support.mkdir()
        module = support / "support_delegate.wasm"
        receipt = support / "sha256.txt"

        def record():
            receipt.write_text(f"{stats.sha(module.read_bytes())}  {module.name}\n")

        module.write_bytes(b"\0asm\1\0\0\0")
        record()
        snapshot = self.compare("with-delegate")
        self.assertEqual((snapshot / "parity/support" / module.name).read_bytes(),
                         module.read_bytes())
        self.compare("unchanged", snapshot)
        module.write_bytes(module.read_bytes() + b"\0\1\0")
        with self.assertRaisesRegex(ValueError, "delegate changed"):
            self.compare("damaged")
        record()
        with self.assertRaisesRegex(ValueError, "Rust reference delegate changed"):
            self.compare("other", snapshot)
        self.assertEqual(report.delegate_inputs("stellar", {"modular_account"}),
                         report.delegate_inputs("migration", {"account"}))
        self.assertFalse(report.delegate_inputs("pace", {"account"}))

    def test_tradeoffs_retain_cross_metric_correlation_within_each_call(self):
        directory = self.compare("mixed")
        with (directory / "tradeoffs.csv").open() as stream:
            rows = list(csv.DictReader(stream))
        self.assertEqual(len(rows), 2)
        by_cpu = {"cpu" in r["lower_fields"].split(): r for r in rows}
        self.assertTrue(all(r["result"] == "mixed" and r["calls"] == "1" for r in rows))
        self.assertIn("fee_write_bytes", by_cpu[True]["higher_fields"].split())
        self.assertIn("fee_disk_read_bytes", by_cpu[False]["lower_fields"].split())
        self.assertIn("simulation_cpu", by_cpu[False]["higher_fields"].split())

        # Align all three fee and byte differences. CPU now determines
        # which request is more expensive and which is cheaper.
        for call in self.calls:
            for field in ("write_bytes", "disk_read_bytes", "fee_write_bytes", "fee_disk_read_bytes"):
                call["rattle_" + field] = call["rust_" + field]
        self.save()
        self.assertEqual(self.suite().distribution.results, {"lower": 1, "higher": 1})
        self.calls[0].update(rattle_cpu=100, rattle_simulation_cpu=102)
        self.costs[0]["rattle_cpu"] += 40
        self.save()
        self.assertEqual(self.suite().distribution.results, {"equal": 1, "higher": 1})

    def test_invocation_budget_checks_individual_calls_and_keeps_the_report(self):
        bad = self.root / "raised"
        bad.mkdir()
        # Both calls have an increase, in part hidden by the identical
        # total fee and the lower sum of CPU instructions.
        with self.assertRaisesRegex(ValueError, r"parity .*2 of 2 calls.*tradeoffs.csv"):
            report.run(self.root, bad, ["parity"], check_budget=True)
        budget = json.loads((bad / "manifest.json").read_text())["invocation_budget"]
        self.assertEqual(budget, {
            "requested": True, "would_pass": False, "fields": 43,
            "suites": {"parity": {"calls": 2, "calls_above_rust": 2, "would_pass": False}},
        })
        text = (bad / "report.md").read_text()
        self.assertIn("was requested", text)
        self.assertIn("would fail", text)
        self.assertIn("| parity | 2 | 2 | No |", text)
        self.assertTrue((bad / "tradeoffs.csv").is_file())

        for call in self.calls:
            for field in ("write_bytes", "disk_read_bytes", "fee_write_bytes", "fee_disk_read_bytes"):
                call["rattle_" + field] = call["rust_" + field]
        self.save()
        self.assertEqual(report.invocation_increases(self.suite()), 1)
        # Only the second call is now higher, on two fields. Keep this
        # workload as a separate suite while parity improves further.
        prior = self.compare("one-higher")
        shutil.copytree(prior / "parity", self.root / stats.SUITES["migration"])
        self.calls[1].update(rattle_cpu=44, rattle_simulation_cpu=46)
        self.costs[0]["rattle_cpu"] -= 8
        self.save()
        self.assertEqual(report.invocation_increases(self.suite()), 0)
        good = self.root / "within"
        good.mkdir()
        report.run(self.root, good, ["parity"], check_budget=True)
        self.assertIn("would pass", (good / "report.md").read_text())
        budget = json.loads((good / "manifest.json").read_text())["invocation_budget"]
        self.assertTrue(budget["requested"] and budget["would_pass"])

        advisory = self.root / "advisory"
        advisory.mkdir()
        report.run(self.root, advisory, ["migration", "parity"])
        budget = json.loads((advisory / "manifest.json").read_text())["invocation_budget"]
        self.assertFalse(budget["requested"])
        self.assertFalse(budget["would_pass"])
        self.assertEqual(budget["suites"], {
            "migration": {"calls": 2, "calls_above_rust": 1, "would_pass": False},
            "parity": {"calls": 2, "calls_above_rust": 0, "would_pass": True},
        })
        text = (advisory / "report.md").read_text()
        self.assertIn("was not requested", text)
        self.assertIn("would fail", text)
        self.assertIn("| migration | 2 | 1 | No |", text)
        self.assertIn("| parity | 2 | 0 | Yes |", text)

    def test_format_five_baseline_without_budget_uses_measured_calls(self):
        before = self.compare("original")
        manifest = before / "manifest.json"
        old = json.loads(manifest.read_text())
        del old["invocation_budget"]
        manifest.write_text(json.dumps(old))
        after = self.compare("new", before)
        current = json.loads((after / "manifest.json").read_text())
        self.assertEqual(current["compared_with"], stats.sha(manifest.read_bytes()))
        self.assertEqual(current["invocation_budget"]["suites"]["parity"]["calls_above_rust"], 2)
        for filename in ("report.md", "explore.html"):
            text = (after / filename).read_text()
            self.assertIn("companion contracts are already installed", text)
            self.assertIn("nested calls", text)

    def test_percentiles_pair_the_calls_before_ranking(self):
        # Invert the order on the two sides to distinguish a percentile
        # of differences from a difference of percentiles.
        self.calls[0]["rattle_cpu"], self.calls[1]["rattle_cpu"] = 52, 60
        self.save()
        directory = self.compare("ranks")
        with (directory / "distribution.csv").open() as stream:
            rows = {r["series"]: r for r in csv.DictReader(stream)
                    if r["outcome"] == "all" and r["metric"] == "cpu"}
        self.assertEqual(rows["rust"]["p50"], "50")
        self.assertEqual(rows["rattle"]["p50"], "52")
        self.assertEqual(rows["delta"]["p50"], "-48")
        self.assertEqual(rows["delta"]["p95"], "10")
        self.assertEqual(rows["delta"]["p100"], "10")

    def test_post_check_costs_cannot_determine_invocation_savings_or_fees(self):
        entry = self.calls[0]
        entry["rattle_sdk_cpu"] += 27500
        entry["rattle_sdk_memory"] = 200000
        self.direct[0].update(rattle_cpu=27612, rattle_memory=200000)
        sheet = self.path / "invocations.csv"
        with sheet.open() as stream:
            fields = next(csv.reader(stream))
        write(sheet, fields, self.calls)
        self.save_profiles()
        suite = self.suite()
        self.assertEqual(suite.total.metrics["cpu"].rattle, 112)
        self.assertEqual(suite.total.metrics["sdk_cpu"].rattle, 27612)
        self.assertEqual(suite.total.metrics["fee_total"].equal, 2)
        self.assertTrue(all("sdk_" not in str(row) for row in suite.distribution.patterns))
        self.assertEqual(suite.distribution.results["mixed"], 2)
        text = (self.compare("post_check") / "report.md").read_text()
        self.assertIn("Across the 43 resource and fee fields", text)
        entry["rattle_sdk_cpu"] = 0
        write(sheet, fields, self.calls)
        with self.assertRaisesRegex(ValueError, "below the invocation meter"):
            self.suite()

    def test_the_two_meters_cannot_pay_each_others_charges(self):
        self.assertEqual(self.suite().charges["sdk", "WasmInsnExec"]["rust_cpu"], 150)
        for change, message in [
            (dict(rust_cpu=151), "sdk CPU profile mismatch"),
            (dict(meter="test"), "invalid meter"),
            (dict(meter="simulation"), "duplicate"),
        ]:
            with self.subTest(change=change):
                self.save()
                self.direct[0].update(change)
                self.save_profiles()
                with self.assertRaisesRegex(ValueError, message):
                    self.suite()
        self.save()
        self.direct.clear()
        self.save_profiles()
        with self.assertRaisesRegex(ValueError, "sdk CPU profile mismatch"):
            self.suite()

    def test_previously_observed_direct_reference_profile_is_binding(self):
        before = self.compare("before")
        self.direct[0]["cost_type"] = "MemAlloc"
        self.save_profiles()
        with self.assertRaisesRegex(ValueError, "charges"):
            self.compare("after", before)

    def test_simulated_rent_distinguishes_lifetime_from_size(self):
        self.assertEqual(len(stats.METRICS), 45)
        for kind in ("code", "persistent", "temporary"):
            prefix = "rattle_simulation_" + kind + "_rent_"
            self.calls[0][prefix + "ledger_bytes"] = 127000
            self.save()
            with self.assertRaisesRegex(ValueError, "rent without a change"):
                self.suite()
            self.calls[0][prefix + "entries"] = 1
            self.save()
            with self.assertRaisesRegex(ValueError, "missing size"):
                self.suite()
            self.calls[0][prefix + "bytes"] = 127
            self.save()
            self.assertEqual(self.suite().total.metrics[
                "simulation_" + kind + "_rent_ledger_bytes"].rattle, 127000)

    def test_method_profile_keeps_removed_cost_types_and_path_identity(self):
        before = self.compare("before")
        self.costs.pop()
        self.costs[0]["rattle_cpu"] += 17
        self.save()
        directory = self.compare("after", before)
        with (directory / "method_charges.csv").open() as stream:
            rows = {r["cost_type"]: r for r in csv.DictReader(stream) if r["meter"] == "simulation"}
        removed = rows["DispatchHostFunction"]
        self.assertEqual(removed["change_cpu"], "-17")
        self.assertEqual(removed["calls"], "2")
        self.assertEqual(removed["method"], "inc")
        self.assertEqual(removed["auth_mode"], "recording")
        self.assertEqual(rows["WasmInsnExec"]["delta_cpu"], "-38")
        self.assertIn("Largest simulation CPU increases", (before / "report.md").read_text())

    def test_cumulative_wasm_bytes_are_distinct_from_both_peaks_and_host_charges(self):
        self.calls[0].update(rust_memory=103, rust_simulation_memory=105,
                             rust_wasm_alloc_bytes=131072, rust_simulation_wasm_alloc_bytes=65536)
        self.costs[0].update(rust_memory=115)
        self.save()
        metrics = self.suite().total.metrics
        self.assertEqual(metrics["memory"].rust, 103)
        self.assertEqual(metrics["simulation_memory"].rust, 105)
        self.assertEqual(metrics["wasm_alloc_bytes"].rust, 131072)
        self.assertEqual(metrics["simulation_wasm_alloc_bytes"].rust, 65536)
        self.costs[0]["rust_memory"] = 104
        self.save()
        with self.assertRaisesRegex(ValueError, "memory charges below sum of peaks"):
            self.suite()

    def test_unobserved_side_must_be_zero_for_each_cost_type(self):
        for name in ("cpu", "memory", "inputs"):
            with self.subTest(name=name):
                self.costs[1]["rust_" + name] = 1
                self.save()
                with self.assertRaisesRegex(ValueError, "rust charge without iterations"):
                    self.suite()
                self.costs[1]["rust_" + name] = 0

    def test_offline_view_keeps_integer_precision_paths_and_prior_values(self):
        # A large footprint can exceed the exact integer range of JS Number.
        # Guest names are constrained, but method labels are data too.
        key = "temporary_rent_ledger_bytes"
        large = 2**54 + 1
        method = "x</script><script>example & more"
        for row in self.costs + self.calls:
            row["method"] = method
        # Both inputs saturate the SDK's ledger-byte product before
        # rounding, so the one-byte delta leaves estimated rent unchanged.
        increment = 1024 * 2430
        saturated = ((1 << 63) - 1 + increment - 1) // increment
        for side in stats.SIDES:
            self.calls[0][side + "_" + key] = large
            self.calls[0][side + "_fee_temporary_entry_rent"] = saturated
            self.calls[0][side + "_fee_total"] += saturated
        self.save()
        before = self.compare("original")
        self.calls[0]["rattle_" + key] = large + 1
        self.save()
        directory = self.compare("current", before)
        html = (directory / "explore.html").read_text()
        self.assertNotIn(method, html)
        raw = html.split('id="results">')[1].split("</script>")[0]
        data = json.loads(raw)
        self.assertTrue(data["previous"])
        results = data["suites"]["parity"]
        (call,) = results["calls"]
        self.assertEqual(call[:6], ["counter", method, "success", "recording", "success", 2])
        self.assertEqual(call[-1][key], [str(large), str(large + 1), str(large), 0, 1, "1"])
        self.assertEqual(call[-1]["cpu"], ["150", "112", "112", 1, 1, "2"])
        self.assertEqual(results["modules"][0][-1]["bytes"][:3], ["8", "8", "8"])
        self.assertEqual(len(results["charges"]["simulation"]), 2)
        self.assertEqual(results["paths"], [call[:6]])
        self.assertEqual(results["by_cost"]["sdk"]["WasmInsnExec"],
                         [[0, "150", "112", "112", "0", "0", "0"]])
        self.assertEqual(results["by_cost"]["simulation"]["WasmInsnExec"],
                         [[0, "154", "99", "99", "0", "0", "0"]])
        self.assertNotIn("<!--REPORT-->", html)
        self.assertIn("[Explore these results offline]", (directory / "report.md").read_text())

    def test_initial_memory_is_separate_from_file_bytes_and_invocation_cost(self):
        def install(rust, rattle):
            hashes, sizes = [], []
            for path, pages in zip(self.paths, (rust, rattle)):
                data = b"\0asm\x01\0\0\0" + bytes([5, 3, 1, 0, pages])
                (self.path / path).write_bytes(data)
                hashes.append(f"{stats.sha(data)}  {path}")
                sizes.append(len(data))
            (self.path / "sha256.txt").write_text("\n".join(hashes) + "\n")
            write(self.path / "sizes.csv", ["guest", "rust_bytes", "rattle_bytes"],
                  [{"guest": "counter", "rust_bytes": sizes[0], "rattle_bytes": sizes[1]}])
        empty = self.compare("empty")
        with (empty / "memory.csv").open() as source:
            row = next(csv.DictReader(source))
            self.assertEqual((row["rust_origin"], row["rust_initial_pages"]), ("absent", ""))
        install(17, 2)
        first = self.compare("first")
        install(17, 0)
        current = self.compare("current", first)
        with (current / "memory.csv").open() as source:
            row = next(csv.DictReader(source))
        self.assertEqual(row["rust_initial_bytes"], str(17 * 65536))
        self.assertEqual(row["rattle_initial_pages"], "0")
        self.assertEqual(row["rattle_origin"], "defined")
        self.assertEqual(row["rattle_maximum_pages"], "")
        self.assertEqual(row["change_pages"], "-2")
        self.assertEqual(row["rust_memory_section_bytes"], "5")

    def test_one_regression_is_visible_even_with_a_lower_total(self):
        total = self.suite().total
        self.assertEqual(total.calls, 2)
        self.assertEqual(total.metrics["cpu"], stats.Metric(150, 112, 1, 0, 1, 100, 60, 2))
        self.assertEqual(total.metrics["fee_total"].equal, 2)
        self.assertEqual(total.metrics["fee_write_bytes"].higher, 2)
        self.assertEqual(report.percent(0, 9), "")
        self.assertEqual(report.percent(80, 100), "-25.000")

    def test_direct_rejections_keep_their_simulation_results_and_auth_modes(self):
        for i, (mode, simulated) in enumerate([
            ("recording", "true"), ("recording", "false"), ("enforcing", "false"),
        ]):
            detail = dict(success="false", auth_mode=mode, simulation_success=simulated)
            row = dict(invocation("inc", str(i), 12 + i, 7 + i), **detail)
            if simulated == "true":
                row.update(rust_simulation_output_bytes=120, rattle_simulation_output_bytes=120)
            self.calls.append(row)
            self.costs.append(dict(charge("WasmInsnExec", 14 + i, 9 + i), calls=1, **detail))
        self.save()
        directory = self.compare("split")
        with (directory / "outcomes.csv").open() as stream:
            rows = list(csv.DictReader(stream))
        self.assertEqual(len(rows), 4 * 45)
        keys = ("direct_outcome", "auth_mode", "simulation_outcome")
        totals = {tuple(r[k] for k in keys): (r["samples"], r["rust"], r["rattle"])
                  for r in rows if r["metric"] == "simulation_cpu"}
        self.assertEqual(totals, {
            ("success", "recording", "success"): ("2", "154", "116"),
            ("rejection", "recording", "success"): ("1", "14", "9"),
            ("rejection", "recording", "rejection"): ("1", "15", "10"),
            ("rejection", "enforcing", "rejection"): ("1", "16", "11"),
        })
        with (directory / "summary.csv").open() as stream:
            rejected = next(r for r in csv.DictReader(stream) if r["metric"] == "simulation_cpu"
                            and r["outcome"] == "rejection")
            self.assertEqual((rejected["samples"], rejected["rust"]), ("3", "45"))
        with (directory / "charges_by_outcome.csv").open() as stream:
            charges = [r for r in csv.DictReader(stream) if r["meter"] == "simulation"]
        self.assertEqual(len(charges), 5)
        for key, (count, rust, rattle) in totals.items():
            selected = [r for r in charges if tuple(r[k] for k in keys) == key]
            self.assertEqual({r["calls"] for r in selected}, {count})
            self.assertEqual(sum(int(r["rust_cpu"]) for r in selected), int(rust))
            self.assertEqual(sum(int(r["rattle_cpu"]) for r in selected), int(rattle))
        self.assertIn("successful simulation totaled 1", (directory / "report.md").read_text())
        # Moving a charge to the opposite outcome keeps the old direct
        # total intact. The per-outcome CPU reconciliation must catch it.
        self.costs[2]["rust_cpu"], self.costs[3]["rust_cpu"] = 15, 14
        self.save()
        with self.assertRaisesRegex(ValueError, "CPU profile mismatch"):
            self.suite()

    def test_auth_and_simulation_outcome_are_part_of_the_reference(self):
        for row in self.calls + self.costs:
            row.update(success="false")
        self.save()
        before = self.suite()
        for field, altered, original in [
            ("auth_mode", "enforcing", "recording"), ("simulation_success", "false", "true"),
        ]:
            for row in self.calls + self.costs:
                row[field] = altered
            self.save()
            with self.assertRaisesRegex(ValueError, "reference calls"):
                self.suite().match(before)
            for row in self.calls + self.costs:
                row[field] = original

    def test_same_request_on_different_simulation_paths_is_not_ranked_together(self):
        self.calls = []
        self.costs = []
        for simulated, cpu in [("true", 60), ("false", 52)]:
            path = dict(success="false", simulation_success=simulated)
            self.calls.append(dict(invocation("inc", "a", 100, cpu), **path))
            self.costs.append(dict(charge("WasmInsnExec", 102, cpu + 2), calls=1, **path))
        self.save()
        baseline = self.compare("two-paths")
        self.calls[0]["rattle_cpu"], self.calls[1]["rattle_cpu"] = 52, 60
        delta = self.compare_cpu(baseline)
        self.assertEqual(delta["change"], "0")
        self.assertEqual(delta["repeated"], "0")
        self.assertEqual(delta["worst_increase"], "8")

    def test_inconsistent_measurement_channels_are_rejected(self):
        for row, change, reason in [
            (self.calls[0], dict(auth_mode="other"), "invalid auth mode"),
            (self.calls[0], dict(simulation_success="False"), "invalid outcome"),
            (self.calls[0], dict(simulation_success="false"), "direct success"),
            (self.costs[0], dict(simulation_success="false"), "unknown profile"),
            (self.costs[0], dict(auth_mode="enforcing"), "unknown profile"),
            (self.costs[0], dict(auth_mode="unknown"), "invalid auth mode"),
            (self.calls[0], dict(success="false", simulation_success="false",
                                 rattle_simulation_write_bytes=1), "failed simulation"),
        ]:
            with self.subTest(change=change):
                original = row.copy()
                row.update(change)
                self.save()
                with self.assertRaisesRegex(ValueError, reason):
                    self.suite()
                row.clear()
                row.update(original)

    def test_reordering_is_harmless_and_candidate_only_trackers_can_disappear(self):
        before = self.compare("baseline")
        self.calls.reverse()
        self.calls[0]["rattle_cpu"] = 42
        self.calls[0]["rattle_simulation_cpu"] = 44
        self.costs = [charge("WasmInsnExec", 154, 106)]
        self.save()
        now = self.compare("latest", before)
        with (now / "summary.csv").open() as stream:
            cpu = next(r for r in csv.DictReader(stream) if r["metric"] == "cpu")
        self.assertEqual(cpu["change"], "-10")
        with (now / "charges.csv").open() as stream:
            dispatch = next(r for r in csv.DictReader(stream)
                            if r["cost_type"] == "DispatchHostFunction")
        self.assertEqual(dispatch["change_cpu"], "-17")
        with (now / "charges_by_outcome.csv").open() as stream:
            dispatch = next(r for r in csv.DictReader(stream)
                            if r["cost_type"] == "DispatchHostFunction")
            self.assertEqual(dispatch["change_cpu"], "-17")
            self.assertEqual(dispatch["percent_cpu_saved"], "")
            self.assertEqual(dispatch["percent_memory_saved"], "")
        self.assertTrue((now / "manifest.json").exists())

    def compare_cpu(self, before):
        self.save()
        after = self.compare("after", before)
        with (after / "changes.csv").open() as stream:
            return next(row for row in csv.DictReader(stream) if row["metric"] == "cpu")

    def test_input_regression_hidden_in_a_flat_total(self):
        # Same request on two different states, with distinct reference costs.
        self.calls[1]["request_sha256"] = self.calls[0]["request_sha256"]
        self.save()
        before = self.compare("before")
        self.calls[0]["rattle_cpu"], self.calls[1]["rattle_cpu"] = 52, 60
        self.calls.reverse()
        cpu = self.compare_cpu(before)
        self.assertEqual(cpu["change"], "0")
        self.assertEqual(cpu["worst_increase"], "8")
        self.assertEqual(cpu["repeated"], "0")
        self.assertEqual(cpu["higher"], "1")
        self.assertEqual(cpu["lower"], "1")
        self.assertEqual(cpu["request_sha256"], stats.sha(b"a"))

        self.assertEqual(cpu["ledger_sha256"], stats.sha(b"ledger:b"))

    def test_same_request_and_reference_cost_on_different_ledgers_remains_separate(self):
        self.calls[1] = invocation("inc", "a", 100, 52)
        self.calls[1]["ledger_sha256"] = stats.sha(b"other ledger")
        self.costs[0]["rust_cpu"] = 204
        self.save()
        before = self.compare("before")
        self.calls[0]["rattle_cpu"], self.calls[1]["rattle_cpu"] = 52, 60
        cpu = self.compare_cpu(before)
        self.assertEqual(cpu["repeated"], "0")
        self.assertEqual(cpu["worst_increase"], "8")
        self.assertEqual(cpu["ledger_sha256"], stats.sha(b"other ledger"))
        self.calls[1]["ledger_sha256"] = stats.sha(b"changed")
        self.save()
        with self.assertRaisesRegex(ValueError, "reference calls"):
            self.compare("bad state", before)
        self.calls[1]["ledger_sha256"] = "truncated"
        self.save()
        with self.assertRaisesRegex(ValueError, "invalid ledger"):
            self.suite()

    def test_repeated_inputs_compare_sorted_costs_independently(self):
        self.calls[1] = invocation("inc", "a", 100, 52)
        self.costs[0]["rust_cpu"] = 204
        self.save()
        before = self.compare("before")
        self.calls[0]["rattle_cpu"], self.calls[1]["rattle_cpu"] = 51, 61
        cpu = self.compare_cpu(before)
        self.assertEqual(cpu["repeated"], "2")
        self.assertEqual(cpu["worst_increase"], "1")
        self.assertEqual(cpu["higher"], "1")
        self.assertEqual(cpu["lower"], "1")

    def test_equal_totals_do_not_mask_a_changed_request_or_reference(self):
        before = self.suite()
        self.calls[0]["request_sha256"] = stats.sha(b"c")
        self.save()
        with self.assertRaisesRegex(ValueError, "reference calls"):
            self.suite().match(before)
        self.calls[0]["request_sha256"] = stats.sha(b"a")
        self.calls[0]["rust_cpu"], self.calls[1]["rust_cpu"] = 50, 100
        self.save()
        with self.assertRaisesRegex(ValueError, "reference calls"):
            self.suite().match(before)

    def child(self, path="0"):
        return {
            "guest": "counter", "method": "inc", "success": "true",
            "invocation": 1, "path": path, "request_sha256": stats.sha(b"a"),
            "callee": "InvokeContract(contract%2C%20method)", "rust_cpu": 45,
            "rattle_cpu": 18, "rust_write_bytes": -23, "rattle_write_bytes": -30,
        }

    def test_children_are_signed_and_do_not_reprice_the_root(self):
        self.children = [self.child(), self.child("0.0")]
        self.save()
        before = self.compare("baseline")
        self.calls.reverse()
        self.children.reverse()
        for child in self.children:
            child.update(invocation=2, rattle_cpu=16)
        self.save()
        directory = self.compare("second", before)
        with (directory / "subcalls.csv").open() as stream:
            rows = list(csv.DictReader(stream))
        self.assertEqual([r["change"] for r in rows if r["metric"] == "cpu"], ["-2", "-2"])
        writes = [r for r in rows if r["metric"] == "write_bytes"]
        self.assertEqual([r["rust_peak"] for r in writes], ["-23", "-23"])
        self.assertEqual(writes[0]["percent_saved"], "")
        self.assertEqual(self.suite().total.metrics["cpu"].rust, 150)

    def test_subcalls_preserve_reference_identity_and_cost(self):
        self.children = [self.child()]
        self.save()
        old = self.suite()
        for field, value in [("rust_cpu", 46), ("callee", "another")]:
            self.children = [{**self.child(), field: value}]
            self.save()
            with self.assertRaisesRegex(ValueError, "reference children"):
                self.suite().match(old)

    def test_missing_or_duplicate_nested_nodes_are_rejected(self):
        for children, error in [
            ([self.child(), self.child()], "duplicate subcall"),
            ([self.child("0.0")], "no parent"),
            ([self.child("1")], "indices have gaps"),
            ([self.child("00")], "noncanonical"),
            ([dict(self.child(), rust_cpu="-1.2")], "invalid resource delta"),
            ([dict(self.child(), invocation=2)], "disagrees with root"),
            ([dict(self.child(), invocation=3)], "unknown root"),
        ]:
            self.children = children
            self.save()
            with self.assertRaisesRegex(ValueError, error):
                self.suite()

    def test_a_rebuild_between_measurements_is_detected(self):
        (self.path / "compiler.sha256").unlink()
        command = self.root / "compiler"
        command.write_bytes(b"v1")
        command.chmod(0o700)
        shell = Path(__file__).with_name("compiler.sh")
        script = """
            set -eo pipefail
            compiler=$1
            source "$2"
            printf v2 > "$compiler"
            rattle_record_compiler "$compiler" "$3"
        """
        reject = subprocess.run(["bash", "-c", script, "test", command, shell, self.path],
                                capture_output=True, text=True)
        self.assertNotEqual(reject.returncode, 0)
        self.assertIn("compiler changed", reject.stderr)
        self.assertFalse((self.path / "compiler.sha256").exists())
        with self.assertRaisesRegex(ValueError, "missing compiler"):
            self.compare("incomplete-run")
        self.assertFalse((self.root / "incomplete-run/manifest.json").exists())
        subprocess.run(["bash", "-c", script, "test", command, shell, self.path], check=True)
        self.assertEqual(self.suite().compiler, stats.sha(b"v2"))

    def test_mixed_builds_are_rejected_but_a_new_baseline_can_have_its_own_digest(self):
        digest = self.path / "compiler.sha256"
        digest.write_text(stats.sha(b"old"))
        baseline = self.compare("base")
        digest.write_text(stats.sha(b"new"))
        after = self.compare("next", baseline)
        data = json.loads((after / "manifest.json").read_text())
        self.assertEqual(data["compiler_sha256"], stats.sha(b"new"))
        migration = self.root / stats.SUITES["migration"]
        shutil.copytree(baseline / "parity", migration)
        mixed = self.root / "mixed"
        mixed.mkdir()
        with self.assertRaisesRegex(ValueError, "mixed"):
            report.run(self.root, mixed, ["migration", "parity"])
        self.assertFalse((mixed / "manifest.json").exists())
        digest.write_text("partial")
        with self.assertRaisesRegex(ValueError, "invalid compiler"):
            self.suite()

    def test_tampered_baseline_is_rejected(self):
        before = self.compare("baseline")
        sheet = before / "parity/invocations.csv"
        # Offset the edits so the aggregate direct profile still reconciles.
        with sheet.open() as stream:
            rows = list(csv.DictReader(stream))
        rows[0]["rattle_cpu"], rows[1]["rattle_cpu"] = 59, 53
        rows[0]["rattle_sdk_cpu"], rows[1]["rattle_sdk_cpu"] = 59, 53
        write(sheet, list(rows[0]), rows)
        with self.assertRaisesRegex(ValueError, "changed input"):
            self.compare("after", before)
        self.assertFalse((self.root / "after/manifest.json").exists())

    def test_old_reports_cannot_supply_missing_allocations(self):
        before = self.compare("baseline")
        manifest = before / "manifest.json"
        data = json.loads(manifest.read_text())
        self.assertEqual(data["format"], 5)
        data["format"] = 4
        manifest.write_text(json.dumps(data))
        with self.assertRaisesRegex(ValueError, "incompatible report format"):
            self.compare("after", before)

    def test_rejects_wrong_sizes_and_replaced_wasm(self):
        sizes = self.path / "sizes.csv"
        original = sizes.read_text()
        sizes.write_text(original.replace(",8,8", ",8,9"))
        with self.assertRaisesRegex(ValueError, "size mismatch"):
            self.suite()
        sizes.write_text(original)
        (self.path / self.paths[1]).write_bytes(b"changed!")
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            self.suite()

    def test_incomplete_costs_duplicate_rows_and_fee_arithmetic(self):
        self.costs[1]["rattle_cpu"] = 16
        self.save()
        with self.assertRaisesRegex(ValueError, "CPU profile mismatch"):
            self.suite()
        self.costs.append(self.costs[0])
        self.save()
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.suite()
        self.calls[1]["rust_fee_total"] = 11
        self.save()
        with self.assertRaisesRegex(ValueError, "fee components"):
            self.suite()

    def test_balanced_fee_error_fails_before_publishing_a_report(self):
        self.calls[0]["rattle_fee_write_bytes"] -= 1
        self.calls[0]["rattle_fee_disk_read_bytes"] += 1
        self.save()
        with self.assertRaisesRegex(ValueError, "rattle fee_disk_read_bytes"):
            self.compare("wrong-units")
        self.assertFalse((self.root / "wrong-units/manifest.json").exists())

    def test_case_outcome_is_distinct_from_host_rejection(self):
        for name in ("integers", "conversions"):
            row = dict(self.calls[0], case=0)
            if name == "integers":
                row.update(type="u32", success="false")
                del row["guest"]
                expected = ("int_u32", "inc", "rejection")
            else:
                row.update(source="(u32, u32)", dest="Val", converted="false")
                del row["success"]
                expected = ("counter", "inc", "handled")
            path = self.path / stats.sheets(name)[0]
            fields = list(set(row) | set(stats.columns(stats.METRICS)))
            write(path, fields, [row])
            groups, _, parents = stats.calls(name, self.path)
            self.assertEqual(parents, [])
            self.assertEqual(list(groups), [(*expected, "recording", "success")])
            write(path, fields, [row, row])
            with self.assertRaisesRegex(ValueError, "duplicate case"):
                stats.calls(name, self.path)

    def test_handled_conversion_failures_share_host_profile_only(self):
        rows = []
        for case, call in enumerate(self.calls):
            row = dict(call, case=case, source="Val", dest="u32",
                       converted="true" if case else "false")
            del row["success"]
            rows.append(row)
        columns = sorted(set(rows[0]) | set(stats.columns(stats.METRICS)))
        write(self.path / "conversions.csv", columns, rows)
        suite = report.Suite("conversions", self.path)
        self.assertEqual(suite.pairs["handled", "recording", "success"].calls, 1)
        self.assertEqual(suite.pairs["success", "recording", "success"].calls, 1)
        self.assertEqual(suite.host_pairs["success", "recording", "success"].calls, 2)
        self.assertEqual(suite.split_charges["success", "recording", "success", "simulation",
                                             "WasmInsnExec"]["rust_cpu"], 154)
        rows[0]["simulation_success"] = "false"
        write(self.path / "conversions.csv", columns, rows)
        with self.assertRaisesRegex(ValueError, "direct success"):
            report.Suite("conversions", self.path)

    def test_layout_includes_headers_and_detects_truncation(self):
        wasm = b"\0asm\x01\0\0\0\x00\x01\x00\x0a\x01\x00"
        self.assertEqual(stats.layout(wasm), {"other": 8, "custom": 3, "code": 3})
        for invalid in [wasm[:6], wasm[:-1], wasm + b"\x00\x80",
                        wasm + b"\x00\x80\x80\x80\x80\x80"]:
            with self.assertRaises(ValueError):
                stats.layout(invalid)


if __name__ == "__main__":
    unittest.main()
