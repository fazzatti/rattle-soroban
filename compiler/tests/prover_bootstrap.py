"""Offline checks for verified prover recovery on clean development builds."""

import hashlib
import importlib.util
import io
import os
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

PROVER = Path(__file__).resolve().parents[1] / "prover"
spec = importlib.util.spec_from_file_location("bootstrap", PROVER / "bootstrap.py")
bootstrap = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bootstrap)


class Bootstrap(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.work = Path(work.name)
        self.bundle = self.work / "rattle-soroban-macos-arm64"
        self.output = self.work / "out"
        self.output.mkdir()

    def archive(self, entries):
        with self.bundle.open("wb") as out:
            out.write(b"launch")
            with tarfile.open(fileobj=out, mode="w:gz") as tar:
                for path in entries:
                    item = tarfile.TarInfo(path)
                    if path.endswith("link"):
                        item.type = tarfile.SYMTYPE
                        item.linkname = "/"
                        tar.addfile(item)
                    elif path.endswith("/"):
                        item.type = tarfile.DIRTYPE
                        tar.addfile(item)
                    else:
                        item.size = len(path)
                        item.mode = 0o755 if path.endswith("rattle") else 0o644
                        tar.addfile(item, io.BytesIO(path.encode()))
            out.write(b"trailing launcher data")
        return hashlib.sha256(self.bundle.read_bytes()).hexdigest()

    def recover(self, paths):
        digest = self.archive(paths)
        with patch.multiple(bootstrap, SHA256=digest, OFFSET=6):
            bootstrap.recover(self.bundle, self.output)

    def test_only_linux_proof_inputs_are_materialized(self):
        other = ["./prover/", "./prover/elfuse", "./prover/ready", "./bin/stellar",
                 "./prover/logic/", "./bin/rattle-soroban"]
        folders = {"logic", "external", "notices", "bazel-out", "antt"}
        paths = [f"./prover/{key}" + ("/lib" if key in folders else "")
                 for key in bootstrap.RESOURCES]
        self.recover(other + paths)
        self.assertEqual({p.name for p in self.output.iterdir()}, bootstrap.RESOURCES)
        self.assertTrue(os.access(self.output / "rattle", os.X_OK))
        self.assertEqual((self.output / "logic/lib").read_text(), "./prover/logic/lib")
        self.assertFalse(os.access(self.output / "logic/lib", os.X_OK))

    def test_wrong_release_fails_before_extraction(self):
        self.archive(["prover/rattle"])
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            bootstrap.recover(self.bundle, self.output)
        self.assertEqual(list(self.output.iterdir()), [])

    def test_missing_and_non_regular_entries_are_rejected(self):
        for path, error in [
            ("./prover/rattle", "missing prover"),
            ("prover/logic/link", "unexpected prover"),
            ("prover/logic/../../escape", "unexpected prover"),
        ]:
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, error):
                self.recover([path])
        self.assertFalse((self.work / "escape").exists())

    def test_existing_files_are_never_replaced(self):
        original = self.output / "rattle"
        original.write_bytes(b"original")
        with self.assertRaises(FileExistsError):
            self.recover(["prover/rattle"])
        self.assertEqual(original.read_bytes(), b"original")

    def test_download_failures_and_digest_failures_are_distinct(self):
        # No real network or toolchain. An unavailable upstream tag can
        # trigger the mirror. An invalid archive must always stop the build.
        target = self.work / "target"
        ready = target / "prover/ready"
        ready.parent.mkdir(parents=True)
        ready.write_text("existing")
        for name, script in [
            ("uname", "echo Linux x86_64"),
            ("curl", """
                echo "$*" >> "$TRACE"
                while test "$1" != --output; do shift; done
                printf corrupted > "$2"
                if test "$CASE" != 200; then printf %s "$CASE"; exit 22; fi
                printf 200
            """),
        ]:
            binary = self.work / name
            binary.write_text("#!/bin/sh\n" + script)
            binary.chmod(0o755)
        trace = self.work / "trace"
        for status in ["404", "410", "500", "200", "000", "offline"]:
            with self.subTest(status=status):
                trace.write_text("")
                env = dict(os.environ, CARGO_TARGET_DIR=str(target),
                           PATH=f"{self.work}:{os.environ['PATH']}",
                           RATTLE_DOWNLOADS="", CASE=status, TRACE=str(trace))
                if status == "offline":
                    self.bundle.write_bytes(b"damaged")
                    env["RATTLE_DOWNLOADS"] = str(self.work)
                result = subprocess.run(["bash", PROVER / "prepare.sh"], env=env,
                                        text=True, capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(ready.read_text(), "existing")
                self.assertEqual(list(target.iterdir()), [ready.parent])
                self.assertEqual(self.bundle.name in trace.read_text(), status in {"404", "410"})
                if status == "offline":
                    self.assertEqual(trace.read_text(), "")
                    self.assertIn("unexpected SHA-256", result.stderr)
                if status == "200":
                    self.assertIn("FAILED", result.stdout)


if __name__ == "__main__":
    unittest.main()
