"""Check workspace direction, shared use, names, API changes and charter coverage."""

from collections import Counter
from contextlib import nullcontext
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
import tomllib

import charter
import references
from refusals import Refusal, diagnostic, require
import rust_surface as rust
from scope import previous_packages, snapshot
import vocabulary


def entry(crate, kind, old, new, file):
    return {"code": "BOUNDARY-CHANGE", "label": "boundary-change", "crate": crate,
            "function": "", "kind": kind, "old": old, "new": new, "file": file, "line": 1}


def rel(package, root):
    return Path(package["manifest_path"]).relative_to(root).as_posix()


def charter_differences(checkout, current, previous, base_tree):
    changes = []
    if change := charter.policy_change(current, previous):
        changes.append(entry("", "workspace charter", *change, "api/Cargo.toml"))
    for name in sorted(current.keys() | previous.keys()):
        old = charter.facts(previous[name]) if name in previous else None
        new = charter.facts(current[name]) if name in current else None
        if old != new or (name in previous) != (name in current):
            path = rel(current[name], checkout.root) if name in current else rel(previous[name], base_tree)
            kind = "new crate" if name not in previous else "removed crate" if name not in current else "charter"
            changes.append(entry(name, kind, old, new, path))
    for edge in sorted(charter.edges(current) - charter.edges(previous)):
        caller, owner, kind, target, alias, optional, defaults, features = edge
        consumer_rules = list(charter.describe(charter.facts(current[owner]) or {}, ("use_when", "do_not_use_when")))
        new = {"package": owner, "kind": kind, "target": target, "alias": alias,
               "optional": optional, "default_features": defaults, "features": features,
               "caller_rules": consumer_rules}
        changes.append(entry(caller, "new dependency", None, new, rel(current[caller], checkout.root)))
    return changes


def plan(checkout, current, selection):
    if not selection.base:
        return []
    with snapshot(checkout, selection.base) as tree:
        return charter_differences(checkout, current, previous_packages(checkout, tree), tree)


def consistent_report(data, status):
    # The checker can return success for a known violation. Only a new
    # violation sets exit 1. A missing policy or checker error sets exit 2.
    issues, summary = data["violations"], data["summary"]
    if data["missing_policy"] != [] or not isinstance(issues, list) or not isinstance(summary, dict):
        return False
    if summary.get("conforms") is not (not issues):
        return False
    if any(type(issue.get("known")) is not bool or not issue["path"] for issue in issues):
        return False
    known = sum(issue["known"] for issue in issues)
    new = len(issues) - known
    return (status == int(new > 0)
            and summary.get("passes_transition", new == 0) is (new == 0)
            and all(type(summary.get(key, 0)) is int and summary.get(key, 0) == count
                    for key, count in (("known", known), ("new", new))))


def architecture(checkout, current, charters):
    config = checkout.root / ".github/cma-ci/policy/architecture.toml"
    manifest = checkout.root / ".github/cma-ci/Cargo.toml"
    require(config.is_file() and manifest.is_file(), "INPUT-MISSING", "Missing cma-ci architecture policy or executable")
    declared = charter.edges(current)
    build = checkout.cargo("build", "--quiet", "--locked", "--manifest-path", manifest, "-p", "cma-ci",
                           "--bin", "cma-ci", "--message-format=json", capture=True, timeout=900)
    binaries = [row["executable"] for line in build.stdout.splitlines() if line
                and (row := json.loads(line))["reason"] == "compiler-artifact"
                and row["target"]["name"] == "cma-ci" and row["executable"]]
    require(len(binaries) == 1, "BOUNDARY-DIRECTION", "Cargo did not produce exactly one architecture checker")
    result = checkout.command([binaries[0], "architecture", "check", "--workspace", ".", "--format", "json"],
                              capture=True, check=False, timeout=600)
    require(result.stdout, "BOUNDARY-DIRECTION", "The architecture checker produced no result")
    data = json.loads(result.stdout)
    errors = charter.directions(charters, declared)
    errors.extend(vocabulary.source_directions(current, declared))
    policy = tomllib.loads(config.read_text(encoding="utf-8"))
    for row in policy["packages"]:
        name = row["name"]
        if name in charters:
            side = "tooling" if row["service"] == "tool" else row["service"]
            if (charters[name]["side"], charters[name]["layer"]) != (side, row["layer"]):
                errors.append(f"{name}: side or layer differs from the architecture policy")
    for name in data["missing_policy"]:
        errors.append(f"{name}: missing architecture policy row")
    for issue in data["violations"]:
        route = " ".join(f"{site['from']} -{site['kind']}:{site['line']}-> {site['to']}"
                         for site in issue["path"])
        errors.append(f"{issue['rule']} {route}")
    reported = bool(errors)
    if not consistent_report(data, result.returncode):
        errors.append("The architecture report is incomplete or inconsistent")
        raise Refusal("BOUNDARY-DIRECTION", "\n".join(errors))
    if result.returncode or not data["summary"]["conforms"]:
        errors.append("The architecture report does not conform, including existing paths")
    if errors:
        raise Refusal("BOUNDARY-DIRECTION", "\n".join(errors), findings=reported)
    return len(declared)


def names(checkout, current):
    errors = list(vocabulary.features(current, vocabulary.default_features(current)))
    lint = []
    configured_paths = True
    for name, package in sorted(current.items()):
        data = charter.facts(package)
        if data["side"] == "shared":
            errors.extend(vocabulary.source(name, package))
        if any(row["check"] == "clippy" for row in data.get("does_not", [])):
            path = Path(package["manifest_path"]).with_name("clippy.toml")
            if not path.is_file():
                configured_paths = False
                errors.append(f"{name}: missing clippy.toml")
            else:
                rules = tomllib.loads(path.read_text(encoding="utf-8"))
                fields = {"disallowed-types", "disallowed-methods", "disallowed-macros"}
                configured = fields.intersection(rules)
                if not configured or any(not isinstance(rules[key], list) or not rules[key] for key in configured):
                    configured_paths = False
                    errors.append(f"{name}: declare at least one populated resolved-path disallow list")
            lint.extend(["-p", name])
    if errors:
        raise Refusal("BOUNDARY-NAMES", "\n".join(errors), findings=configured_paths)
    return lint


def lint_names(checkout, lint):
    if lint:
        env = checkout.environment()
        env.pop("CLIPPY_CONF_DIR", None)
        result = checkout.cargo("clippy", "--locked", "--all-features", "--lib", "--no-deps", *lint, "--",
                                "-Fclippy::disallowed-types", "-Fclippy::disallowed-methods",
                                "-Fclippy::disallowed-macros", env=env, check=False, timeout=900)
        require(result.returncode == 0, "BOUNDARY-NAMES", "Clippy failed. Inspect its resolved-path or build diagnostic.")


def public_differences(checkout, current, previous, new_docs, old_docs, tree):
    differences = []
    for name in sorted(new_docs.keys() | old_docs.keys()):
        old = rust.surface(old_docs[name]) if name in old_docs else []
        new = rust.surface(new_docs[name]) if name in new_docs else []
        sides = {charter.facts(group[name]).get("side") for group in (previous, current)
                 if name in group and charter.facts(group[name])}
        roles = {charter.facts(group[name]).get("role") for group in (previous, current)
                 if name in group and charter.facts(group[name])}
        if "contract" in roles:
            require(not (Counter(old) - Counter(new)), "BOUNDARY-API",
                    f"{name} lost or changed contract items: {sorted((Counter(old) - Counter(new)).elements())}")
            if name in old_docs and name in new_docs:
                require(not rust.semver(name, old_docs[name], new_docs[name]), "BOUNDARY-API",
                        f"{name} failed the compatibility check")
        if old != new:
            path = rel(current[name], checkout.root) if name in current else rel(previous[name], tree)
            item = entry(name, "public surface", sorted((Counter(old) - Counter(new)).elements()),
                         sorted((Counter(new) - Counter(old)).elements()), path)
            if "shared" not in sides:
                item.pop("label")
            differences.append(item)
    return differences


def check(checkout, current, selection):
    charters = {name: charter.facts(package) for name, package in current.items()}
    drafts = sorted(name for name, value in charters.items() if value["draft"])
    require(not drafts, "CHAR-DECLARATION", "Complete the four-section charters for " + ", ".join(drafts))
    failures = []
    try:
        edges = architecture(checkout, current, charters)
    except Refusal as error:
        failures.append(error)
    try:
        lint = names(checkout, current)
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        if not failures and not isinstance(error, Refusal):
            raise
        failures.append(error)
    if failures:
        primary, *additional = failures
        findings = all(isinstance(error, Refusal) and error.fields.get("findings") for error in failures)
        raise Refusal(primary.code, str(primary), findings=findings,
                      additional_refusals=list(map(diagnostic, additional)))
    lint_names(checkout, lint)
    rust.tool_versions()
    with TemporaryDirectory(prefix="cma-boundaries-") as temp:
        directory = Path(temp)
        target = Path(checkout.environment()["CARGO_TARGET_DIR"])
        manifest = checkout.api / "Cargo.toml"
        private_docs = directory / "facade"
        current_paths = rust.documents(current, current, manifest, target, private_output=private_docs)
        workspace_docs = {path.stem: path for path in current_paths.values()}
        config = checkout.root / ".github/cma-ci/policy/architecture.toml"
        directions = tomllib.loads(config.read_text(encoding="utf-8"))["directions"]
        layers = {name: value["layer"] for name, value in charters.items()}
        facade_docs = {path.stem: private_docs / path.name for path in current_paths.values()}
        facades = []
        for name, path in sorted(current_paths.items()):
            if not directions.get(layers[name]):
                continue
            doc = rust.rustdoc(facade_docs[path.stem], private=True)
            facades.extend(rust.facade_reexports(name, doc, current, directions, layers, facade_docs,
                                                  source_root=checkout.api))
        require(not facades, "BOUNDARY-DIRECTION", "\n".join(facades))
        missing = []
        for name, path in sorted(current_paths.items()):
            public = {"::".join(parts) for parts, _, _ in rust.exports(rust.rustdoc(path), workspace_docs)}
            missing.extend(charter.assignments(name, charters[name], public))
        require(not missing, "CHAR-DECLARATION", "\n".join(missing))
        if any(c["side"] == "shared" for c in charters.values()):
            errors = references.check(current, current_paths, directory, workspace_docs)
            require(not errors, "BOUNDARY-REFERENCES", "\n".join(errors))
        with snapshot(checkout, selection.base) if selection.base else nullcontext(None) as tree:
            changes = []
            surface = []
            if tree:
                previous = previous_packages(checkout, tree)
                # Separate base artifacts by revision so they cannot satisfy a candidate build.
                base_target = target / "boundary-base" / selection.base
                previous_paths = rust.documents(previous, previous, tree / "api/Cargo.toml", base_target)
                changes = charter_differences(checkout, current, previous, tree)
                surface = public_differences(checkout, current, previous, current_paths, previous_paths, tree)
    return {"workspace_edges": edges, "charters": len(charters), "public_surface": surface,
            "review": changes + [item for item in surface if item.get("label")]}


def docs(checkout, package):
    name = package["name"]
    data = charter.facts(package)
    require(data, "CHAR-DECLARATION", f"{name} has no charter")
    with TemporaryDirectory(prefix="cma-charter-") as directory:
        header = Path(directory) / "charter.html"
        header.write_text(charter.render(name, data), encoding="utf-8")
        if charter.integration_suite(package, workspace_root=checkout.api):
            targets = [("--test", target["name"]) for target in package["targets"]]
        else:
            targets = [("--lib",)] if charter.library(package) else [("--bins",)]
        for target in targets:
            checkout.cargo("rustdoc", "--locked", "-p", name, *target, "--", "--html-before-content", header,
                           timeout=900)
