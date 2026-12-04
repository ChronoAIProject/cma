"""Exercise current Rust source discovery through the registry CLI."""

import json

from .dispatch import mapping_digest
from .scan_rust import scan
from .schema import CATALOG

ADAPTER = "api/crates/demo/src/adapter.rs"
CONSUMER = "api/crates/demo/src/consumer.rs"
STARTUP = "api/crates/demo/src/startup.rs"
SHARED = "api/crates/shared/src/lib.rs"
SHARED_MANIFEST = "api/crates/shared/Cargo.toml"
MAPPING = CATALOG / "entries/legacy.json"
READ_FAILURE = "unresolved switch lookup outside mapped dispatch"
INCOMPLETE = "incomplete switch callback analysis"
ADAPTER_SOURCE = """\
pub fn process(key: &str) -> Option<String> {
    std::env::var(key).ok()
}
"""
CONSUMER_SOURCE = """\
pub fn server(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
    lookup("CMA_TEST_ENABLED").is_some() || relay::receives(&mut lookup)
}
"""
SHARED_SOURCE = """\
mod inner {
    pub fn receives(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
        lookup("CMA_TEST_ENABLED").is_some()
    }
}
pub use inner::receives;
"""
ALIAS_READ = """\
    let read = &mut lookup;
    if read("CMA_REVIEW_CAPTURE").as_deref() == Some("true") {
        return false;
    }
"""


def callback_fixture(case, entrypoint, *, consumer=CONSUMER_SOURCE):
    base = (case.root / entrypoint).read_text()
    case.write(entrypoint, base + "\nmod adapter;\nmod consumer;\nmod startup;\n")
    case.write(
        STARTUP,
        "pub fn start() -> bool { super::consumer::server(super::adapter::process) }",
    )
    case.write(ADAPTER, ADAPTER_SOURCE)
    case.write(CONSUMER, consumer)
    case.write(SHARED, SHARED_SOURCE)
    case.write(SHARED_MANIFEST, '[package]\nname = "shared"\nversion = "0.1.0"\n')
    manifest = case.root / "api/crates/demo/Cargo.toml"
    case.write(
        manifest.relative_to(case.root),
        manifest.read_text()
        + '\n[dependencies]\nrelay = { package = "shared", path = "../shared" }\n',
    )
    for path, symbol in [(CONSUMER, "server"), (SHARED, "receives")]:
        case.rows[0]["read_sites"].append({"path": path, "symbol": symbol})
    case.write_rows()
    observed = scan(case.root.resolve(), {"CMA_TEST_ENABLED"})
    case.assertEqual(observed.diagnostics, ())
    case.assertEqual(len(observed.unresolved), 1)
    read = observed.unresolved[0]
    case.assertIsNone(read.keys)
    keys = ["CMA_TEST_ENABLED"]
    reason = "config_parser"
    mapping = {
        "site": read.site.json(),
        "fingerprint": read.fingerprint,
        "evidence": "legacy_unproven",
        "analysis_version": 1,
        "contract_digest": mapping_digest(read.dispatch_digest, reason, keys),
        "keys": keys,
        "reason": reason,
        "issue": 1,
    }
    case.write(MAPPING, json.dumps({"entries": [], "mappings": [mapping]}))
    case.gate()
    return mapping


def check_callback_mutations(case, entrypoint):
    mapping = callback_fixture(case, entrypoint)
    case.mutation(
        CONSUMER,
        CONSUMER_SOURCE.replace("    lookup(", ALIAS_READ + "    lookup("),
        READ_FAILURE,
    )
    case.mutation(
        SHARED,
        SHARED_SOURCE.replace("        lookup(", ALIAS_READ + "        lookup("),
        READ_FAILURE,
    )
    case.mutation(
        CONSUMER,
        CONSUMER_SOURCE.replace(
            "    lookup(",
            "    use relay::receives as forwarded;\n    lookup(",
        ).replace("relay::receives(&mut lookup)", "forwarded(&mut lookup)"),
        READ_FAILURE,
    )
    case.mutation(
        CONSUMER,
        """
fn later(mut callback: impl FnMut(&str) -> Option<String>) -> impl FnMut() -> bool {
    move || callback("CMA_REVIEW_CAPTURE").is_some()
}
pub fn server(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
    let mut read = later(&mut lookup);
    lookup("CMA_TEST_ENABLED").is_some() || relay::receives(&mut lookup) || read()
}
""",
        READ_FAILURE,
    )
    case.mutation(
        CONSUMER,
        CONSUMER_SOURCE.replace(
            "    lookup(", "    external::store(&mut lookup);\n    lookup("
        ),
        INCOMPLETE,
    )
    case.mutation(
        CONSUMER,
        CONSUMER_SOURCE.replace(
            "    lookup(", "    external_macro!(&mut lookup);\n    lookup("
        ),
        INCOMPLETE,
    )
    case.mutation(
        MAPPING,
        json.dumps(
            {
                "entries": [],
                "mappings": [
                    {
                        key: value
                        for key, value in (
                            mapping | {"evidence": "finite_dispatch"}
                        ).items()
                        if key not in {"analysis_version", "contract_digest"}
                    }
                ],
            }
        ),
        READ_FAILURE,
    )
    case.mutation(
        MAPPING,
        json.dumps(
            {"entries": [], "mappings": [mapping | {"contract_digest": "0" * 64}]}
        ),
        READ_FAILURE,
    )


def check_discovery_mutations(case, entrypoint):
    callback_fixture(case, entrypoint)
    case.write("api/target/generated.rs", "pub fn generated() {}\n")
    case.gate()
    additional = "api/crates/demo/src/additional.rs"
    source = (case.root / entrypoint).read_text()
    case.write(additional, "pub fn unrelated() {}\n")
    case.write(entrypoint, source + "\nmod additional;\n")
    case.gate()
    consumer = """
pub fn receive(mut callback: impl FnMut(&str) -> Option<String>) -> bool {
    let read = &mut callback;
    read(&["CMA_REVIEW_", "CAPTURE"].concat()).is_some()
}
pub fn start() -> bool { receive(super::adapter::process) }
"""
    case.mutation(additional, consumer, READ_FAILURE)
    case.write(
        additional,
        "#[cfg(test)]\nmod hidden {"
        + consumer.replace("super::adapter", "crate::adapter")
        + "}\n",
    )
    case.gate()
    case.mutation(
        additional,
        consumer.replace("super::adapter", "crate::adapter"),
        READ_FAILURE,
    )
    case.write(entrypoint, source + '\nmod extra { include!("additional.rs"); }\n')
    case.gate()
    case.mutation(additional, consumer, READ_FAILURE)
    case.mutation(
        entrypoint,
        source + '\ninclude!("additional.txt");\n',
        "unable to analyze checked input",
    )
    case.mutation(
        entrypoint,
        source + '\ninclude!(concat!(env!("OUT_DIR"), "/unknown.rs"));\n',
        "unable to analyze checked input",
    )
    case.mutation(
        SHARED_MANIFEST,
        (case.root / SHARED_MANIFEST).read_text() + '\nbuild = "generator.rs"\n',
        "unable to analyze checked input",
    )
    manifest = case.root / SHARED_MANIFEST
    manifest.rename(manifest.with_name("previous.toml"))
    try:
        case.gate(1, "unable to analyze checked input")
    finally:
        manifest.with_name("previous.toml").rename(manifest)
    case.gate()


def check_merge_stability(case, entrypoint):
    callback_fixture(case, entrypoint)
    base = (case.root / entrypoint).read_text()
    original_catalog = (case.root / MAPPING).read_bytes()
    comments = ADAPTER_SOURCE.replace("std::env::var", "   std::env::var")
    case.write(
        ADAPTER, "// Nonsemantic comment.\n" + comments + "\npub fn unrelated() {}\n"
    )
    case.gate()
    changes = {
        "first": "pub fn first() -> usize { 1 }",
        "second": "pub fn second() -> usize { 2 }",
    }
    for order in [("first", "second"), ("second", "first")]:
        for count in (1, 2):
            names = order[:count]
            for name in names:
                case.write(f"api/crates/demo/src/{name}.rs", changes[name])
            case.write(entrypoint, base + "\n".join(f"mod {name};" for name in names))
            case.gate()
            case.assertEqual((case.root / MAPPING).read_bytes(), original_catalog)

    switch = "CMA_MERGE_FIXTURE_ENABLED"
    added = "api/crates/demo/src/added.rs"
    case.write(
        added,
        'fn enabled() -> bool { std::env::var("CMA_MERGE_FIXTURE_ENABLED").ok().map(|v| v == "true").unwrap_or(false) }',
    )
    site = {"path": added, "symbol": "enabled"}
    entry = case.rows[0] | {
        "key": switch,
        "id": f"agent_manager:{switch}",
        "definition": site,
        "read_sites": [site],
        "read_contract": case.rows[0]["read_contract"] | {"default_sources": []},
    }
    switch_shard = CATALOG / "entries/added.json"
    for order in (("first", "added"), ("added", "first")):
        case.write(entrypoint, base + "\n".join(f"mod {name};" for name in order))
        case.gate(1, f"{switch}: unregistered switch")
        case.write(switch_shard, json.dumps({"entries": [entry]}))
        case.gate()
        case.assertEqual((case.root / MAPPING).read_bytes(), original_catalog)
        (case.root / switch_shard).unlink()


class LegacyScopeTests:
    entrypoint = "api/crates/demo/src/lib.rs"

    def test_legacy_callback_scope_rejects_downstream_mutations(self):
        check_callback_mutations(self, self.entrypoint)

    def test_new_consumers_and_build_inputs_are_discovered(self):
        check_discovery_mutations(self, self.entrypoint)

    def test_unrelated_rust_changes_commute_without_registry_updates(self):
        check_merge_stability(self, self.entrypoint)

    def test_reexported_native_reader_produces_read_or_unresolved(self):
        self.write(SHARED_MANIFEST, '[package]\nname = "shared"\nversion = "0.1.0"\n')
        self.write(SHARED, "pub use std::env::var as exported_read;")
        manifest = self.root / "api/crates/demo/Cargo.toml"
        self.write(
            manifest.relative_to(self.root),
            manifest.read_text()
            + '\n[dependencies]\nrelay = { package = "shared", path = "../shared" }\n',
        )
        source = (self.root / self.entrypoint).read_text()
        self.mutation(
            self.entrypoint,
            source
            + """
use relay::exported_read as imported_read;
pub fn escaped() -> bool {
    imported_read("CMA_REVIEW_CAPTURE").as_deref() == Ok("true")
}
""",
            "CMA_REVIEW_CAPTURE: unregistered switch",
        )
        for expression, diagnostic in [
            ('"CMA_REVIEW_CAPTURE"', "CMA_REVIEW_CAPTURE: unregistered switch"),
            ("INPUT", "CMA_REVIEW_CAPTURE: unregistered switch"),
            ("name", "unresolved switch lookup in escaped"),
        ]:
            with self.subTest(expression=expression):
                self.mutation(
                    self.entrypoint,
                    source
                    + f"""
pub fn escaped(name: &str) -> bool {{
    use relay::exported_read as imported_read;
    use imported_read as read;
    const INPUT: &str = "CMA_REVIEW_CAPTURE";
    read({expression}).as_deref() == Ok("true")
}}
""",
                    diagnostic,
                )

    def test_dynamic_key_helper_body_is_bound(self):
        selector = "api/crates/demo/src/selector.rs"
        source = """
pub fn key() -> String { ["CMA_TEST_", "ENABLED"].concat() }
pub fn unrelated() -> usize { 1 }
"""
        self.write(selector, source)
        base = (self.root / self.entrypoint).read_text()
        self.write(self.entrypoint, base + "\nmod selector;\n")
        consumer = """
pub fn server(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
    let selected = super::selector::key();
    let selected_result = lookup(&selected).as_deref() == Some("true");
    lookup("CMA_TEST_ENABLED").is_some() || relay::receives(&mut lookup) || selected_result
}
"""
        callback_fixture(self, self.entrypoint, consumer=consumer)
        self.mutation(
            selector,
            source.replace('"CMA_TEST_", "ENABLED"', '"CMA_REVIEW_", "CAPTURE"'),
            READ_FAILURE,
        )
        self.write(selector, source.replace("usize { 1 }", "usize { 2 }"))
        self.gate()

    def test_transitive_method_key_source_and_unknown_function(self):
        source = """
pub struct Selector;
impl Selector {
    pub fn key(&self) -> String { key_suffix().to_owned() }
}
fn key_suffix() -> String { ["CMA_TEST_", "ENABLED"].concat() }
"""
        selector = "api/crates/demo/src/selector.rs"
        self.write(selector, source)
        base = (self.root / self.entrypoint).read_text()
        self.write(self.entrypoint, base + "\nmod selector;\n")
        callback_fixture(
            self,
            self.entrypoint,
            consumer=CONSUMER_SOURCE.replace(
                '    lookup("CMA_TEST_ENABLED").is_some()',
                "    let selector = super::selector::Selector;\n"
                "    lookup(&selector.key()).is_some()",
            ).replace(
                "relay::receives(&mut lookup)",
                'relay::receives(&mut lookup) || lookup("CMA_TEST_ENABLED").is_some()',
            ),
        )
        self.mutation(
            selector,
            source.replace('"CMA_TEST_", "ENABLED"', '"CMA_REVIEW_", "CAPTURE"'),
            READ_FAILURE,
        )
        self.mutation(
            selector,
            source.replace("key_suffix().to_owned()", "external::key()"),
            "unresolved function in switch key source",
        )

    def test_factory_receiver_binds_same_named_method(self):
        selector = "api/crates/demo/src/selector.rs"
        source = """
pub struct Selector;
pub fn make() -> Selector { Selector }
impl Selector {
    pub fn to_string(&self) -> String {
        ["CMA_TEST_", "ENABLED"].concat()
    }
}
"""
        self.write(selector, source)
        base = (self.root / self.entrypoint).read_text()
        self.write(self.entrypoint, base + "\nmod selector;\n")
        consumer = """
pub fn server(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
    let selected = super::selector::make().to_string();
    let selected_result = lookup(&selected).as_deref() == Some("true");
    lookup("CMA_TEST_ENABLED").is_some() || relay::receives(&mut lookup) || selected_result
}
"""
        callback_fixture(self, self.entrypoint, consumer=consumer)
        self.mutation(
            selector,
            source.replace('"CMA_TEST_", "ENABLED"', '"CMA_REVIEW_", "CAPTURE"'),
            READ_FAILURE,
        )

    def test_unproved_trait_dispatch_on_factory_result_is_incomplete(self):
        callback_fixture(self, self.entrypoint)
        selector = "api/crates/demo/src/selector.rs"
        self.write(
            selector,
            """
pub trait SelectKey {
    fn to_string(&self) -> String { ["CMA_TEST_", "ENABLED"].concat() }
}
struct Selector;
impl SelectKey for Selector {}
pub fn make() -> impl SelectKey { Selector }
""",
        )
        base = (self.root / self.entrypoint).read_text()
        self.write(self.entrypoint, base + "\nmod selector;\n")
        self.gate()
        self.mutation(
            CONSUMER,
            "use super::selector::SelectKey;\n"
            + CONSUMER_SOURCE.replace(
                '    lookup("CMA_TEST_ENABLED").is_some()',
                "    let key = super::selector::make().to_string();\n"
                '    lookup(&key).is_some() || lookup("CMA_TEST_ENABLED").is_some()',
            ),
            "unresolved method in switch key source",
        )

    def test_extension_trait_cannot_supply_a_standard_method_by_name(self):
        consumer = CONSUMER_SOURCE.replace(
            '    lookup("CMA_TEST_ENABLED").is_some()',
            '    lookup(&"CMA_TEST_ENABLED".to_string()).is_some()',
        )
        callback_fixture(
            self,
            self.entrypoint,
            consumer=consumer.replace(
                "relay::receives(&mut lookup)",
                'relay::receives(&mut lookup) || lookup("CMA_TEST_ENABLED").is_some()',
            ),
        )
        consumer = (self.root / CONSUMER).read_text()
        self.mutation(
            CONSUMER,
            """
trait SelectKey {
    fn to_string(self) -> String;
}
impl<T> SelectKey for T {
    fn to_string(self) -> String { ["CMA_TEST_", "ENABLED"].concat() }
}
"""
            + consumer,
            "unresolved method in switch key source",
        )

    def test_opaque_iterator_cannot_hide_key_source_in_next(self):
        selector = "api/crates/demo/src/selector.rs"
        source = """\
pub struct Selector { emitted: bool }
pub fn make() -> impl Iterator<Item = String> { Selector { emitted: false } }
impl Iterator for Selector {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        if self.emitted { return None; }
        self.emitted = true;
        Some(["CMA_TEST_", "ENABLED"].concat())
    }
}
"""
        self.write(selector, source)
        base = (self.root / self.entrypoint).read_text()
        self.write(self.entrypoint, base + "\nmod selector;\n")
        standard = 'Some(["CMA_TEST_", "ENABLED"]).into_iter().flatten()'
        consumer = CONSUMER_SOURCE.replace(
            "    lookup(",
            f"    let selected = {standard}.collect::<String>();\n"
            '    let selected_result = lookup(&selected).as_deref() == Some("true");\n'
            "    lookup(",
        ).replace(
            "relay::receives(&mut lookup)",
            "relay::receives(&mut lookup) || selected_result",
        )
        callback_fixture(self, self.entrypoint, consumer=consumer)
        changed = source.replace('"CMA_TEST_", "ENABLED"', '"CMA_REVIEW_", "CAPTURE"')
        factory = "super::selector::make()"
        for receiver in (factory, f"Some({factory}).into_iter().flatten()"):
            self.write(CONSUMER, consumer.replace(standard, receiver))
            with self.subTest(receiver=receiver):
                self.write(selector, source)
                self.gate(1, "unresolved method in switch key source")
                self.write(selector, changed)
                self.gate(1, "unresolved method in switch key source")
