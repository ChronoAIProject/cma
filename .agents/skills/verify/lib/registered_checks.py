"""Resolve Rust agreement, exploration and synchronization checks from data."""

from collections import defaultdict
from dataclasses import replace
import os
from pathlib import Path
import re
import stat

import integration_suites
import scope
from catalog import PREVIOUS_DATA
from context import Checkout
from evidence_json import evidence_file
from nextest_evidence import ListOrRun
from refusals import Refusal, require

PHASES = ("agreement", "exploration", "locks")
CASE = re.compile(r"[A-Za-z_][A-Za-z_0-9]*(?:::[A-Za-z_][A-Za-z_0-9]*)*")
NAME = re.compile(r"[a-zA-Z_][a-zA-Z_0-9-]*")
MAX_SYMLINKS = 40


def distinct_names(value):
    return (isinstance(value, list) and all(isinstance(name, str) and name.strip() for name in value)
            and len(value) == len(set(value)))


def _anchor(path):
    return path if path.is_absolute() else Path.cwd() / path


def _entry_parts(path, root):
    """Strip an external prefix resolving to root, keeping in-tree parts verbatim."""
    anchored = _anchor(path)
    if anchored.is_relative_to(root):
        return anchored.relative_to(root).parts
    parts = anchored.parts
    prefix = Path(parts[0])
    for index in range(1, len(parts) + 1):
        if index > 1:
            prefix = prefix / parts[index - 1]
        try:
            if prefix.resolve(strict=True) == root:
                return parts[index:]
        except (OSError, RuntimeError):
            return None
    return None


def _resolve_parts(base, parts, root, *, optional, label, budget):
    """Resolve path parts within root, validating every directory and symlink hop."""
    current, info = base, None
    for index, part in enumerate(parts):
        if part in ("", "."):
            continue
        if part == "..":
            require(current != root, "SUITE-OWNER", "Registration outside the checkout")
            try:
                info = (current / "..").lstat()
            except OSError as error:
                raise Refusal("SUITE-OWNER", label) from error
            current = current.parent
            continue
        candidate = current / part
        try:
            info = candidate.lstat()
        except FileNotFoundError as error:
            if optional:
                return None, None
            raise Refusal("SUITE-OWNER", label) from error
        except OSError as error:
            raise Refusal("SUITE-OWNER", label) from error
        if stat.S_ISLNK(info.st_mode):
            require(budget[0] > 0, "SUITE-OWNER", label)
            budget[0] -= 1
            try:
                raw_target = os.readlink(candidate)
            except OSError as error:
                raise Refusal("SUITE-OWNER", label) from error
            target = Path(raw_target)
            if target.is_absolute():
                require(target.is_relative_to(root), "SUITE-OWNER", "Registration outside the checkout")
                target_base, target_parts = root, target.relative_to(root).parts
            else:
                target_base, target_parts = current, target.parts
            current, info = _resolve_parts(
                target_base, target_parts, root,
                optional=False, label=label, budget=budget,
            )
            trimmed = raw_target.rstrip("/")
            if trimmed == "." or trimmed.endswith("/."):
                try:
                    info = os.lstat(os.path.join(current, "."))
                except OSError as error:
                    raise Refusal("SUITE-OWNER", label) from error
            elif raw_target.endswith("/"):
                require(stat.S_ISDIR(info.st_mode), "SUITE-OWNER", label)
        else:
            current = candidate
        if index + 1 < len(parts):
            require(stat.S_ISDIR(info.st_mode), "SUITE-OWNER", label)
    if info is None:
        try:
            info = current.lstat()
        except OSError as error:
            raise Refusal("SUITE-OWNER", label) from error
    return current, info


def registration_directory(path, root, *, base=None, parts=None, allow_file=False):
    """Resolve an optional registration directory strictly inside the checkout."""
    label = f"Cannot resolve check registration directory {path}"
    if base is None:
        parts = _entry_parts(path, root)
        require(parts is not None, "SUITE-OWNER", "Registration outside the checkout")
        base = root
    resolved, info = _resolve_parts(
        base, parts, root, optional=True, label=label, budget=[MAX_SYMLINKS],
    )
    if resolved is None:
        return None
    if stat.S_ISDIR(info.st_mode):
        return resolved
    if allow_file and stat.S_ISREG(info.st_mode):
        return None
    raise Refusal("SUITE-OWNER", label)


def _registration_file(display, root, *, base, parts, optional):
    label = f"Invalid check registration in {display}"
    resolved, info = _resolve_parts(
        base, parts, root, optional=optional, label=label, budget=[MAX_SYMLINKS],
    )
    if resolved is None:
        return None
    rel = resolved.relative_to(root)
    require(stat.S_ISREG(info.st_mode), "SUITE-OWNER", f"Invalid check registration in {rel}")
    return resolved


def catalog(checkout, packages, *, previous=False):
    try:
        root = checkout.root.resolve(strict=True)
        require(stat.S_ISDIR(root.stat().st_mode), "SUITE-OWNER",
                f"Cannot resolve check registration directory {checkout.root}")
    except (OSError, RuntimeError) as error:
        raise Refusal("SUITE-OWNER", f"Cannot resolve check registration directory {checkout.root}") from error

    shared = [checkout.api / "formal/checks.json"]
    if previous:
        shared.extend(dict.fromkeys((checkout.skill / "data/checks.json", root / PREVIOUS_DATA / "checks.json")))
    sources = []
    for path in shared:
        parts = _entry_parts(path, root)
        require(parts is not None, "SUITE-OWNER", "Registration outside the checkout")
        sources.append((Path(*parts), root, parts, None, previous))

    for name, package in packages.items():
        formal = Path(package["manifest_path"]).with_name("formal")
        resolved_formal = registration_directory(formal, root)
        if resolved_formal is not None:
            sources.append(((resolved_formal / "checks.json").relative_to(root),
                            resolved_formal, ("checks.json",), name, True))

    integration = checkout.api / "tests/integration"
    resolved_integration = registration_directory(integration, root)
    if resolved_integration is not None:
        try:
            entries = sorted(resolved_integration.iterdir())
        except OSError as error:
            raise Refusal("SUITE-OWNER", f"Cannot resolve check registration directory {integration}") from error
        for entry in entries:
            resolved_dir = registration_directory(
                integration / entry.name, root,
                base=resolved_integration, parts=(entry.name,), allow_file=True,
            )
            if resolved_dir is not None:
                sources.append(((resolved_dir / "checks.json").relative_to(root),
                                resolved_dir, ("checks.json",), None, True))

    cases, requirements = {}, []
    for display, base, parts, local, optional in sources:
        resolved = _registration_file(display, root, base=base, parts=parts, optional=optional)
        if resolved is None:
            continue
        label = resolved.relative_to(root)
        doc = evidence_file(resolved, "SUITE-OWNER", f"Invalid check registration in {label}")
        require(isinstance(doc, dict) and set(doc) == {"schema", "checks", "requirements"} and
                type(doc["schema"]) is int and doc["schema"] == 1 and
                isinstance(doc["checks"], list) and isinstance(doc["requirements"], list),
                "SUITE-OWNER", f"Invalid check registration in {label}")
        for row in doc["checks"]:
            fields = {"id", "package", "phase", "owners", "target", "tests", "controls"}
            require(isinstance(row, dict) and fields <= row.keys() <= fields | {"features", "storage", "agreement"}
                    and all(isinstance(row[k], str) for k in ("id", "package", "phase", "target"))
                    and type(row.get("storage", False)) is bool, "SUITE-OWNER", "Invalid check fields")
            key, name, phase = row["id"], row["package"], row["phase"]
            require(NAME.fullmatch(key) and key not in cases and phase in PHASES and name in packages,
                    "SUITE-OWNER", f"Invalid or duplicate check {key}")
            require(local is None or name == local, "SUITE-OWNER", f"{key} must run in {local} for {label}")
            require(phase == "exploration" or not ({"agreement", "storage"} & row.keys()),
                    "SUITE-OWNER", f"Only exploration can specify store prerequisites for {key}")
            owners = row["owners"]
            require(distinct_names(owners) and owners and set(owners) <= set(packages),
                    "SUITE-OWNER", f"Invalid owners for {key}")
            targets = {target["name"] for target in packages[name]["targets"] if "test" in target["kind"]}
            require(row["target"] in targets, "BOUNDARY-TARGET", f"{key} has no Cargo test target {row['target']}")
            tests, controls = row["tests"], row["controls"]
            require(isinstance(tests, list) and tests and isinstance(controls, list) and controls and
                    distinct_names(tests + controls) and
                    all(CASE.fullmatch(test) for test in tests + controls),
                    "SUITE-OWNER", f"{key} needs named test and control cases")
            features = row.get("features", [])
            require(distinct_names(features) and set(features) <= set(packages[name]["features"]),
                    "SUITE-OWNER", f"Invalid Cargo features for {key}")
            cases[key] = row
        for rule in doc["requirements"]:
            require(isinstance(rule, dict) and set(rule) == {"phase", "owner", "rule", "checks"}
                    and all(isinstance(rule[k], str) and rule[k].strip() for k in ("phase", "owner", "rule"))
                    and rule["phase"] in PHASES and rule["owner"] in packages and distinct_names(rule["checks"])
                    and (local is None or rule["owner"] == local),
                    "SUITE-OWNER", f"Invalid check requirement in {label}")
            requirements.append(rule)
    for key, row in cases.items():
        prerequisites = row.get("agreement", [])
        if row["phase"] == "exploration" and row.get("storage"):
            require(prerequisites, "SUITE-MISSING", f"{key} needs a store agreement check")
        require(distinct_names(prerequisites) and all(p in cases and cases[p]["phase"] == "agreement" for p in prerequisites),
                "SUITE-MISSING", f"{key} names an unknown store agreement check")
    # Resolve forward references only after reading every package. An empty
    # list records an outstanding obligation, reported by selected().
    for rule in requirements:
        for key in rule["checks"]:
            require(key in cases, "SUITE-MISSING", f"Unknown check {key} for {rule['owner']}")
            require(rule["phase"] == cases[key]["phase"] and rule["owner"] in cases[key]["owners"],
                    "SUITE-OWNER", f"{key} does not cover {rule['phase']} for {rule['owner']}")
    return cases, requirements


def _missing_obligations(old_cases, old_rules, cases, rules, selected_ids):
    """Keep resolved obligations regardless of where their registrations live."""
    missing = []
    for old in old_cases:
        key = old["id"]
        new = cases.get(key)
        if new is None:
            missing.append(f"base {old['phase']} check {key} was removed")
            continue
        if key not in selected_ids:
            missing.append(f"base {old['phase']} check {key} is no longer selected")
        for field in ("phase", "package", "target"):
            if old[field] != new[field]:
                missing.append(f"{key}: changed {field} from {old[field]} to {new[field]}")
        for field in ("owners", "agreement", "tests", "controls", "features"):
            dropped = set(old.get(field, ())) - set(new.get(field, ()))
            if dropped:
                missing.append(f"{key}: removed {field} {sorted(dropped)}")
        if old.get("storage") and not new.get("storage"):
            missing.append(f"{key}: removed storage agreement requirement")

    for identity, old_checks in sorted(old_rules.items()):
        phase, owner, rule = identity
        if identity not in rules:
            missing.append(f"base {phase} requirement for {owner} was removed: {rule}")
        elif dropped := old_checks - rules[identity]:
            missing.append(f"{phase} requirement for {owner}: {rule} removed checks {sorted(dropped)}")
    return missing


def plan(checkout, packages, selection, mode):
    current = catalog(checkout, packages)
    cases, requirements = current
    rules = defaultdict(set)
    for row in requirements:
        rules[row["phase"], row["owner"], row["rule"]].update(row["checks"])

    previous, old_selection = ({}, []), selection
    if selection.base:
        base = checkout.tree(selection.base)
        with scope.snapshot(checkout, base, exact=True) as root:
            previous_checkout = Checkout(root / checkout.skill.relative_to(checkout.root))
            old_packages = scope.previous_packages(checkout, root)
            previous = catalog(previous_checkout, old_packages, previous=True)
        if selection.full and mode != "acceptance":
            # A workspace-wide change can remove a package as well as its registry.
            old_selection = replace(selection, crates=sorted(old_packages))

    planned = {}
    for phase in PHASES:
        suites, pending, _ = _selected(current, selection, phase)
        old_cases, _, old_rules = _selected(previous, old_selection, phase)
        phase_cases = (row for row in old_cases if row["phase"] == phase)
        pending.extend(_missing_obligations(phase_cases, old_rules, cases, rules, {row["id"] for row in suites}))
        planned[phase] = suites, pending
    return planned


def store_checks(cases, required, initial):
    """Collect the full set of agreement cases, including other store owners."""
    checks = set(initial)
    todo = list(checks)
    while todo:
        for owner in cases[todo.pop()]["owners"]:
            for key in required.get(owner, ()):
                if key not in checks:
                    checks.add(key)
                    todo.append(key)
    return checks


def selected(checkout, packages, selection, phase):
    suites, pending, _ = _selected(catalog(checkout, packages), selection, phase)
    return suites, pending


def _selected(registrations, selection, phase):
    cases, requirements = registrations
    owners = set(selection.crates) | set(selection.affected)
    direct = {key for key, row in cases.items()
              if row.get("package") in owners or owners.intersection(row["owners"])}
    ids = {key for key in direct if cases[key]["phase"] == phase}
    prerequisites = set()
    if phase in {"agreement", "exploration"}:
        required = {}
        for rule in requirements:
            if rule["phase"] == "agreement":
                required.setdefault(rule["owner"], set()).update(rule["checks"])
        # Each search depends on its entire store contract. Compare that
        # contract to the original change, never to another search's inputs.
        for key, row in cases.items():
            if row["phase"] != "exploration":
                continue
            checks = store_checks(cases, required, row.get("agreement", []))
            if key in direct or direct.intersection(checks):
                prerequisites.update(checks)
                if phase == "exploration":
                    ids.add(key)
        if phase == "agreement":
            ids = store_checks(cases, required, ids | prerequisites)
            prerequisites.clear()
            owners.update(owner for key in ids for owner in cases[key]["owners"])
    # An open rule has no suite ID to filter by. Check every reached owner
    # for these gaps. A named rule on an unchanged package can also list
    # independent checks that were outside the change.
    reached = owners | {owner for key in ids for owner in cases[key]["owners"]}
    pending = []
    obligations = defaultdict(set)
    for rule in requirements:
        owner = rule["owner"]
        if rule["phase"] != phase or owner not in reached:
            continue
        owned = {key for key in ids if owner in cases[key]["owners"]}
        checks = set(rule["checks"])
        if not checks or (owner in owners and not checks <= owned):
            pending.append(f"{owner}: {rule['rule']}")
        relevant = checks if owner in owners else checks & owned
        if not checks or relevant:
            obligations[phase, owner, rule["rule"]].update(relevant)
    return [cases[key] for key in sorted(prerequisites) + sorted(ids)], pending, obligations


def run_cases(checkout, suite, *, launcher=None):
    target = suite["target"]
    wanted = set(suite["tests"] + suite["controls"])
    features = list(suite.get("features", []))
    try:
        ListOrRun(checkout, suite["package"], target, launcher=launcher).run(wanted, exact=True, features=features)
    except Refusal as error:
        raise Refusal("SUITE-FAILED", f"{suite['id']}: [{error.code}] {error}") from error
    return {"id": suite["id"], "package": suite["package"], "target": target,
            "features": features, "tests": sorted(suite["tests"]), "controls": sorted(suite["controls"])}


def run(checkout, packages, selection, phase, receipts, *, planned=None):
    if planned is None:
        phases = (phase, "agreement") if phase == "exploration" else (phase,)
        planned = {name: selected(checkout, packages, selection, name) for name in phases}
    suites, pending = planned[phase]
    missing = []
    if phase == "exploration":
        _, missing_agreement = planned["agreement"]
        if missing_agreement:
            missing.append("Missing agreement cases for " + ", ".join(missing_agreement))
    if pending:
        missing.append(f"Missing {phase} cases for " + ", ".join(pending))
    require(not missing, "SUITE-MISSING", "\n".join(missing))
    for suite in suites:
        if suite["id"] not in receipts:
            if suite["package"] in selection.integration_suites:
                launcher = integration_suites.launcher(checkout)
                receipts[suite["id"]] = run_cases(checkout, suite, launcher=launcher)
            else:
                receipts[suite["id"]] = run_cases(checkout, suite)
    return {"suites": [receipts[suite["id"]] for suite in suites]}
