"""Negative controls for the handwritten proof on the fixed Testnet module."""
from pathlib import Path
import unittest

from properties import prove

WASM = Path(__file__).with_name("counter.wasm").read_bytes()


class CounterProof(unittest.TestCase):
    def test_saved_module(self):
        prove(WASM)

    def reject(self, before, after, reason):
        # Edits are in memory and preserve Wasm instruction sizes. Match a
        # unique sequence so a changed fixture cannot silently skip a test.
        before, after = bytes.fromhex(before), bytes.fromhex(after)
        self.assertEqual(WASM.count(before), 1, "review the deployment fixture")
        self.assertEqual(len(before), len(after))
        with self.assertRaisesRegex(ValueError, reason):
            prove(WASM.replace(before, after))

    def test_wrong_increment(self):
        # i64.const 1, i64.add -> i64.const 2, i64.add
        self.reject("42 01 7c", "42 02 7c", "increment: counterexample")

    def test_wrong_write_key(self):
        # Change the small symbol only at the write.
        self.reject("42 8e f2 b3 9d 8d 05 20 00", "42 8e f4 b3 9d 8d 05 20 00",
                    "increment: counterexample")

    def test_wrong_default(self):
        # In the getter's else arm, return 7 for an absent slot.
        self.reject("05 42 00 0b 42 20", "05 42 07 0b 42 20", "get: counterexample")

    def test_wrong_result(self):
        # Return a tagged zero instead of the value just written.
        self.reject("1a 20 00 0b", "1a 42 04 0b", "increment: counterexample")

    def test_overflow_defect(self):
        # Move the upper bound to 2**32, letting one extra value through.
        self.reject("42 ff ff ff ff 0f", "42 80 80 80 80 10",
                    r"increment: counterexample \(raw=0xffffffff00000004\)")

    def test_unknown_import(self):
        self.reject("01 6c 01 5f", "01 6c 01 3f", "unexpected import")


if __name__ == "__main__":
    unittest.main()
