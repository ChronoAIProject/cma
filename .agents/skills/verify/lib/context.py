"""Repository paths and bounded tool invocation shared by the commands."""

from contextlib import contextmanager
from dataclasses import dataclass
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import threading
import time

from refusals import Refusal, require
from tool_pins import pin_id


class Workspace(dict):
    """Cargo members keyed by name, with the metadata from the same resolution."""

    def __init__(self, packages, metadata):
        super().__init__(packages)
        self.metadata = metadata


class FixtureTerminated(SystemExit):
    """A SIGTERM received by the caller while running a fixture launcher."""

    def __init__(self):
        super().__init__(128 + signal.SIGTERM)
        self.stderr = None


def _force_reap(child):
    deadline = time.monotonic() + 5.0
    interrupted = None
    killed = child.returncode is not None
    while child.returncode is None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        try:
            if not killed:
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    pass
                child.kill()
                killed = True
            child.wait(timeout=remaining)
        except KeyboardInterrupt as error:
            interrupted = error
        except subprocess.TimeoutExpired:
            break
    if interrupted is not None:
        raise interrupted
    if child.returncode is None:
        raise OSError("Could not reap the fixture launcher within 5 seconds of forced termination.")


def _fixture_command(argv, timeout, grace, settings):
    # Give the launcher its own group so it receives a single cooperative TERM
    # for either terminal interrupt, independent of the caller's foreground group.
    pending = None
    defer_interrupts = True

    def interrupt(signum, _frame):
        nonlocal pending
        first = pending is None
        if first:
            pending = FixtureTerminated() if signum == signal.SIGTERM else KeyboardInterrupt()
        if not defer_interrupts and first:
            raise pending

    handlers = {}
    try:
        if threading.current_thread() is threading.main_thread():
            for signum in (signal.SIGTERM, signal.SIGINT):
                handlers[signum] = signal.signal(signum, interrupt)
        child = subprocess.Popen(argv, start_new_session=True, **settings)
        completed = False
        try:
            try:
                defer_interrupts = False
                if pending is not None:
                    raise pending
                out, err = child.communicate(timeout=timeout)
            except (subprocess.TimeoutExpired, KeyboardInterrupt, FixtureTerminated) as error:
                # After TERM, give cleanup the full bounded grace. A second
                # signal must not kill the launcher while it owns fixtures.
                defer_interrupts = True
                child.terminate()
                try:
                    out, err = child.communicate(timeout=grace)
                except subprocess.TimeoutExpired as shutdown:
                    out, err = shutdown.output, shutdown.stderr
                if isinstance(error, subprocess.TimeoutExpired):
                    # communicate retries report cumulative output (bytes on
                    # TimeoutExpired). Keep any earlier output if absent.
                    if out is not None:
                        error.output = out
                    if err is not None:
                        error.stderr = err
                else:
                    error.stderr = err
                raise
            completed = True
            return subprocess.CompletedProcess(argv, child.returncode, out, err)
        finally:
            defer_interrupts = True
            try:
                _force_reap(child)
            finally:
                # Popen.__exit__ waits without a timeout. Call it only after
                # the child is reaped, and close the pipes ourselves otherwise.
                if child.returncode is not None:
                    child.__exit__(*sys.exc_info())
                else:
                    for stream in (child.stdout, child.stderr):
                        if stream is not None:
                            stream.close()
            if pending is not None:
                if completed:
                    pending.stderr = err
                    raise pending
                error = sys.exc_info()[1]
                if pending is not error:
                    # A first signal can arrive after the cooperative grace,
                    # while the launcher is being forcibly reaped.
                    pending.stderr = getattr(error, "stderr", None)
                    raise pending from error
    finally:
        for signum, previous in handlers.items():
            signal.signal(signum, previous)


@dataclass(frozen=True)
class Checkout:
    skill: Path

    @property
    def root(self):
        return self.skill.parents[2]

    @property
    def api(self):
        return self.root / "api"

    @property
    def tools(self):
        return self.api / "target" / "openchrono" / "tools"

    def environment(self, installed=None):
        env = os.environ.copy()
        env["RUST_MIN_STACK"] = "33554432"
        if installed is None:
            ready = self.tools / "setup-complete"
            installed = ready.is_file() and ready.read_text().strip() == pin_id()
        if installed:
            env.update(CARGO_HOME=str(self.tools / "cargo"), RUSTUP_HOME=str(self.tools / "rustup"),
                       VERUS=str(self.tools / "verus/verus"), VERUS_Z3_PATH=str(self.tools / "verus/z3"),
                       JAVA=str(self.tools / "bin/java"), TLA2TOOLS=str(self.tools / "downloads/tla2tools.jar"))
            env["PATH"] = os.pathsep.join((str(self.tools / "bin"), env.get("PATH", "")))
            env.pop("RUSTUP_TOOLCHAIN", None)
        env.setdefault("CARGO_TARGET_DIR", str(self.api / "target" / "openchrono" / "build"))
        return env

    @contextmanager
    def activated(self, installed=None):
        old_env = os.environ.copy()
        old_dir = Path.cwd()
        active = self.environment(installed=installed)
        os.environ.clear()
        os.environ.update(active)
        os.chdir(self.api)
        try:
            yield
        finally:
            os.chdir(old_dir)
            os.environ.clear()
            os.environ.update(old_env)

    def command(self, argv, *, cwd=None, env=None, capture=False, timeout=120, check=True, stderr=None,
                text=True, terminate_grace=None):
        settings = dict(cwd=cwd or self.api, text=text,
                        stdout=subprocess.PIPE if capture else sys.stderr, stderr=stderr)
        if terminate_grace is None:
            return subprocess.run(argv, env=env or self.environment(), check=check, timeout=timeout, **settings)

        settings["env"] = self.environment() if env is None else env
        result = _fixture_command(argv, timeout, terminate_grace, settings)
        if check:
            result.check_returncode()
        return result

    def supervised(self, argv, *, env, timeout):
        """Allow a fixture launcher to stop its services before forced termination."""
        return self.command(argv, env=env, timeout=timeout, terminate_grace=90,
                            capture=True, stderr=subprocess.PIPE, check=False, text=False)

    def cargo(self, *args, **kwargs):
        env = kwargs.get("env") or self.environment()
        return self.command([env.get("CARGO", "cargo"), *args], **kwargs)

    def git(self, *args, **kwargs):
        return self.command(["git", *args], cwd=self.root, capture=True, **kwargs)

    def revision(self, value):
        result = self.git("rev-parse", "--verify", "--end-of-options", value + "^{commit}", check=False)
        require(result.returncode == 0, "BASE-REVISION", f"Cannot resolve {value!r}")
        return result.stdout.strip()

    def tree(self, value):
        result = self.git("rev-parse", "--verify", "--end-of-options", value + "^{tree}", check=False)
        require(result.returncode == 0, "BASE-REVISION", f"Cannot resolve {value!r} to a tree")
        return result.stdout.strip()

    def metadata(self):
        result = self.cargo("metadata", "--locked", "--no-deps", "--format-version", "1", capture=True,
                            check=False)
        require(result.returncode == 0, "BUILD-FAILED", "Cargo could not load workspace metadata")
        data = json.loads(result.stdout)
        ids = set(data["workspace_members"])
        packages = {p["name"]: p for p in data["packages"] if p["id"] in ids}
        require({p["id"] for p in packages.values()} == ids and packages,
                "INPUT-FORMAT", "Incomplete or ambiguous Cargo workspace membership")
        for name, package in packages.items():
            manifest = Path(package["manifest_path"]).resolve()
            if not manifest.is_relative_to(self.api.resolve()):
                raise Refusal("INPUT-FORMAT", f"Package {name} is outside the API workspace")
        return Workspace(packages, data.get("metadata"))
