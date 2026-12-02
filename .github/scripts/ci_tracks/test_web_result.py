"""The Web result job fails unless each named Web job succeeded."""

from contextlib import redirect_stdout
from io import StringIO
import json
import os
import unittest
from unittest.mock import patch

import web_result


def needs(**overrides):
    value = {name: {"result": "success", "outputs": {}} for name in web_result.JOBS}
    for name, result in overrides.items():
        name = name.replace("_", "-")
        if result is None:
            value.pop(name)
        else:
            value[name] = {"result": result, "outputs": {}}
    return value


class WebResultTests(unittest.TestCase):
    def test_all_six_successes_pass(self):
        self.assertIsNone(web_result.check(needs()))

    def test_skipped_cancelled_or_failed_children_fail(self):
        for result in ("skipped", "cancelled", "failure", "", "SUCCESS"):
            with self.subTest(result=result):
                self.assertIn("web-conversation", web_result.check(needs(web_conversation=result)))
                self.assertIn("web-screenshots", web_result.check(needs(web_screenshots=result)))

    def test_absent_extra_or_malformed_needs_fail(self):
        self.assertIsNotNone(web_result.check(needs(web_design=None)))
        self.assertIsNotNone(web_result.check(needs(web_screenshots=None)))
        self.assertIsNotNone(web_result.check(dict(needs(), extra={"result": "success"})))
        for value in (None, [], "success", {"web": "success"}):
            with self.subTest(value=value):
                self.assertIsNotNone(web_result.check(value))

    def test_entrypoint_exit_codes_and_diagnostics(self):
        cases = (
            ("success", json.dumps(needs()), 0, "PASS web result: all 6 Web jobs succeeded"),
            ("missing job", json.dumps(needs(web=None)), 1, "Web result must need exactly"),
            ("invalid JSON", "not json", 1, "Web result must need exactly"),
            ("failed job", json.dumps(needs(web="failure")), 1, "Web jobs did not succeed: web"),
        )
        for case, payload, exit_code, message in cases:
            with self.subTest(case=case):
                output = StringIO()
                with patch.dict(os.environ, {"NEEDS": payload}), redirect_stdout(output):
                    self.assertEqual(web_result.main(), exit_code)
                diagnostic = output.getvalue()
                self.assertIn(message, diagnostic)
                self.assertEqual(
                    diagnostic.startswith("::error title=Web track incomplete::"),
                    exit_code == 1,
                )


if __name__ == "__main__":
    unittest.main()
