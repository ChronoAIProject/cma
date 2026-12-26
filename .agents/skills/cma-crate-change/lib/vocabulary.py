"""Use rust-analyzer's Rust tokens, including inactive code, for F1 and F3."""
from collections import defaultdict
import json
import os
from pathlib import Path
import re
import subprocess

from charter import SERVICES, facts
from rust_surface import NIGHTLY


def words(name, forbidden):
    value = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    value = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", value)
    tokens = re.findall("[a-z0-9]+", value.lower())
    joined = "".join(tokens)
    return sorted(w for w in forbidden if (w in tokens if len(w) == 2 else
                  w.replace("_", "") in joined))


STRINGS = {"STRING", "BYTE_STRING", "C_STRING"}
ESCAPE = re.compile(r"\\(?:x([0-9a-fA-F]{2})|u\{([0-9a-fA-F_]+)\}|(\r?\n\s*)|(.))")


def literal_value(token):
    """Read a Rust string token without executing the expression containing it."""
    prefix, _, text = token.partition('"')
    body = text.rpartition('"')[0]
    if "r" in prefix:
        return body

    def replace(match):
        byte, scalar, newline, char = match.groups()
        if byte or scalar:
            return chr(int((byte or scalar).replace("_", ""), 16))
        if newline:
            return ""
        return {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}.get(char, char)

    return ESCAPE.sub(replace, body)


def literals(node, forbidden):
    if node["kind"] in STRINGS:
        matched = words(literal_value(node["text"]), forbidden)
        if matched:
            yield matched, node["start"][1] + 1
        return
    if node["kind"] in {"ATTR", "MACRO_CALL"}:
        seq = [t for t in tokens(node) if t["kind"] not in {"WHITESPACE", "COMMENT"}]
        names = [t["text"] for t in seq if t["kind"] == "IDENT"]
        if node["kind"] == "ATTR" and names[:1] == ["doc"]:
            return
        if node["kind"] == "MACRO_CALL" and names[-1:] == ["concat"]:
            body = next((c for c in node.get("children", []) if c["kind"] == "TOKEN_TREE"), None)
            if body:
                args = [t for t in tokens(body) if t["kind"] not in {"WHITESPACE", "COMMENT", "COMMA"}][1:-1]
                if args and all(t["kind"] == "STRING" for t in args):
                    value = "".join(literal_value(t["text"]) for t in args)
                    matched = words(value, forbidden)
                    if matched:
                        yield matched, node["start"][1] + 1
                    return
    for child in node.get("children", []):
        yield from literals(child, forbidden)


def identifiers(node, cfg=False):
    if node["kind"] in {"ATTR", "MACRO_CALL"}:
        # Include cfg!, cfg_attr and inactive attributes even on another target.
        cfg = any(t.get("text") in {"cfg", "cfg_attr"} for t in tokens(node))
    if node["kind"] in {"IDENT", "LIFETIME_IDENT"} or (cfg and node["kind"] == "STRING"):
        yield node["text"], node["start"][1] + 1
    for child in node.get("children", []):
        yield from identifiers(child, cfg)


def tokens(node):
    if "text" in node:
        yield node
    for child in node.get("children", []):
        yield from tokens(child)


def rust_files(pkg):
    root = Path(pkg["manifest_path"]).parent
    for path in sorted(root.rglob("*.rs")):
        if "target" not in path.relative_to(root).parts:
            yield path


def syntax_tree(path, data):
    tree = json.loads(subprocess.check_output(["rust-analyzer", "+" + NIGHTLY, "parse", "--json"], input=data, timeout=30))
    if tree["kind"] != "SOURCE_FILE":
        raise ValueError(f"could not parse {path}")
    return tree


def included_files(node):
    # Check direct Rust source reuse, including tests. Ignore strings in comments,
    # ordinary constants and data reads such as include_str!.
    if node["kind"] in {"ATTR", "MACRO_CALL"}:
        seq = [t for t in tokens(node) if t["kind"] not in {"WHITESPACE", "COMMENT"}]
        for i, t in enumerate(seq):
            if t["kind"] != "STRING" or i < 2:
                continue
            prev = [k["text"] for k in seq[max(0, i - 3):i]]
            if prev[-2:] == ["path", "="] or prev[:2] == ["include", "!"]:
                yield t["text"].split('"', 2)[1], t["start"][1] + 1
    for child in node.get("children", []):
        yield from included_files(child)


def source_links(packages):
    roots = {Path(p["manifest_path"]).parent: n for n, p in packages.items()}
    for root, src in roots.items():
        for path in rust_files(packages[src]):
            data = path.read_bytes()
            if b"../" not in data or (b"path" not in data and b"include" not in data):
                continue
            for value, line in included_files(syntax_tree(path, data)):
                file = (path.parent / value).resolve()
                dest = next((roots[p] for p in file.parents if p in roots), None)
                if dest and dest != src:
                    yield src, dest, f"source {path.relative_to(root)}:{line}"


def source_directions(packages, declarations):
    # A literal source import can bypass Cargo entirely. Require a matching
    # package edge so the existing gate also checks its direction and callers.
    pairs = {(src, dst) for src, dst, *_ in declarations}
    for src, dst, site in source_links(packages):
        side = facts(packages[src])["side"]
        target = facts(packages[dst])["side"]
        if (src, dst) not in pairs:
            yield f"F1 {src} {site}: undeclared source dependency on {dst}"
        elif (side in SERVICES and target in SERVICES - {side}) or (
                side == "shared" and target != "shared"):
            yield f"F1 {src} {site}: forbidden source dependency on {dst}"


def source(name, package):
    directory = Path(package["manifest_path"]).parent
    forbidden = facts(package)["forbidden"]
    for path in rust_files(package):
        tree = syntax_tree(path, path.read_bytes())
        for ident, line in identifiers(tree):
            if words(ident, forbidden):
                yield f"F3 {name}/{path.relative_to(directory)}:{line}: forbidden identifier or cfg {ident}"
        for matched, line in literals(tree, forbidden):
            yield f"F3 {name}/{path.relative_to(directory)}:{line}: forbidden service literal ({', '.join(matched)})"


def default_features(packages):
    """Get actual production features separately. A workspace-wide resolve unifies both."""
    result = defaultdict(set)
    for side in sorted(SERVICES):
        roots = [n for n, p in packages.items()
                 if facts(p)["side"] == side and facts(p)["role"] == "executable"]
        if not roots:
            raise ValueError(f"F3 no executable for {side}")
        cmd = [os.environ.get("CARGO", "cargo"), "tree", "--locked", "--prefix", "none", "--edges", "normal,build",
               "--format", "{p}|{f}", *(part for n in sorted(roots) for part in ("-p", n))]
        lines = subprocess.check_output(cmd, text=True, timeout=120).splitlines()
        if not lines:
            raise ValueError("F3 missing resolved production features")
        for line in lines:
            package, sep, feature_list = line.removesuffix(" (*)").partition("|")
            name = package.split(" ", 1)[0]
            if name in packages and facts(packages[name])["side"] == "shared":
                if not sep:
                    raise ValueError(f"F3 unrecognized cargo tree row: {line}")
                for key in filter(None, feature_list.split(",")):
                    result[name, key].add(side)
    return result


def features(packages, resolved=None):
    # Attribute feature requests to the declaring service, before Cargo unifies roots.
    # Follow forwards such as local = ["alias/extra"], defaults and local aliases.
    active = defaultdict(set)
    for p in packages.values():
        side = facts(p)["side"]
        if side not in SERVICES:
            continue
        for dep in p["dependencies"]:
            name = dep["name"]
            if not dep.get("path") or facts(packages[name])["side"] != "shared":
                continue
            alias = dep["rename"] or name
            stack = list(dep["features"])
            if dep["uses_default_features"]:
                stack.append("default")
            for values in p["features"].values():
                for item in values:
                    key, sep, feature = item.partition("/")
                    if sep and key.rstrip("?") == alias:
                        stack.append(feature)
            while stack:
                key = stack.pop()
                if side not in active[name, key]:
                    active[name, key].add(side)
                    stack.extend(packages[name]["features"].get(key, []))
    for name, p in sorted(packages.items()):
        c = facts(p)
        if c["side"] != "shared":
            continue
        for dep in p["dependencies"]:
            for attr in ("target", "rename"):
                value = dep.get(attr)
                if value and words(value, c["forbidden"]):
                    yield f"F3 {name}: forbidden dependency {attr} {value}"
        for key, values in sorted(p["features"].items()):
            if any(words(v, c["forbidden"]) for v in [key, *values]):
                yield f"F3 {name}: forbidden feature name or forwarding in {key} = {values}"
            if resolved is not None and len(resolved[name, key]) == 1:
                user = next(iter(resolved[name, key]))
                yield f"F3 {name}/{key}: enabled only by {user}, move it to that side"
                continue
            users = active[name, key]
            if len(users) == 1:
                yield f"F3 {name}/{key}: enabled only by {next(iter(users))}, move it to that side"
