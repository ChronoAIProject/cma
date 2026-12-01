"""Find Rust switch reads, structured definitions and finite dispatch boundaries."""

import hashlib
import re
from dataclasses import replace

from ci_tracks.syntax import RUST, descendants, parse, string_value
from effective_config_reads import ENV_READS, compact, phase, tail
from effective_config_scope import split_arguments, test_files, tokens

from .model import KEY, SWITCH, Read, Scan, Site, Unresolved, source_files, symbol
from .rust_contracts import structured_reads

BOOL_CALLS = {
    "flag",
    "optional_bool",
    "parse_bool",
    "parse_bool_env",
    "read_bool",
    "boolean",
    "strict_bool",
    "bool_flag",
    "env_flag",
    "enabled",
    "bool_env_on",
    "bool_env_off",
}

# These are Rust API names. The recognized config method/closure names never
# cause a non-switch arbitrary literal to be classified as a credential read.
LOOKUP_CALLS = BOOL_CALLS | {
    "lookup",
    "get",
    "get_env",
    "env_value",
    "read_env",
    "env_string",
    "number",
    "unsigned",
    "duration",
    "read_setting",
    "record",
    "from_env",
    "observe",
}
BUILD_MACROS = {"env", "option_env"}
CARGO_KEYS = {"CARGO_MANIFEST_DIR", "CARGO_PKG_VERSION", "OUT_DIR", "TARGET", "PROFILE"}


def literal(node):
    if node is None:
        return None
    if node.type == "raw_string_literal":
        fragments = [
            child.text.decode()
            for child in node.named_children
            if child.type == "string_content"
        ]
        return fragments[0] if len(fragments) == 1 else None
    try:
        return string_value(node)
    except ValueError:
        return None


def environment_imports(tree):
    """Resolve local std/env imports, including groups and renamed functions."""
    aliases = {"std::env": "env", "env": "env"}
    for node in descendants(tree):
        if node.type == "extern_crate_declaration":
            name = node.child_by_field_name("name")
            alias = node.child_by_field_name("alias")
            if name is not None and name.text == b"std" and alias is not None:
                aliases[f"{compact(alias)}::env"] = "env"
        if node.type != "use_declaration":
            continue
        argument = node.child_by_field_name("argument")
        for path, binding in import_bindings(argument):
            path = path.removeprefix("::")
            if path in aliases and aliases[path] == "env":
                aliases[binding] = "env"
            parent, _, last = path.rpartition("::")
            if aliases.get(parent) == "env" and last in ENV_READS:
                aliases[binding] = last
            if aliases.get(parent) == "env" and last == "*":
                aliases.update({name: name for name in ENV_READS})
    return aliases


def import_bindings(node, prefix=""):
    if node.type == "scoped_use_list":
        path = node.child_by_field_name("path")
        yield from import_bindings(
            node.child_by_field_name("list"), prefix + compact(path) + "::"
        )
    elif node.type == "use_list":
        for child in node.named_children:
            yield from import_bindings(child, prefix)
    elif node.type == "use_as_clause":
        yield (
            prefix + compact(node.child_by_field_name("path")),
            compact(node.child_by_field_name("alias")),
        )
    elif node.type == "self":
        path = prefix.removesuffix("::")
        yield path, path.rsplit("::", 1)[-1]
    else:
        yield prefix + compact(node), tail(node)


def raw_kind(name, aliases):
    name = name.removeprefix("::")
    if aliases.get(name) in ENV_READS:
        return aliases[name]
    parent, _, member = name.rpartition("::")
    return member if member in ENV_READS and aliases.get(parent) == "env" else None


def constant_values(tree):
    candidates = {}
    ambiguous = set()
    for node in descendants(tree):
        if node.type not in {"const_item", "static_item"}:
            continue
        value = literal(node.child_by_field_name("value"))
        if value is None or not KEY.fullmatch(value):
            continue
        name = compact(node.child_by_field_name("name"))
        if name in candidates and candidates[name] != value:
            ambiguous.add(name)
        candidates[name] = value
    return {name: value for name, value in candidates.items() if name not in ambiguous}


def argument_key(node, constants, imported):
    value = literal(node)
    if value is not None:
        return value
    if (
        node.type in {"reference_expression", "parenthesized_expression"}
        and len(node.named_children) == 1
    ):
        return argument_key(node.named_children[0], constants, imported)
    if node.type in {"identifier", "scoped_identifier"}:
        name = compact(node)
        return (
            constants.get(name)
            or imported.get(name)
            or imported.get(name.rsplit("::", 1)[-1])
        )
    return None


def read_expression(function, arguments, aliases):
    name = compact(function)
    raw = raw_kind(name, aliases)
    method = function.child_by_field_name("field")
    short = compact(method) if method else tail(function)
    if raw in {"vars", "vars_os"}:
        return None, None, True
    if raw or short in LOOKUP_CALLS or name.startswith("Setting::"):
        args = list(arguments.named_children)
        if args:
            position = (
                1
                if short in BOOL_CALLS
                and len(args) > 1
                and args[0].type != "string_literal"
                else 0
            )
            return (
                args[position],
                short,
                raw is not None or short in {"lookup", "flag", "get_env", "read_env"},
            )
    return None, None, False


def expression_default(node, name):
    # Match parser forms with a literal source default. Unmodeled forms must
    # point to executable parser evidence rather than assuming false.
    if name in {"bool_env_on", "on_by_default", "default_enabled"}:
        return True
    parent = node.parent
    while parent is not None and parent.type in {
        "try_expression",
        "field_expression",
        "call_expression",
        "parenthesized_expression",
        "match_expression",
    }:
        if parent.type == "call_expression":
            function = parent.child_by_field_name("function")
            field = (
                function.child_by_field_name("field") if function is not None else None
            )
            if field is not None and compact(field) == "unwrap_or":
                args = parent.child_by_field_name("arguments").named_children
                if len(args) == 1 and args[0].type == "boolean_literal":
                    return args[0].text == b"true"
        if parent.type == "match_expression":
            for arm in parent.child_by_field_name("body").named_children:
                pattern = arm.child_by_field_name("pattern")
                value = arm.child_by_field_name("value")
                if pattern and pattern.text == b"None" and value is not None:
                    evidence = re.fullmatch(r"(?:Ok\()?(true|false)\)?", compact(value))
                    if evidence:
                        return evidence[1] == "true"
        parent = parent.parent
    return None


def scan_source(path, tree, known, external_test=False, imported=None):
    imported = imported or {}
    aliases = environment_imports(tree)
    constants = constant_values(tree)
    reads = []
    unresolved = []

    def emit(node, key, *, surface="rust", kind=None, default=None):
        test = external_test or phase(node, "env_read", path) == "test"
        if key in known or SWITCH.fullmatch(key) or kind and KEY.fullmatch(key):
            reads.append(
                Read(
                    key,
                    Site(path, symbol(node)),
                    node.start_point.row + 1,
                    surface,
                    kind,
                    default,
                    test,
                )
            )

    def dynamic(node):
        if not external_test and phase(node, "env_read", path) != "test":
            digest = hashlib.sha256(compact(node).encode()).hexdigest()
            unresolved.append(
                Unresolved(Site(path, symbol(node)), node.start_point.row + 1, digest)
            )

    for node in descendants(tree):
        if node.type == "call_expression":
            fn = node.child_by_field_name("function")
            args = node.child_by_field_name("arguments")
            if fn is None or args is None:
                continue
            arg, name, must_resolve = read_expression(fn, args, aliases)
            if arg is None:
                if must_resolve:
                    dynamic(node)
                continue
            key = argument_key(arg, constants, imported)
            if key is None:
                if must_resolve and (
                    raw_kind(compact(fn), aliases)
                    or (
                        fn.type == "identifier"
                        and len(args.named_children) == 1
                        and (
                            "/config/" in path
                            or path.endswith(
                                ("config_validation.rs", "service_config.rs")
                            )
                        )
                    )
                    or name == "flag"
                    and len(args.named_children) > 1
                ):
                    dynamic(node)
            else:
                kind = "bool" if name in BOOL_CALLS and KEY.fullmatch(key) else None
                emit(node, key, kind=kind, default=expression_default(node, name))
                if name == "flag" and path.startswith("api/crates/cma/src/config/"):
                    emit(node, key, surface="am-flag", kind="bool")
                if name == "observe" and path.startswith(
                    "api/crates/cmaeg/src/config/"
                ):
                    emit(node, key, surface="eg-flag", kind="bool")
        elif node.type == "macro_invocation":
            name = tail(node.child_by_field_name("macro"))
            if name in BUILD_MACROS:
                args = next(
                    child for child in node.named_children if child.type == "token_tree"
                )
                first, *_ = [*split_arguments(tokens(args)), []]
                key = (
                    argument_key(first[0], constants, imported)
                    if len(first) == 1
                    else None
                )
                if key is None:
                    dynamic(node)
                elif key not in CARGO_KEYS:
                    emit(node, key, surface="rust-build", kind="derived")
        elif node.type in {"string_literal", "raw_string_literal"}:
            key = literal(node)
            if (
                key
                and (key in known or SWITCH.fullmatch(key))
                and not any(
                    ancestor.type == "macro_definition" for ancestor in ancestors(node)
                )
            ):
                # Exact string tokens also cover match arms and typed keys
                # passed through helper layers. Free-form messages are ignored.
                emit(node, key, surface="rust-reference")
    reads.extend(structured_reads(path, tree, external_test))
    return Scan(list(dict.fromkeys(reads)), list(dict.fromkeys(unresolved)))


def ancestors(node):
    current = node.parent
    while current is not None:
        yield current
        current = current.parent


def scan(root, known):
    crates = root / "api/crates"
    trees = {}
    for file in source_files(root, "api/crates", {".rs"}):
        try:
            trees[file.resolve()] = parse(file.read_bytes(), RUST)
        except (OSError, ValueError):
            raise ValueError(
                f"{file.relative_to(root)}: Rust source could not be scanned"
            ) from None
    if not trees:
        return Scan([], [])
    external_tests = test_files(trees, crates)
    reads, unresolved = [], []
    constants = {}
    conflicts = set()
    for tree in trees.values():
        for name, value in constant_values(tree).items():
            if name in constants and constants[name] != value:
                conflicts.add(name)
            constants[name] = value
    imported = {
        name: value for name, value in constants.items() if name not in conflicts
    }
    for path, tree in trees.items():
        evidence = scan_source(
            path.relative_to(root).as_posix(),
            tree,
            known,
            path in external_tests,
            imported,
        )
        reads.extend(evidence.reads)
        unresolved.extend(evidence.unresolved)
    graduated = {read.key: read for read in reads if read.surface == "graduated"}
    reads = [
        replace(read, default=False)
        if read.surface in {"am-flag", "eg-flag"} and read.key not in graduated
        else read
        for read in reads
    ]
    return Scan(reads, unresolved)
