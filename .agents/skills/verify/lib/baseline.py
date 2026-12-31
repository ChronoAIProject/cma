"""Read-only diagnostics against one exact source snapshot."""

from contextlib import ExitStack
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from audit import CLAIM, OPEN, audit, check_body, counts
from catalog import ACCEPTANCE, read_library_boundaries, read_registry
from controls import assertions, prepare
from generate import compare, confirmed, generate
from inventory import Inventory
from proof_pipeline import marked, own_tables, package_path
from refusals import Refusal, diagnostic, require
from ratchet import compare as ratchet
import cargo_inputs
import proof_engine as engine


INPUT_ERRORS = (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError)


class Baseline:
    def __init__(self, checkout, packages, name):
        self.checkout = checkout
        self.packages = packages
        self.name = name
        self.inventory_errors = []
        self.proof_errors = []
        self.control_errors = []
        self.proof_targets = []
        self.checked_controls = []
        self.dependency_controls = {}
        self.skipped_audit_controls = []
        self.proof_counts = {}

    def scan(self, crate):
        findings = []
        check_body(crate / "src", crate / "formal/client", refusals=findings)
        self.inventory_errors.extend(findings)
        unsafe = any(error.code == "INV-CFG" and any(
            detail in str(error) for detail in ("path escapes the proof scan", "include outside the approved scan",
                                                "import of source include macro", "symlinked source")
        ) for error in findings)
        require(not unsafe, "INV-CFG", f"{crate.name}: proof source containment could not be established")

    def rows_and_controls(self, crate, name, inventory):
        client = {}
        try:
            client = assertions(crate / "formal/client", refusals=self.inventory_errors)
        except INPUT_ERRORS as error:
            self.inventory_errors.append(error)
        rows = []
        try:
            rows = generate(crate, inventory, allow_unmarked=True, package_name=name,
                            refusals=self.inventory_errors, claims=client)
        except INPUT_ERRORS as error:
            self.inventory_errors.append(error)
        try:
            audit(inventory, rows, refusals=self.inventory_errors)
        except INPUT_ERRORS as error:
            self.inventory_errors.append(error)
        try:
            compare(crate, rows, static=True, package_name=name, root=self.checkout.root)
        except INPUT_ERRORS as error:
            self.inventory_errors.append(error)
        if name == self.name:
            try:
                registry = read_registry(self.checkout.root / ACCEPTANCE, names={name})
                items = marked(crate, inventory, rows, self.checkout.root)
                reviewed = read_library_boundaries(self.checkout.root, names={name})
                measure = ratchet(name, items, items, accepted=name in registry,
                                  library_boundaries=reviewed.get(name))
                self.inventory_errors.extend(Refusal(code, message) for code, message in measure["errors"])
            except INPUT_ERRORS as error:
                self.inventory_errors.append(error)
        prepared = {}, {}, client
        try:
            prepared = prepare(crate, rows, inventory, refusals=self.control_errors, claims=client)
        except INPUT_ERRORS as error:
            self.control_errors.append(error)
        return rows, prepared

    def verify_target(self, crate, work, target, inventory, rows, claims, *, audit_clean, links=None):
        result = engine.verify_producer(crate, work, target, inventory)
        self.proof_targets.append({
            "package": target.env["CARGO_PKG_NAME"], "kind": target.kind, "target": target.name,
            "verification_results": result["verification-results"],
        })
        audit(inventory, rows, result, refusals=self.inventory_errors, links=links)
        if audit_clean and not self.inventory_errors:
            try:
                engine.audit_controls(work, target, rows, inventory, result)
            except INPUT_ERRORS as error:
                self.control_errors.append(error)
        else:
            self.skipped_audit_controls.append(target.env["CARGO_PKG_NAME"] + "::" + target.name)
        rules = {row["function"]: row for row in rows if row["status"] == CLAIM}
        confirmed(rows, result, inventory)
        engine.verify_clients(crate, work, target, inventory, rules, claims)
        return result

    def run_controls(self, crate, targets, prepared, inventory, replays, passed):
        groups, patches, claims = prepared
        usable = {}
        for key, group in sorted(groups.items()):
            target = inventory.functions[group[0]["function"]].target
            if id(target) in replays and all(inventory.functions[row["function"]].target is target for row in group):
                usable[key] = group
            else:
                self.control_errors.append(Refusal("PROOF-CONTROLS",
                                                   f"{key}: control target inputs are unusable"))
        try:
            engine.check_controls(crate, targets, (usable, patches, claims), inventory, None, replays,
                                  refusals=self.control_errors, passed=passed)
        except INPUT_ERRORS as error:
            self.control_errors.append(error)

    def export(self, dependency, work, replay):
        """Prepare a normal paired Verus export for this diagnostic only."""
        crate = dependency.crate
        target = dependency.target
        name = target.env["CARGO_PKG_NAME"]
        start = len(self.inventory_errors)
        self.scan(crate)
        inventory = engine.inspect_unit(crate, target, replay)
        rows, prepared = self.rows_and_controls(crate, name, inventory)
        require(any(fn.statement for fn in inventory.functions.values()), "PROOF-MISSING",
                f"{name}: no production proof to import")
        try:
            self.verify_target(crate, work, replay, inventory, rows, prepared[2],
                               audit_clean=len(self.inventory_errors) == start)
        finally:
            passed = self.dependency_controls.setdefault(name, [])
            self.run_controls(crate, [target], prepared, inventory, {id(target): replay}, passed)
        library, vir = work / f"lib{target.name}.rlib", work / "product.vir"
        require(all(path.is_file() and not path.is_symlink() and path.stat().st_size for path in (library, vir)),
                "PROOF-MISSING", f"{name}: missing verified library or export")
        return library, vir

    def inspect_targets(self, crate, targets, stack, with_verus):
        inventory = Inventory()
        replays = {}
        for target in targets:
            replay = None
            if with_verus:
                try:
                    replay, _ = engine.prepare_proof_inputs(target, stack, diagnostic_export=self.export)
                    replays[id(target)] = replay
                except INPUT_ERRORS as error:
                    self.proof_errors.append(error)
                    self.inventory_errors.append(error)
            try:
                unit = engine.inspect_unit(crate, target, replay)
            except INPUT_ERRORS as error:
                self.inventory_errors.append(error)
                if replay is None:
                    continue
                try:
                    unit = engine.inspect_unit(crate, target, None)
                except INPUT_ERRORS as native_error:
                    self.inventory_errors.append(native_error)
                    continue
            try:
                engine.merge_inventory(inventory, unit, target)
            except INPUT_ERRORS as error:
                self.inventory_errors.append(error)
        return inventory, replays

    def run(self):
        package = self.packages[self.name]
        crate = package_path(package)
        source = crate / "src"
        with_verus = any(b"verus_keep_ghost" in path.read_bytes() for path in source.rglob("*.rs"))
        try:
            own_tables(self.checkout, self.packages, names={self.name})
        except INPUT_ERRORS as error:
            self.inventory_errors.append(error)
        if with_verus:
            self.scan(crate)
        targets = cargo_inputs.build(package, self.checkout.api, self.checkout.api)
        with ExitStack() as stack:
            inventory, replays = self.inspect_targets(crate, targets, stack, with_verus)
            rows, prepared = self.rows_and_controls(crate, self.name, inventory)
            audit_clean = not self.inventory_errors
            for target in targets:
                if id(target) in replays:
                    functions = {name: fn for name, fn in inventory.functions.items() if fn.target is target}
                    target_rows = [row for row in rows if row["function"] in functions]
                    local = Inventory(functions, inventory.derived_targets.get(target.prefix, set()), inventory.specs)
                    keys = {row["control"] for row in target_rows if row["status"] in (CLAIM, OPEN)}
                    claims = {key: claim for key, claim in prepared[2].items()
                              if key in keys or claim.owner in functions}
                    try:
                        with TemporaryDirectory() as directory:
                            self.verify_target(crate, Path(directory), replays[id(target)], local,
                                               target_rows, claims, audit_clean=audit_clean,
                                               links=(inventory, rows) if target.kind == "bin" else None)
                    except INPUT_ERRORS as error:
                        self.proof_errors.append(error)
            self.run_controls(crate, targets, prepared, inventory, replays, self.checked_controls)
            self.proof_counts = counts(rows)
        if with_verus and not replays and not self.proof_errors:
            self.proof_errors.append(Refusal("PROOF-MISSING", "No usable Cargo target for baseline Verus"))
        return with_verus, bool(replays)


def serialized(errors):
    return list({(item["code"], item["detail"]): item for item in map(diagnostic, errors)}.values())


def stage(errors, status, **evidence):
    return {"status": "failed" if errors else status, "refusals": serialized(errors), **evidence}


def run(checkout, args):
    source = checkout.revision(args.base)
    require(checkout.revision("HEAD") == source, "BASE-REVISION",
            "Baseline HEAD must be the requested source commit")
    product = checkout.git("--no-replace-objects", "status", "--porcelain", "--untracked-files=all", "--", ".",
                           f":(exclude){checkout.skill.relative_to(checkout.root)}")
    require(not product.stdout, "BASE-REVISION", "Baseline product checkout differs from the requested commit")
    packages = checkout.metadata()
    require(args.crate in packages, "CLI-OPTIONS", f"Unknown package: {args.crate}")
    evidence = Baseline(checkout, packages, args.crate)
    with_verus = attempted = False
    try:
        with_verus, attempted = evidence.run()
    except INPUT_ERRORS as error:
        evidence.inventory_errors.append(error)
    sections = {
        "inventory": stage(evidence.inventory_errors, "passed"),
        "proofs": stage(evidence.proof_errors, "passed" if attempted else "not-run",
                        targets=evidence.proof_targets, counts=evidence.proof_counts),
        "controls": stage(evidence.control_errors, "passed" if attempted else "not-run",
                          checked=evidence.checked_controls, dependency_checked=evidence.dependency_controls,
                          skipped_audit_controls=evidence.skipped_audit_controls),
    }
    if not attempted and not evidence.inventory_errors and not with_verus:
        sections["proofs"]["status"] = sections["controls"]["status"] = "not-applicable"
    for section in ("proofs", "controls"):
        if sections[section]["status"] == "not-run":
            sections[section]["reason"] = "Baseline proof target inputs were unusable"
    refusals = serialized(evidence.inventory_errors + evidence.proof_errors + evidence.control_errors)
    return {"schema": 1, "mode": "crate-baseline", "qualification": "baseline-diagnostic",
            "source": source, "crate": args.crate, "status": "failed" if refusals else "passed",
            "refusals": refusals, **sections}
