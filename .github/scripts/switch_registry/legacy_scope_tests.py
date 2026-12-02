"""Exercise callback mutations through the switch registry CLI fixture."""

import json
from unittest.mock import patch

from . import dispatch, scan_rust, validate
from .legacy_scope import workspace_digest
from .schema import CATALOG

ADAPTER = "api/crates/demo/src/adapter.rs"
CONSUMER = "api/crates/demo/src/consumer.rs"
SHARED = "api/crates/shared/src/lib.rs"
MAPPING = CATALOG / "entries/legacy.json"
DIAGNOSTIC = "legacy callback source scope changed"
ADAPTER_SOURCE = """\
pub fn process(key: &str) -> Option<String> {
    std::env::var(key).ok()
}
"""
CONSUMER_SOURCE = """\
pub fn server(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
    lookup("CMA_TEST_ENABLED").is_some() || shared::receives(&mut lookup)
}
"""
SHARED_SOURCE = """\
pub fn receives(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
    lookup("CMA_TEST_ENABLED").is_some()
}
"""
ALIAS_READ = """\
    let read = &mut lookup;
    if read("CMA_REVIEW_CAPTURE").as_deref() == Some("true") {
        return false;
    }
"""


def check_legacy_callback_scope(case, entrypoint):
    base = (case.root / entrypoint).read_text()
    case.write(
        entrypoint,
        base
        + """\
mod adapter;
mod consumer;
fn startup() -> bool { consumer::server(adapter::process) }
""",
    )
    case.write(ADAPTER, ADAPTER_SOURCE)
    case.write(CONSUMER, CONSUMER_SOURCE)
    case.write(SHARED, SHARED_SOURCE)
    case.write(
        "api/crates/shared/Cargo.toml",
        '[package]\nname = "shared"\nversion = "0.1.0"\n',
    )
    manifest = case.root / "api/crates/demo/Cargo.toml"
    case.write(
        manifest.relative_to(case.root),
        manifest.read_text() + '\n[dependencies]\nshared = { path = "../shared" }\n',
    )
    for path, symbol in [(CONSUMER, "server"), (SHARED, "receives")]:
        case.rows[0]["read_sites"].append({"path": path, "symbol": symbol})
    case.write_rows()
    reads = scan_rust.scan(case.root.resolve(), {"CMA_TEST_ENABLED"}).unresolved
    case.assertEqual(len(reads), 1)
    read = reads[0]
    case.assertIsNone(read.keys)
    mapping = {
        "site": read.site.json(),
        "fingerprint": read.fingerprint,
        "evidence": "legacy_unproven",
        "keys": ["CMA_TEST_ENABLED"],
        "reason": "config_parser",
        "issue": 1,
    }
    case.write(MAPPING, json.dumps({"entries": [], "mappings": [mapping]}))
    identity = (read.site.path, read.site.symbol, read.fingerprint)
    claims = [read.dispatch_digest, mapping["reason"], mapping["keys"]]
    binding = dispatch.digest(json.dumps(claims).encode())
    with (
        patch.dict(dispatch.ADAPTERS, {identity: binding}),
        patch.object(validate, "LEGACY_SCOPE_DIGEST", workspace_digest(case.root)),
    ):
        case.write("api/target/generated.rs", "pub fn generated() {}\n")
        case.gate()
        case.mutation(
            CONSUMER,
            CONSUMER_SOURCE.replace("    lookup(", ALIAS_READ + "    lookup("),
            DIAGNOSTIC,
        )
        case.mutation(
            CONSUMER,
            CONSUMER_SOURCE.replace(
                "    lookup(",
                "    use shared::receives as forwarded;\n    lookup(",
            ).replace("shared::receives(&mut lookup)", "forwarded(&mut lookup)"),
            DIAGNOSTIC,
        )
        case.mutation(
            SHARED,
            SHARED_SOURCE.replace("    lookup(", ALIAS_READ + "    lookup("),
            DIAGNOSTIC,
        )
        case.mutation(
            "api/crates/shared/src/additional.rs",
            "pub fn additional() {}\n",
            DIAGNOSTIC,
        )
        manifest = case.root / "api/crates/shared/Cargo.toml"
        manifest.rename(manifest.with_name("previous.toml"))
        try:
            case.gate(1, DIAGNOSTIC)
        finally:
            manifest.with_name("previous.toml").rename(manifest)
        case.gate()
        mapping["evidence"] = "finite_dispatch"
        case.mutation(
            MAPPING,
            json.dumps({"entries": [], "mappings": [mapping]}),
            "unresolved switch lookup outside mapped dispatch",
        )
