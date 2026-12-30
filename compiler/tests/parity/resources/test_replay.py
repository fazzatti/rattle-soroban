"""Checks for the local proof archive and independent Z3 runner."""
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import replay


# A minimal no-argument function and an exported memory. Only run needs
# a counterexample query.
MODULE = (b"\0asm\1\0\0\0\1\4\1\x60\0\0\3\2\1\0\5\3\1\0\1"
          b"\7\x10\2\3run\0\0\6memory\2\0\x0a\4\1\2\0\x0b")


class ProofBundle(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        self.wasm = self.folder / "test.wasm"
        self.wasm.write_bytes(MODULE)
        self.spec = self.folder / "spec.json"
        self.spec.write_text("[]")
        self.index = self.folder / "queries.json"
        self.queries = {}
        self.add("run", "run")
        self.add("run.item", "run.item")
        self.add("run.context", "run.context")
        self.add("induction/run/base", "run induction base")

    def add(self, file, label, formula="(assert false)\n(check-sat)\n"):
        path = self.folder / (file + ".smt2")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"; {label} counterexample, wasm sha256 {replay.sha(MODULE)}\n" + formula)
        self.queries[file + ".smt2"] = replay.sha(path.read_bytes())
        self.save()

    def save(self):
        self.index.write_text(json.dumps({
            "format": 1, "queries": self.queries,
            "wasm_sha256": replay.sha(MODULE), "spec_sha256": replay.sha(b"[]"),
        }))

    def jobs(self):
        return replay.bundle(self.folder, self.wasm)

    def test_each_role_is_checked_against_the_actual_export(self):
        self.assertEqual(len(self.jobs()), 4)
        for file, label in [("run.item", "run"), ("run", "run.item"),
                            ("run.context", "run.item"), ("induction/run/base", "run")]:
            with self.subTest(file=file):
                self.add(file, label)
                with self.assertRaisesRegex(ValueError, "wrong obligation"):
                    self.jobs()
                self.add(file, "run induction base" if "/" in file else file)
        self.add("other", "other")
        with self.assertRaisesRegex(ValueError, "unrecognized"):
            self.jobs()

    def test_dropping_a_required_entry_also_fails_with_an_updated_index(self):
        (self.folder / "run.smt2").unlink()
        with self.assertRaisesRegex(ValueError, "missing or extra"):
            self.jobs()
        del self.queries["run.smt2"]
        self.save()
        with self.assertRaisesRegex(ValueError, "missing entry"):
            self.jobs()

    def test_rejects_extra_files_and_mixed_inputs(self):
        extra = self.folder / "unused.smt2"
        extra.write_text("stale")
        with self.assertRaisesRegex(ValueError, "missing or extra"):
            self.jobs()
        extra.unlink()
        for name in ("test.wasm", "spec.json", "run.item.smt2"):
            file = self.folder / name
            before = file.read_bytes()
            with self.subTest(file=name):
                file.write_bytes(before.replace(b"run", b"fun") if name == "test.wasm" else before + b" ")
                with self.assertRaises(ValueError):
                    self.jobs()
                file.write_bytes(before)
        self.index.write_text('{"format": 1, "format": 1}')
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.jobs()

    def test_comments_cannot_replace_theorem_or_query(self):
        for statement in ["; (assert false)\n(check-sat)", "(assert false)\n; (check-sat)",
                          "(assert false)\n(check-sat)\n(check-sat)"]:
            self.add("run", "run", statement)
            with self.assertRaisesRegex(ValueError, "incomplete"):
                self.jobs()

    def test_workspace_pairs_by_artifact_and_reuses_the_pace_proof(self):
        from shutil import copytree
        root = self.folder / "test-runs"
        roots = {name: root / name for name in ("parity", "pace", "integers")}
        tool = root / "rattle"
        root.mkdir()
        tool.write_bytes(b"pinned compiler")

        def setup_run(name, module, folder):
            path = roots[name]
            path.mkdir()
            (path / "compiler.sha256").write_text(replay.sha(tool.read_bytes()) + "\n")
            (path / module).parent.mkdir(exist_ok=True)
            (path / module).write_bytes(MODULE)
            copytree(self.folder, path / folder, ignore=lambda *_: {"test-runs"})
            (path / folder / "model.rt").write_text("model")

        setup_run("parity", "rattle/example_invoice.wasm", "proofs/example_invoice")
        setup_run("integers", "rattle/int_u32.wasm", "proofs/u32")
        setup_run("pace", "pace.wasm", "proof")

        def inventory(name, path):
            self.assertEqual(path, roots[name])
            if name == "pace":
                return {v: {"rattle": {"file": "pace.wasm"}} for v in ["rank", "sort"]}
            key = "int_u32" if name == "integers" else "example_invoice"
            return {key: {"rattle": {"file": f"rattle/{key}.wasm"}}}

        with patch.object(replay, "SUITES", roots), patch.object(
                replay, "COUNTS", dict.fromkeys(roots, 1)), patch.object(
                replay, "modules", side_effect=inventory):
            self.assertEqual(len(replay.workspace(tool)), 12)
            unused = roots["parity"] / "proofs/old/queries.json"
            unused.parent.mkdir()
            unused.write_text("{}")
            with self.assertRaisesRegex(ValueError, "unexpected proof"):
                replay.workspace(tool)
            unused.unlink()
            tool.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "different compiler"):
                replay.workspace(tool)

    def test_review_requires_the_original_model_complete_claims_and_receipt(self):
        self.spec.write_text(json.dumps([{"typed": "contract"}]))
        model = self.folder / "model.rt"
        model.write_bytes(b"model")
        index = json.loads(self.index.read_bytes())
        index.update(profile=None, model_sha256=replay.sha(model.read_bytes()),
                     spec_sha256=replay.sha(self.spec.read_bytes()), units={}, cases={})
        cases = self.folder / "cases"
        cases.mkdir()
        for name in ["run", "run.item", "run.context"]:
            index["units"][name] = dict(method="run", cases=["modeled success"],
                obligations=1, claims=[{"origin": {"rule": 0}, "violation": "wrong value"}],
                induction=["base"] if name == "run" else [])
            path = cases / f"{name}.0.json"
            path.write_text(json.dumps(dict(expect="sat", label="modeled success", arguments={},
                query=f"; {name} witness, wasm sha256 {replay.sha(MODULE)}\n(assert true)\n(check-sat)\n")))
            index["cases"]["cases/" + path.name] = replay.sha(path.read_bytes())
        self.index.write_text(json.dumps(index))
        with self.assertRaisesRegex(ValueError, "incomplete review"):
            self.jobs()
        inventory = dict(model_sha256=index["model_sha256"], wasm_sha256=replay.sha(MODULE),
                         source_sha256=replay.sha(b"contract"), profile=None, optimization="cpu",
                         entries=[dict(function="run", stage="entry")])
        data = dict(inventory=inventory, stages=["source projection", "lifted Wasm"],
                    status="proved", queries_sha256=replay.sha(self.index.read_bytes()))
        receipt = self.folder / "receipt.json"
        receipt.write_text(json.dumps(data))
        self.assertEqual(len(self.jobs()), 7)
        for change in [dict(status="unknown"), dict(stages=["source projection"]),
                       dict(queries_sha256="changed")]:
            receipt.write_text(json.dumps({**data, **change}))
            with self.assertRaisesRegex(ValueError, "incomplete review"):
                self.jobs()
        receipt.write_text(json.dumps({**data, "inventory": {**inventory, "entries": []}}))
        with self.assertRaisesRegex(ValueError, "review scope"):
            self.jobs()
        index["units"]["run"]["claims"] = []
        self.index.write_text(json.dumps(index))
        receipt.write_text(json.dumps({**data, "queries_sha256": replay.sha(self.index.read_bytes())}))
        with self.assertRaisesRegex(ValueError, "incomplete claims"):
            self.jobs()
        index["model_sha256"] = None
        self.index.write_text(json.dumps(index))
        with self.assertRaisesRegex(ValueError, "stale receipt"):
            self.jobs()

    def test_missing_or_malformed_exports_fail(self):
        for data in [b"", MODULE[:8], MODULE[:-1], MODULE.replace(b"\x10\x02", b"\x10\x03"),
                     MODULE.replace(b"\x03run", b"\x7frun"), MODULE + MODULE[23:41]]:
            with self.subTest(module=data), self.assertRaises(ValueError):
                replay.exports(data)

    def test_feasibility_needs_a_separate_sat_answer_and_bound_case(self):
        path = self.folder / "cases/run.item.0.json"
        path.parent.mkdir()
        query = f"; run.item witness, wasm sha256 {replay.sha(MODULE)}\n(assert true)\n(check-sat)\n"
        data = dict(expect="sat", label="covered", arguments={}, query=query)

        def save(case=data, target=path):
            target.write_text(json.dumps(case))
            self.save()
            index = json.loads(self.index.read_text())
            index["cases"] = {"cases/" + target.name: replay.sha(target.read_bytes())}
            self.index.write_text(json.dumps(index))

        save()
        self.assertEqual(len(self.jobs()), 5)
        job = self.jobs()[-1]
        with patch.object(subprocess, "run") as run:
            run.return_value = subprocess.CompletedProcess([], 0, b"sat\n", b"")
            self.assertIsNone(replay.replay(job, 5))
            self.assertEqual(run.call_args.kwargs["input"], query.encode())
            for wrong in [b"unsat", b"unknown", b"sat\nsat"]:
                run.return_value = subprocess.CompletedProcess([], 0, wrong, b"")
                self.assertIsNotNone(replay.replay(job, 5))
        path.write_text("{}")
        with self.assertRaisesRegex(ValueError, "changed witness"):
            self.jobs()
        for patch_data, error in [
            (dict(expect="unknown"), "invalid witness"),
            (dict(query=query.replace("run.item", "run")), "wrong witness header"),
            (dict(query=query.replace("(assert true)", "")), "incomplete query"),
        ]:
            save({**data, **patch_data})
            with self.assertRaisesRegex(ValueError, error):
                self.jobs()
        path.unlink()
        with self.assertRaisesRegex(ValueError, "missing or extra"):
            self.jobs()
        save(target=path.with_name("run.item.1.json"))
        with self.assertRaisesRegex(ValueError, "wrong witness unit"):
            self.jobs()

    def test_current_inventory_binds_every_successful_execution(self):
        index = json.loads(self.index.read_bytes())
        cases = self.folder / "cases"
        cases.mkdir()
        index["units"], index["cases"] = {}, {}
        for unit in ["run", "run.context", "run.item"]:
            index["units"][unit] = dict(method="run", cases=["modeled success"],
                                       induction=["base"] if unit == "run" else [])
            path = cases / f"{unit}.0.json"
            query = f"; {unit} witness, wasm sha256 {replay.sha(MODULE)}\n(assert true)\n(check-sat)\n"
            path.write_text(json.dumps(dict(expect="sat", arguments={}, label="modeled success", query=query)))
            index["cases"]["cases/" + path.name] = replay.sha(path.read_bytes())
        self.index.write_text(json.dumps(index))
        self.assertEqual(len(self.jobs()), 7)
        for field, change, reason in [
            ("cases", ["unexpected"], "missing successful execution"),
            ("induction", [], "missing induction"),
            ("cases", ["missing", "modeled success"], "missing required case"),
        ]:
            copy = json.loads(json.dumps(index))
            copy["units"]["run"][field] = change
            self.index.write_text(json.dumps(copy))
            with self.assertRaisesRegex(ValueError, reason):
                self.jobs()
        del index["units"]["run.item"]
        self.index.write_text(json.dumps(index))
        with self.assertRaisesRegex(ValueError, "missing or extra proof unit"):
            self.jobs()

    def test_only_one_clean_unsat_answer_passes(self):
        job = self.jobs()[0]
        with patch.object(subprocess, "run") as run:
            run.return_value = subprocess.CompletedProcess([], 0, b"unsat\n", b"")
            self.assertIsNone(replay.replay(job, 5))
            self.assertEqual(run.call_args.kwargs["input"], job[0].read_bytes())
            for result in [(1, b"unsat", b""), (0, b"unsat", b"warning"), (0, b"sat", b""),
                           (0, b"unknown", b""), (0, b"unsat\nunsat", b"")]:
                run.return_value = subprocess.CompletedProcess([], *result)
                self.assertIsNotNone(replay.replay(job, 5))
            run.side_effect = subprocess.TimeoutExpired("z3", 5)
            self.assertEqual(replay.replay(job, 5), "timeout")
        job[0].write_text("(assert true)")
        with self.assertRaisesRegex(ValueError, "changed after indexing"):
            replay.replay(job, 5)


if __name__ == "__main__":
    unittest.main()
