"""Catalog governance mutations exercise the production registry CLI."""

import io
import json
import shutil
import subprocess
import tempfile
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import patch

from .schema import CATALOG
from .test_fixtures import row
from .validate import (
    LEGACY_EG_DEPENDENCY_DEFAULTS,
    LEGACY_UNCATEGORIZED_EG_BOOLS,
    MAX_ACTIVE_EG_BOOLS,
)
from switch_registry_scan import main

SCHEMA = Path(__file__).resolve().parents[3] / CATALOG / "schema.json"


class GovernanceTests:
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
        crate = self.root / "api/crates/demo"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "demo"\nversion = "0.1.0"\n'
        )
        (crate / "src/lib.rs").write_text("pub fn fixture() {}\n")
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
        key = "CMAEG_LEGACY_DEPENDENT_ENABLED"
        dependency = self.entry("CMAEG_LEGACY_BASE_ENABLED")
        entry = self.entry(
            key, dependencies=[dependency["key"]],
            default={
                "dependent_rule": "enabled_when_dependencies_enabled", "fallback": True,
            },
        )
        self.check_rows(
            [entry, dependency], 1,
            "new enabled_when_dependencies_enabled pattern is forbidden",
        )
        with patch.dict(
            "switch_registry.validate.LEGACY_EG_DEPENDENCY_DEFAULTS",
            {key: frozenset({dependency["key"]})},
            clear=True,
        ):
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
        entry = self.entry("CMAEG_LEGACY_DEPENDENT_ENABLED")
        dependency = self.entry("CMAEG_LEGACY_BASE_ENABLED")
        self.check_rows([entry, dependency])
        base = self.commit_catalog()
        entry.update(
            dependencies=[dependency["key"]],
            default={
                "dependent_rule": "enabled_when_dependencies_enabled", "fallback": True,
            },
        )
        with patch.dict(
            "switch_registry.validate.LEGACY_EG_DEPENDENCY_DEFAULTS",
            {entry["key"]: frozenset({dependency["key"]})},
            clear=True,
        ):
            self.check_rows(
                [entry, dependency], 1, "dependency default cannot be reintroduced", base=base
            )
