"""The reviewed examples must retain the exact source produced by migrate."""

import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from annotate import annotate
from check_proofs import INDEXED, INDUCTION, CheckedItem, check


PENDING = "// TODO: specify this method's effects and expected result."
PORT = f"""trait Client {{
    fn balance(who: Address) -> i128;
}}

impl Ledger {{
    pub fn balance(who: Address) -> i128
        {PENDING}
    {{
        read(who)
    }}

    fn __check_auth(
        sig: BytesN<64>,
    ) -> Result<(), Error>
        {PENDING}
    {{
        check(sig)
    }}
}}"""
RULES = """fn __check_auth
reads {}
ensures { result.is_ok() }

fn balance
reads { Balance[who] }
ensures { result == Balance[who] }"""


class Review(unittest.TestCase):
    def test_only_the_requested_slots_change(self):
        expected = PORT.replace(
            PENDING,
            "reads { Balance[who] }\n        ensures { result == Balance[who] }",
            1,
        ).replace(PENDING, "reads {}\n        ensures { result.is_ok() }")
        self.assertEqual(annotate(PORT, RULES), expected)

    def test_no_partial_or_ambiguous_review_is_accepted(self):
        for port, rules in (
            (PORT, RULES.split("\n\n")[0]),
            (PORT, RULES.replace("fn balance", "fn auth")),
            (PORT, RULES + "\n\nfn balance\nreads {}"),
            (PORT, RULES.replace("fn balance", "balance")),
            (PORT, "fn balance"),
            (PORT + "\n" + PORT, RULES),
            (PORT.replace(PENDING, f"reads {{}} {PENDING}", 1), RULES),
            (PORT.replace(PENDING, PENDING + "\n        " + PENDING, 1), RULES),
        ):
            with self.subTest(port=port, rules=rules), self.assertRaises(ValueError):
                annotate(port, rules)


class ProofSet(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        root = Path(work.name)
        self.root = root
        self.proof = root / "proofs" / "ledger"
        for sub in ["source", "rattle", "reviewed", "rules", "proofs/ledger"]:
            (root / sub).mkdir(parents=True)
        (root / "contracts").write_text("ledger\n")
        (root / "verified.txt").write_text("ledger balance __check_auth\n")
        (root / "source/reference-ledger.rt").write_text(PORT)
        (root / "rules/ledger.rules").write_text(RULES)
        verified = annotate(PORT, RULES)
        (root / "reviewed/ledger.rt").write_text(verified)
        (self.proof / "spec.json").write_text(json.dumps([{"typed": verified}]))
        (self.proof / "model.rt").write_text("model")
        data = b"\0asm\x01\0\0\0"
        (root / "rattle/ledger.wasm").write_bytes(data)
        self.digest = hashlib.sha256(data).hexdigest()
        for method in ["balance", "__check_auth"]:
            (self.proof / f"{method}.smt2").write_text(
                f"; {method} counterexample, wasm sha256 {self.digest}\n"
                "(assert false)\n(check-sat)\n"
            )

    def test_raw_vector_steps_test_and_decode_the_same_input(self):
        ty = 'Named("Transfer")'
        expected = CheckedItem(ty, "arg_transfers", "arg_i")
        item = f"(|item_Vec({ty})_Val| arg_transfers arg_i)"
        body = (
            f"(let ((?x73 {item})) "
            f"(and (= (|accepts_{ty}| {item}) 1) (= (|unbox_{ty}| ?x73) 12)))"
        )
        self.assertTrue(expected.occurs(body))
        self.assertTrue(expected.occurs(body.replace("?x73", "?x84")))
        for wrong in [
            body.replace("arg_i", "arg_j"),
            body.replace("arg_transfers", "arg_other"),
            body.replace("accepts_", "other_"),
            body.replace("unbox_", "other_"),
            body.replace("?x73) 12", "?x72) 12"),
            body.replace("arg_i", "arg_j", 1),
            body.replace("_Val|", "_Address|"),
        ]:
            self.assertFalse(expected.occurs(wrong), wrong)
        address = CheckedItem("Address", "arg_signers", "arg_i")
        value = "(|item_Vec(Address)_Val| arg_signers arg_i)"
        self.assertTrue(address.occurs(
            f"(and (= (accepts_Address {value}) 1) (= (unbox_Address {value}) 12))"
        ))

    def test_order_comes_from_the_manifest(self):
        self.assertEqual(
            check(self.root, self.root),
            [f"ledger\t{method}\t{self.digest}" for method in ["balance", "__check_auth"]],
        )

    def test_missing_duplicated_stale_or_swapped_evidence_is_rejected(self):
        for file, replacement in [
            ("verified.txt", "ledger balance"),
            ("verified.txt", "ledger balance balance"),
            ("verified.txt", "ledger balance __check_auth\nledger balance"),
            ("rules/ledger.rules", RULES.replace("reads {}", "modifies {}")),
            ("reviewed/ledger.rt", PORT),
            ("proofs/ledger/spec.json", json.dumps([{"typed": PORT}])),
            ("proofs/ledger/model.rt", ""),
            ("proofs/ledger/balance.smt2", (self.proof / "__check_auth.smt2").read_text()),
            ("proofs/ledger/balance.smt2", f"; balance counterexample, wasm sha256 {self.digest}\n"),
            ("rattle/ledger.wasm", "different bytes"),
        ]:
            target = self.root / file
            original = target.read_bytes()
            with self.subTest(file=file, replacement=replacement):
                target.write_text(replacement)
                with self.assertRaises(ValueError):
                    check(self.root, self.root)
                target.write_bytes(original)

    def test_every_contract_requires_one_entire_port(self):
        manifest = self.root / "contracts"
        for content in ["ledger\nmissing\n", "ledger\nledger\n", ""]:
            with self.subTest(contracts=content), self.assertRaises(ValueError):
                manifest.write_text(content)
                check(self.root, self.root)

    def test_induction_and_step_files_are_distinct_from_entry_files(self):
        # A tiny synthetic ledger checks the same inventory code as the
        # upstream guests without compiling any SDK contracts in this test.
        entry = (self.proof / "__check_auth.smt2").read_text()
        loop = self.proof / "induction" / "__check_auth"
        loop.mkdir(parents=True)
        induction = loop / "step.smt2"
        induction.write_text(entry.replace(" counterexample", " induction step counterexample"))
        item = self.proof / "__check_auth.item.smt2"
        context = self.proof / "__check_auth.context.smt2"
        item.write_text(entry.replace("__check_auth ", "__check_auth.item ")
                        .replace("false", "(not (= signer signer))"))
        context.write_text(entry.replace("__check_auth ", "__check_auth.context ")
                           .replace("false", "(not (= before after))"))
        index = {
            "__check_auth.item": ("signer",),
            "__check_auth.context": ("before", "after"),
        }
        with patch.dict(INDUCTION, {"ledger": {"__check_auth": ("step",)}}), patch.dict(
            INDEXED, {"ledger": index}
        ):
            self.assertEqual(len(check(self.root, self.root)), 2)
            for path in [induction, item, context]:
                saved = path.read_text()
                with self.subTest(proof=path.name):
                    path.unlink()
                    with self.assertRaisesRegex(ValueError, "unexpected proof set"):
                        check(self.root, self.root)
                    path.write_text(entry)
                    with self.assertRaisesRegex(ValueError, "wrong entry|missing indexed"):
                        check(self.root, self.root)
                    path.write_text(saved)
                origin = self.proof / "__check_auth.smt2"
                origin.write_text(saved)
                with self.assertRaisesRegex(ValueError, "wrong entry"):
                    check(self.root, self.root)
                origin.write_text(entry)
            context.write_text(item.read_text())
            with self.assertRaisesRegex(ValueError, "wrong entry"):
                check(self.root, self.root)
            context.write_text(item.read_text().replace("__check_auth.item ", "__check_auth.context "))
            with self.assertRaisesRegex(ValueError, "missing indexed"):
                check(self.root, self.root)

    def test_an_unregistered_review_is_rejected(self):
        (self.root / "rules/unknown.rules").write_text(RULES)
        with self.assertRaisesRegex(ValueError, "unused rules"):
            check(self.root, self.root)


if __name__ == "__main__":
    unittest.main()
