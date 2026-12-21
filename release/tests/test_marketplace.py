"""Exercise the Marketplace safeguards without contacting either service."""

from io import BytesIO
import json
import unittest
from zipfile import ZipFile

from release.marketplace import check_package, tested_run


class MainBuild(unittest.TestCase):
    def setUp(self):
        self.run_data = {
            "id": 91,
            "event": "push",
            "head_branch": "main",
            "head_sha": "abc",
            "conclusion": "success",
            "head_repository": {"full_name": "fazzatti/rattle-soroban"},
            "path": ".github/workflows/release.yml",
        }

    def test_selects_the_successful_main_push(self):
        self.assertEqual(tested_run([self.run_data], "abc"), 91)

    def test_does_not_fall_back_to_a_different_commit(self):
        with self.assertRaises(SystemExit):
            tested_run([self.run_data], "def")

    def test_rejects_a_pull_request(self):
        self.run_data["event"] = "pull_request"
        with self.assertRaises(SystemExit):
            tested_run([self.run_data], "abc")

    def test_rejects_a_feature_branch(self):
        self.run_data["head_branch"] = "feature"
        with self.assertRaises(SystemExit):
            tested_run([self.run_data], "abc")

    def test_rejects_a_fork(self):
        self.run_data["head_repository"]["full_name"] = "example/rattle-soroban"
        with self.assertRaises(SystemExit):
            tested_run([self.run_data], "abc")

    def test_rejects_a_failed_build_even_if_it_produced_a_vsix(self):
        self.run_data["conclusion"] = "failure"
        with self.assertRaises(SystemExit):
            tested_run([self.run_data], "abc")

    def test_rejects_a_different_workflow(self):
        self.run_data["path"] = ".github/workflows/other.yml"
        with self.assertRaises(SystemExit):
            tested_run([self.run_data], "abc")


class ExtensionIdentity(unittest.TestCase):
    def setUp(self):
        self.manifest = {"publisher": "fazzatti", "name": "rattle-soroban", "version": "1.2.3"}
        self.identity = '<Identity Publisher="fazzatti" Id="rattle-soroban" Version="1.2.3" />'

    def package(self):
        data = BytesIO()
        with ZipFile(data, "w") as vsix:
            vsix.writestr("extension/package.json", json.dumps(self.manifest))
            vsix.writestr("extension.vsixmanifest",
                          f"<PackageManifest><Metadata>{self.identity}</Metadata></PackageManifest>")
        return data

    def test_matching_identity(self):
        check_package(self.package(), "1.2.3")

    def test_rejects_an_old_package(self):
        with self.assertRaisesRegex(SystemExit, "package.json"):
            check_package(self.package(), "1.2.4")

    def test_rejects_a_different_publisher(self):
        self.manifest["publisher"] = "other"
        with self.assertRaisesRegex(SystemExit, "package.json"):
            check_package(self.package(), "1.2.3")

    def test_rejects_a_different_vsix_identity(self):
        self.identity = '<Identity Publisher="fazzatti" Id="other" Version="1.2.3" />'
        with self.assertRaisesRegex(SystemExit, "VSIX manifest"):
            check_package(self.package(), "1.2.3")
