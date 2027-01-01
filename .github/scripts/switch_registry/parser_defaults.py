"""Extract absent-input defaults from small Rust parser expressions."""

import re
from collections import defaultdict

from ci_tracks.syntax import descendants
from effective_config_reads import compact, phase, tail

from .defaults import absent_value
from .model import KEY, Read, Site, symbol

BOOL_RETURN = re.compile(r"(?:Ok\((true|false)\)|(true|false))")


def boolean_default(text):
    match = BOOL_RETURN.fullmatch(text or "")
    return (match[1] or match[2]) == "true" if match else None


def match_default(node, follow):
    if node.type != "match_expression":
        return None
    value = absent_value(node)
    result = boolean_default(value)
    if result is not None:
        return result
    call = re.fullmatch(r"([a-z_]+)\(None\)", value or "")
    return follow(call[1]) if call else None


def parser_default(node, follow=lambda _: None):
    if node is None:
        return None
    if node.type == "function_item":
        node = node.child_by_field_name("body")
    if node.type == "closure_expression":
        node = node.child_by_field_name("body")
    if node.type in {"block", "expression_statement"}:
        items = [
            item for item in node.named_children if not item.type.endswith("comment")
        ]
        if len(items) == 3 and compact(items[-2]).startswith("tracing::info!("):
            binding = items[0]
            if (
                binding.type == "let_declaration"
                and compact(items[-1])
                == f"Ok({compact(binding.child_by_field_name('pattern'))})"
            ):
                return parser_default(binding.child_by_field_name("value"), follow)
        if len(items) != 1:
            return None
        return parser_default(items[0], follow)
    return match_default(node, follow)


def arguments(node):
    return tuple(
        child
        for child in node.child_by_field_name("arguments").named_children
        if not child.type.endswith("comment")
    )


def local_parsers(tree):
    definitions = defaultdict(list)
    for node in descendants(tree):
        if node.type == "function_item":
            name = node.child_by_field_name("name")
        elif node.type == "let_declaration":
            name = node.child_by_field_name("pattern")
            node = node.child_by_field_name("value")
            if node is None or node.type != "closure_expression":
                continue
        else:
            continue
        definitions[compact(name)].append(node)
    return {name: items[0] for name, items in definitions.items() if len(items) == 1}


def parser_reads(path, tree, resolve_key):
    definitions = local_parsers(tree)

    def follow(name):
        return parser_default(definitions.get(name))

    for node in descendants(tree):
        if node.type != "call_expression":
            continue
        name = tail(node.child_by_field_name("function"))
        if name not in {
            "parsed_bool",
            "boolean",
            "env_flag",
            "flag",
            "shared_sessions",
            "enabled",
            "from_lookup_keys",
        }:
            continue
        if phase(node, "env_read", path) == "test":
            continue
        args = arguments(node)
        key = None
        value = None
        if name == "parsed_bool" and len(args) == 2:
            descriptor = re.fullmatch(r"&registry::([A-Z][A-Z0-9_]+)", compact(args[0]))
            if descriptor:
                key = descriptor[1]
                value = (
                    follow(compact(args[1]))
                    if args[1].type == "identifier"
                    else parser_default(args[1], follow)
                )
        elif name == "from_lookup_keys" and len(args) == 5:
            parser = definitions.get(name)
            if parser is not None:
                parameter = parser.child_by_field_name("parameters").named_children[3]
                variable = compact(parameter.child_by_field_name("pattern"))
                matches = [
                    item
                    for item in descendants(parser)
                    if item.type == "match_expression"
                    and compact(item.child_by_field_name("value"))
                    == f"lookup({variable})?.as_deref()"
                ]
                if len(matches) == 1:
                    value = match_default(matches[0], follow)
                    key = resolve_key(args[3])
        elif name in {"boolean", "env_flag", "flag", "shared_sessions", "enabled"}:
            value = follow(name)
            if value is not None:
                for arg in args:
                    source = arg
                    while source.type in {
                        "try_expression",
                        "call_expression",
                        "field_expression",
                    }:
                        if source.type == "call_expression":
                            callee = source.child_by_field_name("function")
                            if callee.type == "identifier" and compact(callee) in {
                                "lookup",
                                "get",
                            }:
                                inner = arguments(source)
                                source = inner[0] if len(inner) == 1 else source
                                break
                            source = callee
                        elif source.type == "field_expression":
                            source = source.child_by_field_name("value")
                        else:
                            source = source.named_children[0]
                    key = resolve_key(source)
                    if key is not None:
                        break
        if value is not None and key is not None and KEY.fullmatch(key):
            yield Read(
                key,
                Site(path, symbol(node)),
                node.start_point.row + 1,
                "parser-default",
                default=value,
            )


def linked_defaults(trees):
    """Join the few parsers whose input and missing-value branch span files."""
    am = "api/crates/cma/src/"
    eg = "api/crates/cmaeg/src/"
    links = (
        (
            "CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED",
            am + "store/agent_ownership/program_port.rs",
            'failure_record::diagnostics_enabled(std::env::var("CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED",))',
            "api/crates/cma-operation-runner/src/agent_ownership/failure_record.rs",
            "diagnostics_enabled",
        ),
        (
            "CMAEG_ADVERTISE_PUBLIC_API_URL",
            eg + "config/management.rs",
            "Err(VarError::NotPresent)=>None",
            eg + "config/origins.rs",
            "parse_api_advertisement",
        ),
    )
    by_path = {path.as_posix(): tree for path, tree in trees.items()}
    for key, caller, routing, path, name in links:
        caller_tree, parser_tree = by_path.get(caller), by_path.get(path)
        if (
            caller_tree is None
            or parser_tree is None
            or routing not in compact(caller_tree)
        ):
            continue
        if key not in compact(caller_tree) or name not in compact(caller_tree):
            continue
        parser = local_parsers(parser_tree).get(name)
        value = parser_default(parser)
        if value is not None:
            yield Read(
                key,
                Site(path, name),
                parser.start_point.row + 1,
                "parser-default",
                default=value,
            )

    path = am + "store/mongo_diagnostics/mod.rs"
    tree = by_path.get(path)
    if tree is not None:
        parsers = local_parsers(tree)
        install, configured = parsers.get("install"), parsers.get("install_configured")
        if (
            install is not None
            and configured is not None
            and "std::env::var(crate::config::MONGO_DIAGNOSTICS_ENABLED)"
            in compact(install)
            and "install_configured(options,pool,value.as_deref().ok())"
            in compact(install)
            and 'ifvalue!=Some("true")||!output::initialize()' in compact(configured)
            and "returnNone;" in compact(configured)
        ):
            yield Read(
                "CHRONO_MONGO_DIAGNOSTICS_ENABLED",
                Site(path, "install_configured"),
                configured.start_point.row + 1,
                "parser-default",
                default=False,
            )

    for file, name, key, binding in (
        (
            "activity.rs",
            "gateway_audit_subject",
            "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT",
            "subject",
        ),
        ("task_audit.rs", "from_lookup", "CHRONO_TASK_AUDIT_SELECTION", "value"),
    ):
        path = am + "config/" + file
        tree = by_path.get(path)
        if tree is None:
            continue
        parser = local_parsers(tree).get(name)
        absent = f'letSome({binding})=lookup("{key}")?else{{returnOk(None);}};'
        if parser is not None and absent in compact(parser):
            yield Read(
                key,
                Site(path, name),
                parser.start_point.row + 1,
                "parser-null",
            )
