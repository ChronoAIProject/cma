"""Verify integration-runner arguments, outputs, isolation, failures and cleanup with fakes."""

import base64
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
from pathlib import Path
import select
import shutil
import signal
import stat
import subprocess
import sys
from tempfile import TemporaryDirectory
import threading
import time
import unittest
from unittest.mock import MagicMock, patch
from urllib.parse import urlsplit


BUNDLED_RUNNER = Path(__file__).resolve().parents[1] / "integration-runner"
PINNED_MONGO = (
    "mongo:8.0.13@sha256:"
    "cf340b1e5283843c63eb12999922f20c463ae31285f746d30f05dcc21cd1d47c"
)


def write_script(path: Path, body: str) -> Path:
    path.write_text(f"#!{sys.executable}\n{body}", encoding="utf-8")
    path.chmod(0o755)
    return path


def make_fake_docker(bin_dir: Path, state_dir: Path) -> Path:
    return write_script(
        bin_dir / "docker",
        f"""
import hashlib, json, os, pathlib, sys

state = pathlib.Path({str(state_dir)!r})
state.mkdir(parents=True, exist_ok=True)
log = state / "docker.jsonl"
cfg_path = state / "docker-config.json"
cfg = json.loads(cfg_path.read_text()) if cfg_path.is_file() else {{}}
args = sys.argv[1:]

password = os.environ.get("MONGO_INITDB_ROOT_PASSWORD", "")
key = os.environ.get("CMA_AUTHENTICATED_REPLICA_KEY", "")
record = {{
    "args": args,
    "docker_host": os.environ.get("DOCKER_HOST"),
    "home": os.environ.get("HOME"),
    "root_user": os.environ.get("MONGO_INITDB_ROOT_USERNAME"),
    "password_len": len(password),
    "key_len": len(key),
    "password_digest": hashlib.sha256(password.encode()).hexdigest(),
    "key_digest": hashlib.sha256(key.encode()).hexdigest(),
    "password_in_args": bool(password) and password in " ".join(args),
    "key_in_args": bool(key) and key in " ".join(args),
}}
with log.open("a", encoding="utf-8") as handle:
    handle.write(json.dumps(record) + "\\n")

containers_file = state / "containers.json"
containers = json.loads(containers_file.read_text()) if containers_file.is_file() else {{}}

def save_containers():
    containers_file.write_text(json.dumps(containers), encoding="utf-8")

if args[:2] == ["image", "inspect"]:
    if cfg.get("missing_image"):
        sys.stderr.write("Error: No such image\\n")
        sys.exit(1)
    sys.exit(0)

if args[0] == "run":
    name = args[args.index("--name") + 1]
    label_arg = args[args.index("--label") + 1]
    _, label_val = label_arg.split("=", 1)
    if cfg.get("run_fail_after_create"):
        containers[name] = {{"label": label_val}}
        save_containers()
        sys.stderr.write("simulated run failure after create\\n")
        sys.exit(125)
    if cfg.get("run_fail"):
        sys.stderr.write("simulated run failure\\n")
        sys.exit(125)
    containers[name] = {{"label": cfg.get("wrong_label", label_val)}}
    save_containers()
    print("fake-container-id")
    sys.exit(0)

if args[0] == "exec":
    count_file = state / "exec-count.txt"
    count = int(count_file.read_text()) if count_file.is_file() else 0
    count += 1
    count_file.write_text(str(count), encoding="utf-8")
    if cfg.get("always_unready"):
        sys.stderr.write("not primary yet\\n")
        sys.exit(1)
    if count <= cfg.get("unready_attempts", 0):
        sys.stderr.write("starting up\\n")
        sys.exit(1)
    sys.exit(0)

if args[0] == "port":
    print(cfg.get("port_output", "127.0.0.1:41234"))
    sys.exit(0)

if args[:2] == ["container", "ls"]:
    if cfg.get("list_fail"):
        sys.stderr.write("simulated container query failure\\n")
        sys.exit(1)
    prefix = args[args.index("--filter") + 1].removeprefix("name=")
    for name in containers:
        if prefix in name:
            print(name)
    sys.exit(0)

if args[0] == "inspect":
    name = args[-1]
    if name not in containers:
        sys.exit(1)
    print(containers[name]["label"])
    sys.exit(0)

if args[0] == "rm":
    name = args[-1]
    if cfg.get("rm_fail"):
        sys.stderr.write("simulated rm failure\\n")
        sys.exit(1)
    containers.pop(name, None)
    save_containers()
    sys.exit(0)

sys.stderr.write(f"unexpected docker args: {{args!r}}\\n")
sys.exit(2)
""",
    )


def make_fake_mongod(bin_dir: Path, state_dir: Path) -> Path:
    return write_script(
        bin_dir / "mongod",
        f"""
import json, os, pathlib, signal, stat, sys, time

state = pathlib.Path({str(state_dir)!r})
state.mkdir(parents=True, exist_ok=True)
cfg_path = state / "mongod-config.json"
cfg = json.loads(cfg_path.read_text()) if cfg_path.is_file() else {{}}
args = sys.argv[1:]

port = int(args[args.index("--port") + 1])
logpath = pathlib.Path(args[args.index("--logpath") + 1])
keyfile = pathlib.Path(args[args.index("--keyFile") + 1])
dbpath = pathlib.Path(args[args.index("--dbpath") + 1])
key_mode = stat.S_IMODE(keyfile.stat().st_mode)
key_text = keyfile.read_text(encoding="utf-8").strip()

(state / "mongod-invoked.json").write_text(json.dumps({{
    "pid": os.getpid(),
    "args": args,
    "port": port,
    "dbpath": str(dbpath),
    "key_mode": oct(key_mode),
    "key_len": len(key_text),
    "env": dict(os.environ),
}}), encoding="utf-8")

if cfg.get("crash_immediately"):
    logpath.write_text(f"startup failed with secret {{key_text}}\\n", encoding="utf-8")
    sys.exit(14)

if not cfg.get("never_listen"):
    logpath.write_text(
        json.dumps({{"msg": "Waiting for connections", "attr": {{"port": port}}}}) + "\\n",
        encoding="utf-8",
    )

def on_term(_signum, _frame):
    (state / "mongod-stopped.txt").write_text("stopped", encoding="utf-8")
    sys.exit(0)

signal.signal(signal.SIGTERM, on_term)
signal.signal(signal.SIGINT, on_term)
while True:
    time.sleep(0.05)
""",
    )


def make_fake_mongosh(bin_dir: Path, state_dir: Path) -> Path:
    return write_script(
        bin_dir / "mongosh",
        f"""
import json, os, pathlib, sys

state = pathlib.Path({str(state_dir)!r})
state.mkdir(parents=True, exist_ok=True)
cfg_path = state / "mongosh-config.json"
cfg = json.loads(cfg_path.read_text()) if cfg_path.is_file() else {{}}
args = sys.argv[1:]

log = state / "mongosh.jsonl"
with log.open("a", encoding="utf-8") as handle:
    handle.write(json.dumps({{
        "args": args,
        "rs": os.environ.get("CMA_FIXTURE_MONGO_RS"),
        "host": os.environ.get("CMA_FIXTURE_MONGO_HOST"),
        "user": os.environ.get("CMA_FIXTURE_MONGO_USER"),
        "password_present": bool(os.environ.get("CMA_FIXTURE_MONGO_PASSWORD")),
        "password_in_args": (os.environ.get("CMA_FIXTURE_MONGO_PASSWORD") or "x") in " ".join(args),
    }}) + "\\n")

if cfg.get("always_fail"):
    sys.stderr.write("mongosh simulated failure\\n")
    sys.exit(1)

count_file = state / "mongosh-count.txt"
count = int(count_file.read_text()) if count_file.is_file() else 0
count += 1
count_file.write_text(str(count), encoding="utf-8")
if count <= cfg.get("fail_attempts", 0):
    sys.stderr.write("waiting for primary\\n")
    sys.exit(1)
sys.exit(0)
""",
    )


def make_fake_cargo(bin_dir: Path, state_dir: Path) -> Path:
    return write_script(
        bin_dir / "cargo",
        f"""
import hashlib, json, os, pathlib, signal, sys, time
from urllib.parse import urlsplit

state = pathlib.Path({str(state_dir)!r})
state.mkdir(parents=True, exist_ok=True)
cfg_path = state / "cargo-config.json"
cfg = json.loads(cfg_path.read_text()) if cfg_path.is_file() else {{}}
args = sys.argv[1:]

logged_env = dict(os.environ)
passwords = {{}}
for name in ("CHRONO_TEST_MONGODB_URI", "CHRONO_TEST_MONGODB_FAILPOINT_URI",
             "CMA_AUTHENTICATED_TEST_MONGODB_URI"):
    if name in logged_env:
        password = urlsplit(logged_env[name]).password
        if password:
            passwords[name] = hashlib.sha256(password.encode()).hexdigest()
            logged_env[name] = logged_env[name].replace(password, "redacted")

with (state / "cargo.jsonl").open("a", encoding="utf-8") as handle:
    handle.write(json.dumps({{
        "pid": os.getpid(),
        "args": args,
        "cwd": os.getcwd(),
        "env": logged_env,
        "passwords": passwords,
    }}) + "\\n")

if args and args[0] == "pkgid":
    print(cfg.get("pkgid_output", "path+file:///workspace/" + args[2] + "#0.1.0"))
    sys.exit(cfg.get("pkgid_status", 0))

if args and args[0] == "build":
    sys.stdout.write("BUILDING HELPER NOISE ON STDOUT\\n")
    sys.stdout.flush()
    if cfg.get("build_fail"):
        print(json.dumps({{"reason": "compiler-message",
                          "message": {{"rendered": "synthetic Cargo compiler diagnostic\\n"}}}}))
        sys.stderr.write("cargo build error\\n")
        sys.exit(101)
    if not cfg.get("omit_built_bin"):
        bin_name = args[args.index("--bin") + 1]
        target_dir = pathlib.Path(os.environ["CARGO_TARGET_DIR"])
        out_bin = target_dir / "debug" / bin_name
        out_bin.parent.mkdir(parents=True, exist_ok=True)
        out_bin.write_text("#!/bin/sh\\nexit 0\\n", encoding="utf-8")
        out_bin.chmod(0o755)
        if "--message-format=json-render-diagnostics" in args:
            artifact = {{"reason": "compiler-artifact",
                        "target": {{"name": bin_name, "kind": ["bin"]}},
                        "executable": str(out_bin)}}
            if not cfg.get("omit_package_id"):
                package = args[args.index("-p") + 1]
                artifact["package_id"] = cfg.get("package_id", "path+file:///workspace/" + package + "#0.1.0")
            print(json.dumps(artifact))
    sys.exit(0)

if cfg.get("sleep_seconds"):
    def on_term(_signum, _frame):
        (state / "cargo-terminated.txt").write_text("terminated", encoding="utf-8")
        sys.exit(143)
    signal.signal(signal.SIGTERM, on_term)
    ready = state / "cargo-running.txt"
    temporary = ready.with_suffix(".tmp")
    temporary.write_text(str(os.getpid()), encoding="utf-8")
    temporary.replace(ready)
    time.sleep(cfg["sleep_seconds"])
    sys.exit(0)

if cfg.get("emit_secret"):
    uri = os.environ.get("CHRONO_TEST_MONGODB_URI", "")
    sys.stdout.write(json.dumps({{"leaked": uri}}) + "\\n")
    sys.stderr.write(f"stderr uri={{uri}}\\n")
    sys.stdout.flush()
    sys.stderr.flush()
    sys.exit(cfg.get("exit_code", 0))

if "raw_stdout_hex" in cfg:
    sys.stdout.buffer.write(bytes.fromhex(cfg["raw_stdout_hex"]))
    sys.stdout.buffer.flush()
elif "stdout" in cfg:
    sys.stdout.write(cfg["stdout"])
    sys.stdout.flush()

if "raw_stderr_hex" in cfg:
    sys.stderr.buffer.write(bytes.fromhex(cfg["raw_stderr_hex"]))
    sys.stderr.buffer.flush()
elif "stderr" in cfg:
    sys.stderr.write(cfg["stderr"])
    sys.stderr.flush()

sys.exit(cfg.get("exit_code", 0))
""",
    )


class IntegrationRunnerContractTests(unittest.TestCase):
    def setUp(self):
        self.temp = TemporaryDirectory(prefix="cma-ir-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.bin_dir = self.root / "bin"
        self.state_dir = self.root / "state"
        self.work_dir = self.root / "checkout/api"
        self.target_dir = self.root / "target"
        self.tmp_root = self.root / "tmp"
        for directory in (self.bin_dir, self.state_dir, self.work_dir, self.target_dir, self.tmp_root):
            directory.mkdir(parents=True)
        # Copy only the standalone runner script outside the checkout to verify portability.
        self.runner = self.root / "installed/cma-integration-runner"
        self.runner.parent.mkdir()
        shutil.copy2(BUNDLED_RUNNER, self.runner)
        self.runner.chmod(0o755)
        self.docker = make_fake_docker(self.bin_dir, self.state_dir)
        self.mongod = make_fake_mongod(self.bin_dir, self.state_dir)
        self.mongosh = make_fake_mongosh(self.bin_dir, self.state_dir)
        self.cargo = make_fake_cargo(self.bin_dir, self.state_dir)
        self.node = write_script(self.bin_dir / "node", "import sys; sys.exit(0)\n")
        self.npm = write_script(self.bin_dir / "npm", "import sys; sys.exit(0)\n")
        self.browser = write_script(self.bin_dir / "fake-chromium", "import sys; sys.exit(0)\n")
        self.prebuilt = write_script(self.bin_dir / "fake-sample", "import sys; sys.exit(0)\n")
        self.web_dir = self.root / "checkout/web"
        (self.web_dir / "dist").mkdir(parents=True)
        (self.web_dir / "dist/index.html").write_text("<!doctype html>\n", encoding="utf-8")
        (self.web_dir / "node_modules/@playwright/test").mkdir(parents=True)
        (self.web_dir / "node_modules/@playwright/test/cli.js").write_text("// cli\n", encoding="utf-8")

    def base_env(self, **overrides):
        env = {
            "PATH": f"{self.bin_dir}:{Path(sys.executable).parent}:/usr/bin:/bin",
            "CARGO_HOME": str(self.root / "cargo-home"),
            "CARGO_TARGET_DIR": str(self.target_dir),
            "CARGO_NET_OFFLINE": "true",
            "CARGO_BUILD_JOBS": "1",
            "RUSTUP_HOME": str(self.root / "rustup-home"),
            "RUST_MIN_STACK": "33554432",
            "RUST_TEST_THREADS": "1",
            "NEXTEST_TEST_THREADS": "1",
            "NEXTEST_EXPERIMENTAL_LIBTEST_JSON": "1",
            "TMPDIR": str(self.tmp_root),
            # Ambient sensitive / staging values that must never reach cargo or tests.
            "HOME": "/ambient/developer/home",
            "DOCKER_HOST": "tcp://staging-docker.invalid:2375",
            "DOCKER_CONFIG": "/ambient/developer/.docker",
            "CHRONO_TEST_MONGODB_URI": "mongodb://dev:devpass@staging.invalid:27017/prod",
            "CHRONO_TEST_MONGODB_FAILPOINT_URI": "mongodb://dev:devpass@staging.invalid:27017/prod",
            "CMA_AUTHENTICATED_TEST_MONGODB_URI": "mongodb://dev:devpass@staging.invalid:27017/prod",
            "AWS_SECRET_ACCESS_KEY": "synthetic-ambient-secret",
            "KUBECONFIG": "/ambient/kubeconfig",
            "RUSTC_WRAPPER": "/ambient/sccache",
            "CMA_INTEGRATION_MONGO_BACKEND": "docker",
            "CMA_INTEGRATION_DOCKER": str(self.docker),
        }
        env.update(overrides)
        return env

    def run_launcher(self, args, env=None, interpreter=None):
        cmd = [interpreter, str(self.runner), *args] if interpreter else [str(self.runner), *args]
        return subprocess.run(
            cmd,
            cwd=self.work_dir,
            env=self.base_env() if env is None else env,
            capture_output=True,
            timeout=30,
            check=False,
        )

    def read_jsonl(self, name):
        path = self.state_dir / name
        if not path.is_file():
            return []
        return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]

    def test_help_and_invalid_invocations(self):
        help_res = self.run_launcher(["--help"])
        self.assertEqual(help_res.returncode, 0)
        self.assertIn("CMA_INTEGRATION_TEST_RUNNER", help_res.stdout.decode("utf-8"))

        for bad_args in (
            [],
            [str(self.cargo)],
            [str(self.cargo), "test"],
            [str(self.cargo), "nextest", "archive"],
            ["./relative-cargo", "nextest", "list"],
            ["/nonexistent/cargo", "nextest", "list"],
        ):
            with self.subTest(bad_args=bad_args):
                res = self.run_launcher(bad_args)
                self.assertEqual(res.returncode, 2)
                self.assertEqual(res.stdout, b"")
                self.assertIn(b"[integration-runner]", res.stderr)

    def test_docker_run_contract_isolation_and_cleanup(self):
        (self.state_dir / "docker-config.json").write_text(json.dumps({"unready_attempts": 1}), encoding="utf-8")
        payload = '{"type":"suite","event":"ok","msg":"line1\u2028line2"}\r\n'
        (self.state_dir / "cargo-config.json").write_text(
            json.dumps({
                "raw_stdout_hex": payload.encode("utf-8").hex(),
                "raw_stderr_hex": b"diag \xff\n".hex(),
                "exit_code": 0,
            }),
            encoding="utf-8",
        )
        cargo_args = [
            str(self.cargo), "nextest", "run", "--profile", "default", "--user-config-file", "none",
            "--locked", "-p", "suite", "--test", "services", "--run-ignored", "all", "--test-threads", "1",
        ]
        env = self.base_env(
            CMA_INTEGRATION_DOCKER_HOST="unix:///var/run/fake-local-docker.sock",
            CMA_INTEGRATION_BROWSER=str(self.browser),
            CMA_INTEGRATION_WEB_DIR=str(self.web_dir),
            CMA_INTEGRATION_BUILD_BINS="sample:sample:test-support,EXTRA_HELPER=tool:helper",
            CMA_INTEGRATION_TEST_BINS=f"SAMPLE_TEST_BINARY={self.prebuilt}",
        )
        res = self.run_launcher(cargo_args, env=env)
        self.assertEqual(res.returncode, 0, res.stderr.decode("utf-8", errors="replace"))
        # Exact raw stdout bytes preserved with zero launcher banners.
        self.assertEqual(res.stdout, payload.encode("utf-8"))
        # Helper build stdout was redirected to stderr and raw non-UTF-8 stderr survived.
        self.assertIn(b"BUILDING HELPER NOISE ON STDOUT\n", res.stderr)
        self.assertIn(b"diag \xff\n", res.stderr)

        docker_calls = self.read_jsonl("docker.jsonl")
        verbs = [row["args"][0] for row in docker_calls]
        self.assertEqual(verbs, ["image", "run", "exec", "exec", "port", "container", "inspect", "rm"])
        for call in docker_calls:
            self.assertEqual(call["docker_host"], "unix:///var/run/fake-local-docker.sock")

        run_call = docker_calls[1]
        self.assertIn(PINNED_MONGO, run_call["args"])
        self.assertIn("--pull=never", run_call["args"])
        self.assertIn("127.0.0.1::27017", run_call["args"])
        self.assertIn("enableTestCommands=1", run_call["args"][-1])
        # Credentials passed via env, never in docker argv.
        self.assertEqual(run_call["password_len"], 48)
        self.assertEqual(run_call["key_len"], 128)
        self.assertFalse(run_call["password_in_args"])
        self.assertFalse(run_call["key_in_args"])

        # Container removed and temp workspace cleaned up.
        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
        self.assertEqual(list(self.tmp_root.iterdir()), [])

        cargo_calls = self.read_jsonl("cargo.jsonl")
        self.assertEqual(len(cargo_calls), 5)
        self.assertEqual(cargo_calls[0]["args"], ["build", "--locked", "-p", "sample", "--bin", "sample",
                                                 "--message-format=json-render-diagnostics", "--features", "test-support"])
        self.assertEqual(cargo_calls[1]["args"], ["pkgid", "--locked", "sample"])
        self.assertEqual(cargo_calls[2]["args"], ["build", "--locked", "-p", "tool", "--bin", "helper",
                                                 "--message-format=json-render-diagnostics"])
        self.assertEqual(cargo_calls[3]["args"], ["pkgid", "--locked", "tool"])
        self.assertEqual(cargo_calls[4]["args"], cargo_args[1:])

        run_env = cargo_calls[4]["env"]
        for leaked in (
            "AWS_SECRET_ACCESS_KEY", "KUBECONFIG", "DOCKER_HOST", "DOCKER_CONFIG",
            "RUSTC_WRAPPER", "CMA_INTEGRATION_MONGO_BACKEND", "CMA_INTEGRATION_DOCKER",
            "CMA_INTEGRATION_DOCKER_HOST", "CMA_INTEGRATION_BROWSER",
            "CMA_INTEGRATION_WEB_DIR", "CMA_INTEGRATION_BUILD_BINS", "CMA_INTEGRATION_TEST_BINS",
        ):
            self.assertNotIn(leaked, run_env)

        self.assertNotEqual(run_env["HOME"], "/ambient/developer/home")
        self.assertEqual(run_env["HOME"], run_env["CFFIXED_USER_HOME"])
        self.assertEqual(run_env["TMPDIR"], run_env["MAC_CHROMIUM_TMPDIR"])
        self.assertTrue(run_env["HOME"].startswith(str(self.tmp_root)))
        self.assertEqual(run_env["CI"], "1")
        self.assertEqual(run_env["PLAYWRIGHT_NO_COPY_PROMPT"], "1")
        self.assertEqual(run_env["CMA_E2E_BROWSER_PATH"], str(self.browser))
        self.assertEqual(run_env["CHROME_PATH"], str(self.browser))
        bot_port = int(run_env["CMA_BOT_BROWSER_PORT"])
        self.assertTrue(1024 <= bot_port <= 65535)
        self.assertEqual(run_env["SAMPLE_TEST_BINARY"], str(self.prebuilt))
        self.assertEqual(run_env["EXTRA_HELPER"], str(self.target_dir / "debug/helper"))

        uri = run_env["CHRONO_TEST_MONGODB_URI"]
        self.assertEqual(uri, run_env["CHRONO_TEST_MONGODB_FAILPOINT_URI"])
        self.assertEqual(uri, run_env["CMA_AUTHENTICATED_TEST_MONGODB_URI"])
        parsed = urlsplit(uri)
        self.assertEqual(parsed.scheme, "mongodb")
        self.assertEqual(parsed.hostname, "127.0.0.1")
        self.assertEqual(parsed.port, 41234)
        self.assertEqual(parsed.username, "cma-fixture")
        self.assertEqual(parsed.password, "redacted")
        self.assertEqual(cargo_calls[4]["passwords"], {
            key: run_call["password_digest"] for key in (
                "CHRONO_TEST_MONGODB_URI", "CHRONO_TEST_MONGODB_FAILPOINT_URI", "CMA_AUTHENTICATED_TEST_MONGODB_URI",
            )
        })
        self.assertEqual(parsed.path, "/admin")
        self.assertEqual(parsed.query, "directConnection=true")

        # Separate run with bare 'cargo' (resolved via PATH) also works and generates fresh credentials.
        bare_res = self.run_launcher(["cargo", *cargo_args[1:]], env=env)
        self.assertEqual(bare_res.returncode, 0, bare_res.stderr.decode("utf-8", errors="replace"))
        second_run = [c for c in self.read_jsonl("docker.jsonl") if c["args"][0] == "run"][1]
        self.assertNotEqual(run_call["password_digest"], second_run["password_digest"])
        self.assertNotEqual(run_call["key_digest"], second_run["key_digest"])

    def test_list_action_validates_preflight_without_starting_mongo_or_building_helpers(self):
        (self.state_dir / "cargo-config.json").write_text(
            json.dumps({"stdout": '{"test-count":0,"rust-suites":{}}'}), encoding="utf-8"
        )
        env = self.base_env(CMA_INTEGRATION_BUILD_BINS="sample:sample:test-support")
        res = self.run_launcher([str(self.cargo), "nextest", "list", "--message-format", "json"], env=env)
        self.assertEqual(res.returncode, 0, res.stderr.decode("utf-8", errors="replace"))
        self.assertEqual(res.stdout, b'{"test-count":0,"rust-suites":{}}')
        docker_calls = self.read_jsonl("docker.jsonl")
        self.assertEqual([c["args"][:2] for c in docker_calls], [["image", "inspect"]])
        cargo_calls = self.read_jsonl("cargo.jsonl")
        self.assertEqual(len(cargo_calls), 1)
        self.assertEqual(cargo_calls[0]["args"][:2], ["nextest", "list"])
        self.assertNotIn("CHRONO_TEST_MONGODB_URI", cargo_calls[0]["env"])
        self.assertEqual(list(self.tmp_root.iterdir()), [])

    def test_docker_failure_redaction_and_cleanup_paths(self):
        # Test failure still removes container and temp dir, and preserves exact exit code.
        (self.state_dir / "cargo-config.json").write_text(
            json.dumps({"emit_secret": True, "exit_code": 100}), encoding="utf-8"
        )
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 100)
        run_call = [c for c in self.read_jsonl("docker.jsonl") if c["args"][0] == "run"][0]
        for output in (res.stdout, res.stderr):
            emitted_digests = {hashlib.sha256(candidate).hexdigest()
                               for candidate in re.findall(rb"[0-9a-f]{48}", output)}
            self.assertNotIn(run_call["password_digest"], emitted_digests)
        self.assertIn(b"[redacted]", res.stdout)
        self.assertIn(b"[redacted]", res.stderr)
        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
        self.assertEqual(list(self.tmp_root.iterdir()), [])

        # Readiness timeout cleans up container and exits non-zero.
        (self.state_dir / "docker-config.json").write_text(json.dumps({"always_unready": True}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"], env=self.base_env(CMA_INTEGRATION_MONGO_TIMEOUT="1"))
        self.assertEqual(res.returncode, 1)
        self.assertIn(b"did not become ready", res.stderr)
        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
        self.assertEqual(list(self.tmp_root.iterdir()), [])

        # Non-loopback port mapping is refused and container is still cleaned up.
        (self.state_dir / "docker-config.json").write_text(json.dumps({"port_output": "0.0.0.0:27017"}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 1)
        self.assertIn(b"non-loopback", res.stderr)
        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})

        # Partial creation before docker run failure is cleaned up.
        (self.state_dir / "docker-config.json").write_text(json.dumps({"run_fail_after_create": True}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 1)
        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})

        # Label mismatch refuses removal and exits 125 even when tests pass.
        (self.state_dir / "cargo-config.json").write_text(json.dumps({"exit_code": 0}), encoding="utf-8")
        (self.state_dir / "docker-config.json").write_text(json.dumps({"wrong_label": "other-owner"}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 125)
        self.assertIn(b"ownership label did not match", res.stderr)
        self.assertEqual(len(json.loads((self.state_dir / "containers.json").read_text())), 1)
        (self.state_dir / "containers.json").write_text("{}", encoding="utf-8")

        # docker rm failure exits 125 even when tests pass.
        (self.state_dir / "docker-config.json").write_text(json.dumps({"rm_fail": True}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 125)
        self.assertIn(b"Failed to remove disposable container", res.stderr)

    def test_local_mongod_backend_contract_failure_and_cleanup(self):
        (self.state_dir / "mongosh-config.json").write_text(json.dumps({"fail_attempts": 1}), encoding="utf-8")
        (self.state_dir / "cargo-config.json").write_text(
            json.dumps({"stdout": '{"ok":true}\n', "exit_code": 0}), encoding="utf-8"
        )
        env = self.base_env(
            CMA_INTEGRATION_MONGO_BACKEND="mongod",
            CMA_INTEGRATION_MONGOD=str(self.mongod),
            CMA_INTEGRATION_MONGOSH=str(self.mongosh),
        )
        res = self.run_launcher([str(self.cargo), "nextest", "run"], env=env)
        self.assertEqual(res.returncode, 0, res.stderr.decode("utf-8", errors="replace"))
        self.assertEqual(res.stdout, b'{"ok":true}\n')

        mongod_info = json.loads((self.state_dir / "mongod-invoked.json").read_text())
        self.assertEqual(mongod_info["key_mode"], "0o600")
        self.assertEqual(mongod_info["key_len"], 128)
        self.assertIn("--bind_ip", mongod_info["args"])
        self.assertIn("127.0.0.1", mongod_info["args"])
        self.assertIn("--nounixsocket", mongod_info["args"])
        self.assertIn("enableTestCommands=1", mongod_info["args"])
        self.assertTrue((self.state_dir / "mongod-stopped.txt").is_file())
        self.assertEqual(list(self.tmp_root.iterdir()), [])

        mongosh_calls = self.read_jsonl("mongosh.jsonl")
        self.assertEqual(len(mongosh_calls), 3)  # 1 failed init + 1 init + 1 verify
        for call in mongosh_calls:
            self.assertTrue(call["password_present"])
            self.assertFalse(call["password_in_args"])

        cargo_call = self.read_jsonl("cargo.jsonl")[0]
        cargo_env = cargo_call["env"]
        self.assertEqual(len(cargo_call["passwords"]), 3)
        self.assertEqual(len(set(cargo_call["passwords"].values())), 1)
        parsed = urlsplit(cargo_env["CHRONO_TEST_MONGODB_URI"])
        self.assertEqual(parsed.hostname, "127.0.0.1")
        self.assertEqual(parsed.port, mongod_info["port"])
        self.assertEqual(cargo_env["CHRONO_TEST_MONGODB_URI"], cargo_env["CMA_AUTHENTICATED_TEST_MONGODB_URI"])

        # Early mongod crash scrubs replica key from log tail and cleans up temp dir.
        (self.state_dir / "mongod-config.json").write_text(json.dumps({"crash_immediately": True}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"], env=env)
        self.assertEqual(res.returncode, 1)
        self.assertIn(b"exited early with status 14", res.stderr)
        self.assertIn(b"[redacted]", res.stderr)
        self.assertEqual(list(self.tmp_root.iterdir()), [])

        # mongosh failure stops mongod and cleans up temp dir.
        (self.state_dir / "mongod-stopped.txt").unlink(missing_ok=True)
        (self.state_dir / "mongod-config.json").write_text("{}", encoding="utf-8")
        (self.state_dir / "mongosh-config.json").write_text(json.dumps({"always_fail": True}), encoding="utf-8")
        res = self.run_launcher(
            [str(self.cargo), "nextest", "run"],
            env=dict(env, CMA_INTEGRATION_MONGO_TIMEOUT="1"),
        )
        self.assertEqual(res.returncode, 1)
        self.assertTrue((self.state_dir / "mongod-stopped.txt").is_file())
        self.assertEqual(list(self.tmp_root.iterdir()), [])

    def test_missing_dependencies_and_invalid_inputs_are_rejected(self):
        (self.state_dir / "docker-config.json").write_text(json.dumps({"missing_image": True}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "list"])
        self.assertEqual(res.returncode, 2)
        self.assertIn(b"docker pull", res.stderr)
        (self.state_dir / "docker-config.json").write_text("{}", encoding="utf-8")

        cases = [
            ({"CMA_INTEGRATION_MONGO_BACKEND": "staging"}, "Unsupported CMA_INTEGRATION_MONGO_BACKEND"),
            ({"CMA_INTEGRATION_MONGO_IMAGE": "mongo:8.0.13"}, "digest-pinned"),
            ({"CMA_INTEGRATION_DOCKER_HOST": "tcp://127.0.0.1:2375"}, "unix://"),
            ({"CMA_INTEGRATION_DOCKER_HOST": "unix://relative.sock"}, "absolute unix://"),
            ({"CMA_INTEGRATION_DOCKER": "/missing/docker"}, "does not name an executable"),
            ({"CMA_INTEGRATION_MONGO_TIMEOUT": "0"}, "between 1 and 600"),
            ({"CMA_INTEGRATION_MONGO_BACKEND": "mongod", "CMA_INTEGRATION_MONGOD": "/missing/mongod", "CMA_INTEGRATION_MONGOSH": str(self.mongosh)}, "does not name an executable"),
            ({"CMA_INTEGRATION_MONGO_BACKEND": "mongod", "CMA_INTEGRATION_MONGOD": str(self.mongod), "CMA_INTEGRATION_MONGOSH": "/missing/mongosh"}, "does not name an executable"),
            ({"CMA_INTEGRATION_BROWSER": "/missing/chrome"}, "does not name an executable"),
            ({"CMA_INTEGRATION_WEB_DIR": str(self.web_dir)}, "requires CMA_INTEGRATION_BROWSER"),
            ({"CMA_INTEGRATION_BUILD_BINS": "bad-spec"}, "expected [ENV=]package:binary"),
            ({"CMA_INTEGRATION_BUILD_BINS": "HOME=pkg:bin"}, "Disallowed environment variable"),
            ({"CMA_INTEGRATION_TEST_BINS": f"CHRONO_TEST_MONGODB_URI={self.prebuilt}"}, "Disallowed environment variable"),
            ({"CMA_INTEGRATION_TEST_BINS": f"CARGO_TARGET_DIR={self.prebuilt}"}, "Disallowed environment variable"),
            ({"CMA_INTEGRATION_TEST_BINS": "SAMPLE_TEST_BINARY=/missing/sample"}, "does not name an executable"),
            ({"CMA_INTEGRATION_BUILD_BINS": "FOO=pkg:bin", "CMA_INTEGRATION_TEST_BINS": f"FOO={self.prebuilt}"}, "both CMA_INTEGRATION_BUILD_BINS"),
        ]
        for overrides, expected in cases:
            with self.subTest(overrides=overrides):
                res = self.run_launcher([str(self.cargo), "nextest", "list"], env=self.base_env(**overrides))
                self.assertEqual(res.returncode, 2)
                self.assertEqual(res.stdout, b"")
                self.assertIn(expected.encode("utf-8"), res.stderr)

        # Missing web/dist or Playwright CLI or node/npm are each rejected.
        (self.web_dir / "dist/index.html").unlink()
        res = self.run_launcher(
            [str(self.cargo), "nextest", "list"],
            env=self.base_env(CMA_INTEGRATION_WEB_DIR=str(self.web_dir), CMA_INTEGRATION_BROWSER=str(self.browser)),
        )
        self.assertEqual(res.returncode, 2)
        self.assertIn(b"npm run build", res.stderr)
        (self.web_dir / "dist/index.html").write_text("<!doctype html>\n", encoding="utf-8")

        (self.web_dir / "node_modules/@playwright/test/cli.js").unlink()
        res = self.run_launcher(
            [str(self.cargo), "nextest", "list"],
            env=self.base_env(CMA_INTEGRATION_WEB_DIR=str(self.web_dir), CMA_INTEGRATION_BROWSER=str(self.browser)),
        )
        self.assertEqual(res.returncode, 2)
        self.assertIn(b"npm ci", res.stderr)
        (self.web_dir / "node_modules/@playwright/test/cli.js").write_text("// cli\n", encoding="utf-8")

        # Missing node or npm on PATH are rejected cleanly.
        no_node_bin = self.root / "no-node-bin"
        no_node_bin.mkdir()
        (no_node_bin / "python3").symlink_to(sys.executable)
        res = self.run_launcher(
            [str(self.cargo), "nextest", "list"],
            env=self.base_env(
                PATH=str(no_node_bin),
                CMA_INTEGRATION_WEB_DIR=str(self.web_dir),
                CMA_INTEGRATION_BROWSER=str(self.browser),
            ),
        )
        self.assertEqual(res.returncode, 2)
        self.assertIn(b"Missing required executable 'node'", res.stderr)

        write_script(no_node_bin / "node", "import sys; sys.exit(0)\n")
        res = self.run_launcher(
            [str(self.cargo), "nextest", "list"],
            env=self.base_env(
                PATH=str(no_node_bin),
                CMA_INTEGRATION_WEB_DIR=str(self.web_dir),
                CMA_INTEGRATION_BROWSER=str(self.browser),
            ),
        )
        self.assertEqual(res.returncode, 2)
        self.assertIn(b"Missing required executable 'npm'", res.stderr)

        # Missing docker, mongod, or mongosh on PATH when overrides are unset.
        for overrides, expected in (
            ({"CMA_INTEGRATION_DOCKER": "", "PATH": str(no_node_bin)}, "Missing required executable 'docker'"),
            ({"CMA_INTEGRATION_MONGO_BACKEND": "mongod", "CMA_INTEGRATION_MONGOD": "", "CMA_INTEGRATION_MONGOSH": str(self.mongosh), "PATH": str(no_node_bin)}, "Missing required executable 'mongod'"),
            ({"CMA_INTEGRATION_MONGO_BACKEND": "mongod", "CMA_INTEGRATION_MONGOD": str(self.mongod), "CMA_INTEGRATION_MONGOSH": "", "PATH": str(no_node_bin)}, "Missing required executable 'mongosh'"),
        ):
            with self.subTest(missing_on_path=expected):
                res = self.run_launcher([str(self.cargo), "nextest", "list"], env=self.base_env(**overrides))
                self.assertEqual(res.returncode, 2)
                self.assertIn(expected.encode("utf-8"), res.stderr)

    def test_optional_browser_only_and_no_browser_runs(self):
        (self.state_dir / "cargo-config.json").write_text(json.dumps({"stdout": "{}\n"}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 0, res.stderr.decode("utf-8", errors="replace"))
        no_browser_env = self.read_jsonl("cargo.jsonl")[-1]["env"]
        for key in ("CMA_E2E_BROWSER_PATH", "CHROME_PATH", "CMA_BOT_BROWSER_PORT"):
            self.assertNotIn(key, no_browser_env)

        res = self.run_launcher(
            [str(self.cargo), "nextest", "run"],
            env=self.base_env(CMA_INTEGRATION_BROWSER=str(self.browser)),
        )
        self.assertEqual(res.returncode, 0, res.stderr.decode("utf-8", errors="replace"))
        browser_env = self.read_jsonl("cargo.jsonl")[-1]["env"]
        self.assertEqual(browser_env["CMA_E2E_BROWSER_PATH"], str(self.browser))
        self.assertEqual(browser_env["CHROME_PATH"], str(self.browser))
        self.assertTrue(1024 <= int(browser_env["CMA_BOT_BROWSER_PORT"]) <= 65535)

    def test_mongod_list_test_failure_and_listen_timeout(self):
        env = self.base_env(
            CMA_INTEGRATION_MONGO_BACKEND="mongod",
            CMA_INTEGRATION_MONGOD=str(self.mongod),
            CMA_INTEGRATION_MONGOSH=str(self.mongosh),
        )
        # list does not spawn mongod or mongosh.
        (self.state_dir / "cargo-config.json").write_text(json.dumps({"stdout": '{"test-count":0}'}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "list"], env=env)
        self.assertEqual(res.returncode, 0, res.stderr.decode("utf-8", errors="replace"))
        self.assertFalse((self.state_dir / "mongod-invoked.json").exists())
        self.assertFalse((self.state_dir / "mongosh.jsonl").exists())

        # Test failure stops mongod, scrubs secret, preserves exit code, and cleans up temp dir.
        (self.state_dir / "cargo-config.json").write_text(
            json.dumps({"emit_secret": True, "exit_code": 100}), encoding="utf-8"
        )
        res = self.run_launcher([str(self.cargo), "nextest", "run"], env=env)
        self.assertEqual(res.returncode, 100)
        self.assertIn(b"[redacted]", res.stdout)
        self.assertIn(b"[redacted]", res.stderr)
        self.assertTrue((self.state_dir / "mongod-stopped.txt").is_file())
        self.assertEqual(list(self.tmp_root.iterdir()), [])

        # Listen timeout stops mongod and cleans up temp dir.
        (self.state_dir / "mongod-stopped.txt").unlink(missing_ok=True)
        (self.state_dir / "mongod-config.json").write_text(json.dumps({"never_listen": True}), encoding="utf-8")
        res = self.run_launcher(
            [str(self.cargo), "nextest", "run"],
            env=dict(env, CMA_INTEGRATION_MONGO_TIMEOUT="1"),
        )
        self.assertEqual(res.returncode, 1)
        self.assertIn(b"did not start listening", res.stderr)
        self.assertTrue((self.state_dir / "mongod-stopped.txt").is_file())
        self.assertEqual(list(self.tmp_root.iterdir()), [])

    def test_docker_run_failure_without_container_creation_preserves_exit_one(self):
        (self.state_dir / "docker-config.json").write_text(json.dumps({"run_fail": True}), encoding="utf-8")
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 1)
        self.assertIn(b"Failed to start disposable MongoDB container", res.stderr)
        self.assertEqual(list(self.tmp_root.iterdir()), [])

    def test_failed_container_query_after_partial_start_cannot_prove_cleanup(self):
        (self.state_dir / "docker-config.json").write_text(
            json.dumps({"run_fail_after_create": True, "list_fail": True}), encoding="utf-8"
        )
        res = self.run_launcher([str(self.cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 125)
        self.assertIn(b"simulated run failure after create", res.stderr)
        self.assertIn(b"simulated container query failure", res.stderr)
        self.assertEqual(len(json.loads((self.state_dir / "containers.json").read_text())), 1)
        self.assertEqual(list(self.tmp_root.iterdir()), [])

    def test_web_fixture_refuses_prebuilt_source_and_assets_outside_checkout(self):
        env = self.base_env(CMA_INTEGRATION_BROWSER=str(self.browser), CMA_INTEGRATION_WEB_DIR=str(self.web_dir))
        args = [str(self.cargo), "nextest", "run"]
        res = self.run_launcher([*args, "--archive-file", "other-checkout.tar.zst"], env=env)
        self.assertEqual(res.returncode, 2, res.stderr)
        self.assertIn(b"--archive-file cannot select source", res.stderr)

        index = self.web_dir / "dist/index.html"
        outside = self.root / "other-index.html"
        index.rename(outside)
        index.symlink_to(outside)
        res = self.run_launcher(args, env=env)
        self.assertEqual(res.returncode, 2, res.stderr)
        self.assertIn(b"Web fixture asset must resolve within", res.stderr)
        self.assertEqual(self.read_jsonl("cargo.jsonl"), [])
        self.assertEqual(self.read_jsonl("docker.jsonl"), [])

    def test_helper_requires_artifact_from_the_exact_selected_package(self):
        options = ["--manifest-path", "local/Cargo.toml", "--config", "net.offline=true", "--offline"]
        for config, status in (
            ({"package_id": "path+file:///other/tool#0.1.0"}, 1),
            ({"package_id": "path+file:///workspace/tool#0.2.0"}, 1),
            ({"package_id": None}, 1),
            ({"omit_package_id": True}, 1),
            ({"pkgid_output": ""}, 1),
            ({"pkgid_output": "first\nsecond"}, 1),
            ({"pkgid_status": 101}, 101),
        ):
            with self.subTest(config=config):
                (self.state_dir / "cargo-config.json").write_text(json.dumps(config), encoding="utf-8")
                result = self.run_launcher(
                    [str(self.cargo), "nextest", "run", *options, "--target-dir", str(self.target_dir)],
                    env=self.base_env(CMA_INTEGRATION_BUILD_BINS="EXTRA_HELPER=tool:helper"),
                )
                self.assertEqual(result.returncode, status, result.stderr)
                self.assertEqual(result.stdout, b"")
                self.assertIn(b"helper", result.stderr)
                calls = self.read_jsonl("cargo.jsonl")
                self.assertFalse(any(call["args"][0] == "nextest" for call in calls))
                self.assertEqual(calls[-1]["args"], ["pkgid", "--locked", "tool", *options])
                self.assertTrue(all(row["args"][:2] == ["image", "inspect"]
                                    for row in self.read_jsonl("docker.jsonl")))

    def test_helper_builds_reject_conflicting_executable_paths(self):
        for specs in (
            "FIRST=alpha:shared,SECOND=beta:shared",
            "FIRST=alpha:shared:extra,SECOND=alpha:shared",
            "FIRST=alpha:shared,beta:shared",
            "alpha:shared,SECOND=beta:shared",
        ):
            with self.subTest(specs=specs):
                start = len(self.read_jsonl("cargo.jsonl"))
                result = self.run_launcher(
                    [str(self.cargo), "nextest", "run", "--locked", "--target-dir", str(self.target_dir)],
                    env=self.base_env(CMA_INTEGRATION_BUILD_BINS=specs),
                )
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertEqual(result.stdout, b"")
                self.assertIn(b"share an executable", result.stderr)
                self.assertIn(b"shared", result.stderr)
                calls = self.read_jsonl("cargo.jsonl")[start:]
                self.assertEqual([call["args"][0] for call in calls], ["build", "pkgid", "build", "pkgid"])
                self.assertTrue(all(row["args"][:2] == ["image", "inspect"]
                                    for row in self.read_jsonl("docker.jsonl")))
                self.assertEqual(list(self.tmp_root.iterdir()), [])

    def test_helper_builds_allow_two_names_for_the_same_selection(self):
        result = self.run_launcher(
            [str(self.cargo), "nextest", "run", "--locked"],
            env=self.base_env(CMA_INTEGRATION_BUILD_BINS="FIRST=alpha:shared,SECOND=alpha:shared"),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        run = self.read_jsonl("cargo.jsonl")[-1]
        self.assertEqual(run["args"][0], "nextest")
        self.assertEqual(run["env"]["FIRST"], str(self.target_dir / "debug/shared"))
        self.assertEqual(run["env"]["SECOND"], run["env"]["FIRST"])

    def test_helper_build_failure_stops_before_starting_mongo(self):
        (self.state_dir / "cargo-config.json").write_text(json.dumps({"build_fail": True}), encoding="utf-8")
        res = self.run_launcher(
            [str(self.cargo), "nextest", "run"],
            env=self.base_env(CMA_INTEGRATION_BUILD_BINS="sample:sample:test-support"),
        )
        self.assertEqual(res.returncode, 101)
        self.assertEqual(res.stdout, b"")
        self.assertIn(b"BUILDING HELPER NOISE ON STDOUT\n", res.stderr)
        self.assertIn(b"synthetic Cargo compiler diagnostic\n", res.stderr)
        docker_calls = self.read_jsonl("docker.jsonl")
        self.assertEqual([c["args"][:2] for c in docker_calls], [["image", "inspect"]])

        # A previous build's executable cannot stand in for a missing Cargo artifact.
        stale = self.target_dir / "debug/sample"
        stale.parent.mkdir()
        stale.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        stale.chmod(0o755)
        (self.state_dir / "cargo-config.json").write_text(json.dumps({"omit_built_bin": True}), encoding="utf-8")
        res = self.run_launcher(
            [str(self.cargo), "nextest", "run"],
            env=self.base_env(CMA_INTEGRATION_BUILD_BINS="sample:sample"),
        )
        self.assertEqual(res.returncode, 1)
        self.assertIn(b"Expected one Cargo executable artifact", res.stderr)

    def large_diagnostic_helper(self, status, case):
        nextest = self.state_dir / f"nextest-{case}"
        helper_pid = self.state_dir / f"helper-pid-{case}"
        artifact = self.target_dir / "synthetic-helper"
        write_script(artifact, "pass\n")
        cargo = write_script(self.bin_dir / f"diagnostic-helper-{case}", f"""
import json, os, pathlib, sys
if sys.argv[1] == 'pkgid':
    print('path+file:///workspace/tool#0.1.0')
    sys.exit(0)
if sys.argv[1] == 'build':
    pathlib.Path({str(helper_pid)!r}).write_text(str(os.getpid()))
    print(json.dumps({{'reason': 'compiler-message', 'message': {{
        'rendered': 'compiler begin\\n' + 'D' * 262144 + '\\ncompiler end\\r\\n'}}}}), flush=True)
    sys.stdout.buffer.write(b'raw begin ' + b'R' * 131072 + b'\\xffraw end\\r\\n')
    sys.stdout.buffer.flush()
    print(json.dumps({{'reason': 'compiler-artifact', 'package_id': 'path+file:///workspace/tool#0.1.0',
                      'target': {{'name': 'synthetic-helper',
                      'kind': ['bin']}}, 'executable': {str(artifact)!r}}}), flush=True)
    sys.exit({status})
pathlib.Path({str(nextest)!r}).touch()
print('{{"fixture":"ran"}}', flush=True)
""")
        diagnostic = (b"compiler begin\n" + b"D" * 262144 + b"\ncompiler end\r\n"
                      + b"raw begin " + b"R" * 131072 + b"\xffraw end\r\n")
        return cargo, diagnostic, nextest, helper_pid

    def test_large_helper_diagnostics_survive_pipe_backpressure(self):
        env = self.base_env(CMA_INTEGRATION_BUILD_BINS="EXTRA_HELPER=tool:synthetic-helper")
        for delay in (0, 0.85):
            for status in (0, 101):
                with self.subTest(delay=delay, status=status):
                    cargo, diagnostic, nextest, helper_pid = self.large_diagnostic_helper(status, f"{delay}-{status}")
                    with subprocess.Popen([self.runner, cargo, "nextest", "run"], cwd=self.work_dir,
                                          env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                        try:
                            if delay:
                                time.sleep(delay)
                                self.assertIsNone(proc.poll())
                            out, err = proc.communicate(timeout=8)
                        finally:
                            if proc.poll() is None:
                                proc.kill()
                                proc.wait(timeout=3)
                    self.assertEqual(proc.returncode, status)
                    if status:
                        diagnostic += b"[integration-runner] Helper binary build failed (exit 101) for synthetic-helper.\n"
                    self.assertTrue(err == diagnostic, f"Diagnostic mismatch: {len(err)} != {len(diagnostic)} bytes")
                    self.assertEqual(out, b'{"fixture":"ran"}\n' if status == 0 else b"")
                    self.assertEqual(nextest.is_file(), status == 0)
                    with self.assertRaises(ProcessLookupError):
                        os.kill(int(helper_pid.read_text()), 0)
                    self.assertEqual(list(self.tmp_root.iterdir()), [])
                    state = self.state_dir / "containers.json"
                    if state.is_file():
                        self.assertEqual(json.loads(state.read_text()), {})

    def test_slow_progressing_helper_diagnostic_reader(self):
        env = self.base_env(CMA_INTEGRATION_BUILD_BINS="tool:synthetic-helper")
        cargo, diagnostic, nextest, helper_pid = self.large_diagnostic_helper(0, "slow-reader")
        received = bytearray()
        started = time.monotonic()
        with subprocess.Popen([self.runner, cargo, "nextest", "run"], cwd=self.work_dir,
                              env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            try:
                deadline = started + 15
                while True:
                    remaining = deadline - time.monotonic()
                    self.assertGreater(remaining, 0)
                    readable, _, _ = select.select([proc.stderr], [], [], remaining)
                    self.assertTrue(readable)
                    chunk = os.read(proc.stderr.fileno(), 16384)
                    if not chunk:
                        break
                    received.extend(chunk)
                    time.sleep(len(chunk) / 50000)
                out, err = proc.communicate(timeout=3)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait(timeout=3)
        self.assertGreater(time.monotonic() - started, 5)
        self.assertEqual(proc.returncode, 0)
        self.assertTrue(received == diagnostic, f"Diagnostic mismatch: {len(received)} != {len(diagnostic)} bytes")
        self.assertEqual(err, b"")
        self.assertEqual(out, b'{"fixture":"ran"}\n')
        self.assertTrue(nextest.is_file())
        with self.assertRaises(ProcessLookupError):
            os.kill(int(helper_pid.read_text()), 0)
        self.assertEqual(list(self.tmp_root.iterdir()), [])
        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})

    def test_blocked_helper_diagnostics_have_bounded_failure_and_signal_status(self):
        env = self.base_env(CMA_INTEGRATION_BUILD_BINS="tool:synthetic-helper")
        for status, signum, expected in ((0, None, 125), (101, None, 101),
                                          (0, signal.SIGINT, 130), (0, signal.SIGTERM, 143)):
            with self.subTest(status=status, signum=signum):
                before = len(self.read_jsonl("docker.jsonl"))
                cargo, _, nextest, helper_pid = self.large_diagnostic_helper(status, f"blocked-{status}-{signum}")
                with subprocess.Popen([self.runner, cargo, "nextest", "run"], cwd=self.work_dir,
                                      env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                    try:
                        readable, _, _ = select.select([proc.stderr], [], [], 5)
                        self.assertTrue(readable)
                        if signum is not None:
                            proc.send_signal(signum)
                        self.assertEqual(proc.wait(timeout=8), expected)
                        out, err = proc.communicate(timeout=2)
                    finally:
                        if proc.poll() is None:
                            proc.kill()
                            proc.wait(timeout=3)
                self.assertEqual(out, b"")
                self.assertTrue(err.startswith(b"compiler begin\n"))
                self.assertNotIn(b"compiler end", err)
                self.assertFalse(nextest.is_file())
                with self.assertRaises(ProcessLookupError):
                    os.kill(int(helper_pid.read_text()), 0)
                self.assertEqual(list(self.tmp_root.iterdir()), [])
                calls = self.read_jsonl("docker.jsonl")[before:]
                self.assertEqual([call["args"][:2] for call in calls], [["image", "inspect"]])

    def test_signals_terminate_child_and_clean_up_both_backends(self):
        for backend, sig in (("docker", signal.SIGTERM), ("mongod", signal.SIGTERM), ("docker", signal.SIGINT)):
            with self.subTest(backend=backend, sig=sig):
                for name in ("cargo-running.txt", "cargo-terminated.txt", "mongod-stopped.txt", "containers.json"):
                    (self.state_dir / name).unlink(missing_ok=True)
                (self.state_dir / "cargo-config.json").write_text(json.dumps({"sleep_seconds": 30}), encoding="utf-8")
                env = self.base_env(
                    CMA_INTEGRATION_MONGO_BACKEND=backend,
                    CMA_INTEGRATION_MONGOD=str(self.mongod),
                    CMA_INTEGRATION_MONGOSH=str(self.mongosh),
                )
                with subprocess.Popen(
                    [str(self.runner), str(self.cargo), "nextest", "run"],
                    cwd=self.work_dir,
                    env=env,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                ) as proc:
                    try:
                        deadline = time.monotonic() + 10
                        while not (self.state_dir / "cargo-running.txt").is_file() and time.monotonic() < deadline:
                            self.assertIsNone(proc.poll())
                            time.sleep(0.05)
                        self.assertTrue((self.state_dir / "cargo-running.txt").is_file())
                        proc.send_signal(sig)
                        out, err = proc.communicate(timeout=15)
                    finally:
                        if proc.poll() is None:
                            proc.kill()
                            proc.wait(timeout=5)
                self.assertEqual(proc.returncode, 128 + sig, err.decode("utf-8", errors="replace"))
                self.assertEqual(out, b"")
                self.assertTrue((self.state_dir / "cargo-terminated.txt").is_file())
                if backend == "docker":
                    self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
                else:
                    self.assertTrue((self.state_dir / "mongod-stopped.txt").is_file())
                self.assertEqual(list(self.tmp_root.iterdir()), [])

    def _load_runner_module(self):
        loader = importlib.machinery.SourceFileLoader("cma_integration_runner_under_test", str(self.runner))
        spec = importlib.util.spec_from_loader(loader.name, loader)
        module = importlib.util.module_from_spec(spec)
        loader.exec_module(module)
        return module

    def test_paired_sigint_and_sigterm_still_kills_stubborn_child_and_cleans_up(self):
        for first_sig, second_sig in ((signal.SIGINT, signal.SIGTERM), (signal.SIGTERM, signal.SIGINT)):
            with self.subTest(first_sig=first_sig, second_sig=second_sig):
                pid_file = self.state_dir / "stubborn-pid.txt"
                pid_file.unlink(missing_ok=True)
                (self.state_dir / "containers.json").unlink(missing_ok=True)
                stubborn = write_script(
                    self.bin_dir / "stubborn-cargo",
                    f"""
import os, pathlib, signal, time
p = pathlib.Path({str(pid_file)!r})
signal.signal(signal.SIGTERM, signal.SIG_IGN)
signal.signal(signal.SIGINT, signal.SIG_IGN)
tmp = p.with_suffix(".tmp")
tmp.write_text(str(os.getpid()), encoding="utf-8")
tmp.replace(p)
time.sleep(30)
""",
                )
                stubborn_pid = None
                with subprocess.Popen(
                    [str(self.runner), str(stubborn), "nextest", "run"],
                    cwd=self.work_dir,
                    env=self.base_env(),
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                ) as proc:
                    try:
                        deadline = time.monotonic() + 10
                        while not pid_file.is_file() and time.monotonic() < deadline:
                            self.assertIsNone(proc.poll())
                            time.sleep(0.05)
                        self.assertTrue(pid_file.is_file())
                        stubborn_pid = int(pid_file.read_text(encoding="utf-8").strip())
                        proc.send_signal(first_sig)
                        time.sleep(0.05)
                        proc.send_signal(second_sig)
                        out, err = proc.communicate(timeout=15)
                        self.assertEqual(proc.returncode, 128 + first_sig, err.decode("utf-8", errors="replace"))
                        self.assertEqual(out, b"")
                        with self.assertRaises(ProcessLookupError):
                            os.kill(stubborn_pid, 0)
                        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
                        self.assertEqual(list(self.tmp_root.iterdir()), [])
                    finally:
                        if proc.poll() is None:
                            proc.kill()
                            proc.wait()
                        if stubborn_pid is not None:
                            try:
                                os.killpg(stubborn_pid, signal.SIGKILL)
                            except ProcessLookupError:
                                pass
                self.assertTrue(proc.stdout.closed and proc.stderr.closed)

    def test_detached_grandchild_holding_pipe_does_not_hang_launcher_shutdown(self):
        gc_pid_file = self.state_dir / "grandchild-pid.txt"
        gc_code = (
            "import os, pathlib, signal, time; "
            "signal.signal(signal.SIGTERM, signal.SIG_IGN); "
            f"p = pathlib.Path({str(gc_pid_file)!r}); "
            "tmp = p.with_suffix('.tmp'); tmp.write_text(str(os.getpid()), encoding='utf-8'); tmp.replace(p); "
            "time.sleep(30)"
        )
        spawner = write_script(
            self.bin_dir / "grandchild-cargo",
            f"""
import subprocess, sys, time
subprocess.Popen([sys.executable, "-IB", "-c", {gc_code!r}], start_new_session=True)
time.sleep(30)
""",
        )
        gc_pid = None
        with subprocess.Popen(
            [str(self.runner), str(spawner), "nextest", "run"],
            cwd=self.work_dir,
            env=self.base_env(),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        ) as proc:
            try:
                deadline = time.monotonic() + 10
                while not gc_pid_file.is_file() and time.monotonic() < deadline:
                    self.assertIsNone(proc.poll())
                    time.sleep(0.05)
                self.assertTrue(gc_pid_file.is_file())
                gc_pid = int(gc_pid_file.read_text(encoding="utf-8").strip())
                proc.send_signal(signal.SIGTERM)
                out, err = proc.communicate(timeout=15)
                self.assertEqual(proc.returncode, 128 + signal.SIGTERM, err.decode("utf-8", errors="replace"))
                self.assertEqual(out, b"")
                self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
                self.assertEqual(list(self.tmp_root.iterdir()), [])
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
                if gc_pid is not None:
                    try:
                        os.kill(gc_pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
        self.assertTrue(proc.stdout.closed and proc.stderr.closed)

    def test_live_daemon_pump_after_exit_zero_fails_and_closes_handles(self):
        gc_pid_file = self.state_dir / "exit0-gc-pid.txt"
        gc_code = (
            "import os, pathlib, time; "
            f"p = pathlib.Path({str(gc_pid_file)!r}); "
            "tmp = p.with_suffix('.tmp'); tmp.write_text(str(os.getpid()), encoding='utf-8'); tmp.replace(p); "
            "time.sleep(30)"
        )
        spawner = write_script(
            self.bin_dir / "exit0-gc-cargo",
            f"""
import json, subprocess, sys
sys.stdout.write(json.dumps({{"partial": True}}) + "\\n")
sys.stdout.flush()
subprocess.Popen([sys.executable, "-IB", "-c", {gc_code!r}], start_new_session=True)
sys.exit(0)
""",
        )
        try:
            res = self.run_launcher([str(spawner), "nextest", "run"])
            self.assertNotEqual(res.returncode, 0)
            self.assertEqual(res.returncode, 125)
            self.assertIn(b"Child output forwarding was incomplete", res.stderr)
            self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
            self.assertEqual(list(self.tmp_root.iterdir()), [])
        finally:
            if gc_pid_file.is_file():
                try:
                    os.kill(int(gc_pid_file.read_text(encoding="utf-8").strip()), signal.SIGKILL)
                except (ProcessLookupError, ValueError):
                    pass

        # In-process check: stuck grandchild leaves zero open pipe FDs and zero live pump threads.
        mod = self._load_runner_module()
        gc_pid_file.unlink(missing_ok=True)
        fds_before = len(os.listdir("/dev/fd")) if Path("/dev/fd").is_dir() else None
        threads_before = threading.active_count()
        err_buf = io.StringIO()
        out_buf = io.BytesIO()
        orig_stdout, orig_stderr = mod.sys.stdout, mod.sys.stderr
        inproc_home = self.root / "inproc-home"
        inproc_home.mkdir()
        try:
            mod.sys.stdout = type("Out", (), {"buffer": out_buf})()
            mod.sys.stderr = type("Err", (), {"buffer": io.BytesIO(), "write": err_buf.write, "flush": err_buf.flush})()
            with self.assertRaisesRegex(mod.LauncherError, "Child output forwarding was incomplete") as error:
                mod.run_forwarded_command(
                    [str(spawner)],
                    self.base_env(HOME=str(inproc_home), PYTHONDONTWRITEBYTECODE="1"),
                )
            self.assertEqual(error.exception.exit_code, 125)
        finally:
            mod.sys.stdout = orig_stdout
            mod.sys.stderr = orig_stderr
            if gc_pid_file.is_file():
                try:
                    os.kill(int(gc_pid_file.read_text(encoding="utf-8").strip()), signal.SIGKILL)
                except (ProcessLookupError, ValueError):
                    pass
        self.assertEqual(threading.active_count(), threads_before)
        if fds_before is not None:
            self.assertEqual(len(os.listdir("/dev/fd")), fds_before)

    def test_unreadable_stream_short_write_and_signal_killed_child(self):
        mod = self._load_runner_module()

        class FailingStream:
            def __init__(self):
                self.calls = 0
                self.closed = False
            def readline(self):
                self.calls += 1
                if self.calls == 1:
                    return b'{"first":"segment"}\n'
                raise OSError("simulated stream read error")
            def close(self):
                self.closed = True

        for label, bad_stdout in (("mid-stream OSError", FailingStream()), ("None stream", None)):
            with self.subTest(case=label):
                class FakeProc:
                    def __init__(self):
                        self.stdout = bad_stdout
                        self.stderr = io.BytesIO(b"")
                        self.pid = 999999
                        self.returncode = 0
                    def wait(self, timeout=None):
                        return 0
                    def poll(self):
                        return 0

                orig_popen = mod.subprocess.Popen
                orig_stdout, orig_stderr = mod.sys.stdout, mod.sys.stderr
                out_buf = io.BytesIO()
                err_buf = io.StringIO()
                fds_before = len(os.listdir("/dev/fd")) if Path("/dev/fd").is_dir() else None
                try:
                    mod.subprocess.Popen = lambda *a, **kw: FakeProc()
                    mod.sys.stdout = type("Out", (), {"buffer": out_buf})()
                    mod.sys.stderr = type("Err", (), {"buffer": io.BytesIO(), "write": err_buf.write, "flush": err_buf.flush})()
                    with patch.object(mod, "terminate_process_group"):
                        with self.assertRaisesRegex(mod.LauncherError, "Child output forwarding was incomplete") as error:
                            mod.run_forwarded_command(["fake"], {})
                    self.assertEqual(error.exception.exit_code, 125)
                finally:
                    mod.subprocess.Popen = orig_popen
                    mod.sys.stdout = orig_stdout
                    mod.sys.stderr = orig_stderr
                if fds_before is not None:
                    self.assertEqual(len(os.listdir("/dev/fd")), fds_before)
                if bad_stdout is not None:
                    self.assertTrue(bad_stdout.closed)

        # Short-write destination and >64 KiB line with secret across chunk boundary preserve fidelity.
        class ShortWriteDest:
            def __init__(self):
                self.data = bytearray()
            def write(self, chunk):
                part = chunk[:17]
                self.data.extend(part)
                return len(part)
            def flush(self):
                pass

        secret = b"0123456789abcdef0123456789abcdef"
        payload = (b"a" * 65530) + secret + b'\r\n{"sep":"\xe2\x80\xa8"}\xff\x00tail-no-nl'
        dest = ShortWriteDest()
        mod.pump_stream(io.BytesIO(payload), dest, (secret,))
        expected = (b"a" * 65530) + b"[redacted]" + b'\r\n{"sep":"\xe2\x80\xa8"}\xff\x00tail-no-nl'
        self.assertEqual(bytes(dest.data), expected)

        raw = write_script(self.bin_dir / "oversized-output",
                           "import base64, os, sys; sys.stdout.buffer.write(base64.b64decode(os.environ['CMA_TEST_PAYLOAD']))")
        env = self.base_env(CMA_TEST_PAYLOAD=base64.b64encode(payload).decode("ascii"))
        dest = ShortWriteDest()
        self.assertEqual(mod.run_forwarded_command([str(raw)], env,
                                                   secrets_to_scrub=(secret.decode(),),
                                                   stdout_destination=dest), 0)
        self.assertEqual(bytes(dest.data), expected)

        # Child killed by SIGKILL reports POSIX 128 + SIGKILL (137) and cleans up container/tmp.
        killer = write_script(self.bin_dir / "sigkill-cargo", "import os, signal; os.kill(os.getpid(), signal.SIGKILL)\n")
        res = self.run_launcher([str(killer), "nextest", "run"])
        self.assertEqual(res.returncode, 128 + signal.SIGKILL)
        self.assertEqual(json.loads((self.state_dir / "containers.json").read_text()), {})
        self.assertEqual(list(self.tmp_root.iterdir()), [])


    def test_open_pipe_drain_stops_pumps_closes_fds_and_prevents_receipt_use_after_close(self):
        mod = self._load_runner_module()
        gc_pid_file = self.state_dir / "gc.pid"
        gc_script = write_script(
            self.bin_dir / "gc-holder",
            f"""
import os, pathlib, sys, time
target = pathlib.Path({str(gc_pid_file)!r})
tmp = target.with_suffix(".tmp")
tmp.write_text(str(os.getpid()), encoding="utf-8")
tmp.replace(target)
if len(sys.argv) > 1 and sys.argv[1] == "late":
    time.sleep(5.5)
    print("late-after-close", flush=True)
elif len(sys.argv) > 1 and sys.argv[1] == "flood":
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        sys.stdout.write("flood\\n")
        sys.stdout.flush()
        time.sleep(0.01)
else:
    time.sleep(25)
""",
        )
        spawner = write_script(
            self.bin_dir / "spawn-gc",
            f"""
import pathlib, subprocess, sys, time
mode = sys.argv[1] if len(sys.argv) > 1 else "hold"
pf = pathlib.Path({str(gc_pid_file)!r})
subprocess.Popen([sys.executable, {str(gc_script)!r}, mode],
                 start_new_session=True, stdin=subprocess.DEVNULL)
dl = time.monotonic() + 5
while not pf.is_file() and time.monotonic() < dl:
    time.sleep(0.02)
print('{{"partial": true}}', flush=True)
sys.exit(0)
""",
        )
        child_env = {
            "PATH": f"{self.bin_dir}:{Path(sys.executable).parent}:/usr/bin:/bin",
            "HOME": str(self.root / "isolated-home"),
            "TMPDIR": str(self.tmp_root),
            "PYTHONDONTWRITEBYTECODE": "1",
        }
        (self.root / "isolated-home").mkdir(exist_ok=True)
        for mode in ("hold", "flood"):
            with self.subTest(mode=mode):
                gc_pid_file.unlink(missing_ok=True)
                fds_before = len(os.listdir("/dev/fd"))
                threads_before = threading.active_count()
                out_buf = io.BytesIO()
                try:
                    with self.assertRaises(mod.LauncherError) as err:
                        mod.run_forwarded_command([str(spawner), mode], child_env, stdout_destination=out_buf)
                    self.assertEqual(err.exception.exit_code, 125)
                    self.assertEqual(len(os.listdir("/dev/fd")), fds_before)
                    self.assertEqual(threading.active_count(), threads_before)
                finally:
                    if gc_pid_file.is_file():
                        os.kill(int(gc_pid_file.read_text(encoding="utf-8").strip()), signal.SIGKILL)

        # Helper build receipt must not suffer background write-after-close after drain timeout.
        gc_pid_file.unlink(missing_ok=True)
        try:
            with self.assertRaises(mod.LauncherError) as err:
                mod.build_helper_binaries(str(spawner), [(None, "pkg", "bin", [])], child_env, ["late"])
            self.assertEqual(err.exception.exit_code, 125)
            self.assertEqual(threading.active_count(), threads_before)
        finally:
            if gc_pid_file.is_file():
                os.kill(int(gc_pid_file.read_text(encoding="utf-8").strip()), signal.SIGKILL)

    def test_stream_errors_short_write_signal_windows_and_release_short_flag(self):
        mod = self._load_runner_module()

        class FailingStream:
            def __init__(self, items):
                self._items = list(items)
                self.closed = False

            def readline(self):
                if self._items:
                    item = self._items.pop(0)
                    if isinstance(item, BaseException):
                        raise item
                    return item
                return b""

            def close(self):
                self.closed = True

        class ShortWriteDest:
            def __init__(self):
                self.buf = bytearray()

            def write(self, data):
                chunk = bytes(data[:16])
                self.buf.extend(chunk)
                return len(chunk)

            def flush(self):
                pass

        class FailingDest:
            def __init__(self):
                self.calls = 0

            def write(self, data):
                self.calls += 1
                if self.calls >= 2:
                    raise OSError("simulated destination write error")
                return len(data)

            def flush(self):
                pass

        class FakeProc:
            def __init__(self, stdout, stderr, rc=0):
                self.pid = 999991
                self.stdout = stdout
                self.stderr = stderr
                self.returncode = rc

            def wait(self, timeout=None):
                return self.returncode

            def poll(self):
                return self.returncode

        # Mid-stream read OSError, missing stdout, and destination write OSError all fail with 125.
        for label, fp, dest in (
            ("read_error", FakeProc(FailingStream([b'{"first":1}\n', OSError("read boom")]), FailingStream([])), io.BytesIO()),
            ("none_stdout", FakeProc(None, FailingStream([])), io.BytesIO()),
            ("write_error", FakeProc(FailingStream([b'{"a":1}\n', b'{"b":2}\n']), FailingStream([])), FailingDest()),
        ):
            with self.subTest(stream_case=label):
                with patch.object(mod.subprocess, "Popen", return_value=fp), \
                     patch.object(mod, "terminate_process_group"), \
                     patch.object(mod, "diag"):
                    with self.assertRaises(mod.LauncherError) as err:
                        mod.run_forwarded_command(["cargo", "nextest", "run"], {}, stdout_destination=dest)
                self.assertEqual(err.exception.exit_code, 125)

        class NoProgress:
            def __init__(self, outcome):
                self.outcome = outcome
            def write(self, data):
                return self.outcome
            def flush(self):
                pass

        for outcome in (0, None):
            with self.subTest(outcome=outcome):
                with self.assertRaisesRegex(OSError, "no write progress"):
                    mod._write_all(NoProgress(outcome), b"complete receipt")

        # Partial writes loop until the full receipt line is delivered intact.
        payload = b'{"type":"test","event":"ok","name":"suite::bin$short_write_regression_check","exec_time":0.123456789}\n'
        short_dest = ShortWriteDest()
        fp = FakeProc(FailingStream([payload]), FailingStream([]))
        with patch.object(mod.subprocess, "Popen", return_value=fp), patch.object(mod, "terminate_process_group"):
            rc = mod.run_forwarded_command(["cargo", "nextest", "run"], {}, stdout_destination=short_dest)
        self.assertEqual(rc, 0)
        self.assertEqual(bytes(short_dest.buf), payload)

        # Signal-killed child normalizes to POSIX 128 + signum.
        sigkill_cargo = write_script(self.bin_dir / "sigkill-cargo", "import os, signal; os.kill(os.getpid(), signal.SIGKILL)\n")
        res = self.run_launcher([str(sigkill_cargo), "nextest", "run"])
        self.assertEqual(res.returncode, 137)

        # SignalStop arriving between Popen and pump thread startup still kills proc and closes pipes.
        fds_before = len(os.listdir("/dev/fd"))
        captured = {}
        orig_popen = mod.subprocess.Popen

        def capture_popen(*args, **kwargs):
            proc = orig_popen(*args, **kwargs)
            captured["proc"] = proc
            return proc

        def raise_on_start(_self):
            raise mod.SignalStop(signal.SIGTERM)

        with patch.object(mod.subprocess, "Popen", side_effect=capture_popen), \
             patch.object(threading.Thread, "start", raise_on_start):
            with self.assertRaises(mod.SignalStop):
                mod.run_forwarded_command([sys.executable, "-c", "import time; time.sleep(20)"],
                                          {"PATH": "/usr/bin:/bin", "PYTHONDONTWRITEBYTECODE": "1"})
        proc = captured["proc"]
        self.assertIsNotNone(proc.poll())
        self.assertTrue(proc.stdout.closed and proc.stderr.closed)
        self.assertEqual(len(os.listdir("/dev/fd")), fds_before)

        # Signal arriving on entry to main() finally still executes mongo.stop().
        stop_called = []

        class FakeMongo:
            secrets = ()

            def preflight(self):
                pass

            def start(self):
                return "mongodb://127.0.0.1:27017/admin"

            def stop(self):
                stop_called.append(True)
                return True

        normal_stop = FakeMongo.stop

        def stop_with_signal(fixture):
            os.kill(os.getpid(), signal.SIGTERM)
            return normal_stop(fixture)

        with patch.dict(os.environ, self.base_env(), clear=True), \
             patch.object(mod, "DockerMongoFixture", return_value=FakeMongo()), \
             patch.object(FakeMongo, "stop", stop_with_signal), \
             patch.object(mod, "run_forwarded_command", return_value=0):
            rc = mod.main(["integration-runner", str(self.cargo), "nextest", "run"])
        self.assertEqual(rc, 143)
        self.assertEqual(stop_called, [True])

        # EPERM on SIGTERM killpg falls back to proc.terminate() while proc is still alive.
        mock_proc = MagicMock()
        mock_proc.pid = 999997
        mock_proc.poll.side_effect = [None, 0, 0]

        def eperm_term(_pid, sig):
            if sig == signal.SIGTERM:
                raise PermissionError("EPERM")
            raise ProcessLookupError()

        with patch.object(mod.os, "killpg", side_effect=eperm_term), patch.object(mod.time, "sleep"):
            mod.terminate_process_group(mock_proc, grace_seconds=1.0)
        mock_proc.terminate.assert_called_once_with()

        # Short -r release flag forwards --release to helper builds.
        self.assertEqual(
            mod.helper_build_options(["cargo", "nextest", "run", "-r"], exact_sources=True),
            ["--release"],
        )

    def test_term_interrupts_docker_start_and_readiness(self):
        marker = self.root / "backend-ready"
        launcher = self.runner
        for stage in ("create", "readiness", "absent"):
            with self.subTest(stage=stage):
                marker.unlink(missing_ok=True)
                docker = write_script(
                    self.root / f"docker-{stage}",
                    f"""
import os, pathlib, sys, time
args = sys.argv[1:]
state = pathlib.Path({str(self.root / "backend-state")!r})
marker = pathlib.Path({str(marker)!r})
def ready():
    temp = marker.with_suffix(".tmp")
    temp.write_text(str(os.getpid()))
    temp.rename(marker)
if args[0] == 'run':
    if {stage!r} != 'absent':
        state.write_text(args[args.index('--name') + 1])
    if {stage!r} != 'readiness':
        ready()
        time.sleep(45)
elif args[0] == 'exec':
    ready()
    time.sleep(1)
    sys.exit(1)
elif args[:2] == ['container', 'ls'] and state.exists():
    print(state.read_text())
elif args[0] == 'inspect':
    print(state.read_text().removeprefix('cma-it-mongo-'))
elif args[0] == 'rm':
    state.unlink()
""",
                )
                with subprocess.Popen(
                    [launcher, self.cargo, "nextest", "run"], cwd=self.work_dir,
                    env=dict(self.base_env(), CMA_INTEGRATION_DOCKER=str(docker), CMA_INTEGRATION_MONGO_TIMEOUT="600"),
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                ) as proc:
                    try:
                        deadline = time.monotonic() + 8
                        while not marker.is_file():
                            self.assertIsNone(proc.poll(), "launcher quit before readiness")
                            self.assertLess(time.monotonic(), deadline)
                            time.sleep(0.02)
                        pid = int(marker.read_text())
                        before = time.monotonic()
                        proc.send_signal(signal.SIGTERM)
                        out, err = proc.communicate(timeout=7)
                        self.assertLess(time.monotonic() - before, 7)
                    finally:
                        if proc.poll() is None:
                            proc.kill()
                            proc.wait(timeout=3)
                self.assertEqual(out, b"")
                self.assertEqual(proc.returncode, 125 if stage == "absent" else 143, err)
                if stage == "absent":
                    self.assertIn(b"Could not verify disposable MongoDB cleanup", err)
                with self.assertRaises(ProcessLookupError):
                    os.kill(pid, 0)
                self.assertFalse((self.root / "backend-state").exists())
                self.assertEqual(list(self.tmp_root.iterdir()), [])
                self.assertEqual(self.read_jsonl("cargo.jsonl"), [])

    def test_wedged_real_stdout_and_stderr_do_not_block_cleanup(self):
        # Use external pipes with no reader draining them. The launcher must
        # stop both forwarding threads, remove the mock service and exit.
        program = write_script(
            self.root / "blocked-sinks-output",
            f"import os, pathlib; pathlib.Path({str(self.state_dir / 'blocked-ready')!r}).touch(); "
            "os.write(1, b'o' * 131072); os.write(2, b'e' * 131072)",
        )
        pipes = (os.pipe(), os.pipe())
        try:
            for read_fd, write_fd in pipes:
                os.set_blocking(write_fd, False)
                try:
                    while True:
                        os.write(write_fd, b"f" * 4096)
                except BlockingIOError:
                    pass
                os.set_blocking(write_fd, True)
            before = time.monotonic()
            with subprocess.Popen(
                [self.runner, program, "nextest", "run"], cwd=self.work_dir,
                env=self.base_env(), stdout=pipes[0][1], stderr=pipes[1][1],
            ) as proc:
                try:
                    deadline = time.monotonic() + 5
                    state = self.state_dir / "containers.json"
                    while not (self.state_dir / "blocked-ready").is_file():
                        self.assertIsNone(proc.poll(), "launcher quit before producing output")
                        self.assertLess(time.monotonic(), deadline)
                        time.sleep(0.02)
                    time.sleep(0.1)
                    proc.send_signal(signal.SIGTERM)
                    self.assertEqual(proc.wait(timeout=13), 143)
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=3)
            self.assertLess(time.monotonic() - before, 13)
            self.assertTrue(all(os.get_blocking(write_fd) for _, write_fd in pipes))
            self.assertEqual(json.loads(state.read_text()), {})
            self.assertEqual(list(self.tmp_root.iterdir()), [])
        finally:
            for pipe in pipes:
                for fd in pipe:
                    os.close(fd)

    def test_runs_under_system_python_if_available(self):
        system_py = Path("/usr/bin/python3")
        if not system_py.is_file():
            self.skipTest("/usr/bin/python3 not present")
        (self.state_dir / "cargo-config.json").write_text(
            json.dumps({"stdout": '{"ok":true}\n', "exit_code": 0}), encoding="utf-8"
        )
        res = self.run_launcher([str(self.cargo), "nextest", "run"], interpreter=str(system_py))
        self.assertEqual(res.returncode, 0, res.stderr.decode("utf-8", errors="replace"))
        self.assertEqual(res.stdout, b'{"ok":true}\n')
        self.assertEqual(list(self.tmp_root.iterdir()), [])

if __name__ == "__main__":
    unittest.main()
