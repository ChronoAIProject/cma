"""Test the execution records for registered Cargo integration suites."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

from nextest_evidence import executed
from registered_checks import catalog, run_cases, selected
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
            names = ["writers"] if omit_control else ["writers", "lost_update"]
            binary = {"crate": "counter", "test_binary": "revisions", "kind": "test"}
            rows = [{"type": "suite", "event": "started", "test_count": len(names), "nextest": binary}]
            for name in names:
                for event in ("started", "ok"):
                    rows.append({"type": "test", "event": event, "name": "counter::revisions$" + name,
                                 "stdout": output_text})
            rows.append({"type": "suite", "event": "ok", "passed": len(names),
                         "failed": 0, "ignored": 0, "nextest": binary})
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


class ReceiptSegments(unittest.TestCase):
    start = {"type": "suite", "event": "started", "test_count": 2,
             "nextest": {"crate": "counter", "test_binary": "revisions", "kind": "test"}}
    done = {"type": "suite", "event": "ok", "passed": 1, "failed": 0, "ignored": 1,
            "nextest": start["nextest"]}
    visible = {"type": "test", "event": "started", "name": "counter::revisions$valid"}
    ignored = dict(visible, name="counter::revisions$ignored")
    passed = dict(visible, event="ok")

    def read(self, rows):
        return executed("\n".join(map(json.dumps, rows)), "counter", "revisions")

    def test_segments_may_repeat_binary_counts_for_ignored_cases(self):
        first = [self.start, self.ignored, dict(self.done, passed=0)]
        last = [self.start, self.visible, self.passed, self.done]
        self.assertEqual(self.read(first + last), {"valid"})
        self.assertEqual(self.read(last + first), {"valid"})

    def test_inconsistent_records_are_refused(self):
        begin, end, start, ok, skip = self.start, self.done, self.visible, self.passed, self.ignored
        zero = dict(end, passed=0)
        rows = [begin, start, ok, skip, end]
        for records in (
            rows + [zero], rows + [begin], [begin] + rows, rows[1:], rows[:-1],
            [begin, start, start, ok, skip, end], [begin, start, ok, ok, skip, end],
            [begin, ok, start, skip, end], [begin, skip, end, begin, start, ok, zero],
            [begin, start, zero, begin, ok, skip, end], [begin, start, ok, end],
            rows + [begin, skip, zero], rows + [begin, zero], rows + [start],
            [begin, start, dict(ok, event="failed"), skip, end],
            [begin, dict(start, name="other::revisions$valid"), ok, skip, end],
            [dict(begin, test_count=3)] + rows[1:],
            *[rows[:-1] + [dict(end, **edit)] for edit in (
                {"event": "failed"}, {"passed": True}, {"failed": 1}, {"ignored": 0}, {"passed": 2})],
        ):
            with self.subTest(records=records):
                with self.assertRaises(Refusal) as refused:
                    self.read(records)
                self.assertEqual(refused.exception.code, "BOUNDARY-RECEIPT")

    def test_explicit_ignored_outcomes_cannot_also_pass(self):
        ignored = dict(self.ignored, event="ignored")
        wrong = dict(self.ignored, event="ok")
        rows = [self.start, self.ignored, self.visible, ignored, self.passed, self.done]
        self.assertEqual(self.read(rows), {"valid"})
        for events in ([ignored, ignored], [ignored, wrong], [wrong, ignored], [dict(ignored, name="unknown")]):
            with self.subTest(events=events):
                with self.assertRaises(Refusal) as refused:
                    self.read(rows[:3] + events + rows[4:])
                self.assertEqual(refused.exception.code, "BOUNDARY-RECEIPT")

    def test_receipt_fields_are_unambiguous(self):
        rows = [self.start, self.visible, self.passed, self.ignored, self.done]
        actual = "\n".join(map(json.dumps, rows))
        for invalid in (actual.replace('"passed": 1', '"passed": 0, "passed": 1'),
                        actual.replace('"event": "ok"', '"event": "failed", "event": "ok"', 1),
                        actual[:-1]):
            with self.subTest(invalid=invalid):
                with self.assertRaises(Refusal) as refused:
                    executed(invalid, "counter", "revisions")
                self.assertEqual(refused.exception.code, "BOUNDARY-RECEIPT")


class SuiteOwnership(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name).resolve()
        alias = root / "alias"
        alias.symlink_to(root, target_is_directory=True)
        self.checkout = SimpleNamespace(root=root, skill=root / "skill", api=root / "api")
        self.alias = alias
        self.packages = {}
        for name in ("ledger", "worker"):
            manifest = root / "api/crates" / name / "Cargo.toml"
            self.packages[name] = {"manifest_path": str(manifest), "features": [],
                                   "targets": [{"name": "boundary", "kind": ["test"]}]}
        self.probe = {"id": "write", "phase": "agreement", "package": "ledger", "owners": ["ledger"],
                      "target": "boundary", "tests": ["commits"], "controls": ["detect_stale"]}
        self.rule = {"owner": "ledger", "phase": "agreement", "rule": "Record once", "checks": ["write"]}
        self.registry = self.checkout.skill / "data/checks.json"
        self.local = root / "api/crates/ledger/formal/checks.json"
        self.write(self.registry, [], [])
        self.write(self.local, [self.probe], [self.rule])

    def write(self, path, checks, rules):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"schema": 1, "checks": checks, "requirements": rules}))

    def read(self):
        return catalog(self.checkout, self.packages)

    def test_symlinked_root_and_local_registration(self):
        self.checkout = SimpleNamespace(root=self.alias, skill=self.alias / "skill", api=self.alias / "api")
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))
        for text in ("{}", "{"):
            with self.subTest(text=text):
                self.local.write_text(text)
                with self.assertRaises(Refusal) as refused:
                    self.read()
                self.assertEqual(refused.exception.code, "SUITE-OWNER")

    def test_local_file_cannot_supply_another_packages_registration(self):
        for checks, rules in (([dict(self.probe, package="worker", owners=["worker"])], []),
                              ([], [dict(self.rule, owner="worker", checks=[])])):
            with self.subTest(checks=checks, rules=rules):
                self.write(self.local, checks, rules)
                with self.assertRaises(Refusal) as refused:
                    self.read()
                self.assertEqual(refused.exception.code, "SUITE-OWNER")

    def test_validate_references_after_loading_all_packages(self):
        self.write(self.local, [self.probe], [])
        self.write(self.registry, [], [self.rule])
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))
        for change in ({"checks": ["absent"]}, {"phase": "locks"}, {"owner": "worker"}):
            with self.subTest(change=change):
                self.write(self.registry, [], [dict(self.rule, **change)])
                with self.assertRaises(Refusal):
                    self.read()
        self.write(self.registry, [], [dict(self.rule, checks=[])])
        self.assertEqual(self.read()[1][0]["checks"], [])

    def test_only_exploration_can_name_store_prerequisites(self):
        for phase in ("agreement", "locks"):
            for change in ({"agreement": ["write"]}, {"storage": True}):
                with self.subTest(phase=phase, change=change):
                    extra = dict(self.probe, id="extra", phase=phase, **change)
                    self.write(self.registry, [extra], [])
                    with self.assertRaises(Refusal):
                        self.read()

    def test_changes_to_either_the_host_or_an_owner_select_the_suite(self):
        probe = dict(self.probe, owners=["worker"])
        self.write(self.local, [probe], [])
        for changed in ("ledger", "worker"):
            with self.subTest(changed=changed):
                selection = SimpleNamespace(crates=[changed], affected=[changed])
                suites, pending = selected(self.checkout, self.packages, selection, "agreement")
                self.assertEqual(suites, [probe])
                self.assertEqual(pending, [])
