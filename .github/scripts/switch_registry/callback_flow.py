"""Follow Rust environment callbacks through local values and package boundaries."""

from collections import defaultdict, deque
from dataclasses import dataclass

from ci_tracks.syntax import descendants
from effective_config_reads import ENV_READS, compact

from .source_index import COMMENTS, ancestry, semantic_item, text

ENVIRONMENT = {("std", "env", name) for name in ENV_READS}
TRANSPARENT = {
    "reference_expression",
    "parenthesized_expression",
    "try_expression",
    "unsafe_block",
    "return_expression",
}
PATHS = {"identifier", "scoped_identifier", "generic_function"}
TRANSPORT = ("cma_effective_config", "lookup", "RegisteredLookup", "new")
TRANSPORT_METHODS = {"read", "dynamic_secret"}


@dataclass(frozen=True, order=True)
class Slot:
    owner: object
    position: str


@dataclass(frozen=True)
class Flow:
    source: Slot
    target: Slot
    operation: str


def arguments(node):
    return [child for child in node.named_children if child.type not in COMMENTS]


def path_parts(node):
    if node.parent is not None and node.parent.type in {
        "token_tree",
        "token_tree_pattern",
    }:
        # Macro paths are token sequences rather than scoped identifiers.
        parts = [text(node)]
        cursor = node.prev_sibling
        while cursor is not None and cursor.type == "::":
            cursor = cursor.prev_sibling
            if cursor is None or cursor.type not in {
                "identifier",
                "type_identifier",
                "crate",
                "self",
                "super",
            }:
                break
            parts.append(text(cursor))
            cursor = cursor.prev_sibling
        return tuple(reversed(parts))
    if node.type == "generic_function":
        node = node.child_by_field_name("function")
    return tuple(compact(node).removeprefix("::").split("::"))


def root_expression(node):
    parent = node.parent
    if parent is not None and parent.type == "scoped_identifier":
        if parent.child_by_field_name("name") != node:
            return None
        node, parent = parent, parent.parent
    if parent is not None and parent.type == "generic_function":
        if parent.child_by_field_name("function") != node:
            return None
        node = parent
    return node


def rhs_block(node, child):
    return arguments(node)[-1:] == [child] and child.type not in {
        "expression_statement",
        "let_declaration",
    }


def local_use(node):
    parent = node.parent
    return (
        parent is not None
        and node != parent.child_by_field_name("pattern")
        and not (
            parent.type in {"function_item", "const_item", "static_item", "mod_item"}
            and node == parent.child_by_field_name("name")
        )
        and not any(
            ancestor.type in {"use_declaration", "type_arguments"}
            for ancestor in ancestry(parent)
            if ancestor.type != "function_item"
        )
    )


class References:
    def __init__(self, index):
        self.index = index
        self.aliases = defaultdict(set)
        for imports in (*index.module_imports.values(), *index.local_imports.values()):
            for alias, target, _ in imports:
                if target and alias not in {"*", target[-1]}:
                    self.aliases[target[-1]].add(alias)
        self.cache = {}
        self.scopes = {}

    def packages(self, target):
        if target in {"std", "core"}:
            return None
        if target not in self.scopes:
            reachable = {target}
            while True:
                parents = {
                    package
                    for package, bindings in self.index.bindings.items()
                    if any(reachable & values for values in bindings.values())
                }
                if parents <= reachable:
                    break
                reachable.update(parents)
            self.scopes[target] = reachable
        return self.scopes[target]

    def entries(self, qualified):
        if qualified not in self.cache:
            names = {qualified[-1]}
            pending = list(names)
            while pending:
                new = self.aliases[pending.pop()] - names
                names.update(new)
                pending.extend(new)
            seen = {}
            packages = self.packages(qualified[0])
            for name in names:
                for path, terminal in self.index.identifiers[name]:
                    if packages is not None and not any(
                        location[0] in packages
                        for location in self.index.locations[path]
                    ):
                        continue
                    node = root_expression(terminal)
                    if (
                        node is None
                        or node.type not in PATHS
                        or not local_use(terminal)
                    ):
                        continue
                    if qualified in self.index.qualify(path, node, path_parts(node)):
                        seen[(path, node)] = None
            self.cache[qualified] = tuple(
                sorted(seen, key=lambda pair: (pair[0], pair[1].start_byte))
            )
        return self.cache[qualified]


class Analysis:
    def __init__(self, index, references):
        self.index = index
        self.references = references
        self.pending = deque()
        self.visited = set()
        self.items = {}
        self.edges = set()
        self.errors = set()
        self.invocations = set()

    def guard(self, item):
        self.items[item.identity] = semantic_item(item.node)

    def record(self, item, node, source, position, operation):
        target = Slot(item.identity, position)
        self.guard(item)
        self.edges.add(Flow(source, target, operation))
        self.pending.append((item, node, target))
        return target

    def reject(self, item, node, why):
        self.errors.add((item.identity.path, node.start_point.row + 1, why))

    def function_references(self, item, source, *, returned=False):
        for path, node in self.references.entries(item.identity.qualified):
            owners = self.index.owner(path, node)
            if not owners:
                self.errors.add(
                    (
                        path,
                        node.start_point.row + 1,
                        "callback reference has no source item",
                    )
                )
            for owner in owners:
                parent = node.parent
                direct = (
                    parent.type == "call_expression"
                    and parent.child_by_field_name("function") == node
                )
                if returned and direct:
                    self.record(owner, parent, source, "result", "return")
                elif not returned:
                    if direct:
                        self.guard(owner)
                        self.edges.add(
                            Flow(source, Slot(owner.identity, "call"), "invoke")
                        )
                    else:
                        self.record(owner, node, source, "reference", "forward")
                else:
                    self.reject(
                        owner, node, "returned callback function used indirectly"
                    )

    def bind(self, item, scope, name, source):
        # Visit all matching names inside the lexical block so captures, local
        # aliases and assignments cannot disappear through shadowing.
        for node in descendants(scope):
            if (
                node.type == "identifier"
                and text(node) == name
                and node.parent.type != "scoped_identifier"
                and local_use(node)
            ):
                self.record(item, node, source, f"binding:{name}", "alias")
                for parent in ancestry(node.parent):
                    if parent == scope:
                        break
                    if parent.type == "closure_expression":
                        params = parent.child_by_field_name("parameters")
                        if not any(
                            text(param.child_by_field_name("pattern") or param) == name
                            for param in arguments(params)
                        ):
                            self.record(item, parent, source, "capture", "capture")
            elif node.type == "shorthand_field_identifier" and text(node) == name:
                self.reject(item, node, "callback stored in a field")

    def local_value(self, function):
        if function.type != "identifier":
            return None
        for scope in ancestry(function):
            if scope.type != "block":
                continue
            for declaration in reversed(arguments(scope)):
                if declaration.start_byte >= function.start_byte:
                    continue
                if declaration.type != "let_declaration":
                    continue
                if text(declaration.child_by_field_name("pattern")) != text(function):
                    continue
                return declaration.child_by_field_name("value")
        return None

    def consumes_array_map(self, call, function):
        # The closure remains within the immediate iteration over a local
        # literal array. A method named map on another receiver proves nothing.
        if (
            function.type != "field_expression"
            or text(function.child_by_field_name("field")) != "map"
        ):
            return False
        iterator = function.child_by_field_name("value")
        if iterator.type != "call_expression":
            return False
        method = iterator.child_by_field_name("function")
        if (
            method.type != "field_expression"
            or text(method.child_by_field_name("field")) != "iter"
        ):
            return False
        value = self.local_value(method.child_by_field_name("value"))
        if value is None or value.type != "array_expression":
            return False
        parent = call.parent
        if (
            parent.type != "field_expression"
            or text(parent.child_by_field_name("field")) != "collect"
        ):
            return False
        invocation = parent.parent
        if invocation.type == "generic_function":
            parent, invocation = invocation, invocation.parent
        return (
            invocation.type == "call_expression"
            and invocation.child_by_field_name("function") == parent
        )

    def forward(self, item, node, source):
        call = node.parent.parent
        function = call.child_by_field_name("function")
        position = arguments(node.parent).index(node)
        if function is None:
            self.reject(item, node, "unsupported callback argument")
            return
        if node.type == "closure_expression" and self.consumes_array_map(
            call, function
        ):
            self.edges.add(Flow(source, Slot(item.identity, "array_map"), "invoke"))
            return
        closure = self.local_value(function)
        if closure is not None and closure.type == "closure_expression":
            parameters = arguments(closure.child_by_field_name("parameters"))
            if position >= len(parameters):
                self.reject(item, node, "callback closure argument is unavailable")
                return
            parameter = parameters[position]
            binding = parameter.child_by_field_name("pattern") or parameter
            if binding.type != "identifier":
                self.reject(
                    item, node, "callback passed to an unmodeled closure parameter"
                )
            else:
                slot = Slot(item.identity, f"closure:{text(function)}:{position}")
                self.edges.add(Flow(source, slot, "forward"))
                self.bind(
                    item, closure.child_by_field_name("body"), text(binding), slot
                )
            return
        paths = self.index.qualify(item.identity.path, function, path_parts(function))
        if not paths and text(function) in {"Ok", "Some"}:
            self.record(item, call, source, "wrapped", "forward")
            return
        if paths == {TRANSPORT}:
            for target in self.index.items[TRANSPORT]:
                self.guard(target)
            self.record(item, call, source, "registered_lookup", "forward")
            return
        definitions = [
            candidate
            for path in sorted(paths)
            for candidate in self.index.items.get(path, ())
        ]
        if (
            not definitions
            or {target.identity.qualified for target in definitions} != paths
        ):
            self.reject(item, node, "callback passed to an unresolved function")
            return
        for target in definitions:
            parameters = arguments(target.node.child_by_field_name("parameters"))
            parameter = (
                parameters[position].child_by_field_name("pattern")
                if position < len(parameters)
                else None
            )
            if parameter is None or parameter.type != "identifier":
                self.reject(item, node, "callback passed to an unmodeled parameter")
                continue
            slot = Slot(target.identity, f"param:{position}")
            self.guard(target)
            self.edges.add(Flow(source, slot, "forward"))
            self.bind(
                target, target.node.child_by_field_name("body"), text(parameter), slot
            )

    def returned(self, item, node, source):
        slot = Slot(item.identity, "return")
        self.edges.add(Flow(source, slot, "return"))
        self.function_references(item, slot, returned=True)

    def follow(self, item, node, source):
        parent = node.parent
        if parent.type in TRANSPARENT:
            self.record(item, parent, source, parent.type, "alias")
        elif parent.type == "arguments":
            self.forward(item, node, source)
        elif (
            parent.type == "let_declaration"
            and parent.child_by_field_name("value") == node
        ):
            pattern = parent.child_by_field_name("pattern")
            if pattern.type != "identifier":
                self.reject(item, node, "callback binding is not a plain identifier")
            else:
                self.bind(item, parent.parent, text(pattern), source)
        elif (
            parent.type == "call_expression"
            and parent.child_by_field_name("function") == node
        ):
            self.edges.add(Flow(source, Slot(item.identity, "invoke"), "invoke"))
            self.invocations.add((item.identity, parent))
        elif (
            parent.type == "closure_expression"
            and parent.child_by_field_name("body") == node
        ):
            self.record(item, parent, source, "capture", "capture")
        elif parent.type == "block" and (
            rhs_block(parent, node) or node.type == "return_expression"
        ):
            if parent.parent == item.node:
                self.returned(item, node, source)
            else:
                self.record(item, parent, source, "block_result", "return")
        elif (
            parent.type == "field_expression"
            and parent.child_by_field_name("value") == node
        ):
            method = text(parent.child_by_field_name("field"))
            call = parent.parent
            if (
                method not in TRANSPORT_METHODS
                or call.type != "call_expression"
                or call.child_by_field_name("function") != parent
            ):
                self.reject(item, node, "callback receiver is not modeled")
            else:
                for name in self.index.items:
                    if name[:-1] == TRANSPORT[:-1] and name[-1] == method:
                        for target in self.index.items[name]:
                            self.guard(target)
                            self.edges.add(
                                Flow(
                                    source,
                                    Slot(target.identity, "descriptor"),
                                    "invoke",
                                )
                            )
        else:
            self.reject(item, node, "callback value escaped analysis")

    def finish(self):
        while self.pending:
            item, node, source = self.pending.popleft()
            state = item.identity, node
            if state in self.visited:
                continue
            if len(self.visited) >= 100_000:
                raise ValueError("Rust callback analysis exhausted its budget")
            self.visited.add(state)
            self.follow(item, node, source)
        return self
