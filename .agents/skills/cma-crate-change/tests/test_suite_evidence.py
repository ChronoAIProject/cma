"""Test the execution records for registered Cargo integration suites."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

from registered_checks import catalog, run_cases
from refusals import Refusal


class SuiteEvidence(unittest.TestCase):
    def check_receipt(self, features=None, omit_control=False, output_text=""):
        suite = {"id": "ordering", "package": "counter", "target": "revisions",
                 "tests": ["writers"], "controls": ["lost_update"]}
        if features is not None:
            suite["features"] = features

        def run(*args, **kwargs):
            self.assertEqual(args[:7], ("nextest", "run", "--locked", "-p", "counter", "--test", "revisions"))
            self.assertEqual(args[args.index("--retries") + 1], "0")
            self.assertIn("--ignore-default-filter", args)
            self.assertIn("--no-tests=fail", args)
            requested = args[args.index("--features") + 1].split(",") if "--features" in args else []
            self.assertEqual(requested, features or [])
            rows = []
            names = ["writers"] if omit_control else ["writers", "lost_update"]
            for name in names:
                for event in ("started", "ok"):
                    rows.append({"type": "test", "event": event, "name": "counter::revisions$" + name,
                                 "stdout": output_text})
            rows.append({"type": "suite", "event": "ok", "passed": len(names),
                         "nextest": {"crate": "counter", "test_binary": "revisions", "kind": "test"}})
            output = "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows)
            return SimpleNamespace(returncode=0, stdout=output, stderr="")

        return run_cases(SimpleNamespace(cargo=run, environment=dict), suite)

    def test_receipt_preserves_explicit_feature_requests(self):
        for features in (None, [], ["model-locks"], ["model-locks", "queue"]):
            with self.subTest(features=features):
                receipt = self.check_receipt(features)
                self.assertEqual(receipt["features"], features or [])
                self.assertEqual(receipt["tests"], ["writers"])
                self.assertEqual(receipt["controls"], ["lost_update"])

    def test_missing_control_is_still_refused(self):
        with self.assertRaises(Refusal) as refused:
            self.check_receipt(["model-locks"], omit_control=True)
        self.assertEqual(refused.exception.code, "SUITE-FAILED")
        self.assertIn("[BOUNDARY-MISSING]", str(refused.exception))
        self.assertIn("lost_update", str(refused.exception))

    def test_unicode_inside_test_output_is_not_a_record_separator(self):
        receipt = self.check_receipt(output_text="one\u2028two\u2029three\u0085four")
        self.assertEqual(receipt["tests"], ["writers"])
        self.assertEqual(receipt["controls"], ["lost_update"])


class SuiteRegistration(unittest.TestCase):
    def read(self, duplicate=False, **changes):
        base = {"package": "counter", "owners": ["counter"], "target": "revisions",
                "tests": ["writers"], "controls": ["lost_update"], "features": ["model-locks"]}
        store = dict(base, id="storage", phase="agreement")
        search = dict(base, id="ordering", phase="exploration", storage=True, agreement=["storage"])
        rule = {"phase": "exploration", "owner": "counter", "rule": "Increasing", "checks": ["ordering"]}
        doc = {"schema": changes.pop("schema", 1), "checks": [search, store], "requirements": [rule]}
        rule.update(changes.pop("rule", {}))
        search.update(changes)
        with TemporaryDirectory() as directory:
            root = Path(directory)
            checkout = SimpleNamespace(root=root, skill=root / "skill", api=root / "api")
            package = {"manifest_path": str(root / "api/crates/counter/Cargo.toml"),
                       "targets": [{"name": "revisions", "kind": ["test"]},
                                   {"name": "counter", "kind": ["lib"]}],
                       "features": {"model-locks": []}}
            (checkout.skill / "data").mkdir(parents=True)
            content = json.dumps(doc)
            if duplicate:
                content = content[:-1] + ', "requirements": []}'
            (checkout.skill / "data/checks.json").write_text(content)
            return catalog(checkout, {"counter": package})

    def test_duplicate_json_keys_cannot_replace_a_rule(self):
        with self.assertRaises(Refusal) as refused:
            self.read(duplicate=True)
        self.assertEqual(refused.exception.code, "SUITE-OWNER")

    def test_required_agreement_must_have_the_right_phase(self):
        registered, rules = self.read()
        self.assertEqual(registered["ordering"]["agreement"], ["storage"])
        self.assertEqual(rules[0]["checks"], ["ordering"])
        for prerequisites in ([], ["unknown"], ["ordering"]):
            with self.subTest(prerequisites=prerequisites):
                with self.assertRaises(Refusal) as refused:
                    self.read(agreement=prerequisites)
                self.assertEqual(refused.exception.code, "SUITE-MISSING")

    def test_cargo_target_must_be_a_real_integration_target(self):
        for target in ("counter", "unknown"):
            with self.subTest(target=target):
                with self.assertRaises(Refusal) as refused:
                    self.read(target=target)
                self.assertEqual(refused.exception.code, "BOUNDARY-TARGET")

    def test_case_names_roles_features_and_types_are_checked(self):
        for changes in ({"features": ["unknown"]}, {"tests": []}, {"controls": []},
                        {"tests": ["writers", "writers"]}, {"controls": ["writers"]},
                        {"owners": ["counter", "counter"]}, {"features": ["model-locks", "model-locks"]},
                        {"storag": True}, {"rule": {"rule": " "}}, {"schema": True}, {"schema": 1.0}, {"storage": 0, "agreement": []},
                        {"rule": {"checks": "ordering"}}, {"rule": {"checks": ["ordering", "ordering"]}}):
            with self.subTest(changes=changes):
                with self.assertRaises(Refusal) as refused:
                    self.read(**changes)
                self.assertEqual(refused.exception.code, "SUITE-OWNER")
