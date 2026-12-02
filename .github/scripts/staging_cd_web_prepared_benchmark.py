"""Measure the prepared-image asset sweep with immutable Web fixture bytes."""

import argparse
from collections import Counter
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
from threading import Thread
import time
from urllib.parse import urlsplit

from staging_cd_common import Refusal, require
from staging_cd_web_prepare_availability import read_catalog, verify_prepared


@contextmanager
def fixture_origin(assets, catalog, missing):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            name = urlsplit(self.path).path.removeprefix("/assets/")
            if name not in catalog or name == missing:
                self.send_error(404)
                return
            content = (assets / name).read_bytes()
            self.send_response(200)
            self.send_header("Content-Length", str(len(content)))
            self.end_headers()
            self.wfile.write(content)

        def log_message(self, *_):
            pass

    class Server(ThreadingHTTPServer):
        request_queue_size = 32

    with Server(("127.0.0.1", 0), Handler) as server:
        worker = Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            worker.join()


def measure(assets, catalog, digest, *, missing=None):
    counts = Counter()
    result = None

    def record(row):
        nonlocal result
        if row["type"] == "asset":
            counts[row["path"].removeprefix("/assets/")] += 1
        else:
            result = row

    with fixture_origin(assets, catalog, missing) as origin:
        deadline = time.monotonic() + 120
        try:
            verify_prepared(origin, catalog, catalog_sha256=digest, deadline=deadline, record=record)
        except Refusal:
            if missing is None:
                raise
        require(result is not None and result["passed"] == (missing is None),
                "Prepared-image benchmark returned an unexpected verdict")
        require(counts == Counter(catalog.keys()) and result["failures"] == int(missing is not None)
                and result["http_404"] == int(missing is not None),
                "Prepared-image benchmark did not check every asset exactly once")
        return result | {"remaining_admission_ms": round((deadline - time.monotonic()) * 1000)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--assets", type=Path, required=True)
    parser.add_argument("--incumbent-current", type=Path, required=True)
    parser.add_argument("--candidate-current", type=Path, required=True)
    parser.add_argument("--catalog-sha256", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    catalog = read_catalog(args.assets / f"cma-asset-manifest-{args.catalog_sha256}.json")
    require(len(catalog) == 1623, "Prepared-image benchmark fixture must contain 1,623 unique assets")
    active = {p.name for directory in (args.incumbent_current, args.candidate_current) for p in directory.iterdir()}
    older = sorted(name for name in catalog.keys() - active if name.endswith(".js"))
    require(bool(older), "Prepared-image benchmark fixture is missing older retained chunks")
    report = {
        "complete": measure(args.assets, catalog, args.catalog_sha256),
        "missing_older_chunk": measure(args.assets, catalog, args.catalog_sha256, missing=older[0]),
    }
    payload = json.dumps(report, indent=2) + "\n"
    args.output.write_text(payload)
    print(payload, end="")


if __name__ == "__main__":
    main()
