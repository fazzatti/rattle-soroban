"""Build receipts and strict workflow checks without a compiler or SDK."""

import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import build_info
import report
import test_report
import uploads
from observations import SUITES, sha


class Receipts(unittest.TestCase):
    def setUp(self):
        self.fixture = test_report.Resources()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.root = self.fixture.root
        self.host = self.root / "host/Cargo.toml"
        self.guest = self.root / "workspace/Cargo.toml"
        self.build = self.fixture.path / build_info.FILE
        for manifest, package in ((self.host, "support/delegate"), (self.guest, "count")):
            member = manifest.parent / package
            member.mkdir(parents=True)
            (member / "Cargo.toml").write_text(package)
            manifest.write_text("workspace")
            manifest.with_name("Cargo.lock").write_text("locked")
        env = patch.dict(os.environ, {"RUSTFLAGS": "-Cprivate=/example", "UNRELATED": "private"},
                         clear=True)
        env.start()
        self.addCleanup(env.stop)
        self.tools = patch("build_info.subprocess.run", side_effect=self.tool)
        self.versions = self.tools.start()
        self.addCleanup(self.tools.stop)

    @staticmethod
    def tool(argv, **kwargs):
        name, arg = argv
        assert arg == "--version"
        version = {"cargo": "1.96.0", "rustc": "1.96.0", "stellar": "25.1.0"}[name]
        banner = f"{name} {version} (private details)\n/private/build\n"
        return subprocess.CompletedProcess(argv, 0, stdout=banner.encode())

    def receipt(self, cli=""):
        self.assertEqual(build_info.start(self.build, self.guest, cli, self.host), "25.1.0")
        return build_info.read(self.build)

    def measure(self, name, suites=("parity",), before=None):
        output = self.root / name
        output.mkdir()
        report.run(self.root, output, list(suites), before,
                   check_budget=True, require_build_info=True)
        return output

    def test_build_options_are_hashed_and_banners_reduced_to_versions(self):
        data = self.receipt()
        self.assertEqual(self.versions.call_count, 3)
        self.assertEqual(data["overrides"], {"RUSTFLAGS": sha(b"-Cprivate=/example")})
        self.assertEqual(data["guest"]["lock_sha256"], sha(b"locked"))
        raw = self.build.read_text()
        for value in ("private", "UNRELATED", str(self.root), "/example"):
            self.assertNotIn(value, raw)
        for bad in ({"cwd": "/private"}, {"overrides": {"UNRELATED": sha(b"")}},
                    {"stellar": "/path"}, {"options": ["--optimize=false"]}):
            with self.assertRaises(ValueError):
                build_info.validate(data | bad)
        build_info.finish(self.build, self.guest, self.host)
        for file in [self.guest.with_name("Cargo.lock"), self.host.parent / "support/delegate/Cargo.toml",
                     self.guest.parent / "count/Cargo.toml", self.host]:
            original = file.read_text()
            file.write_text("different")
            with self.assertRaisesRegex(ValueError, "changed during comparison"):
                build_info.finish(self.build, self.guest, self.host)
            file.write_text(original)
        os.environ["CARGO_PROFILE_RELEASE_OPT_LEVEL"] = "3"
        with self.assertRaisesRegex(ValueError, "overrides changed"):
            build_info.finish(self.build, self.guest, self.host)

    def test_legacy_baseline_still_checks_the_actual_rust_calls(self):
        # Make this a passing workload so a metadata error is independent of the budget.
        for call in self.fixture.calls:
            for key in list(call):
                if key.startswith("rust_"):
                    call["rattle_" + key[5:]] = call[key]
        self.fixture.costs = [test_report.charge("WasmInsnExec", 154, 154)]
        self.fixture.save()
        old = self.fixture.compare("old")
        with self.assertRaisesRegex(ValueError, "missing reference build"):
            self.measure("stale")
        data = self.receipt("25.1.0")
        self.assertEqual(self.versions.call_count, 2)
        fresh = self.measure("fresh", before=old)
        self.assertIn("rustc 1.96.0", (fresh / "report.md").read_text())
        uploads.workload(fresh)
        receipt = fresh / "parity" / build_info.FILE
        self.assertEqual(data, json.loads(receipt.read_bytes()))
        self.build.write_text(json.dumps(data | {"cargo": "1.95.0"}))
        with self.assertRaisesRegex(ValueError, "reference build changed from baseline"):
            self.measure("drift", before=fresh)
        receipt.write_text(self.build.read_text())
        with self.assertRaisesRegex(ValueError, "changed reference build"):
            uploads.workload(fresh)
        with self.assertRaisesRegex(ValueError, "changed input build.json"):
            self.measure("tampered", before=fresh)
        self.fixture.calls[0]["request_sha256"] = sha(b"other")
        self.fixture.save()
        with self.assertRaisesRegex(ValueError, "Rust reference calls changed"):
            self.measure("wrong", before=old)

    def test_unknown_metadata_stays_out_of_the_archive(self):
        self.build.write_text(json.dumps(self.receipt() | {"cwd": "/example"}))
        with self.assertRaisesRegex(ValueError, "unexpected reference build fields"):
            self.measure("unknown")
        self.assertFalse((self.root / "unknown/parity" / build_info.FILE).exists())

    def test_mixed_tools_hosts_flags_and_incomplete_runs_fail_before_publication(self):
        copy = self.root / SUITES["migration"]
        original = self.fixture.compare("baseline")
        shutil.copytree(original / "parity", copy)
        data = self.receipt()
        changed = {"manifests_sha256": sha(b"new"), "lock_sha256": sha(b"locked")}
        for key, value in (("missing", None), ("host", changed), ("guest", changed),
                           ("rustc", "1.95.0"), ("stellar", "25.2.0"), ("overrides", {})):
            if value is not None:
                (copy / build_info.FILE).write_text(json.dumps(data | {key: value}))
            with self.assertRaisesRegex(ValueError, "reference build|reference workspace"):
                self.measure("mixed-" + key, ("parity", "migration"))
            self.assertFalse((self.root / ("mixed-" + key) / "manifest.json").exists())
        self.assertIsNotNone(build_info.consistent({"parity": data, "stellar": data | {"guest": changed}}))


class StrictWorkflow(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.script = self.root / "compiler/tests/parity/resources/benchmark.sh"
        self.script.parent.mkdir(parents=True)
        shutil.copyfile(Path(__file__).with_name(self.script.name), self.script)
        # No actual toolchain, network or repository paths are available to the driver.
        tools = self.root / "bin"
        tools.mkdir()
        basic = {cmd: f'exec "{shutil.which(cmd)}" "$@"' for cmd in ("mkdir", "dirname", "mktemp")}
        for cmd, script in {
            **basic,
            "make": """
                echo "$*|$SDK_TOOLCHAIN|$STELLAR_EXAMPLES|$RATTLE|$RATTLE_SDK_CARGO_TARGET" >> trace
                exit "${MAKE_STATUS:-0}"
            """,
            "python3": """
                printf '<%s>' "$@" >> trace
                echo >> trace
                case "$2" in
                */report.py)
                    if [[ $VALID == 1 ]]; then
                        mkdir "$6"
                        : > "$6/manifest.json"
                    fi
                    exit "$BUDGET"
                    ;;
                */uploads.py) exit 0 ;;
                *) exit 1 ;;
                esac
            """,
        }.items():
            file = tools / cmd
            file.write_text("#!/bin/bash\nset -eu\n" + script)
            file.chmod(0o700)
        self.env = dict(PATH=str(tools), CARGO_NET_OFFLINE="true", RATTLE_DOWNLOADS="cache",
                        RATTLE="my wrapper", RATTLE_SDK_CARGO_TARGET="guest cache",
                        BENCHMARK_OUT="new run", VALID="1", BUDGET="0")
        self.trace = self.root / "trace"

    def invoke(self, **overrides):
        return subprocess.run(["/bin/bash", self.script], env=self.env | overrides,
                              capture_output=True, text=True)

    def test_missing_local_sources_and_prover_are_caught_before_runners(self):
        result = self.invoke()
        self.assertIn("STELLAR_EXAMPLES", result.stderr)
        self.assertFalse(self.trace.exists())
        result = self.invoke(STELLAR_EXAMPLES=".", RATTLE_DOWNLOADS="", MAKE_STATUS="1")
        self.assertIn("RATTLE_DOWNLOADS", result.stderr)
        self.assertTrue(self.trace.read_text().startswith("-q target/prover/ready|"))

    def test_preserves_overrides_and_separate_uploads_on_budget_miss(self):
        (self.root / "old calls").mkdir()
        (self.root / "old calls/manifest.json").touch()
        result = self.invoke(STELLAR_EXAMPLES=".", BENCHMARK_BEFORE="old calls",
                             SDK_TOOLCHAIN="pinned", BUDGET="7")
        self.assertEqual(result.returncode, 7, result.stderr)
        runners, calls, uploads = self.trace.read_text().splitlines()
        self.assertEqual(runners, "-j1 test-parity test-stellar test-sdk test-integers "
                         "test-conversions|pinned|.|my wrapper|guest cache")
        self.assertIn("report.py><--check-budget><--require-build-info><--out><new run/calls>", calls)
        self.assertIn("uploads.py><new run/calls><--out><new run/uploads>", uploads)
        for command in (calls, uploads):
            self.assertTrue(command.endswith("<--before><old calls>"))
        self.assertNotEqual(self.invoke(STELLAR_EXAMPLES=".").returncode, 0)
        self.assertEqual(len(self.trace.read_text().splitlines()), 3)

    def test_incomplete_report_skips_uploads_and_suite_failure_skips_comparison(self):
        (self.root / "target/stellar/sources").mkdir(parents=True)
        self.assertEqual(self.invoke(VALID="0", BUDGET="9").returncode, 9)
        self.assertEqual(self.invoke(MAKE_STATUS="8", BENCHMARK_OUT="").returncode, 8)
        calls = self.trace.read_text()
        self.assertIn("|1.96.0|", calls)
        self.assertNotIn("uploads.py", calls)
        self.assertEqual(calls.count("report.py"), 1)
        self.assertNotIn("--before", calls)

    def test_successful_run_chooses_a_new_directory_and_uses_installed_prover(self):
        result = self.invoke(STELLAR_EXAMPLES=".", BENCHMARK_BEFORE="missing")
        self.assertIn("BENCHMARK_BEFORE", result.stderr)
        self.assertFalse(self.trace.exists())
        result = self.invoke(STELLAR_EXAMPLES=".", RATTLE_DOWNLOADS="", BENCHMARK_OUT="")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(list(self.root.glob("target/resources/strict.*/calls/manifest.json"))), 1)
        calls = self.trace.read_text()
        self.assertTrue(calls.startswith("-q target/prover/ready|"))
        self.assertEqual(calls.count("uploads.py"), 1)


if __name__ == "__main__":
    unittest.main()
