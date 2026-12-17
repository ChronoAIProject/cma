"""Discover native Rust readers across local syntax and crate boundaries."""

from collections import defaultdict

from ci_tracks.syntax import descendants
from effective_config_reads import ENV_READS, compact, tail

from .callback_flow import ENVIRONMENT, arguments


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


def check_environment_values(references):
    diagnostics = set()
    macro_reads = set()
    native = defaultdict(dict)
    for name in ENVIRONMENT:
        for path, node in references.entries(name):
            parent = node.parent
            if (
                parent.type == "call_expression"
                and parent.child_by_field_name("function") == node
            ):
                native[path][parent] = name[-1]
                continue
            args = node.next_named_sibling
            if (
                parent.type == "token_tree"
                and args is not None
                and args.type == "token_tree"
                and args.children[0].type == "("
            ):
                values = arguments(args)
                if len(values) == 1 and values[0].type in {
                    "string_literal",
                    "raw_string_literal",
                }:
                    macro_reads.add((path, values[0]))
                    continue
            diagnostics.add(
                (path, node.start_point.row + 1, "unmodeled environment function value")
            )
    return (
        native,
        macro_reads,
        tuple(
            f"{path}:{line}: incomplete switch callback analysis: {reason}"
            for path, line, reason in sorted(diagnostics)
        ),
    )
