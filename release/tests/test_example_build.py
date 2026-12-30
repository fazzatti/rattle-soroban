"""Guard the example layout and run each deploy script with offline tools."""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from .guides import EXAMPLES, check_contents, check_path


class RepositoryScope(unittest.TestCase):
    def test_public_files(self):
        for name in ("examples/README.md", "examples/token/token.rt",
                     "examples/token/README.md", "examples/token/deploy.sh",
                     "compiler/src/lib.rs", "compiler/tests/host/tests/protocol.rs"):
            check_path(Path(name))
        check_contents(Path("guide.md"), "Build with `--optimize-for memory`.")

    def test_rejects_other_example_files_and_private_work_anywhere(self):
        for name in ("examples/build.sh", "examples/token/lib.rs",
                     "examples/token/rust/Cargo.toml", "examples/token/testnet/run.py",
                     "examples/token/proof/spec.json", "examples/token/run.sh",
                     "examples/token/client.py", "examples/token/Makefile",
                     "examples/token/contract.wasm", "compiler/benches/run.rs",
                     "tools/benchmarks/run.sh", "docs/measurements.csv",
                     "scripts/resource-fees.py", "release/performance-report.json",
                     "tools/testnet/results.json", "tools/rust/lib.rs",
                     "compiler/tests/parity/resources/log.txt", "compiler/tests/host/guest/lib.rs"):
            with self.subTest(name=name), self.assertRaises(SystemExit):
                check_path(Path(name))

    def test_rejects_disguised_inputs(self):
        for name, text in [
            ("tools/Cargo.toml", '[lib]\ncrate-type = ["cdylib"]'),
            ("Cargo.toml", '[[bench]]\nname = "run"'),
            ("examples/a/a.rt", "#![no_std]"),
            ("examples/a/deploy.sh", "echo hello"),
            ("examples/a/deploy.sh", "rattle-soroban build a.rt --unverified\n"
                                     "stellar contract deploy --network testnet"),
            ("README.md", "Benchmarking"),
            ("docs/usage.md", "Resource\nfees"),
            ("nested/Guide.MD", "Memory reduction"),
            ("docs/results.mdx", "CPU **instructions**"),
            ("docs/intro.md", "Memory usage"),
            ("tests/cases.rs", "#[" + "bench]"),
            ("scripts/inputs.py", "minResource" + "Fee"),
            ("fixture.json", "mem" + "Bytes"),
            ("tools/run.rs", "criterion_" + "group!(group, call)"),
        ]:
            with self.subTest(name=name), self.assertRaises(SystemExit):
                check_contents(Path(name), text)


class Deployment(unittest.TestCase):
    def setUp(self):
        work = TemporaryDirectory(prefix="rattle deployment ")
        self.addCleanup(work.cleanup)
        self.folder = Path(work.name)
        self.log = self.folder / "steps"
        self.env = dict(PATH=f"{self.folder}:/usr/bin:/bin", TMPDIR=str(self.folder),
                        HOME=str(self.folder), STEPS=str(self.log))
        self.tool("rattle-soroban", r"""
[[ $1 == build && $2 == *.rt && -s $2 && $3 == --smt-dir && $5 == -o ]] || exit 1
[[ $4 == "$TMPDIR/"* && $6 == "$TMPDIR/"* ]] || exit 1
echo "$2" >> "$STEPS"
[[ ${FAIL_BUILD:-0} != 1 ]] || exit 1
echo "$2" > "$6"
""")
        self.tool("stellar", r"""
if [[ "$1 $2" == 'keys public-key' ]]; then
    printf 'G%055d\n' "$([[ $3 == alice ]] && echo 2 || echo 3)"
    exit
fi
[[ $1 == contract && " $* " == *" --network testnet "* ]] || exit 1
case $2 in
    id) [[ "$*" == *"--asset native"* ]] || exit 1 ;;
    deploy)
        [[ " $* " == *" --source alice "* && " $* " == *" --optimize=false "* ]] || exit 1
        while [[ $1 != --wasm ]]; do shift; done
        [[ -s $2 && $2 == "$TMPDIR/"* ]] || exit 1
        echo "deploy $(cat "$2")" >> "$STEPS"
        if [[ ${FAIL_DEPLOY:-0} == 1 ]]; then echo bad-id; exit; fi
        ;;
    invoke)
        [[ " $* " == *" -- bind_token "* && " $* " == *" --send=yes "* ]] || exit 1
        echo bind >> "$STEPS"
        exit
        ;;
    *) exit 1 ;;
esac
printf 'C%055d\n' 2 | tr 0 A
""")

    def tool(self, name, body):
        tool = self.folder / name
        tool.write_text("#!/bin/bash\nset -euo pipefail\n" + body)
        tool.chmod(0o755)

    def run_script(self, script, *args, **env):
        self.log.write_text("")
        return subprocess.run(
            ["bash", script, *args], cwd=self.folder, env={**self.env, **env},
            capture_output=True, text=True, timeout=10,
        )

    def test_every_script_builds_before_deployment_and_returns_the_id(self):
        scripts = sorted(EXAMPLES.glob("*/deploy.sh"))
        self.assertTrue(scripts)
        for script in scripts:
            with self.subTest(script=script):
                source = sorted(p.name for p in script.parent.glob("*.rt"))
                args = ["alice"]
                steps = source + [f"deploy {name}" for name in source]
                if script.parent.name == "rwa":
                    args.append("issuer")
                    steps.append("bind")
                result = self.run_script(script, *args)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertRegex(result.stdout, r"^C[A-Z2-7]{55}\n$")
                self.assertEqual(self.log.read_text().splitlines(), steps)
                self.assertNotEqual(self.run_script(script).returncode, 0)
                self.assertNotEqual(self.run_script(script, *args, FAIL_BUILD="1").returncode, 0)
                self.assertNotIn("deploy", self.log.read_text())
                self.assertNotEqual(self.run_script(script, *args, FAIL_DEPLOY="1").returncode, 0)
                self.assertNotIn("bind", self.log.read_text())

    def test_validate_deployment_arguments(self):
        for name, arg in [("vault", "bad-id"), ("rwa", "alice")]:
            self.assertNotEqual(self.run_script(EXAMPLES / name / "deploy.sh", "alice", arg).returncode, 0)
            self.assertEqual(self.log.read_text(), "")


if __name__ == "__main__":
    unittest.main()
