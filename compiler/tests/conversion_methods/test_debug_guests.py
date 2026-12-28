"""Check both Debug signature provenance and the guest's observable result."""

import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import debug_guests as guests
import operations


class FormatBindings(unittest.TestCase):
    def test_every_reviewed_owner_formats_once_and_returns_the_allocated_text(self):
        self.assertEqual(len(guests.OWNERS), 35)
        self.assertIn("extern crate alloc;", guests.HEADER)
        bodies = set()
        for owner in guests.OWNERS:
            with self.subTest(owner=owner):
                source = guests.guest_method("show", owner)
                self.assertIn("pub fn show(e: Env, ", source)
                self.assertIn(": Val) -> Vec<Val>", source)
                self.assertEqual(source.count('alloc::format!("{:?}", '), 1)
                self.assertIn("let bytes = Bytes::from_slice(&e, text.as_bytes());", source)
                self.assertIn("Vec::<Val>::from_array(&e, [bytes.into_val(&e)])", source)
                self.assertNotIn(source, bodies)
                bodies.add(source)

    def test_decode_the_concrete_owner_before_formatting(self):
        for owner, sample, binding in [
            ("AddressPayload", "Address", "item_input.to_payload().unwrap()"),
            ("ConversionError", "Error", "ConversionError::from(item_input)"),
            ("InvokeError", "Error", "InvokeError::from(item_input)"),
            ("auth::Context", "Context", "let item: Context"),
            ("BytesN<4>", "BytesN<4>", "let item: BytesN<4>"),
            ("Map<u32, i32>", "Map<u32, i32>", "let item: Map<u32, i32>"),
            ("Vec<u32>", "Vec<u32>", "let item: Vec<u32>"),
        ]:
            with self.subTest(owner=owner):
                self.assertEqual(guests.inputs(owner), sample)
                source = guests.guest_method("show", owner)
                self.assertIn(f": {sample} = FromVal::from_val(&e, &raw);", source)
                self.assertIn(binding, source)
                self.assertIn('alloc::format!("{:?}", item)', source)
        raw = guests.guest_method("show", "Val")
        self.assertEqual(guests.inputs("Val"), "Val")
        self.assertIn("let item = raw;", raw)
        self.assertNotIn("FromVal::", raw)

    def test_only_the_environment_can_supply_a_service_handle(self):
        for owner, expr in [
            ("events::Events", "e.events()"),
            ("logs::Logs", "e.logs()"),
            ("storage::Storage", "e.storage()"),
        ]:
            with self.subTest(owner=owner):
                self.assertEqual(guests.inputs(owner), "u32")
                source = guests.guest_method("show", owner)
                self.assertIn("e: Env, _raw: Val", source)
                self.assertNotIn("raw", source.split("\n", 1)[1])
                self.assertIn('alloc::format!("{:?}", ' + expr + ")", source)
        for owner in ("Env", "ledger::Ledger", "Hash<32>", "BytesN<32>"):
            with self.subTest(owner=owner):
                with self.assertRaisesRegex(ValueError, "Debug owner"):
                    guests.inputs(owner)
                with self.assertRaisesRegex(ValueError, "Debug owner"):
                    guests.guest_method("show", owner)


@unittest.skipUnless(os.environ.get("RATTLE_PARITY_DOCS"), "requires pinned SDK rustdoc")
class PinnedFormats(unittest.TestCase):
    def test_manifest_keeps_the_real_bounds_and_source_pages(self):
        docs = Path(os.environ["RATTLE_PARITY_DOCS"])
        _, rows = operations.inventory(docs)
        expected = sorted((r[1], r[4], r[5]) for r in rows if r[0] == "Debug")
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            owners = guests.generate(docs, work)
            actual = (work / "formats.tsv").read_text(encoding="utf-8").splitlines()
        self.assertEqual(owners, sorted(guests.OWNERS))
        self.assertEqual([tuple(line.split("\t")) for line in actual], expected)
        self.assertTrue(any("K::Error: core::fmt::Debug" in line for line in actual))

    def test_changed_bound_and_same_count_owner_swap_stop_before_output(self):
        docs = Path(os.environ["RATTLE_PARITY_DOCS"])
        eligible, rows = operations.inventory(docs)
        changed = list(rows)
        index = next(i for i, row in enumerate(rows) if row[:2] == ("Debug", "Vec<u32>"))
        row = rows[index]
        changed[index] = (*row[:4], row[4].replace("T::Error:", "Other::Error:"), row[5])
        self.assertNotEqual(changed, rows)
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            with patch.object(operations, "inventory", return_value=(eligible, changed)):
                with self.assertRaisesRegex(ValueError, "operation drift"):
                    guests.generate(docs, work)
            swapped = (guests.OWNERS - {"Symbol"}) | {"Env"}
            with patch.object(guests, "OWNERS", swapped):
                with self.assertRaisesRegex(ValueError, "Debug owner drift"):
                    guests.generate(docs, work)
            self.assertFalse((work / "formats.tsv").exists())


if __name__ == "__main__":
    unittest.main()
