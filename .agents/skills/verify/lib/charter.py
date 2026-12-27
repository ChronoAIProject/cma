"""Job F. Cargo is the only reader of workspace manifests."""
from collections import Counter, defaultdict, deque
from difflib import unified_diff
import html
import json
from pathlib import Path
import re

from refusals import require

NON_SERVICE = {"shared", "runtime", "tooling", "integration"}
# The architecture policy spells the charter's tooling side "tool".
RESERVED_SERVICE_NAMES = NON_SERVICE | {"tool"}
ROLES = set("contract kit domain service adapter executable test".split())
SECTIONS = {
    "does": {"exports", "person"},
    "does_not": {"direction", "references", "vocabulary", "clippy", "person"},
    "use_when": {"callers", "person"},
    "do_not_use_when": {"other_callers", "person"},
}


def text(value):
    return isinstance(value, str) and value.strip() == value and bool(value)


def names(values):
    return (isinstance(values, list) and bool(values) and all(map(text, values))
            and len(set(values)) == len(values))


def terms(values):
    return names(values) and all(re.fullmatch(r"[a-z0-9]+(?:_[a-z0-9]+)*", word) for word in values)


def policy(packages, *, prior=False):
    """Read the workspace charter vocabulary from the resolved Cargo manifest."""
    metadata = getattr(packages, "metadata", None)
    section = metadata.get("cma", {}) if isinstance(metadata, dict) else {}
    if prior and isinstance(section, dict) and "charter" not in section:
        return None
    data = section.get("charter") if isinstance(section, dict) else None
    require(isinstance(data, dict) and data.keys() == {"services", "layers", "forbidden"}
            and names(data["services"]) and names(data["layers"]) and terms(data["forbidden"])
            and len(data["services"]) >= 2 and RESERVED_SERVICE_NAMES.isdisjoint(data["services"])
            and all(re.fullmatch(r"[a-z][a-z0-9_-]*", item) for item in data["services"]),
            "CHAR-DECLARATION", "Declare services, layers and forbidden terms in [workspace.metadata.cma.charter]")
    return data


def policy_change(current, previous):
    before, after = policy(previous, prior=True), policy(current)
    if before == after:
        return None
    minimum = before
    if minimum is None:
        # Before the workspace declaration, the base package charters
        # recorded the active services, layers and common vocabulary.
        rows = [c for pkg in previous.values() if (c := facts(pkg))]
        shared = [set(c["forbidden"]) for c in rows if c["side"] == "shared"]
        minimum = {
            "services": {c["side"] for c in rows} - NON_SERVICE,
            "layers": {c["layer"] for c in rows},
            "forbidden": set.intersection(*shared) if shared else set(),
        }
    for key, values in minimum.items():
        removed = sorted(set(values) - set(after[key]))
        require(not removed, "CHAR-DECLARATION", f"Restore workspace charter {key}: {removed}")
    return before, after


def library(pkg):
    kinds = {"lib", "rlib", "dylib", "proc-macro", "cdylib", "staticlib"}
    return next((t["name"] for t in pkg["targets"] if kinds.intersection(t["kind"])), None)


def facts(pkg):
    return (pkg["metadata"] or {}).get("cma")


def in_integration_tree(package, workspace_root):
    if workspace_root is None:
        return False
    try:
        root = Path(workspace_root).resolve(strict=True) / "tests/integration"
        return Path(package["manifest_path"]).resolve(strict=True).parent.is_relative_to(root)
    except (KeyError, TypeError, ValueError, OSError, RuntimeError):
        return False


def integration_suite(package, c=None, *, workspace_root):
    """Identify an unpublished test root from its Cargo targets and charter."""
    c = facts(package) if c is None else c
    if not isinstance(c, dict) or (c.get("side"), c.get("layer"), c.get("role")) != (
            "integration", "integration", "test"):
        return False
    if package.get("publish") != [] or not package.get("targets"):
        return False
    try:
        directory = Path(package["manifest_path"]).resolve(strict=True).parent
        if not in_integration_tree(package, workspace_root):
            return False
        return (all(t["kind"] == ["test"] and t.get("crate_types") == ["bin"]
                    and t.get("test") is True
                    and not t.get("required-features")
                    and (src := Path(t["src_path"]).resolve(strict=True)).is_file()
                    and src.is_relative_to(directory)
                    for t in package["targets"])
                and all(dep.get("kind") == "dev" and not dep.get("optional") for dep in package["dependencies"]))
    except (KeyError, TypeError, ValueError, OSError, RuntimeError):
        return False


def validate(name, c, packages, *, workspace_root=None):
    if not isinstance(c, dict):
        return [f"F5 {name}: add [package.metadata.cma]"]
    errors = []

    def require(ok, message):
        if not ok:
            errors.append(f"F5 {name}: {message}")

    rules = policy(packages)
    sides = NON_SERVICE.union(rules["services"])
    for field, choices in (("side", sides), ("layer", rules["layers"]), ("role", ROLES)):
        require(text(c.get(field)) and c[field] in choices, f"missing or invalid {field}")
    in_suite_dir = in_integration_tree(packages[name], workspace_root)
    suite = (c.get("side") == "integration" or c.get("layer") == "integration"
             or c.get("role") == "test" or in_suite_dir)
    if suite:
        require(integration_suite(packages[name], c, workspace_root=workspace_root),
                "use an unpublished test-only package under api/tests/integration with dev-dependencies only")
    shared = c.get("side") == "shared"
    require(c.get("draft") is False, "a full charter requires draft = false")
    keys = {"side", "layer", "role", "draft", *SECTIONS}
    if shared:
        require(library(packages[name]), "a shared crate must expose a library")
        keys.add("forbidden")
        require(terms(c.get("forbidden")) and set(rules["forbidden"]) <= set(c["forbidden"]),
                "include the service, provider and channel vocabulary")
    require(set(c) == keys, f"missing or unknown fields {sorted(set(c) ^ keys)}")
    for section in SECTIONS:
        lines = c.get(section)
        if not isinstance(lines, list) or not lines:
            require(False, f"write {section}")
            continue
        seen = set()
        for i, line in enumerate(lines, 1):
            where = f"{section} line {i}"
            if not isinstance(line, dict):
                require(False, where + " needs text and a check or person")
                continue
            check = line.get("check")
            require(text(line.get("text")), where + " needs text")
            if not text(check) or check not in SECTIONS[section]:
                require(False, where + " needs an applicable check or person")
                continue
            seen.add(check)
            fields = {"text", "check"}
            if check == "exports":
                fields.add("items")
                require(names(line.get("items")), where + " must assign named exports")
            if check == "callers" or section == "do_not_use_when":
                key = "crates" if check == "callers" else "instead"
                fields.add(key)
                if suite and key == "crates":
                    require(line.get(key) == [], "a test suite cannot have callers")
                # An executable can have no permitted callers.
                valid = (key == "crates" and line.get(key) == []) or names(line.get(key))
                require(valid and set(line[key]) <= set(packages) - {name},
                        where + f" needs existing {key} crates")
            require(set(line) == fields, where + " has missing or unknown fields")
        if section == "does":
            if library(packages[name]):
                require(seen == {"exports"}, "assign each Does line public items")
            else:
                require(seen == {"person"}, "mark a binary-only responsibility person")
        elif section == "does_not":
            if shared:
                require({"direction", "references", "vocabulary"} <= seen,
                        "declare all shared prohibitions")
            else:
                require(seen <= {"clippy", "person"}, "shared checks require a shared crate")
                if not library(packages[name]):
                    require("clippy" not in seen, "clippy checks require a library target")
        else:
            require(SECTIONS[section] <= seen, f"{section} needs caller and purpose rules")
    return errors


def counts(c):
    rows = [row for section in SECTIONS for row in c.get(section, [])]
    manual = sum(row["check"] == "person" for row in rows)
    return len(rows) - manual, manual


def describe(c, sections=SECTIONS):
    for sec in sections:
        for row in c.get(sec, []):
            check = "a person judges" if row["check"] == "person" else row["check"]
            suffix = "".join(f" {k} = {', '.join(row[k])}" for k in ("items", "crates", "instead")
                             if k in row)
            yield f"{sec.replace('_', ' ').capitalize()} [{check}] {row['text']}{suffix}"


def render(name, c):
    title = f"{name} — {c['side']} / {c['layer']} / {c['role']}"
    content = ["<section><h2>" + html.escape(title) + "</h2>"]
    for section in SECTIONS:
        if section not in c:
            continue
        content.append("<h3>" + section.replace("_", " ").capitalize() + "</h3><ul>")
        for row in c[section]:
            check = "a person judges" if row["check"] == "person" else row["check"]
            content.append("<li>" + html.escape(row["text"] + " [" + check + "]"))
            for field in ("crates", "instead"):
                if field in row:
                    content.append(" " + field + " " + html.escape(", ".join(row[field])))
            if "items" in row:
                content.append("<details><summary>Assigned paths</summary><pre>" +
                               html.escape("\n".join(row["items"])) + "</pre></details>")
            content.append("</li>")
        content.append("</ul>")
    return "".join(content) + "</section>"


def assignments(name, c, paths):
    # Match exact public paths, including members and renamed re-exports.
    assigned = Counter(x for row in c["does"] for x in row["items"])
    return [f"F5 {name}::{item}: expected one Does line per export "
            f"(assigned {assigned[item]}, exported {item in paths})"
            for item in sorted(set(assigned) | paths) if item not in paths or assigned[item] != 1]


def edges(packages):
    # Use Cargo's resolved local paths, including renamed, optional and inactive targets.
    by_path = {str(Path(p["manifest_path"]).parent): n for n, p in packages.items()}
    result = set()
    for name, pkg in packages.items():
        for d in pkg["dependencies"]:
            if d.get("path") is None:
                continue
            target = by_path.get(d["path"])
            if not target or target != d["name"]:
                raise ValueError(f"F1 {name}: unclassified path dependency {d['name']}")
            result.add((name, target, d["kind"] or "normal", d["target"] or "",
                        d["rename"] or "", d["optional"], d["uses_default_features"],
                        tuple(sorted(d["features"]))))
    return result


def directions(charters, declarations):
    graph = defaultdict(list)
    errors = []
    for src, dst, kind, target, alias, *options in sorted(declarations):
        c = charters[dst]
        if (c["side"] == "integration" or
                charters[src]["side"] == "integration" and (kind != "dev" or (options and options[0]))):
            errors.append(f"F1 {src} -{kind}-> {dst}: integration tests must be roots with dev-dependencies only")
        graph[src].append((dst, kind))
        allowed = {n for row in c.get("use_when", []) for n in row.get("crates", [])}
        if any("crates" in row for row in c.get("use_when", [])) and src not in allowed:
            other = next(row for row in c["do_not_use_when"] if row["check"] == "other_callers")
            errors.append(f"F1 {src} -{kind}-> {dst}: unlisted caller, use "
                          + " or ".join(other["instead"]))
    for src, c in sorted(charters.items()):
        start = c["side"]
        seen = {src}
        queue = deque([(src, src)])
        while queue:
            node, path = queue.popleft()
            for dst, kind in graph[node]:
                if dst in seen:
                    continue
                seen.add(dst)
                end = charters[dst]["side"]
                route = path + f" -{kind}-> {dst}"
                if ((start not in NON_SERVICE and end not in NON_SERVICE and end != start) or
                        (start == "shared" and end != "shared") or
                        end == "runtime"):
                    errors.append("F1 forbidden path " + route)
                queue.append((dst, route))
    return errors


def changes(old, new):
    def lines(obj):
        return json.dumps(obj, sort_keys=True, indent=2, ensure_ascii=False).splitlines()
    for name in sorted(set(old) | set(new)):
        before = facts(old[name]) if name in old else None
        after = facts(new[name]) if name in new else None
        if before != after or name not in old or name not in new:
            action = "new crate" if name not in old else "boundary"
            yield f"F4 {action} {name}\n" + "\n".join(unified_diff(
                lines(before), lines(after), "base", "head", lineterm=""))
        def config(group):
            if name not in group:
                return []
            path = Path(group[name]["manifest_path"]).with_name("clippy.toml")
            return path.read_text().splitlines() if path.is_file() else []
        left, right = config(old), config(new)
        if left != right:
            yield f"F4 {name} Clippy rules\n" + "\n".join(unified_diff(
                left, right, "base", "head", lineterm=""))
    for edge in sorted(edges(new) - edges(old)):
        src, dst, kind, *_ = edge
        try:
            guidance = list(describe(facts(new[dst]) or {}, ("use_when", "do_not_use_when")))
        except (TypeError, KeyError, AttributeError):
            guidance = ["Invalid charter: fix the F5 errors."]
        yield (f"F4 new edge {src} -{kind}-> {dst} {edge[3:]}\n" +
               "\n".join(guidance or ["No caller rules yet. Review the intended use and exclusions."]))
