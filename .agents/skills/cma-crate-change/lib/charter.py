"""Job F. Cargo is the only reader of workspace manifests."""
from collections import Counter, defaultdict, deque
from difflib import unified_diff
import html
import json
from pathlib import Path

SIDES = {"agent-manager", "event-gateway", "shared", "runtime", "tooling"}
SERVICES = {"agent-manager", "event-gateway"}
LAYERS = set("layer1 layer2 layer3 layer4 helper wire types conversation-types binary "
             "runtime-bridge probe leaf core engine execution http".split())
ROLES = set("contract kit domain service adapter executable".split())
SECTIONS = {
    "does": {"exports", "person"},
    "does_not": {"direction", "references", "vocabulary", "clippy", "person"},
    "use_when": {"callers", "person"},
    "do_not_use_when": {"other_callers", "person"},
}
# A newly created package must start with a complete charter.
DRAFTS = set("""
cma cma-am-auth cma-am-mongo-primitives cma-codex-acp cma-journey-probe
cma-qualification cma-runtime-wire cma-types cmaeg cmaeg-console cmaeg-core
cmaeg-discord cmaeg-execution cmaeg-github cmaeg-http cmaeg-lark cmaeg-media
cmaeg-storage cmaeg-telegram cmaeg-tools cmaeg-whatsapp layer1-public layer2-core
layer3-adapter layer4-runtime
""".split())
REQUIRED_WORDS = set("agent_manager cmaam am event_gateway gateway cmaeg eg discord "
                     "telegram whatsapp github lark codex opensandbox".split())


def text(value):
    return isinstance(value, str) and value.strip() == value and bool(value)


def names(values):
    return (isinstance(values, list) and bool(values) and all(map(text, values))
            and len(set(values)) == len(values))


def library(pkg):
    kinds = {"lib", "rlib", "dylib", "proc-macro", "cdylib", "staticlib"}
    return next((t["name"] for t in pkg["targets"] if kinds.intersection(t["kind"])), None)


def facts(pkg):
    return (pkg["metadata"] or {}).get("cma")


def validate(name, c, packages):
    if not isinstance(c, dict):
        return [f"F5 {name}: add [package.metadata.cma]"]
    errors = []

    def require(ok, message):
        if not ok:
            errors.append(f"F5 {name}: {message}")

    for field, choices in (("side", SIDES), ("layer", LAYERS), ("role", ROLES)):
        require(text(c.get(field)) and c[field] in choices, f"missing or invalid {field}")
    draft = c.get("draft")
    require(isinstance(draft, bool), "declare draft as a boolean")
    shared = c.get("side") == "shared"
    require(not draft or (name in DRAFTS and not shared), "a full charter is required")
    keys = {"side", "layer", "role", "draft", "does"}
    if not draft:
        keys.update(SECTIONS)
    if shared:
        require(library(packages[name]), "a shared crate must expose a library")
        keys.add("forbidden")
        require(names(c.get("forbidden")) and REQUIRED_WORDS <= set(c["forbidden"]),
                "include the service, provider and channel vocabulary")
    require(set(c) == keys, f"missing or unknown fields {sorted(set(c) ^ keys)}")
    for section in SECTIONS:
        if section not in keys:
            continue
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
                # An executable can have no permitted callers.
                valid = (key == "crates" and line.get(key) == []) or names(line.get(key))
                require(valid and set(line[key]) <= set(packages) - {name},
                        where + f" needs existing {key} crates")
            require(set(line) == fields, where + " has missing or unknown fields")
        if draft:
            require(len(lines) == 1 and seen == {"person"}, "mark the draft Does line person")
        elif section == "does":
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
    if c["draft"]:
        title += " (draft)"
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
    for src, dst, kind, target, alias, *_ in sorted(declarations):
        c = charters[dst]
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
                if ((start in SERVICES and end in SERVICES - {start}) or
                        (start == "shared" and end != "shared")):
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
