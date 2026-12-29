"""Controls for the residual SDK impl inventory and executable guest bindings."""

import os
import unittest
from collections import Counter
from pathlib import Path

import operation_guests as guests
import operations
import traits


def link(name):
    return (f'<a class="struct" href="struct.{name}.html" '
            f'title="struct soroban_sdk::{name}">{name}</a>')


def core(path):
    module, name = path.rsplit("::", 1)
    return (f'<a class="trait" href="{traits.RUST}{module.replace("::", "/")}/trait.{name}.html" '
            f'title="trait core::{path}">{name}</a>')


def impl(name, signature):
    return (
        f'<section id="impl-{name}-for-Example" class="impl">'
        f'<h3 class="code-header">impl {signature}</h3></section>'
    )


def page(*entries):
    return '<h2 id="trait-implementations">' + "".join(entries) + '<h2 id="blanket-implementations">'


CLONE = impl("Clone", f'{core("clone::Clone")} for {link("Bytes")}')
MUL = impl("Mul", f'{core("ops::arith::Mul")}&lt;{link("B")}&gt; for {link("A")}')


class Attribution(unittest.TestCase):
    def test_only_non_conversion_direct_impls_count(self):
        doc = CLONE + page(
            impl("TryFromVal", "excluded"), impl("AsRef", "excluded"), CLONE,
        ) + CLONE
        rows = list(operations.collect([("struct.Bytes.html", doc)]))
        self.assertEqual(rows, [
            (("Clone", "soroban_sdk::Bytes", "-"),
             "impl core::clone::Clone for soroban_sdk::Bytes", ["struct.Bytes.html"])
        ])

    def test_preserve_both_operands_and_deduplicate_by_qualified_signature(self):
        a, b = "struct.A.html", "struct.B.html"
        rows = list(operations.collect([(b, page(MUL)), (a, page(MUL))]))
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0][0], ("Mul", "soroban_sdk::A", "soroban_sdk::B"))
        self.assertEqual(rows[0][2], [a, b])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            list(operations.collect([(b, page(MUL, MUL))]))
        other = MUL.replace("</h3>", '<div class="where">where T: Sized</div></h3>')
        with self.assertRaisesRegex(ValueError, "contradictory"):
            list(operations.collect([(a, page(MUL)), (b, page(other))]))

    def test_bad_origins_and_unrecognized_impls_fail_closed(self):
        for changed in [
            CLONE.replace('class="impl"', 'class="deprecated"'),
            CLONE.replace("impl-Clone", "impl-Ord"),
            CLONE.replace("impl-Clone", "impl-NewTrait"),
            CLONE.replace("1.96.0", "1.95.0"),
            CLONE.replace("core::clone", "unknown"),
            CLONE.replace(core("clone::Clone"), "core::clone::Clone"),
            CLONE.replace(link("Bytes"), "soroban_sdk::Bytes"),
            CLONE.replace("struct.Bytes.html", "struct.Val.html"),
            CLONE.replace("Clone</a>", "Wrong</a>"),
            CLONE.replace("Clone</a>", "Clone</a><new/>"),
            impl("CheckedEnvArg", "CheckedEnvArg for " + link("Bytes")),
        ]:
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                list(operations.declarations("struct.Bytes.html", page(changed)))

    def test_explicit_raw_and_marker_exclusions(self):
        raw = impl("CheckedEnvArg", "CheckedEnvArg for " + link("Val"))
        entry, = operations.declarations("struct.Val.html", page(raw))
        self.assertEqual(entry[0], ("CheckedEnvArg", "soroban_sdk::Val", "-"))
        self.assertEqual(operations.EXCLUDED["CheckedEnvArg"], "raw environment")
        self.assertEqual(operations.EXCLUDED["Debug"], "Rust formatter")
        self.assertEqual(operations.EXCLUDED["Eq"], "marker")
        self.assertNotIn("PartialEq", operations.EXCLUDED)

    def test_reference_depth_is_preserved_after_const_substitution(self):
        self.assertEqual(operations.concrete("&soroban_sdk::Vec<T>"), "&Vec<u32>")
        self.assertEqual(operations.concrete("soroban_sdk::BytesN<N>"), "BytesN<4>")
        self.assertEqual(operations.concrete("[u8; N]"), "[u8; 4]")
        self.assertEqual(operations.concrete("soroban_sdk::crypto::Hash<N>"), "Hash<32>")

    def test_wrong_rustdoc_and_missing_rows_fail_closed(self):
        class BadVersion:
            def __truediv__(self, name):
                return self

            def read_text(self, encoding):
                return '<span class="version">30.0.0</span>'

        with self.assertRaisesRegex(ValueError, "rustdoc"):
            operations.inventory(BadVersion())
        with self.assertRaisesRegex(ValueError, "drift"):
            operations.check([], [])


class Bindings(unittest.TestCase):
    def test_actual_guest_operator_includes_the_declared_borrow(self):
        ref = guests.guest_method("negative", "Neg", "&Bn254Fp", "-")
        val = guests.guest_method("negative", "Neg", "Bn254Fp", "-")
        self.assertIn("(-&item)", ref)
        self.assertIn("(-item)", val)
        self.assertIn("(&item).into_iter()", guests.guest_method("each", "IntoIterator", "&Vec<u32>", "-"))
        self.assertIn("item.into_iter()", guests.guest_method("each", "IntoIterator", "Vec<u32>", "-"))

    def test_both_inputs_and_ordered_extrema_are_observable(self):
        args = "Ord", "Bytes", "Bytes"
        self.assertEqual(guests.inputs(*args), ("Bytes", "Bytes"))
        source = guests.guest_method("bounds", *args)
        for pattern in ("pair.get_unchecked(0)", "pair.get_unchecked(1)",
                        "a.cmp(&b)", ".min(", ".max(", ".clamp(",
                        "first.shallow_eq(&lo", "second.shallow_eq(&hi", "first.shallow_eq(&limited"):
            self.assertIn(pattern, source)
        fwd = guests.guest_method("compare", "PartialOrd", "BytesN<4>", "[u8; 4]")
        self.assertIn("let a: BytesN<4>", fwd)
        self.assertIn("let b: [u8; 4]", fwd)
        self.assertIn("a.partial_cmp(&b)", fwd)

    def test_non_wire_owners_have_public_inputs_and_observed_results(self):
        for owner, sample, body in [
            ("InvokeError", "Error", "match copied"),
            ("AddressPayload", "Address", "copied.to_address"),
            ("events::Events", "u32", "copied.publish"),
            ("logs::Logs", "u32", "copied.log"),
            ("storage::Storage", "u32", "copied.max_ttl"),
            ("ledger::Ledger", "u32", "copied.sequence"),
            ("Hash<32>", "Bytes", "copied.to_bytes"),
            (guests.ITERATOR, "u32", "copy.next()"),
        ]:
            args = "Clone", owner, "-"
            with self.subTest(owner=owner):
                self.assertEqual(guests.inputs(*args), (sample, "-"))
                self.assertIn(body, guests.guest_method("copy", *args))
        with self.assertRaisesRegex(ValueError, "unexpected"):
            guests.guest_method("debug", "Debug", "Val", "-")
        with self.assertRaisesRegex(ValueError, "missing right"):
            guests.guest_method("compare", "PartialEq", "Bytes", "-")


@unittest.skipUnless(os.environ.get("RATTLE_PARITY_DOCS"), "requires pinned SDK rustdoc")
class PinnedGuest(unittest.TestCase):
    def test_complete_manifest_and_export_bindings(self):
        eligible, rows = operations.inventory(Path(os.environ["RATTLE_PARITY_DOCS"]))
        operations.check(eligible, rows)
        self.assertEqual(Counter(row[3] for row in rows), {
            "guest": 133, "marker": 34, "Rust formatter": 35, "raw environment": 1,
        })
        self.assertEqual(sum(len(row[5].split(",")) for row in rows), 206)
        self.assertEqual(sum(guests.inputs(*key)[1] != "-" for key in eligible), 65)
        self.assertEqual(len({guests.method_name(i, k[0]) for i, k in enumerate(eligible)}), 133)
        for i, key in enumerate(eligible):
            name = guests.method_name(i, key[0])
            with self.subTest(key=key):
                method = guests.guest_method(name, *key)
                self.assertEqual(method.count(f"pub fn {name}("), 1)
                self.assertIn("Vec::<Val>::from_array(&e, [", method)
                self.assertEqual(method.count("pair.get_unchecked"), 2 if key[0] in operations.BINARY else 0)
        with self.assertRaisesRegex(ValueError, "differ"):
            operations.check([eligible[1], *eligible[1:]], rows)
        with self.assertRaisesRegex(ValueError, "drift"):
            operations.check(eligible, [(*rows[0][:-1], "struct.Other.html"), *rows[1:]])


if __name__ == "__main__":
    unittest.main()
