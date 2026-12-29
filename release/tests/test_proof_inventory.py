"""A matched pair must also retain the separately reviewed guarantees."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from release import proof_inventory as proofs


class ProofInventory(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.sample = proofs.CONTRACTS[0]
        for mode in ["cpu", "memory"]:
            for name in proofs.CONTRACTS:
                self.write(mode, name)
        self.link = self.root / "linked/link.json"
        self.link.parent.mkdir()
        self.link.write_text(json.dumps({
            "profile": "regulated-vault@1", "scope": ["fixture"], "status": "proved",
            "steps": [{"committed": False, "obligations": ["rollback"]}],
        }))
        self.expected = proofs.inventory(self.root)

    def write(self, mode, name, *, rule="paid", status="proved", line=3, authority="owner"):
        artifact = self.root / mode / name
        artifact.mkdir(parents=True, exist_ok=True)
        wasm = artifact.with_suffix(".wasm")
        wasm.write_bytes(mode.encode())
        unit = dict(method="send", claims=["transfer"], induction=["bounded"], writes=["balance"], renews=[])
        index = json.dumps(dict(units={"send": unit}, cases={"one": ""}, queries={"send": ""})).encode()
        (artifact / "queries.json").write_bytes(index)
        entry = dict(function="send", stage="entry", success="explicit domain", reads="bounded",
                     signature="send(address)", properties=[{"id": rule, "line": line}])
        inv = dict(entries=[entry], dependencies={"send": []}, protocol=30, sdk="30.1.0",
                   host_model="30.0.1", profile=None, source_prover="fixture", abi_sha256="abi",
                   schema_sha256="layout", assumptions=[authority], optimization=mode,
                   wasm_sha256=proofs.sha(wasm.read_bytes()), invariants=[{"id": "supply"}])
        receipt = dict(queries_sha256=proofs.sha(index), inventory=inv, status=status,
                       stages=["source projection", "lifted Wasm"])
        (artifact / "receipt.json").write_text(json.dumps(receipt))

    def test_equal_counts_and_matching_modes_cannot_hide_a_changed_rule(self):
        for mode in ["cpu", "memory"]:
            self.write(mode, self.sample, rule="possibly_paid")
        now = proofs.inventory(self.root)
        self.assertEqual(now[self.sample]["properties"], self.expected[self.sample]["properties"])
        with self.assertRaisesRegex(ValueError, r"send \[entry\]"):
            proofs.check(now, self.expected)

    def test_line_moves_are_harmless_but_assumptions_must_agree(self):
        self.write("cpu", self.sample, line=17)
        proofs.check(proofs.inventory(self.root), self.expected)
        self.write("memory", self.sample, authority="other")
        with self.assertRaisesRegex(ValueError, "different guarantees"):
            proofs.inventory(self.root)

    def test_duplicate_units_and_one_sided_changes_are_reported_by_name(self):
        self.write("cpu", self.sample, rule="different")
        with self.assertRaisesRegex(ValueError, r"different guarantees.*send \[entry\]"):
            proofs.inventory(self.root)
        path = self.root / "cpu" / self.sample / "receipt.json"
        doc = json.loads(path.read_bytes())
        doc["inventory"]["entries"] *= 2
        path.write_text(json.dumps(doc))
        with self.assertRaisesRegex(ValueError, "duplicate proof entries"):
            proofs.inventory(self.root)

    def test_check_artifacts_indexes_and_proof_status(self):
        for suspect in [self.sample + ".wasm", self.sample + "/queries.json"]:
            (self.root / "cpu" / suspect).write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "matching proof"):
                proofs.inventory(self.root)
            self.write("cpu", self.sample)
        self.write("cpu", self.sample, status="pending")
        with self.assertRaisesRegex(ValueError, "matching proof"):
            proofs.inventory(self.root)

    def test_failed_or_reordered_settlement_does_not_match(self):
        link = json.loads(self.link.read_text())
        link["steps"][0]["committed"] = True
        self.link.write_text(json.dumps(link))
        with self.assertRaisesRegex(ValueError, "committed"):
            proofs.check(proofs.inventory(self.root), self.expected)
        link["status"] = "unknown"
        self.link.write_text(json.dumps(link))
        with self.assertRaisesRegex(ValueError, "did not complete"):
            proofs.inventory(self.root)

    def test_cli_only_prints_a_candidate_and_leaves_the_reviewed_copy_intact(self):
        baseline = self.root / "reviewed.json"
        baseline.write_text(json.dumps(self.expected))
        run = ["proof_inventory.py", str(self.root)]
        stream = StringIO()
        with patch.object(proofs, "BASELINE", baseline):
            with patch("sys.argv", run), redirect_stdout(stream):
                proofs.main()
                self.assertIn("match the reviewed", stream.getvalue())
            for mode in ["cpu", "memory"]:
                self.write(mode, self.sample, rule="different")
            with patch("sys.argv", run), redirect_stderr(StringIO()), self.assertRaises(SystemExit) as err:
                proofs.main()
            self.assertNotEqual(err.exception.code, 0)
            with patch("sys.argv", [*run, "--show"]), redirect_stdout(StringIO()) as output:
                proofs.main()
                self.assertEqual(json.loads(output.getvalue()), proofs.inventory(self.root))
        self.assertEqual(json.loads(baseline.read_text()), self.expected)
