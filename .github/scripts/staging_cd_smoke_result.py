"""Closed projection of request-bound smoke diagnostics into public evidence."""

import re

from staging_cd_refusal import bound_tokens
from staging_cd_set import private_document, release_set
from staging_cd_targets import RUNTIME_TARGETS

PHASES = ("release", "recovery")
UNKNOWN = "unknown"
STATUSES = frozenset({"2xx", "3xx", "4xx", "5xx", "timeout", UNKNOWN})
MAX_BYTE_DELTA = 2**31
BYTE_ASSERTIONS = frozenset({
    "smoke_body_size", "smoke_web_prepare_stock_assets", "smoke_web_prepare_union_assets",
    "smoke_web_prepared_union_assets",
})
HTTP_ASSERTIONS = BYTE_ASSERTIONS | {
    "smoke_redirect_refused", "smoke_http_status", "smoke_web_shell",
    "smoke_gateway_ready", "smoke_backend_document", "smoke_web_continuity_asset",
}
# Kept in sync with the private controller's smoke_diagnostic.py.
ASSERTIONS = HTTP_ASSERTIONS | {
    "smoke_concurrent_change", "smoke_readiness", "smoke_changed", "smoke_final_readiness",
    "smoke_web_prepare_check_missing", "smoke_web_prepare_catalog_unavailable",
    "smoke_web_prepare_overlap_unverified", "smoke_web_prepare_asset_availability",
    "smoke_web_prepare_overlap_started", "smoke_web_prepare_rollout_window",
    "smoke_web_prepare_overlap_in_window", "smoke_web_prepare_deadline",
}


def projection(name, status, delta):
    if type(name) is not str or name not in ASSERTIONS:
        name, status, delta = "smoke_unknown", UNKNOWN, UNKNOWN
    if type(status) is not str or status not in STATUSES:
        status = UNKNOWN
    if name not in BYTE_ASSERTIONS or type(delta) is not int or abs(delta) > MAX_BYTE_DELTA:
        delta = UNKNOWN
    return {
        "name": name,
        "expected": {
            "status_class": "2xx" if name in HTTP_ASSERTIONS else UNKNOWN,
            "byte_delta": 0 if name in BYTE_ASSERTIONS else UNKNOWN,
        },
        "observed": {"status_class": status, "byte_delta": delta},
    }


def read(release_file, request):
    failures = {}
    for phase in PHASES:
        fields = bound_tokens(release_file.with_name("smoke-" + phase), request, 3, limit=160)
        if fields is None:
            continue
        name, status, delta = (field.decode("ascii", errors="replace") for field in fields)
        delta = int(delta) if re.fullmatch(r"-?(?:0|[1-9][0-9]{0,9})", delta) else UNKNOWN
        failures[phase] = projection(name, status, delta)
    return failures


def read_release(release_file, request, receipts, *, pointer_enabled=False):
    failures = read(release_file, request)
    if not failures and pointer_enabled and RUNTIME_TARGETS & receipts.keys():
        apps = {name: row for name, row in receipts.items() if name not in RUNTIME_TARGETS}
        if apps:
            app_request = private_document(release_set(apps))
            failures = read(release_file.parent / "apps" / release_file.name, app_request)
    return failures


def valid(failures):
    if not isinstance(failures, dict) or not failures or not failures.keys() <= set(PHASES):
        return False
    for row in failures.values():
        if not isinstance(row, dict) or not isinstance(row.get("observed"), dict):
            return False
        observed = row["observed"]
        canonical = projection(row.get("name"), observed.get("status_class"), observed.get("byte_delta"))
        # JSON booleans compare equal to integers in Python; validate both types.
        for measure in (row.get("expected"), observed):
            if not isinstance(measure, dict) or type(measure.get("byte_delta")) not in (int, str):
                return False
        if row != canonical:
            return False
    return True


def emit(failures):
    if not valid(failures):
        return
    for phase, row in failures.items():
        expected, observed = row["expected"], row["observed"]
        print(
            f"FAIL smoke {phase} assertion={row['name']} "
            f"expected_status={expected['status_class']} observed_status={observed['status_class']} "
            f"expected_byte_delta={expected['byte_delta']} observed_byte_delta={observed['byte_delta']}"
        )
