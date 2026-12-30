"""Check review locations and control declarations with unrelated fixture names."""
from dataclasses import replace
from pathlib import Path
import tempfile
import unittest

from inventory import Function, Inventory
from review import Review

OWNER = "kelp-caliper"
OLD = "api/crates/shelf/mat"
NEW = "api/crates/reef/frames/jig"


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def function(path, name, predicate="", statement="", line=2):
    return Function(path.removeprefix("src/"), line, line, line, f"fn {name}() {{}}",
                    statement=statement, predicate=predicate, line=line, path=path)


def row(path, name, predicate, control):
    return dict(function=name, file=path.removeprefix("src/"), decision=f"Use {predicate}.", status="proved",
                reason=f"Contract: {predicate}", predicate=predicate, client="check", control=control,
                category="proof", crates=OWNER, boundary="edge", kind="deciding")


class ReviewEdgeTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.head = self.root / "head"
        self.base = self.root / "base"
        self.crate = self.head / NEW
        self.previous = self.base / OLD
        self.old_path = "src/gauges/stem.rs"
        self.new_path = "src/measure/arm.rs"
        self.old = function(self.old_path, "depth", "kept", "old rule", 7)
        self.new = function(self.new_path, "depth", "kept", "new rule", 9)
        self.old_row = row(self.old_path, "depth", "kept", "reading")
        self.new_row = row(self.new_path, "depth", "kept", "reading")

    def compare(self, inventory, original, rows, old_rows, *, initial=False):
        report = Review()
        selected = report.compare(self.crate, None if initial else self.previous,
                                  inventory, original, rows, old_rows, package_name=OWNER,
                                  root=self.head, previous_root=self.base)
        return report.entries, selected

    def control_file(self, root, name, content):
        return write(root / "formal/negative" / name, content)

    def test_removed_function_reports_its_removed_control_files(self):
        content = {
            "reading-body.patch": "previous executable change\n",
            "reading-definition.patch": "previous specification change\n",
        }
        for name, text in content.items():
            self.control_file(self.previous, name, text)
        entries, _ = self.compare(Inventory(), Inventory({"depth": self.old}), [], [self.old_row])
        self.assertIn(("function removed", f"{OLD}/{self.old_path}", 7),
                      [(e["kind"], e["file"], e["line"]) for e in entries])
        self.assertEqual([(e["crate"], e["function"], e["old"], e["new"], e["file"])
                          for e in entries if e["kind"] == "control"],
                         [(OWNER, "depth", text, "", f"{OLD}/formal/negative/{name}")
                          for name, text in content.items()])

    def test_initial_import_reports_added_control_files(self):
        content = {
            "reading-body.patch": "new executable change\n",
            "reading-definition.patch": "new specification change\n",
        }
        for name, text in content.items():
            self.control_file(self.crate, name, text)
        entries, selected = self.compare(Inventory({"depth": self.new}), Inventory(), [self.new_row], [], initial=True)
        self.assertEqual(selected, {"reading"})
        self.assertIn(("statement", "", "new rule", f"{NEW}/{self.new_path}"),
                      [(e["kind"], e["old"], e["new"], e["file"]) for e in entries])
        self.assertEqual([(e["crate"], e["function"], e["old"], e["new"], e["file"])
                          for e in entries if e["kind"] == "control"],
                         [(OWNER, "depth", "", text, f"{NEW}/formal/negative/{name}")
                          for name, text in content.items()])

    def test_renamed_control_reports_old_and_new_paths(self):
        old = self.control_file(self.previous, "reading-body.patch", "first registration")
        new = self.control_file(self.crate, "sample-body.patch", "changed registration")
        entries, selected = self.compare(Inventory({"depth": self.new}), Inventory({"depth": self.old}),
                                         [dict(self.new_row, control="sample")], [self.old_row])
        self.assertEqual(selected, {"sample"})
        self.assertEqual({(e["old"], e["new"], e["file"]) for e in entries if e["kind"] == "control"},
                         {(old.read_text(), "", old.relative_to(self.base).as_posix()),
                          ("", new.read_text(), new.relative_to(self.head).as_posix()),
                          ("reading", "sample", f"{NEW}/{self.new_path}")})

    def test_initial_import_reports_scoped_definition_controls(self):
        patch = self.control_file(self.crate, "extra-limit-definition.patch", "independent fact")
        write(self.crate / "formal/client/client.rs",
              "assert(y); // checks kept as extra-limit with check in edge definition of depth\n")
        entries, _ = self.compare(Inventory({"depth": self.new}), Inventory(), [self.new_row], [], initial=True)
        self.assertEqual([(e["crate"], e["function"], e["old"], e["new"], e["file"])
                          for e in entries if e["kind"] == "control"],
                         [(OWNER, "depth", "", patch.read_text(), patch.relative_to(self.head).as_posix())])

    def test_new_delegation_replays_the_registered_core(self):
        alias = "fixture::Reading::project"
        wrapper = function(self.new_path, "project")
        inherited = dict(self.new_row, function=alias, status="proved by core", predicate="depth", control="")
        old = dict(inherited, status="no decision", predicate="", kind="no decision", client="")
        inv = Inventory({"depth": self.new, alias: wrapper})
        rows = [inherited, self.new_row]
        for before in ([old, self.new_row], [self.new_row]):
            with self.subTest(previous=len(before)):
                _, selected = self.compare(inv, inv, rows, before)
                self.assertEqual(selected, {"reading"})

    def test_delegation_selects_changed_core_links_and_their_scoped_controls(self):
        alias = function(self.new_path, "adapt")
        other = function(self.new_path, "size", "fitted", "measure")
        unused = function(self.new_path, "volume", "roomy", "estimate")
        stable = [self.new_row, row(self.new_path, "size", "fitted", "span"),
                  row(self.new_path, "volume", "roomy", "capacity")]
        link = dict(self.new_row, function="adapt", status="proved by core", predicate="depth", control="")
        original = Inventory({"depth": self.new, "adapt": alias, "size": other, "volume": unused})
        for directory in self.crate, self.previous:
            write(directory / "formal/client/client.rs",
                  "assert(y); // checks kept as extra-limit with check in edge definition of depth\n")
        old = [*stable, link]
        _, selected = self.compare(original, original, old, old)
        self.assertEqual(selected, set())
        _, selected = self.compare(original, original, [*stable, dict(link, predicate="size")], old)
        self.assertEqual(selected, {"reading", "extra-limit", "span"})

        edited = replace(alias, expansion="project!(value);")
        changed = Inventory({**original.functions, "adapt": edited})
        entries, selected = self.compare(changed, original, old, old)
        self.assertEqual(selected, {"reading", "extra-limit"})
        self.assertEqual([e["code"] for e in entries], ["RULE-UNPROVED"])
        _, selected = self.compare(Inventory({k: v for k, v in original.functions.items() if k != "adapt"}),
                                   original, stable, old)
        self.assertEqual(selected, {"reading", "extra-limit"})
