"""Read defaults from known Rust parser and Default implementation shapes."""

import re

from ci_tracks.syntax import descendants
from effective_config_reads import compact

from .model import Read, Site

BOOL = {"true": True, "false": False}
PLATFORM = "api/crates/cma-platform/src/platform.rs"
BUDGET = "api/crates/cma-platform/src/budget.rs"
REPLICA = "api/crates/cmaeg/src/replicas/config.rs"
PLATFORM_FIELDS = {
    "InactivitySettings": ("inactivity", ("auto_pause_enabled",)),
    "TriggerSettings": ("triggers", ("enabled", "orchestration_paused")),
    "MarketplaceSettings": ("marketplace", ("enabled",)),
    "UsageReportingSettings": ("usage_reporting", ("measured_visible",)),
    "BudgetSettings": ("model_budget", ("enabled",)),
}


def absent_value(match):
    for arm in match.child_by_field_name("body").named_children:
        pattern = arm.child_by_field_name("pattern")
        value = arm.child_by_field_name("value")
        if pattern is None or value is None:
            continue
        parts = compact(pattern).split("|")
        if any(
            part == "None"
            or re.fullmatch(r"Err\((?:std::env::)?VarError::NotPresent\)", part)
            for part in parts
        ):
            return compact(value)
    return None


def field_values(function):
    return {
        compact(node.child_by_field_name("field")): compact(
            node.child_by_field_name("value")
        )
        for node in descendants(function)
        if node.type == "field_initializer"
    }


def platform_defaults(tree):
    for node in tree.named_children:
        name = node.child_by_field_name("name")
        if node.type == "struct_item" and name.text.decode() in PLATFORM_FIELDS:
            prior = node.prev_named_sibling
            while prior is not None and prior.type == "attribute_item":
                if re.search(r"\bDefault\b", compact(prior)) and compact(
                    prior
                ).startswith("#[derive("):
                    yield (
                        name.text.decode(),
                        node,
                        {
                            compact(field.child_by_field_name("name")): "false"
                            for field in node.child_by_field_name("body").named_children
                            if field.type == "field_declaration"
                            and compact(field.child_by_field_name("type")) == "bool"
                        },
                    )
                prior = prior.prev_named_sibling
        elif node.type == "impl_item":
            trait = node.child_by_field_name("trait")
            target = node.child_by_field_name("type")
            if (
                trait is not None
                and compact(trait) == "Default"
                and compact(target) in PLATFORM_FIELDS
            ):
                for function in node.child_by_field_name("body").named_children:
                    method = function.child_by_field_name("name")
                    if method is not None and method.text == b"default":
                        yield compact(target), function, field_values(function)


def read_defaults(path, tree):
    if path in {PLATFORM, BUDGET}:
        for type_name, node, values in platform_defaults(tree):
            group, fields = PLATFORM_FIELDS[type_name]
            for field in fields:
                if values.get(field) in BOOL:
                    yield Read(
                        f"PlatformSettings.{group}.{field}",
                        Site(path, type_name),
                        node.start_point.row + 1,
                        "platform-default",
                        "bool",
                        BOOL[values[field]],
                    )
    if path == REPLICA:
        # Follow the registered descriptor through the missing-input branch
        # to the pure parser used by the production replica configuration.
        production = {
            compact(node.child_by_field_name("name")): node
            for node in descendants(tree)
            if node.type == "function_item"
            and node.parent.parent is not None
            and node.parent.parent.type == "impl_item"
            and node.parent.parent.child_by_field_name("type").text == b"Config"
        }
        caller = production.get("from_env")
        parser = production.get("parse")
        if caller is None or parser is None:
            return
        if not any(
            node.type == "match_expression"
            and absent_value(node) == "Self::parse(None)"
            for node in descendants(caller)
        ):
            return
        if "parsed_bool(&registry::CMAEG_REPLICAS_ENABLED," not in compact(caller):
            return
        body = parser.child_by_field_name("body").named_children
        if len(body) != 1:
            return
        expression = body[0]
        if (
            expression.type == "expression_statement"
            and len(expression.named_children) == 1
        ):
            expression = expression.named_children[0]
        if expression.type != "match_expression":
            return
        match = re.fullmatch(
            r"Ok\(Self\{enabled:(true|false),?\}\)", absent_value(expression) or ""
        )
        if match:
            yield Read(
                "CMAEG_REPLICAS_ENABLED",
                Site(path, "parse"),
                parser.start_point.row + 1,
                "replica-parser",
                "bool",
                BOOL[match[1]],
            )
