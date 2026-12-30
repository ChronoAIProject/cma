"""Isolated charter tests for unpublished integration test packages without Cargo."""

from pathlib import Path
import tempfile
import unittest

import charter
from context import Workspace
from refusals import Refusal

POLICY = {
    "services": ["input-side", "output-side"],
    "layers": ["binary", "layer4", "types", "helper", "integration"],
    "forbidden": ["provider", "route"],
}


def make_charter(side, layer, role, *, callers=None, instead=None, exports=None, does_not=None):
    does = ([{"check": "exports", "text": "Exports.", "items": exports}]
            if exports is not None else [{"check": "person", "text": "Runs executable or test suite."}])
    if does_not is None:
        if side == "shared":
            does_not = [
                {"check": "direction", "text": "Shared stays shared."},
                {"check": "references", "text": "Both sides use exports."},
                {"check": "vocabulary", "text": "No service names."},
            ]
        else:
            does_not = [{"check": "person", "text": "No cross-boundary ownership."}]
    data = {
        "side": side,
        "layer": layer,
        "role": role,
        "draft": False,
        "does": does,
        "does_not": does_not,
        "use_when": [
            {"check": "callers", "text": "Allowed callers.", "crates": [] if callers is None else callers},
            {"check": "person", "text": "Intended use."},
        ],
        "do_not_use_when": [
            {"check": "other_callers", "text": "Other callers.", "instead": instead or ["alpha"]},
            {"check": "person", "text": "Wrong purpose.", "instead": instead or ["alpha"]},
        ],
    }
    if side == "shared":
        data["forbidden"] = list(POLICY["forbidden"])
    return data


def make_package(name, manifest_path, *, targets, deps=None, publish=None, metadata=None):
    return {
        "name": name,
        "version": "0.1.0",
        "id": f"path+file://{manifest_path.parent}#{name}@0.1.0",
        "manifest_path": str(manifest_path),
        "publish": publish,
        "targets": targets,
        "dependencies": deps or [],
        "features": {},
        "metadata": {"cma": metadata} if metadata is not None else None,
    }


def make_dep(name, path=None, *, kind="dev", features=None):
    record = {
        "name": name,
        "kind": kind,
        "rename": None,
        "target": None,
        "optional": False,
        "uses_default_features": True,
        "features": features or [],
    }
    if path is not None:
        record["path"] = str(path)
    return record


class CharterIntegrationSuiteTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.api = self.root / "api"
        self.packages = self._build_workspace(self.api)

    def _build_workspace(self, api):
        suite_dir = api / "tests/integration"
        suite_dir.mkdir(parents=True, exist_ok=True)
        suite_manifest = suite_dir / "Cargo.toml"
        suite_manifest.write_text('[package]\nname = "suite"\n', encoding="utf-8")
        suite_src = suite_dir / "services.rs"
        suite_src.write_text("// integration test root\n", encoding="utf-8")

        packages = {}
        specs = {
            "alpha": ("input-side", "binary", "executable", True, ["suite"]),
            "sample": ("output-side", "binary", "executable", True, ["suite"]),
            "contracts": ("input-side", "types", "contract", True, []),
            "worker": ("runtime", "layer4", "executable", False, []),
            "utilities": ("shared", "helper", "kit", True, []),
        }
        for name, (side, layer, role, has_lib, callers) in specs.items():
            crate_dir = api / "crates" / name
            (crate_dir / "src").mkdir(parents=True, exist_ok=True)
            manifest = crate_dir / "Cargo.toml"
            manifest.write_text(f'[package]\nname = "{name}"\n', encoding="utf-8")
            targets = []
            if has_lib:
                lib_src = crate_dir / "src" / ("test_support.rs" if role == "executable" else "lib.rs")
                lib_src.write_text("", encoding="utf-8")
                targets.append({
                    "kind": ["lib"],
                    "crate_types": ["lib"],
                    "name": name.replace("-", "_"),
                    "src_path": str(lib_src),
                    "edition": "2021",
                    "doc": True,
                    "doctest": False,
                    "test": False,
                })
            if role == "executable":
                bin_src = crate_dir / "src/main.rs"
                bin_src.write_text("", encoding="utf-8")
                targets.append({
                    "kind": ["bin"],
                    "crate_types": ["bin"],
                    "name": name,
                    "src_path": str(bin_src),
                    "edition": "2021",
                    "doc": True,
                    "doctest": False,
                    "test": True,
                })
            inst = ["contracts"] if name != "contracts" else ["alpha"]
            packages[name] = make_package(
                name,
                manifest,
                targets=targets,
                publish=[],
                metadata=make_charter(
                    side, layer, role,
                    callers=callers,
                    instead=inst,
                    exports=[f"{name.replace('-', '_')}::Item"] if has_lib else None,
                ),
            )
        packages["suite"] = make_package(
            "suite",
            suite_manifest,
            targets=[{
                "kind": ["test"],
                "crate_types": ["bin"],
                "name": "services",
                "src_path": str(suite_src),
                "edition": "2021",
                "doc": False,
                "doctest": False,
                "test": True,
            }],
            deps=[
                make_dep("alpha", api / "crates/alpha", features=["test-support"]),
                make_dep("sample", api / "crates/sample", features=["test-support"]),
                make_dep("tokio"),
            ],
            publish=[],
            metadata=make_charter("integration", "integration", "test", callers=[], instead=["alpha"]),
        )
        return Workspace(packages, {"cma": {"charter": POLICY}})

    def test_shared_charters_use_the_workspace_vocabulary(self):
        for name in ("common", "another"):
            self.packages[name] = self.packages.pop("utilities" if name == "common" else "common")
            data = charter.facts(self.packages[name])
            self.assertEqual(charter.validate(name, data, self.packages, workspace_root=self.api), [])
            data["forbidden"].remove("route")
            self.assertIn("vocabulary", str(charter.validate(name, data, self.packages, workspace_root=self.api)))
            data["forbidden"].append("route")

    def test_workspace_terms_are_required_and_cannot_be_dropped(self):
        for bad in (None, {}, {"services": ["one"]}, {"services": ["shared", "sample"]},
                    {"services": ["first", "../second"]}, {"layers": ["item", "item"]},
                    {"forbidden": []}, {"forbidden": [""]}, {"unused": []}):
            malformed = dict(POLICY, **bad) if bad else bad
            with self.subTest(bad=bad), self.assertRaises(Refusal):
                charter.policy(Workspace({}, {"cma": {"charter": malformed}}))
        with self.assertRaises(Refusal):
            charter.policy(Workspace({}, None))
        for key in POLICY:
            old = dict(POLICY, **{key: [*POLICY[key], "prior"]})
            with self.subTest(key=key), self.assertRaises(Refusal):
                charter.policy_change(self.packages, Workspace({}, {"cma": {"charter": old}}))
        self.assertIsNone(charter.policy_change(self.packages, self.packages))
        self.assertEqual(charter.policy_change(self.packages, Workspace({}, None)), (None, POLICY))

    def test_reserved_and_malformed_service_names_are_refused(self):
        for name in ("shared", "runtime", "integration", "tooling", "tool",
                     "Tooling", "tool ", "tool.ing", "2tool", ""):
            data = dict(POLICY, services=[name, POLICY["services"][1]])
            workspace = Workspace({}, {"cma": {"charter": data}})
            with self.subTest(name=name):
                with self.assertRaises(Refusal) as caught:
                    charter.policy(workspace)
                self.assertEqual(caught.exception.code, "CHAR-DECLARATION")

    def test_tooling_is_the_protected_charter_side(self):
        data = dict(charter.facts(self.packages["alpha"]), side="tooling")
        self.assertEqual(charter.validate("alpha", data, self.packages, workspace_root=self.api), [])
        data["side"] = "tool"
        self.assertEqual(charter.validate("alpha", data, self.packages, workspace_root=self.api),
                         ["F5 alpha: missing or invalid side"])

    def test_first_workspace_declaration_keeps_existing_charter_facts(self):
        prior = Workspace(self.packages, None)
        self.assertEqual(charter.policy_change(self.packages, prior), (None, POLICY))
        for key, value in [("services", ["first", "second"]), ("layers", ["integration"]),
                           ("forbidden", ["provider"])]:
            revised = dict(POLICY, **{key: value})
            with self.subTest(key=key), self.assertRaises(Refusal):
                charter.policy_change(Workspace({}, {"cma": {"charter": revised}}), prior)

    def test_forbidden_terms_must_use_the_token_spelling(self):
        for word in ("MixedCase", "not-a-token", "_", "term."):
            invalid = dict(POLICY, forbidden=[word])
            with self.subTest(word=word), self.assertRaises(Refusal):
                charter.policy(Workspace({}, {"cma": {"charter": invalid}}))
            data = charter.facts(self.packages["utilities"])
            data["forbidden"] = [*POLICY["forbidden"], word]
            self.assertTrue(charter.validate("utilities", data, self.packages, workspace_root=self.api))

    def test_other_service_and_layer_names_follow_the_same_checks(self):
        rule = dict(POLICY, services=["first", "second"], layers=["entry"])
        packages = Workspace(self.packages, {"cma": {"charter": rule}})
        for name, side in (("alpha", "first"), ("sample", "second")):
            data = charter.facts(packages[name])
            self.assertTrue(charter.validate(name, data, packages, workspace_root=self.api))
            data.update(side=side, layer="entry")
            self.assertEqual(charter.validate(name, data, packages, workspace_root=self.api), [])
        rows = {n: charter.facts(packages[n]) for n in ("alpha", "sample")}
        errors = charter.directions(rows, {("alpha", "sample", "normal", "", "")})
        self.assertTrue(any("forbidden path" in line for line in errors))

    def test_realistic_integration_suite_validates_and_conforms(self):
        for name, pkg in self.packages.items():
            self.assertEqual(
                charter.validate(name, charter.facts(pkg), self.packages, workspace_root=self.api),
                [],
                name,
            )
        charters = {name: charter.facts(pkg) for name, pkg in self.packages.items()}
        self.assertEqual(charter.directions(charters, charter.edges(self.packages)), [])

    def test_unanchored_paths_and_symlinked_integration_dir_are_rejected(self):
        nested = self.api / "crates/evil/api/tests/integration"
        nested.mkdir(parents=True)
        (nested / "Cargo.toml").write_text('[package]\nname = "evil"\n', encoding="utf-8")
        (nested / "t.rs").write_text("", encoding="utf-8")
        self.packages["evil"] = make_package(
            "evil",
            nested / "Cargo.toml",
            targets=[{"kind": ["test"], "crate_types": ["bin"], "name": "t",
                      "src_path": str(nested / "t.rs"), "test": True}],
            publish=[],
            metadata=make_charter("integration", "integration", "test", callers=[], instead=["alpha"]),
        )
        for ws_root in (None, self.api):
            with self.subTest(case="nested-under-crates", ws_root=ws_root):
                self.assertTrue(
                    charter.validate("evil", charter.facts(self.packages["evil"]),
                                     self.packages, workspace_root=ws_root)
                )

        spoof_api = self.root / "host/api/tests/integration/repo/api"
        spoof_pkgs = self._build_workspace(spoof_api)
        evil_crate = spoof_api / "crates/fake-suite"
        evil_crate.mkdir(parents=True)
        (evil_crate / "Cargo.toml").write_text('[package]\nname = "fake-suite"\n', encoding="utf-8")
        (evil_crate / "t.rs").write_text("", encoding="utf-8")
        spoof_pkgs["fake-suite"] = make_package(
            "fake-suite",
            evil_crate / "Cargo.toml",
            targets=[{"kind": ["test"], "crate_types": ["bin"], "name": "t",
                      "src_path": str(evil_crate / "t.rs"), "test": True}],
            publish=[],
            metadata=make_charter("integration", "integration", "test", callers=[], instead=["alpha"]),
        )
        for ws_root in (None, spoof_api):
            with self.subTest(case="ancestor-spoof", ws_root=ws_root):
                self.assertTrue(
                    charter.validate("fake-suite", charter.facts(spoof_pkgs["fake-suite"]),
                                     spoof_pkgs, workspace_root=ws_root)
                )

        sym_api = self.root / "sym/api"
        real_crate = sym_api / "crates/real"
        real_crate.mkdir(parents=True)
        (real_crate / "Cargo.toml").write_text('[package]\nname = "sym"\n', encoding="utf-8")
        (real_crate / "t.rs").write_text("", encoding="utf-8")
        (sym_api / "tests").mkdir(parents=True)
        (sym_api / "tests/integration").symlink_to(real_crate)
        sym_pkg = make_package(
            "sym",
            sym_api / "tests/integration/Cargo.toml",
            targets=[{"kind": ["test"], "crate_types": ["bin"], "name": "t",
                      "src_path": str(sym_api / "tests/integration/t.rs"), "test": True}],
            publish=[],
            metadata=make_charter("integration", "integration", "test", callers=[], instead=["alpha"]),
        )
        self.assertTrue(
            charter.validate("sym", charter.facts(sym_pkg),
                             Workspace({"sym": sym_pkg, "alpha": self.packages["alpha"]}, self.packages.metadata),
                             workspace_root=sym_api)
        )

    def test_non_integration_package_under_tests_integration_is_rejected(self):
        sneaky = self.api / "tests/integration/sneaky"
        (sneaky / "src").mkdir(parents=True)
        (sneaky / "Cargo.toml").write_text('[package]\nname = "sneaky"\n', encoding="utf-8")
        (sneaky / "src/lib.rs").write_text("", encoding="utf-8")
        self.packages["sneaky"] = make_package(
            "sneaky",
            sneaky / "Cargo.toml",
            targets=[{"kind": ["lib"], "crate_types": ["lib"], "name": "sneaky",
                      "src_path": str(sneaky / "src/lib.rs"), "test": True}],
            publish=[],
            metadata=make_charter("input-side", "helper", "kit",
                                  callers=[], instead=["alpha"], exports=["sneaky::X"]),
        )
        self.assertTrue(
            charter.validate("sneaky", charter.facts(self.packages["sneaky"]),
                             self.packages, workspace_root=self.api)
        )

    def test_validate_uses_passed_charter_and_rejects_bad_targets_and_clippy(self):
        proposed = make_charter("integration", "integration", "test", callers=[], instead=["alpha"])
        self.packages["suite"]["metadata"] = None
        self.assertEqual(
            charter.validate("suite", proposed,
                             self.packages, workspace_root=self.api),
            [],
        )

        # Directory as src_path is rejected.
        self.packages["suite"]["targets"][0]["src_path"] = str(self.api / "tests/integration")
        self.assertTrue(
            charter.validate("suite", proposed,
                             self.packages, workspace_root=self.api)
        )

        # Non-bin crate_types is rejected.
        self.packages["suite"]["targets"][0]["src_path"] = str(
            self.api / "tests/integration/services.rs"
        )
        self.packages["suite"]["targets"][0]["crate_types"] = ["lib"]
        self.assertTrue(
            charter.validate("suite", proposed,
                             self.packages, workspace_root=self.api)
        )

        # Clippy check on a library-less integration suite is rejected.
        self.packages["suite"]["targets"][0]["crate_types"] = ["bin"]
        with_clippy = make_charter(
            "integration", "integration", "test", callers=[], instead=["alpha"],
            does_not=[{"check": "clippy", "text": "Disallow paths."}],
        )
        self.assertTrue(
            charter.validate("suite", with_clippy,
                             self.packages, workspace_root=self.api)
        )

    def test_directions_rejects_runtime_access_from_integration_suite(self):
        self.packages["worker"]["metadata"]["cma"]["use_when"][0]["crates"] = [
            "suite"
        ]
        self.packages["suite"]["dependencies"].append(
            make_dep("worker", self.api / "crates/worker")
        )
        charters = {name: charter.facts(pkg) for name, pkg in self.packages.items()}
        errors = charter.directions(charters, charter.edges(self.packages))
        self.assertTrue(any("worker" in err for err in errors), errors)


if __name__ == "__main__":
    unittest.main()
