"""Mutation tests use the same gate entry point as Repository checks."""

import io
import json
import shutil
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import patch

from switch_registry.build_input_tests import check_reviewed_generator
from switch_registry.iteration_tests import check_loop_key_source
from switch_registry.legacy_scope_tests import LegacyScopeTests
from switch_registry.schema import CATALOG
from switch_registry.validate import (
    LEGACY_EG_DEPENDENCY_DEFAULTS,
    LEGACY_UNCATEGORIZED_EG_BOOLS,
    MAX_ACTIVE_EG_BOOLS,
)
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


class SwitchRegistryTests(LegacyScopeTests, unittest.TestCase):
    def test_implicit_iteration_requires_proven_key_source(self):
        check_loop_key_source(self)

    def test_reviewed_build_input_changes_require_verified_evidence(self):
        check_reviewed_generator(self, RUST)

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


class SwitchGovernanceTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="switch-governance-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.catalog = self.root / CATALOG
        (self.catalog / "entries").mkdir(parents=True)
        shutil.copyfile(SCHEMA, self.catalog / "schema.json")
        (self.catalog / "index.json").write_text(
            json.dumps({"schema_version": 1, "registry_version": 1, "entries": "entries"})
        )
        self.site = {"path": ".github/scripts/governance_fixture.py", "symbol": "flag"}
        source = self.root / self.site["path"]
        source.parent.mkdir(parents=True)
        source.write_text("flag = False\n")
        clock = patch("switch_registry.validate.datetime")
        clock.start().now.return_value = datetime(2030, 1, 15, tzinfo=timezone.utc)
        self.addCleanup(clock.stop)

    def entry(self, key="CMAEG_TEST_ENABLED", **updates):
        return row(
            key,
            **self.site,
            service="event_gateway",
            read_contract={
                "origin": "external",
                "default_sources": [],
                "boundary": "external",
            },
            **({"category": "topology"} | updates),
        )

    def retired(self, entry):
        return dict(
            entry, status="retired", read_sites=[],
            removed_revision="a" * 40, removal_issue=1,
        )

    def check_rows(self, entries, status=0, diagnostic=None, *, base=None):
        for shard in (self.catalog / "entries").glob("*.json"):
            shard.unlink()
        for offset in range(0, len(entries), 40):
            (self.catalog / "entries" / f"fixture-{offset}.json").write_text(
                json.dumps({"entries": entries[offset : offset + 40]})
            )
        output, errors = io.StringIO(), io.StringIO()
        with redirect_stdout(output), redirect_stderr(errors):
            args = ["--root", str(self.root)]
            if base:
                args += ["--base", base]
            result = main(args)
        self.assertEqual(result, status, errors.getvalue())
        if diagnostic:
            self.assertIn(diagnostic, errors.getvalue())
        if status == 0:
            self.assertIn(f"verified {len(entries)} entries", output.getvalue())

    def commit_catalog(self):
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
            "Catalog fixture",
        )
        return git("rev-parse", "HEAD")

    def test_ceiling_across_shards_requires_one_retirement_per_addition(self):
        entries = [
            self.entry(f"CMAEG_TEST_{i}_ENABLED") for i in range(MAX_ACTIVE_EG_BOOLS)
        ]
        self.check_rows(entries)
        extra = self.entry("CMAEG_ADDITIONAL_ENABLED")
        self.check_rows(
            entries + [extra], 1,
            f"active booleans exceed ceiling {MAX_ACTIVE_EG_BOOLS}",
        )
        self.check_rows([self.retired(entries[0]), *entries[1:], extra])

    def test_catalog_retirements_must_lower_ceiling_and_prune_exceptions(self):
        entries = [
            entry
            for shard in sorted((SCHEMA.parent / "entries").glob("*.json"))
            for entry in json.loads(shard.read_text())["entries"]
            if entry["service"] == "event_gateway" and entry["status"] == "active"
        ]
        booleans = [entry for entry in entries if entry["kind"] == "bool"]
        self.assertEqual(MAX_ACTIVE_EG_BOOLS, len(booleans))
        self.assertEqual(
            LEGACY_UNCATEGORIZED_EG_BOOLS,
            {entry["key"] for entry in booleans if "category" not in entry},
        )
        self.assertEqual(LEGACY_EG_DEPENDENCY_DEFAULTS, {
            entry["key"]: frozenset(entry["dependencies"])
            for entry in entries
            if entry["default"].get("dependent_rule")
            == "enabled_when_dependencies_enabled"
        })

    def test_ceiling_counts_only_active_eg_booleans(self):
        entries = [
            self.entry(f"CMAEG_TEST_{i}_ENABLED") for i in range(MAX_ACTIVE_EG_BOOLS)
        ]
        other = self.entry("CMA_OTHER_ENABLED")
        other.update(service="agent_manager", id="agent_manager:CMA_OTHER_ENABLED")
        del other["category"]
        self.check_rows(entries + [
            other,
            self.entry(
                "CMAEG_TEST_LIMIT", kind="int", default={"literal": 5},
                allowed_values=None,
            ),
            self.retired(self.entry("CMAEG_OLD_ENABLED")),
            self.entry(
                "CMAEG_COMPAT_ENABLED", status="compat_only",
                compatibility=[self.site | {"reason": "validation_only", "issue": 1}],
            ),
        ])

    def test_categories_accept_permanent_and_tracked_temporary_switches(self):
        for category in ("topology", "circuit_breaker", "rollout", "experiment"):
            with self.subTest(category=category):
                entry = self.entry(category=category)
                if category in {"rollout", "experiment"}:
                    entry.update(removal_issue=1, expires_at="2030-01-16")
                self.check_rows([entry])

    def test_new_uncategorized_switch_fails_even_with_general_issue_metadata(self):
        for expiry_policy in ("not_supported", "bounded_candidate"):
            with self.subTest(expiry_policy=expiry_policy):
                entry = self.entry(expiry_policy=expiry_policy, issues=[1])
                del entry["category"]
                self.check_rows([entry], 1, "requires category")

    def test_temporary_switches_require_both_retirement_fields(self):
        for category in ("rollout", "experiment"):
            for missing in ("removal_issue", "expires_at"):
                with self.subTest(category=category, missing=missing):
                    entry = self.entry(
                        category=category, removal_issue=1, expires_at="2030-01-16"
                    )
                    del entry[missing]
                    self.check_rows([entry], 1, "does not match its schema")

    def test_legacy_keys_cannot_bypass_explicit_temporary_metadata(self):
        for category in ("rollout", "experiment"):
            with self.subTest(category=category):
                self.check_rows(
                    [self.entry("CMAEG_REPLICAS_ENABLED", category=category)],
                    1, "does not match its schema",
                )

    def test_invalid_or_uncategorized_retirement_metadata_fails_closed(self):
        for updates in (
            {"category": "bugfix"},
            {"category": None},
            {"removal_issue": 1},
            {"expires_at": "2030-01-16"},
            {"removed_revision": "a" * 40},
        ):
            with self.subTest(updates=updates):
                self.check_rows([self.entry(**updates)], 1, "does not match its schema")
        entry = self.entry(
            category="rollout", removal_issue=1, expires_at="2030-01-16"
        )
        del entry["category"]
        self.check_rows([entry], 1, "does not match its schema")

    def test_retirement_dates_and_issues_are_strictly_typed(self):
        for field, values in (
            ("removal_issue", (0, -1, True, "1", None)),
            ("expires_at", (
                "2030-02-29", "2030-13-01", "2030-1-16", "20300116",
                "2030-01-16T00:00:00Z", "2030-01-16\n", 20300116, None,
            )),
        ):
            for value in values:
                with self.subTest(field=field, value=value):
                    entry = self.entry(
                        category="rollout", removal_issue=1, expires_at="2030-01-16"
                    )
                    entry[field] = value
                    self.check_rows([entry], 1, "does not match its schema")

    def test_expiration_boundary_and_retired_history(self):
        for expires_at, status in (
            ("2030-01-14", 1), ("2030-01-15", 0), ("2030-01-16", 0), ("2032-02-29", 0),
        ):
            with self.subTest(expires_at=expires_at):
                entry = self.entry(
                    category="experiment", removal_issue=1, expires_at=expires_at
                )
                self.check_rows([entry], status, "switch expired" if status else None)
                self.check_rows([self.retired(entry)])

    def test_compatibility_status_does_not_bypass_retirement_deadline(self):
        entry = self.entry(
            category="rollout", removal_issue=1, expires_at="2030-01-14",
            status="compat_only",
            compatibility=[self.site | {"reason": "validation_only", "issue": 1}],
        )
        self.check_rows([entry], 1, "switch expired")

    def test_retired_rows_still_require_completed_removal_evidence(self):
        entry = self.retired(self.entry())
        self.check_rows([entry])
        for field in ("removed_revision", "removal_issue"):
            with self.subTest(field=field):
                incomplete = dict(entry)
                del incomplete[field]
                self.check_rows([incomplete], 1, "does not match its schema")

    def test_legacy_category_exception_cannot_be_copied_to_a_new_key(self):
        entry = self.entry("CMAEG_REPLICAS_ENABLED")
        del entry["category"]
        self.check_rows([entry])
        self.check_rows(
            [dict(entry, key="CMAEG_NEW_ENABLED", id="event_gateway:CMAEG_NEW_ENABLED")],
            1, "requires category",
        )

    def test_existing_dependency_defaults_remain_valid(self):
        for key, dependencies in LEGACY_EG_DEPENDENCY_DEFAULTS.items():
            with self.subTest(key=key):
                entry = self.entry(
                    key, dependencies=sorted(dependencies),
                    default={
                        "dependent_rule": "enabled_when_dependencies_enabled",
                        "fallback": True,
                    },
                )
                del entry["category"]
                self.check_rows([
                    entry, *(self.entry(dep) for dep in sorted(dependencies))
                ])

    def test_new_dependency_defaults_fail_even_with_retirement_tracking(self):
        for key in ("CMAEG_TEST_ENABLED", "CMAEG_REPLICAS_ENABLED"):
            with self.subTest(key=key):
                entry = self.entry(
                    key, category="rollout", removal_issue=1, expires_at="2030-01-16",
                    default={
                        "dependent_rule": "enabled_when_dependencies_enabled",
                        "fallback": True,
                    },
                )
                self.check_rows(
                    [entry], 1,
                    "new enabled_when_dependencies_enabled pattern is forbidden",
                )

    def test_legacy_dependency_pattern_cannot_expand_or_change_fallback(self):
        key = "CMAEG_ROUTED_ADMISSION_ENABLED"
        dependency = self.entry("CMAEG_ROUTED_RECOVERY_ENABLED")
        entry = self.entry(
            key, dependencies=[dependency["key"]],
            default={
                "dependent_rule": "enabled_when_dependencies_enabled", "fallback": True,
            },
        )
        self.check_rows([entry, dependency])
        for change in (
            {"dependencies": []},
            {"dependencies": [dependency["key"], "CMAEG_TEST_ENABLED"]},
            {"default": {
                "dependent_rule": "enabled_when_dependencies_enabled", "fallback": False,
            }},
            {"default": {"dependent_rule": "enabled_when_dependencies_enabled"}},
        ):
            with self.subTest(change=change):
                self.check_rows(
                    [entry | change, dependency, self.entry()], 1,
                    "new enabled_when_dependencies_enabled pattern is forbidden",
                )

    def test_history_rejects_net_growth_below_ceiling_but_accepts_replacement(self):
        old, new = self.entry("CMAEG_OLD_ENABLED"), self.entry()
        self.check_rows([old])
        base = self.commit_catalog()
        self.check_rows(
            [old, new], 1, "active boolean count increased from 1 to 2", base=base
        )
        self.check_rows([self.retired(old), new], base=base)

    def test_later_pr_cannot_reuse_capacity_freed_by_an_earlier_retirement(self):
        old, retained = self.entry("CMAEG_OLD_ENABLED"), self.entry()
        self.check_rows([old, retained])
        base = self.commit_catalog()
        self.check_rows([self.retired(old), retained], base=base)
        base = self.commit_catalog()
        self.check_rows(
            [self.retired(old), retained, self.entry("CMAEG_NEW_ENABLED")],
            1, "active boolean count increased from 1 to 2", base=base,
        )

    def test_history_prevents_returning_a_categorized_legacy_key_to_exempt_status(self):
        entry = self.entry("CMAEG_REPLICAS_ENABLED")
        self.check_rows([entry])
        base = self.commit_catalog()
        del entry["category"]
        self.check_rows([entry], 1, "switch category cannot be removed", base=base)

    def test_history_prevents_restoring_a_removed_dependency_default(self):
        entry = self.entry("CMAEG_ROUTED_ADMISSION_ENABLED")
        dependency = self.entry("CMAEG_ROUTED_RECOVERY_ENABLED")
        self.check_rows([entry, dependency])
        base = self.commit_catalog()
        entry.update(
            dependencies=[dependency["key"]],
            default={
                "dependent_rule": "enabled_when_dependencies_enabled", "fallback": True,
            },
        )
        self.check_rows(
            [entry, dependency], 1, "dependency default cannot be reintroduced", base=base
        )


if __name__ == "__main__":
    unittest.main()
