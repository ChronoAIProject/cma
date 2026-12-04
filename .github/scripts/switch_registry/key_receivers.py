"""Resolve method receivers in key expressions without assuming a method's owner."""

from ci_tracks.syntax import descendants

from .callback_flow import PATHS, arguments, path_parts, rhs_block
from .key_methods import MethodIndex
from .key_types import (
    INTEGER,
    JSON_DESERIALIZER,
    OS_STRING,
    PRELUDE,
    STANDARD_PATHS,
    STR,
    STRING,
    UNKNOWN,
    RustType,
    closure_input,
    generic_types,
    option,
    result,
    sequence_element,
    standard_iterator,
    standard_result,
)
from .source_index import ancestry, text


def pattern_binding(pattern, name, value):
    """Project the type of one binding from a supported Rust pattern."""
    if pattern.type == "identifier" and text(pattern) == name:
        return True, value
    if pattern.type == "match_pattern" and len(pattern.named_children) == 1:
        return pattern_binding(pattern.named_children[0], name, value)
    if pattern.type == "tuple_struct_pattern":
        constructor = text(pattern.child_by_field_name("type"))
        children = arguments(pattern)[1:]
        if len(children) == 1 and constructor in {"Some", "Ok", "Err"}:
            family = "Option" if constructor == "Some" else "Result"
            inner = (
                value.parameter(int(constructor == "Err"))
                if value and value.name == family
                else None
            )
            return pattern_binding(children[0], name, inner)
    if pattern.type == "tuple_pattern":
        for index, child in enumerate(children_with_wildcards(pattern)):
            inner = value.parameter(index) if value and value.name == "tuple" else None
            found, annotation = pattern_binding(child, name, inner)
            if found:
                return True, annotation
    return False, None


def children_with_wildcards(node):
    return [child for child in node.children if child.is_named or child.type == "_"]


def call_parts(call):
    function = call.child_by_field_name("function")
    if function.type == "generic_function":
        return function.child_by_field_name("function"), generic_types(function)
    return function, []


def binding_declarations(node):
    """Yield visible binding patterns and their value sources, innermost first."""
    for scope in ancestry(node.parent):
        kind = scope.type
        if kind == "block":
            for declaration in reversed(arguments(scope)):
                if (
                    declaration.end_byte <= node.start_byte
                    and declaration.type == "let_declaration"
                ):
                    alternative = declaration.child_by_field_name("alternative")
                    if alternative is None or alternative not in ancestry(node):
                        yield declaration, declaration.child_by_field_name("value")
        elif kind in {"for_expression", "match_arm"}:
            source = scope.child_by_field_name("value")
            if kind == "match_arm":
                source = scope.parent.parent.child_by_field_name("value")
            if (
                kind == "match_arm"
                or node.start_byte >= scope.child_by_field_name("body").start_byte
            ):
                yield scope, source
        elif kind in {"while_expression", "if_expression"}:
            condition = scope.child_by_field_name("condition")
            body = scope.child_by_field_name("body") or scope.child_by_field_name(
                "consequence"
            )
            if condition.type == "let_condition" and body in ancestry(node):
                yield condition, condition.child_by_field_name("value")
        elif kind in {"closure_expression", "function_item"}:
            for parameter in arguments(scope.child_by_field_name("parameters")):
                yield parameter, None
            if kind == "function_item":
                return


class KeyReceivers:
    def __init__(self, index):
        self.index = index
        self.types = {}
        self.methods = MethodIndex(index, self.annotation)
        self.annotations = {}

    def annotation(self, path, node):
        if node is None:
            return None
        key = path, node
        if key not in self.annotations:
            # Recursive aliases cannot establish a receiver type.
            self.annotations[key] = None
            self.annotations[key] = self.read_annotation(path, node)
        return self.annotations[key]

    def read_annotation(self, path, node):
        kind = node.type
        if kind in {"reference_type", "abstract_type"}:
            inner = node.child_by_field_name(
                "type" if kind == "reference_type" else "trait"
            )
            return self.annotation(path, inner)
        if kind == "function_type":
            if text(node.child_by_field_name("trait")) in {"Fn", "FnMut", "FnOnce"}:
                return RustType(
                    "callable",
                    (self.annotation(path, node.child_by_field_name("return_type")),),
                )
            return None
        if kind == "array_type":
            return RustType(
                "array", (self.annotation(path, node.child_by_field_name("element")),)
            )
        if kind == "tuple_type":
            return RustType(
                "tuple",
                tuple(self.annotation(path, child) for child in arguments(node)),
            )
        if kind == "primitive_type":
            spelling = text(node)
            if spelling == "str":
                return STR
            if spelling in {
                "i8",
                "i16",
                "i32",
                "i64",
                "i128",
                "isize",
                "u8",
                "u16",
                "u32",
                "u64",
                "u128",
                "usize",
            }:
                return INTEGER
            return None
        parameters = ()
        if kind == "generic_type":
            values = arguments(node.child_by_field_name("type_arguments"))
            parameters = tuple(
                self.annotation(
                    path,
                    child.child_by_field_name("type")
                    if child.type == "type_binding"
                    else child,
                )
                for child in values
                if child.type != "lifetime"
            )
            node = node.child_by_field_name("type")
        if node.type not in {"type_identifier", "scoped_type_identifier", *PATHS}:
            return None
        parts = path_parts(node)
        if generic_parameter(node, parts):
            return None
        paths = self.index.qualify(path, node, parts)
        if len(paths) == 1:
            qualified = next(iter(paths))
            if qualified in STANDARD_PATHS:
                return RustType(STANDARD_PATHS[qualified], parameters)
            items = self.index.items.get(qualified, ())
            if len(items) == 1:
                item = items[0]
                if item.node.type in {"struct_item", "enum_item"} and not parameters:
                    return RustType(qualified)
                if item.node.type == "type_item" and not parameters:
                    return self.annotation(
                        item.identity.path, item.node.child_by_field_name("type")
                    )
            return None
        if (
            not paths
            and len(parts) == 1
            and parts[0] in PRELUDE | {"IntoIterator"}
            and not self.unresolved_import(path, node, parts[0])
        ):
            return RustType(parts[0], parameters)
        return None

    def unresolved_import(self, path, node, name):
        # SourceIndex resolves workspace crates plus std/core. An explicit
        # import it could not resolve must take precedence over the prelude.
        scopes = [self.index.local_imports.get(scope, ()) for scope in ancestry(node)]
        scopes.extend(
            self.index.module_imports.get(module, ())
            for module in self.index.modules(path, node)
        )
        return any(alias == name for imports in scopes for alias, _, _ in imports)

    def infer(self, path, node):
        if node is None:
            return None
        key = path, node
        if key not in self.types:
            self.types[key] = None
            self.types[key] = self.expression(path, node)
        return self.types[key]

    def expression(self, path, node):
        kind = node.type
        if kind in {"string_literal", "raw_string_literal"}:
            return STR
        if kind == "integer_literal":
            return INTEGER
        if kind in {"reference_expression", "parenthesized_expression"}:
            return self.infer(
                path, node.child_by_field_name("value") or arguments(node)[0]
            )
        if kind == "try_expression":
            wrapped = self.infer(path, arguments(node)[0])
            return (
                wrapped.parameter()
                if wrapped and wrapped.name in {"Option", "Result"}
                else None
            )
        if kind == "tuple_expression":
            return RustType(
                "tuple", tuple(self.infer(path, child) for child in arguments(node))
            )
        if kind == "array_expression":
            elements = {self.infer(path, child) for child in arguments(node)}
            return (
                RustType("array", (next(iter(elements)),))
                if len(elements) == 1
                else RustType("array")
            )
        if kind in {"block", "else_clause"}:
            tail = arguments(node)[-1:]
            if tail and (kind == "else_clause" or rhs_block(node, tail[0])):
                return self.infer(path, tail[0])
            return None
        if kind == "if_expression":
            yes = self.infer(path, node.child_by_field_name("consequence"))
            no = self.infer(path, node.child_by_field_name("alternative"))
            return common_type(yes, no)
        if kind == "struct_expression":
            return self.annotation(path, node.child_by_field_name("name"))
        if kind == "call_expression":
            return self.call_result(path, node)
        if kind == "field_expression":
            return self.field_type(path, node)
        if kind == "self":
            owners = self.index.qualify(path, node, ("Self",))
            return RustType(next(iter(owners))) if len(owners) == 1 else None
        if kind in PATHS:
            return self.value_type(path, node)
        return None

    def field_type(self, path, node):
        receiver = self.infer(path, node.child_by_field_name("value"))
        if receiver is None or not isinstance(receiver.name, tuple):
            return None
        field = text(node.child_by_field_name("field"))
        items = self.index.items[receiver.name]
        if len(items) != 1 or items[0].node.type != "struct_item":
            return None
        item = items[0]
        body = item.node.child_by_field_name("body")
        if body is not None:
            for declaration in arguments(body):
                if text(declaration.child_by_field_name("name")) == field:
                    return self.annotation(
                        item.identity.path, declaration.child_by_field_name("type")
                    )
        return None

    def value_type(self, path, node):
        if node.type == "identifier":
            has_binding, value = self.local_type(path, node)
            if has_binding:
                return value
        paths = self.index.qualify(path, node, path_parts(node))
        if len(paths) == 1:
            items = self.index.items.get(next(iter(paths)), ())
            if len(items) == 1:
                item = items[0]
                if item.node.type in {"const_item", "static_item"}:
                    return self.annotation(
                        item.identity.path, item.node.child_by_field_name("type")
                    )
                if item.node.type == "struct_item":
                    return RustType(item.identity.qualified)
        if (
            not paths
            and text(node) == "None"
            and not self.unresolved_import(path, node, "None")
        ):
            return option(None)
        return None

    def local_type(self, path, node):
        name = text(node)
        for declaration, value in binding_declarations(node):
            pattern = declaration.child_by_field_name("pattern") or declaration
            found, _ = pattern_binding(pattern, name, None)
            if not found:
                if any(
                    part.type in {"identifier", "shorthand_field_identifier"}
                    and text(part) == name
                    for part in descendants(pattern)
                ):
                    return True, None
                continue
            annotation = declaration.child_by_field_name("type")
            if annotation is not None:
                inferred = self.annotation(path, annotation)
                if (
                    inferred
                    and inferred.name == "BTreeMap"
                    and None in inferred.parameters
                ):
                    collected = self.infer(path, value)
                    element = (
                        collected.parameter()
                        if collected and collected.name == "collect_result"
                        else None
                    )
                    if element and element.name == "tuple":
                        inferred = RustType(
                            "BTreeMap",
                            tuple(
                                part or element.parameter(position)
                                for position, part in enumerate(inferred.parameters)
                            ),
                        )
            elif value is not None:
                inferred = self.infer(path, value)
                if declaration.type == "for_expression":
                    # The associated type describes the loop binding. It
                    # does not prove the implementation of iteration.
                    inferred = (
                        inferred.parameter()
                        if inferred and inferred.name == "IntoIterator"
                        else sequence_element(inferred)
                    )
            else:
                inferred = self.closure_parameter(path, declaration)
            return pattern_binding(pattern, name, inferred)
        return False, None

    def closure_parameter(self, path, parameter):
        if parameter.parent.type != "closure_parameters":
            return None
        closure = parameter.parent.parent
        parent = closure.parent
        if parent.type != "arguments" or parent.parent.type != "call_expression":
            return None
        callee, generics = call_parts(parent.parent)
        if callee.type != "field_expression":
            return None
        receiver, method, standard, definitions = self.method(path, callee, generics)
        return (
            closure_input(receiver, method)
            if standard is not None and not definitions
            else None
        )

    def call_result(self, path, call):
        callee, generics = call_parts(call)
        if callee.type == "field_expression":
            receiver, method, standard, definitions = self.method(
                path, callee, generics
            )
            if definitions:
                return self.return_type(definitions)
            if standard is None:
                return None
            values = arguments(call.child_by_field_name("arguments"))
            closure = values[-1] if values else None
            if (
                closure
                and closure.type == "closure_expression"
                and method in {"map", "map_or", "map_err", "filter_map"}
            ):
                output = self.infer(path, closure.child_by_field_name("body"))
                return standard_result(receiver, method, output=output)
            return standard
        if callee.type not in PATHS:
            return None
        if callee.type == "identifier":
            bound, value = self.local_type(path, callee)
            if bound:
                return value.parameter() if value and value.name == "callable" else None
        parts = path_parts(callee)
        paths = self.index.qualify(path, callee, parts)
        if len(paths) == 1:
            target = next(iter(paths))
            if target == ("std", "env", "var"):
                return result(STRING)
            if target == ("std", "env", "vars_os"):
                return standard_iterator(RustType("tuple", (OS_STRING, OS_STRING)))
            if target == ("std", "collections", "BTreeMap", "new"):
                return RustType("BTreeMap")
            return self.return_type(self.index.items.get(target, ()))
        if paths or self.unresolved_import(path, callee, parts[0]):
            return None
        if parts == ("serde_json", "from_str"):
            return result(UNKNOWN)
        if parts == ("serde_json", "Deserializer", "from_str"):
            return JSON_DESERIALIZER
        if parts in {("Some",), ("Ok",), ("Err",)}:
            values = arguments(call.child_by_field_name("arguments"))
            inner = self.infer(path, values[0]) if len(values) == 1 else None
            return {
                "Some": option,
                "Ok": result,
                "Err": lambda value: result(None, value),
            }[parts[0]](inner)
        return None

    def return_type(self, definitions):
        if len(definitions) != 1 or definitions[0].node.type != "function_item":
            return None
        target = definitions[0]
        return self.annotation(
            target.identity.path, target.node.child_by_field_name("return_type")
        )

    def method(self, path, callee, generics):
        method = text(callee.child_by_field_name("field"))
        receiver = self.infer(path, callee.child_by_field_name("value"))
        generic = self.annotation(path, generics[0]) if generics else None
        if receiver is not None:
            resolved, definitions = self.methods.resolve(path, callee, receiver, method)
            if resolved:
                standard = standard_result(receiver, method, generic=generic)
                return receiver, method, standard, definitions
        return receiver, method, None, ()


def generic_parameter(node, parts):
    if len(parts) != 1:
        return False
    for owner in ancestry(node.parent):
        parameters = owner.child_by_field_name("type_parameters")
        if parameters is not None and any(
            text(parameter.child_by_field_name("name")) == parts[0]
            for parameter in arguments(parameters)
        ):
            return True
    return False


def common_type(left, right):
    if left is None or right is None or left.name != right.name:
        return None
    if left == right:
        return left
    if len(left.parameters) != len(right.parameters):
        return RustType(left.name)
    return RustType(
        left.name,
        tuple(
            common_type(a, b) if a is not None and b is not None else a or b
            for a, b in zip(left.parameters, right.parameters, strict=True)
        ),
    )
