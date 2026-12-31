"""Require baseline evidence to remain separate from acceptance."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import baseline
import cli
from audit import check_tokens
from generate import generate
from inventory import Inventory
from refusals import Refusal


class BaselineTests(unittest.TestCase):
    def test_records_multiple_bad_source_tokens_and_keeps_stock_first_error(self):
        path = Path("lib.rs")
        source = b"fn admit() {}\nfn ignore() {}\n"
        with self.assertRaisesRegex(Refusal, "near admit") as stock:
            check_tokens(path, source, {path}, False)
        self.assertEqual(stock.exception.code, "INV-UNCHECKED")
        refusals = []
        check_tokens(path, source, {path}, False, refusals=refusals)
        self.assertEqual([error.code for error in refusals], ["INV-UNCHECKED"] * 2)
        self.assertIn("lib.rs:1 near admit", str(refusals[0]))
        self.assertIn("lib.rs:2 near ignore", str(refusals[1]))

    def test_collects_distinct_conditionals_in_one_file(self):
        path = Path("lib.rs")
        source = b'#[cfg(target_os = "windows")] fn first() {}\n#[cfg(feature = "alt")] fn second() {}\n'
        errors = []
        check_tokens(path, source, {path}, False, refusals=errors)
        self.assertEqual([error.code for error in errors], ["INV-CFG", "INV-CFG"])
        self.assertEqual([str(error) for error in errors], [
            "conditional executable body in lib.rs:1", "conditional executable body in lib.rs:2",
        ])

    def test_stale_obligations_do_not_hide_other_rows(self):
        with TemporaryDirectory() as temporary:
            crate = Path(temporary)
            (crate / "formal").mkdir()
            (crate / "src").mkdir()
            functions = {}
            for name in ("one", "two"):
                file = f"{name}.rs"
                (crate / "src" / file).write_text(f"// formal: no decision — Keep {name}.\npub fn {name}() {{}}\n")
                functions[name] = SimpleNamespace(
                    file=file, path=f"src/{file}", start=2, expansion=False, statement="", predicate="",
                    docs=f"formal: no decision — Keep {name}.",
                )
            (crate / "formal/obligations.tsv").write_text(
                "function\tkind\tstatus\tdecision\treason\tcategory\tlink\n"
                "one\tno decision\tno decision\tStale one\tOld\tno decision\t\n"
                "two\tno decision\tno decision\tStale two\tOld\tno decision\t\n"
            )
            with self.assertRaisesRegex(Refusal, "source marker for one"):
                generate(crate, Inventory(functions), package_name="example")
            errors = []
            rows = generate(crate, Inventory(functions), package_name="example", refusals=errors)
            self.assertEqual([row["function"] for row in rows], ["one", "two"])
            self.assertEqual([str(error).split()[-1] for error in errors], ["one", "two"])

    def test_bookkeeping_refusal_does_not_suppress_producer_or_controls(self):
        package = {"manifest_path": "/repo/api/crates/example/Cargo.toml"}
        checkout = SimpleNamespace(api=Path("/repo/api"), root=Path("/repo"))
        target = SimpleNamespace(kind="lib", name="example", prefix="", env={"CARGO_PKG_NAME": "example"})
        session = baseline.Baseline(checkout, {"example": package}, "example")
        session.inventory_errors.append(Refusal("INV-MARKER", "a stale row"))
        with patch.object(baseline.Path, "rglob", return_value=[SimpleNamespace(read_bytes=lambda: b"verus_keep_ghost")]), \
             patch.object(session, "scan"), patch.object(baseline, "own_tables"), \
             patch.object(baseline.cargo_inputs, "build", return_value=[target]), \
             patch.object(session, "inspect_targets", return_value=(Inventory(), {id(target): target})), \
             patch.object(session, "rows_and_controls", return_value=([], ({}, {}, {}))), \
             patch.object(baseline.engine, "verify_producer", return_value={"verification-results": {"verified": 1}}) as producer, \
             patch.object(baseline.engine, "audit_controls") as audit_controls, \
             patch.object(baseline, "audit"), patch.object(baseline, "confirmed"), \
             patch.object(baseline.engine, "verify_clients") as clients, \
             patch.object(baseline.engine, "check_controls") as controls:
            self.assertEqual(session.run(), (True, True))
        producer.assert_called_once()
        clients.assert_called_once()
        controls.assert_called_once()
        audit_controls.assert_not_called()
        self.assertEqual([error.code for error in session.inventory_errors], ["INV-MARKER"])
        self.assertEqual(session.skipped_audit_controls, ["example::example"])

    def test_unusable_cargo_input_leaves_proof_and_control_explicitly_unrun(self):
        checkout = SimpleNamespace(
            root=Path("/repo"), skill=Path("/repo/.agents/skills/verify"),
            revision=lambda _: "a" * 40, git=lambda *args: SimpleNamespace(stdout=""),
            metadata=lambda: {"example": {}},
        )
        with patch.object(baseline.Baseline, "run", side_effect=Refusal("BUILD-FAILED", "Cargo failed")):
            result = baseline.run(checkout, SimpleNamespace(base="HEAD", crate="example"))
        self.assertEqual(result["status"], "failed")
        self.assertEqual(result["inventory"]["refusals"][0]["code"], "BUILD-FAILED")
        for phase in ("proofs", "controls"):
            self.assertEqual(result[phase]["status"], "not-run")
            self.assertIn("unusable", result[phase]["reason"])

    def test_reports_red_baseline_exit_even_when_proofs_and_controls_pass(self):
        class Checkout:
            def __init__(self, skill):
                self.skill = skill

            def activated(self):
                from contextlib import nullcontext
                return nullcontext()

        detail = {"code": "INV-MARKER", "detail": "stale marker", "fix": "Update it"}
        output = {
            "status": "failed", "source": "a" * 40, "crate": "example",
            "inventory": {"status": "failed", "refusals": [detail]},
            "proofs": {"status": "passed", "refusals": []},
            "controls": {"status": "passed", "refusals": []},
            "refusals": [detail],
        }
        stdout, stderr = StringIO(), StringIO()
        with patch.object(cli, "Checkout", Checkout), patch.object(baseline, "run", return_value=output), \
             redirect_stdout(stdout), redirect_stderr(stderr):
            status = cli.main("/repo/.agents/skills/verify", [
                "baseline", "--base", "a" * 40, "--crate", "example", "--json",
            ])
        self.assertEqual(status, 1)
        self.assertEqual(json.loads(stdout.getvalue()), output)
        self.assertIn("First baseline refusal [INV-MARKER] stale marker", stderr.getvalue())
