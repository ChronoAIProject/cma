"""Replay the production audit controls using the pinned verifier."""

from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from cargo_inputs import Target
from controls import assertions
from generate import generate
from proof_engine import CONTROL_ERROR, inspect, run, verify
from refusals import Refusal


SOURCE = """#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("grade_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Sample { pub tally: u8 }

impl Sample {
    #[cfg_attr(verus_keep_ghost, verus_spec(value =>
        ensures within(self.tally, value)
    ))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn passes(&self) -> bool {
        self.tally >= 4
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures matches_extra(input, value)))]
pub fn extra(input: u8) -> bool {
    input == 9
}
"""

SPEC = """verus! {
pub open spec fn within(tally: u8, value: bool) -> bool {
    value == (tally >= 4)
}
pub open spec fn matches_extra(input: u8, value: bool) -> bool {
    value == (input == 9)
}
}
"""

CLIENT = """use audit_fixture::{extra, Sample};
use vstd::prelude::*;

verus! {
pub fn grade_client() {
    let passed = (Sample { tally: 4 }).passes();
    assert(passed); // checks within with grade_client in minimum_grade
}
pub fn extra_client() {
    let matched = extra(9);
    assert(matched); // checks matches_extra with extra_client in exact_match
}
}
"""

ALTERNATE_METHOD = """
impl Sample {
    #[cfg_attr(verus_keep_ghost, verus_spec(value => ensures nonzero(self.tally, value)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn remaining(&self) -> bool {
        self.tally != 0
    }
}
"""

ALTERNATE_SPEC = """
verus! {
pub open spec fn nonzero(tally: u8, value: bool) -> bool {
    value == (tally != 0)
}
}
"""

ALTERNATE_CLIENT = """
verus! {
pub fn remaining_client() {
    let remaining = (Sample { tally: 1 }).remaining();
    assert(remaining); // checks nonzero with remaining_client in remaining_tally
}
}
"""


class ProofAuditControls(unittest.TestCase):
    def fixture(self, source=SOURCE, spec=SPEC, client=CLIENT):
        crate = Path(self.enterContext(TemporaryDirectory()))
        for relative, contents in {"src/lib.rs": source, "src/grade_spec.rs": spec,
                                   "formal/client/client.rs": client}.items():
            path = crate / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(contents, encoding="utf-8")
        target = Target("audit_fixture", "lib", "src/lib.rs", "2021")
        inventory = inspect(crate, [target])
        rows = generate(crate, inventory, package_name=target.name)
        return crate, target, inventory, rows

    def test_omission_cannot_ignore_failure_or_an_unchanged_result(self):
        crate, target, inventory, rows = self.fixture()
        for mode in ("failure", "unchanged"):
            with self.subTest(mode=mode):
                original = None
                omissions = 0

                def replay(work, params, *args, **kwargs):
                    nonlocal original, omissions
                    if "--export" in params:
                        original = run(work, params, *args, **kwargs)
                        return original
                    if "ensures within(" not in (work / target.root).read_text():
                        self.assertIsNotNone(original)
                        omissions += 1
                        if mode == "failure":
                            raise Refusal("PROOF-FAILED", "incomplete omission run")
                        return original
                    return run(work, params, *args, **kwargs)

                with patch("proof_engine.run", side_effect=replay), redirect_stdout(StringIO()):
                    with self.assertRaises(Refusal) as error:
                        verify(crate, rows, [target], inventory, assertions(crate / "formal/client"))
                self.assertEqual(error.exception.code, "PROOF-FAILED" if mode == "failure" else CONTROL_ERROR)
                self.assertEqual(omissions, 1)
                self.assertEqual((crate / target.root).read_text(), SOURCE)

    def test_whole_target_missing_method_is_refused_with_both_real_clients(self):
        crate, target, inventory, rows = self.fixture()
        output = StringIO()
        with redirect_stdout(output):
            verify(crate, rows, [target], inventory, assertions(crate / "formal/client"))

        receipt = output.getvalue()
        self.assertIn("audit rejected [PROOF-CLAIM] missing statement Sample::passes\n", receipt)
        self.assertIn("audit rejected [INV-CFG] conditional executable body in ", receipt)
        self.assertIn("audit rejected [INV-UNLISTED] function inventory mismatch\n"
                      "Sample::passes: no row, found lib.rs\n", receipt)
        self.assertIn("whole crate with statement removed audit_fixture Sample::passes", receipt)
        self.assertIn("audit rejected [PROOF-MISSING] missing successful Verus check Sample::passes\n", receipt)
        self.assertIn("external client ", receipt)
        self.assertIn("whole crate with client ", receipt)
        self.assertNotIn("audit omission open", receipt)
        self.assertEqual([row["status"] for row in rows], ["proved", "proved"])
        self.assertEqual((crate / "src/lib.rs").read_text(), SOURCE)

    def test_omits_a_method_outside_explicitly_verified_impl(self):
        source = SOURCE.replace("\nimpl Sample", "\n#[cfg_attr(verus_keep_ghost, verus_verify)]\nimpl Sample")
        source += ALTERNATE_METHOD
        crate, target, inventory, rows = self.fixture(source, SPEC + ALTERNATE_SPEC, CLIENT + ALTERNATE_CLIENT)
        output = StringIO()
        with redirect_stdout(output):
            verify(crate, rows, [target], inventory, assertions(crate / "formal/client"))

        receipt = output.getvalue()
        self.assertIn("audit rejected [PROOF-CLAIM] missing statement Sample::remaining\n", receipt)
        self.assertIn("Sample::remaining: no row, found lib.rs\n", receipt)
        self.assertIn("audit rejected [INV-CFG] conditional executable body in ", receipt)
        self.assertIn("audit rejected [PROOF-MISSING] missing successful Verus check Sample::remaining\n", receipt)
        self.assertIn("external client ", receipt)
        self.assertIn("whole crate with client ", receipt)
        self.assertEqual([row["status"] for row in rows], ["proved", "proved", "proved"])
        self.assertEqual((crate / target.root).read_text(), source)

    def test_statement_span_belongs_to_unannotated_function_owner(self):
        from inventory import source_annotations

        source = """
#[cfg_attr(verus_keep_ghost, verus_verify)]
struct Shape;

impl Shape {
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    #[cfg_attr(verus_keep_ghost, verus_spec(out => ensures recorded(out)))]
    fn selected() {}

    #[doc = "verus_verify"]
    #[cfg_attr(verus_keep_ghost, verus_spec(out => ensures independent(out)))]
    fn separate() {}
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Shape {
    #[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inherited(out)))]
    fn another() {}
}

macro_rules! declare {
    () => {
        #[cfg_attr(verus_keep_ghost, verus_spec(out => ensures expanded(out)))]
        fn from_macro() {}
    };
}
"""
        data = source.encode()
        spans = source_annotations(source).standalone_statements
        self.assertEqual([data[first:last].decode() for first, last in spans],
                         ["#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures independent(out)))]"])

    def test_only_function_level_termination_fields_affect_preference(self):
        from inventory import no_termination_clause

        prefix = 'Some (Expr ":decrease (fake)" (Nested :decrease ((expr)))) '
        self.assertTrue(no_termination_clause(prefix + ":decrease () :decrease_when None :decrease_by None"))
        self.assertFalse(no_termination_clause(prefix + ":decrease ((expr)) :decrease_when None :decrease_by None"))
        self.assertFalse(no_termination_clause(prefix + ":decrease () :decrease_when Some (Expr) :decrease_by None"))
        self.assertFalse(no_termination_clause(prefix))
