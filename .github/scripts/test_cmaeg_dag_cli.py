"""Exercise repository reads, CLI reporting, and exit codes with synthetic inputs."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import World

HERE = Path(__file__).resolve().parent


class CliTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="cmaeg-dag-")
        self.addCleanup(temporary.cleanup)
        self.root = self.fixture(temporary.name)

    def fixture(self, directory, bad=False):
        root = Path(directory)
        (root / "api/crates/cmaeg-media").mkdir(parents=True)
        (root / "api/Cargo.toml").write_text('[workspace]\nmembers = ["crates/cmaeg-media"]\n')
        manifest = '[package]\nname = "cmaeg-media"\nversion = "0.1.0"\n'
        lock = 'version = 4\n[[package]]\nname = "cmaeg-media"\nversion = "0.1.0"\n'
        if bad:
            manifest += '[dependencies]\nhyper = "1"\n'
            lock += 'dependencies = ["hyper"]\n[[package]]\nname = "hyper"\nversion = "1.0.0"\nsource = "registry+https://example.invalid/index"\n'
        (root / "api/crates/cmaeg-media/Cargo.toml").write_text(manifest)
        (root / "api/Cargo.lock").write_text(lock)
        return root

    def test_cli_without_cargo_or_network_tools_on_path(self):
        with tempfile.TemporaryDirectory(prefix=".dag-test-") as directory:
            root = self.fixture(directory)
            result = subprocess.run([sys.executable, "-B", str(HERE / "check_cmaeg_dag.py"), str(root), "--json"],
                                    text=True, capture_output=True, env={**os.environ, "PATH": ""})
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads(result.stdout)
            self.assertEqual(report["status"], "pass")
            self.assertEqual(report["checked_leaves"], ["cmaeg-media"])

    def test_cli_policy_and_input_errors_have_distinct_exit_codes(self):
        with tempfile.TemporaryDirectory(prefix=".dag-test-") as directory:
            root = self.fixture(directory, bad=True)
            for malformed, expected in ((False, 1), (True, 2)):
                if malformed:
                    (root / "api/Cargo.lock").write_text("[broken")
                output, errors = io.StringIO(), io.StringIO()
                with redirect_stdout(output), redirect_stderr(errors):
                    code = dag.main([str(root), "--json"])
                self.assertEqual(code, expected)
                self.assertNotIn("Traceback", errors.getvalue())
                self.assertEqual(json.loads(output.getvalue())["status"], "input-error" if malformed else "violation")

    def test_cli_transitive_forwarding_schema_purity(self):
        for token, expected in (("bridge/marker", 1), ("bridge?/marker", 0), ("dep:bridge", 0)):
            with self.subTest(token=token):
                world = World()
                world.forwarding_core(token)
                world.local("cmaeg-tools", '''
[dependencies]
cmaeg-core = { path = "../cmaeg-core", features = ["export"], default-features = false }
''', ["cmaeg-core"])
                world.write(self.root)
                result = subprocess.run(
                    [sys.executable, "-B", str(HERE / "check_cmaeg_dag.py"), str(self.root), "--json"],
                    text=True, capture_output=True, env={**os.environ, "PATH": ""})
                self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
                report = json.loads(result.stdout)
                self.assertEqual(report["status"], "violation" if expected else "pass")
                if expected:
                    self.assertEqual(len(report["diagnostics"]), 1, report)
                    diagnostic = report["diagnostics"][0]
                    self.assertEqual(diagnostic["code"], "LEAF_PURITY")
                    self.assertEqual(diagnostic["root"], "cmaeg-tools")
                    self.assertEqual([p.split()[0] for p in diagnostic["path"]],
                                     ["cmaeg-tools", "cmaeg-core", "meteroid-utoipa"])
                else:
                    self.assertEqual(report["diagnostics"], [])

    def test_cli_human_output_and_require_all_leaves(self):
        with tempfile.TemporaryDirectory(prefix=".dag-test-") as directory:
            root = self.fixture(directory)
            output, errors = io.StringIO(), io.StringIO()
            with redirect_stdout(output), redirect_stderr(errors):
                code = dag.main([str(root), "--require-all-leaves"])
            self.assertEqual(code, 1)
            self.assertIn("1/10 strict leaves", output.getvalue())
            self.assertIn("MISSING_LEAVES", errors.getvalue())

    def test_diagnostics_are_deterministic(self):
        world = World()
        world.local("cmaeg-storage", '[dependencies]\nbridge = "1"', ["bridge"])
        world.package("bridge", ["reqwest", "hyper"])
        world.package("reqwest")
        world.package("hyper")
        first = world.check()
        world.lock["package"].reverse()
        world.lock["package"][-2]["dependencies"].reverse()
        self.assertEqual(first, world.check())

    def test_no_root_argument_uses_repository_default(self):
        output = io.StringIO()
        with patch.object(dag, "REPO", self.root), redirect_stdout(output):
            self.assertEqual(dag.main(["--json"]), 0)
        self.assertEqual(json.loads(output.getvalue())["members"], ["cmaeg-media"])
        self.assertEqual(dag.REPO, HERE.parents[1])

    def test_file_reader_supports_globs_exclusions_and_root_package(self):
        (self.root / "api/Cargo.toml").write_text('''
[package]
name = "cmaeg"
version = "0.1.0"
[workspace]
members = ["crates/*"]
exclude = ["crates/cmaeg-unknown"]
''')
        unknown = self.root / "api/crates/cmaeg-unknown/Cargo.toml"
        unknown.parent.mkdir()
        unknown.write_text('[package]\nname = "cmaeg-unknown"\nversion = "0.1.0"\n')
        with (self.root / "api/Cargo.lock").open("a") as lock:
            lock.write('[[package]]\nname = "cmaeg"\nversion = "0.1.0"\n')
        report = dag.check_repository(self.root)
        self.assertTrue(report.ok, report.diagnostics)
        self.assertEqual(report.members, ("cmaeg", "cmaeg-media"))

    def test_missing_member_and_empty_workspace_fail_closed(self):
        workspace = self.root / "api/Cargo.toml"
        for members, expected in ((["crates/missing"], "member does not exist"),
                                  ([], "no CMAEG members")):
            with self.subTest(members=members):
                workspace.write_text(f"[workspace]\nmembers = {json.dumps(members)}\n")
                with self.assertRaisesRegex(dag.InputError, expected):
                    dag.check_repository(self.root)

    def test_missing_manifest_and_lock_fail_closed(self):
        for relative in ("crates/cmaeg-media/Cargo.toml", "Cargo.lock"):
            with self.subTest(relative=relative):
                path = self.root / "api" / relative
                contents = path.read_text()
                path.unlink()
                with self.assertRaises(OSError):
                    dag.check_repository(self.root)
                path.write_text(contents)

    def test_symlink_member_cannot_escape_api_workspace(self):
        manifest = self.root / "api/crates/cmaeg-media/Cargo.toml"
        outside = self.root / "outside.toml"
        outside.write_text(manifest.read_text())
        manifest.unlink()
        manifest.symlink_to(outside)
        with self.assertRaisesRegex(dag.InputError, "escapes API workspace"):
            dag.check_repository(self.root)

    def test_invalid_toml_and_dependency_tables_fail_closed(self):
        manifest = self.root / "api/crates/cmaeg-media/Cargo.toml"
        for body in ("[dependencies", "dependencies = []"):
            with self.subTest(body=body):
                manifest.write_text(body + '\n[package]\nname = "cmaeg-media"\nversion = "0.1.0"')
                with self.assertRaises(ValueError):
                    dag.check_repository(self.root)

    def test_cli_self_dev_exception_and_human_witnesses(self):
        manifest = self.root / "api/crates/cmaeg-media/Cargo.toml"
        for section, expected in (("dev-dependencies", 0), ("dependencies", 1),
                                  ("build-dependencies", 1)):
            with self.subTest(section=section):
                manifest.write_text('[package]\nname = "cmaeg-media"\nversion = "0.1.0"\n'
                                    f'[{section}]\ncmaeg-media = {{ path = "." }}\n')
                output, errors = io.StringIO(), io.StringIO()
                with redirect_stdout(output), redirect_stderr(errors):
                    self.assertEqual(dag.main([str(self.root)]), expected)
                if expected:
                    self.assertIn("CMAEG DAG CYCLE", errors.getvalue())
                    self.assertIn("cmaeg-media -> cmaeg-media", errors.getvalue())
                else:
                    self.assertEqual(errors.getvalue(), "")

    def test_human_input_error_has_no_traceback(self):
        (self.root / "api/Cargo.lock").write_text("[broken")
        errors = io.StringIO()
        with redirect_stderr(errors):
            self.assertEqual(dag.main([str(self.root)]), 2)
        self.assertIn("CMAEG DAG input error:", errors.getvalue())
        self.assertNotIn("Traceback", errors.getvalue())
