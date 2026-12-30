"""Check that the protected Web lane only receives a reviewed, disabled pin."""
import base64
import tempfile
import unittest
from pathlib import Path

from staging_cd_app_metadata import REPOSITORY
from staging_cd_common import Refusal
from staging_cd_scan_review import Unreviewed, publication_scan
from staging_cd_web_retry_controller import verify


REVISION = "a" * 40
CONFIG = f"repos/{REPOSITORY}/contents/staging/config.yaml?ref={REVISION}"
POLICY = f"repos/{REPOSITORY}/contents/staging/scripts/reviewed_scan.py?ref={REVISION}"


class WebRetryControllerTests(unittest.TestCase):
    def setUp(self):
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.output = Path(workspace.name) / "output"
        self.env = {"CD_INFRA_REF": REVISION, "CD_INFRA_TOKEN": "fixture",
                    "GITHUB_WORKSPACE": workspace.name, "GITHUB_RUN_ID": "42",
                    "GITHUB_RUN_ATTEMPT": "1", "GITHUB_OUTPUT": str(self.output)}

    def reader(self, config, version=None):
        def file(source):
            return {"type": "file", "encoding": "base64",
                    "content": base64.b64encode(source.encode()).decode()}

        bundle = publication_scan()
        if version:
            bundle = version, bundle[1]
        routes = {
            f"repos/{REPOSITORY}/git/ref/heads/main": {
                "ref": "refs/heads/main", "object": {"type": "commit", "sha": REVISION}},
            CONFIG: file(config),
            POLICY: file(f"REVIEWED_SCANS = frozenset({{{bundle!r}}})"),
            "installation/repositories?per_page=100": {
                "total_count": 1, "repositories": [{"full_name": REPOSITORY, "private": True}]},
            f"repos/{REPOSITORY}/git/commits/{REVISION}": {"sha": REVISION, "message": "fixture"},
        }
        return lambda token: routes.__getitem__

    def test_reports_only_the_revision_after_checking_disabled_config_and_scan(self):
        self.assertTrue(verify(self.env, lambda _: None, reader_factory=self.reader(
            "web_prepared_retry_enabled: false\n")))
        self.assertEqual(self.output.read_text(), f"revision={REVISION}\n")

    def test_only_standalone_push_resolves_a_missing_input_to_an_immutable_revision(self):
        env = dict(self.env, CD_INFRA_REF="", GITHUB_EVENT_NAME="push",
                   GITHUB_WORKFLOW="Verify the protected staging Web retry controller")
        reader = self.reader("web_prepared_retry_enabled: false\n")
        for overrides in ({"GITHUB_WORKFLOW": "Staging CD"}, {"GITHUB_EVENT_NAME": "workflow_dispatch"},
                          {"CD_INFRA_REF": "main"}, {"CD_INFRA_REF": "a" * 39}):
            with self.subTest(overrides=overrides):
                with self.assertRaises(Refusal):
                    verify(env | overrides, lambda _: None, reader_factory=reader)
                self.assertFalse(self.output.exists())
        self.assertTrue(verify(env, lambda _: None, reader_factory=reader))
        self.assertEqual(self.output.read_text(), f"revision={REVISION}\n")

    def test_never_passes_an_enabled_missing_ambiguous_or_unreviewed_pin(self):
        for config, version in (
            ("web_prepared_retry_enabled: true\n", None),
            ("other: false\n", None),
            ('web_prepared_retry_enabled: "false"\n', None),
            ("web_prepared_retry_enabled: false\nweb_prepared_retry_enabled: true\n", None),
            ("web_prepared_retry_enabled: false\n", "999.0.0"),
        ):
            with self.subTest(config=config, version=version):
                with self.assertRaises(Refusal if version is None else Unreviewed):
                    verify(self.env, lambda _: None, reader_factory=self.reader(config, version))
                self.assertFalse(self.output.exists())
