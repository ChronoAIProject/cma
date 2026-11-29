"""A listening local forward does not establish that its Manager can serve."""

from pathlib import Path
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parent / 'owner'))
from run import Fixture


class ManagerReadinessTests(unittest.TestCase):
    def fixture(self, replies):
        origin = 'http://127.0.0.1:12345'
        child = Mock()
        child.poll.return_value = None
        fixture = Fixture.__new__(Fixture)
        fixture.ready = {'fixture': 'prepared', 'run_id': 'cma-ci-' + 'a' * 12,
                         'context': 'kind-cma-ci-' + 'a' * 12, 'server': origin}
        fixture.client = Mock(namespace='cma-native-am', forwards={('am-b-0', 8080): (child, origin)})
        fixture.client.forward.return_value = origin
        fixture.client.http.side_effect = replies
        fixture.client.kjson.return_value = {'status': {'phase': 'Running'}}

        def bounded_wait(predicate, _seconds, label):
            for _ in replies:
                if predicate():
                    return True
            raise TimeoutError(label)

        fixture.client.wait.side_effect = bounded_wait
        return fixture

    def test_forward_listening_waits_until_remote_manager_serves(self):
        fixture = self.fixture([(503, {}), (200, {})])
        self.assertEqual(fixture.repairPreparedForward('b'), {'outcome': 'renewed_running'})
        self.assertEqual(fixture.client.http.call_count, 2)
        fixture.client.http.assert_called_with('http://127.0.0.1:12345', 'GET', '/ready')
        fixture.client.forward.assert_called_once_with('am-b-0', 8080, renew=True)

    def test_listening_forward_with_unready_manager_does_not_report_repair(self):
        fixture = self.fixture([(503, {}), (503, {})])
        with self.assertRaisesRegex(TimeoutError, 'am_not_ready_b'):
            fixture.repairPreparedForward('b')
        self.assertEqual(fixture.client.http.call_count, 2)

    def test_repaired_forward_rejects_a_changed_origin_before_probing(self):
        fixture = self.fixture([(200, {})])
        fixture.client.forward.return_value = 'http://127.0.0.1:12346'
        with self.assertRaisesRegex(RuntimeError, 'prepared_forward_origin_changed'):
            fixture.repairPreparedForward('b')
        fixture.client.http.assert_not_called()

    def test_readiness_observes_connection_recovery_without_a_second_renewal(self):
        fixture = self.fixture([ConnectionRefusedError(), (200, {})])
        self.assertEqual(fixture.repairPreparedForward('b'), {'outcome': 'renewed_running'})
        self.assertEqual(fixture.client.http.call_count, 2)
        self.assertEqual(fixture.client.forward.call_count, 1)

    def test_failed_manager_after_renewal_is_reported(self):
        fixture = self.fixture([(503, {})])
        fixture.client.kjson.return_value = {'status': {'phase': 'Failed'}}
        with self.assertRaisesRegex(RuntimeError, 'am_exited_before_ready_b'):
            fixture.repairPreparedForward('b')

    def test_initial_manager_waits_for_pod_and_http_readiness(self):
        fixture = self.fixture([(503, {}), (200, {})])
        fixture.origins = {}
        fixture.client.k.side_effect = [
            '{"status":{"phase":"Running","conditions":[{"type":"Ready","status":"False"}]}}',
            '{"status":{"phase":"Running","conditions":[{"type":"Ready","status":"True"}]}}',
        ]
        fixture.wait_am('b')
        self.assertEqual(fixture.client.k.call_count, 2)
        self.assertEqual(fixture.client.http.call_count, 2)
        self.assertEqual(fixture.origins, {'b': 'http://127.0.0.1:12345'})
        fixture.client.forward.assert_called_once_with('am-b-0', 8080, renew=False)

    def test_initial_failed_pod_is_rejected_before_forwarding(self):
        fixture = self.fixture([(200, {})])
        fixture.client.k.return_value = '{"status":{"phase":"Failed"}}'
        with self.assertRaisesRegex(RuntimeError, 'am_failed_b'):
            fixture.wait_am('b')
        fixture.client.forward.assert_not_called()
        fixture.client.http.assert_not_called()

    def test_absent_pod_times_out_before_forwarding(self):
        fixture = self.fixture([(200, {})])
        fixture.client.k.return_value = ''
        with self.assertRaisesRegex(TimeoutError, 'am_pod_not_ready_b'):
            fixture.wait_am('b')
        fixture.client.forward.assert_not_called()
        fixture.client.http.assert_not_called()


if __name__ == '__main__':
    unittest.main()
