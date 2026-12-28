"""Test packages depend on both products through dev edges only."""

from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import charter


class IntegrationCharter(unittest.TestCase):
    def setUp(self):
        project = TemporaryDirectory()
        self.addCleanup(project.cleanup)
        root = Path(project.name) / "api/tests/integration"
        self.workspace = root.parents[1]
        root.mkdir(parents=True)
        (root / "Cargo.toml").touch()
        (root / "contract.rs").touch()
        self.package = {
            "publish": [], "manifest_path": str(root / "Cargo.toml"),
            "metadata": {"cma": {"side": "integration", "layer": "integration", "role": "test"}},
            "targets": [{"kind": ["test"], "crate_types": ["bin"], "test": True, "src_path": str(root / "contract.rs")}],
            "dependencies": [{"kind": "dev"}],
        }

    def test_test_only_target_shape(self):
        def valid(package):
            return charter.integration_suite(package, workspace_root=self.workspace)
        self.assertTrue(valid(self.package))
        self.assertFalse(charter.integration_suite(self.package, workspace_root=None))
        for key, value in (("publish", None), ("targets", []), ("dependencies", [{"kind": None}]),
                           ("dependencies", [{"kind": "build"}]), ("metadata", {})):
            with self.subTest(key=key, value=value):
                self.assertFalse(valid(dict(self.package, **{key: value})))
        for key, value in (("test", False), ("crate_types", ["lib"]), ("crate_types", None),
                           ("src_path", str(self.workspace / "tests/integration")), ("kind", ["lib"]), ("kind", ["example"]),
                           ("kind", ["custom-build"]), ("kind", ["bin"]), ("required-features", ["extra"]),
                           ("src_path", str(Path(__file__).resolve()))):
            candidate = deepcopy(self.package)
            candidate["targets"].append(dict(candidate["targets"][0], **{key: value}))
            with self.subTest(key=key, value=value):
                self.assertFalse(valid(candidate))

    def test_only_reviewed_dev_edges_connect_both_products_to_a_test_suite(self):
        def declared(side):
            return {"side": side,
                    "use_when": [{"crates": ["suite", "alpha", "beta"]}],
                    "do_not_use_when": [{"check": "other_callers", "instead": ["alpha"]}]}
        rows = {"suite": declared("integration"), "alpha": declared("input-side"),
                "beta": declared("output-side")}
        edges = {("suite", dst, "dev", "", "") for dst in ("alpha", "beta")}
        self.assertEqual(charter.directions(rows, edges), [])
        self.assertTrue(charter.directions(rows, {("suite", "alpha", "dev", "", "", True)}))
        for frm, to, kind in [("suite", "alpha", "build"), ("suite", "beta", "normal"),
                              ("alpha", "suite", "dev"), ("beta", "alpha", "dev")]:
            with self.subTest(frm=frm, to=to, kind=kind):
                self.assertTrue(charter.directions(rows, edges | {(frm, to, kind, "", "")}))
