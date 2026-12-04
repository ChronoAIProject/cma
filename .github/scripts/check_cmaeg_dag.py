#!/usr/bin/env python3
"""Offline manifest/lock policy analysis using Python 3.12 stdlib; never invokes Cargo."""

from __future__ import annotations

import argparse
from dataclasses import asdict, dataclass, field
import json
from pathlib import Path
import sys
import tomllib

from check_cmaeg_dag_inputs import InputError, canonical_name, is_cmaeg
from check_cmaeg_dag_model import Closure, Model
from check_cmaeg_dag_policy import ALLOW, GATED, LEAVES, POLICY, SCHEMA_PREFIXES, SECTIONS


REPO = Path(__file__).resolve().parents[2]


@dataclass(frozen=True, order=True)
class Diagnostic:
    code: str
    root: str
    message: str
    path: tuple[str, ...] = ()
    evidence: tuple[str, ...] = ()


@dataclass
class Report:
    members: tuple[str, ...]
    checked_leaves: tuple[str, ...]
    missing_leaves: tuple[str, ...]
    diagnostics: list[Diagnostic] = field(default_factory=list)

    @property
    def ok(self):
        return not self.diagnostics


def check_structure(model: Model) -> list[Diagnostic]:
    errors = []
    graph = {p: set() for p in model.local}
    for package, manifest in model.local.items():
        if is_cmaeg(package.name) and package.name not in ALLOW:
            errors.append(Diagnostic("UNREGISTERED", package.name, "unregistered CMAEG crate"))
        for edge in manifest.dependencies:
            target = edge.destination
            if is_cmaeg(target.name) and (target.name not in ALLOW or target not in model.local):
                errors.append(Diagnostic("MEMBERSHIP", package.name, f"{target.name}: unregistered or nonmember CMAEG dependency"))
            if target in model.local and not edge.self_dev:
                graph[package].add(target)
                if is_cmaeg(package.name) and target.name not in ALLOW.get(package.name, ()):
                    errors.append(Diagnostic("TIER", package.name,
                                             f"[{edge.scope}] {edge.alias}: dependency is not allowed by the tier rule",
                                             (package.name, target.name)))
    visited, active, stack = set(), set(), []

    def visit(package):
        if package in active:
            cycle = tuple(p.name for p in stack[stack.index(package):] + [package])
            errors.append(Diagnostic("CYCLE", package.name, "dependency cycle: " + " -> ".join(cycle), cycle))
        elif package not in visited:
            active.add(package)
            stack.append(package)
            for destination in sorted(graph[package]):
                visit(destination)
            stack.pop()
            active.remove(package)
            visited.add(package)

    for root in sorted(p for p in model.local if is_cmaeg(p.name)):
        visit(root)
    return errors


def violations(closure: Closure, predicate, code: str, *, legacy_schema=None) -> list[Diagnostic]:
    errors = []
    for package, path, hops in closure.witnesses(ignore_dependency=legacy_schema):
        if package != closure.root and predicate(package.name):
            potential = any(h.certainty == "lock-potential" for h in hops)
            errors.append(Diagnostic(code, closure.root.name,
                                     ("potential locked path to " if potential else "active manifest path to ") + package.name,
                                     tuple(p.label() for p in path), tuple(h.detail for h in hops)))
    return errors


def legacy_schema_edge(model, edge):
    """Retain existing schema declarations in featureless core/engine manifests."""
    return (edge.owner.name in GATED and not model.local[edge.owner].features
            and not edge.optional and edge.destination.name.startswith(SCHEMA_PREFIXES)
            and not edge.destination.name.startswith(
                tuple(POLICY["legacy_schema_prefixes"].get(edge.owner.name, ()))))


def check_documents(workspace: dict, lock: dict, documents: dict[str, dict],
                    *, require_all_leaves=False, api=None) -> Report:
    model = Model(workspace, lock, documents, api=api)
    names = set(model.members)
    report = Report(tuple(sorted(n for n in names if is_cmaeg(n))),
                    tuple(sorted(names & LEAVES)), tuple(sorted(LEAVES - names)), check_structure(model))
    if require_all_leaves and report.missing_leaves:
        report.diagnostics.append(Diagnostic("MISSING_LEAVES", "workspace", ", ".join(report.missing_leaves)))
    for name in report.members:
        identity = model.members[name]
        manifest = model.local[identity]
        if name not in LEAVES | GATED and not POLICY["unconditional_forbidden"].get(name):
            continue
        selectable = set(manifest.features) | manifest.implicit
        closure = model.closure(identity, selectable, force_optional=True)
        exact = set(POLICY["unconditional_forbidden"].get(name, ()))
        if name in LEAVES:
            exact.update(set(POLICY["leaf_forbidden_exact"])
                         - set(POLICY["leaf_forbidden_exceptions"].get(name, ())))
        report.diagnostics.extend(violations(closure,
            lambda n: n in exact or (name in LEAVES and (
                n.startswith(SCHEMA_PREFIXES) or (is_cmaeg(n) and n not in ALLOW[name]))),
            "LEAF_PURITY" if name in LEAVES else "FORBIDDEN"))
        if name not in GATED:
            continue
        legacy = not manifest.features and not any(
                e.optional and e.destination.name.startswith(SCHEMA_PREFIXES)
                for e in manifest.dependencies)
        allowed_schema = (lambda edge: legacy_schema_edge(model, edge)) if legacy else None
        if legacy:
            for edge in manifest.dependencies:
                if edge.destination.name.startswith(tuple(POLICY["legacy_schema_prefixes"].get(name, ()))):
                    report.diagnostics.append(Diagnostic("FORBIDDEN", name,
                        f"[{edge.scope}] {edge.alias}: forbidden third-party dependency",
                        (name, edge.destination.name)))
        gate = POLICY["schema_gate"]
        gate_closure = model.closure(identity, (gate,)) if gate in manifest.features else None
        for edge in manifest.dependencies:
            if edge.destination.name.startswith(SCHEMA_PREFIXES):
                if legacy:
                    continue  # The reviewed direct bans were checked above.
                gate_enables = (gate_closure is not None and any(
                    h.dependency == edge for h in gate_closure.adjacency.get(identity, ())))
                if not edge.optional or edge.section != "dependencies" or not gate_enables:
                    report.diagnostics.append(Diagnostic("SCHEMA_DECLARATION", name,
                        f"[{edge.scope}] {edge.alias}: schema dependency must be optional and enabled by openapi in normal dependencies"))
        report.diagnostics.extend(violations(model.closure(identity),
                                            lambda n: n.startswith(SCHEMA_PREFIXES), "SCHEMA_DEFAULT",
                                            legacy_schema=allowed_schema))
        # Union all entrypoints that do not themselves imply the designated gate.
        # This also catches two-feature weak-forwarding combinations.
        nongated = {f for f in selectable
                    if gate not in model.closure(identity, (f,)).features[identity]}
        report.diagnostics.extend(violations(model.closure(identity, nongated),
                                            lambda n: n.startswith(SCHEMA_PREFIXES), "SCHEMA_GATE",
                                            legacy_schema=allowed_schema))
    report.diagnostics = sorted(set(report.diagnostics))
    return report


def read_toml(path: Path) -> dict:
    with path.open("rb") as stream:
        return tomllib.load(stream)


def check_repository(root: Path, *, require_all_leaves=False) -> Report:
    api = (Path(root) / "api").resolve()
    document = read_toml(api / "Cargo.toml")
    return check_documents(document, read_toml(api / "Cargo.lock"), {},
                           require_all_leaves=require_all_leaves, api=api)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=REPO)
    parser.add_argument("--require-all-leaves", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        report = check_repository(args.root, require_all_leaves=args.require_all_leaves)
    except (OSError, ValueError, RecursionError) as error:
        if args.json:
            print(json.dumps({"status": "input-error", "error": str(error)}, sort_keys=True))
        else:
            print(f"CMAEG DAG input error: {error}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps({"status": "pass" if report.ok else "violation", **asdict(report)}, indent=2, sort_keys=True))
    else:
        for diagnostic in report.diagnostics:
            print(f"CMAEG DAG {diagnostic.code}: {diagnostic.root}: {diagnostic.message}", file=sys.stderr)
            if diagnostic.path:
                print("  " + " -> ".join(diagnostic.path), file=sys.stderr)
            for evidence in diagnostic.evidence:
                print("    " + evidence, file=sys.stderr)
        print(f"Checked {len(report.members)} CMAEG crates and "
              f"{len(report.checked_leaves)}/{len(LEAVES)} strict leaves.")
        if report.missing_leaves:
            print("Absent leaves: " + ", ".join(report.missing_leaves))
    return 0 if report.ok else 1


if __name__ == "__main__":
    sys.exit(main())
