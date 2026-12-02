"""Read switch declarations whose consumers use generated Rust identifiers."""

import re

from ci_tracks.syntax import descendants, string_value
from effective_config_reads import compact, phase, tail
from effective_config_scope import split_arguments, tokens

from .model import KEY, Read, Site

RUNTIME_REGISTRY = "api/crates/cma-runtime-policy/src/registry.rs"
AM_DEFAULTS = "api/crates/cma/src/config/features/gates.rs"
EG_DEFAULTS = "api/crates/cmaeg/src/config/graduated.rs"
POLICY = "CHRONO_TASK_EXPERIENCE_POLICY"
POLICY_PATH = "api/crates/layer2-core/src/sandbox/task_experience.rs"
SCOPES = {"AgentManager": "agent_manager", "EventGateway": "event_gateway"}
FAILURE_POLICIES = {
    "HoldLastValid": "hold_last_valid",
    "DenyNewWhenStale": "deny_new_when_stale",
}
DESCRIPTORS = {
    "boolean": "bool",
    "unsigned": "int",
    "duration": "int",
    "labels": "enum",
    "protected": "policy",
}


def token_tree(node):
    return next(child for child in node.named_children if child.type == "token_tree")


def fact(path, node, key, symbol, surface, **kwargs):
    return Read(key, Site(path, symbol), node.start_point.row + 1, surface, **kwargs)


def runtime_facts(path, node):
    parts = tokens(token_tree(node))
    for row in split_arguments(parts):
        if len(row) != 3 or row[1].type != "=>" or row[2].type != "token_tree":
            raise ValueError(f"{path}: unsupported runtime switch declaration")
        columns = list(split_arguments(tokens(row[2])))
        if len(columns) != 5 or any(len(col) != 1 for col in columns):
            raise ValueError(f"{path}: unsupported runtime switch declaration")
        wire, owner, default, failure, _ = [col[0] for col in columns]
        kind = compact(default)
        if kind not in {"true", "false"}:
            raise ValueError(f"{path}: runtime switch default must be boolean")
        try:
            policy = SCOPES[compact(owner)], FAILURE_POLICIES[compact(failure)]
        except KeyError:
            raise ValueError(f"{path}: unknown runtime switch authority") from None
        yield fact(
            path,
            wire,
            string_value(wire),
            compact(row[0]),
            "runtime-registry",
            kind="bool",
            default=kind == "true",
            runtime=policy,
        )


def descriptor_facts(path, node, test):
    parts = tokens(token_tree(node))
    for module in (part for part in parts if part.type == "token_tree"):
        children = tokens(module)
        for position in range(len(children) - 3):
            base, namespace, method, args = children[position : position + 4]
            if (
                base.text != b"Setting"
                or namespace.type != "::"
                or args.type != "token_tree"
                or compact(method) not in DESCRIPTORS
            ):
                continue
            parameters = list(split_arguments(tokens(args)))
            if not parameters or len(parameters[0]) != 1:
                raise ValueError(f"{path}: descriptor key requires a literal")
            key = string_value(parameters[0][0])
            if not KEY.fullmatch(key):
                continue
            if compact(method) == "protected":
                yield fact(path, base, key, key, "protected-descriptor", test=test)
            else:
                allowed = None
                if compact(method) == "labels":
                    allowed = tuple(
                        string_value(item)
                        for item in parameters[-1][1].named_children
                        if item.type == "string_literal"
                    )
                yield fact(
                    path,
                    base,
                    key,
                    key,
                    "descriptor",
                    kind=DESCRIPTORS[compact(method)],
                    allowed=allowed,
                    test=test,
                )


def flag_facts(path, node, test):
    parts = tokens(token_tree(node))
    for i, element in enumerate(parts):
        if element.type != "identifier" or (i and parts[i - 1].type != ";"):
            continue
        key = compact(element)
        if KEY.fullmatch(key):
            yield fact(path, element, key, key, "descriptor", kind="bool", test=test)


def am_projection_facts(path, node, test, name):
    parts = tokens(token_tree(node))
    if name == "declare_flags":
        yield from flag_facts(path, node, test)
    elif name == "declare_scalars":
        for position, item in enumerate(parts):
            if item.type == "identifier" and (position == 0 or parts[position - 1].type == ";"):
                yield fact(path, item, compact(item), compact(item), "rust-reference", kind="int", test=test)
    else:
        for scope in (part for part in parts if part.type == "token_tree"):
            for item in tokens(scope):
                if item.type == "identifier":
                    # Readback deliberately masks even some catalog-safe policy
                    # inputs. Register the reference without changing their
                    # existing catalog exposure contract.
                    yield fact(path, item, compact(item), compact(item), "rust-reference", test=test)


def graduated_facts(path, node, tree):
    name = node.child_by_field_name("name")
    value = node.child_by_field_name("value")
    if name.text != b"GRADUATED" or value is None:
        return
    values = value.named_children[-1]
    if values.type != "array_expression":
        raise ValueError(f"{path}: graduated defaults require a finite array")
    for child in values.named_children:
        if child.type.endswith("comment"):
            continue
        if path == AM_DEFAULTS:
            yield fact(
                path,
                child,
                string_value(child),
                "GRADUATED",
                "graduated",
                kind="bool",
                default=True,
            )
        else:
            key, dependent = [
                item
                for item in child.named_children
                if not item.type.endswith("comment")
            ]
            arrays = {
                compact(item.child_by_field_name("name")): item.child_by_field_name(
                    "value"
                )
                for item in tree.named_children
                if item.type == "const_item"
            }
            values = arrays[compact(dependent)]
            dependencies = tuple(
                item.text.decode() if item.type == "identifier" else string_value(item)
                for item in values.named_children[-1].named_children
                if not item.type.endswith("comment")
            )
            wire = key.text.decode() if key.type == "identifier" else string_value(key)
            yield fact(
                path,
                key,
                wire,
                "GRADUATED",
                "graduated",
                kind="bool",
                default=True,
                dependencies=dependencies,
            )


def policy_facts(path, node):
    name = node.child_by_field_name("name")
    if name.text not in {b"TaskExperienceCapability", b"Mode"}:
        return
    if name.text == b"Mode":
        default = None
        allowed = []
        for variant in node.child_by_field_name("body").named_children:
            if variant.type != "enum_variant":
                continue
            label = compact(variant.child_by_field_name("name")).lower()
            allowed.append(label)
            prior = variant.prev_named_sibling
            if prior is not None and compact(prior) == "#[default]":
                default = label
        yield fact(
            path,
            node,
            POLICY,
            "Mode",
            "policy-mode",
            default=default,
            allowed=tuple(allowed),
        )
        return
    for variant in node.child_by_field_name("body").named_children:
        if variant.type == "enum_variant":
            child = variant.child_by_field_name("name")
            key = re.sub(r"(?<!^)(?=[A-Z])", "_", compact(child)).lower()
            yield fact(
                path,
                child,
                f"{POLICY}.capabilities.{key}",
                "TaskExperienceCapability",
                "policy-member",
                kind="bool",
                default=False,
            )


def feature_bundle(path, node):
    name = node.child_by_field_name("name")
    value = node.child_by_field_name("value")
    if name.text == b"PART_PREFIX" and value is not None:
        prefix = string_value(value)
        if not prefix.endswith("_"):
            raise ValueError(f"{path}: invalid numbered bundle prefix")
        yield fact(path, node, prefix + "<N>", "PART_PREFIX", "bundle", kind="policy")
    if name.text in {b"SUPPORTED", b"STRING_SETTINGS"}:
        for item in value.named_children[-1].named_children:
            if item.type != "string_literal":
                if item.type.endswith("comment"):
                    continue
                raise ValueError(f"{path}: feature bundle member requires a literal")
            yield fact(path, item, string_value(item), compact(name), "bundle-member")


def structured_reads(path, tree, external_test):
    for node in descendants(tree):
        if node.type == "macro_invocation":
            name = tail(node.child_by_field_name("macro"))
            test = external_test or phase(node, "env_read", path) == "test"
            if name == "settings":
                yield from descriptor_facts(path, node, test)
            elif name == "switches" and path == RUNTIME_REGISTRY:
                yield from runtime_facts(path, node)
            elif name == "flags" and path.endswith("/effective_config/flags.rs"):
                yield from flag_facts(path, node, test)
            elif (path, name) in {
                ("api/crates/cma/src/config/effective/flags.rs", "declare_flags"),
                ("api/crates/cma/src/config/effective/scalars.rs", "declare_scalars"),
                ("api/crates/cma/src/config/effective/protected.rs", "declare_protected"),
            }:
                yield from am_projection_facts(path, node, test, name)
        elif node.type == "const_item" and path in {AM_DEFAULTS, EG_DEFAULTS}:
            yield from graduated_facts(path, node, tree)
        elif node.type == "const_item" and path.endswith("/config/feature_switches.rs"):
            yield from feature_bundle(path, node)
        elif node.type == "enum_item" and path == POLICY_PATH:
            yield from policy_facts(path, node)
