"""Runtime promotion requires a canary of the same scanned immutable archive."""
import copy
import io
import json
import os
from contextlib import ExitStack, redirect_stdout
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from staging_cd_common import Refusal
from staging_cd_compatibility import VERSION_FILE
from staging_cd_contract_tests import fixture_source
from staging_cd_canary_process import CanaryProcessFailure
from staging_cd_publication_diagnostics import run_publication
from staging_cd_publish import main, publish
from staging_cd_publish_tests import PublicationTests
from staging_cd_receipts import validate_receipt
from staging_cd_receipts_tests import fixture_identity, fixture_runtime_receipt
from staging_cd_runtime_smoke import CleanupIncomplete, qualify, validate_smoke
from staging_cd_set import release_set
from staging_cd_outcome_tests import legacy


class RuntimeSmokeTests(unittest.TestCase):
    def fixture(self, directory, *, failure=None):
        root = Path(directory)
        declaration = root / VERSION_FILE
        declaration.parent.mkdir(parents=True)
        declaration.write_text(json.dumps({
            "schema": "cma-runtime-versions-v1",
            "runtime_contract": "4",
            "bootstrap": "1",
            "home_layout": "2",
        }))
        archive = root / "image.oci.tar"
        archive.write_bytes(b"fixture")
        calls = []
        def run(args, **kwargs):
            calls.append((args, kwargs))
            if args[:3] == ["skopeo", "inspect", "--raw"]:
                return json.dumps({"config": {"digest": "sha256:" + "a" * 64}}).encode()
            if args[:3] == ["docker", "image", "inspect"]:
                return json.dumps([{"Id": "sha256:" + ("b" if failure == "config" else "a") * 64}]).encode()
            if args[0] == "node":
                if failure == "run":
                    raise CanaryProcessFailure("timeout", True)
                evidence = {"result": "fail" if failure == "result" else "pass", "commit": "a" * 40,
                            "cleanup": {"containers": 1 if failure == "cleanup" else 0, "volumes": 0}}
                Path(args[-1]).write_text(json.dumps(evidence))
            return b""
        return root, archive, calls, run

    def test_same_archive_config_source_and_cleanup_are_bound(self):
        for component in ("runtime", "runtime-omarchy"):
            with tempfile.TemporaryDirectory() as directory:
                root, archive, calls, run = self.fixture(directory)
                identity = fixture_identity(component=component)
                proof = qualify(archive, identity, "sha256:" + "d" * 64, "e" * 64, root, run, source=root)
                self.assertTrue(proof["passed"])
                self.assertEqual(proof["source"], identity["source"])
                self.assertEqual(proof["digest"], "sha256:" + "d" * 64)
                self.assertEqual(proof["archive"], "e" * 64)
                self.assertEqual(calls[-1][0][:3], ["docker", "image", "rm"])
                self.assertEqual(calls[-1][0][-1], calls[0][0][-1].removeprefix("docker-daemon:"))
                self.assertEqual(Path(calls[3][0][1]).name, "runtime-image-evidence.mjs")
                self.assertEqual(calls[3][1]["env"]["CMA_RUNTIME_EVIDENCE_DOCKERFILE"],
                                 str(root / "api/crates/layer4-runtime/Dockerfile"))
                # Only the Omarchy lane selects the desktop contract profile.
                self.assertEqual(calls[3][1]["env"].get("CMA_RUNTIME_EVIDENCE_PROFILE"),
                                 "omarchy" if component == "runtime-omarchy" else None)

    def test_failures_never_produce_proof_and_remove_only_owned_tag(self):
        for failure in ("config", "run", "result", "cleanup"):
            with tempfile.TemporaryDirectory() as directory:
                root, archive, calls, run = self.fixture(directory, failure=failure)
                with self.assertRaises(Refusal):
                    qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                            "e" * 64, root, run)
                self.assertEqual(calls[-1][0][:3], ["docker", "image", "rm"])
                self.assertNotIn("prune", str(calls))

    def test_timeout_cleanup_reconciles_only_campaign_resources(self):
        with tempfile.TemporaryDirectory() as directory:
            root, archive, calls, run = self.fixture(directory, failure="run")
            seen = set()
            def abandoned(args, **kwargs):
                if args[:2] == ["docker", "ps"] and "container" not in seen:
                    seen.add("container")
                    return b"abcdef123456\n"
                if args[:3] == ["docker", "volume", "ls"] and "volume" not in seen:
                    seen.add("volume")
                    return (args[-1].split("=", 2)[-1] + "\n").encode()
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, abandoned)
            self.assertEqual(raised.exception.receipt["cleanup"], "incomplete")
            self.assertTrue(raised.exception.receipt["helpers_quiesced"])
            self.assertTrue(raised.exception.receipt["inventory_reconciled"])
            self.assertTrue(any(args == ["docker", "rm", "--force", "abcdef123456"] for args, _ in calls))
            self.assertTrue(any(args[:3] == ["docker", "volume", "rm"] for args, _ in calls))
            self.assertEqual(calls[-1][0][:3], ["docker", "image", "rm"])

    def test_unknown_helpers_skip_inventory_and_preserve_campaign(self):
        with tempfile.TemporaryDirectory() as directory:
            root, archive, calls, run = self.fixture(directory)
            def uncertain(args, **kwargs):
                if args[0] == "node":
                    raise CanaryProcessFailure("cleanup_incomplete", False)
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, uncertain)
            self.assertFalse(raised.exception.receipt["helpers_quiesced"])
            self.assertFalse(raised.exception.receipt["inventory_reconciled"])
            self.assertRegex(raised.exception.receipt["campaign"], r"^cma-runtime-ci-[0-9a-f-]{36}$")
            self.assertFalse(any(args[:2] == ["docker", "ps"] for args, _ in calls))

    def test_failed_reconciliation_refuses_success_and_retains_identity(self):
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep"):
            root, archive, _, run = self.fixture(directory)
            def failure(args, **kwargs):
                if args[:2] == ["docker", "ps"]:
                    raise RuntimeError("private-daemon-value")
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, failure)
            self.assertNotIn("private-daemon-value", str(raised.exception))
            self.assertFalse(raised.exception.receipt["inventory_reconciled"])

    def test_slow_image_removal_is_repeated_once_and_does_not_fail_a_passed_canary(self):
        # Run 45031760463: a passed Omarchy canary lost its release because one
        # cleanup command outlasted its bound on a busy runner.
        import subprocess
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep") as sleep:
            root, archive, calls, run = self.fixture(directory)
            removals = []
            def busy(args, **kwargs):
                if args[:3] == ["docker", "image", "rm"]:
                    removals.append(kwargs["timeout"])
                    if len(removals) == 1:
                        raise subprocess.TimeoutExpired(args, kwargs["timeout"])
                return run(args, **kwargs)
            proof = qualify(archive, fixture_identity(component="runtime-omarchy"), "sha256:" + "d" * 64,
                            "e" * 64, root, busy, source=root)
        self.assertTrue(proof["passed"])
        self.assertEqual(removals, [120, 120])
        sleep.assert_called_once_with(5)

    def test_image_removed_late_by_the_daemon_counts_as_removed_on_the_next_pass(self):
        # Pass 1's removal outlasts its bound but the daemon finishes it; pass 2's
        # removal then finds no such image, which must not lose the release.
        import subprocess
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep") as sleep:
            root, archive, calls, run = self.fixture(directory)
            state = {"removals": 0, "present": True}
            def late(args, **kwargs):
                if args[:3] == ["docker", "image", "rm"]:
                    state["removals"] += 1
                    if state["removals"] == 1:
                        state["present"] = False
                        raise subprocess.TimeoutExpired(args, kwargs["timeout"])
                    raise Refusal("Image operation failed; captured output is private")
                if args[:3] == ["docker", "image", "ls"]:
                    return b"0123456789ab\n" if state["present"] else b""
                return run(args, **kwargs)
            proof = qualify(archive, fixture_identity(component="runtime-omarchy"), "sha256:" + "d" * 64,
                            "e" * 64, root, late, source=root)
        self.assertTrue(proof["passed"])
        self.assertEqual(state["removals"], 2)
        sleep.assert_called_once_with(5)

    def test_a_present_image_that_cannot_be_removed_still_fails(self):
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep"):
            root, archive, calls, run = self.fixture(directory)
            def stuck(args, **kwargs):
                if args[:3] == ["docker", "image", "rm"]:
                    raise Refusal("Image operation failed; captured output is private")
                if args[:3] == ["docker", "image", "ls"]:
                    return b"0123456789ab\n"
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, stuck)
        receipt = raised.exception.receipt
        self.assertEqual((receipt["failed_step"], receipt["failure"], receipt["attempts"]),
                         ("image_remove", "command_failed", 2))

    def test_repeated_cleanup_failure_names_the_smoke_result_and_failed_step(self):
        import subprocess
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep") as sleep:
            root, archive, calls, run = self.fixture(directory)
            def stuck(args, **kwargs):
                if args[:3] == ["docker", "image", "rm"]:
                    raise subprocess.TimeoutExpired(args, kwargs.get("timeout"))
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, stuck)
        receipt = raised.exception.receipt
        self.assertEqual(receipt["schema"], "cma-runtime-cleanup-v2")
        self.assertEqual((receipt["smoke"], receipt["failed_step"], receipt["failure"], receipt["attempts"]),
                         ("passed", "image_remove", "timeout", 2))
        self.assertTrue(receipt["helpers_quiesced"])
        self.assertFalse(receipt["inventory_reconciled"])
        sleep.assert_called_once_with(5)

    def test_identity_refusals_are_never_repeated(self):
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep") as sleep:
            root, archive, calls, run = self.fixture(directory)
            def foreign(args, **kwargs):
                if args[:2] == ["docker", "ps"]:
                    return b"not-a-container-id\n"
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, foreign)
        receipt = raised.exception.receipt
        self.assertEqual((receipt["failed_step"], receipt["failure"], receipt["attempts"]),
                         ("container_list", "identity_refused", 1))
        sleep.assert_not_called()
        self.assertFalse(any(args[:3] == ["docker", "rm", "--force"] for args, _ in calls))

    def test_cleanup_receipt_uses_only_fixed_vocabulary(self):
        receipt = CleanupIncomplete("cma-runtime-ci-" + "a" * 36, True, False, smoke="private-text",
                                    step="private-step", failure="private-failure", attempts=2).receipt
        self.assertEqual((receipt["smoke"], receipt["failed_step"], receipt["failure"]), ("not_run", None, None))
        self.assertNotIn("private", json.dumps(receipt))

    def test_failed_canary_reports_its_result_when_cleanup_also_fails(self):
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep"):
            root, archive, calls, run = self.fixture(directory, failure="run")
            def broken(args, **kwargs):
                if args[:2] == ["docker", "ps"]:
                    raise RuntimeError("private-daemon-value")
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, broken)
        receipt = raised.exception.receipt
        self.assertEqual((receipt["smoke"], receipt["failed_step"], receipt["failure"]),
                         ("interrupted", "unknown", "error"))
        self.assertNotIn("private-daemon-value", json.dumps(receipt))

    def exited(self, directory, stderr, *, broken_inventory=False):
        """A qualification whose canary ran to its own non-zero exit and left no helper."""
        root, archive, calls, run = self.fixture(directory)
        def runner(args, **kwargs):
            if args[0] == "node":
                raise CanaryProcessFailure("abnormal_exit", True, stderr)
            if broken_inventory and args[:2] == ["docker", "ps"]:
                raise RuntimeError("private-daemon-value")
            return run(args, **kwargs)
        return calls, lambda: qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                                      "e" * 64, root, runner)

    def refused(self, directory, stderr, **kwargs):
        calls, qualification = self.exited(directory, stderr, **kwargs)
        with self.assertRaises(Refusal) as raised:
            qualification()
        return raised.exception, calls

    def test_canary_that_exits_by_itself_fails_the_smoke_and_names_its_stage(self):
        stderr = (b"private-helper-output\n"
                  b"Runtime image campaign failed at probe:runtime-ready; raw diagnostics withheld\n"
                  b"Runtime image campaign failed at cleanup; raw diagnostics withheld\n"
                  b"Runtime image evidence is not passing; raw diagnostics withheld\n")
        with tempfile.TemporaryDirectory() as directory:
            failure, calls = self.refused(directory, stderr)
        # The image failed its contract; nothing was interrupted and nothing is left to clean.
        self.assertNotIsInstance(failure, CleanupIncomplete)
        self.assertEqual(str(failure), "Runtime canary refused the image")
        # The first stage line is the failure; a later cleanup line only follows from it.
        self.assertEqual(failure.canary_stage, "probe:runtime-ready")
        self.assertNotIn("private", repr(vars(failure)))
        # Reconciliation still ran to its end, exactly as after a passed canary.
        reconciliation = [args for args, _ in calls[3:]]
        self.assertEqual([args[:3] for args in reconciliation],
                         [["docker", "ps", "--all"], ["docker", "volume", "ls"], ["docker", "ps", "--all"],
                          ["docker", "volume", "ls"], ["docker", "image", "rm"]])
        self.assertEqual(reconciliation[-1][-1], calls[0][0][-1].removeprefix("docker-daemon:"))

    def test_canary_that_names_no_stage_fails_the_smoke_as_unknown(self):
        for stderr in (None, b"", b"private-helper-output\n",
                       b"Runtime image evidence is not passing; raw diagnostics withheld\n"):
            with self.subTest(stderr=stderr), tempfile.TemporaryDirectory() as directory:
                failure, calls = self.refused(directory, stderr)
                self.assertNotIsInstance(failure, CleanupIncomplete)
                self.assertEqual(failure.canary_stage, "unknown")
                self.assertEqual(calls[-1][0][:3], ["docker", "image", "rm"])

    def test_lines_that_almost_match_the_stage_line_expose_nothing(self):
        line = b"Runtime image campaign failed at %s; raw diagnostics withheld"
        almost = (b"private-prefix " + line % b"probe", line % b"probe" + b" private-suffix",
                  line % b"Probe", line % b"private_stage", line % b"private stage", line % b"",
                  line % (b"a" * 65), line % b"probe" + b"\r", b"\t" + line % b"probe",
                  (line % b"probe").replace(b"Runtime", b"runtime"), (line % b"probe").replace(b"; raw", b";raw"),
                  (line % b"probe")[:-1], b"private\xff " + line % b"probe")
        for stderr in almost:
            with self.subTest(stderr=stderr), tempfile.TemporaryDirectory() as directory:
                failure, _ = self.refused(directory, b"private-first-line\n" + stderr + b"\nprivate-last-line\n")
                self.assertNotIsInstance(failure, CleanupIncomplete)
                self.assertEqual(failure.canary_stage, "unknown")
                self.assertEqual(str(failure), "Runtime canary refused the image")
                self.assertNotIn("private", repr(vars(failure)))
        # The bound itself is accepted: a whole line naming a token of 64 characters.
        with tempfile.TemporaryDirectory() as directory:
            failure, _ = self.refused(directory, line % (b"a" * 64) + b"\n")
        self.assertEqual(failure.canary_stage, "a" * 64)

    def test_interrupted_canaries_still_cannot_prove_cleanup(self):
        cases = ((CanaryProcessFailure("timeout", True), True, "interrupted", "interrupted"),
                 (CanaryProcessFailure("cancelled", True), True, "interrupted", "interrupted"),
                 (CanaryProcessFailure("surviving_helper", True), True, "interrupted", "interrupted"),
                 (CanaryProcessFailure("terminated_by_signal", True), True, "interrupted", "interrupted"),
                 (CanaryProcessFailure("interrupted_or_failed", True), True, "interrupted", "interrupted"),
                 (CanaryProcessFailure("abnormal_exit", False), False, "quiesce", "helpers_unquiesced"),
                 (KeyboardInterrupt(), False, "quiesce", "helpers_unquiesced"))
        for error, settled, step, kind in cases:
            with self.subTest(error=error), tempfile.TemporaryDirectory() as directory:
                root, archive, calls, run = self.fixture(directory)
                def interrupted(args, **kwargs):
                    if args[0] == "node":
                        raise error
                    return run(args, **kwargs)
                with self.assertRaises(CleanupIncomplete) as raised:
                    qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                            "e" * 64, root, interrupted)
                receipt = raised.exception.receipt
                self.assertEqual((receipt["smoke"], receipt["failed_step"], receipt["failure"]),
                                 ("interrupted", step, kind))
                self.assertEqual((receipt["helpers_quiesced"], receipt["inventory_reconciled"]), (settled, settled))
                self.assertEqual(any(args[:2] == ["docker", "ps"] for args, _ in calls), settled)

    def test_an_exit_whose_helpers_are_not_proven_gone_names_no_stage(self):
        stderr = b"Runtime image campaign failed at probe; raw diagnostics withheld\n"
        with tempfile.TemporaryDirectory() as directory:
            root, archive, calls, run = self.fixture(directory)
            def unproven(args, **kwargs):
                if args[0] == "node":
                    raise CanaryProcessFailure("abnormal_exit", False, stderr)
                return run(args, **kwargs)
            with self.assertRaises(CleanupIncomplete) as raised:
                qualify(archive, fixture_identity(component="runtime"), "sha256:" + "d" * 64,
                        "e" * 64, root, unproven)
        receipt = raised.exception.receipt
        self.assertEqual((receipt["smoke"], receipt["failed_step"], receipt["failure"]),
                         ("interrupted", "quiesce", "helpers_unquiesced"))
        self.assertIsNone(raised.exception.canary_stage)
        self.assertFalse(any(args[:2] == ["docker", "ps"] for args, _ in calls))

    def test_failed_canary_whose_cleanup_also_fails_keeps_both_facts(self):
        stderr = b"Runtime image campaign failed at bootstrap-probe; raw diagnostics withheld\n"
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep"):
            failure, _ = self.refused(directory, stderr, broken_inventory=True)
        self.assertIsInstance(failure, CleanupIncomplete)
        receipt = failure.receipt
        self.assertEqual((receipt["smoke"], receipt["failed_step"], receipt["failure"], receipt["attempts"]),
                         ("failed", "unknown", "error", 2))
        self.assertTrue(receipt["helpers_quiesced"])
        self.assertFalse(receipt["inventory_reconciled"])
        self.assertEqual(failure.canary_stage, "bootstrap-probe")
        self.assertNotIn("private-daemon-value", json.dumps(receipt) + repr(vars(failure)))

    def published(self, stderr, **kwargs):
        """The public log of a publication whose canary exited by itself with this stderr."""
        with tempfile.TemporaryDirectory() as directory, patch("staging_cd_runtime_smoke.time.sleep"):
            _, qualification = self.exited(directory, stderr, **kwargs)
            def operation(_masker, diagnostics):
                diagnostics.mark("runtime_smoke")
                qualification()
            public = io.StringIO()
            with redirect_stdout(public):
                self.assertEqual(run_publication(operation, component="runtime"), 1)
        self.assertNotIn("private", public.getvalue())
        return public.getvalue().splitlines()

    def test_failed_canary_is_reported_as_a_smoke_failure_naming_its_stage(self):
        stderr = (b"private-helper-output\n"
                  b"Runtime image campaign failed at probe:runtime-ready; raw diagnostics withheld\n")
        first, line, annotation = self.published(stderr)
        self.assertEqual(first, "FAIL publication")
        self.assertRegex(line, r"\AFAIL publication stage=runtime_smoke reason=runtime_smoke_failed component=runtime"
                               r" at=staging_cd_runtime_smoke\.py:[0-9]+ canary=probe:runtime-ready cause=change\Z")
        self.assertIn("Canary stage: probe:runtime-ready", annotation)
        self.assertIn("Stage runtime_smoke: starts the runtime image in a canary", annotation)
        self.assertEqual(legacy("\n".join((first, line, annotation)) + "\n"),
                         "FAIL publication\nFAIL publication stage=runtime_smoke reason=runtime_smoke_failed\n")
        _, line, annotation = self.published(b"private-helper-output\n")
        self.assertRegex(line, r" reason=runtime_smoke_failed component=runtime at=\S+ canary=unknown cause=change\Z")
        self.assertIn("Canary stage: unknown", annotation)

    def test_failed_canary_with_incomplete_cleanup_still_names_its_stage(self):
        stderr = b"Runtime image campaign failed at container-start; raw diagnostics withheld\n"
        _, line, annotation = self.published(stderr, broken_inventory=True)
        self.assertRegex(line, r"\AFAIL publication stage=runtime_smoke reason=runtime_cleanup_incomplete"
                               r" component=runtime at=staging_cd_runtime_smoke\.py:[0-9]+ canary=container-start"
                               r" cause=transient\Z")
        self.assertIn("Canary stage: container-start", annotation)

    def test_cleanup_receipt_survives_publisher_temporary_directory(self):
        with tempfile.TemporaryDirectory() as directory, ExitStack() as stack:
            root = Path(directory)
            output = root / "public" / "receipts.json"
            identity = fixture_identity(component="runtime")
            reservation = dict(identity, schema="cma-version-reservation-v1")
            reservation.pop("build")
            task = {"component": "runtime", "mode": "publish", "reservation": reservation}
            env = {"GITHUB_EVENT_NAME": "push", "GITHUB_RUN_ID": "100", "GITHUB_RUN_ATTEMPT": "1",
                   "CD_COMPONENT": "runtime", "CD_TASKS": json.dumps([task]),
                   "CD_RECEIPTS_PATH": str(output), "RUNNER_TEMP": directory}
            error = CleanupIncomplete("cma-runtime-ci-" + "a" * 36, True, True)
            stack.enter_context(patch.dict(os.environ, env))
            for name in ("event_identity", "snapshot", "Registry", "GitHub", "Reservations"):
                stack.enter_context(patch("staging_cd_publish." + name))
            stack.enter_context(patch("staging_cd_publish.identity", return_value=(identity, None, None)))
            stack.enter_context(patch("staging_cd_publish.try_reuse", return_value=root / "fixture.tar"))
            def interrupted(*_args, **kwargs):
                self.assertTrue(kwargs["qualified"])
                self.assertEqual(kwargs["source"].name, "source")
                kwargs["diagnostics"].mark("runtime_smoke")
                raise error
            stack.enter_context(patch("staging_cd_publish.publish", side_effect=interrupted))
            public = io.StringIO()
            with redirect_stdout(public):
                self.assertEqual(main(), 1)
            self.assertEqual(legacy(public.getvalue()),
                             "FAIL publication\nFAIL publication stage=runtime_smoke reason=runtime_cleanup_incomplete\n")
            self.assertEqual(json.loads(output.with_name("runtime-cleanup.json").read_text()), error.receipt)
            self.assertFalse(output.exists())
            self.assertEqual(list(root.glob("cma-publication-*")), [])

    def test_nonruntime_uses_no_smoke_operations(self):
        run = Mock()
        self.assertIsNone(qualify(None, fixture_identity(), None, None, None, run))
        run.assert_not_called()

    def test_failed_canary_never_authenticates_or_publishes(self):
        with tempfile.TemporaryDirectory() as directory:
            archive, digest, registry, scanner, run = PublicationTests().fixture(directory)
            with patch("staging_cd_publish.inspect", return_value=digest), self.assertRaises(Refusal):
                publish(archive, fixture_identity(component="runtime"), Path(directory), registry,
                        "fixture", "actor", reservation_check=lambda: True, scanner=scanner, runner=run,
                        smoke=Mock(side_effect=Refusal("canary_failed")))
            run.assert_not_called()

    def test_successful_publication_preserves_canary_and_scan_bindings(self):
        with tempfile.TemporaryDirectory() as directory:
            archive, digest, registry, scanner, run = PublicationTests().fixture(directory)
            def smoke(_archive, identity, image_digest, scanned, *_args, **_kwargs):
                return dict(fixture_runtime_receipt()["runtime_smoke"], digest=image_digest,
                            archive=scanned, source=identity["source"])
            with patch("staging_cd_publish.inspect", return_value=digest):
                receipt = publish(archive, fixture_identity(component="runtime"), Path(directory), registry,
                                  "fixture", "actor", reservation_check=lambda: True, scanner=scanner, runner=run, smoke=smoke,
                                  source=fixture_source(Path(directory) / "source"))
            self.assertEqual(receipt["runtime_smoke"]["archive"], receipt["archive"])
            self.assertEqual(release_set({"runtime": receipt})["receipts"]["runtime"], receipt)

    def test_malformed_or_old_unqualified_receipts_cannot_promote(self):
        receipt = fixture_runtime_receipt()
        for field, value in (("digest", "sha256:" + "a" * 64), ("source", "b" * 40),
                             ("archive", "0" * 64), ("passed", 1), ("evidence", "Z" * 64)):
            bad = copy.deepcopy(receipt)
            bad["runtime_smoke"][field] = value
            with self.assertRaises(Refusal):
                validate_receipt(bad)
        old = copy.deepcopy(receipt)
        old.pop("runtime_smoke")
        validate_receipt(old)  # Historical publication remains readable.
        with self.assertRaises(Refusal):
            release_set({"runtime": old})
        with self.assertRaises(Refusal):
            validate_smoke(None, source=receipt["source"], digest=receipt["digest"], archive=receipt["archive"])

    def test_final_qualified_under_an_earlier_contract_stays_readable(self):
        earlier = fixture_runtime_receipt()
        earlier["compatibility"]["runtime_contract"] = "3"
        earlier["runtime_smoke"]["scope"] = "local-contract-3-no-provider-or-model"
        self.assertEqual(validate_receipt(earlier), earlier)
        self.assertEqual(release_set({"runtime": earlier})["receipts"]["runtime"], earlier)
        for scope in ("local-contract-0-no-provider-or-model", "local-contract-four-no-provider-or-model",
                      "local-contract-3", "", None):
            bad = copy.deepcopy(earlier)
            bad["runtime_smoke"]["scope"] = scope
            with self.assertRaises(Refusal):
                validate_receipt(bad)
