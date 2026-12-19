"""End-to-end controls. The same checker must reject altered contracts."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / "examples/counter.rt").read_text()


class CounterProof(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        subprocess.run(["cargo", "build", "--locked"], cwd=ROOT, check=True)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)

    def compile(self, source):
        rt = self.dir / "test.rt"
        wasm = self.dir / "test.wasm"
        rt.write_text(source)
        subprocess.run([ROOT / "target/debug/rattle-soroban", "build", rt, "-o", wasm],
                       check=True, cwd=ROOT, stdout=subprocess.DEVNULL)
        return wasm

    def verify(self, path, reason=None):
        run = subprocess.run([sys.executable, ROOT / "proof/counter.py", path],
                             capture_output=True, text=True)
        if reason:
            self.assertNotEqual(run.returncode, 0)
            self.assertIn(reason, run.stderr)
        else:
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertIn("PASS:", run.stdout)

    def test_deployable_examples(self):
        hello = self.compile((ROOT / "examples/hello.rt").read_text())
        hello = hello.rename(self.dir / "hello.wasm")
        counter = self.compile(SOURCE)
        self.verify(counter)
        subprocess.run(["node", ROOT / "tests/execute.mjs", counter, hello], check=True)

    def test_bad_transitions(self):
        for before, after, method in [
            ("count + 1", "count + 2", "increment"),
            ('set("count"', 'set("other"', "increment"),
            ('"count", 0)', '"count", 7)', "get"),
            ("    next\n}", "    count\n}", "increment"),
        ]:
            with self.subTest(change=after):
                self.assertIn(before, SOURCE)
                self.verify(self.compile(SOURCE.replace(before, after, 1)),
                            f"{method}: counterexample")

    def test_wasm_only_overflow_defect(self):
        # Move the upper bound to 2**32, letting one extra value through.
        # Both immediates are 5-byte signed LEB128. Source stays untouched.
        path = self.compile(SOURCE)
        wasm = path.read_bytes()
        limit = bytes.fromhex("42 ff ff ff ff 0f")
        self.assertEqual(wasm.count(limit), 1, "review optimized overflow guard")
        path.write_bytes(wasm.replace(limit, bytes.fromhex("42 80 80 80 80 10")))
        self.verify(path, "increment: counterexample (raw=0xffffffff00000004)")

    def test_unknown_host_rejected(self):
        path = self.compile(SOURCE)
        wasm = path.read_bytes()
        self.assertIn(b"\x01l\x01_", wasm)
        path.write_bytes(wasm.replace(b"\x01l\x01_", b"\x01l\x01?"))
        self.verify(path, "unexpected import")


if __name__ == "__main__":
    unittest.main()
