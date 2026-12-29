"""Controls for rustdoc attribution and the independent direct-impl inventory."""

import os
import tempfile
import unittest
from collections import Counter
from pathlib import Path

import generate
import traits
import trait_guests


FROM = (
    '<a class="trait" href="https://doc.rust-lang.org/1.96.0/core/convert/trait.From.html" '
    'title="trait core::convert::From">From</a>'
)
VAL = '<a class="struct" href="struct.Val.html" title="struct soroban_sdk::Val">Val</a>'
CONVERSION = (
    '<a class="struct" href="struct.ConversionError.html" '
    'title="struct soroban_sdk::ConversionError">ConversionError</a>'
)
XDR = '<a class="enum" href="xdr/enum.Error.html" title="enum soroban_sdk::xdr::Error">Error</a>'


def impl(src, dst, bounds=""):
    return (
        '<section id="impl-From%3CExample%3E-for-Target" class="impl">'
        f'<h3 class="code-header">impl {FROM}&lt;{src}&gt; for {dst}{bounds}</h3></section>'
    )


def page(*entries):
    return '<h2 id="trait-implementations">' + "".join(entries) + '<h2 id="blanket-implementations">'


class Attribution(unittest.TestCase):
    def test_pages_and_sections_are_scoped(self):
        item = impl("Error", VAL)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("internal", "xdr", "nested"):
                (root / name).mkdir()
                nested = item.replace('href="struct.Val.html"', 'href="../struct.Val.html"')
                (root / name / "struct.Example.html").write_text(page(nested))
            (root / "trait.IntoVal.html").write_text(page(item))
            (root / "struct.Val.html").write_text(item + page() + item)
            rows = list(traits.collect(traits.type_pages(root)))
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0][2], ["nested/struct.Example.html"])

    def test_equal_short_names_refer_to_distinct_errors(self):
        doc = page(impl("Error", CONVERSION), impl(XDR, CONVERSION), impl("SymbolError", CONVERSION))
        entries = traits.collect([("struct.ConversionError.html", doc)])
        got = {src: traits.exclusion(src, dst) for (_, src, dst), _, _ in entries}
        self.assertEqual(got, {
            "soroban_sdk::Error": "",
            "soroban_sdk::xdr::Error": "",
            "SymbolError": "raw environment",
        })
        self.assertEqual(traits.exclusion("Symbol", "soroban_sdk::Val"), "raw environment")
        self.assertEqual(traits.exclusion("core::convert::Infallible", "Error"), "uninhabited source")

    def test_xdr_uses_distinct_expressions_and_no_new_wire_type(self):
        for borrow in ["", "&"]:
            src = borrow + "xdr::ScError"
            method = trait_guests.guest_method("sample", "From", src, "Val")
            self.assertIn(f"Val = From::from({borrow}ScError::Contract(code))", method)
            self.assertIn("(e: Env, raw: Val) -> Vec<Val>", method)
        method = trait_guests.guest_method("sample", "From", "xdr::Error", "ConversionError")
        self.assertIn("ConversionError = From::from(xdr::Error::LengthLimitExceeded)", method)
        self.assertIn("(e: Env, _raw: Val) -> Vec<Val>", method)
        self.assertIn("Error::from(out).into_val(&e)", method)
        with self.assertRaisesRegex(ValueError, "XDR"):
            traits.exclusion("soroban_sdk::xdr::ScVal", "soroban_sdk::Val")

    def test_heading_links_are_verified_before_deduplication(self):
        doc = page(impl(XDR, CONVERSION))
        for bad in [
            doc.replace("xdr/enum.Error", "enum.Error"),
            doc.replace("::xdr::Error", "::Error"),
            doc.replace(">Error</a>", ">InvokeError</a>"),
            doc.replace("core::convert::From", "some_crate::From"),
            doc.replace("impl-From", "impl-TryFrom"),
            doc.replace("1.96.0", "1.95.0"),
            doc.replace('class="impl"', 'class="deprecated"'),
            doc.replace(FROM, "From"),
        ]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                list(traits.collect([("struct.ConversionError.html", bad)]))
        with self.assertRaisesRegex(ValueError, "unresolved public type"):
            traits.exclusion("Val", "soroban_sdk::Error")

    def test_only_agreeing_cross_page_repetitions_merge(self):
        bytes_link = '<a class="struct" href="struct.Bytes.html" title="struct soroban_sdk::Bytes">Bytes</a>'
        item = impl(bytes_link, VAL)
        rows = list(traits.collect([("struct.Val.html", page(item)), ("struct.Bytes.html", page(item))]))
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0][2], ["struct.Bytes.html", "struct.Val.html"])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            list(traits.collect([("struct.Val.html", page(item, item))]))
        changed = impl(bytes_link, VAL, '<div class="where">where T: Clone</div>')
        with self.assertRaisesRegex(ValueError, "contradictory"):
            list(traits.collect([("struct.Val.html", page(item)), ("struct.Bytes.html", page(changed))]))

    def test_concrete_bindings_preserve_source_reference_and_wrapper_width(self):
        self.assertEqual(
            traits.concrete("&mut soroban_sdk::BytesN<N>", "soroban_sdk::Bytes", {}),
            ("&mut BytesN<4>", "Bytes"),
        )
        self.assertEqual(
            traits.concrete("soroban_sdk::crypto::Hash<N>", "soroban_sdk::BytesN<N>", {}),
            ("Hash<32>", "BytesN<32>"),
        )
        with self.assertRaisesRegex(ValueError, "missing width"):
            traits.concrete("Bls12381Fp", "BytesN<FP_SERIALIZED_SIZE>", {})

    def test_wrong_version_and_incomplete_inventory_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "index.html").write_text('<span class="version">30.0.0</span>')
            with self.assertRaisesRegex(ValueError, "rustdoc"):
                traits.inventory(root)
        with self.assertRaisesRegex(ValueError, "drift"):
            traits.check([], [])


@unittest.skipUnless(os.environ.get("RATTLE_PARITY_DOCS"), "requires pinned SDK rustdoc")
class PinnedGuest(unittest.TestCase):
    def test_try_from_val_full_manifest_and_replacements(self):
        docs = Path(os.environ["RATTLE_PARITY_DOCS"])
        document = (docs / generate.TRAIT_PAGE).read_text()
        seen, excluded, full = generate.inventory(document)
        generate.check(seen, excluded, full)
        self.assertEqual(Counter(row[2] for row in full), {"guest": 231, "raw environment": 156})
        self.assertEqual({row[6] for row in full}, {"impl", "trait"})
        self.assertTrue(any(" where " in row[4] for row in full))
        self.assertTrue(any("soroban_sdk::Symbol" in row[4] and row[2] == "guest" for row in full))
        self.assertTrue(any("Symbol" in row[3].split(",") for row in full))

        # Page order and whitespace have no effect. Bounds, associated
        # errors, method signatures and the linked type identities do.
        prefix, *entries = document.split(generate.IMPLEMENTATION)
        reordered = generate.IMPLEMENTATION.join([prefix, *reversed(entries)])
        reordered = reordered.replace("E: Env,</div></h3>", "E:  Env,</div></h3>")
        self.assertEqual(full, generate.inventory(reordered)[2])
        body = generate.IMPLEMENTATION.join(entries)
        for before, after in [
            ("E: Env,</div></h3>", "E: Other,</div></h3>"),
            (" = Error</h4>", " = OtherError</h4>"),
            ("_env: &amp;", "e2: &amp;"),
            ('href="struct.Symbol.html"', 'href="struct.Other.html"'),
        ]:
            altered = body.replace(before, after, 1)
            self.assertNotEqual(altered, body)
            with self.subTest(before=before), self.assertRaises(ValueError):
                generate.check(*generate.inventory(prefix + generate.IMPLEMENTATION + altered))
        altered = [(*full[0][:4], "different", *full[0][5:]), *full[1:]]
        with self.assertRaisesRegex(ValueError, "drift"):
            generate.check(seen, excluded, altered)
        with self.assertRaisesRegex(ValueError, "differ"):
            generate.check({}, excluded, full)
        with self.assertRaisesRegex(ValueError, "differ"):
            generate.check(seen, [excluded[1], *excluded[1:]], full)

    def test_try_from_val_duplicates_and_removals(self):
        docs = Path(os.environ["RATTLE_PARITY_DOCS"])
        prefix, *entries = (docs / generate.TRAIT_PAGE).read_text().split(generate.IMPLEMENTATION)
        # Replace a different declaration to leave 387 headings. Test a
        # raw wrapper as well as the first ordinary guest conversion.
        for repeated in [entries[0], next(row for row in entries if "AddressObject" in row.split("</h3>")[0])]:
            duplicate = generate.IMPLEMENTATION.join([prefix, *entries[:-1], repeated])
            with self.assertRaisesRegex(ValueError, "duplicate TryFromVal"):
                generate.inventory(duplicate)
        missing = generate.IMPLEMENTATION.join([prefix, *entries[:-1]])
        with self.assertRaisesRegex(ValueError, "386 impls"):
            generate.inventory(missing)

    def test_full_manifest_and_equal_count_drift(self):
        docs = Path(os.environ["RATTLE_PARITY_DOCS"])
        eligible, full = traits.inventory(docs)
        traits.check(eligible, full)
        self.assertEqual(Counter(row[3] for row in full), {
            "guest": 86, "raw environment": 250, "uninhabited source": 2,
        })
        self.assertEqual(sum(len(row[5].split(",")) for row in full), 393)
        self.assertIn(("IntoVal", "Bls12381Fp2", "BytesN<96>"), eligible)
        self.assertIn(("TryFrom", "&Val", "Error"), eligible)
        self.assertIn(("From", "xdr::Error", "ConversionError"), eligible)
        self.assertIn(("From", "xdr::ScError", "Val"), eligible)
        self.assertIn(("From", "&xdr::ScError", "Val"), eligible)
        self.assertNotIn(("From", "Symbol", "Val"), eligible)
        altered = [(*full[0][:-1], "struct.Mistake.html"), *full[1:]]
        with self.assertRaisesRegex(ValueError, "drift"):
            traits.check(eligible, altered)
        with self.assertRaisesRegex(ValueError, "differ"):
            traits.check([eligible[1], *eligible[1:]], full)
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp)
            traits.generate(docs, output)
            self.assertEqual((output / "traits.tsv").read_text(), traits.tsv(eligible))
            self.assertEqual((output / "trait-inventory.tsv").read_text(), traits.tsv(full))


if __name__ == "__main__":
    unittest.main()
