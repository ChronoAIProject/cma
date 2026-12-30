"""Integration-only packages need named execution evidence in the product phase."""

import contextlib
import gc
import io
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
from tempfile import TemporaryDirectory
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch
import warnings

import boundary_pipeline
from context import Checkout, FixtureTerminated
import integration_suites
from integration_suites import Suite
from nextest_evidence import ListOrRun, _run_receipt
from pipeline import phase_list
import product
from refusals import Refusal
from scope import Graph, Selection


class IntegrationSelection(unittest.TestCase):
    def test_previous_product_cannot_lose_its_library_to_become_a_suite(self):
        directory = "api/tests/integration"
        old = SimpleNamespace(directories={"api/crates/backend": "backend", directory: "old-name"})
        for name in ("backend", "new-name"):
            with self.subTest(name=name):
                new = SimpleNamespace(directories={directory: name})
                with self.assertRaisesRegex(Refusal, "previous product package") as result:
                    integration_suites.compare({name: Suite(("checks",), False)}, new, {}, old)
                self.assertEqual(result.exception.code, "INV-COMPILER")

    def test_a_suite_target_cannot_disappear_when_a_second_target_survives(self):
        graph = SimpleNamespace(directories={"api/tests/integration": "checks"})
        with self.assertRaisesRegex(Refusal, "removed integration test targets \\['original'\\]"):
            integration_suites.compare({"checks": Suite(("second",), False)}, graph,
                                       {"checks": Suite(("original", "second"), False)}, graph)

    def test_nested_suites_do_not_claim_shared_model_or_registration_paths(self):
        graph = Graph.__new__(Graph)
        graph.directories = {"api/tests/integration": "suite", "api/tests/integration/nested": "nested"}
        self.assertEqual(graph.owner("api/tests/integration/cases.rs"), "suite")
        self.assertEqual(graph.owner("api/tests/integration/nested/cases.rs"), "nested")
        self.assertIsNone(graph.owner("api/tests/integration/models/lease/cases.json"))
        self.assertIsNone(graph.owner("api/tests/integration/nested/checks.json"))

    def test_charter_docs_select_each_test_target(self):
        checkout = SimpleNamespace(cargo=Mock(), api=Path("/candidate/api"))
        package = {"name": "suite", "targets": [{"name": "first"}, {"name": "second"}]}
        with (patch.object(boundary_pipeline.charter, "integration_suite", create=True, return_value=True),
              patch.object(boundary_pipeline.charter, "facts", return_value={"role": "test"}),
              patch.object(boundary_pipeline.charter, "render", return_value="Charter")):
            boundary_pipeline.docs(checkout, package)
        self.assertEqual([call.args[:6] for call in checkout.cargo.call_args_list],
                         [("rustdoc", "--locked", "-p", "suite", "--test", target)
                          for target in ("first", "second")])

    def test_the_product_keeps_builds_and_the_suite_keeps_test_checks(self):
        suite = {"checks": Suite(("checks",), False)}
        selection = Selection("base", "head", [], ["backend", "checks"], ["backend", "checks", "caller"],
                              [], False, "fixture", suite)
        command = Mock(return_value=SimpleNamespace(returncode=0))
        checkout = SimpleNamespace(cargo=command)
        launcher = Path("/fixture-runner")
        with (patch.object(integration_suites, "launcher", return_value=launcher),
              patch.object(product, "run_integration", return_value={"evidence": "suite receipt"}) as run):
            evidence = product.run(checkout, selection)
        run.assert_called_once_with(checkout, selection, suite, launcher)
        self.assertEqual(evidence["packages"], ["backend", "checks", "caller"])
        self.assertEqual(selection.proof_crates, ["backend"])
        builds = [call.args for call in command.call_args_list]
        products = ("--locked", "-p", "backend", "-p", "caller")
        all_targets = ("--locked", "-p", "backend", "-p", "checks", "-p", "caller", "--all-targets", "--all-features")
        self.assertEqual(builds, [("fmt", "--all", "--check"), ("check", *all_targets), ("build", *products),
                                  ("clippy", *all_targets, "--", "-D", "warnings"),
                                  ("nextest", "run", *products, "--no-tests=fail", "--no-fail-fast"),
                                  ("test", "--doc", *products)])

    def test_inventory_and_execution_remain_required_for_suite_only_changes(self):
        selection = Selection("base", "head", [], ["checks"], ["checks"], [], False, "fixture",
                              {"checks": Suite(("checks",), False)})
        phases = {phase["id"]: phase["required"] for phase in phase_list("comparison", selection, [], {})}
        for name in ("inventory", "product", "review"):
            self.assertTrue(phases[name])
        for name in ("proofs", "boundary-tests", "mutation"):
            self.assertFalse(phases[name])

    def test_fixture_runner_must_be_explicit_and_outside_candidate(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            runner = root / "launcher"
            runner.touch(mode=0o700)
            for path in ("", "launcher", str(runner)):
                with self.subTest(path=path), self.assertRaises(Refusal) as result:
                    integration_suites.launcher(SimpleNamespace(root=root, environment=lambda: {
                        "CMA_INTEGRATION_TEST_RUNNER": path}))
                self.assertEqual(result.exception.code, "SUITE-ENVIRONMENT")


class FixtureDeadline(unittest.TestCase):
    def test_successful_teardown_cannot_change_a_timeout_to_a_pass(self):
        with TemporaryDirectory() as directory:
            api = Path(directory) / "api"
            api.mkdir()
            checkout = Checkout(api.parent / ".agents/skills/verify")
            program = (
                "import signal, time, pathlib\n"
                "def stop(*_):\n"
                "    pathlib.Path('stopped').touch()\n"
                "    raise SystemExit(0)\n"
                "signal.signal(signal.SIGTERM, stop)\n"
                "time.sleep(30)\n"
            )
            with self.assertRaises(subprocess.TimeoutExpired) as result:
                checkout.supervised([sys.executable, "-IB", "-c", program], env={}, timeout=2)
            self.assertEqual(result.exception.timeout, 2)
            self.assertTrue((api / "stopped").is_file())

    def test_unresponsive_supervisor_is_killed_after_bounded_teardown(self):
        checkout = Checkout(Path("/test/.agents/skills/verify"))
        original = subprocess.TimeoutExpired("runner", 900, stderr=b"starting\n")
        teardown = subprocess.TimeoutExpired("runner", 90, stderr=b"starting\ncleanup failed\n")
        with patch("context.subprocess.Popen") as popen, patch("context.os.killpg") as kill_group:
            child = popen.return_value
            child.pid = 12345
            child.returncode = None
            child.communicate.side_effect = [original, teardown]
            def reaped(*, timeout):
                self.assertGreater(timeout, 0)
                self.assertLessEqual(timeout, 5)
                child.returncode = -signal.SIGKILL
            child.wait.side_effect = reaped
            with self.assertRaises(subprocess.TimeoutExpired) as result:
                checkout.supervised(["runner"], env={}, timeout=900)
        self.assertIs(result.exception, original)
        self.assertEqual(result.exception.timeout, 900)
        self.assertEqual(result.exception.stderr, teardown.stderr)
        self.assertEqual([call.kwargs["timeout"] for call in child.communicate.call_args_list], [900, 90])
        child.terminate.assert_called_once_with()
        kill_group.assert_called_once_with(child.pid, signal.SIGKILL)
        child.kill.assert_called_once_with()
        child.wait.assert_called_once()
        child.__exit__.assert_called_once()

    @staticmethod
    def _interrupt_when_ready(ready, stop, timeout=5.0):
        deadline = time.monotonic() + timeout
        while not stop.is_set() and not ready.is_file() and time.monotonic() < deadline:
            stop.wait(0.02)
        if not stop.is_set() and ready.is_file():
            os.kill(os.getpid(), signal.SIGINT)

    def test_keyboard_interrupt_reaps_killed_supervisor_and_handles_graceful_stop(self):
        with TemporaryDirectory() as directory:
            api = Path(directory) / "api"
            api.mkdir()
            checkout = Checkout(api.parent / ".agents/skills/verify")
            graceful = (
                "import pathlib, signal, time\n"
                "def stop(*_):\n"
                "    pathlib.Path('ki-stopped').touch()\n"
                "    raise SystemExit(0)\n"
                "signal.signal(signal.SIGTERM, stop)\n"
                "pathlib.Path('ki-ready').touch()\n"
                "time.sleep(30)\n"
            )
            stop = threading.Event()
            worker = threading.Thread(target=self._interrupt_when_ready, args=(api / "ki-ready", stop))
            worker.start()
            try:
                with self.assertRaises(KeyboardInterrupt):
                    checkout.supervised([sys.executable, "-IB", "-c", graceful], env={}, timeout=10)
            finally:
                stop.set()
                worker.join(timeout=5.0)
                self.assertFalse(worker.is_alive())
            self.assertTrue((api / "ki-stopped").is_file())

            stubborn = (
                "import pathlib, signal, time\n"
                "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
                "signal.signal(signal.SIGINT, signal.SIG_IGN)\n"
                "pathlib.Path('stubborn-ready').touch()\n"
                "time.sleep(30)\n"
            )
            orig_popen = subprocess.Popen
            children = []
            class FastGracePopen(orig_popen):
                def communicate(self, input=None, timeout=None):
                    if timeout == 90:
                        timeout = 0.5
                    return super().communicate(input=input, timeout=timeout)
            def track(*args, **kwargs):
                proc = FastGracePopen(*args, **kwargs)
                children.append(proc)
                return proc
            stop = threading.Event()
            worker = threading.Thread(target=self._interrupt_when_ready, args=(api / "stubborn-ready", stop))
            worker.start()
            with warnings.catch_warnings(record=True) as caught:
                warnings.simplefilter("always")
                with patch("context.subprocess.Popen", side_effect=track):
                    try:
                        with self.assertRaises(KeyboardInterrupt):
                            checkout.supervised([sys.executable, "-IB", "-c", stubborn], env={}, timeout=10)
                    finally:
                        stop.set()
                        worker.join(timeout=5.0)
                        self.assertFalse(worker.is_alive())
                self.assertEqual(children[0].returncode, -signal.SIGKILL)
                self.assertTrue(children[0].stdout.closed and children[0].stderr.closed)
                children.clear()
                gc.collect()
            self.assertEqual([w for w in caught if issubclass(w.category, ResourceWarning)], [])

            # Bounded interrupt helper must never hang when the child exits early before signaling ready.
            early_stop = threading.Event()
            early_worker = threading.Thread(target=self._interrupt_when_ready, args=(api / "never-ready", early_stop))
            started = time.monotonic()
            early_worker.start()
            try:
                res = checkout.supervised([sys.executable, "-IB", "-c", "import sys; sys.exit(1)"], env={}, timeout=5)
                self.assertEqual(res.returncode, 1)
            finally:
                early_stop.set()
                early_worker.join(timeout=5.0)
                self.assertFalse(early_worker.is_alive())
            self.assertLess(time.monotonic() - started, 2.0)

    def test_interrupt_during_teardown_or_forced_reap_propagates_and_reaps_without_zombies(self):
        with TemporaryDirectory() as directory:
            api = Path(directory) / "api"
            api.mkdir()
            checkout = Checkout(api.parent / ".agents/skills/verify")
            orig_popen = subprocess.Popen

            # KeyboardInterrupt during the 90s teardown window after TimeoutExpired must not be swallowed.
            children = []
            grace_ready = api / "grace-ki-ready"
            stubborn_grace = (
                "import pathlib, signal, time\n"
                "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
                "pathlib.Path('grace-ki-ready').touch()\n"
                "time.sleep(30)\n"
            )
            class KiDuringGracePopen(orig_popen):
                def communicate(self, input=None, timeout=None):
                    if timeout == 90:
                        raise KeyboardInterrupt("interrupted during teardown")
                    deadline = time.monotonic() + 5.0
                    while not grace_ready.is_file() and time.monotonic() < deadline:
                        time.sleep(0.02)
                    return super().communicate(input=input, timeout=timeout)
            def track_grace(*args, **kwargs):
                proc = KiDuringGracePopen(*args, **kwargs)
                children.append(proc)
                return proc
            with warnings.catch_warnings(record=True) as caught:
                warnings.simplefilter("always")
                with patch("context.subprocess.Popen", side_effect=track_grace):
                    try:
                        with self.assertRaises(KeyboardInterrupt):
                            checkout.supervised([sys.executable, "-IB", "-c", stubborn_grace],
                                                env={}, timeout=0.3)
                    finally:
                        for proc in children:
                            if proc.poll() is None:
                                proc.kill()
                                proc.wait()
                self.assertEqual(children[0].returncode, -signal.SIGKILL)
                self.assertTrue(children[0].stdout.closed and children[0].stderr.closed)
                children.clear()
                gc.collect()
            self.assertEqual([w for w in caught if issubclass(w.category, ResourceWarning)], [])

            # KeyboardInterrupt during forced child.wait() after child.kill() must still reap the child.
            children = []
            wait_ready = api / "wait-ki-ready"
            stubborn_wait = (
                "import pathlib, signal, time\n"
                "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
                "signal.signal(signal.SIGINT, signal.SIG_IGN)\n"
                "pathlib.Path('wait-ki-ready').touch()\n"
                "time.sleep(30)\n"
            )
            class KiDuringWaitPopen(orig_popen):
                def __init__(self, *args, **kwargs):
                    super().__init__(*args, **kwargs)
                    self._wait_calls = 0
                def communicate(self, input=None, timeout=None):
                    deadline = time.monotonic() + 5.0
                    while not wait_ready.is_file() and time.monotonic() < deadline:
                        time.sleep(0.02)
                    self._sigint_wait_secs = 0
                    raise KeyboardInterrupt("initial sigint")
                def wait(self, timeout=None):
                    self._wait_calls += 1
                    if self._wait_calls == 1:
                        raise KeyboardInterrupt("sigint during forced wait")
                    return super().wait(timeout=timeout)
            def track_wait(*args, **kwargs):
                proc = KiDuringWaitPopen(*args, **kwargs)
                children.append(proc)
                return proc
            with warnings.catch_warnings(record=True) as caught:
                warnings.simplefilter("always")
                with patch("context.subprocess.Popen", side_effect=track_wait):
                    try:
                        with self.assertRaises(KeyboardInterrupt):
                            checkout.supervised([sys.executable, "-IB", "-c", stubborn_wait],
                                                env={}, timeout=5)
                    finally:
                        for proc in children:
                            if proc.poll() is None:
                                proc.kill()
                                proc.wait()
                self.assertEqual(children[0].returncode, -signal.SIGKILL)
                self.assertGreaterEqual(children[0]._wait_calls, 2)
                self.assertTrue(children[0].stdout.closed and children[0].stderr.closed)
                children.clear()
                gc.collect()
            self.assertEqual([w for w in caught if issubclass(w.category, ResourceWarning)], [])

    def test_first_real_signal_during_forced_reap_supersedes_timeout(self):
        from test_integration_runner import write_script

        with TemporaryDirectory() as directory:
            api = Path(directory) / "api"
            api.mkdir()
            checkout = Checkout(api.parent / ".agents/skills/verify")
            ready = api / "forced-reap-ready"
            launcher = write_script(api / "launcher", """
import pathlib, signal, sys, time
signal.signal(signal.SIGTERM, lambda *_: print('cleanup diagnostic', file=sys.stderr, flush=True))
print('initial diagnostic', file=sys.stderr, flush=True)
pathlib.Path('forced-reap-ready').touch()
time.sleep(30)
""")
            runner = ListOrRun(checkout, "suite", "checks", launcher)
            real_popen = subprocess.Popen
            for first, second, expected in ((signal.SIGINT, signal.SIGTERM, KeyboardInterrupt),
                                             (signal.SIGTERM, signal.SIGINT, FixtureTerminated)):
                with self.subTest(first=first):
                    ready.unlink(missing_ok=True)
                    children, communications, waits = [], [], []

                    class SignalDuringKill(real_popen):
                        def __init__(self, *args, **kwargs):
                            super().__init__(*args, **kwargs)
                            children.append(self)

                        def communicate(self, input=None, timeout=None):
                            communications.append(timeout)
                            deadline = time.monotonic() + 5
                            while not ready.is_file():
                                if time.monotonic() >= deadline:
                                    raise RuntimeError("synthetic launcher never became ready")
                                time.sleep(0.02)
                            return super().communicate(input=input, timeout=0.4)

                        def kill(self):
                            super().kill()
                            os.kill(os.getpid(), first)
                            os.kill(os.getpid(), second)

                        def wait(self, timeout=None):
                            if self.returncode is None:
                                waits.append(timeout)
                            return super().wait(timeout=timeout)

                    handlers = {signum: signal.getsignal(signum) for signum in (first, second)}
                    diagnostics = io.StringIO()
                    started = time.monotonic()
                    try:
                        with patch("context.subprocess.Popen", SignalDuringKill), contextlib.redirect_stderr(diagnostics):
                            with self.assertRaises(expected) as result:
                                runner.capture("run", env={"PATH": os.environ["PATH"]}, label="fixture")
                    finally:
                        for child in children:
                            if child.poll() is None:
                                real_popen.kill(child)
                                child.wait(timeout=3)
                    child, = children
                    self.assertEqual(communications, [900, 90])
                    self.assertEqual(len(waits), 1)
                    self.assertGreater(waits[0], 0)
                    self.assertLessEqual(waits[0], 5)
                    self.assertLess(time.monotonic() - started, 5)
                    self.assertEqual(child.returncode, -signal.SIGKILL)
                    self.assertTrue(child.stdout.closed and child.stderr.closed)
                    with self.assertRaises(ProcessLookupError):
                        os.kill(child.pid, 0)
                    self.assertEqual({signum: signal.getsignal(signum) for signum in handlers}, handlers)
                    self.assertEqual(result.exception.stderr, b"initial diagnostic\ncleanup diagnostic\n")
                    self.assertEqual(diagnostics.getvalue(), "initial diagnostic\ncleanup diagnostic\n")
                    self.assertIsInstance(result.exception.__cause__, subprocess.TimeoutExpired)
                    if first == signal.SIGTERM:
                        self.assertEqual(result.exception.code, 143)

    def test_unexpected_base_exception_kills_and_reaps_child_and_preserves_raw_bytes(self):
        with TemporaryDirectory() as directory:
            api = Path(directory) / "api"
            api.mkdir()
            checkout = Checkout(api.parent / ".agents/skills/verify")
            raw_out = b'{"ok":true,"sep":"\xe2\x80\xa8"}\r\n\xff\x00'
            raw_err = b'diag \xfe\r\n'
            raw_prog = (
                "import sys\n"
                f"sys.stdout.buffer.write({raw_out!r})\n"
                f"sys.stderr.buffer.write({raw_err!r})\n"
                "sys.exit(7)\n"
            )
            res = checkout.supervised([sys.executable, "-IB", "-c", raw_prog], env={}, timeout=5)
            self.assertEqual(res.stdout, raw_out)
            self.assertEqual(res.stderr, raw_err)
            self.assertEqual(res.returncode, 7)

            orig_popen = subprocess.Popen
            children = []
            class AbortPopen(orig_popen):
                def communicate(self, input=None, timeout=None):
                    raise SystemExit(99)
            def track(*args, **kwargs):
                proc = AbortPopen(*args, **kwargs)
                children.append(proc)
                return proc
            started = time.monotonic()
            with warnings.catch_warnings(record=True) as caught:
                warnings.simplefilter("always")
                with patch("context.subprocess.Popen", side_effect=track):
                    try:
                        with self.assertRaises(SystemExit):
                            checkout.supervised([sys.executable, "-IB", "-c", "import time; time.sleep(30)"], env={}, timeout=10)
                    finally:
                        for proc in children:
                            if proc.poll() is None:
                                proc.kill()
                                proc.wait()
                self.assertLess(time.monotonic() - started, 5.0)
                self.assertEqual(children[0].returncode, -signal.SIGKILL)
                self.assertTrue(children[0].stdout.closed and children[0].stderr.closed)
                children.clear()
                gc.collect()
            self.assertEqual([w for w in caught if issubclass(w.category, ResourceWarning)], [])

    def test_parent_signal_cleans_real_launcher_with_fake_backend(self):
        from test_integration_runner import IntegrationRunnerContractTests

        fixture = IntegrationRunnerContractTests()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        skill = Path(__file__).resolve().parents[1]
        state = fixture.state_dir
        api = fixture.work_dir
        for first, second in ((signal.SIGTERM, signal.SIGINT), (signal.SIGINT, signal.SIGTERM)):
            with self.subTest(first=first):
                (state / "cargo-running.txt").unlink(missing_ok=True)
                (state / "cargo-terminated.txt").unlink(missing_ok=True)
                (state / "cargo-config.json").write_text('{"sleep_seconds": 30}')
                env = dict(fixture.base_env(), PYTHONPATH=str(skill / "lib"), CARGO=str(fixture.cargo))
                script = (
                    "from context import Checkout\n"
                    "from nextest_evidence import ListOrRun\n"
                    "from pathlib import Path\n"
                    "import os, sys\n"
                    "checkout = Checkout(Path(sys.argv[1]))\n"
                    "ListOrRun(checkout, 'fixture', 'test', Path(sys.argv[2])).capture("
                    "'run', env=os.environ, label='fixture')\n"
                )
                parent = subprocess.Popen(
                    [sys.executable, "-B", "-c", script, str(api.parent / ".agents/skills/verify"),
                     str(fixture.runner)], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                    start_new_session=True,
                )
                try:
                    marker = state / "cargo-running.txt"
                    deadline = time.monotonic() + 8
                    while not marker.is_file():
                        self.assertIsNone(parent.poll(), "caller quit before readiness")
                        self.assertLess(time.monotonic(), deadline)
                        time.sleep(0.02)
                    pid = int(marker.read_text())
                    parent.send_signal(first)
                    time.sleep(0.04)
                    if parent.poll() is None:
                        parent.send_signal(second)
                    out, err = parent.communicate(timeout=8)
                    if first == signal.SIGTERM:
                        self.assertEqual(parent.returncode, 143, err)
                    else:
                        self.assertIn(parent.returncode, (-signal.SIGINT, 130), err)
                    self.assertEqual(out, b"")
                    self.assertTrue((state / "cargo-terminated.txt").is_file())
                    with self.assertRaises(ProcessLookupError):
                        os.kill(pid, 0)
                    self.assertEqual(json.loads((state / "containers.json").read_text()), {})
                    self.assertEqual(list(fixture.tmp_root.iterdir()), [])
                finally:
                    if parent.poll() is None:
                        parent.kill()
                        parent.wait(timeout=3)
                    parent.stdout.close()
                    parent.stderr.close()

    def test_open_stream_after_exit_zero_never_credits_partial_receipt_end_to_end(self):
        skill_root = Path(__file__).resolve().parents[1]
        bundled = skill_root / "integration-runner"
        with TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            checkout_root = base / "candidate"
            api_dir = checkout_root / "api"
            skill_dir = checkout_root / ".agents/skills/verify"
            tmp_dir = base / "tmp"
            bin_dir = base / "bin"
            for p in (api_dir, skill_dir, tmp_dir, bin_dir):
                p.mkdir(parents=True)
            installed = bin_dir / "cma-integration-runner"
            shutil.copy2(bundled, installed)
            installed.chmod(0o755)
            containers = base / "containers.json"
            gc_pid_file = base / "gc.pid"

            fake_docker = bin_dir / "fake-docker"
            fake_docker.write_text(
                f"#!{sys.executable}\n"
                "import json, pathlib, sys\n"
                f"cfile = pathlib.Path({str(containers)!r})\n"
                "data = json.loads(cfile.read_text()) if cfile.is_file() else {}\n"
                "args = sys.argv[1:]\n"
                "if args[:2] == ['image', 'inspect']:\n"
                "    sys.exit(0)\n"
                "if args[0] == 'run':\n"
                "    name = args[args.index('--name') + 1]\n"
                "    _, label = args[args.index('--label') + 1].split('=', 1)\n"
                "    data[name] = label\n"
                "    cfile.write_text(json.dumps(data))\n"
                "    print('cid'); sys.exit(0)\n"
                "if args[0] == 'exec':\n"
                "    sys.exit(0)\n"
                "if args[0] == 'port':\n"
                "    print('127.0.0.1:43211'); sys.exit(0)\n"
                "if args[:2] == ['container', 'ls']:\n"
                "    for name in data: print(name)\n"
                "    sys.exit(0)\n"
                "if args[0] == 'inspect':\n"
                "    print(data[args[-1]]); sys.exit(0)\n"
                "if args[0] == 'rm':\n"
                "    data.pop(args[-1], None)\n"
                "    cfile.write_text(json.dumps(data))\n"
                "    sys.exit(0)\n"
                "sys.exit(1)\n",
                encoding="utf-8",
            )
            fake_docker.chmod(0o755)

            gc_code = (
                "import os, pathlib, time; "
                f"p = pathlib.Path({str(gc_pid_file)!r}); "
                "tmp = p.with_suffix('.tmp'); tmp.write_text(str(os.getpid()), encoding='utf-8'); tmp.replace(p); "
                "time.sleep(30)"
            )
            fake_cargo = bin_dir / "fake-cargo"
            fake_cargo.write_text(
                f"#!{sys.executable}\n"
                "import json, subprocess, sys\n"
                "args = sys.argv[1:]\n"
                "cases = {'ordinary': {'kind': 'test', 'ignored': False}, 'fixture': {'kind': 'test', 'ignored': True}}\n"
                "binary = {'crate': 'checks', 'test_binary': 'api', 'kind': 'test'}\n"
                "if args[:2] == ['nextest', 'list']:\n"
                "    print(json.dumps({'test-count': 2, 'rust-suites': {'checks::api': {\n"
                "        'binary-id': 'checks::api', 'binary-name': 'api', 'package-name': 'checks',\n"
                "        'kind': 'test', 'status': 'listed', 'testcases': cases}}}))\n"
                "elif args[:2] == ['nextest', 'run']:\n"
                "    rows = [\n"
                "        {'type': 'suite', 'event': 'started', 'test_count': 2, 'nextest': binary},\n"
                "        {'type': 'test', 'event': 'started', 'name': 'checks::api$ordinary'},\n"
                "        {'type': 'test', 'event': 'ok', 'name': 'checks::api$ordinary', 'exec_time': 0.01},\n"
                "        {'type': 'test', 'event': 'started', 'name': 'checks::api$fixture'},\n"
                "        {'type': 'test', 'event': 'ok', 'name': 'checks::api$fixture', 'exec_time': 0.02},\n"
                "        {'type': 'suite', 'event': 'ok', 'passed': 2, 'failed': 0, 'ignored': 1,\n"
                "         'measured': 0, 'filtered_out': 0, 'exec_time': 0.03, 'nextest': binary},\n"
                "    ]\n"
                "    print('\\n'.join(map(json.dumps, rows)), flush=True)\n"
                f"    subprocess.Popen([sys.executable, '-IB', '-c', {gc_code!r}], start_new_session=True)\n"
                "    sys.exit(0)\n",
                encoding="utf-8",
            )
            fake_cargo.chmod(0o755)

            checkout = Checkout(skill_dir)
            env = {
                "PATH": f"{bin_dir}:{Path(sys.executable).parent}:/usr/bin:/bin",
                "CARGO": str(fake_cargo),
                "CARGO_TARGET_DIR": str(base / "target"),
                "RUST_MIN_STACK": "33554432",
                "TMPDIR": str(tmp_dir),
                "CMA_INTEGRATION_TEST_RUNNER": str(installed),
                "CMA_INTEGRATION_MONGO_BACKEND": "docker",
                "CMA_INTEGRATION_DOCKER": str(fake_docker),
            }
            try:
                err_text = io.StringIO()
                with patch.dict(os.environ, env, clear=True), contextlib.redirect_stderr(err_text):
                    launcher = integration_suites.launcher(checkout)
                    with self.assertRaises(Refusal) as result:
                        ListOrRun(checkout, "checks", "api", launcher=launcher).run_integration(
                            IntegrationReceipts.cases, env=checkout.environment()
                        )
                self.assertEqual(result.exception.code, "BOUNDARY-FAILED")
                self.assertIn("Child output forwarding was incomplete", err_text.getvalue())
                self.assertEqual(json.loads(containers.read_text(encoding="utf-8")), {})
                self.assertEqual(list(tmp_dir.iterdir()), [])
            finally:
                if gc_pid_file.is_file():
                    try:
                        os.kill(int(gc_pid_file.read_text(encoding="utf-8").strip()), signal.SIGKILL)
                    except (ProcessLookupError, ValueError):
                        pass


class IntegrationReceipts(unittest.TestCase):
    binary = {"crate": "checks", "test_binary": "api", "kind": "test"}
    cases = {"ordinary": {"kind": "test", "ignored": False}, "fixture": {"kind": "test", "ignored": True}}

    def runner(self, names, *, count=None, cases=None, test_count=None):
        cases = self.cases if cases is None else cases
        inventory = {"test-count": len(cases), "rust-suites": {"checks::api": {
            "binary-id": "checks::api", "binary-name": "api", "package-name": "checks", "kind": "test",
            "status": "listed", "testcases": cases}}}
        test_count = len(names) if test_count is None else test_count
        rows = []
        for name, status in names:
            rows.extend([
                {"type": "suite", "event": "started", "test_count": test_count, "nextest": self.binary},
                {"type": "test", "event": "started", "name": f"checks::api${name}"},
            ])
            if status == "ok":
                rows.append({"type": "test", "event": status, "name": f"checks::api${name}", "exec_time": 0.01})
            rows.append({"type": "suite", "event": "ok", "passed": int(status == "ok"), "failed": 0,
                         "ignored": 1 if count is None else count, "measured": 0, "filtered_out": 0,
                         "exec_time": 0.01, "nextest": self.binary})
        contents = [json.dumps(inventory), "\n".join(map(json.dumps, rows))]
        checkout = SimpleNamespace(supervised=Mock(side_effect=[
            subprocess.CompletedProcess([], 0, stdout=content.encode(), stderr=b"") for content in contents
        ]))
        return ListOrRun(checkout, "checks", "api", Path("/fixture-runner"))

    def test_annotated_ignored_case_needs_its_own_passing_event(self):
        runner = self.runner([("fixture", "ok"), ("ordinary", "ok")])
        env = {
            "CARGO": "pinned-cargo",
            "PATH": "/pinned",
            "AMBIENT_FIXTURE_ENDPOINT": "synthetic",
            "CHRONO_TEST_MONGODB_URI": "mongodb://ambient:secret@staging.invalid:27017/admin",
            "CMA_AUTHENTICATED_TEST_MONGODB_URI": "mongodb://ambient:secret@staging.invalid:27017/admin",
            "DOCKER_HOST": "tcp://staging.invalid:2375",
            "DOCKER_CONFIG": "/ambient/.docker",
            "HOME": "/ambient/home",
            "CMA_INTEGRATION_TEST_RUNNER": "/fixture-runner",
            "CMA_INTEGRATION_MONGO_BACKEND": "mongod",
            "CMA_INTEGRATION_BROWSER": "/opt/test/chromium",
            "CMA_INTEGRATION_BUILD_BINS": "sample:sample:test-support",
        }
        self.assertEqual(runner.run_integration(self.cases, env=env),
                         {"tests": ["fixture", "ordinary"], "ignored_tests_run": ["fixture"]})
        listing, execution = runner.checkout.supervised.call_args_list
        self.assertEqual(listing.args[0][:4], [Path("/fixture-runner"), "pinned-cargo", "nextest", "list"])
        self.assertEqual(execution.args[0][-4:], ["--run-ignored", "all", "--test-threads", "1"])
        self.assertEqual(listing.kwargs["timeout"], 3600)
        self.assertEqual(execution.kwargs["timeout"], 900)
        passed_env = execution.kwargs["env"]
        for stripped in ("AMBIENT_FIXTURE_ENDPOINT", "CHRONO_TEST_MONGODB_URI",
                         "CMA_AUTHENTICATED_TEST_MONGODB_URI", "DOCKER_HOST",
                         "DOCKER_CONFIG", "HOME", "CMA_INTEGRATION_TEST_RUNNER"):
            self.assertNotIn(stripped, passed_env)
        self.assertEqual(passed_env["CMA_INTEGRATION_MONGO_BACKEND"], "mongod")
        self.assertEqual(passed_env["CMA_INTEGRATION_BROWSER"], "/opt/test/chromium")
        self.assertEqual(passed_env["CMA_INTEGRATION_BUILD_BINS"], "sample:sample:test-support")

    def test_standalone_installed_launcher_runs_through_skill_contract(self):
        skill_root = Path(__file__).resolve().parents[1]
        bundled = skill_root / "integration-runner"
        self.assertTrue(bundled.is_file() and os.access(bundled, os.X_OK))
        with TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            checkout_root = base / "candidate"
            api_dir = checkout_root / "api"
            skill_dir = checkout_root / ".agents/skills/verify"
            api_dir.mkdir(parents=True)
            skill_dir.mkdir(parents=True)
            target_dir = base / "target"
            bin_dir = base / "bin"
            bin_dir.mkdir()
            installed = bin_dir / "cma-integration-runner"
            shutil.copy2(bundled, installed)
            installed.chmod(0o755)
            record = base / "cargo-record.jsonl"

            fake_docker = bin_dir / "fake-docker"
            fake_docker.write_text(
                f"#!{sys.executable}\n"
                "import sys\n"
                "args = sys.argv[1:]\n"
                "if args[:2] == ['image', 'inspect']:\n"
                "    sys.exit(0)\n"
                "if args[0] == 'run':\n"
                "    print('cid')\n"
                "    sys.exit(0)\n"
                "if args[0] == 'exec':\n"
                "    sys.exit(0)\n"
                "if args[0] == 'port':\n"
                "    print('127.0.0.1:43210')\n"
                "    sys.exit(0)\n"
                "if args[:2] == ['container', 'ls']:\n"
                "    print(args[args.index('--filter') + 1].removeprefix('name='))\n"
                "    sys.exit(0)\n"
                "if args[0] == 'inspect':\n"
                "    print(args[-1].removeprefix('cma-it-mongo-'))\n"
                "    sys.exit(0)\n"
                "if args[0] == 'rm':\n"
                "    sys.exit(0)\n"
                "sys.exit(1)\n",
                encoding="utf-8",
            )
            fake_docker.chmod(0o755)

            fake_cargo = bin_dir / "fake-cargo"
            fake_cargo.write_text(
                f"#!{sys.executable}\n"
                "import json, os, sys\n"
                "from urllib.parse import urlsplit\n"
                f"log = {str(record)!r}\n"
                "args = sys.argv[1:]\n"
                "env = dict(os.environ)\n"
                "for key in ('CHRONO_TEST_MONGODB_URI', 'CHRONO_TEST_MONGODB_FAILPOINT_URI', 'CMA_AUTHENTICATED_TEST_MONGODB_URI'):\n"
                "    if key in env:\n"
                "        password = urlsplit(env[key]).password\n"
                "        if password: env[key] = env[key].replace(password, 'redacted')\n"
                "with open(log, 'a', encoding='utf-8') as out:\n"
                "    out.write(json.dumps({'args': args, 'env': env}) + '\\n')\n"
                "cases = {'ordinary': {'kind': 'test', 'ignored': False}, 'fixture': {'kind': 'test', 'ignored': True}}\n"
                "binary = {'crate': 'checks', 'test_binary': 'api', 'kind': 'test'}\n"
                "if args[:2] == ['nextest', 'list']:\n"
                "    print(json.dumps({'test-count': 2, 'rust-suites': {'checks::api': {\n"
                "        'binary-id': 'checks::api', 'binary-name': 'api', 'package-name': 'checks',\n"
                "        'kind': 'test', 'status': 'listed', 'testcases': cases}}}))\n"
                "elif args[:2] == ['nextest', 'run']:\n"
                "    rows = [\n"
                "        {'type': 'suite', 'event': 'started', 'test_count': 2, 'nextest': binary},\n"
                "        {'type': 'test', 'event': 'started', 'name': 'checks::api$ordinary'},\n"
                "        {'type': 'test', 'event': 'ok', 'name': 'checks::api$ordinary', 'exec_time': 0.01},\n"
                "        {'type': 'test', 'event': 'started', 'name': 'checks::api$fixture'},\n"
                "        {'type': 'test', 'event': 'ok', 'name': 'checks::api$fixture', 'exec_time': 0.02},\n"
                "        {'type': 'suite', 'event': 'ok', 'passed': 2, 'failed': 0, 'ignored': 1,\n"
                "         'measured': 0, 'filtered_out': 0, 'exec_time': 0.03, 'nextest': binary},\n"
                "    ]\n"
                "    print('\\n'.join(map(json.dumps, rows)))\n",
                encoding="utf-8",
            )
            fake_cargo.chmod(0o755)

            checkout = Checkout(skill_dir)
            env = {
                "PATH": f"{bin_dir}:{Path(sys.executable).parent}:/usr/bin:/bin",
                "CARGO": str(fake_cargo),
                "CARGO_TARGET_DIR": str(target_dir),
                "RUST_MIN_STACK": "33554432",
                "HOME": "/ambient/home",
                "CHRONO_TEST_MONGODB_URI": "mongodb://ambient:secret@staging.invalid:27017/admin",
                "CMA_INTEGRATION_TEST_RUNNER": str(installed),
                "CMA_INTEGRATION_MONGO_BACKEND": "docker",
                "CMA_INTEGRATION_DOCKER": str(fake_docker),
            }
            with patch.dict(os.environ, env, clear=True):
                launcher = integration_suites.launcher(checkout)
                self.assertEqual(launcher, installed.resolve())
                receipt = ListOrRun(checkout, "checks", "api", launcher=launcher).run_integration(
                    self.cases, env=checkout.environment()
                )
            self.assertEqual(receipt, {"tests": ["fixture", "ordinary"], "ignored_tests_run": ["fixture"]})
            entries = [json.loads(line) for line in record.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(len(entries), 2)
            run_env = entries[1]["env"]
            self.assertNotEqual(run_env["HOME"], "/ambient/home")
            self.assertTrue(run_env["CHRONO_TEST_MONGODB_URI"].startswith("mongodb://cma-fixture:"))
            self.assertIn("@127.0.0.1:43210/admin?directConnection=true", run_env["CHRONO_TEST_MONGODB_URI"])
            self.assertEqual(run_env["CHRONO_TEST_MONGODB_URI"], run_env["CMA_AUTHENTICATED_TEST_MONGODB_URI"])
            self.assertEqual(run_env["CHRONO_TEST_MONGODB_URI"], run_env["CHRONO_TEST_MONGODB_FAILPOINT_URI"])
            self.assertFalse(Path(run_env["HOME"]).exists())

    def test_all_ignored_test_can_finish_in_the_next_suite_segment(self):
        start = {"type": "suite", "event": "started", "test_count": 1, "nextest": self.binary}
        done = {"type": "suite", "event": "ok", "failed": 0, "ignored": 1, "measured": 0,
                "filtered_out": 0, "exec_time": 0, "nextest": self.binary}
        test = {"type": "test", "event": "started", "name": "checks::api$fixture"}
        passed = dict(test, event="ok", exec_time=0.01)
        rows = [start, test, dict(done, passed=0), start, passed,
                dict(done, passed=1, filtered_out=2**64 - 1)]

        def read(records, **options):
            return _run_receipt("\n".join(map(json.dumps, records)), "checks", "api", **options)

        self.assertEqual(read(rows, run_ignored=1), ({"fixture"}, set()))
        unrelated = dict(test, name="checks::api$other")
        for records in ([start, unrelated, *rows[2:]], rows[:-1] + [dict(done, passed=0)],
                        rows[:-1] + [passed, rows[-1]]):
            with self.subTest(records=records), self.assertRaises(Refusal) as result:
                read(records, run_ignored=1)
            self.assertEqual(result.exception.code, "BOUNDARY-RECEIPT")
        with self.assertRaises(Refusal):
            read(rows)

    def test_serial_run_cannot_start_another_test_with_a_result_pending(self):
        start = {"type": "suite", "event": "started", "test_count": 2, "nextest": self.binary}
        done = {"type": "suite", "event": "ok", "failed": 0, "ignored": 2, "measured": 0,
                "filtered_out": 0, "exec_time": 0, "nextest": self.binary}
        first = {"type": "test", "event": "started", "name": "checks::api$first"}
        second = dict(first, name="checks::api$second")
        first_pass = dict(first, event="ok", exec_time=0.01)
        second_pass = dict(second, event="ok", exec_time=0.01)
        zero = dict(done, passed=0)
        one = dict(done, passed=1)
        two = dict(done, passed=2)
        valid = [start, first, zero, start, first_pass, second, second_pass, two]

        def read(records):
            return _run_receipt("\n".join(map(json.dumps, records)), "checks", "api", run_ignored=2)

        self.assertEqual(read(valid), ({"first", "second"}, set()))
        for label, records in (
            ("intervening segment", [start, first, zero, start, second, second_pass, one, start, first_pass, one]),
            ("intervening test", [start, first, zero, start, second, second_pass, first_pass, two]),
            ("two pending starts", [start, first, second, zero, start, first_pass, second_pass, two]),
        ):
            with self.subTest(label=label):
                with self.assertRaises(Refusal) as result:
                    read(records)
                self.assertEqual(result.exception.code, "BOUNDARY-RECEIPT")

    def test_zero_missing_skipped_or_unlisted_passes_are_refused(self):
        for names in ([], [("ordinary", "ok")], [("ordinary", "ok"), ("fixture", "ignored")],
                      [("ordinary", "ok"), ("different", "ok")]):
            with self.subTest(names=names), self.assertRaises(Refusal) as result:
                self.runner(names).run_integration(self.cases, env={})
            self.assertEqual(result.exception.code, "BOUNDARY-RECEIPT")

    def test_an_excluded_ignored_benchmark_counts_only_in_suite_totals(self):
        cases = {"fixture": {"kind": "test", "ignored": True},
                 "speed": {"kind": "bench", "ignored": True}}
        for count, ignored in ((2, 2), (1, 2), (2, 1)):
            with self.subTest(count=count, ignored=ignored):
                runner = self.runner([("fixture", "ok")], count=ignored, cases=cases, test_count=count)

                if (count, ignored) == (2, 2):
                    self.assertEqual(runner.run_integration({}, env={}),
                                     {"tests": ["fixture"], "ignored_tests_run": ["fixture"]})
                    self.assertEqual(runner.checkout.supervised.call_args.args[0][-2:],
                                     ["-E", "not (test(=speed))"])
                else:
                    with self.assertRaises(Refusal) as result:
                        runner.run_integration({}, env={})
                    self.assertEqual(result.exception.code, "BOUNDARY-RECEIPT")

    def test_nonempty_and_previous_name_checks_precede_execution(self):
        for cases, spelling in (({}, "nonempty"), ({"ordinary": self.cases["ordinary"]}, "missing \\['fixture'\\]"),
                                (dict.fromkeys(self.cases, self.cases["fixture"]), "newly ignored \\['ordinary'\\]")):
            runner = self.runner([], cases=cases)
            with self.subTest(cases=cases), self.assertRaisesRegex(Refusal, spelling) as result:
                runner.run_integration(self.cases, env={})
            self.assertEqual(result.exception.code, "BOUNDARY-MISSING")
            self.assertEqual(runner.checkout.supervised.call_count, 1)
