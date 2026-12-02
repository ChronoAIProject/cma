"""Close the source dependencies of computed configuration keys."""

from collections import deque

from ci_tracks.syntax import descendants
from effective_config_scope import attribute_items

from .callback_flow import ENVIRONMENT, PATHS, arguments, path_parts
from .source_index import ancestry, text

# These standard operations transform their syntactic operands. Local methods
# that could have the same spelling are still accounted for when resolved.
STANDARD_METHODS = {
    "as_deref",
    "as_str",
    "clone",
    "collect",
    "concat",
    "contains",
    "filter",
    "filter_map",
    "get",
    "insert",
    "into_iter",
    "into_values",
    "is_empty",
    "is_none",
    "is_some",
    "iter",
    "map",
    "ok",
    "ok_or_else",
    "parse",
    "remove",
    "byte_offset",
    "find",
    "flatten",
    "into_string",
    "len",
    "map_err",
    "map_or",
    "next",
    "or_else",
    "split_once",
    "starts_with",
    "strip_prefix",
    "to_owned",
    "to_string",
    "trim",
    "trim_start",
    "unwrap_or_default",
}
STANDARD_FUNCTIONS = {
    "Err",
    "Ok",
    "Some",
    "serde_json::Deserializer::from_str",
    "serde_json::from_str",
}
STANDARD_MACROS = {"format", "matches"}
STD_CONSTRUCTORS = {("std", "collections", "BTreeMap", "new")}


def names_binding(pattern, name):
    return pattern is not None and any(
        node.type in {"identifier", "shorthand_field_identifier"} and text(node) == name
        for node in descendants(pattern)
    )


def let_binding(node):
    if node.type != "identifier":
        return None
    for scope in ancestry(node.parent):
        if scope.type != "block":
            continue
        for statement in reversed(arguments(scope)):
            if (
                statement.start_byte >= node.start_byte
                or statement.type != "let_declaration"
            ):
                continue
            if names_binding(statement.child_by_field_name("pattern"), text(node)):
                return statement
    return None


def let_value(node):
    binding = let_binding(node)
    return binding.child_by_field_name("value") if binding is not None else None


def receiver_type(receiver):
    binding = let_binding(receiver)
    if binding is None:
        return None
    annotation = binding.child_by_field_name("type")
    while annotation is not None and annotation.type in {
        "reference_type",
        "generic_type",
    }:
        annotation = annotation.child_by_field_name("type")
    if annotation is not None and annotation.type in {
        "type_identifier",
        "scoped_type_identifier",
    }:
        return annotation
    value = binding.child_by_field_name("value")
    if value is None:
        return None
    if value.type == "struct_expression":
        return value.child_by_field_name("name")
    if value.type in {"identifier", "scoped_identifier"}:
        return value
    return None


def item_for(index, identity, node):
    for item in index.owner(identity.path, node):
        if item.identity == identity:
            return item
    return None


def lookup_parameter(node):
    if node.type != "identifier":
        return False
    for owner in ancestry(node.parent):
        if owner.type != "function_item":
            continue
        for parameter in arguments(owner.child_by_field_name("parameters")):
            if names_binding(parameter.child_by_field_name("pattern"), text(node)):
                annotation = parameter.child_by_field_name("type")
                return annotation is not None and any(
                    child.type == "function_type"
                    and "str" in text(child.child_by_field_name("parameters"))
                    and "Option<" in text(child.child_by_field_name("return_type"))
                    for child in descendants(annotation)
                )
        break
    return False


class KeyInputs:
    def __init__(self, index, analysis):
        self.index = index
        self.analysis = analysis
        self.pending = deque()
        self.visited = set()
        self.callback_calls = {node for _, node in analysis.invocations}

    def add(self, item, expression, *, producer=False):
        if expression is not None:
            self.pending.append((item, expression, producer))

    def scan(self):
        while self.pending:
            item, expression, producer = self.pending.popleft()
            identity = item.identity, expression, producer
            if identity in self.visited:
                continue
            self.visited.add(identity)
            for node in descendants(expression):
                if node.type == "call_expression":
                    self.call(item, node)
                elif node.type == "identifier" and not producer:
                    self.origin(item, node)
                elif node.type == "macro_invocation":
                    name = text(node.child_by_field_name("macro"))
                    if name not in STANDARD_MACROS:
                        self.analysis.reject(
                            item, node, "unresolved macro in switch key source"
                        )

    def origin(self, item, node):
        parent = node.parent
        if parent.type in {"scoped_identifier", "use_declaration"}:
            return
        if (
            parent.type == "field_expression"
            and parent != parent.parent.child_by_field_name("function")
        ):
            return
        value = let_value(node)
        if value is not None:
            self.add(item, value)
            return
        for parent in ancestry(node.parent):
            if parent.type in {
                "for_expression",
                "match_arm",
                "let_condition",
            } and names_binding(parent.child_by_field_name("pattern"), text(node)):
                value = parent.child_by_field_name("value")
                if parent.type == "match_arm":
                    value = next(
                        (
                            part.child_by_field_name("value")
                            for part in ancestry(parent.parent)
                            if part.type == "match_expression"
                        ),
                        None,
                    )
                self.add(item, value)
                return
            if parent.type in {"closure_expression", "function_item"}:
                parameters = arguments(parent.child_by_field_name("parameters"))
                for position, parameter in enumerate(parameters):
                    pattern = parameter.child_by_field_name("pattern") or parameter
                    if names_binding(pattern, text(node)):
                        self.arguments_for(item, parent, position)
                        return

    def arguments_for(self, item, function, position):
        if function.type == "closure_expression":
            parent = function.parent
            if parent.type == "arguments":
                caller = parent.parent.child_by_field_name("function")
                if caller is not None and caller.type == "field_expression":
                    self.add(item, caller.child_by_field_name("value"))
            # Callback parameters on returned closures have already been
            # connected to their invocations by the callback graph.
            return
        owner = item_for(self.index, item.identity, function)
        if owner is None:
            return
        for path, reference in self.analysis.references.entries(
            owner.identity.qualified
        ):
            call = reference.parent
            if (
                call.type != "call_expression"
                or call.child_by_field_name("function") != reference
            ):
                continue
            values = arguments(call.child_by_field_name("arguments"))
            if position < len(values):
                for caller in self.index.owner(path, call):
                    self.analysis.guard(caller)
                    self.add(caller, values[position])

    def derived_default(self, item, callee):
        parts = path_parts(callee)
        if len(parts) < 2 or parts[-1] != "default":
            return False
        owners = self.index.qualify(item.identity.path, callee, parts[:-1])
        if not owners:
            return False
        candidates = [
            part for owner in owners for part in self.index.items.get(owner, ())
        ]
        if not candidates or any(
            target.node.type != "struct_item"
            or not any(
                "Default" in attr.text.decode() and "derive" in attr.text.decode()
                for attr in attribute_items(target.node)
            )
            for target in candidates
        ):
            return False
        for target in candidates:
            self.analysis.guard(target)
        return True

    def call(self, item, call):
        if call in self.callback_calls:
            return
        function = call.child_by_field_name("function")
        callee = function
        if function.type == "generic_function":
            callee = function.child_by_field_name("function")
        if callee.type == "field_expression":
            method = text(callee.child_by_field_name("field"))
            receiver = callee.child_by_field_name("value")
            if text(receiver) == "self":
                paths = self.index.qualify(item.identity.path, callee, ("Self", method))
            elif (annotation := receiver_type(receiver)) is not None:
                parts = path_parts(annotation)
                paths = self.index.qualify(item.identity.path, callee, (*parts, method))
            else:
                paths = set()
            if method in STANDARD_METHODS and all(
                path[0] in {"std", "core"} for path in paths
            ):
                return
        elif callee.type in PATHS:
            paths = self.index.qualify(
                item.identity.path, function, path_parts(function)
            )
            if paths and paths <= ENVIRONMENT | STD_CONSTRUCTORS:
                return
            if not paths and self.derived_default(item, callee):
                return
            if not paths:
                if text(callee) in STANDARD_FUNCTIONS or lookup_parameter(callee):
                    return
                local = let_value(callee)
                if local is not None and local.type == "closure_expression":
                    self.add(item, local.child_by_field_name("body"), producer=True)
                    return
        else:
            paths = set()

        definitions = [
            target for path in paths for target in self.index.items.get(path, ())
        ]
        if (
            not paths
            or {target.identity.qualified for target in definitions} != paths
            or any(target.node.type != "function_item" for target in definitions)
        ):
            self.analysis.reject(item, call, "unresolved function in switch key source")
            return
        for target in definitions:
            self.analysis.guard(target)
            self.add(target, target.node.child_by_field_name("body"), producer=True)


def guard_key_inputs(index, analysis, boundary_calls):
    inputs = KeyInputs(index, analysis)
    calls = list(boundary_calls)
    for identity, call in analysis.invocations:
        item = item_for(index, identity, call)
        if item is not None:
            calls.append((item, call))
    for item, call in calls:
        values = arguments(call.child_by_field_name("arguments"))
        # Known callback calls use one key parameter. Enumeration has none.
        # The registered flag adapter takes the lookup as its first argument.
        function = call.child_by_field_name("function")
        if len(values) == 1 and (
            call in inputs.callback_calls or text(function) != "flag"
        ):
            inputs.add(item, values[0])
        elif len(values) == 2 and text(function).endswith("flag"):
            inputs.add(item, values[1])
    inputs.scan()
