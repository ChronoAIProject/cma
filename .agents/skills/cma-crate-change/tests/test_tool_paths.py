"""Check source selection and paths across the caller and tool directories."""

from contextlib import chdir, redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import cli
import model_drift
from context import Checkout
from model_inputs import SKILL
from scope import Graph


class ToolPathTests(unittest.TestCase):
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
                         "data/models.json", "data/tool-pins.json", "cma-crate-change"):
                with self.subTest(path=part):
                    self.assertTrue((root / part).is_file())
                    self.assertEqual(selected(SKILL / part), list(names))
            self.assertEqual(selected("api/formal/run.sh"), list(names))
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
