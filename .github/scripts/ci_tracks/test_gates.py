import copy
import json
import unittest

from children import evaluate as child_result
from gate import EXPECTED, PRODUCT_IMAGES, evaluate
from version_label import deployables, selected_upgrade


def needs(track, selected=True):
    tracks = dict(repo=True, am=selected, eg=selected, web=selected)
    outputs = {key: json.dumps(value) for key, value in tracks.items()}
    outputs['approval_contract'] = json.dumps(selected)
    outputs['two_am_features'] = json.dumps(selected)
    outputs.update(test_tracks=json.dumps(tracks), deployables='[]', pr_image_candidate='none',
                   am_packages='["cma"]' if selected else '[]', eg_packages='["cmaeg"]' if selected else '[]')
    result = {job: {'result': 'success' if selected or track == 'repo' else 'skipped'} for job in EXPECTED[track]}
    result['changes'] = {'result': 'success', 'outputs': outputs}
    return result


class GateTests(unittest.TestCase):
    def test_every_track_requires_success(self):
        for track, jobs in EXPECTED.items():
            self.assertEqual(evaluate(track, needs(track)), 'passed')
            for job in jobs | {'changes'}:
                for status in ['failure', 'cancelled', 'skipped', None]:
                    data = needs(track)
                    data[job]['result'] = status
                    with self.subTest(track=track, job=job, status=status), self.assertRaises(ValueError):
                        evaluate(track, data)
                data = needs(track)
                del data[job]
                with self.assertRaises(ValueError):
                    evaluate(track, data)

    def test_legitimate_path_skip_with_shared_success(self):
        for track in ['am', 'eg', 'web']:
            data = needs(track, False)
            for job in {'rust-test-build', 'runtime-images', 'omarchy'} & set(data):
                data[job]['result'] = 'success'
            self.assertEqual(evaluate(track, data), 'skipped-by-path')
            data[track]['result'] = 'failure'
            with self.assertRaises(ValueError):
                evaluate(track, data)

    def test_web_requires_results_for_both_callers(self):
        self.assertEqual(EXPECTED['web'], {'web', 'web-images'})
        for split in (False, True):
            for status in ('failure', 'timed_out', 'cancelled', 'skipped', None):
                with self.subTest(split=split, status=status), self.assertRaises(ValueError):
                    data = needs('web')
                    data['web']['result'] = status
                    evaluate('web', data, split=split)
            data = needs('web')
            del data['web']
            with self.assertRaisesRegex(ValueError, 'missing or unexpected'):
                evaluate('web', data, split=split)
            self.assertEqual(evaluate('web', needs('web'), split=split), 'passed')
            self.assertEqual(evaluate('web', needs('web', False), split=split), 'skipped-by-path')

    def test_web_image_exception_still_requires_web_tests(self):
        data = needs('web')
        data['changes']['outputs']['pr_image_candidate'] = 'mongo-validation-only'
        data['web-images']['result'] = 'skipped'
        self.assertEqual(evaluate('web', data, split=True, image_skip_enabled=True), 'passed')
        data['web']['result'] = 'skipped'
        with self.assertRaisesRegex(ValueError, 'unexpected result for web: skipped'):
            evaluate('web', data, split=True, image_skip_enabled=True)

    def test_malformed_outputs_never_skip(self):
        for key, value in [('am', ''), ('eg', 'False'), ('repo', 'false'), ('test_tracks', '{}'), ('deployables', 'null'), ('am_packages', 'null'), ('eg_packages', '["cmaeg"]'), ('test_tracks', '{"repo":1,"am":false,"eg":false,"web":false}'), ('deployables', '["private-target"]')]:
            data = needs('am', False)
            data['changes']['outputs'][key] = value
            with self.assertRaises(ValueError):
                evaluate('am', data)

    def test_split_am_requires_runtime_images_for_eg_only_changes(self):
        data = needs('am', False)
        outputs = data['changes']['outputs']
        tracks = json.loads(outputs['test_tracks'])
        tracks['eg'] = True
        outputs.update(eg='true', eg_packages='["cmaeg"]', test_tracks=json.dumps(tracks))
        for job in ('runtime-images', 'omarchy', 'rust-test-build'):
            data[job]['result'] = 'success'
        self.assertEqual(evaluate('am', data, split=True), 'passed')
        for job in ('runtime-images', 'omarchy', 'changes'):
            for status in ('skipped', 'failure', 'cancelled', None):
                mutated = copy.deepcopy(data)
                mutated[job]['result'] = status
                with self.subTest(job=job, status=status), self.assertRaises(ValueError):
                    evaluate('am', mutated, split=True)

    def test_approval_contract_requires_only_test_archive_for_web_only_changes(self):
        data = needs('am', False)
        outputs = data['changes']['outputs']
        tracks = json.loads(outputs['test_tracks'])
        tracks['web'] = True
        outputs.update(web='true', approval_contract='true', test_tracks=json.dumps(tracks))
        data['rust-test-build']['result'] = 'success'
        data['approval-contract']['result'] = 'success'
        for split in (False, True):
            self.assertEqual(evaluate('am', data, split=split), 'passed')
            for job in ('rust-test-build', 'approval-contract'):
                for status in ('failure', 'cancelled', 'skipped'):
                    mutated = copy.deepcopy(data)
                    mutated[job]['result'] = status
                    with self.subTest(split=split, job=job, status=status), self.assertRaises(ValueError):
                        evaluate('am', mutated, split=split)
        data['changes']['outputs'].pop('approval_contract')
        with self.assertRaises(ValueError):
            evaluate('am', data, split=True)

    def test_two_manager_fixture_is_required_only_when_selected(self):
        data = needs('am')
        data['changes']['outputs']['two_am_features'] = 'false'
        with self.assertRaisesRegex(ValueError, 'fixture did not reach'):
            evaluate('am', data, split=True)
        data['two-am-features']['result'] = 'skipped'
        self.assertEqual(evaluate('am', data, split=True), 'passed')
        del data['changes']['outputs']['two_am_features']
        with self.assertRaisesRegex(ValueError, 'fixture selection'):
            evaluate('am', data, split=True)

    def test_split_fixture_failure_blocks_am_without_a_direct_gateway_image_dependency(self):
        data = needs('am')
        outputs = data['changes']['outputs']
        tracks = json.loads(outputs['test_tracks'])
        tracks['eg'] = False
        outputs.update(eg='false', eg_packages='[]', test_tracks=json.dumps(tracks))
        self.assertEqual(evaluate('am', data, split=True), 'passed')
        for outcome in ('skipped', 'cancelled', 'failure'):
            data['two-am-features']['result'] = outcome
            with self.assertRaisesRegex(ValueError, 'fixture did not reach'):
                evaluate('am', data, split=True)

    def test_split_gates_validate_shared_jobs_for_every_selected_consumer(self):
        for am, eg, approval, fixture in (
            (False, False, False, False),
            (False, False, True, False),
            (True, False, True, False),
            (False, True, False, False),
            (True, True, True, False),
            (True, False, True, True),
            (True, True, True, True),
        ):
            tracks = dict(repo=True, am=am, eg=eg, web=True)
            for track, active in (('am', am), ('eg', eg)):
                data = needs(track, False)
                outputs = data['changes']['outputs']
                outputs.update({key: json.dumps(value) for key, value in tracks.items()})
                outputs.update(test_tracks=json.dumps(tracks),
                               approval_contract=json.dumps(approval), two_am_features=json.dumps(fixture),
                               am_packages='["cma"]' if am else '[]', eg_packages='["cmaeg"]' if eg else '[]')
                data[track]['result'] = 'success' if active else 'skipped'
                if track == 'am':
                    for job, selected in (('approval-contract', approval), ('am-images', am),
                                          ('runtime-images', am or eg), ('omarchy', am or eg),
                                          ('two-am-features', fixture)):
                        data[job]['result'] = 'success' if selected else 'skipped'
                else:
                    del data['runtime-images'], data['omarchy']
                shared = {'rust-test-build': am or eg or approval}
                if track == 'eg':
                    shared['eg-images'] = eg or fixture
                for job, selected in shared.items():
                    data[job]['result'] = 'success' if selected else 'skipped'
                for candidate in ('none', 'mongo-validation-only'):
                    for enabled in (False, True):
                        scenario = copy.deepcopy(data)
                        scenario['changes']['outputs']['pr_image_candidate'] = candidate
                        with self.subTest(track=track, am=am, eg=eg, approval=approval,
                                          fixture=fixture, candidate=candidate, enabled=enabled):
                            if fixture and candidate == 'mongo-validation-only':
                                with self.assertRaisesRegex(ValueError, 'conflicts with required coverage'):
                                    evaluate(track, scenario, split=True, image_skip_enabled=enabled)
                                continue
                            if enabled and candidate == 'mongo-validation-only':
                                for job in PRODUCT_IMAGES & scenario.keys():
                                    scenario[job]['result'] = 'skipped'
                            passed = ((am or approval or (eg and not (enabled and candidate == 'mongo-validation-only')))
                                      if track == 'am' else eg)
                            self.assertEqual(evaluate(track, scenario, split=True, image_skip_enabled=enabled),
                                             'passed' if passed else 'skipped-by-path')
                            for job in scenario.keys() - {'changes'}:
                                for wrong in {'success', 'skipped', 'cancelled', 'failure', None} - {scenario[job]['result']}:
                                    mutated = copy.deepcopy(scenario)
                                    mutated[job]['result'] = wrong
                                    with self.assertRaises(ValueError):
                                        evaluate(track, mutated, split=True, image_skip_enabled=enabled)
                                mutated = copy.deepcopy(scenario)
                                del mutated[job]
                                with self.assertRaises(ValueError):
                                    evaluate(track, mutated, split=True, image_skip_enabled=enabled)

    def test_post_merge_gateway_image_can_be_selected_for_the_two_manager_fixture(self):
        data = needs('eg', False)
        outputs = data['changes']['outputs']
        tracks = json.loads(outputs['test_tracks'])
        tracks['am'] = True
        outputs.update(am='true', am_packages='["cma"]', test_tracks=json.dumps(tracks), two_am_features='true')
        data['eg-images']['result'] = 'success'
        self.assertEqual(evaluate('eg', data), 'skipped-by-path')
        data['eg-images']['result'] = 'failure'
        with self.assertRaisesRegex(ValueError, 'fixture requires the Gateway image'):
            evaluate('eg', data)

    def test_split_eg_expects_no_runtime_jobs(self):
        for selected in (True, False):
            data = needs('eg', selected)
            for job in ('runtime-images', 'omarchy'):
                del data[job]
            self.assertEqual(evaluate('eg', data, split=True),
                             'passed' if selected else 'skipped-by-path')
            data['eg']['result'] = 'cancelled'
            with self.assertRaises(ValueError):
                evaluate('eg', data, split=True)

    def test_reusable_result_requires_all_children(self):
        for track in ['am', 'eg']:
            data = {job: {'result': 'success'} for job in ['lint', 'tests', 'timing', 'mongo', 'isolation']}
            if track == 'eg':
                data['isolation']['result'] = 'skipped'
            child_result(track, data)
            for job in data:
                bad = copy.deepcopy(data)
                bad[job]['result'] = 'cancelled'
                with self.assertRaises(ValueError):
                    child_result(track, bad)

    def test_labels_required_independently_of_deployables(self):
        def event(*labels):
            return {'pull_request': {'labels': [{'name': name} for name in labels]}}
        for images in [[], ['cma-web']]:
            for bump in ['major', 'minor', 'patch']:
                with self.subTest(images=images, bump=bump):
                    self.assertEqual(selected_upgrade(event('unrelated', 'version-upgrade:' + bump), images), bump)
            for labels in [[], ['unrelated'], ['version-upgrade:other'],
                           ['version-upgrade:major', 'version-upgrade:minor'],
                           ['version-upgrade:patch', 'version-upgrade:other'],
                           ['version-upgrade:patch', 'version-upgrade:patch']]:
                with self.subTest(images=images, labels=labels), self.assertRaises(ValueError):
                    selected_upgrade(event(*labels), images)
            for labels in [None, {}, ['version-upgrade:patch'], [{'name': None}], [{}]]:
                with self.subTest(images=images, malformed=labels), self.assertRaises(ValueError):
                    selected_upgrade({'pull_request': {'labels': labels}}, images)
        for bad in [None, {}, ['cma-web', 'cma-web'], ['unknown'], ['cma-web', 'cma-runtime']]:
            with self.assertRaises(ValueError):
                deployables(bad)


if __name__ == '__main__':
    unittest.main()
