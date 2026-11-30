"""Coordinate the usage shadow drill with a supplied NyxID test executable."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
import uuid


CASE = "store::sandbox_usage_export::shadow_drill::real_receiver_child"
REPLICA = "cma_shadow_drill"
DEFAULT_IMAGE = "mongo:8.0.13"


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def digest(path):
    with path.open("rb") as source:
        checksum = hashlib.sha256()
        for block in iter(lambda: source.read(1024 * 1024), b""):
            checksum.update(block)
        return checksum.hexdigest()


def binary(pin):
    path = Path(pin["binary"]).resolve(strict=True)
    if digest(path) != pin["binary_sha256"]:
        raise ValueError("test executable digest differs from the build receipt")
    for key, length in (("source_sha", 40), ("lock_sha256", 64), ("fixture_sha256", 64)):
        if not re.fullmatch(f"[0-9a-f]{{{length}}}", pin[key]):
            raise ValueError(f"invalid build receipt field {key}")
    return path


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def wait_for(readiness, name):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        result = readiness()
        if result:
            return result
        time.sleep(0.05)
    raise RuntimeError(f"timeout waiting for {name}")


class Drill:
    def __init__(self, scratch):
        self.scratch = scratch
        self.name = f"cma-usage-shadow-{uuid.uuid4().hex[:12]}"
        self.children = []
        # Neither child receives application credentials, proxy settings or feature flags.
        self.env = {name: os.environ[name] for name in ("PATH", "TMPDIR") if name in os.environ}
        self.env.update(CMA_SHADOW_DRILL_DIR=str(scratch), RUST_MIN_STACK="33554432")

    def start_mongo(self):
        subprocess.run([
            "docker", "run", "--rm", "--detach", "--pull=never", "--name", self.name,
            "--publish", "127.0.0.1::27017", DEFAULT_IMAGE, "--replSet", REPLICA,
        ], check=True, capture_output=True, timeout=20)
        wait_for(lambda: self.mongo("db.adminCommand({ping:1}).ok") == "1", "MongoDB")
        initiation = f'rs.initiate({{_id:"{REPLICA}",members:[{{_id:0,host:"127.0.0.1:27017"}}]}}).ok'
        require(self.mongo(initiation) == "1", "cannot initialize disposable replica set")
        wait_for(lambda: self.mongo("db.hello().isWritablePrimary") == "true", "MongoDB primary")
        address = subprocess.check_output(["docker", "port", self.name, "27017/tcp"], text=True, timeout=10).strip()
        require(re.fullmatch(r"127\.0\.0\.1:\d+", address), "MongoDB must publish only to loopback")
        self.env.update(
            CMA_SHADOW_DRILL_MONGO=f"mongodb://{address}/?directConnection=true&replicaSet={REPLICA}",
            CMA_SHADOW_DRILL_RECEIVER_DB=f"cma_shadow_receiver_{uuid.uuid4().hex[:12]}",
        )

    def mongo(self, command):
        result = subprocess.run(["docker", "exec", self.name, "mongosh", "--quiet", "--eval", command],
                                capture_output=True, text=True, timeout=8)
        return result.stdout.strip() if result.returncode == 0 else ""

    def start(self, binary_path, case, phase, extra):
        log = self.scratch / f"{phase}.log"
        with log.open("xb") as output:
            process = subprocess.Popen([binary_path, "--exact", "--ignored", "--test-threads=1", case],
                                       env={**self.env, **extra}, stdout=output, stderr=subprocess.STDOUT)
        self.children.append(process)
        return process, log

    def stop(self):
        for process in self.children:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=10)
        owned = subprocess.check_output(["docker", "ps", "-aq", "--filter", f"name=^/{self.name}$"],
                                        text=True, timeout=10).strip()
        if owned:
            subprocess.run(["docker", "rm", "-f", self.name], check=True, capture_output=True, timeout=20)

    def result(self, name, process):
        path = self.scratch / name

        def exists():
            require(process.poll() is None, f"child exited before writing {name}")
            return path.exists()

        wait_for(exists, name)
        return read(path)

    def sender(self, path, phase, receiver=None):
        extra = {"CMA_SHADOW_DRILL_PHASE": phase}
        if receiver:
            extra.update(CMA_SHADOW_DRILL_RECEIVER=receiver["base"], CMA_SHADOW_DRILL_BEARER=receiver["bearer"])
        return self.start(path, CASE, f"sender-{phase}", extra)

    def receiver(self, path, case, phase, bind):
        (self.scratch / "ready.json").unlink(missing_ok=True)
        process, log = self.start(path, case, f"receiver-{phase}", {
            "CMA_SHADOW_DRILL_PHASE": phase, "CMA_SHADOW_DRILL_RECEIVER_BIND": bind,
        })
        ready = self.result("ready.json", process)
        endpoint = urlsplit(ready["base"])
        require(endpoint.scheme == "http" and endpoint.hostname == "127.0.0.1" and endpoint.port,
                "receiver must listen on loopback")
        return process, log, ready


def completed(child):
    process, log = child
    code = process.wait(timeout=90)
    if code != 0 and log.stem == "sender-seed":
        raise RuntimeError(log.read_text(encoding="utf-8"))
    require(code == 0, f"{log.stem} failed")
    require("1 passed; 0 failed; 0 ignored" in log.read_text(encoding="utf-8"),
            f"{log.stem} did not execute exactly one test")


def kill(process):
    require(process.poll() is None, "child exited before the interruption")
    process.kill()
    process.wait(timeout=10)


def exercise(drill, sender, receiver, receiver_case):
    completed(drill.sender(sender, "seed"))
    manifest = read(drill.scratch / "manifest.json")
    first, _, ready = drill.receiver(receiver, receiver_case, "interrupt", "127.0.0.1:0")
    interrupted, _ = drill.sender(sender, "interrupt", ready)
    original = drill.result("committed.json", interrupted)
    kill(interrupted)
    kill(first)
    completed(drill.sender(sender, "observe"))
    pending = read(drill.scratch / "pending.json")
    require(pending["event_id"] == original["event_id"], "remote commit and local pending attempt differ")

    second, log, restored = drill.receiver(receiver, receiver_case, "recover", urlsplit(ready["base"]).netloc)
    require(restored["base"] == ready["base"], "restart changed the delivery destination")
    completed(drill.sender(sender, "recover", restored))
    require(read(drill.scratch / "recovered.json") == original, "recovery changed the original receipt")
    completed(drill.sender(sender, "deliver", restored))
    (drill.scratch / "stop").touch()
    completed((second, log))

    observed = read(drill.scratch / "receiver.json")
    expected = {event["id"] for event in manifest["events"]}
    require(observed["delivery_posts"] == dict.fromkeys(expected, 1), "original delivery repeated or lost a POST")
    expected_wallets = dict(zip(manifest["owners"][:3], ("positive", "absent", "zero")))
    require(observed["wallet_preconditions"] == expected_wallets, "receiver wallet preconditions were not established")
    require(observed["retained_owner"] == manifest["owners"][3] and observed["retired_owner"] == manifest["owners"][4],
            "receiver historical cohort evidence is incomplete")
    require(observed["receipts"] == read(drill.scratch / "receipts.json"), "sender and receiver receipts differ")
    require(observed["validated_streams"] == len({event["stream"] for event in manifest["events"]}),
            "some streams did not reach their validated heads")
    require(observed["provider_calls"] == 0 and observed["financial_writes"] == 0,
            "shadow usage caused a financial effect")
    require(observed["priced_shadow_minutes"] > 0, "no usage reached shadow pricing")
    for field in ("duplicate_replay", "cursor_hole", "replacement", "completeness_recovery"):
        require(observed[field] is True, f"missing receiver scenario {field}")
    return {"owners": len(manifest["owners"]), "events": len(expected),
            "provider_calls": observed["provider_calls"], "financial_writes": observed["financial_writes"],
            "priced_shadow_minutes": observed["priced_shadow_minutes"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "Build receipt JSON supplies cma and nyxid records with binary, binary_sha256, source_sha, "
        "lock_sha256 and fixture_sha256. NyxID also supplies test. The receiver test writes ready.json, "
        "committed.json and receiver.json to CMA_SHADOW_DRILL_DIR. The final receipt is redacted of credentials."
    ))
    parser.add_argument("build_receipt", type=Path)
    parser.add_argument("result", type=Path)
    parser.add_argument("--seed-only", action="store_true", help="exercise just the CMA source fixture")
    args = parser.parse_args()
    pins = read(args.build_receipt)
    sender = binary(pins["cma"])
    receiver = None if args.seed_only else binary(pins["nyxid"])
    with tempfile.TemporaryDirectory(prefix="cma-usage-shadow-") as temporary:
        drill = Drill(Path(temporary))
        try:
            drill.start_mongo()
            if args.seed_only:
                completed(drill.sender(sender, "seed"))
                run = {"status": "seed_only", "events": len(read(drill.scratch / "manifest.json")["events"])}
            else:
                run = {"status": "passed", **exercise(drill, sender, receiver, pins["nyxid"]["test"])}
        finally:
            drill.stop()
    fields = ("binary_sha256", "source_sha", "lock_sha256", "fixture_sha256")
    run["builds"] = {name: {key: pins[name][key] for key in fields}
                     for name in (("cma",) if args.seed_only else ("cma", "nyxid"))}
    with args.result.open("x", encoding="utf-8") as output:
        json.dump(run, output, indent=2)


if __name__ == "__main__":
    main()
