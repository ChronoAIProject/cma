"""Resolve Rust agreement, exploration and synchronization checks from data."""

import json
from pathlib import Path
import re

from nextest_evidence import ListOrRun
from refusals import Refusal, require

PHASES = {"agreement", "exploration", "locks"}
CASE = re.compile(r"[A-Za-z_][A-Za-z_0-9]*(?:::[A-Za-z_][A-Za-z_0-9]*)*")
NAME = re.compile(r"[a-zA-Z_][a-zA-Z_0-9-]*")


def distinct_names(value):
    return (isinstance(value, list) and all(isinstance(name, str) and name.strip() for name in value)
            and len(value) == len(set(value)))


def registration(items):
    document = dict(items)
    require(len(document) == len(items), "SUITE-OWNER", "Duplicate field in check registration")
    return document


def catalog(checkout, packages):
    sources = [checkout.skill / "data/checks.json"]
    sources.extend(Path(package["manifest_path"]).with_name("formal") / "checks.json"
                   for package in packages.values())
    sources.extend(sorted((checkout.api / "tests/integration").glob("*/checks.json")))
    cases, requirements = {}, []
    for path in sources:
        if path != sources[0] and not path.exists():
            continue
        doc = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=registration)
        require(isinstance(doc, dict) and set(doc) == {"schema", "checks", "requirements"} and
                type(doc["schema"]) is int and doc["schema"] == 1 and
                isinstance(doc["checks"], list) and isinstance(doc["requirements"], list),
                "SUITE-OWNER", f"Invalid check registration in {path.relative_to(checkout.root)}")
        for row in doc["checks"]:
            fields = {"id", "package", "phase", "owners", "target", "tests", "controls"}
            require(isinstance(row, dict) and fields <= row.keys() <= fields | {"features", "storage", "agreement"}
                    and all(isinstance(row[k], str) for k in ("id", "package", "phase", "target"))
                    and type(row.get("storage", False)) is bool, "SUITE-OWNER", "Invalid check fields")
            key, name, phase = row["id"], row["package"], row["phase"]
            require(NAME.fullmatch(key) and key not in cases and phase in PHASES and name in packages,
                    "SUITE-OWNER", f"Invalid or duplicate check {key}")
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
        requirements.extend(doc["requirements"])
    for key, row in cases.items():
        prerequisites = row.get("agreement", [])
        if row["phase"] == "exploration" and row.get("storage"):
            require(prerequisites, "SUITE-MISSING", f"{key} needs a store agreement check")
        require(distinct_names(prerequisites) and all(p in cases and cases[p]["phase"] == "agreement" for p in prerequisites),
                "SUITE-MISSING", f"{key} names an unknown store agreement check")
    for rule in requirements:
        require(isinstance(rule, dict) and set(rule) == {"phase", "owner", "rule", "checks"}
                and all(isinstance(rule[k], str) and rule[k].strip() for k in ("phase", "owner", "rule"))
                and rule["phase"] in PHASES and rule["owner"] in packages and distinct_names(rule["checks"]),
                "SUITE-OWNER", "Invalid check requirement")
    return cases, requirements


def selected(checkout, packages, selection, phase):
    cases, requirements = catalog(checkout, packages)
    owners = set(selection.crates) | set(selection.affected)
    ids = set()
    for key, row in cases.items():
        if not owners.intersection(row["owners"]):
            continue
        if row["phase"] == phase:
            ids.add(key)
        if phase == "agreement" and row["phase"] == "exploration":
            ids.update(row.get("agreement", []))
    pending = []
    for rule in requirements:
        if rule["phase"] != phase or rule["owner"] not in owners:
            continue
        ids_for_rule = set(rule.get("checks", []))
        owned = {key for key in ids if rule["owner"] in cases[key]["owners"]}
        if not ids_for_rule or not ids_for_rule <= owned:
            pending.append(f"{rule['owner']}: {rule['rule']}")
    agreement = {name for key in ids for name in cases[key].get("agreement", [])}
    return [cases[key] for key in sorted(agreement)] + [cases[key] for key in sorted(ids)], pending


def run_cases(checkout, suite):
    target = suite["target"]
    wanted = set(suite["tests"] + suite["controls"])
    features = list(suite.get("features", []))
    try:
        ListOrRun(checkout, suite["package"], target).run(wanted, exact=True, features=features)
    except Refusal as error:
        raise Refusal("SUITE-FAILED", f"{suite['id']}: [{error.code}] {error}") from error
    return {"id": suite["id"], "package": suite["package"], "target": target,
            "features": features, "tests": sorted(suite["tests"]), "controls": sorted(suite["controls"])}


def run(checkout, packages, selection, phase, receipts):
    suites, pending = selected(checkout, packages, selection, phase)
    missing = []
    if phase == "exploration":
        _, missing_agreement = selected(checkout, packages, selection, "agreement")
        if missing_agreement:
            missing.append("Missing agreement cases for " + ", ".join(missing_agreement))
    if pending:
        missing.append(f"Missing {phase} cases for " + ", ".join(pending))
    require(not missing, "SUITE-MISSING", "\n".join(missing))
    for suite in suites:
        if suite["id"] not in receipts:
            receipts[suite["id"]] = run_cases(checkout, suite)
    return {"suites": [receipts[suite["id"]] for suite in suites]}
