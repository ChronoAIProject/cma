"""Test the execution records for registered Cargo integration suites."""

import json
from types import SimpleNamespace
import unittest

from registered_checks import run_cases
from refusals import Refusal


class SuiteEvidence(unittest.TestCase):
    def check_receipt(self, features=None, omit_control=False):
        suite = {"id": "ordering", "package": "counter", "target": "revisions",
                 "tests": ["writers"], "controls": ["lost_update"]}
        if features is not None:
            suite["features"] = features

        def run(*args, **kwargs):
            self.assertEqual(args[:7], ("nextest", "run", "--locked", "-p", "counter", "--test", "revisions"))
            requested = args[args.index("--features") + 1].split(",") if "--features" in args else []
            self.assertEqual(requested, features or [])
            rows = []
            names = ["writers"] if omit_control else ["writers", "lost_update"]
            for name in names:
                for event in ("started", "ok"):
                    rows.append({"type": "test", "event": event, "name": "counter::revisions$" + name,
                                 "stdout": "one\u2028two\u2029three\u0085four"})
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
