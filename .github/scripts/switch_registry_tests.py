"""Mutation tests use the same gate entry point as Repository checks."""

import io
import json
import shutil
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

from switch_registry.build_input_tests import check_reviewed_generator
from switch_registry.legacy_scope_tests import (
    check_callback_mutations,
    check_discovery_mutations,
    check_merge_stability,
)
from switch_registry.schema import CATALOG
from switch_registry_scan import main

SCHEMA = Path(__file__).resolve().parents[2] / CATALOG / "schema.json"
RUST = "api/crates/demo/src/lib.rs"
WEB = "web/src/switches.ts"
WORKFLOW = ".github/workflows/demo.yml"
POLICY = "api/crates/layer2-core/src/sandbox/task_experience.rs"
RUNTIME = "api/crates/cma-runtime-policy/src/registry.rs"
RUST_SOURCE = """
use std::env;
fn configured() -> bool { env::var("CMA_TEST_ENABLED").ok().map(|value| value == "true").unwrap_or(false) }
#[cfg(test)]
mod fixture {
    fn old() { let _ = std::env::var("CMA_OLD_ENABLED"); }
}
"""


def row(key, path, symbol, **updates):
    service = updates.get("service", "agent_manager")
    site = {"path": path, "symbol": symbol}
    value = {
        "id": f"{service}:{key}",
        "key": key,
        "service": service,
        "kind": "bool",
        "default": {"literal": False},
        "definition": site,
        "read_sites": [site],
        "owner_role": "application",
        "lifecycle": "startup",
        "supported_environments": ["development"],
        "restart": "service_rollout",
        "allowed_values": [False, True],
        "dependencies": [],
        "rollback_class": "restore_input",
        "issues": [1],
        "expiry_policy": "not_supported",
        "exposure": "safe",
        "read_contract": {
            "origin": "rust",
            "default_sources": ["rust"],
            "boundary": "read",
        },
        "status": "active",
    }
    return value | updates


class SwitchRegistryTests(unittest.TestCase):
    def test_legacy_callback_scope_rejects_downstream_mutations(self):
        check_callback_mutations(self, RUST)

    def test_new_consumers_and_build_inputs_are_discovered(self):
        check_discovery_mutations(self, RUST)

    def test_reviewed_build_input_changes_require_verified_evidence(self):
        check_reviewed_generator(self, RUST)

    def test_unrelated_rust_changes_commute_without_registry_updates(self):
        check_merge_stability(self, RUST)

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="switch-registry-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.write(RUST, RUST_SOURCE)
        self.write(
            "api/crates/demo/Cargo.toml",
            '[package]\nname = "demo"\nversion = "0.1.0"\n',
        )
        self.write(
            WEB,
            "export function enabled() { return import.meta.env.VITE_TEST_ENABLED === 'true'; }",
        )
        self.write(
            WORKFLOW,
            """jobs:
  test:
    if: vars.CMA_WORKFLOW_TEST == 'true'
""",
        )
        (self.root / CATALOG / "entries").mkdir(parents=True)
        shutil.copyfile(SCHEMA, self.root / CATALOG / "schema.json")
        self.write(
            CATALOG / "index.json",
            json.dumps(
                {"schema_version": 1, "registry_version": 1, "entries": "entries"}
            ),
        )
        self.rows = [
            row("CMA_TEST_ENABLED", RUST, "configured"),
            row(
                "CMA_OLD_ENABLED",
                RUST,
                "old",
                status="retired",
                read_sites=[],
                removed_revision="a" * 40,
                removal_issue=1,
                test_sites=[
                    {
                        "path": RUST,
                        "symbol": "old",
                        "reason": "validation_only",
                        "issue": 1,
                    }
                ],
            ),
            row(
                "VITE_TEST_ENABLED",
                WEB,
                "enabled",
                service="web",
                read_contract={
                    "origin": "vite",
                    "default_sources": ["web"],
                    "boundary": "build",
                },
            ),
            row(
                "CMA_WORKFLOW_TEST",
                WORKFLOW,
                "test",
                service="release",
                default={"dependent_rule": "workflow_expression"},
                read_contract={
                    "origin": "workflow",
                    "default_sources": [],
                    "boundary": "release",
                },
            ),
        ]
        self.write_rows()

    def write(self, path, source):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(source)

    def write_rows(self):
        self.write(CATALOG / "entries/demo.json", json.dumps({"entries": self.rows}))

    def gate(self, status=0, diagnostic=None, *, base=None):
        output, errors = io.StringIO(), io.StringIO()
        with redirect_stdout(output), redirect_stderr(errors):
            arguments = ["--root", str(self.root)]
            if base is not None:
                arguments += ["--base", base]
            result = main(arguments)
        self.assertEqual(result, status, errors.getvalue())
        if diagnostic:
            self.assertIn(diagnostic, errors.getvalue())
        self.assertNotIn("synthetic-private-value", errors.getvalue())

    def mutation(self, path, source, diagnostic):
        self.gate()
        previous = (
            (self.root / path).read_text() if (self.root / path).exists() else None
        )
        self.write(path, source)
        self.gate(1, diagnostic)
        if previous is None:
            (self.root / path).unlink()
        else:
            self.write(path, previous)
        self.gate()

    def test_missing_and_duplicate_keys(self):
        route = CATALOG / "entries/demo.json"
        self.mutation(
            route,
            json.dumps({"entries": self.rows[1:]}),
            "CMA_TEST_ENABLED: unregistered switch",
        )
        self.mutation(
            route,
            json.dumps({"entries": self.rows + [dict(self.rows[0], issues=[2])]}),
            "duplicate catalog key",
        )

    def test_default_drift(self):
        rows = list(self.rows)
        rows[2] = dict(rows[2], default={"literal": True})
        self.mutation(
            CATALOG / "entries/demo.json",
            json.dumps({"entries": rows}),
            "default differs",
        )
        source = """
use std::env;
fn configured() -> bool { env::var("CMA_TEST_ENABLED").ok().map(|value| value == "true").unwrap_or(false) }
"""
        self.write(RUST, source)
        self.mutation(
            RUST,
            source.replace("unwrap_or(false)", "unwrap_or(true)"),
            "default differs",
        )

    def test_retired_key_cannot_return_to_production(self):
        self.mutation(
            RUST,
            RUST_SOURCE
            + '\nfn production() { std::env::var("CMA_OLD_ENABLED").ok(); }',
            "CMA_OLD_ENABLED: retired switch in production source",
        )

    def test_import_alias_and_dynamic_key_are_scanned(self):
        self.mutation(
            RUST,
            RUST_SOURCE
            + '\nuse std::env::var as read;\nfn production() { read("CMA_ALIAS_ENABLED").ok(); }',
            "CMA_ALIAS_ENABLED: unregistered switch",
        )
        self.mutation(
            RUST,
            RUST_SOURCE
            + '\nfn production(suffix: &str) { env::var(format!("CMA_{}_ENABLED", suffix)).ok(); }',
            "unresolved switch lookup",
        )

    def test_retired_fixture_cannot_leak_into_production(self):
        self.mutation(
            RUST,
            RUST_SOURCE.replace("#[cfg(test)]\n", ""),
            "retired switch in production source",
        )

    def test_missing_web_and_workflow_gate(self):
        self.mutation(
            WEB,
            (self.root / WEB).read_text()
            + "\nexport const other = import.meta.env['VITE_NEW_ENABLED'];",
            "VITE_NEW_ENABLED: unregistered switch",
        )
        self.mutation(
            WORKFLOW,
            (self.root / WORKFLOW).read_text()
            + "  other:\n    if: vars['CMA_NEW_GATE'] == 'true'\n",
            "CMA_NEW_GATE: unregistered switch",
        )

    def test_policy_members_are_resolved_from_the_enum(self):
        self.mutation(
            POLICY,
            "enum TaskExperienceCapability { NewCapability }",
            "CHRONO_TASK_EXPERIENCE_POLICY.capabilities.new_capability: unregistered switch",
        )

    def test_protected_values_rejected_without_echoing_them(self):
        rows = [
            dict(
                self.rows[0],
                exposure="protected",
                default={"literal": "synthetic-private-value"},
            ),
            *self.rows[1:],
        ]
        self.mutation(
            CATALOG / "entries/demo.json",
            json.dumps({"entries": rows}),
            "protected entries",
        )

    def test_docker_build_cannot_resurrect_a_retired_input(self):
        self.mutation(
            "web/Dockerfile",
            "FROM scratch\nARG CMA_OLD_ENABLED=false\n",
            "retired switch",
        )

    def test_history_reserves_retired_identity_after_the_fixture_is_removed(self):
        def git(*args):
            return subprocess.check_output(
                ["git", *args], cwd=self.root, text=True, stderr=subprocess.PIPE
            ).strip()

        git("init", "--quiet")
        git("add", ".")
        git(
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            "Baseline",
        )
        base = git("rev-parse", "HEAD")
        self.gate(base=base)
        self.write(RUST, RUST_SOURCE.split("#[cfg(test)]", 1)[0])
        retired = self.rows.pop(1)
        self.write_rows()
        self.gate(1, "catalog identity must be retained", base=base)
        self.rows.insert(1, retired)
        self.write_rows()
        self.gate(base=base)

    def test_raw_reads_require_classification_independent_of_suffix(self):
        for key, expression in (
            ("CMA_REVIEW_MODE", '.unwrap_or_else(|_| "disabled".to_owned())'),
            (
                "CMA_REVIEW_CAPTURE",
                ".ok().and_then(|v| v.parse::<bool>().ok()).unwrap_or(false)",
            ),
            (
                "CMA_REVIEW_ENABLED",
                ".ok().and_then(|v| v.parse::<bool>().ok()).unwrap_or(false)",
            ),
        ):
            with self.subTest(key=key):
                self.mutation(
                    RUST,
                    RUST_SOURCE
                    + f'\nfn additional() {{ let _ = env::var("{key}"){expression}; }}',
                    f"{key}: unregistered switch",
                )

    def test_dynamic_mapping_cannot_authorize_a_new_computed_caller(self):
        import hashlib

        helper = (
            RUST_SOURCE
            + "\nfn lookup_toggle(key: &str) -> bool { std::env::var(key).is_ok() }\n"
            + 'fn admitted() -> bool { lookup_toggle("CMA_TEST_ENABLED") }\n'
        )
        self.write(RUST, helper)
        self.rows[0]["read_sites"].append({"path": RUST, "symbol": "admitted"})
        mapping = {
            "site": {"path": RUST, "symbol": "lookup_toggle"},
            "fingerprint": hashlib.sha256(b"std::env::var(key)").hexdigest(),
            "evidence": "finite_dispatch",
            "reason": "config_parser",
            "keys": ["CMA_TEST_ENABLED"],
            "issue": 1,
        }
        self.write(
            CATALOG / "entries/mapping.json",
            json.dumps({"entries": [], "mappings": [mapping]}),
        )
        self.write_rows()
        for caller in (
            'lookup_toggle(&["CMA_REVIEW_", "CAPTURE"].concat())',
            'lookup_toggle("CMA_OLD_ENABLED")',
            'let lookup = lookup_toggle; lookup("CMA_TEST_ENABLED")',
        ):
            with self.subTest(caller=caller):
                self.mutation(
                    RUST,
                    helper + f"fn other() -> bool {{ {caller} }}",
                    "unresolved switch lookup outside mapped dispatch",
                )
        mapping["keys"] = []
        self.mutation(
            CATALOG / "entries/mapping.json",
            json.dumps({"entries": [], "mappings": [mapping]}),
            "unresolved switch lookup outside mapped dispatch",
        )

    def test_rust_rejects_unsupported_key_syntax_at_recognized_reader(self):
        for key in ('"mixed_Case"', r'"CMA_\x54EST_ENABLED"'):
            with self.subTest(key=key):
                self.mutation(
                    RUST,
                    RUST_SOURCE + f"fn other() {{ let _ = env::var({key}); }}",
                    "unresolved switch lookup",
                )

    def test_catalog_cannot_reverse_a_parser_default_with_a_fixture_reference(self):
        self.write(
            RUST,
            RUST_SOURCE
            + """
fn parser() -> Result<bool, ()> {
    match std::env::var("CMA_FALLBACK_ENABLED").ok().as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(()),
    }
}
#[test] fn unrelated_fixture() { assert!(!configured()); }
""",
        )
        self.rows.append(
            row(
                "CMA_FALLBACK_ENABLED",
                RUST,
                "parser",
                read_contract={
                    "origin": "rust",
                    "default_sources": [],
                    "boundary": "read",
                },
                default_test={"path": RUST, "symbol": "unrelated_fixture"},
            )
        )
        self.write_rows()
        catalog = CATALOG / "entries/demo.json"
        wrong = [*self.rows[:-1], dict(self.rows[-1], default={"literal": True})]
        self.mutation(
            catalog, json.dumps({"entries": wrong}), "default differs from source"
        )
        source = (self.root / RUST).read_text()
        self.mutation(
            RUST,
            source.replace(
                'None | Some("false") => Ok(false)',
                'None | Some("false") => Ok(true)',
            ),
            "default differs from source",
        )

    def test_reviewed_catalog_defaults_match_production_source(self):
        from dataclasses import replace

        from ci_tracks.syntax import RUST, parse
        from switch_registry.scan_rust import scan_source
        from switch_registry.schema import load
        from switch_registry.validate import compare

        repo = SCHEMA.parents[2]
        registry = load(repo)
        for key, file, source_default in (
            (
                "CHRONO_ERASURE_SANDBOX_CLAIMS",
                "api/crates/cma/src/config/account_deletion.rs",
                False,
            ),
            (
                "CMAEG_REPLICAS_ENABLED",
                "api/crates/cmaeg/src/replicas/config.rs",
                False,
            ),
            (
                "PlatformSettings.marketplace.enabled",
                "api/crates/layer2-core/src/platform.rs",
                True,
            ),
        ):
            with self.subTest(key=key):

                def diagnostics(entries, file=file, key=key):
                    reads = scan_source(
                        file, parse((repo / file).read_bytes(), RUST), entries.keys()
                    )
                    return [
                        error
                        for error in compare(
                            replace(registry, entries=entries), [reads]
                        )
                        if f"{key}: default differs from source" in error
                    ]

                self.assertEqual(diagnostics(registry.entries), [])
                changed = dict(
                    registry.entries[key], default={"literal": not source_default}
                )
                self.assertTrue(diagnostics(registry.entries | {key: changed}))

    def test_replica_parser_mutation_changes_independent_default_fact(self):
        from ci_tracks.syntax import RUST, parse
        from switch_registry.defaults import REPLICA, read_defaults

        source = (SCHEMA.parents[2] / REPLICA).read_text()
        changed = source.replace(
            'None | Some("false") => Ok(Self { enabled: false })',
            'None | Some("false") => Ok(Self { enabled: true })',
        )
        self.assertNotEqual(source, changed)
        self.assertEqual(
            [read.default for read in read_defaults(REPLICA, parse(source, RUST))],
            [False],
        )
        self.assertEqual(
            [read.default for read in read_defaults(REPLICA, parse(changed, RUST))],
            [True],
        )
