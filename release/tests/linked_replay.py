"""Challenge the independent reader with changes to a real linked build."""
import argparse
import json
from pathlib import Path
import shutil
import sys
from tempfile import TemporaryDirectory
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "compiler/tests/parity/resources"))
import replay


class LinkedReplay(unittest.TestCase):
    def test_recheck_the_original_roles_outcomes_and_endpoints(self):
        manifest = ROOT / "examples/regulated-vault.toml"
        with TemporaryDirectory() as temp:
            bundle = Path(temp) / "linked"
            shutil.copytree(self.source, bundle)

            def verify():
                return replay.linked(bundle, manifest)

            self.assertTrue(verify())
            for role in ("asset", "policy", "vault"):
                with self.subTest(role=role):
                    receipt = bundle / role / "receipt.json"
                    original = receipt.read_bytes()
                    receipt.write_bytes(original + b" ")
                    with self.assertRaisesRegex(ValueError, "changed linked role"):
                        verify()
                    receipt.write_bytes(original)

            path = bundle / "link.json"
            original = path.read_bytes()
            for key, reason in [
                ("manifest", "wrong linked manifest"),
                ("drop", "incomplete linked execution"),
                ("outcome", "wrong transaction outcome"),
                ("endpoint", "wrong endpoint"),
                ("header", "invalid linked header"),
            ]:
                with self.subTest(change=key):
                    index = json.loads(original)
                    query = None
                    if key == "manifest":
                        index["manifest_sha256"] = "replaced"
                    elif key == "drop":
                        index["steps"].pop()
                    elif key == "outcome":
                        index["steps"][4]["committed"] = True
                    else:
                        suffix = "-1.json" if key == "endpoint" else ".smt2"
                        name = "transitions/step-05" + suffix
                        query = bundle / name
                        content = query.read_bytes()
                        if key == "endpoint":
                            case = json.loads(content)
                            case["arguments"]["redemption"] = "2"
                            query.write_text(json.dumps(case))
                        else:
                            query.write_bytes(b"; replacement\n" + content)
                        # A fresh file digest alone cannot establish the expected claim.
                        index["files"][name] = replay.sha(query.read_bytes())
                    path.write_text(json.dumps(index))
                    with self.assertRaisesRegex(ValueError, reason):
                        verify()
                    if query is not None:
                        query.write_bytes(content)
                    path.write_bytes(original)
            self.assertTrue(verify())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="the complete output of verify_examples.py")
    args, options = parser.parse_known_args()
    LinkedReplay.source = args.directory / "linked"
    unittest.main(argv=[sys.argv[0], *options])
