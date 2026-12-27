"""Exercise review-input preflight through the contributor CLI without Cargo."""

from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import cli
from context import Checkout
from refusals import Refusal


class ReviewPreflight(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.skill = self.root / ".agents/skills/cma-crate-change"
        self.skill.mkdir(parents=True)
        (self.root / "api").mkdir()
        self.accept = ["check", "--accept", "--crate", "sample"]

    def run_cli(self, arguments, *, reaches_cargo):
        stdout = StringIO()
        with (
            patch.object(Checkout, "metadata", side_effect=Refusal(
                "PHASE-UNAVAILABLE", "Cargo metadata sentinel")) as metadata,
            redirect_stdout(stdout),
        ):
            status = cli.main(self.skill, [*arguments, "--json"])
        self.assertEqual(status, 1)
        refusal, = json.loads(stdout.getvalue())["refusals"]
        self.assertEqual(metadata.call_count, int(reaches_cargo), refusal)
        return refusal["code"]

    def test_missing_review_file_is_refused_before_metadata(self):
        for arguments in (
            [],
            ["--review-input", str(self.root / "absent.json")],
            ["--review-input", str(self.root / "api")],
        ):
            with self.subTest(arguments=arguments):
                code = self.run_cli([*self.accept, *arguments], reaches_cargo=False)
                self.assertEqual(code, "ACCEPT-REVIEW")

    def test_regular_review_file_reaches_metadata(self):
        review = self.root / "review.json"
        review.write_text("{}", encoding="utf-8")
        code = self.run_cli([*self.accept, "--review-input", str(review)], reaches_cargo=True)
        self.assertEqual(code, "PHASE-UNAVAILABLE")

    def test_acceptance_plan_reaches_metadata_without_a_review_file(self):
        code = self.run_cli(["plan", "--accept", "--crate", "sample"], reaches_cargo=True)
        self.assertEqual(code, "PHASE-UNAVAILABLE")

    def test_incompatible_phase_is_a_cli_error(self):
        code = self.run_cli([*self.accept, "--phase", "mutation"], reaches_cargo=False)
        self.assertEqual(code, "CLI-OPTIONS")

    def test_comparison_refuses_a_review_option(self):
        code = self.run_cli(
            ["check", "--base", "HEAD", "--review-input", "unused.json"], reaches_cargo=False
        )
        self.assertEqual(code, "CLI-OPTIONS")


if __name__ == "__main__":
    unittest.main()
