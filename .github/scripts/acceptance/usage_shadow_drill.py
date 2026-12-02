"""Coordinate the usage shadow drill with a supplied NyxID test executable."""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
from urllib.error import HTTPError
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener
import uuid

from usage_shadow_evidence import require, verify_delivery, verify_finance, verify_historical_scope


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


def binary(pin, expected_source, expected_base=None):
    source = Path(pin["source"]).resolve(strict=True)
    actual_source = subprocess.check_output(["git", "-C", source, "rev-parse", "HEAD"], text=True).strip()
    require(actual_source == expected_source == pin["source_sha"], "unexpected source revision")
    require(not subprocess.check_output(["git", "-C", source, "status", "--porcelain", "--untracked-files=no"]),
            "build source has tracked changes")
    require(pin["toolchain"] and pin["build_command"], "build provenance lacks its command or toolchain")
    files = pin["fixtures"]
    require(bool(files), "build receipt is missing fixture inputs")

    if expected_base is not None:
        parent = subprocess.check_output(["git", "-C", source, "rev-parse", "HEAD^"], text=True).strip()
        require(parent == expected_base == pin["base_sha"], "receiver fixture has the wrong base revision")
        modified = subprocess.check_output(
            ["git", "-C", source, "diff", "--name-only", parent, "HEAD"], text=True,
        ).splitlines()
        require(set(files) == set(modified), "receiver build receipt omits a fixture change")

    def source_file(relative):
        path = (source / relative).resolve(strict=True)
        require(path.is_relative_to(source), "build input is outside the source tree")
        return path
    require(digest(source_file(pin["lockfile"])) == pin["lock_sha256"], "lockfile digest differs from the build receipt")
    for relative, expected in files.items():
        require(digest(source_file(relative)) == expected, "fixture digest differs from the build receipt")
    path = Path(pin["binary"]).resolve(strict=True)
    require(path.is_file() and os.access(path, os.X_OK), "build receipt must identify an executable file")
    require(digest(path) == pin["binary_sha256"], "test executable digest differs from the build receipt")
    return path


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
        self.stages = {}
        self.readiness = []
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
        self.stages[phase] = process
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
        return {"children_exited": all(child.poll() is not None for child in self.children), "container_removed": True}

    def result(self, name, process):
        path = self.scratch / name

        def exists():
            require(process.poll() is None, f"child exited before writing {name}")
            return path.exists()

        wait_for(exists, name)
        return read(path)

    def sender(self, path, phase, receiver=None, statement=None, index=None):
        extra = {"CMA_SHADOW_DRILL_PHASE": phase}
        if receiver:
            extra.update(CMA_SHADOW_DRILL_RECEIVER=receiver["base"], CMA_SHADOW_DRILL_BEARER=receiver["bearer"])
        if statement:
            extra["CMA_SHADOW_DRILL_STATEMENT"] = statement
        label = f"sender-{phase}" if index is None else f"sender-{phase}-{index}"
        return self.start(path, CASE, label, extra)

    def receiver(self, path, case, phase, bind):
        (self.scratch / "ready.json").unlink(missing_ok=True)
        process, log = self.start(path, case, f"receiver-{phase}", {
            "CMA_SHADOW_DRILL_PHASE": phase, "CMA_SHADOW_DRILL_RECEIVER_BIND": bind,
        })
        ready = self.result("ready.json", process)
        endpoint = urlsplit(ready["base"])
        require(endpoint.scheme == "http" and endpoint.hostname == "127.0.0.1" and endpoint.port,
                "receiver must listen on loopback")
        self.readiness.append({"phase": phase, "loopback": True})
        return process, log, ready

    def export(self, destination):
        names = ("manifest.json", "committed.json", "pending.json", "recovered.json",
                 "receipts.json", "statements.json", "receiver.json", "http-scenarios.json",
                 "provider.json", "provider-interrupt.json", "finance-restart.json",
                 "cursor-hole.json", "statement-superseded.json")
        for name in names:
            path = self.scratch / name
            if path.is_file():
                write_json(destination / name, read(path))
        for path in self.scratch.glob("statement-*.json"):
            if re.fullmatch(r"statement-(?:[0-9a-f-]{36}-\d+|observation-[0-3])\.json", path.name):
                write_json(destination / path.name, read(path))
        stages = {}
        for phase, process in self.stages.items():
            output = (self.scratch / f"{phase}.log").read_text(encoding="utf-8", errors="replace")
            # Retain only the test runner's status lines. Fixture output may contain credentials.
            stages[phase] = {"exit_code": process.poll(), "status": [line for line in output.splitlines()
                              if re.fullmatch(r"running \d+ tests?|test result: (ok|FAILED)\. [0-9a-z; .]+", line)]}
        write_json(destination / "stages.json", {"stages": stages, "receiver_readiness": self.readiness})


def write_json(path, value):
    with path.open("x", encoding="utf-8") as output:
        json.dump(value, output, indent=2)


def write_status(destination, run):
    # Expose a verdict only after serialization and close have succeeded.
    output = tempfile.NamedTemporaryFile(
        mode="w", encoding="utf-8", dir=destination, prefix=".status-", delete=False,
    )
    pending = Path(output.name)
    try:
        with output:
            json.dump(run, output, indent=2)
        pending.replace(destination / "status.json")
    except BaseException:
        pending.unlink(missing_ok=True)
        raise


@contextmanager
def record_failure(run, stage):
    try:
        yield
    except BaseException:
        # Keep diagnostics useful without exporting exception text.
        run["failed_stages"].append(stage)
        raise


def completed(child):
    process, log = child
    code = process.wait(timeout=90)
    require(code == 0, f"{log.stem} failed")
    require("1 passed; 0 failed; 0 ignored" in log.read_text(encoding="utf-8"),
            f"{log.stem} did not execute exactly one test")


def kill(process):
    require(process.poll() is None, "child exited before the interruption")
    process.kill()
    process.wait(timeout=10)


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        return None


def request(receiver, endpoint, payload=None):
    headers = {"Authorization": "Bearer " + receiver["bearer"]}
    if payload is not None:
        headers.update({"Content-Type": "application/json", "X-Shadow-Drill-Replay": "1"})
        payload = payload.encode()
    opener = build_opener(ProxyHandler({}), NoRedirect())
    try:
        with opener.open(Request(receiver["base"] + endpoint, data=payload, headers=headers), timeout=10) as response:
            return response.status, json.load(response)
    except HTTPError as error:
        with error:
            return error.code, json.load(error)


def statement_order(drill, manifest, sender, receiver):
    by_digest = {row["digest"]: row for row in manifest["statements"]}
    third = next(row for row in by_digest.values() if json.loads(row["canonical"])["revision"] == "3")
    second = by_digest[json.loads(third["canonical"])["previous_statement_digest"]]
    first = by_digest[json.loads(second["canonical"])["previous_statement_digest"]]
    stages = []

    def attempt(index, statement, generation, status):
        key = statement["id"]
        completed(drill.sender(sender, "statement", receiver, statement=key, index=index))
        result = read(drill.scratch / f"statement-{key}-{generation}.json")
        require(result["digest"] == statement["digest"] and result["status"] == status,
                f"unexpected statement outcome at delivery step {index + 1}")
        observed_status, observation = request(receiver, f"usage-completeness/{key}")
        require(observed_status == (200 if status == "accepted" else 404), "statement custody differs from sender")
        if status == "accepted":
            require(observation["receipt"] == result["receipt"], "sender statement receipt changed")
        stage = {"id": key, "attempt": result, "receiver": observation if observed_status == 200 else None}
        write_json(drill.scratch / f"statement-observation-{index}.json", stage)
        stages.append(stage)

    completed(drill.sender(sender, "initial", receiver))
    attempt(0, first, 0, "accepted")
    require(stages[0]["receiver"]["validation"]["status"] == "validated", "initial statement did not validate")
    completed(drill.sender(sender, "events", receiver))
    status, superseded = request(receiver, f"usage-completeness/{first['id']}")
    require(status == 200 and superseded["validation"]["status"] == "superseded",
            "correction did not supersede the original statement")
    require(superseded["receipt"] == stages[0]["receiver"]["receipt"], "superseding changed original receipt")
    write_json(drill.scratch / "statement-superseded.json", superseded)
    attempt(1, third, 0, "pending")
    wrong = json.loads(third["canonical"])
    wrong["previous_statement_digest"] = first["digest"]
    status, error = request(receiver, "usage-completeness", json.dumps(wrong))
    # The missing immediate predecessor takes priority over a different digest.
    require(status == 409 and error["error"] == "statement_predecessor_missing",
            "a missing statement predecessor did not defer the submission")
    attempt(2, second, 0, "accepted")
    status, error = request(receiver, "usage-completeness", json.dumps(wrong))
    require(status == 409 and error["error"] == "conflict"
            and error["message"] == "Conflict: statement_predecessor_changed",
            "a wrong statement predecessor did not conflict")
    attempt(3, third, 1, "accepted")
    require(stages[-1]["receiver"]["validation"]["status"] == "validated", "final statement did not validate")
    return {"attempts": stages, "superseded": superseded, "wrong_predecessor_status": status,
            "wrong_predecessor_error": error}


def leave_event_hole(manifest, receiver):
    events = [row for row in manifest["events"] if row["owner"] == manifest["owners"][1]]
    opening, gap, future = events[:3]
    require([row["sequence"] for row in events[:3]] == [1, 2, 3], "sparse custody needs three events")
    status, submitted = request(receiver, "usage-events", future["canonical"])
    require(status == 201 and submitted["processing"]["validation_status"] == "pending",
            "out-of-order event was not held pending")
    status, sparse = request(receiver, f"usage-cursors/{opening['stream']}")
    require(status == 200 and sparse["highest_received_sequence"] == "3", "highest receipt failed to retain the hole")
    require(sparse["contiguous_custody_sequence"] == sparse["contiguous_validated_sequence"] == "1",
            "receiver advanced a contiguous cursor across the hole")
    require(sparse["custody_chain_head"] == sparse["validated_chain_head"] == opening["digest"],
            "sparse custody has the wrong prefix digest")
    require(sparse["missing_ranges"] == [{"first": "2", "last": "2"}], "receiver reported the wrong sequence hole")
    status, _ = request(receiver, f"usage-receipts/{gap['id']}")
    require(status == 404, "cursor obscured a missing event receipt")
    return future, {"sparse": sparse, "pending": submitted, "missing_receipt": gap["id"]}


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
    future, hole = leave_event_hole(manifest, restored)
    write_json(drill.scratch / "cursor-hole.json", hole)
    statement_evidence = statement_order(drill, manifest, sender, restored)
    status, repaired = request(restored, f"usage-receipts/{future['id']}")
    require(status == 200 and repaired["processing"]["validation_status"] == "validated",
            "filling the hole did not promote the event")
    require(repaired["receipt"] == hole["pending"]["receipt"], "promotion changed the event receipt")
    original_event = next(event for event in manifest["events"] if event["id"] == original["event_id"])
    status, replay = request(restored, "usage-events", original_event["canonical"])
    require(status == 200 and replay["receipt"] == original, "exact replay did not recover the same receipt")
    write_json(drill.scratch / "http-scenarios.json", {
        "hole": {**hole, "repaired": repaired}, "statements": statement_evidence, "replay": replay,
    })
    completed(drill.sender(sender, "deliver", restored))
    (drill.scratch / "stop").touch()
    completed((second, log))

    observed = read(drill.scratch / "receiver.json")
    statements = read(drill.scratch / "statements.json")
    verify_historical_scope(manifest, statements)
    streams = verify_delivery(
        manifest, observed, read(drill.scratch / "receipts.json"), statements,
        read(drill.scratch / "http-scenarios.json"),
    )
    verify_finance(
        manifest, observed["finance"], read(drill.scratch / "finance-restart.json"),
        [read(drill.scratch / phase) for phase in ("provider-interrupt.json", "provider.json")],
    )
    return {"owners": len(manifest["owners"]), "events": len(manifest["events"]),
            "statements": len(statements["originals"]), "streams": streams}


def run_drill(drill, sender, receiver, receiver_case, destination, run):
    try:
        with record_failure(run, "exercise"):
            drill.start_mongo()
            if receiver is None:
                completed(drill.sender(sender, "seed"))
                manifest = read(drill.scratch / "manifest.json")
                run.update(events=len(manifest["events"]), statements=len(manifest["statements"]))
            else:
                run.update(exercise(drill, sender, receiver, receiver_case))
    except BaseException:
        run["last_started_stage"] = next(reversed(drill.stages), "mongo")
        raise
    finally:
        try:
            with record_failure(run, "cleanup"):
                cleanup = drill.stop()
                run["cleanup"] = cleanup
                require(cleanup["children_exited"] is True and cleanup["container_removed"] is True,
                        "drill cleanup is incomplete")
                run["cleanup_completed"] = True
        finally:
            with record_failure(run, "export"):
                drill.export(destination)
                run["evidence_exported"] = True


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "Build receipt JSON supplies cma and nyxid records with source, source_sha, binary, binary_sha256, "
        "lockfile, lock_sha256, build_command, toolchain, and a fixtures map of source-relative paths to digests. "
        "NyxID also supplies base_sha and test. The single receiver fixture commit must identify every changed file."
    ))
    parser.add_argument("build_receipt", type=Path)
    parser.add_argument("evidence", type=Path, help="new directory for the synthetic manifest and phase receipts")
    parser.add_argument("--cma-sha", required=True)
    parser.add_argument("--nyxid-sha")
    parser.add_argument("--nyxid-base")
    parser.add_argument("--seed-only", action="store_true", help="exercise just the CMA source fixture")
    args = parser.parse_args()
    if not args.seed_only and not (args.nyxid_sha and args.nyxid_base):
        parser.error("a paired drill requires both --nyxid-sha and --nyxid-base")
    pins = read(args.build_receipt)
    sender = binary(pins["cma"], args.cma_sha)
    receiver = None if args.seed_only else binary(pins["nyxid"], args.nyxid_sha, args.nyxid_base)
    receiver_case = None if args.seed_only else pins["nyxid"]["test"]
    args.evidence.mkdir(mode=0o700)
    fields = ("binary_sha256", "source_sha", "base_sha", "lock_sha256", "fixtures", "build_command", "toolchain")
    names = ("cma",) if args.seed_only else ("cma", "nyxid")
    run = {
        "status": "incomplete",
        "failed_stages": [],
        "cleanup_completed": False,
        "evidence_exported": False,
        "builds": {name: {key: pins[name][key] for key in fields if key in pins[name]} for name in names},
    }
    try:
        with record_failure(run, "setup"):
            scratch = tempfile.TemporaryDirectory(prefix="cma-usage-shadow-")
        try:
            with record_failure(run, "setup"):
                drill = Drill(Path(scratch.name))
            run_drill(drill, sender, receiver, receiver_case, args.evidence, run)
        finally:
            with record_failure(run, "scratch_cleanup"):
                scratch.cleanup()
        run["status"] = "seed_only" if args.seed_only else "passed"
    finally:
        write_status(args.evidence, run)


if __name__ == "__main__":
    main()
