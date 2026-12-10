"""Check first-attempt Web asset availability at the edge."""

import argparse
from collections import Counter
from concurrent.futures import as_completed, ThreadPoolExecutor
from functools import partial
import http.client
import json
import math
from pathlib import Path
from threading import Event
import time

from staging_cd_common import Refusal, matches, require
from staging_cd_receipts import sha256
from staging_cd_web_continuity import ASSET, HASH, immutable_image
from staging_cd_web_rollout_preflight import read


CATALOG_LIMIT = 2 * 1024**2
ASSET_LIMIT = 2 * 1024**3


def observation(error, assertion, status=None, byte_delta=None):
    error.smoke_observation = (assertion, status, byte_delta)
    return error


def validate_catalog(catalog, digest):
    require(isinstance(catalog, dict) and catalog and matches(HASH, digest),
            "Web asset catalog is missing or malformed")
    require(all(isinstance(name, str) and matches(ASSET, "/assets/" + name) and isinstance(asset, dict)
                and set(asset) == {"bytes", "sha256"}
                and type(asset["bytes"]) is int and 0 <= asset["bytes"] <= ASSET_LIMIT
                and matches(HASH, asset["sha256"]) for name, asset in catalog.items()),
            "Web asset catalog entry is malformed")
    require(sha256(catalog) == digest, "Web asset catalog does not match its release digest")


def remaining(deadline):
    seconds = deadline - time.monotonic()
    if seconds <= 0:
        raise observation(
            Refusal("Web prepare availability deadline expired"), "smoke_web_prepare_deadline", "timeout"
        )
    return seconds


def probe(origin, entry, *, deadline, fetch, started):
    name, asset = entry
    path = "/assets/" + name
    observed = []
    timeout = min(10, deadline - time.monotonic())
    if timeout <= 0:
        return None
    started.set()
    delta = None
    try:
        status, _, _, body = fetch(origin, path, evidence=observed, timeout=timeout,
                                   response_limit=asset["bytes"])
        result = "ok"
        if status != 200:
            result = "http-error"
        elif len(body) != asset["bytes"] or observed[0]["body_sha256"] != asset["sha256"]:
            result = "asset-mismatch"
            delta = len(body) - asset["bytes"]
    except Refusal:
        result = "invalid-response"
    except TimeoutError:
        result = "transport-error"
        return (observed[0] if observed else {"path": path}) | {
            "result": result, "expected_sha256": asset["sha256"], "timeout": True
        }
    except (OSError, http.client.HTTPException):
        result = "transport-error"
    row = observed[0] if observed else {"path": path}
    row = row | {"result": result, "expected_sha256": asset["sha256"]}
    if delta is not None:
        row["byte_delta"] = delta
    return row


def asset_failure(error, assertion, row):
    return observation(
        error, assertion, "timeout" if row.get("timeout") else row.get("status"), row.get("byte_delta")
    )


def watch_prepare(origin, incumbent, prepare, *, incumbent_sha256, prepare_sha256,
                  incumbent_image, prepare_image, deadline, rollout, record, fetch=read):
    """Bracket a caller's submit-and-wait operation in one monotonic budget.

    The caller owns the generation and settled/Ready fences. The rollout
    callback submits and waits for prepare. If it also performs work outside
    that window, it returns its actual submit and settle timestamps as Unix
    nanoseconds. Only the incumbent catalog is guaranteed until stock withdraws.
    """
    require(math.isfinite(deadline), "Web prepare availability needs a finite deadline")
    require(immutable_image(incumbent_image) and immutable_image(prepare_image) and incumbent_image != prepare_image,
            "Web prepare needs distinct digest-pinned images")
    validate_catalog(incumbent, incumbent_sha256)
    validate_catalog(prepare, prepare_sha256)
    require(all(prepare.get(name) == asset for name, asset in incumbent.items()),
            "Web prepare catalog does not preserve the incumbent catalog")
    record({"type": "start", "incumbent_sha256": incumbent_sha256, "prepare_sha256": prepare_sha256,
            "incumbent_image": incumbent_image, "prepare_image": prepare_image})
    counts = {phase: Counter() for phase in ("stock", "overlap", "prepare")}
    first_failures = {}
    overlap_starts = []
    submit_ns = settle_ns = None
    in_window_starts = 0
    started, settled = Event(), Event()

    with ThreadPoolExecutor(max_workers=8) as requests:
        def sweep(phase, catalog, number):
            attempt = partial(probe, origin, deadline=deadline, fetch=fetch, started=started)
            futures = [requests.submit(attempt, entry) for entry in catalog.items()]
            for future in as_completed(futures):
                row = future.result()
                if row is None:
                    continue
                tally = counts[phase]
                tally["attempts"] += 1
                tally["failures"] += row["result"] != "ok"
                if row["result"] != "ok":
                    first_failures.setdefault(phase, row)
                tally["http_404"] += row.get("status") == 404
                tally["http_503"] += row.get("status") == 503
                if phase == "overlap" and "request_started_ns" in row:
                    overlap_starts.append(row["request_started_ns"])
                record(row | {"type": "asset", "phase": phase, "sweep": number})
            remaining(deadline)

        def sample_overlap():
            number = 1
            while True:
                sweep("overlap", incumbent, number)
                if settled.is_set():
                    return
                number += 1

        passed = False
        try:
            sweep("stock", incumbent, 1)
            if "stock" in first_failures:
                raise asset_failure(
                    Refusal("Web stock asset availability failed"),
                    "smoke_web_prepare_stock_assets",
                    first_failures["stock"],
                )
            started.clear()
            with ThreadPoolExecutor(max_workers=1) as monitor:
                overlap = monitor.submit(sample_overlap)
                try:
                    if not started.wait(remaining(deadline)):
                        overlap.result()
                        raise observation(
                            Refusal("Web overlap sampling did not start"), "smoke_web_prepare_overlap_started", "timeout"
                        )
                    entered_ns = time.time_ns()
                    window = rollout()
                    returned_ns = time.time_ns()
                    submit_ns, settle_ns = window if window is not None else (entered_ns, returned_ns)
                    if not entered_ns <= submit_ns <= settle_ns <= returned_ns:
                        raise observation(
                            Refusal("Web prepare rollout timing is invalid"), "smoke_web_prepare_rollout_window"
                        )
                finally:
                    settled.set()
                overlap.result()
            in_window_starts = sum(submit_ns <= started_ns < settle_ns for started_ns in overlap_starts)
            sweep("prepare", prepare, 1)
            for phase in ("overlap", "prepare"):
                if phase in first_failures:
                    raise asset_failure(
                        Refusal("Web prepare asset availability failed"),
                        "smoke_web_prepare_union_assets",
                        first_failures[phase],
                    )
            if in_window_starts == 0:
                raise observation(
                    Refusal("Web prepare overlap had no requests started during the rollout"),
                    "smoke_web_prepare_overlap_in_window",
                )
            passed = True
        finally:
            phases = {phase: {key: tally[key] for key in ("attempts", "failures", "http_404", "http_503")}
                      for phase, tally in counts.items()}
            record({"type": "result", "passed": passed, "phases": phases, "submit_ns": submit_ns,
                    "settle_ns": settle_ns, "in_window_starts": in_window_starts})


def verify_prepared(origin, catalog, *, catalog_sha256, deadline, record, fetch=read):
    """Prove the complete union on an already-serving prepare image.

    The caller owns the deployment, cohort and admission fences. This sweep
    records only current availability and makes no claim about past overlap.
    """
    require(math.isfinite(deadline), "Web prepare availability needs a finite deadline")
    started_at = time.monotonic()
    validate_catalog(catalog, catalog_sha256)
    counts = Counter()
    first_failure = None
    passed = False
    try:
        remaining(deadline)
        attempt = partial(probe, origin, deadline=deadline, fetch=fetch, started=Event())
        with ThreadPoolExecutor(max_workers=8) as requests:
            futures = [requests.submit(attempt, entry) for entry in catalog.items()]
            for future in as_completed(futures):
                row = future.result()
                if row is None:
                    continue
                counts["attempts"] += 1
                counts["failures"] += row["result"] != "ok"
                if row["result"] != "ok" and first_failure is None:
                    first_failure = row
                counts["http_404"] += row.get("status") == 404
                counts["http_503"] += row.get("status") == 503
                record(row | {"type": "asset", "phase": "prepared"})
        remaining(deadline)
        if counts["attempts"] != len(catalog) or first_failure is not None:
            raise asset_failure(
                Refusal("Web prepared asset availability failed"), "smoke_web_prepared_union_assets", first_failure or {}
            )
        passed = True
    finally:
        record({"type": "result", "phase": "prepared", "passed": passed,
                "expected": len(catalog), "elapsed_ms": round((time.monotonic() - started_at) * 1000),
                **{key: counts[key] for key in ("attempts", "failures", "http_404", "http_503")}})


def read_catalog(path):
    with path.open("rb") as stream:
        payload = stream.read(CATALOG_LIMIT + 1)
    require(0 < len(payload) <= CATALOG_LIMIT, "Web asset catalog is missing or oversized")
    return json.loads(payload)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--origin", required=True)
    for phase in ("incumbent", "prepare"):
        parser.add_argument(f"--{phase}-catalog", type=Path, required=True)
        parser.add_argument(f"--{phase}-sha256", required=True, help="Digest from the release catalog")
        parser.add_argument(f"--{phase}-image", required=True, help="Digest-pinned Web image")
    parser.add_argument("--ready-file", type=Path, required=True,
                        help="Created by this check when overlap sampling starts. Submit prepare after it appears.")
    parser.add_argument("--submit-file", type=Path, required=True,
                        help="Write the Unix nanosecond timestamp immediately before the prepare mutation.")
    parser.add_argument("--settled-file", type=Path, required=True,
                        help="Atomically write 'prepared <Unix nanoseconds>' after verifying prepare is serving and stock has withdrawn. "
                             "Write 'rollback' when the rollout is recovered instead.")
    parser.add_argument("--evidence", type=Path, required=True, help="New first-attempt JSONL journal")
    parser.add_argument("--seconds", type=int, required=True, help="Total stock, overlap and prepare time budget")
    args = parser.parse_args()
    deadline = time.monotonic() + args.seconds

    def await_prepare():
        args.ready_file.touch(exist_ok=False)
        while not args.settled_file.is_file():
            time.sleep(min(0.1, remaining(deadline)))
        # Filesystem timestamps can precede these operations on filesystems
        # with a coarse timestamp clock. Use the operator's recorded boundaries.
        with args.settled_file.open("r", encoding="utf-8") as status:
            settled = status.read(64).strip()
        require(matches(r"prepared [0-9]{1,20}", settled), "Web prepare rollout did not settle")
        with args.submit_file.open("r", encoding="utf-8") as submit:
            submitted = submit.read(64).strip()
        require(matches(r"[0-9]{1,20}", submitted), "Web prepare submit timestamp is malformed")
        return int(submitted), int(settled.split()[1])

    try:
        handoffs = (args.ready_file, args.submit_file, args.settled_file)
        require(len({path.resolve() for path in (*handoffs, args.evidence)}) == 4
                and not any(path.exists() for path in handoffs),
                "Web prepare requires fresh, distinct evidence and handoff files")
        with args.evidence.open("x", encoding="utf-8", buffering=1) as journal:
            def record(row):
                journal.write(json.dumps(row, separators=(",", ":")) + "\n")

            watch_prepare(args.origin, read_catalog(args.incumbent_catalog), read_catalog(args.prepare_catalog),
                          incumbent_sha256=args.incumbent_sha256, prepare_sha256=args.prepare_sha256,
                          incumbent_image=args.incumbent_image, prepare_image=args.prepare_image,
                          deadline=deadline, rollout=await_prepare, record=record)
    except Refusal as error:
        parser.exit(1, f"Web prepare availability refused at {error.site}: {error}\n")
    except (OSError, ValueError):
        parser.exit(1, "Web prepare availability could not read or record its inputs\n")
    print("PASS Web prepare asset availability")


if __name__ == "__main__":
    main()
