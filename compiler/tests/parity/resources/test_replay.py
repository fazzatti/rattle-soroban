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

    def test_missing_or_malformed_exports_fail(self):
        for data in [b"", MODULE[:8], MODULE[:-1], MODULE.replace(b"\x10\x02", b"\x10\x03"),
                     MODULE.replace(b"\x03run", b"\x7frun"), MODULE + MODULE[23:41]]:
            with self.subTest(module=data), self.assertRaises(ValueError):
                replay.exports(data)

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
