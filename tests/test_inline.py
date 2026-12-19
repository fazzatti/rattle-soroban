"""Run builds through the CLI, replay proof queries and check rejection paths."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import z3 as z

ROOT = Path(__file__).resolve().parents[1]
# Parameterized inputs exercise the compiler independently of any example project.
SOURCE = '''#![dialect(Rust)]

#[contract]
pub fn get() -> u32
    ensures { result ≡ old(count) }
{
    storage::get_or_default("count", 0)
}

#[contract]
pub fn add(amount: u32) -> u32
    requires { count + amount <= u32::MAX }
    traps_if { count + amount > u32::MAX }
    ensures { result ≡ old(count) + amount }
    ensures { count ≡ result }
{
    let count = storage::get_or_default("count", 0);
    let next = count + amount;
    storage::set("count", next);
    next
}
'''
SCORE = '''#![dialect(Rust)]

#[contract]
pub fn award(points: u32, bonus: u32) -> u32
    requires { score + points + bonus <= u32::MAX }
    traps_if { score + points + bonus > u32::MAX }
    ensures { result == old(score) + points + bonus }
    ensures { score == result }
    ensures { result >= old(score) }
{
    let total = storage::get_or_default("score", 0) + (points + bonus);
    storage::set("score", total);
    total
}
'''
CLI = ROOT / "target/debug/rattle-soroban"


class InlineProof(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        subprocess.run(["cargo", "build", "--locked"], cwd=ROOT, check=True)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)
        self.out = self.dir / "out/test.wasm"
        self.proof = self.dir / "proof"

    def build(self, source, *flags, error=None, python=sys.executable):
        path = self.dir / "test.rt"
        path.write_text(source, encoding="utf-8")
        run = subprocess.run([CLI, "build", path, *flags], cwd=self.dir,
                             env={**os.environ, "RATTLE_PYTHON": python},
                             capture_output=True, text=True)
        if error:
            self.assertNotEqual(run.returncode, 0, run.stdout)
            self.assertIn(error, run.stderr)
            self.assertNotIn("PASS:", run.stdout)
            return run.stderr
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("PASS:", run.stdout)
        return run.stdout

    def replay(self, error=None):
        run = subprocess.run([sys.executable, ROOT / "src/verifier/inline.py", self.proof / "spec.json",
                              self.out], capture_output=True, text=True)
        if error:
            self.assertNotEqual(run.returncode, 0)
            self.assertIn(error, run.stderr)
        else:
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertIn("PASS:", run.stdout)
        return run.stderr

    def test_real_wasm_and_exported_queries(self):
        stdout = self.build(SOURCE, "--verify", "--smt-dir", self.proof)
        digest = sha256(self.out.read_bytes()).hexdigest()
        self.assertIn(digest, stdout)
        self.replay()
        for name in ("add", "get"):
            query = (self.proof / f"{name}.smt2").read_text()
            self.assertIn(digest, query)
            solver = z.SolverFor("QF_BV")
            solver.from_string(query)
            self.assertEqual(solver.check(), z.unsat)
        entries = json.loads((self.proof / "spec.json").read_text())
        self.assertEqual(entries[1]["args"], ["amount"])
        self.assertEqual(entries[1]["clauses"][2]["left"], [{"name": "result"}])
        self.assertEqual(entries[1]["clauses"][2]["right"],
                         [{"old": "count"}, {"name": "amount"}])
        score = self.dir / "score.wasm"
        self.assertIn("award: UNSAT", self.build(SCORE, "-o", score, "--verify"))
        subprocess.run(["node", ROOT / "tests/execute_inline.mjs", self.out, score], check=True)

    def test_automatic_verification_and_diagnostic(self):
        wrong = SOURCE.replace("let next = count + amount;", "let next = count + 1;")
        message = self.build(wrong, error="add: counterexample")
        self.assertIn("amount=0", message)
        self.assertIn("before {count=absent}, result=1, after {count=1}", message)
        self.assertIn("line 14: ensures { result == old(count) + amount }", message)
        self.assertFalse(self.out.exists())
        self.build(SOURCE)
        previous = self.out.read_bytes()
        self.build(wrong, "--verify", "--smt-dir", self.proof, error="counterexample")
        self.assertFalse(self.proof.exists())
        self.assertEqual(self.out.read_bytes(), previous)

    def test_no_partial_or_vacuous_proof(self):
        for source, error in [
            ("#![dialect(Rust)] #[contract] pub fn f() -> u32 { 1 }", "missing ensures"),
            ('#![dialect(Rust)] #[contract] pub fn f() -> &str { "a" }', "u32 returns only"),
            (SOURCE.replace("ensures { result ≡ old(count) }", ""), "get: missing ensures"),
            (SOURCE.replace("old(count)", "old(typo)"), "unknown or misplaced"),
            (SOURCE.replace("requires {", "requires { amount < 0 } requires {"),
             "unsatisfiable requires"),
            (SOURCE.replace("traps_if {", "traps_if { amount < 0 } traps_if {"),
             "unsatisfiable traps_if"),
            (SOURCE.replace("amount > u32", "amount >= u32"), "overlap or leave a gap"),
            (SOURCE.replace("amount <= u32", "amount < u32"), "overlap or leave a gap"),
        ]:
            with self.subTest(error=error):
                self.build(source, "--verify", error=error)
                self.assertFalse(self.out.exists())

    def test_wrong_returns_and_writes(self):
        for before, after, error in [
            ('"count", 0', '"count", 1', "get: counterexample"),
            ("    next\n}", "    count\n}", "result == old(count) + amount"),
            ('set("count", next)', 'set("count", count)', "count == result"),
            ('set("count", next)', 'set("other", next)', "write outside"),
            ('let next =', 'storage::set("count", count);\n    let next =', "write before trap"),
            ("count + amount;", "count + amount + 1;", "add: counterexample"),
        ]:
            with self.subTest(after=after):
                self.assertIn(before, SOURCE)
                self.build(SOURCE.replace(before, after, 1), "--verify", error=error)
                self.assertFalse(self.out.exists())

    def test_wasm_only_mutations(self):
        self.build(SOURCE, "--smt-dir", self.proof)
        original = self.out.read_bytes()
        for before, after, error in [
            (bytes.fromhex("42 ff ff ff ff 0f"), bytes.fromhex("42 80 80 80 80 10"),
             "expected a trap"),
            (b"amount", b"amoUnt", "unexpected Soroban interface"),
            (b"\x01l\x01_", b"\x01l\x01?", "unexpected import"),
            (bytes.fromhex("20 00 a7 41 04 47"), bytes.fromhex("20 00 a7 41 05 47"),
             "add: counterexample"),
        ]:
            with self.subTest(mutation=after):
                self.assertEqual(original.count(before), 1, "review optimized bytes")
                self.out.write_bytes(original.replace(before, after))
                self.replay(error)

    def test_partial_precondition_and_total_specification(self):
        pre_only = SOURCE.replace("    traps_if { count + amount > u32::MAX }\n", "")
        self.assertIn("only under requires", self.build(pre_only, "--verify"))
        no_pre = pre_only.replace("    requires { count + amount <= u32::MAX }\n", "")
        self.build(no_pre, "--verify", error="unexpected trap under requires")

    def test_pure_function_and_independent_storage_slots(self):
        self.build("""#![dialect(Rust)]
        #[contract]
        pub fn identity(x: u32) -> u32
            ensures { x == result }
        { x }
        """, "--verify")
        slots = """#![dialect(Rust)]
        #[contract]
        pub fn copy() -> u32
            ensures { result == old(input) }
            ensures { output == result }
        {
            let value = storage::get_or_default("input", 0);
            storage::set("output", value);
            value
        }
        """
        self.build(slots, "--verify")
        self.build(slots.replace("old(input)", "old(output)"), "--verify",
                   error="copy: counterexample")

    def test_missing_solver_cannot_publish(self):
        self.build(SOURCE, "--verify", error="could not run", python=self.dir / "missing")
        self.assertFalse(self.out.exists())
        self.build(SOURCE, "--verify", error="verification failed", python="/usr/bin/true")
        self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
