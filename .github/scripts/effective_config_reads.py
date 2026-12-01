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
from effective_config_scope import attributes, test_files, test_only

BASELINE = Path(".github/scripts/effective-config-read-inventory")
ADAPTER = "api/crates/cma-effective-config/src/lookup.rs"
ENV_READS = frozenset({"var", "var_os", "vars", "vars_os"})
CONFIG_LOADERS = frozenset({"Config", "ConfigBuilder", "Environment", "File", "Source", "*"})
BUILD_MACROS = frozenset({"env", "option_env"})
LOADERS = frozenset({"dotenv", "dotenvy", "envy", "getenv", "secure_getenv", "std_env"})
SCOPED = re.compile(r"(?<![\w])(?:std::)?env::(?:var|var_os|vars|vars_os)(?![\w])")
MACRO_IMPORT = re.compile(r"\b(?:use|extern\s+crate)\s+[^;]+;")
MACRO_PATH = re.compile(r"(?<![\w:$])(?:::)?(?:[A-Za-z_]\w*::)+[A-Za-z_]\w*")
MACRO_CALL = re.compile(r"(?<![\w$])([A-Za-z_]\w*)\s*([!(])")
MACRO_IMPORT_NAMES = re.compile(r"\b(?:" + "|".join(sorted(LOADERS | {
    "std", "env", "config",
})) + r")\b")


def compact(node):
    return re.sub(r"\s+", "", node.text.decode())


def tail(node):
    return compact(node).rsplit("::", 1)[-1]


def import_paths(node, prefix=()):
    if node.type == "scoped_use_list":
        path = node.child_by_field_name("path")
        use_list = node.child_by_field_name("list")
        nested = (*prefix, *compact(path).split("::")) if path else prefix
        yield from import_paths(use_list, nested)
    elif node.type == "use_list":
        for child in node.named_children:
            yield from import_paths(child, prefix)
    elif node.type == "use_as_clause":
        yield from import_paths(node.child_by_field_name("path"), prefix)
    elif node.type == "self":
        yield prefix
    else:
        yield (*prefix, *compact(node).split("::"))


def declares_local_config(node):
    parent = node.parent
    while parent is not None:
        if parent.type in {"source_file", "declaration_list", "block"}:
            for sibling in parent.named_children:
                if (sibling.type == "mod_item"
                        and compact(sibling.child_by_field_name("name")) == "config"
                        and not any(re.match(r"#\[cfg(?:_attr)?\s*\(", attr)
                                    for attr in attributes(sibling))):
                    return True
        if parent.type == "declaration_list" and parent.parent.type == "mod_item":
            break
        parent = parent.parent
    return False


def config_loader(parts):
    return bool(parts) and parts[0] == "config" and (
        len(parts) == 1 or parts[1] in CONFIG_LOADERS
    )


def import_kind(node, scope=None):
    argument = node.child_by_field_name("argument")
    if argument is None:
        return None
    for parts in import_paths(argument):
        absolute = parts[:1] == ("",)
        if absolute:
            parts = parts[1:]
        # An imported function or module can be called through an alias later.
        # A crate-root binding can carry env through further aliases or
        # re-exports. Record that boundary before a caller can obscure it.
        if parts in {("std",), ("std", "env"), ("env",)}:
            return "env_import"
        if parts[:2] == ("std", "env") or parts[:1] == ("env",):
            if parts[-1] in ENV_READS | {"*"}:
                return "env_import"
        if parts and (parts[0] in LOADERS or parts[-1] in {"getenv", "secure_getenv"}):
            return "loader_import"
        if config_loader(parts) and (absolute or not declares_local_config(scope if scope is not None else node)):
            return "loader_import"
    return None


def extern_crate_kind(node):
    name = compact(node.child_by_field_name("name"))
    if name == "std" and node.child_by_field_name("alias"):
        return "env_import"
    if name in LOADERS | {"config"}:
        return "loader_import"
    return None


def scoped_read(path, scope):
    if SCOPED.search(path):
        return "env_read"
    parts = path.removeprefix("::").split("::")
    if parts[0] in LOADERS or parts[-1] in {"getenv", "secure_getenv"}:
        return "loader_read"
    if config_loader(parts) and (path.startswith("::") or not declares_local_config(scope)):
        if not in_import(scope):
            return "loader_read"
    return None


def macro_tokens(node):
    if node.type.endswith("_comment"):
        return
    if node.type.endswith("_literal"):
        yield "_literal"
    elif node.child_count:
        for child in node.children:
            yield from macro_tokens(child)
    else:
        yield node.text.decode().removeprefix("r#")


def macro_kind(node):
    # The grammar keeps macro bodies as tokens. Parse only complete import
    # fragments and reject unresolved imports that name configuration inputs.
    source = re.sub(r"\s*::\s*", "::", " ".join(macro_tokens(node)))
    for match in MACRO_IMPORT.finditer(source):
        declaration = match.group()
        if not MACRO_IMPORT_NAMES.search(declaration):
            continue
        try:
            item, = parse(declaration, RUST).named_children
        except ValueError:
            return "macro_read"
        kind = import_kind(item, node) if item.type == "use_declaration" else extern_crate_kind(item)
        if kind:
            return "macro_read"
    if any(scoped_read(match.group(), node) for match in MACRO_PATH.finditer(source)):
        return "macro_read"
    calls = MACRO_CALL.findall(source)
    if any(name in LOADERS for name, _ in calls):
        return "macro_read"
    if any(name in BUILD_MACROS and delimiter == "!" for name, delimiter in calls):
        return "build_env"
    return None


def in_import(node):
    while node.parent is not None:
        node = node.parent
        if node.type == "use_declaration":
            return True
        if node.type in {"source_file", "declaration_list", "block"}:
            break
    return False


def classify(node):
    if node.type == "use_declaration":
        return import_kind(node)
    if node.type == "extern_crate_declaration":
        return extern_crate_kind(node)
    if node.type == "macro_invocation":
        name = node.child_by_field_name("macro")
        if name and tail(name) in BUILD_MACROS:
            return "build_env"
    if node.type in {"token_tree", "token_tree_pattern"}:
        if node.parent is None or node.parent.type != node.type:
            return macro_kind(node)
    if node.type == "scoped_identifier":
        return scoped_read(compact(node), node)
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
        if test_only(parent):
            return "test"
        if parent.type == "function_item":
            attribute = parent.prev_named_sibling
            while attribute is not None and attribute.type == "attribute_item":
                if compact(attribute) in {"#[test]", "#[tokio::test]"} or compact(attribute).startswith("#[tokio::test("):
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


def registered_name_discovery(node):
    call = node.parent
    if (compact(node) != "std::env::vars_os" or call is None
            or call.type != "call_expression" or compact(call) != "std::env::vars_os()"):
        return False
    invocation = call.parent.parent
    if (invocation is None or invocation.type != "call_expression"
            or compact(invocation) != "prefixed_names(std::env::vars_os(),prefix)"):
        return False
    function = call.parent
    while function is not None and function.type != "function_item":
        function = function.parent
    if function is None or compact(function.child_by_field_name("name")) != "names_with_prefix":
        return False
    implementation = function.parent.parent
    return (implementation is not None and implementation.type == "impl_item"
            and implementation.child_by_field_name("trait") is None
            and compact(implementation.child_by_field_name("type")) == "ProcessEnv")


def read_sites(path, source, *, tree=None, external_test=False):
    tree = tree if tree is not None else parse(source, RUST)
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
        if path == ADAPTER and registered_name_discovery(node):
            continue
        if node.parent and node.parent.type in {"scoped_identifier", "scoped_use_list"}:
            continue
        context = phase(node, kind, path)
        if external_test and context == "runtime":
            context = "test"
        entries[(context, kind, signature(node))] += 1
    return entries


def inventory(root):
    result = {}
    crates = root / "api" / "crates"
    trees = {}
    for file in sorted(crates.rglob("*.rs")):
        try:
            trees[file.resolve()] = parse(file.read_bytes(), RUST)
        except (ValueError, UnicodeError, RecursionError) as error:
            raise ValueError(f"{file}: unable to classify Rust reads") from error
    externally_test_only = test_files(trees, crates)
    root = root.resolve()
    for file, tree in trees.items():
        path = file.relative_to(root).as_posix()
        sites = read_sites(path, None, tree=tree, external_test=file in externally_test_only)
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
        # Existing reads may move into a test scope or be recognized as build
        # macros. The reverse direction still requires a new inventory entry.
        unseen = new - old
        for (phase, kind, digest), count in list(unseen.items()):
            if phase == "test":
                old_runtime = old[("runtime", kind, digest)] - new[("runtime", kind, digest)]
                unseen[(phase, kind, digest)] -= min(count, max(old_runtime, 0))
            if phase == "build" and kind == "build_env":
                old_macros = sum(
                    max(0, old[(context, "macro_read", digest)] - new[(context, "macro_read", digest)])
                    for context in ("runtime", "test", "build")
                )
                unseen[(phase, kind, digest)] -= min(count, old_macros)
        deltas = [(+unseen, "unclassified")]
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
