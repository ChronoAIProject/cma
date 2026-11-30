"""Check Rust configuration read sites against the explicit migration inventory.

The Rust parser provides syntax, not name resolution. Raw imports, function
references and macro tokens are covered here. Integrating services also use
Clippy's disallowed methods for type-checked calls.
"""

import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re

from ci_tracks.syntax import RUST, descendants, parse

BASELINE = Path(".github/scripts/effective-config-read-inventory")
ADAPTER = "api/crates/cma-effective-config/src/lookup.rs"
ENV_READS = frozenset({"var", "var_os", "vars", "vars_os"})
BUILD_MACROS = frozenset({"env", "option_env"})
LOADERS = frozenset({"dotenv", "dotenvy", "envy", "getenv", "secure_getenv", "std_env"})
SCOPED = re.compile(r"(?<![\w])(?:std::)?env::(?:var|var_os|vars|vars_os)(?![\w])")


def compact(node):
    return re.sub(r"\s+", "", node.text.decode())


def tail(node):
    return compact(node).rsplit("::", 1)[-1]


def loader_name(name):
    return name.split("::", 1)[0] in LOADERS or name.startswith("config::Config::builder")


def import_kind(node):
    text = compact(node)
    if re.search(r"\b(?:std::)?env(?:::|as|[,};])", text):
        words = set(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", node.text.decode()))
        # Treat the module or function import as the read boundary even when
        # an alias escapes this file and is called from a different module.
        stem = text.split("env", 1)[1]
        if words & ENV_READS or "self" in words or stem.startswith(("as", ",", "}", "::*", ";")):
            return "env_import"
    if re.search(r"\b(?:dotenvy?|envy|std_env|getenv|secure_getenv|config::Config)\b", node.text.decode()):
        return "loader_import"
    return None


def classify(node):
    if node.type == "use_declaration":
        return import_kind(node)
    if node.type == "macro_invocation":
        name = node.child_by_field_name("macro")
        if name and tail(name) in BUILD_MACROS:
            return "build_env"
    if node.type in {"token_tree", "token_tree_pattern"}:
        text = compact(node)
        if SCOPED.search(text) or re.search(r"(?:env|option_env|dotenv)!|(?:getenv|secure_getenv)\(", text):
            return "macro_read"
    if node.type == "scoped_identifier":
        text = compact(node)
        if SCOPED.search(text):
            return "env_read"
        if loader_name(text.removeprefix("::")) or tail(node) in {"getenv", "secure_getenv"}:
            return "loader_read"
    if node.type == "call_expression":
        function = node.child_by_field_name("function")
        if function and function.type == "identifier" and compact(function) in LOADERS:
            return "loader_read"
    return None


def phase(node, kind, path):
    if kind == "build_env" or path.endswith("/build.rs"):
        return "build"
    parent = node
    while parent is not None:
        if parent.type in {"function_item", "mod_item"}:
            attribute = parent.prev_named_sibling
            while attribute is not None and attribute.type == "attribute_item":
                if compact(attribute) in {"#[test]", "#[tokio::test]", "#[cfg(test)]"} or compact(attribute).startswith("#[tokio::test("):
                    return "test"
                attribute = attribute.prev_named_sibling
        parent = parent.parent
    return "runtime"


def signature(node):
    # A call's full expression distinguishes a new literal or a change to a
    # dynamic read. Hashing avoids copying source strings into the inventory.
    parent = node.parent
    if parent is not None and parent.type == "call_expression" and node == parent.child_by_field_name("function"):
        node = parent
    return hashlib.sha256(compact(node).encode()).hexdigest()


def read_sites(path, source):
    tree = parse(source, RUST)
    entries = Counter()
    for node in descendants(tree):
        kind = classify(node)
        if kind is None:
            continue
        # Scope is per read site. A test file can contain runtime code.
        if path == ADAPTER and compact(node) in {"std::env::var", "std::env::var_os"}:
            attribute = node.parent
            if attribute is not None and compact(attribute) in {"std::env::var(name)", "std::env::var_os(name)"}:
                continue
        if node.parent and node.parent.type in {"scoped_identifier", "scoped_use_list"}:
            continue
        if node.type in {"token_tree", "token_tree_pattern"} and node.parent and node.parent.type == node.type:
            continue
        entries[(phase(node, kind, path), kind, signature(node))] += 1
    return entries


def inventory(root):
    result = {}
    for file in sorted((root / "api" / "crates").rglob("*.rs")):
        path = file.relative_to(root).as_posix()
        try:
            sites = read_sites(path, file.read_bytes())
        except (ValueError, UnicodeError, RecursionError) as error:
            raise ValueError(f"{path}: unable to classify Rust reads") from error
        if sites:
            result[path] = [[*signature, count] for signature, count in sorted(sites.items())]
    return result


def inventory_json(result):
    # One record per file keeps this transition inventory easy to diff.
    return "{\n" + ",\n".join(f"  {json.dumps(name)}: {json.dumps(rows, separators=(',', ':'))}"
                                for name, rows in sorted(result.items())) + "\n}\n"


def owner(path):
    crate = Path(path).parts[2]
    if crate in {"cma", "cma-am-auth", "cma-am-mongo-primitives", "cma-am-reporting", "layer1-public", "layer3-adapter"}:
        return "am"
    if crate == "cmaeg" or crate.startswith("cmaeg-"):
        return "eg"
    return "shared"


def inventory_group(path):
    if path.startswith("api/crates/cma/src/store/"):
        return "am-store"
    if path.startswith("api/crates/cma/src/sandbox/"):
        return "am-sandbox"
    return owner(path)


def read_inventory(root):
    previous = {}
    directory = root / BASELINE
    for group in ("am", "am-store", "am-sandbox", "eg", "shared"):
        rows = json.loads((directory / f"{group}.json").read_text())
        if not isinstance(rows, dict) or any(inventory_group(path) != group for path in rows):
            raise ValueError(f"invalid read inventory grouping: {group}")
        previous.update(rows)
    return previous


def write_inventory(root, entries):
    directory = root / BASELINE
    directory.mkdir(exist_ok=True)
    for group in ("am", "am-store", "am-sandbox", "eg", "shared"):
        (directory / f"{group}.json").write_text(inventory_json({
            path: rows for path, rows in entries.items() if inventory_group(path) == group
        }))


def changes(previous, current, *, include_obsolete=False):
    for path in sorted(previous.keys() | current.keys()):
        old = Counter({tuple(row[:3]): row[3] for row in previous.get(path, ())})
        new = Counter({tuple(row[:3]): row[3] for row in current.get(path, ())})
        deltas = [(new - old, "unclassified")]
        if include_obsolete:
            deltas.append((old - new, "obsolete"))
        for delta, verb in deltas:
            for (phase, kind, digest), count in sorted(delta.items()):
                yield f"{path}: {verb} {phase} {kind} {digest[:12]} ({count})"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--write-inventory", action="store_true",
                        help="write the proposed baseline classification batches for review")
    parser.add_argument("--strict", choices=("am", "eg"),
                        help="report surviving legacy runtime reads for a migrated service")
    args = parser.parse_args()
    try:
        current = inventory(args.root)
        if args.write_inventory:
            write_inventory(args.root, current)
            return 0
        previous = read_inventory(args.root)
        delta = list(changes(previous, current))
        if args.strict:
            delta.extend(f"{path}: legacy runtime reader remains"
                         for path, rows in current.items()
                         if owner(path) == args.strict and any(row[0] == "runtime" for row in rows))
    except (OSError, ValueError) as error:
        parser.exit(1, f"Effective config inventory failed: {error}\n")
    if delta:
        parser.exit(1, "Effective config read inventory changed:\n" + "\n".join(delta) + "\n")
    print(f"Effective config read inventory matches ({len(current)} source files)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
