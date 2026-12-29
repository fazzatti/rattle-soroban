"""Repeated example builds must keep matching Wasm and proof bundles."""

from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest


BUILD = Path(__file__).resolve().parents[2] / "examples/build.sh"


class ExampleBuild(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory(prefix="rattle example ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.compiler = self.root / "test compiler"
        self.compiler.write_text("""set -eu
version=$1
shift
test "$1" = build && test "$2" = token.rt || exit 2
shift 2
if test "$version" = second; then test "$1" = --verbose; shift; fi
test "$1" = -o && test "$3" = --smt-dir || exit 3
mkdir "$4"
printf %s "$version" > "$4/spec.json"
printf %s "$version" > "$2"
if test "$version" = failed; then exit 42; fi
""")

    def build(self, version, status=0):
        proc = subprocess.run(
            ["bash", BUILD, "token", "out/proof", "1" if version == "second" else "",
             "bash", self.compiler, version],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(proc.returncode, status, proc.stderr)

    def check_pair(self, path, version):
        self.assertEqual((path / "token.wasm").read_text(), version)
        self.assertEqual((path / "proof/spec.json").read_text(), version)

    def test_keep_last_success_even_if_compiler_writes_before_failure(self):
        self.build("first")
        out = self.root / "out"
        self.check_pair(out, "first")
        self.build("second")
        previous, = out.glob("token-build.*")
        self.check_pair(previous, "first")
        self.check_pair(out, "second")
        self.build("failed", status=42)
        self.check_pair(previous, "first")
        self.check_pair(out, "second")

    def test_leave_unrelated_directory_and_link_untouched(self):
        proof = self.root / "out/proof"
        proof.mkdir(parents=True)
        marker = proof / "keep"
        marker.write_text("unrelated")
        self.build("first", status=1)
        self.assertEqual(marker.read_text(), "unrelated")
        prior = proof.rename(self.root / "bundle")
        (prior / "spec.json").write_text("linked")
        proof.symlink_to(prior, target_is_directory=True)
        self.build("first", status=1)
        self.assertTrue(proof.is_symlink())
        self.assertEqual((proof / "spec.json").read_text(), "linked")
