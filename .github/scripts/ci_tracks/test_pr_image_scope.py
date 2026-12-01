import copy
import json
import os
import unittest
from unittest.mock import patch

from gate import PRODUCT_IMAGES, evaluate
from selection import pr_image_candidate
from test_gates import needs


class ImageCandidateTests(unittest.TestCase):
    def setUp(self):
        self.repo = 'example/repository'
        self.base, self.head, self.checkout = (letter * 40 for letter in 'abc')
        self.pull = {'base': {'sha': self.base},
                     'head': {'sha': self.head, 'repo': {'full_name': self.repo}}}
        self.result = dict(am=True, eg=True, web=True, deployables=[], two_am_features=False)
        self.paths = ['.github/workflows/ci-rust.yml', '.github/scripts/ci-track-mongo-harness.rb']

    def candidate(self, paths=None, *, merge_paths=None, parents=None):
        paths = self.paths if paths is None else paths
        merge_paths = paths if merge_paths is None else merge_paths
        parents = [self.checkout, self.base, self.head] if parents is None else parents
        with patch.dict(os.environ, GITHUB_SHA=self.checkout), \
                patch('selection.git', return_value=' '.join(parents).encode()), \
                patch('selection.changed_paths', return_value=merge_paths) as comparison:
            result = pr_image_candidate(None, self.pull, self.repo, paths, self.result)
            if result == 'mongo-validation-only':
                comparison.assert_called_once_with(None, self.base, self.checkout)
            return result

    def test_both_diffs_must_prove_the_image_work_is_unaffected(self):
        self.assertEqual(self.candidate(), 'mongo-validation-only')
        for path in (
            '.dockerignore', 'api/Cargo.lock', 'api/crates/cma/Dockerfile', 'web/build/identity.ts',
            '.github/workflows/ci-images.yml', '.github/workflows/ci-omarchy.yml',
            '.github/scripts/ci_image_secret_scan.py', '.github/scripts/runtime-image-evidence.mjs',
            '.github/scripts/multi-am-features/fixture.mjs', '.github/scripts/mongo-contract-tests.sh',
            '.github/scripts/new-unknown-input.py',
        ):
            with self.subTest(path=path):
                changed = self.paths + [path]
                self.assertEqual(self.candidate(changed), 'none')
                self.assertEqual(self.candidate(merge_paths=changed), 'none')
        self.assertEqual(self.candidate([]), 'none')
        self.assertEqual(self.candidate(merge_paths=[]), 'none')
        self.assertEqual(self.candidate(parents=[self.checkout, self.head, self.base]), 'none')

    def test_deployable_fixture_and_fork_cannot_skip_images(self):
        for field, value in [('deployables', ['cma-web']), ('two_am_features', True)]:
            with self.subTest(field=field), patch.dict(self.result, {field: value}):
                self.assertEqual(self.candidate(), 'none')
        self.pull['head']['repo']['full_name'] = 'example/fork'
        self.assertEqual(self.candidate(), 'none')


class ImageGateTests(unittest.TestCase):
    def data(self, track):
        data = needs(track, split=True)
        if track == 'am':
            for job in ('two-am-features', 'eg-fixture-image'):
                data[job]['result'] = 'skipped'
        if track == 'eg':
            for job in ('runtime-images', 'omarchy'):
                del data[job]
        data['changes']['outputs'].update(pr_image_candidate='mongo-validation-only', two_am_features='false')
        return data

    def test_shadow_and_enabled_modes_require_exact_child_outcomes(self):
        for track in ('am', 'eg', 'web'):
            data = self.data(track)
            self.assertEqual(evaluate(track, data, split=True), 'passed')
            for image in PRODUCT_IMAGES & data.keys():
                data[image]['result'] = 'skipped'
            self.assertEqual(evaluate(track, data, split=True, image_skip_enabled=True), 'passed')
            with self.assertRaises(ValueError):
                evaluate(track, data, split=True)
            for job in data.keys() - {'changes'}:
                for bad in ('cancelled', 'failure', 'success' if data[job]['result'] == 'skipped' else 'skipped'):
                    invalid = copy.deepcopy(data)
                    invalid[job]['result'] = bad
                    with self.subTest(track=track, job=job, result=bad), self.assertRaises(ValueError):
                        evaluate(track, invalid, split=True, image_skip_enabled=True)

    def test_full_events_and_inconsistent_evidence_fail_closed(self):
        data = self.data('am')
        with self.assertRaises(ValueError):
            evaluate('am', data, full=True, split=True, image_skip_enabled=True)
        for name, value in [('deployables', json.dumps(['cma-agent-manager'])), ('two_am_features', 'true'),
                            ('pr_image_candidate', ''), ('pr_image_candidate', 'unchecked')]:
            with self.subTest(name=name, value=value), patch.dict(data['changes']['outputs'], {name: value}):
                with self.assertRaises(ValueError):
                    evaluate('am', data, split=True, image_skip_enabled=True)
        data['changes']['outputs']['pr_image_candidate'] = 'none'
        self.assertEqual(evaluate('am', data, split=True, image_skip_enabled=True), 'passed')
        data['am-images']['result'] = 'skipped'
        with self.assertRaises(ValueError):
            evaluate('am', data, split=True, image_skip_enabled=True)
