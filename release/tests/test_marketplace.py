"""Exercise the Marketplace safeguards without contacting either service."""

import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile, ZipInfo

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


class ExtensionPackage(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.editor = Path(folder.name)
        self.path = self.editor / "editor.vsix"
        self.manifest = {
            "publisher": "fazzatti", "name": "rattle-soroban", "version": "1.2.3",
            "displayName": "Rattle for Soroban", "description": "Language support",
            "categories": ["Programming Languages"], "icon": "assets/icon.png",
            "keywords": ["soroban"], "engines": {"vscode": "^1.110.0"},
            "repository": {"url": "https://example.org/project.git"},
            "homepage": "https://example.org/editor", "bugs": {"url": "https://example.org/issues"},
            "license": "SEE LICENSE IN LICENSE.txt",
        }
        self.xml = """<PackageManifest><Metadata>
            <Identity Publisher="fazzatti" Id="rattle-soroban" Version="1.2.3" />
            <DisplayName>Rattle for Soroban</DisplayName><Description>Language support</Description>
            <Categories>Programming Languages</Categories><Tags>soroban,rattle</Tags>
            <Properties>
              <Property Id="Microsoft.VisualStudio.Code.Engine" Value="^1.110.0"/>
              <Property Id="Microsoft.VisualStudio.Services.Links.Source" Value="https://example.org/project.git"/>
              <Property Id="Microsoft.VisualStudio.Services.Links.Support" Value="https://example.org/issues"/>
              <Property Id="Microsoft.VisualStudio.Services.Links.Learn" Value="https://example.org/editor"/>
            </Properties>
            <License>extension/LICENSE.txt</License><Icon>extension/assets/icon.png</Icon>
            </Metadata><Assets>
              <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json"/>
              <Asset Type="Microsoft.VisualStudio.Services.Content.Details" Path="extension/readme.md"/>
              <Asset Type="Microsoft.VisualStudio.Services.Content.Changelog" Path="extension/changelog.md"/>
              <Asset Type="Microsoft.VisualStudio.Services.Content.License" Path="extension/LICENSE.txt"/>
              <Asset Type="Microsoft.VisualStudio.Services.Icons.Default" Path="extension/assets/icon.png"/>
            </Assets></PackageManifest>"""
        files = ["README.md", "CHANGELOG.md", "assets/icon.png", "LICENSE", "dist/server.wasm"]
        source = dict(self.manifest, scripts={"build": "build"}, files=files, license="MIT")
        (self.editor / "package.json").write_text(json.dumps(source))
        for name in files:
            file = self.editor / name
            file.parent.mkdir(exist_ok=True)
            file.write_text(name)
        self.entries = {
            "[Content_Types].xml": "<Types/>",
            "extension/readme.md": "README.md",
            "extension/changelog.md": "CHANGELOG.md",
            "extension/assets/icon.png": "assets/icon.png",
            "extension/LICENSE.txt": "LICENSE",
            "extension/dist/server.wasm": "dist/server.wasm",
        }

    def package(self):
        with ZipFile(self.path, "w") as vsix:
            vsix.writestr("extension/package.json", json.dumps(self.manifest))
            vsix.writestr("extension.vsixmanifest", self.xml)
            for name, contents in self.entries.items():
                vsix.writestr(name, contents)
        return self.path

    def test_build_checks_all_payloads_and_returns_the_vsix_digest(self):
        path = self.package()
        self.assertEqual(check_package(path, editor=self.editor), hashlib.sha256(path.read_bytes()).hexdigest())

    def test_rejects_an_old_package(self):
        self.manifest["version"] = "1.2.2"
        with self.assertRaisesRegex(SystemExit, "package.json"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_different_publisher(self):
        self.manifest["publisher"] = "other"
        with self.assertRaisesRegex(SystemExit, "package.json"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_different_vsix_identity(self):
        self.xml = self.xml.replace('Id="rattle-soroban"', 'Id="other"')
        with self.assertRaisesRegex(SystemExit, "VSIX manifest"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_development_scripts_in_the_installed_manifest(self):
        self.manifest["scripts"] = {"build": "build"}
        with self.assertRaisesRegex(SystemExit, "runtime manifest"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_different_gallery_description(self):
        self.xml = self.xml.replace("Language support", "Other content")
        with self.assertRaisesRegex(SystemExit, "Description"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_different_support_link(self):
        self.xml = self.xml.replace("example.org/issues", "example.org/other")
        with self.assertRaisesRegex(SystemExit, "Support link"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_mismatched_engine(self):
        self.xml = self.xml.replace("^1.110.0", "^1.111.0")
        with self.assertRaisesRegex(SystemExit, "engine"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_missing_gallery_keyword(self):
        self.xml = self.xml.replace("soroban,rattle", "rattle")
        with self.assertRaisesRegex(SystemExit, "keywords"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_gallery_asset_pointing_to_the_wrong_existing_file(self):
        self.xml = self.xml.replace("extension/readme.md", "extension/changelog.md")
        with self.assertRaisesRegex(SystemExit, "gallery assets"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_an_unlisted_file(self):
        self.entries["extension/node_modules/dependency/index.js"] = "extra"
        with self.assertRaisesRegex(SystemExit, "unexpected files"):
            check_package(self.package(), editor=self.editor)

    def test_rejects_a_duplicate_manifest(self):
        self.entries["extension/package.json"] = json.dumps(self.manifest)
        with self.assertWarns(UserWarning):
            path = self.package()
        with self.assertRaisesRegex(SystemExit, "duplicate"):
            check_package(path, editor=self.editor)

    def test_rejects_the_executable_bit_on_the_worker_module(self):
        wasm = ZipInfo("extension/dist/server.wasm")
        wasm.external_attr = 0o100755 << 16
        self.entries[wasm] = self.entries.pop(wasm.filename)
        with self.assertRaisesRegex(SystemExit, "executable"):
            check_package(self.package(), editor=self.editor)

    def test_build_rejects_a_replaced_wasm(self):
        self.entries["extension/dist/server.wasm"] = "another build"
        with self.assertRaisesRegex(SystemExit, "differs from the build"):
            check_package(self.package(), editor=self.editor)

    def test_approved_package_is_checked_without_rebuilding_the_server(self):
        path = self.package()
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        (self.editor / "dist/server.wasm").unlink()
        self.assertEqual(check_package(path, approved_sha256=digest, editor=self.editor), digest)

    def test_rejects_a_different_package_after_approval_even_at_the_same_version(self):
        digest = hashlib.sha256(self.package().read_bytes()).hexdigest()
        self.entries["extension/dist/server.wasm"] = "different"
        with self.assertRaisesRegex(SystemExit, "approved artifact"):
            check_package(self.package(), approved_sha256=digest, editor=self.editor)

    def test_empty_approval_cannot_select_build_mode(self):
        with self.assertRaisesRegex(SystemExit, "approved artifact"):
            check_package(self.package(), approved_sha256="", editor=self.editor)
