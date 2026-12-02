import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import Mock, patch

from staging_cd_am_dependency_archive import export
from staging_cd_layer_archive_tests import populate
from staging_cd_layer_reuse import matches_producer, read_replay
from staging_cd_receipts import final_tag_oid
from staging_cd_receipts_tests import fixture_receipt


class ResumedAMArchiveTests(unittest.TestCase):
    def test_resumed_am_export_keeps_original_reservation_and_requires_exact_final_tag(self):
        receipt = fixture_receipt(component="am", run_id=40, run_attempt=1)
        release = receipt["identity"]
        run = {"id": 42, "run_attempt": 2, "head_sha": "d" * 40}
        final_ref = "refs/tags/" + receipt["tag"]
        final_object = {"type": "tag", "sha": final_tag_oid(receipt)}
        read_ref = Mock()
        with TemporaryDirectory() as directory:
            parent = Path(directory)
            (parent / "receipts.json").write_text(json.dumps([receipt]))
            runner = Mock()
            with self.assertRaisesRegex(ValueError, "AM publication identity differs"):
                export(parent, parent, run, runner=runner)
            for ref in (None, {"ref": final_ref + "-other", "object": final_object},
                        {"ref": final_ref, "object": dict(final_object, type="commit")},
                        {"ref": final_ref, "object": dict(final_object, sha="f" * 40)}):
                read_ref.return_value = ref
                with self.assertRaisesRegex(ValueError, "differs from its final tag"):
                    export(parent, parent, run, runner=runner, read_ref=read_ref)
            runner.assert_not_called()
            read_ref.reset_mock(return_value=True)
            read_ref.return_value = {"ref": final_ref, "object": final_object}

            def build(args, **_):
                if args[:2] == ["git", "rev-parse"]:
                    return release["tree"].encode()
                if args[0] == "docker":
                    location = next(value.split("dest=", 1)[1] for value in args if value.startswith("type=local,"))
                    populate(Path(location))
                return b""

            with patch("staging_cd_am_dependency_archive.snapshot"), \
                    patch("staging_cd_am_dependency_archive.identity", return_value=(
                        release, {"dockerfile": "api/crates/cma/Dockerfile"}, {})):
                export(parent, parent, run, runner=build, read_ref=read_ref)
            read_ref.assert_called_once_with("git/ref/" + final_ref.removeprefix("refs/"))
            replay = read_replay(parent / "replay.json", sealed=True)
            self.assertEqual(replay["reservation"]["run_id"], 40)
            self.assertEqual(replay["reservation"]["run_attempt"], 1)
            self.assertTrue(matches_producer(replay, "am", run))
            self.assertFalse(matches_producer(replay, "am", dict(run, run_attempt=1)))
            self.assertFalse(matches_producer(replay, "am", dict(run, id=40, run_attempt=1)))
            self.assertFalse(matches_producer(replay, "eg", run))
