"""Compare compiler inventories and carry proof evidence through the check phases."""

from contextlib import ExitStack
from dataclasses import dataclass
from importlib.util import find_spec
import json
import stat
import subprocess
from pathlib import Path

from audit import CLAIM, OPEN, audit, check_body, counts, table
from catalog import (ACCEPTANCE, LIBRARY_BOUNDARIES, ORIGINAL, boundary_target, compare_logic, coverage,
                     has_coverage, previous_registry, read_library_boundaries, read_registry)
from controls import assertions, prepare
from evidence_json import evidence_file
from generate import compare, generate, render, replace_many, source_marker
from inventory import Inventory
import cargo_inputs
import delegation_receipts
import proof_engine as engine
from ratchet import MarkedItem, PENDING, UNMARKED, compare as ratchet
from refusals import Refusal, diagnostic, require
from review import Review
from scope import previous_packages, proof_consumers, select, selection_index, snapshot


@dataclass
class Compared:
    directory: Path
    previous: Path | None
    targets: list
    inventory: Inventory
    original: Inventory
    rows: list
    old_rows: list
    controls: object
    claims: dict


@dataclass(frozen=True)
class ExportRows:
    package: str
    package_id: str
    directory: Path
    library: str
    root: str
    edition: str
    platform: str | None
    features: frozenset[str]
    effective_cfgs: frozenset[tuple[str, str | None]]
    fingerprint: int
    output: Path
    content: bytes


def package_path(package):
    return Path(package["manifest_path"]).parent


def inspect(package, workspace, api, *, base_revision=None, refresh=None):
    path = package_path(package)
    targets = cargo_inputs.build(package, workspace, api, base_revision=base_revision)
    # The compiled item list comes from rustc and rustdoc in both cases. Verify
    # Verus conditions where the crate uses the proof toolchain.
    with_verus = any(b"verus_keep_ghost" in file.read_bytes() for file in (path / "src").rglob("*.rs"))
    if with_verus:
        check_body(path / "src", path / "formal/client")
    return engine.inspect(path, targets, with_verus, refresh=refresh), targets


def marked(crate, inventory, rows, root, *, prior_obligations=False):
    by_name = {row["function"]: row for row in rows}
    result = {}
    for name, fn in inventory.functions.items():
        status = source_marker(fn)
        row = by_name.get(name, {})
        file = (crate / (fn.path or "src/" + fn.file)).relative_to(root).as_posix()
        fingerprint = json.dumps([fn.text, fn.expansion, fn.docs, fn.statement, fn.file], ensure_ascii=True)
        known_open = prior_obligations and row.get("status") in PENDING
        result[name] = MarkedItem(status, row.get("reason", fn.docs), fingerprint, file, fn.start, known_open)
    return result


def prior_coverage(tree, packages):
    legacy = tree / "api/formal/coverage.tsv"
    if not has_coverage(tree / "api"):
        return {}
    rows = table(legacy, ORIGINAL)
    keys = {row["function"] for row in rows}
    files = {Path(row["file"]) for row in rows}
    require(rows and len(rows) == len(keys) and all(not path.is_absolute() and ".." not in path.parts
                                                   for path in files),
            "TABLE-FORMAT", "Cannot infer ownership from malformed prior coverage")
    matches = [name for name, package in packages.items()
               if all((package_path(package) / "src" / path).is_file() for path in files)]
    require(len(matches) == 1, "TABLE-OWNER", f"Prior coverage needs a unique package owner: {sorted(matches)}")
    return {matches[0]: rows}


def own_tables(checkout, packages, *, names=None):
    directories = {name: package_path(package) for name, package in packages.items()}
    expected = {path / "formal/coverage.tsv" for path in directories.values()}
    package_dirs = tuple(path.resolve() for path in directories.values())
    for name in sorted(directories.keys() if names is None else names):
        crate = directories[name]
        if has_coverage(crate, package_dirs=package_dirs):
            # Git lists the physical path when the owning crate aliases formal.
            expected.add((crate / "formal/coverage.tsv").resolve(strict=True))
    roots = ["api"]
    if names is not None:
        directories = {name: path.relative_to(checkout.root) for name, path in directories.items()}
        selected = [directories[name] for name in sorted(names)]
        roots = [f":(literal){path.as_posix()}" for path in selected]
        # A nested workspace member owns its files independently of its parent.
        roots.extend(f":(exclude,literal){path.as_posix()}"
                     for name, path in sorted(directories.items())
                     if name not in names and any(path.is_relative_to(parent) for parent in selected))
    with selection_index(checkout) as env:
        paths = checkout.git("ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", *roots, env=env)
    paths = set(paths.stdout.split("\0"))
    for rel in sorted(paths):
        path = checkout.root / rel
        if path.name != "coverage.tsv" or path in expected:
            continue
        try:
            mode = path.lstat().st_mode
        except FileNotFoundError:
            continue
        require(stat.S_ISDIR(mode), "TABLE-LOCATION", f"Misplaced table {rel}")


class Session:
    def __init__(self, checkout, packages, selection, mode, write=False):
        self.checkout = checkout
        self.packages = packages
        self.selection = selection
        self.mode = mode
        self.scoped_names = frozenset(selection.crates) if mode == "crate-comparison" else None
        self.writing = write
        self.exports = []
        self.proofs_complete = False
        self.stack = ExitStack()
        self.report = Review()
        self.errors = []
        self.boundary_calls = []
        self.boundary_review = Review()
        self.tasks = []
        self.prepared = {}
        self.prepared_consumers = {}
        self.attempted = set()
        self.measures = {}
        self.mutation_results = {}
        self.boundary_results = {}
        self.previous_tree = None
        self.old_members = {}
        self.current_registry = {}
        self.old_registry = {}
        self.library_boundaries = {}
        self.reviewed_delegations = []
        self.ready = False
        self.prior_tables = {}

    def close(self):
        self.exports.clear()
        self.writing = False
        self.proofs_complete = False
        self.stack.close()

    @property
    def replay_options(self):
        return {"refresh": self} if self.writing else {}

    def writable(self, dependency):
        target = dependency.target
        name = target.env["CARGO_PKG_NAME"]
        if (not self.writing or name not in self.selection.crates
                or name in self.selection.integration_suites):
            return False
        package = self.packages[name]
        directory = package_path(package)
        require(package["name"] == name and package["id"] == dependency.package_id
                and directory == dependency.crate == directory.resolve()
                and target.env["CARGO_MANIFEST_DIR"] == str(directory)
                and target.env["CARGO_PKG_VERSION"] == package["version"] and target.kind == "lib",
                "BUILD-FAILED", f"{name}: mismatched writable proof producer")
        return True

    def record_export(self, dependency, rows):
        """Keep every verified replay until the independent package proof finishes."""
        target = dependency.target
        name = target.env["CARGO_PKG_NAME"]
        require(rows and any(row["status"] == "proved" for row in rows)
                and all(row["status"] != CLAIM and row["crates"] == name for row in rows),
                "PROOF-MISSING", f"{name}: incomplete verified export rows")
        self.exports.append(ExportRows(
            package=name, package_id=dependency.package_id, directory=dependency.crate,
            library=target.name, root=target.root, edition=target.edition, platform=target.platform,
            features=frozenset(dependency.features), effective_cfgs=target.effective_cfgs,
            fingerprint=dependency.fingerprint, output=dependency.output,
            content=render(rows).encode("utf-8")))

    def check_exports(self):
        final = {}
        for export in self.exports:
            name = export.package
            item = self.prepared.get(name)
            require(item is not None and item.rows and item.directory == export.directory
                    and self.packages[name]["id"] == export.package_id,
                    "PROOF-MISSING", f"{name}: missing independent writable package proof")
            libraries = [target for target in item.targets if target.kind == "lib"
                         and target.name == export.library and target.root == export.root
                         and target.edition == export.edition and target.platform == export.platform
                         and target.env["CARGO_PKG_NAME"] == name
                         and target.env["CARGO_MANIFEST_DIR"] == str(export.directory)]
            require(len(libraries) == 1, "PROOF-MISSING", f"{name}: missing independent library proof")
            target, = libraries
            if name not in final:
                final[name] = render(item.rows).encode("utf-8")
            require(target.features == export.features and target.effective_cfgs == export.effective_cfgs
                    and export.content == final[name], "TABLE-STALE",
                    f"Generated table differs for {name} in verified library {export.library} "
                    f"({export.output.name}, fingerprint {export.fingerprint})")

    def configure(self):
        own_tables(self.checkout, self.packages, names=self.scoped_names)
        self.current_registry = read_registry(self.checkout.root / ACCEPTANCE, names=self.scoped_names)
        self.library_boundaries = read_library_boundaries(self.checkout.root, names=self.scoped_names)
        for name in sorted(self.library_boundaries.keys() - self.packages.keys()):
            self.errors.append(Refusal("ACCEPT-REVIEW", f"Library boundary crate {name} is absent"))
        if self.selection.base:
            self.previous_tree = self.stack.enter_context(snapshot(
                self.checkout, self.selection.base, exact=self.mode == "crate-comparison"))
            self.old_members = previous_packages(self.checkout, self.previous_tree)
            old_skill = self.previous_tree / self.checkout.skill.relative_to(self.checkout.root)
            old_registry = previous_registry(self.previous_tree, old_skill)
            if old_registry is not None:
                self.old_registry = read_registry(old_registry, names=self.scoped_names)
            else:
                self.prior_tables = prior_coverage(self.previous_tree, self.old_members)
            previous_boundaries = read_library_boundaries(self.previous_tree, names=self.scoped_names)
            for name in sorted(previous_boundaries.keys() | self.library_boundaries.keys()):
                before = previous_boundaries.get(name, {})
                after = self.library_boundaries.get(name, {})
                for function in sorted(before.keys() | after.keys()):
                    old, new = before.get(function), after.get(function)
                    if old != new:
                        self.report.add(name, function, "library boundary", old, new, LIBRARY_BOUNDARIES)
        for name in sorted(self.current_registry.keys() | self.old_registry.keys()):
            before, after = self.old_registry.get(name), self.current_registry.get(name)
            if self.selection.base and before != after:
                self.report.entries.append({"code": "RULE-ACCEPTANCE", "crate": name, "function": "",
                                            "kind": "acceptance", "old": before, "new": after,
                                            "file": ACCEPTANCE.as_posix(),
                                            "line": 1})
            if self.selection.base and before and not after and name in self.packages:
                self.errors.append(Refusal("ACCEPT-ENTRY", f"Acceptance removed from retained crate {name}"))
            if after and name not in self.packages:
                self.errors.append(Refusal("ACCEPT-ENTRY", f"Accepted crate {name} is absent"))
            if before and after and int(after["proved"]) < int(before["proved"]):
                self.errors.append(Refusal("ACCEPT-COUNT", f"Proof count decreased for {name}"))

    def previous(self, name):
        if name not in self.old_members:
            return None, Inventory(), []
        package = self.old_members[name]
        crate = package_path(package)
        original, _ = inspect(package, self.previous_tree / "api", self.checkout.api,
                              base_revision=self.selection.base)
        package_dirs = (package_path(member).resolve() for member in self.old_members.values())
        if has_coverage(crate, package_dirs=package_dirs):
            rows = coverage(crate, package_name=name, current_format=True)
        elif name in self.prior_tables:
            rows = self.prior_tables[name]
            require({row["function"] for row in rows} <= original.functions.keys(), "TABLE-OWNER",
                    f"Prior table contains names outside the compiled inventory for {name}")
        else:
            rows = generate(crate, original, allow_unmarked=True, package_name=name)
        return crate, original, rows

    def prepare(self, *, boundary_errors=None, include_consumers=True):
        first = not self.ready
        if first:
            self.ready = True
            self.configure()
        direct = [name for name in self.selection.crates if name not in self.selection.integration_suites]
        names = self.selection.proof_crates if include_consumers else direct
        for name in names:
            if name in self.attempted:
                continue
            self.attempted.add(name)
            crate = package_path(self.packages[name])
            try:
                if self.selection.base:
                    self.report.imports(name, self.old_members.get(name), self.packages[name],
                                        self.previous_tree, self.checkout.root)
                previous, original, old_rows = self.previous(name)
                inventory, targets = inspect(self.packages[name], self.checkout.api, self.checkout.api,
                                             **self.replay_options)
                rows = generate(crate, inventory, allow_unmarked=True, package_name=name)
                audit(inventory, rows, boundary_errors=boundary_errors)
                after = marked(crate, inventory, rows, self.checkout.root)
                before = marked(previous, original, old_rows, self.previous_tree,
                                prior_obligations=name in self.prior_tables) if previous else {}
                if self.mode == "diagnostic" or self.mode == "acceptance" and not self.selection.base:
                    before = after
                accepted = name in self.current_registry or name in self.old_registry or self.mode == "acceptance"
                measure = ratchet(name, before, after, accepted=accepted,
                                  library_boundaries=self.library_boundaries.get(name))
                if name in direct or self.mode == "diagnostic":
                    self.measures[name] = {key: measure[key] for key in ("before", "after", "changes")}
                    if measure["confirmed_blocked"]:
                        self.measures[name]["confirmed_blocked"] = measure["confirmed_blocked"]
                self.report.entries.extend(measure["review"])
                self.errors.extend(Refusal(code, message) for code, message in measure["errors"])
                rows_for_comparison = [dict(row, status="proved") if row["status"] == CLAIM else row for row in rows]
                controls = None
                if self.selection.base:
                    legacy = self.previous_tree / "api/formal" if name in self.prior_tables else None
                    controls = self.report.compare(crate, previous, inventory, original, rows_for_comparison, old_rows,
                                                   package_name=name, root=self.checkout.root,
                                                   previous_root=self.previous_tree, legacy_formal=legacy)
                if self.selection.full or self.mode in {"push", "acceptance", "diagnostic", "crate-comparison"}:
                    controls = None
                claims = assertions(crate / "formal/client") if (crate / "formal/client").exists() else {}
                prepared = prepare(crate, rows, inventory) if claims or (crate / "formal/negative").exists() else ({}, {})
                by_name = {row["function"]: row for row in rows}
                for identity in sorted(after.keys() | before.keys()):
                    new, old = after.get(identity), before.get(identity)
                    if new == old:
                        continue
                    if new and old and (new.status, new.reason, new.fingerprint, new.file) == (old.status, old.reason, old.fingerprint, old.file):
                        continue
                    item = new or old
                    action = "added" if old is None else "removed" if new is None else "changed"
                    row = by_name.get(identity, {})
                    self.tasks.append({"crate": name, "function": identity, "file": item.file, "line": item.line,
                                       "change": action, "actions": actions(action, row, item.status)})
                compared = self.prepared if name in direct else self.prepared_consumers
                compared[name] = Compared(crate, previous, targets, inventory, original, rows,
                                          old_rows, (prepared, controls), claims)
            except (Refusal, OSError, ValueError) as error:
                self.errors.append(error)
        if not first:
            return
        if self.mode == "crate-comparison" and not self.writing and self.report.entries:
            try:
                self.report.entries, self.reviewed_delegations = delegation_receipts.apply(
                    self.checkout, self.selection, self.report.entries, packages=self.packages)
            except (Refusal, OSError, ValueError, subprocess.SubprocessError) as error:
                self.errors.append(error)
        removed = self.old_members.keys() - self.packages.keys()
        if self.scoped_names is not None:
            removed &= self.scoped_names
        for name in sorted(removed):
            path = Path(self.old_members[name]["manifest_path"]).relative_to(self.previous_tree).as_posix()
            self.report.entries.append({"code": "RULE-REMOVED", "crate": name, "function": "",
                                        "kind": "crate removed", "old": name, "new": "", "file": path, "line": 1})
            try:
                self.report.imports(name, self.old_members[name], None, self.previous_tree, self.checkout.root)
            except (Refusal, OSError, ValueError) as error:
                self.errors.append(error)

    @property
    def reviews(self):
        return [dict(item, label="proof-rule-change")
                for item in self.report.entries + self.boundary_review.entries]

    def run(self, phase, *, diagnostic_only=False, quick=False, logic=None):
        collect = (phase == "boundary-tests" and diagnostic_only
                   and self.mode == "crate-comparison" and not self.writing)
        if collect:
            self.prepare(boundary_errors=self.boundary_calls)
            if self.boundary_calls:
                self.failed_boundary_check()
        else:
            try:
                self.prepare(include_consumers=phase == "proofs" or self.mode == "diagnostic")
            except (KeyError, TypeError, subprocess.SubprocessError) as error:
                # Preparation has already stopped. Include any earlier package
                # findings in the same failed comparison as the terminal error.
                if self.mode != "comparison" or diagnostic_only or not self.errors:
                    raise
                self.errors.append(error)
        if self.boundary_calls or self.errors:
            errors = self.boundary_calls + self.errors
            first, *additional = map(diagnostic, errors)
            fields = {"review": self.reviews}
            # A public diagnostic contains the message and remedy only. Preserve
            # the tool status before formatting a group of inventory failures.
            if self.mode == "comparison" and not diagnostic_only:
                if any(isinstance(err, Refusal) and err.fields.get("tool_failure") for err in errors):
                    fields["tool_failure"] = True
                if additional:
                    fields["causes"] = [item["code"] for item in additional]
            if additional and self.mode != "diagnostic" and len(self.attempted | set(self.selection.crates)) > 1:
                raise Refusal(first["code"], first["detail"], additional_refusals=additional, **fields)
            # Keep the combined detail for single-package checks and the compatibility entry point.
            detail = "\n".join(f"[{item['code']}] {item['detail']}" for item in [first, *additional])
            raise Refusal(first["code"], detail, **fields)
        reviewed = ({"reviewed_delegations": self.reviewed_delegations}
                    if self.reviewed_delegations else {})
        if phase == "inventory":
            if (diagnostic_only or not self.writing) and self.mode != "diagnostic":
                for name, item in self.prepared.items():
                    compare(item.directory, item.rows, static=True, package_name=name, root=self.checkout.root)
            return {"crates": self.measures,
                    "integration_suites": sorted(set(self.selection.crates) & self.selection.integration_suites.keys()),
                    "review": self.reviews, **reviewed}
        if phase == "proofs":
            return {**self.proofs(quick=quick, logic=logic), **reviewed}
        if phase == "boundary-tests":
            return {**self.boundary_tests(), **reviewed}
        if phase == "mutation":
            return self.mutation()
        if not diagnostic_only:
            self.acceptance_counts()
        return {"review": self.reviews}

    def proofs(self, quick=False, *, logic=None):
        self.proofs_complete = False
        results = {}
        for name, item in (self.prepared | self.prepared_consumers).items():
            prepared, selected = item.controls
            if item.claims or any(row["status"] in {CLAIM, OPEN} for row in item.rows):
                engine.verify(item.directory, item.rows, item.targets, item.inventory, item.claims,
                              **self.replay_options)
                if not quick:
                    engine.negative(item.directory, item.targets, prepared, item.inventory, selected,
                                    **self.replay_options)
            require(not any(row["status"] == CLAIM for row in item.rows), "PROOF-MISSING", f"Unproved statement for {name}")
            # Keep the explicit logic refusal even when it names the saved table.
            if logic is not None and name in self.prepared:
                compare_logic(logic, item.rows)
            if not self.writing or name in self.prepared_consumers:
                compare(item.directory, item.rows, package_name=name, root=self.checkout.root)
            results[name] = counts(item.rows)
        self.check_exports()
        self.proofs_complete = True
        return {"crates": results}

    def failed_boundary_check(self):
        """Report all call refusals, with test evidence only for a complete diagnostic."""
        first, *others = self.boundary_calls
        errors = [*others, *self.errors]
        # A change in the number of open obligations cannot alter which
        # cases the target must run. It remains a failure in the receipt.
        ready = (self.prepared.keys() == self.scoped_names
                 and all(isinstance(error, Refusal) and error.code == "INV-COUNT" for error in self.errors))
        evidence = None
        if ready:
            try:
                evidence = self.boundary_tests()
            except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
                errors.append(error)
        raise Refusal(first.code, f"[{first.code}] {first}", review=self.reviews,
                      additional_refusals=list(map(diagnostic, errors)), boundary_report=evidence)

    def boundary_tests(self):
        from nextest_evidence import ListOrRun
        # Each invocation needs its own test receipts and removed-case review.
        self.boundary_results = {}
        self.boundary_review = Review()
        receipts = {}
        for name, item in self.prepared.items():
            expected = {row["boundary"] for row in item.rows if row["boundary"]}
            expected.update(assertion.test for assertion in item.claims.values())
            old_registry = self.old_registry.get(name)
            registry = self.current_registry.get(name) or old_registry
            target = boundary_target(registry)
            targets = {target["name"] for target in self.packages[name]["targets"] if "test" in target["kind"]}
            if self.mode in {"acceptance", "crate-comparison"} or registry or expected:
                require(target in targets, "BOUNDARY-MISSING", f"{name}: missing boundary test target {target}")
            # Retain cases on a renamed target, including the default target
            # before first registration and an existing destination target.
            prior_names = {boundary_target(old_registry), target}
            prior_targets = {t["name"]: t for t in self.old_members.get(name, {}).get("targets", [])
                             if t["name"] in prior_names and "test" in t["kind"]}
            if target not in targets:
                require(not prior_targets, "BOUNDARY-MISSING", f"{name}: missing boundary test target {target}")
                receipts[name] = {"reason": "no registered boundary cases or target", "tests": []}
                continue
            previous = {}
            for prior in sorted(prior_targets):
                previous[prior] = ListOrRun(self.checkout, name, prior).list(
                    self.previous_tree / "api/Cargo.toml", self.selection.base)
            ran = ListOrRun(self.checkout, name, target).run(expected)
            for prior, cases in previous.items():
                if cases - ran:
                    file = Path(prior_targets[prior]["src_path"]).relative_to(self.previous_tree)
                    self.boundary_review.tests(name, file, cases, ran)
            receipts[name] = {"target": target, "tests": sorted(ran)}
        self.boundary_results = receipts
        return {"crates": receipts, "review": self.reviews}

    def mutation(self):
        require(find_spec("mutations"), "PHASE-UNAVAILABLE", "The mutation executor is missing")
        import mutations
        from mutation_paths import workspace_packages

        current = workspace_packages(self.checkout.api, self.packages)
        previous = workspace_packages(self.previous_tree / "api", self.old_members) if self.old_members else {}
        evidence = {}
        for name, item in self.prepared.items():
            if self.mode == "acceptance":
                evidence[name] = mutations.acceptance(current[name], item.inventory)
            else:
                evidence[name] = mutations.selected(current[name], previous.get(name), item.inventory, item.original)
        self.mutation_results = evidence
        return {"crates": evidence}

    def acceptance_review(self, source):
        name, = self.selection.crates
        require(source and source.is_file(), "ACCEPT-REVIEW", f"{name}: pass --review-input with the reviewed hand edits")
        report = evidence_file(source, "ACCEPT-REVIEW", f"{name}: expected an unambiguous UTF-8 JSON review")
        with selection_index(self.checkout) as env:
            status = self.checkout.git("--no-optional-locks", "-c", "core.splitIndex=false",
                                       "status", "--porcelain", "--untracked-files=normal", env=env)
        require(isinstance(report, dict) and type(report.get("schema")) is int and
                report["schema"] == 1 and report.get("crate") == name and
                report.get("revision") == self.selection.head and isinstance(report.get("reviewer"), str) and
                report["reviewer"].strip() and not status.stdout,
                "ACCEPT-REVIEW", "Bind the independent review to the clean tested source revision")
        edits = report.get("hand_edits")
        require(isinstance(edits, list) and edits, "ACCEPT-REVIEW", f"{name}: list the hand edits")
        passed = set(self.boundary_results.get(name, {}).get("tests", []))
        item = self.prepared[name]
        functions = item.inventory.functions
        linked = {r["function"]: {r["boundary"]} for r in item.rows if r["boundary"]}
        for claim in item.claims.values():
            if claim.owner:
                linked.setdefault(claim.owner, set()).add(claim.test)
        seen = set()
        for index, row in enumerate(edits, 1):
            require(isinstance(row, dict) and row.get("outcome") == "caught"
                    and isinstance(row.get("description"), str) and row["description"].strip()
                    and isinstance(row.get("test"), str) and row["test"] in passed,
                    "ACCEPT-REVIEW", f"{name}: edit {index} must name a boundary test passed in this run")
            if "function" in row:
                require(isinstance(row["function"], str) and row["function"] in functions,
                        "ACCEPT-REVIEW", f"{name}: edit {index} must identify an inventoried function")
                require(row["test"] in linked.get(row["function"], ()), "ACCEPT-REVIEW",
                        f"{name}: edit {index} needs a registered boundary case for {row['function']}")
            identity = (row.get("function"), " ".join(row["description"].split()))
            require(identity not in seen, "ACCEPT-REVIEW", f"{name}: edit {index} duplicates a hand edit")
            seen.add(identity)
        require(name in self.mutation_results, "ACCEPT-REVIEW", f"{name}: missing mutation results")
        missing = set(self.mutation_results[name]["unmatched_functions"])
        require(missing <= {row.get("function") for row in edits}, "ACCEPT-REVIEW",
                f"Independent controls are missing for these unrepresented functions: {sorted(missing)}")
        return {"crate": name, "revision": self.selection.head, "hand_edits": len(edits)}

    def acceptance_counts(self):
        accepted = self.current_registry.keys() & self.prepared.keys()
        if not accepted:
            return
        from model_drift import load_coverage
        from model_inputs import read_registry as read_models

        coverage = {}
        for model in read_models(self.checkout.root).values():
            try:
                record, _ = load_coverage(self.checkout.root, model)
            except FileNotFoundError as error:
                raise Refusal("MODEL-INPUT", f"{model.id}: missing {model.coverage}") from error
            coverage[model.id] = set(record["crates"])
        for name, row in self.current_registry.items():
            if name in accepted:
                proved = counts(self.prepared[name].rows)["proved"]
                require(proved == int(row["proved"]), "ACCEPT-COUNT", f"{name}: expected {row['proved']} proved decisions, saw {proved}")
                models = sorted(key for key, crates in coverage.items() if name in crates)
                expected = ",".join(models) or "-"
                require(row["models"] == expected, "ACCEPT-MODELS", f"{name}: expected model list {expected}")

    def write(self, *, validate_staged=None):
        if self.exports:
            require(self.writing and self.proofs_complete and not self.errors,
                    "PROOF-MISSING", "Incomplete proof refresh")
            self.check_exports()
        replace_many(((item.directory, item.rows) for item in self.prepared.values()),
                     create_formal=True, validate_staged=validate_staged,
                     package_dirs=tuple(package_path(package).resolve() for package in self.packages.values()))


def actions(change, row, status):
    if change == "removed":
        return [{"id": "remove-obsolete-checks", "detail": "Remove obsolete clients, tests and proof controls."}]
    tasks = [{"id": "verify-inventory", "detail": "Confirm the compiler item and source marker."}]
    if status == UNMARKED:
        tasks.append({"id": "mark-function", "detail": "Add a proved rule or a justified exemption at the function."})
    if row.get("predicate"):
        tasks.append({"id": "verify-rule", "detail": row["predicate"]})
    if row.get("boundary"):
        tasks.append({"id": "run-boundary-case", "detail": row["boundary"]})
    if row.get("control"):
        tasks.append({"id": "reject-negative-controls", "detail": row["control"]})
    return tasks


def plan(checkout, packages, selection, mode):
    session = Session(checkout, packages, selection, mode)
    try:
        session.prepare()
        return {"functions": session.tasks, "review": session.reviews,
                "refusals": [diagnostic(error) for error in session.errors]}
    finally:
        session.close()


def compatibility_check(checkout, args):
    packages = checkout.metadata()
    names = args.crate or sorted(name for name, package in packages.items() if has_coverage(package_path(package)))
    require(names, "TABLE-OWNER", "No package has a coverage registration")
    require(not args.logic or len(names) == 1, "CLI-OPTIONS", "--logic takes one crate")
    require(set(names) <= set(packages), "TABLE-OWNER", "Unknown package in compatibility selection")
    # Keep the legacy roots for product selection and table writes. Extend
    # proof checks through registered imports, including missing consumer tables.
    selection = select(checkout, packages, None, names, "acceptance")
    selection.proof_dependents = proof_consumers(checkout, None, packages, set(selection.crates))
    session = Session(checkout, packages, selection, "diagnostic", args.write)
    static = args.drift or args.audit_only
    try:
        if static:
            session.run("inventory")
            for name, item in (session.prepared | session.prepared_consumers).items():
                compare(item.directory, item.rows, static=True, package_name=name, root=checkout.root)
            results = session.measures
        else:
            logic = None if args.write else args.logic
            results = session.run("proofs", quick=args.quick, logic=logic)["crates"]
            if not args.quick:
                session.boundary_tests()
                session.acceptance_counts()
                if not args.write:
                    from product import run as check_product
                    check_product(checkout, selection, packages=packages, mode="acceptance")
            if args.write:
                options = {}
                if args.logic:
                    item = next(iter(session.prepared.values()))
                    canonical = (item.directory / "formal/coverage.tsv").resolve()
                    if args.logic == canonical:
                        # Check the exact bytes about to replace the canonical table.
                        options["validate_staged"] = lambda staged: compare_logic(staged[canonical], item.rows)
                    else:
                        compare_logic(args.logic, item.rows)
                session.write(**options)
        if args.logic and static:
            compare_logic(args.logic, next(iter(session.prepared.values())).rows)
        return results
    finally:
        session.close()
