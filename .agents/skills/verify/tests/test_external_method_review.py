"""Check review of calls to inherent methods owned by another crate."""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from audit import WRAPPER, audit, core_edges, local_calls
from cargo_inputs import Target
from inventory import compile_inventory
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

    def compare(self, implementations, selected_type):
        original, old_rows = compile_fixture(self.root / "old", FLINT + QUARTZ, "Flint")
        candidate, rows = compile_fixture(self.root / "new", implementations, selected_type)
        self.assertEqual(original.functions["tint"].text, candidate.functions["tint"].text)
        for inv in (original, candidate):
            graph = local_calls(inv.functions)
            self.assertEqual(graph["tint"], ("anchor", None, None, None))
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
