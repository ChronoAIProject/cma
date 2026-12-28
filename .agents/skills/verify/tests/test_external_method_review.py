"""Check review of calls to inherent methods owned by another crate."""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from audit import WRAPPER, audit, core_edges, local_calls
from cargo_inputs import Target
from inventory import compile_inventory, external_method_name, mir_evidence
from review import Review
from tool_pins import RUST


DECLARATIONS = """pub struct Flint;
pub struct Quartz;
pub struct Sand;
"""
FLINT = """impl Flint {
    pub fn blend(n: u8) -> u8 { n }
    pub fn shade(&self, n: u8) -> u8 { n }
}
"""
QUARTZ = """impl Quartz {
    pub fn blend(n: u8) -> u8 { n + 3 }
    pub fn shade(&self, n: u8) -> u8 { n + 4 }
}
"""
SAND = "impl Sand { pub fn sift() {} }\n"
MACRO = """macro_rules! with_both {
    ($binding:ident, $call:expr) => {{
        let $binding = palette::Flint;
        let first = $call;
        let $binding = palette::Quartz;
        first + $call
    }};
}
"""


def compile_fixture(root, implementations, selected_type, *,
                    expression="Lens::blend(mark) + _lens.shade(mark) + Lens::blend(mark)", prelude=""):
    source = root / "src"
    source.mkdir(parents=True)
    (root / "pigment.rs").write_text(DECLARATIONS + implementations)
    env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
    subprocess.run(["rustc", "--edition", "2021", "--crate-name", "pigment", "--crate-type", "rlib",
                    "pigment.rs", "-o", "libpigment.rlib"],
                   cwd=root, env=env, check=True, timeout=10)
    (source / "lib.rs").write_text(f"""{prelude}use palette::{selected_type} as Imported;
pub type Lens = Imported;

pub fn anchor(mark: u8) -> u8 {{
    mark
}}

pub fn tint(mark: u8, _lens: &Lens) -> u8 {{
    let _ = anchor(mark);
    {expression}
}}
""")
    target = Target("portrait", "lib", "src/lib.rs", "2021",
                    args=["--extern", "palette=libpigment.rlib"])
    inv = compile_inventory(root, target)
    common = dict(file="lib.rs", decision="Keep the anchor", reason="Fixture contract",
                  category="fixture", client="pins", boundary="observed", kind="deciding")
    inv.functions["anchor"].predicate = "anchored"
    inv.functions["anchor"].statement = "ensures anchored"
    rows = [
        dict(common, function="anchor", status="proved", predicate="anchored", control="anchor-input"),
        dict(common, function="tint", status=WRAPPER, predicate="anchor", control=""),
    ]
    audit(inv, rows)
    return inv, rows


class ExternalMethodReview(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))

    def compare(self, implementations, selected_type, *, before=FLINT + QUARTZ,
                original_type="Flint", calls=3, **fixture):
        original, old_rows = compile_fixture(self.root / "old", before, original_type, **fixture)
        candidate, rows = compile_fixture(self.root / "new", implementations, selected_type, **fixture)
        self.assertEqual(original.functions["tint"].text, candidate.functions["tint"].text)
        for inv in (original, candidate):
            graph = local_calls(inv.functions)
            self.assertEqual(graph["tint"], ("anchor",) + (None,) * calls)
            self.assertEqual(core_edges(graph, "tint", "anchor"), [("tint", "anchor")])
        report = Review()
        selected = report.compare(self.root / "new", self.root / "old", candidate, original,
                                  rows, old_rows, package_name="portrait",
                                  root=self.root, previous_root=self.root)
        return report.entries, selected

    def test_unrelated_external_impl_preserves_the_target(self):
        self.assertEqual(self.compare(SAND + FLINT + QUARTZ, "Flint"), ([], set()))

    def test_redirect_requires_review_when_the_new_impl_takes_the_old_ordinal(self):
        entries, selected = self.compare(QUARTZ + FLINT, "Quartz")
        self.assertEqual(selected, {"anchor-input"})
        entry, = entries
        self.assertEqual((entry["code"], entry["kind"]), ("RULE-UNPROVED", "delegation"))
        for side, owner in (("old", "Flint"), ("new", "Quartz")):
            self.assertIn("Proof route\ntint -> anchor (call 1)", entry[side])
            self.assertIn("Other calls", entry[side])
            for index, method in enumerate(("blend", "shade", "blend"), 2):
                self.assertRegex(entry[side], rf"tint -> pigment::{owner}::{method} \[\w+\] "
                                              rf"\(outside local graph\) \(call {index}\)")

    def test_duplicate_expansion_spans_leave_the_impl_owners_unresolved(self):
        inv, _ = compile_fixture(self.root / "macro", FLINT + QUARTZ, "Flint",
                                 expression="with_both!(glass, glass.shade(mark))", prelude=MACRO)
        graph = local_calls(inv.functions)
        self.assertEqual(graph["tint"], ("anchor", None, None))
        self.assertEqual(core_edges(graph, "tint", "anchor"), [("tint", "anchor")])
        names = inv.functions["tint"].outside_calls
        self.assertEqual(set(names), {2, 3})
        for index, ordinal in ((2, 0), (3, 1)):
            self.assertRegex(names[index],
                             rf"^pigment::\{{impl#{ordinal}\}}::shade \[\w+\] \(impl owner unresolved\)$")

    def test_raw_method_keeps_its_owner_when_impls_are_renumbered(self):
        methods = (FLINT + QUARTZ).replace("blend", "r#match")
        result = self.compare(SAND + methods, "Flint", before=methods,
                              expression="Lens::r#match(mark)", calls=1)
        self.assertEqual(result, ([], set()))

    def test_raw_method_redirect_under_an_unchanged_ordinal(self):
        before = (FLINT + QUARTZ).replace("blend", "r#match")
        after = (QUARTZ + FLINT).replace("blend", "r#match")
        entries, selected = self.compare(after, "Quartz", before=before,
                                         expression="Lens::r#match(mark)", calls=1)
        self.assertEqual(selected, {"anchor-input"})
        entry, = entries
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        for side, owner in (("old", "Flint"), ("new", "Quartz")):
            self.assertIn(f"pigment::{owner}::r#match", entry[side])

    def test_moving_the_impl_into_the_type_module_preserves_the_owner(self):
        body = " { pub fn mix(n: u8) -> u8 { n } }"
        module = "pub mod tones { pub struct Ink;"
        before = module + " } impl tones::Ink" + body
        after = module + " impl Ink" + body + " }"
        result = self.compare(after, "tones::Ink", before=before, original_type="tones::Ink",
                              expression="Lens::mix(mark)", calls=1)
        self.assertEqual(result, ([], set()))

    def test_repeated_macro_call_with_one_target_detects_a_redirect(self):
        entries, selected = self.compare(
            QUARTZ + FLINT, "Quartz", calls=2, expression="twice!(Lens::blend(mark))",
            prelude="macro_rules! twice { ($x:expr) => { $x + $x }; }\n")
        self.assertEqual(selected, {"anchor-input"})
        entry, = entries
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        for side, owner in (("old", "Flint"), ("new", "Quartz")):
            self.assertEqual(entry[side].count(f"pigment::{owner}::blend"), 2)
            self.assertIn("Proof route\ntint -> anchor (call 1)", entry[side])

    def test_conflicting_owners_at_identical_spans_require_review(self):
        entries, selected = self.compare(FLINT + QUARTZ, "Flint", calls=2, prelude=MACRO,
                                         expression="with_both!(glass, glass.shade(mark))")
        self.assertEqual(selected, {"anchor-input"})
        entry, = entries
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        self.assertEqual(entry["new"].count("impl owner unresolved"), 2)

    def test_shared_target_with_a_missing_mir_call_remains_unresolved(self):
        def incomplete(folder):
            safe, calls = mir_evidence(folder)
            repeated, = [targets for body in calls.values() for targets in body.values()
                         if len(targets) == 2]
            repeated.pop()
            return safe, calls

        with patch("inventory.mir_evidence", incomplete):
            inv, _ = compile_fixture(
                self.root / "partial", FLINT + QUARTZ, "Flint", expression="twice!(Lens::blend(mark))",
                prelude="macro_rules! twice { ($x:expr) => { $x + $x }; }\n")
        self.assertTrue(inv.functions["tint"].unresolved_impl)
        self.assertEqual(local_calls(inv.functions)["tint"], ("anchor", None, None))
        self.assertEqual(sum("impl owner unresolved" in name
                             for name in inv.functions["tint"].outside_calls.values()), 2)

    def test_qualified_owner_requires_the_same_crate_and_method(self):
        for malformed in ("pigment::::blend", "other::Ink::blend", "pigment::Ink::build",
                          "other::<impl pigment::Ink>::blend", "pigment::<impl other::Ink>::blend",
                          "pigment::Ink::::blend"):
            with self.subTest(malformed=malformed):
                self.assertEqual(external_method_name("pigment", "blend", malformed), "")
        for valid in ("pigment::Ink::<u8>::blend::<u16>", "pigment::tones::Ink::blend"):
            self.assertEqual(external_method_name("pigment", "blend", valid), valid)

    def test_generic_impl_move_preserves_the_type_and_arguments(self):
        module = "pub mod tools { pub struct Pen<T>(pub T);"
        body = " { pub fn stroke(n: u8) -> u8 { n } }"
        before = module + " } impl tools::Pen<u8>" + body
        after = module + " impl Pen<u8>" + body + " }"
        alias = " pub type Fine = tools::Pen<u8>;"
        result = self.compare(after + alias, "Fine", before=before + alias, original_type="Fine",
                              expression="Lens::stroke(mark)", calls=1)
        self.assertEqual(result, ([], set()))

    def generic_method(self, new_type, padding=""):
        method = """pub struct Brush<T>(pub T);
pub type Stroke = Brush<(u8, [u8; 2])>;
impl<T> Brush<T> {
    pub fn r#match<U, const N: usize>(n: u8) -> u8 {
        n + (core::mem::size_of::<U>() + N) as u8
    }
}
"""
        source = method + "pub type Width = [u8; 2];"
        new = padding + method + f"pub type Width = [{new_type}; 2];"
        return self.compare(new, "Stroke", before=source, original_type="Stroke",
                            expression="Lens::r#match::<palette::Width, 3>(mark)", calls=1)

    def test_explicit_generic_call_survives_unrelated_impl_insertion(self):
        self.assertEqual(self.generic_method("u8", SAND), ([], set()))

    def test_explicit_generic_argument_change_requires_review(self):
        entries, selected = self.generic_method("u16")
        self.assertEqual(selected, {"anchor-input"})
        entry, = entries
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        for side, size in (("old", "u8"), ("new", "u16")):
            self.assertIn(f"pigment::Brush::<(u8, [u8; 2])>::r#match::<[{size}; 2], 3>", entry[side])
            self.assertIn("Proof route\ntint -> anchor (call 1)", entry[side])

    def conflicting_target(self, original, replacement, compare):
        def change_call(folder):
            edits = 0
            for path in folder.glob("*.StateTransform.after.mir"):
                text = path.read_text(encoding="utf-8")
                if original in text:
                    edits += 1
                    path.write_text(text.replace(original, replacement), encoding="utf-8")
            self.assertEqual(edits, 1)
            return mir_evidence(folder)

        with patch("inventory.mir_evidence", change_call):
            entries, selected = compare()
        self.assertEqual(selected, {"anchor-input"})
        entry, = entries
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        for side in ("old", "new"):
            self.assertIn("impl owner unresolved", entry[side])
            self.assertIn("Proof route\ntint -> anchor (call 1)", entry[side])

    def test_conflicting_method_arguments_keep_the_review(self):
        self.conflicting_target("r#match::<[u8; 2], 3>", "r#match::<[u16; 2], 3>",
                                lambda: self.generic_method("u8"))

    def test_conflicting_receiver_keeps_the_review(self):
        self.conflicting_target("pigment::Flint::shade", "pigment::Quartz::shade",
                                lambda: self.compare(FLINT + QUARTZ, "Flint", calls=1,
                                                     expression="_lens.shade(mark)"))
