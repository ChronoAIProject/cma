"""Provenance controls preserve bounded evidence without publishing raw output."""

import json
from pathlib import Path
from subprocess import TimeoutExpired
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent / 'owner'))
from common import CommandFailure
from provenance_progress import provenance_backfill, run_script


class ProvenanceControlsTests(unittest.TestCase):
    def fixture(self):
        target = ('agent', 'sandbox', 'operation', False)
        return SimpleNamespace(
            client=SimpleNamespace(namespace='cma-native-am'),
            ready={'fixture': 'features', 'run_id': 'cma-ci-' + 'a' * 12,
                   'context': 'kind-cma-ci-' + 'a' * 12, 'server': 'https://127.0.0.1:1234'},
            provenance_original={'target': target, 'previous_receipt': None}, mongo=Mock())

    def test_declared_script_error_is_preserved_but_unknown_output_is_private(self):
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / 'command.private.log'
            error = CommandFailure('synthetic', 'synthetic', 1, 0, log)
            fixture = SimpleNamespace(mongo=Mock(side_effect=error))
            cases = [('Error: provenance_progress_claim_candidates_unbound',
                      'provenance_progress_claim_candidates_unbound'),
                     ('Error: provenance_progress_arbitrary_private_value',
                      'provenance_progress_control_command_failed'),
                     ('Error: provenance_progress_claim_candidates_unbound private_value',
                      'provenance_progress_control_command_failed')]
            for raw, expected in cases:
                with self.subTest(expected=expected, raw=raw):
                    log.write_text(raw)
                    with self.assertRaisesRegex(RuntimeError, '^' + expected + '$') as caught:
                        run_script(fixture, {})
                    self.assertIs(caught.exception.__cause__, error)

    def test_timeouts_and_invalid_responses_are_separate_failures(self):
        for error, code in [(TimeoutExpired('synthetic', 1), 'control_timeout'),
                            (TimeoutError('private_value'), 'control_timeout'),
                            (json.JSONDecodeError('private_value', '', 0), 'control_response_invalid')]:
            with self.subTest(code=code):
                with self.assertRaisesRegex(RuntimeError, '^provenance_progress_' + code + '$'):
                    run_script(SimpleNamespace(mongo=Mock(side_effect=error)), {})

    def test_release_accepts_only_bounded_distinct_candidate_receipts(self):
        claim = {'transaction_sha256': 'a' * 64, 'operation_sha256': 'b' * 64}
        target = dict(agentId='agent', sandboxId='sandbox', operationId='operation')
        fixture = self.fixture()
        with patch('provenance_progress.run_script', return_value={'released': True}) as script:
            self.assertEqual(provenance_backfill(fixture, action='release', claims=[claim], **target),
                             {'released': True})
            self.assertEqual(script.call_args.args[1]['claims'], [claim])
            for claims in ([], [claim, claim], [claim] * 3, [{'transaction_sha256': 'a' * 64}],
                           [{**claim, 'operation_sha256': 'private_value'}]):
                with self.subTest(claims=claims):
                    script.reset_mock()
                    with self.assertRaises(ValueError):
                        provenance_backfill(fixture, action='release', claims=claims, **target)
                    script.assert_not_called()
            with self.assertRaises(ValueError):
                provenance_backfill(fixture, action='release', unknown=True, claims=[claim], **target)


if __name__ == '__main__':
    unittest.main()
