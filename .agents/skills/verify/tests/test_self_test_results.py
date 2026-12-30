"""Require evidence for every discovered skill check."""

from contextlib import redirect_stderr
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from refusals import Refusal
import self_test


class SelfTestResults(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(TemporaryDirectory()))
        (root / "setup-complete").touch()
        self.source = SimpleNamespace(tools=root, skill=root)

    def test_only_a_complete_passing_run_reaches_examples(self):
        class Case(unittest.TestCase):
            def test_ok(self):
                pass

            def test_ignored(self):
                self.skipTest("missing fixture")

            @unittest.expectedFailure
            def test_incomplete(self):
                self.fail("missing evidence")

            def test_stop(self):
                pass

            def run(self, result=None):
                super().run(result)
                if self.id().endswith(".test_stop"):
                    result.stop()
                return result

        for names, reason in [
            ([], "No skill unit tests"),
            (["test_ok", "test_ignored"], "test_ignored"),
            (["test_incomplete"], "test_incomplete"),
            (["test_stop", "test_ok"], "Ran 1 of 2"),
            (["test_ok"], None),
        ]:
            suite = unittest.TestSuite(Case(name) for name in names)
            with (self.subTest(names=names), redirect_stderr(StringIO()),
                  patch.object(unittest.defaultTestLoader, "discover", return_value=suite),
                  patch.object(self_test, "example_commands", side_effect=StopIteration) as examples):
                if reason:
                    with self.assertRaisesRegex(Refusal, reason) as caught:
                        self_test.run(self.source)
                    self.assertEqual(caught.exception.code, "SELF-TEST")
                    examples.assert_not_called()
                else:
                    with self.assertRaises(StopIteration):
                        self_test.run(self.source)
                    examples.assert_called_once_with(self.source)
