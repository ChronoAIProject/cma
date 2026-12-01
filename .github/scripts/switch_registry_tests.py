"""Mutation tests use the same gate entry point as Repository checks."""

import io
import json
import shutil
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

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
