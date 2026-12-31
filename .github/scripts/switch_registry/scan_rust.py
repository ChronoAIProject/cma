"""Find Rust switch reads, structured definitions and finite dispatch boundaries."""

import hashlib
import re
from dataclasses import replace
from pathlib import Path

from ci_tracks.syntax import descendants, string_value
from effective_config_reads import compact, phase, tail
from effective_config_scope import split_arguments, tokens

from .callback_evidence import dispatch_evidence
from .callback_flow import References
from .defaults import read_defaults
from .dispatch import resolve
from .model import KEY, SWITCH, Read, Scan, Site, Unresolved, symbol
from .native_reads import check_environment_values, environment_imports, raw_kind
from .parser_defaults import linked_defaults, parser_reads
from .rust_contracts import AM_DEFAULTS, EG_DEFAULTS, structured_reads
from .source_index import SourceIndex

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
    "write_flag",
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


def local_constant(node, name):
    scope = node.parent
    while scope is not None:
        if scope.type == "block":
            for item in scope.named_children:
                if (
                    item.type == "const_item"
                    and compact(item.child_by_field_name("name")) == name
                ):
                    return literal(item.child_by_field_name("value"))
        scope = scope.parent
    return None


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
            local_constant(node, name)
            or constants.get(name)
            or imported.get(name)
            or imported.get(name.rsplit("::", 1)[-1])
        )
    return None


def read_expression(function, arguments, raw):
    name = compact(function)
    method = function.child_by_field_name("field")
    short = compact(method) if method else tail(function)
    if raw in {"vars", "vars_os"}:
        return None, None, True
    if raw:
        args = [
            part
            for part in arguments.named_children
            if not part.type.endswith("comment")
        ]
        return (args[0] if len(args) == 1 else None), raw, True
    if short in LOOKUP_CALLS or name.startswith("Setting::"):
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


def has_absent_pattern(pattern):
    text = compact(pattern)
    return bool(re.match(r"^(?:None|Err\(VarError::NotPresent\))(?:\||$)", text))


def expression_default(node):
    # Match parser forms with a literal source default. Unmodeled forms must
    # point to executable parser evidence rather than assuming false.
    parent = node.parent
    while parent is not None and parent.type in {
        "try_expression",
        "field_expression",
        "call_expression",
        "parenthesized_expression",
        "match_expression",
        "binary_expression",
    }:
        if parent.type == "binary_expression":
            condition = parent.parent
            if (
                condition.type == "if_expression"
                and condition.child_by_field_name("condition") == parent
                and compact(parent.child_by_field_name("right")) == 'Ok("true")'
                and any(child.type == "!=" for child in parent.children)
                and compact(condition.child_by_field_name("consequence")).startswith(
                    "{returnErr("
                )
            ):
                return False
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
            fallback = re.search(
                r'\.unwrap_or\("(true|false)"\)$',
                compact(parent.child_by_field_name("value")),
            )
            for arm in parent.child_by_field_name("body").named_children:
                pattern = arm.child_by_field_name("pattern")
                value = arm.child_by_field_name("value")
                if (
                    fallback
                    and pattern
                    and value
                    and compact(pattern) == f'"{fallback[1]}"'
                    and compact(value) in {"true", "false"}
                ):
                    return compact(value) == "true"
                if pattern and has_absent_pattern(pattern) and value is not None:
                    evidence = re.fullmatch(r"(?:Ok\()?(true|false)\)?", compact(value))
                    if evidence:
                        return evidence[1] == "true"
                    # A guarded optional subsystem returns no configuration.
                    if compact(value) in {"returnOk(None)", "returnOk(None);"}:
                        return False
                    if compact(value) == "Ok(Self::Observe)" and any(
                        compact(arm.child_by_field_name("value")) == "Ok(Self::Enforce)"
                        for arm in parent.child_by_field_name("body").named_children
                        if arm.type == "match_arm"
                    ):
                        return False
        parent = parent.parent
    return None


def scan_source(path, tree, known, external_test=False, imported=None, native=None):
    imported = imported or {}
    native = native or {}
    aliases = environment_imports(tree)
    constants = constant_values(tree)
    reads = []
    unresolved = []

    def emit(node, key, *, surface="rust", kind=None, default=None, recognized=False):
        test = external_test or phase(node, "env_read", path) == "test"
        if recognized and not KEY.fullmatch(key):
            dynamic(node)
            return
        if (
            recognized or key in known or SWITCH.fullmatch(key) or kind
        ) and KEY.fullmatch(key):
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
            raw = native.get(node) or raw_kind(compact(fn), aliases)
            arg, name, must_resolve = read_expression(fn, args, raw)
            if arg is None:
                if must_resolve:
                    dynamic(node)
                continue
            key = argument_key(arg, constants, imported)
            if key is None:
                if must_resolve and (
                    raw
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
                lookup = (
                    fn.type == "identifier"
                    and name in {"lookup", "get_env", "read_env"}
                    and (
                        "/config/" in path
                        or path.endswith(
                            ("config.rs", "config_validation.rs", "service_config.rs")
                        )
                    )
                )
                emit(
                    node,
                    key,
                    surface="rust-input"
                    if key not in known and (raw or lookup)
                    else "rust",
                    kind=kind,
                    default=expression_default(node),
                    recognized=bool(raw or lookup),
                )
                if name == "flag" and (
                    path.startswith(("api/crates/cma/src/config/", "api/crates/cma-agent-manager/src/config/"))
                    or path == "api/crates/cma/src/config.rs"
                ):
                    emit(node, key, surface="am-flag", kind="bool")
                if name in {"observe", "write_flag"} and path.startswith(
                    "api/crates/cmaeg/src/"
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
                    emit(
                        node, key, surface="rust-build", kind="derived", recognized=True
                    )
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
    if not external_test:
        reads.extend(read_defaults(path, tree))
        reads.extend(
            parser_reads(
                path, tree, lambda node: argument_key(node, constants, imported)
            )
        )
    return Scan(list(dict.fromkeys(reads)), list(dict.fromkeys(unresolved)))


def ancestors(node):
    current = node.parent
    while current is not None:
        yield current
        current = current.parent


def scan(root, known):
    index = SourceIndex(root)
    trees = index.trees
    external_tests = index.test_paths
    references = References(index)
    native, macro_reads, diagnostics = check_environment_values(references)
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
            native.get(path.relative_to(root).as_posix()),
        )
        reads.extend(evidence.reads)
        unresolved.extend(evidence.unresolved)
    graduated = {read.key: read for read in reads if read.surface == "graduated"}
    absence = {
        "am-flag": (AM_DEFAULTS, "None=>Ok(GRADUATED.contains(&key))"),
        "eg-flag": (EG_DEFAULTS, "letmutenabled=prerequisites(name).is_some();"),
    }
    authority = {
        surface
        for surface, (path, branch) in absence.items()
        if (tree := trees.get(root / path)) is not None
        and branch in re.sub(r"\s+", "", compact(tree))
    }
    reads = [
        replace(read, default=False)
        if read.surface in authority and read.key not in graduated
        else read
        for read in reads
    ]
    relative = {path.relative_to(root): tree for path, tree in trees.items()}
    reads.extend(linked_defaults(relative))
    test_paths = {path.relative_to(root) for path in external_tests}
    dynamic_reads = list(resolve(relative, test_paths, unresolved))
    dynamic_reads, invocations, callback_errors = dispatch_evidence(
        index, dynamic_reads, references
    )
    diagnostics += callback_errors
    for path, node in macro_reads:
        key = literal(node)
        if key and KEY.fullmatch(key):
            reads.append(
                Read(
                    key,
                    Site(path, symbol(node)),
                    node.start_point.row + 1,
                    "rust" if key in known else "rust-input",
                )
            )
        else:
            diagnostics += (
                f"{path}:{node.start_point.row + 1}: unresolved switch lookup in macro",
            )
    for item, call in invocations:
        args = call.child_by_field_name("arguments")
        values = [
            arg for arg in args.named_children if not arg.type.endswith("comment")
        ]
        if len(values) != 1:
            continue
        key = argument_key(
            values[0], constant_values(relative[Path(item.path)]), imported
        )
        if key and KEY.fullmatch(key):
            reads.append(
                Read(
                    key,
                    Site(item.path, symbol(call)),
                    call.start_point.row + 1,
                    "rust" if key in known else "rust-input",
                    default=expression_default(call),
                )
            )
    return Scan(reads, dynamic_reads, diagnostics)
