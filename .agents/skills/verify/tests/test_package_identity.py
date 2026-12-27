"""Exercise proof coverage and review with Cargo names independent of directories."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import tempfile
import tomllib
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from catalog import ORIGINAL, coverage
import cli
from context import Checkout
from generate import generate, render
from inventory import Function, Inventory
from proof_pipeline import Session, prior_coverage
from refusals import Refusal
from review import Review
from scope import Selection


REGISTRY = "crate\tboundary-test\tproved\tmodels\n"


def source(crate, functions):
    path = crate / "src/lib.rs"
    path.parent.mkdir(parents=True, exist_ok=True)
    lines = []
    items = {}
    for name, reason in functions.items():
        docs = f"formal: no decision — {reason}"
        text = f"pub fn {name}() {{}}"
        lines.extend((f"// {docs}", text))
        position = len(lines)
        items[name] = Function("lib.rs", position, position, position, text, docs=docs)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return Inventory(items)


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def coverage_rows(owner, functions):
    return [dict(function=name, file="lib.rs", decision=reason, status="no decision", reason=reason,
                 predicate="", client="", control="", category="no decision", crates=owner,
                 boundary="", kind="no decision")
            for name, reason in sorted(functions.items())]


def write_manifest(crate, name):
    return write(crate / "Cargo.toml", f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
                                     '[[test]]\nname = "boundary"\npath = "checks/cases.rs"\n')


def metadata(api):
    """Supply the metadata fields verify consumes from the fixture manifests."""
    members = tomllib.loads((api / "Cargo.toml").read_text())["workspace"]["members"]
    packages = []
    for directory in members:
        manifest = api / directory / "Cargo.toml"
        data = tomllib.loads(manifest.read_text())
        name = data["package"]["name"]
        targets = [{"name": t["name"], "kind": ["test"],
                    "src_path": str(manifest.parent / t["path"])} for t in data.get("test", [])]
        packages.append(dict(name=name, id=f"path+{manifest.parent.as_uri()}#{name}@0.1.0",
                             manifest_path=str(manifest), targets=targets, dependencies=[]))
    return SimpleNamespace(returncode=0, stdout=json.dumps(
        {"packages": packages, "workspace_members": [p["id"] for p in packages]}))


class PackageIdentityTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.checkout = Checkout(self.root / ".agents/skills/verify")
        self.api = self.checkout.api

    def test_coverage_owner_comes_from_the_manifest(self):
        for name, relative in (("orchid-labels", "crates/west/archive"), ("polar-tiles", "crates/east/archive")):
            with self.subTest(package=name):
                crate = self.api / relative
                write_manifest(crate, name)
                functions = {"measure": "Carry the reading."}
                inventory = source(crate, functions)
                expected = coverage_rows(name, functions)
                path = write(crate / "formal/coverage.tsv", render(expected))
                package_name = tomllib.loads((crate / "Cargo.toml").read_text())["package"]["name"]
                with self.subTest(operation="generate"):
                    self.assertEqual(generate(crate, inventory, package_name=package_name), expected)
                with self.subTest(operation="read"):
                    self.assertEqual(coverage(crate, package_name=package_name), expected)
                path.write_text(render([dict(expected[0], crates=crate.name)]))
                with self.subTest(operation="refuse the directory name"):
                    with self.assertRaises(Refusal) as error:
                        coverage(crate, package_name=package_name)
                    self.assertEqual(error.exception.code, "TABLE-OWNER")

    def test_legacy_coverage_requires_one_source_owner_and_unique_rows(self):
        directories = {"orchid-labels": "crates/west/archive", "polar-tiles": "crates/east/archive"}
        self.workspace(directories.values())
        for name, relative in directories.items():
            write_manifest(self.api / relative, name)
        with patch.object(Checkout, "cargo", return_value=metadata(self.api)):
            packages = self.checkout.metadata()
        header = "\t".join(ORIGINAL) + "\n"
        row = "measure\tlib.rs\t1-1\tCarry input.\tno decision\tReason.\t\t\t\tvalue\n"
        path = write(self.api / "formal/coverage.tsv", header + row)
        source(self.api / directories["orchid-labels"], {"measure": "Carry input."})
        self.assertEqual(list(prior_coverage(self.root, packages)), ["orchid-labels"])

        source(self.api / directories["polar-tiles"], {"measure": "Carry input."})
        with self.assertRaisesRegex(Refusal, "unique package owner.*orchid-labels.*polar-tiles") as error:
            prior_coverage(self.root, packages)
        self.assertEqual(error.exception.code, "TABLE-OWNER")

        path.write_text(header + row * 2)
        with self.assertRaises(Refusal) as error:
            prior_coverage(self.root, packages)
        self.assertEqual(error.exception.code, "TABLE-FORMAT")

    def test_review_keeps_registered_paths_for_changed_and_removed_proof_inputs(self):
        for legacy in (False, True):
            with self.subTest(legacy=legacy):
                base = self.root / f"base-{legacy}"
                crate = self.api / "crates/band/range/shifted"
                previous = base / "api/crates/west/archive"
                formal = base / "api/formal" if legacy else previous / "formal"
                old_clients = formal if legacy else formal / "client"
                new_clients = crate / "formal/client"
                package = "orchid-labels"
                negative = formal / "negative" / package if legacy else formal / "negative"
                body = write(negative / "register-body.patch", "previous body")
                if legacy:
                    write(formal / "negative" / previous.name / body.name, "unregistered body")
                definition = write(negative / "register-definition.patch", "same definition")
                old_client = write(old_clients / "client.rs",
                                   "first line\nassert(eligible()); // checks eligible as register with prove in boundary\n")
                new_client = write(new_clients / "client.rs", "first line\n")
                changed = write(crate / "formal/negative" / body.name, "new body")
                write(crate / "formal/negative" / definition.name, definition.read_text())
                function = Function("lib.rs", 2, 2, 2, "fn measure() {}", statement="eligible", predicate="eligible")
                original = Inventory({"measure": function})
                rows = [dict(coverage_rows(package, {"measure": "Carry input."})[0],
                             status="proved", control="register", predicate="eligible", client="prove")]
                review = Review()
                controls = review.compare(crate, previous, original, original, rows, rows, package_name=package,
                                          root=self.root, previous_root=base, legacy_formal=formal if legacy else None)
                self.assertEqual(controls, {"register"})
                self.assertEqual([(e["code"], e["crate"], e["file"], e["line"]) for e in review.entries], [
                    ("RULE-CONTROL", package, changed.relative_to(self.root).as_posix(), 1),
                    ("RULE-CONTROL", package, old_client.relative_to(base).as_posix(), 2),
                ])
                self.assertEqual(review.entries[0]["old"], "previous body")

                changed.unlink()
                spec = write(previous / "drivers/rules.rs", "\n" * 7 + "spec fn retired() {}\n")
                original.specs["retired"] = Function("drivers/rules.rs", 8, 8, 8, "spec fn retired() {}",
                                                    path=spec.relative_to(previous).as_posix())
                candidate = Inventory({"measure": function})
                new_client.write_text("first line\nassert(eligible()); // checks eligible as register with prove in boundary\n")
                review = Review()
                controls = review.compare(crate, previous, candidate, original, rows, rows, package_name=package,
                                          root=self.root, previous_root=base, legacy_formal=formal if legacy else None)
                self.assertIsNone(controls)
                self.assertEqual([(e["code"], e["file"], e["line"]) for e in review.entries], [
                    ("RULE-CHANGED", (previous / "drivers/rules.rs").relative_to(base).as_posix(), 8),
                    ("RULE-CONTROL", body.relative_to(base).as_posix(), 1),
                ])

    def workspace(self, directories):
        return write(self.api / "Cargo.toml", "[workspace]\nresolver = \"2\"\n"
                     f"members = {json.dumps(list(directories))}\n")

    def moved_packages(self):
        paths = {
            "orchid-labels": ("crates/west/archive", "crates/band/range/shifted"),
            "polar-tiles": ("crates/east/archive", "crates/ridge/shifted"),
        }
        parent = self.api / "crates/band"
        source(parent, {})
        files = [write(parent / "Cargo.toml", '[package]\nname = "band-base"\nversion = "0.1.0"\n'),
                 parent / "src/lib.rs", self.workspace(["crates/band", *(old for old, _ in paths.values())]),
                 write(self.api / "formal/accepted.tsv", REGISTRY)]
        inventories = {}
        for name, (old, _) in paths.items():
            crate = self.api / old
            functions = {"retained": "Carry the first reading.", "retired": "Carry the previous reading."}
            inventories[name, True] = source(crate, functions)
            files.extend([write_manifest(crate, name), crate / "src/lib.rs",
                          write(crate / "checks/cases.rs", "#[test]\nfn old_case() {}\n"),
                          write(crate / "formal/coverage.tsv", render(coverage_rows(name, functions)))])
        self.checkout.git("init", "-q")
        self.checkout.git("add", "--", *(p.relative_to(self.root).as_posix() for p in files))
        base = self.checkout.git("write-tree").stdout.strip()
        for name, (old, new) in paths.items():
            crate = self.api / new
            crate.parent.mkdir(parents=True, exist_ok=True)
            (self.api / old).rename(crate)
            (crate / "contract").mkdir()
            (crate / "checks/cases.rs").rename(crate / "contract/live.rs")
            manifest = crate / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace("checks/cases.rs", "contract/live.rs"))
            functions = {"retained": "Carry the updated reading."}
            inventories[name, False] = source(crate, functions)
            write(crate / "formal/coverage.tsv", render(coverage_rows(name, functions)))
        self.workspace(["crates/band", *(new for _, new in paths.values())])
        return paths, base, inventories

    def cargo(self, *args, **kwargs):
        api = Path(args[args.index("--manifest-path") + 1]).parent if "--manifest-path" in args else self.api
        return metadata(api)

    def test_inventory_and_review_follow_both_sides_of_real_directory_moves(self):
        paths, base, inventories = self.moved_packages()

        def inspect(package, workspace, _api, *, base_revision=None):
            self.assertTrue(Path(package["manifest_path"]).is_relative_to(workspace))
            return inventories[package["name"], base_revision is not None], []

        with (patch.object(Checkout, "cargo", side_effect=self.cargo),
              patch("proof_pipeline.inspect", side_effect=inspect),
              patch("nextest_evidence.ListOrRun.list", return_value={"old_case"}) as list_cases,
              patch("nextest_evidence.ListOrRun.run", return_value={"live_case"})):
            packages = self.checkout.metadata()
            names = sorted(paths)
            # Comparison uses a Git tree so the fixture needs no commits.
            session = Session(self.checkout, packages, Selection(base, base, [], names, names, [], False, "fixture"),
                              "crate-comparison")
            self.addCleanup(session.close)
            session.prepare()
            self.assertEqual(session.errors, [])
            with self.subTest(operation="inventory"):
                session.run("inventory")
            with self.subTest(operation="rule review"):
                removed = [entry for entry in session.reviews if entry["kind"] == "function removed"]
                changed = [entry for entry in session.reviews if entry["kind"] == "reason"]
                self.assertEqual([(e["code"], e["crate"], e["file"], e["line"]) for e in removed],
                                 [("RULE-REMOVED", name, f"api/{old}/src/lib.rs", 4)
                                  for name, (old, _) in paths.items()])
                self.assertEqual([(e["code"], e["crate"], e["file"], e["line"]) for e in changed],
                                 [("RULE-CHANGED", name, f"api/{new}/src/lib.rs", 2)
                                  for name, (_, new) in paths.items()])
            with self.subTest(operation="coverage write and proof comparison"):
                session.write()
                for name, (_, new) in paths.items():
                    self.assertEqual(coverage(self.api / new, package_name=name),
                                     coverage_rows(name, {"retained": "Carry the updated reading."}))
                self.assertEqual(sorted(session.run("proofs")["crates"]), names)
            with self.subTest(operation="removed boundary test"):
                receipt = session.run("boundary-tests")
                removed = [entry for entry in receipt["review"] if entry["code"] == "RULE-BOUNDARY"]
                self.assertEqual([(e["crate"], e["file"]) for e in removed],
                                 [(name, f"api/{old}/checks/cases.rs") for name, (old, _) in paths.items()])
                self.assertEqual(list_cases.call_count, 2)
            with self.subTest(operation="public CLI review"):
                name = names[0]
                old, _ = paths[name]
                stdout = io.StringIO()
                with (patch.object(Checkout, "revision", return_value=base),
                      redirect_stdout(stdout), redirect_stderr(io.StringIO())):
                    code = cli.main(self.checkout.skill, ["check", "--only-crate", name, "--base", base,
                                                          "--phase", "review", "--json"])
                result = json.loads(stdout.getvalue())
                self.assertEqual((code, result["schema"], result["status"], result["qualification"]),
                                 (3, 1, "review-required", "crate-phase"))
                self.assertEqual(result["selection"]["crates"], [name])
                self.assertIn(("RULE-REMOVED", name, f"api/{old}/src/lib.rs"),
                              [(e["code"], e["crate"], e["file"]) for e in result["review"]])
            with self.subTest(operation="compatibility audit"):
                write(self.api / "formal/product-inputs.json",
                      '{"shared_paths":[],"test_programs":[],"image_packages":{}}\n')
                stdout = io.StringIO()
                with (patch.object(Checkout, "revision", return_value=base),
                      redirect_stdout(stdout), redirect_stderr(io.StringIO())):
                    code = cli.main(self.checkout.skill, ["compat", "--audit-only", "--crate", names[0], "--json"])
                result = json.loads(stdout.getvalue())
                self.assertEqual(code, 0, result)
                self.assertEqual(list(result), names[:1])
            with self.subTest(operation="stale diagnostics"):
                name = names[0]
                _, new = paths[name]
                write(self.api / new / "formal/coverage.tsv", render([]))
                stdout = io.StringIO()
                with redirect_stdout(stdout), self.assertRaises(Refusal) as error:
                    session.run("inventory")
                self.assertEqual((error.exception.code, error.exception.fields["crate"]), ("TABLE-STALE", name))
                self.assertIn(f"+++ api/{new}/formal/coverage.tsv (generated)", stdout.getvalue())

    def test_base_coverage_refuses_a_directory_owner_and_generates_missing_tables_by_package(self):
        _, base, inventories = self.moved_packages()
        name = "orchid-labels"

        with (patch.object(Checkout, "cargo", side_effect=self.cargo),
              patch("proof_pipeline.inspect", return_value=(inventories[name, True], []))):
            packages = self.checkout.metadata()
            session = Session(self.checkout, packages, Selection(base, base, [], [name], [name], [], False, "fixture"),
                              "crate-comparison")
            self.addCleanup(session.close)
            session.configure()
            crate, _, rows = session.previous(name)
            self.assertEqual({row["crates"] for row in rows}, {name})

            table = crate / "formal/coverage.tsv"
            table.write_text(render([dict(row, crates=crate.name) for row in rows]))
            with self.assertRaisesRegex(Refusal, f"must cover exactly {name}") as error:
                session.previous(name)
            self.assertEqual(error.exception.code, "TABLE-OWNER")

            table.unlink()
            self.assertEqual(session.previous(name)[2], rows)
