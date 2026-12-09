"""Close the source dependencies of computed configuration keys."""

from collections import deque

from ci_tracks.syntax import descendants
from effective_config_scope import attribute_items

from .callback_flow import ENVIRONMENT, PATHS, arguments, path_parts, rhs_block
from .key_receivers import KeyReceivers, binding_declarations, call_parts
from .key_types import PROVEN_ITERABLES
from .source_index import ancestry, text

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
        self.receivers = KeyReceivers(index)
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
                elif node.type == "for_expression":
                    self.guard_iteration(item, node)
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
        binding = let_binding(node)
        value = binding.child_by_field_name("value") if binding is not None else None
        for scope in ancestry(node.parent):
            if binding is not None and scope == binding.parent:
                break
            if (
                scope.type == "for_expression"
                and scope.child_by_field_name("body").start_byte <= node.start_byte
                and names_binding(scope.child_by_field_name("pattern"), text(node))
            ):
                self.guard_iteration(item, scope)
                self.add(item, scope.child_by_field_name("value"))
                return
        if value is not None:
            self.add(item, value)
            return
        for parent in ancestry(node.parent):
            if parent.type in {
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

    def guard_iteration(self, item, node):
        value = node.child_by_field_name("value")
        if not self.proven_iteration(item, value, frozenset()):
            self.analysis.reject(item, node, "unproven iteration in switch key source")

    def proven_iteration(self, item, value, seen):
        identity = item.identity, value
        if identity in seen:
            return False
        seen = seen | {identity}
        receiver = self.receivers.infer(item.identity.path, value)
        if receiver is not None and receiver.name in PROVEN_ITERABLES:
            return True

        if value.type == "identifier":
            for declaration, initializer in binding_declarations(value):
                pattern = declaration.child_by_field_name("pattern") or declaration
                if not names_binding(pattern, text(value)):
                    continue
                if declaration.type == "let_declaration" and initializer is not None:
                    return self.proven_iteration(item, initializer, seen)
                if declaration.type == "parameter":
                    return self.proven_iteration_parameter(item, declaration, seen)
                return False
        if value.type == "call_expression":
            return self.proven_iteration_factory(item, value, seen)
        return False

    def proven_iteration_parameter(self, item, declaration, seen):
        parameters = declaration.parent
        function = parameters.parent
        owner = item_for(self.index, item.identity, function)
        if (
            owner is None
            or declaration.child_by_field_name("pattern").type != "identifier"
        ):
            return False
        position = arguments(parameters).index(declaration)
        references = self.analysis.references.entries(owner.identity.qualified)
        if not references:
            return False
        for path, reference in references:
            call = reference.parent
            if (
                call.type != "call_expression"
                or call.child_by_field_name("function") != reference
                or self.index.qualify(path, reference, path_parts(reference))
                != {owner.identity.qualified}
            ):
                return False
            values = arguments(call.child_by_field_name("arguments"))
            callers = self.index.owner(path, call)
            if position >= len(values) or len(callers) != 1:
                return False
            caller = callers[0]
            source = values[position]
            if not self.proven_iteration(caller, source, seen):
                return False
            self.analysis.guard(caller)
            self.add(caller, source)
        return True

    def proven_iteration_factory(self, item, value, seen):
        function = value.child_by_field_name("function")
        if function.type not in PATHS or let_binding(function) is not None:
            return False
        paths = self.index.qualify(item.identity.path, function, path_parts(function))
        if len(paths) != 1:
            return False
        definitions = self.index.items.get(next(iter(paths)), ())
        if len(definitions) != 1 or definitions[0].node.type != "function_item":
            return False
        target = definitions[0]
        body = target.node.child_by_field_name("body")
        if body is None:
            return False
        expressions = arguments(body)
        # A single tail expression accounts for the factory's normal return.
        if (
            len(expressions) != 1
            or not rhs_block(body, expressions[0])
            or any(node.type == "return_expression" for node in descendants(body))
            or not self.proven_iteration(target, expressions[0], seen)
        ):
            return False
        self.guard_definitions(definitions)
        return True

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
        callee, generics = call_parts(call)
        if callee.type == "field_expression":
            _, _, standard, definitions = self.receivers.method(
                item.identity.path, callee, generics
            )
            if definitions:
                self.guard_definitions(definitions)
            elif standard is None:
                self.analysis.reject(
                    item, call, "unresolved method in switch key source"
                )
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
        self.guard_definitions(definitions)

    def guard_definitions(self, definitions):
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
