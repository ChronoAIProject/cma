"""Exercise the real runner with disposable command stubs; no Docker or Cargo needed."""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest


RUNNER = Path(__file__).with_name('run.sh').resolve()
PIN = Path(__file__).with_name('nyxid-commit').read_text().strip()
PHASES = ('ordinary mcp request_binding rest permissions_revoked permissions_restored '
          'service_revoked service_restored ordinary_revoked proof_revoked proof_restored '
          'stop shutdown_acknowledged listener_closed').split()
PREFIX = 'CMA_NYXID_PAIR_V1 '
PRIVATE_VALUE = 'synthetic-private-value'

STUB = r'''#!/usr/bin/env python3
import json
import os
from pathlib import Path
import signal
import sys
import time

root = Path(os.environ['PAIR_TEST_ROOT'])
scenario = os.environ['PAIR_TEST_SCENARIO']
tool, args = Path(sys.argv[0]).name, sys.argv[1:]
secret = 'synthetic-private-value'
cma_test = 'auth::resource_request::tests::paired::real_nyxid_keys_and_egress_authorize_only_current_owner_reads'
nyxid_test = 'services::resource_request_proof::tests::joined::serve_joined_cma_acceptance_fixture'

def record(event):
    with (root / 'events').open('a') as output:
        output.write(json.dumps(event) + '\n')

def finish_fixture(*_):
    sys.exit(23 if scenario == 'fixture_failure' else 0)

record([tool, *args])
if tool == 'git':
    if args[-2:] == ['rev-parse', 'HEAD']:
        print('0' * 40 if scenario == 'wrong_pin' else os.environ['PAIR_TEST_PIN'])
elif tool == 'cargo':
    assert args[:1] == ['test'] and '--locked' in args
    binary = args[args.index('--bin') + 1]
    if '--no-run' in args:
        print(secret, file=sys.stderr)
        if scenario == 'build_failure_' + binary:
            sys.exit(42)
        print(json.dumps({'reason': 'compiler-artifact', 'target': {'name': binary, 'kind': ['bin']},
                          'profile': {'test': True}, 'executable': str(root / 'bin' / binary)}))
    else:
        assert args[-3:] == ['--', '--list', '--ignored']
        name = cma_test if binary == 'cma' else nyxid_test
        print(name + ('_other' if scenario == 'missing_test_' + binary else '') + ': test')
elif tool == 'docker':
    if args[0] == 'run':
        assert args[args.index('--publish') + 1] == '127.0.0.1::27017'
        assert '--noauth' in args and '--tmpfs' in args
        assert '--volume' not in args and '-v' not in args and '--env' not in args
        events = [json.loads(line) for line in (root / 'events').read_text().splitlines()]
        builds = [e for e in events if e[0] == 'cargo' and '--no-run' in e]
        lists = [e for e in events if e[0] == 'cargo' and '--list' in e]
        assert len(builds) == len(lists) == 2
        print(secret)
    elif args[0] == 'port':
        print(scenario.removeprefix('port_') if scenario.startswith('port_') else '127.0.0.1:49152')
    elif args[0] == 'rm':
        assert '--force' in args and '--volumes' in args
        (root / 'removed').touch()
elif tool == 'nyxid-server':
    assert args == [nyxid_test, '--ignored', '--exact', '--nocapture', '--format', 'terse']
    assert os.environ['NYXID_TEST_DATABASE_URL'] == 'mongodb://127.0.0.1:49152/nyxid_pair?directConnection=true'
    manifest = Path(os.environ['NYXID_CMA_JOINED_MANIFEST'])
    assert not manifest.exists() and not manifest.is_symlink()
    assert manifest.parent.stat().st_mode & 0o777 == 0o700
    (root / 'fixture_pid').write_text(str(os.getpid()))
    (root / 'private_dir').write_text(str(manifest.parent))
    print(secret, flush=True)
    if scenario == 'early_exit':
        sys.exit(23)
    signal.signal(signal.SIGTERM, finish_fixture)
    if scenario == 'stubborn_fixture':
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
    if scenario == 'symlink_manifest':
        manifest.symlink_to(root / 'events')
    elif scenario not in {'hang_fixture', 'stubborn_fixture'}:
        manifest.write_text(json.dumps({'client_secret': secret}))
        manifest.chmod(0o600)
    (root / 'fixture_ready').touch()
    while True:
        time.sleep(0.05)
elif tool == 'cma':
    assert args == [cma_test, '--ignored', '--exact', '--nocapture', '--format', 'terse']
    manifest = Path(os.environ['CMA_NYXID_PAIR_MANIFEST'])
    assert str(manifest.parent) == (root / 'private_dir').read_text()
    assert manifest.stat().st_mode & 0o777 == 0o600
    print(manifest.read_text(), flush=True)
    print('panic: ' + secret, file=sys.stderr, flush=True)
    print('embedded CMA_NYXID_PAIR_V1 ' + secret, file=sys.stderr, flush=True)
    phases = os.environ['PAIR_TEST_PHASES'].split()
    if scenario == 'cma_failure':
        phases = phases[:1]
    if scenario != 'no_receipts':
        for phase in phases:
            for status in ['started', 'failed' if scenario == 'cma_failure' else 'passed']:
                print('CMA_NYXID_PAIR_V1 ' + json.dumps({'phase': phase, 'status': status,
                      'elapsed_ms': 1, 'http_statuses': [200]}), file=sys.stderr, flush=True)
    os.kill(int((root / 'fixture_pid').read_text()), signal.SIGTERM)
    sys.exit(37 if scenario == 'cma_failure' else 0)
else:
    sys.exit(99)
'''


def event(phase='ordinary', status='started', **changes):
    value = dict(phase=phase, status=status, elapsed_ms=1, http_statuses=[200])
    return PREFIX + json.dumps(value | changes) + '\n'


class RunnerTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='pair-runner-tests-')
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.output = self.root / 'receipts.log'
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        (self.bin / 'python3').symlink_to(sys.executable)
        (self.root / 'nyxid' / 'backend').mkdir(parents=True)
        (self.root / 'tmp').mkdir()
        for name in ('git', 'cargo', 'docker', 'cma', 'nyxid-server'):
            command = self.bin / name
            command.write_text(STUB)
            command.chmod(0o700)
        self.env = os.environ | {
            'PATH': str(self.bin) + os.pathsep + os.environ['PATH'],
            'TMPDIR': str(self.root / 'tmp'),
            'PAIR_TEST_ROOT': str(self.root), 'PAIR_TEST_PIN': PIN,
            'PAIR_TEST_PHASES': ' '.join(PHASES),
        }

    def launch(self, scenario='success'):
        process = subprocess.Popen(
            [str(RUNNER), str(self.root / 'nyxid'), str(self.output)],
            env=self.env | {'PAIR_TEST_SCENARIO': scenario},
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        self.addCleanup(self.stop_children, process)
        return process

    def stop_children(self, process):
        # A broken cleanup must not leave synthetic children behind after a failed assertion.
        if process.poll() is None:
            process.kill()
        process.communicate()
        path = self.root / 'fixture_pid'
        if path.exists():
            try:
                os.kill(int(path.read_text()), signal.SIGKILL)
            except ProcessLookupError:
                pass

    def check_result(self, process, expected):
        stdout, stderr = process.communicate(timeout=15)
        self.assertEqual(process.returncode, expected, (stdout, stderr))
        self.assertEqual(stderr, '')
        self.assertNotIn(PRIVATE_VALUE, stdout)
        receipts = self.output.read_text()
        self.assertEqual(stdout, receipts + f'exit_code={expected}\n')
        self.assertNotIn(PRIVATE_VALUE, receipts)
        self.assertLessEqual(len(receipts.encode()), 28672)
        self.assertLessEqual(len(receipts.splitlines()), 28)
        self.assertEqual(list((self.root / 'tmp').iterdir()), [])
        events = (self.root / 'events').read_text()
        if '"docker", "run"' in events:
            self.assertTrue((self.root / 'removed').exists())
        if (self.root / 'fixture_pid').exists():
            with self.assertRaises(ProcessLookupError):
                os.kill(int((self.root / 'fixture_pid').read_text()), 0)
        return receipts

    def test_complete_pairing_filters_both_streams_and_cleans_up(self):
        receipts = self.check_result(self.launch(), 0)
        events = [json.loads(line[len(PREFIX):]) for line in receipts.splitlines()]
        self.assertEqual(len(events), 28)
        self.assertEqual({e['phase'] for e in events if e['status'] == 'passed'}, set(PHASES))

    def test_early_fixture_death_fails_without_waiting_for_timeout(self):
        start = time.monotonic()
        self.check_result(self.launch('early_exit'), 1)
        self.assertLess(time.monotonic() - start, 5)

    def test_manifest_wait_has_a_deadline_even_when_fixture_is_alive(self):
        start = time.monotonic()
        result = subprocess.run(
            ['bash', '-c', 'source "$1"; wait_for_manifest $$ "$2" 1',
             'test', str(RUNNER), str(self.root / 'absent')],
            capture_output=True, timeout=4,
        )
        self.assertEqual(result.returncode, 124)
        self.assertLess(time.monotonic() - start, 3)

    def test_killed_fixture_fails_promptly_and_removes_its_container(self):
        process = self.launch('hang_fixture')
        deadline = time.monotonic() + 5
        while not (self.root / 'fixture_ready').exists():
            self.assertIsNone(process.poll())
            self.assertLess(time.monotonic(), deadline)
            time.sleep(0.02)
        start = time.monotonic()
        os.kill(int((self.root / 'fixture_pid').read_text()), signal.SIGKILL)
        self.check_result(process, 1)
        self.assertLess(time.monotonic() - start, 3)

    def test_termination_cleans_up_live_and_term_resistant_fixtures(self):
        for scenario in ('hang_fixture', 'stubborn_fixture'):
            with self.subTest(scenario=scenario):
                self.output.unlink(missing_ok=True)
                (self.root / 'fixture_ready').unlink(missing_ok=True)
                process = self.launch(scenario)
                deadline = time.monotonic() + 5
                while not (self.root / 'fixture_ready').exists():
                    self.assertIsNone(process.poll())
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(0.02)
                process.terminate()
                self.check_result(process, 143)
                (self.root / 'events').unlink()

    def test_build_failures_and_inexact_test_names_never_start_mongo(self):
        for scenario in ('build_failure_cma', 'build_failure_nyxid-server',
                         'missing_test_cma', 'missing_test_nyxid-server', 'wrong_pin'):
            with self.subTest(scenario=scenario):
                self.output.unlink(missing_ok=True)
                process = self.launch(scenario)
                self.check_result(process, 42 if scenario.startswith('build_failure') else 1)
                self.assertNotIn('"docker"', (self.root / 'events').read_text())
                (self.root / 'events').unlink()

    def test_unsafe_port_bindings_are_refused(self):
        for endpoint in ('0.0.0.0:49152', '127.0.0.1:27017', '127.0.0.1:27018',
                         '127.0.0.1:1024', '127.0.0.1:65536'):
            with self.subTest(endpoint=endpoint):
                self.output.unlink(missing_ok=True)
                self.check_result(self.launch('port_' + endpoint), 1)
                self.assertFalse((self.root / 'fixture_pid').exists())
                self.assertNotIn('"nyxid-server", "services::', (self.root / 'events').read_text())
                (self.root / 'events').unlink()

    def test_symlink_manifest_is_refused(self):
        self.check_result(self.launch('symlink_manifest'), 1)

    def test_receipt_path_cannot_overwrite_an_existing_file_or_symlink(self):
        target = self.root / 'untouched'
        target.write_text(PRIVATE_VALUE)
        self.output.symlink_to(target)
        process = self.launch()
        stdout, stderr = process.communicate(timeout=5)
        self.assertNotEqual(process.returncode, 0)
        self.assertEqual(stdout, 'exit_code=1\n')
        self.assertEqual(stderr, '')
        self.assertEqual(target.read_text(), PRIVATE_VALUE)
        self.assertFalse((self.root / 'events').exists())

    def test_cma_failure_preserves_exit_code_and_safe_partial_receipts(self):
        receipts = self.check_result(self.launch('cma_failure'), 37)
        self.assertIn('"status":"failed"', receipts)

    def test_success_without_receipts_is_rejected(self):
        self.check_result(self.launch('no_receipts'), 1)

    def test_fixture_failure_is_not_reported_as_success(self):
        self.check_result(self.launch('fixture_failure'), 23)

    def filter(self, raw, status=1, env=None):
        source = self.root / 'raw.log'
        source.write_text(raw)
        result = subprocess.run(
            ['bash', '-c', 'source "$1"; filter_receipts "$2" "$3" "$4"',
             'test', str(RUNNER), str(source), str(self.output), str(status)],
            capture_output=True, timeout=5, env=env,
        )
        return result, self.output.read_text()

    def test_filter_discards_long_raw_lines_and_embedded_receipt_prefixes(self):
        raw = ('x' * (1024 * 1024) + event() + PRIVATE_VALUE + '\n' +
               'embedded ' + event() + event() + event(status='passed'))
        result, output = self.filter(raw)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(len(output.splitlines()), 2)
        self.assertNotIn(PRIVATE_VALUE, output)

    def test_filter_refuses_arbitrary_fields_values_and_oversized_receipts(self):
        invalid = [
            PREFIX + PRIVATE_VALUE + '\n',
            event(client_secret=PRIVATE_VALUE), event(phase=PRIVATE_VALUE),
            event(status=PRIVATE_VALUE), event(elapsed_ms=PRIVATE_VALUE),
            event(elapsed_ms=True), event(http_statuses=[PRIVATE_VALUE]),
            event(http_statuses=[True]), event(http_statuses=[999]),
            event(http_statuses=[200] * 17), event(status='passed'),
            event() + event(), event().rstrip() + ' ' * 1024 + '\n',
        ]
        for raw in invalid:
            with self.subTest(raw=raw[:100]):
                result, output = self.filter(raw)
                self.assertNotEqual(result.returncode, 0)
                self.assertNotIn(PRIVATE_VALUE, output)
                self.assertLessEqual(len(output.encode()), 28672)

    def test_filter_refuses_more_than_28_lines(self):
        raw = ''.join(event(phase, status) for phase in PHASES for status in ('started', 'passed'))
        result, output = self.filter(raw + event(), 0)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(output.splitlines()), 28)

    def test_python_optimization_cannot_disable_receipt_validation(self):
        result, output = self.filter(event(client_secret=PRIVATE_VALUE),
                                     env=os.environ | {'PYTHONOPTIMIZE': '1'})
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(output, '')


if __name__ == '__main__':
    unittest.main()
