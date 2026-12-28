"""Check source selection and paths across the caller and tool directories."""

from contextlib import chdir, redirect_stdout
import hashlib
from io import StringIO
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import cli
import model_drift
from context import Checkout
from model_inputs import SKILL
from refusals import Refusal
from scope import Graph
from setup_tools import verify_installed
from tool_pins import DATA, pin_id


class ToolPathTests(unittest.TestCase):
    def test_self_test_uses_verified_tools_and_restores_the_callers_environment(self):
        with TemporaryDirectory() as directory:
            checkout = Checkout(Path(directory).resolve() / ".agents/skills/verify")
            checkout.api.mkdir()
            original = Path.cwd()
            checked = []

            def probe(source):
                self.assertEqual(checked, [source])
                self.assertEqual(Path.cwd(), source.api)
                self.assertEqual(os.environ["RUSTUP_HOME"], str(source.tools / "rustup"))
                self.assertEqual(os.environ["PATH"].split(os.pathsep)[0], str(source.tools / "bin"))
                self.assertNotIn("RUSTUP_TOOLCHAIN", os.environ)

            with (patch.dict(os.environ, RUSTUP_HOME="outside", RUSTUP_TOOLCHAIN="outside"),
                  patch.object(cli.setup_tools, "verify_installed", side_effect=checked.append),
                  patch.object(cli.pipeline, "module", return_value=SimpleNamespace(run=probe))):
                self.assertEqual(cli.main(checkout.skill, ["self-test"]), 0)
                self.assertEqual(checked, [checkout])
                self.assertEqual(Path.cwd(), original)
                self.assertEqual(os.environ["RUSTUP_HOME"], "outside")
                self.assertEqual(os.environ["RUSTUP_TOOLCHAIN"], "outside")

    def test_shared_setup_checks_executables_and_tlc_digest(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            installation = root / "installed"
            checkout = SimpleNamespace(tools=root / "tools")
            checkout.tools.symlink_to(installation, target_is_directory=True)
            tools = ("bin/rustup", "bin/cargo", "bin/rustc", "bin/rustdoc", "bin/rustfmt", "bin/cargo-fmt",
                     "bin/cargo-clippy", "bin/clippy-driver", "bin/rust-analyzer", "bin/cargo-nextest",
                     "bin/cargo-mutants", "bin/cargo-public-api", "bin/cargo-semver-checks", "bin/cargo-deny",
                     "jre/bin/java", "verus/verus", "verus/z3")
            for name in tools:
                command = installation / name
                command.parent.mkdir(parents=True, exist_ok=True)
                command.write_text("#!/bin/sh\nexit 99\n", encoding="utf-8")
                command.chmod(0o755)
            (installation / "bin/java").symlink_to("../jre/bin/java")
            (installation / "setup-complete").write_text(pin_id() + "\n", encoding="utf-8")
            jar = installation / "downloads/tla2tools.jar"
            jar.parent.mkdir()
            jar.write_bytes(b"fixture jar")
            digest = hashlib.sha256(jar.read_bytes()).hexdigest()
            with patch.dict(DATA["artifacts"]["common"], tlc=["fixture/tla2tools.jar", digest]):
                self.assertTrue(verify_installed(checkout))
                for name in ("bin/cargo-public-api", "bin/cargo-semver-checks", "bin/cargo-deny",
                             "verus/verus", "verus/z3", "downloads/tla2tools.jar"):
                    with self.subTest(name=name):
                        path = installation / name
                        alternate = path.rename(path.with_suffix(".hidden"))
                        try:
                            with self.assertRaisesRegex(Refusal, path.name) as raised:
                                verify_installed(checkout)
                            self.assertEqual(raised.exception.code, "TOOL-PIN")
                        finally:
                            alternate.rename(path)
                jar.write_bytes(b"modified fixture jar")
                with self.assertRaisesRegex(Refusal, "SHA-256 mismatch"):
                    verify_installed(checkout)

    def test_python_override_requires_a_working_supported_interpreter(self):
        launcher = Path(__file__).resolve().parents[1] / "verify"
        with TemporaryDirectory() as directory:
            old = Path(directory) / "old python"
            old.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
            old.chmod(0o755)
            for override in ("", str(old), str(old.with_name("missing python")), sys.executable):
                with self.subTest(override=override):
                    result = subprocess.run(
                        [launcher, "explain", "INV-UNMARKED"], cwd=launcher.parent,
                        env=dict(os.environ, CMA_PYTHON=override), capture_output=True, text=True, timeout=10,
                    )
                    if override == sys.executable:
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertIn("[INV-UNMARKED]", result.stdout)
                    else:
                        self.assertEqual(result.returncode, 1, result.stderr)
                        self.assertIn("[TOOL-PIN] CMA_PYTHON", result.stderr)

    def test_relative_logic_file_is_relative_to_the_caller(self):
        with TemporaryDirectory() as directory, chdir(directory):
            root = Path.cwd()
            (root / "api").mkdir()
            file = root / "logic.tsv"
            file.write_text("claim\n")
            observed = []

            def capture(checkout, args):
                self.assertEqual(Path.cwd(), root / "api")
                observed.append(args.logic.read_text())
                return {}

            with patch("proof_pipeline.compatibility_check", side_effect=capture), redirect_stdout(StringIO()):
                cli.compatibility(Checkout(root / SKILL), ["--logic", file.name])
            self.assertEqual(observed, ["claim\n"])

    def test_symlinked_workspace_with_build_script(self):
        with TemporaryDirectory() as directory:
            real = Path(directory).resolve()
            alias = real / "workspace"
            alias.symlink_to(real, target_is_directory=True)
            owner = real / "api/crates/worker"
            package = {"manifest_path": str(owner / "Cargo.toml"), "dependencies": [],
                       "targets": [{"kind": ["custom-build"], "src_path": str(owner / "build.rs")}]}
            graph = Graph(SimpleNamespace(root=alias), {"worker": package}, {"test_programs": []})
            self.assertEqual(graph.owner("api/crates/worker/src/lib.rs"), "worker")
            self.assertEqual(graph.build_scripts, {"api/crates/worker/build.rs"})

    def test_model_runner_edits_select_every_registered_model(self):
        root = Path(__file__).resolve().parents[1]
        names = ("first", "second")
        models = {name: SimpleNamespace(cases=Path("models") / name / "cases.json") for name in names}
        with (patch.object(model_drift, "commit", return_value="HEAD"),
              patch.object(model_drift, "read_registry", return_value=models),
              patch.object(model_drift, "load_coverage", return_value=({"crates": []}, {})),
              patch.object(model_drift, "load_cases", return_value={}),
              patch.object(model_drift, "compare", return_value={"status": "match", "sync_commit": "HEAD"}),
              patch.object(model_drift, "ancestor", return_value=True)):
            def selected(path):
                return model_drift.plan_models(root, changed_paths=[path])["selected"]

            for part in ("lib/model_drift.py", "lib/model_inputs.py", "lib/legacy_models.py",
                         "lib/tlc.py", "lib/models.py", "lib/tool_pins.py", "lib/pipeline.py",
                         "data/tool-pins.json", "verify"):
                with self.subTest(path=part):
                    self.assertTrue((root / part).is_file())
                    self.assertEqual(selected(SKILL / part), list(names))
            for name in ("run.sh", "models.json", "checks.json", "accepted.tsv", "product-inputs.json"):
                self.assertEqual(selected("api/formal/" + name), list(names))
            self.assertEqual(selected(SKILL / "data/models.json"), list(names))
            self.assertEqual(selected("models/first/cases.json"), ["first"])
            self.assertEqual(selected("web/src/page.ts"), [])

    def test_model_inputs_can_complete_an_existing_registration(self):
        model = SimpleNamespace(cases=Path("models/example/cases.json"),
                                coverage=Path("models/example/coverage.json"))
        with (patch.object(model_drift, "commit", side_effect=lambda _, ref: ref),
              patch.object(model_drift, "changes_since", return_value=("base", set())),
              patch.object(model_drift, "previous_models", return_value={"example"}),
              patch.object(model_drift, "tracked", return_value=set()),
              patch.object(model_drift, "read_registry", return_value={"example": model}),
              patch.object(model_drift, "load_coverage", return_value=({"crates": ["counter"]}, {})),
              patch.object(model_drift, "load_cases", return_value={}) as cases,
              patch.object(model_drift, "compare", return_value={"status": "match", "sync_commit": "base"}),
              patch.object(model_drift, "ancestor", return_value=True),
              patch.object(model_drift, "git") as git):
            plan = model_drift.plan_models(Path.cwd(), base="base", changed_paths=[model.coverage])
        git.assert_not_called()
        cases.assert_called_once()
        self.assertEqual(plan["refusals"], [])
        self.assertEqual(plan["selected"], ["example"])
