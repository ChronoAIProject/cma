"""Prove receiver and result types for standard operations in key expressions."""

from dataclasses import dataclass

from .callback_flow import arguments


@dataclass(frozen=True)
class RustType:
    name: str | tuple[str, ...]
    parameters: tuple = ()

    def parameter(self, index=0):
        return self.parameters[index] if index < len(self.parameters) else None


STRING = RustType("String")
STR = RustType("str")
INTEGER = RustType("integer")
BOOL = RustType("bool")
UNKNOWN = RustType("opaque")
OS_STRING = RustType("OsString")
JSON_DESERIALIZER = RustType("json_deserializer")

PRELUDE = {"String", "Option", "Result"}
STANDARD_PATHS = {
    ("std", "string", "String"): "String",
    ("std", "option", "Option"): "Option",
    ("core", "option", "Option"): "Option",
    ("std", "result", "Result"): "Result",
    ("core", "result", "Result"): "Result",
    ("std", "collections", "BTreeMap"): "BTreeMap",
    ("std", "iter", "IntoIterator"): "IntoIterator",
    ("core", "iter", "IntoIterator"): "IntoIterator",
}

COLLECTIONS = {"array", "BTreeMap", "Option", "Result"}
STANDARD_ITERATOR = "standard_iterator"
PROVEN_ITERABLES = COLLECTIONS | {STANDARD_ITERATOR, "json_stream"}


def option(value):
    return RustType("Option", (value,))


def result(value, error=None):
    return RustType("Result", (value, error))


def standard_iterator(element):
    # Only expressions with known iteration dispatch can produce this type.
    return RustType(STANDARD_ITERATOR, (element,))


def sequence_element(value):
    if value is None:
        return None
    if value.name == "BTreeMap":
        return RustType("tuple", value.parameters)
    if value.name in PROVEN_ITERABLES:
        return value.parameter()
    return None


def closure_input(receiver, method):
    if receiver is None:
        return None
    if method == "map_err" and receiver.name == "Result":
        return receiver.parameter(1)
    if method in {"map", "map_or", "filter", "filter_map", "find"}:
        return sequence_element(receiver)
    return None


def standard_result(receiver, method, generic=None, output=None):
    """A missing result signals unsupported dispatch. Opaque results stop type flow."""
    if receiver is None:
        return None
    name = receiver.name
    element = receiver.parameter()
    if name in {"str", "String"}:
        if method in {"trim", "trim_start"}:
            return STR
        if method in {"get", "strip_prefix"}:
            return option(STR)
        if method == "split_once":
            return option(RustType("tuple", (STR, STR)))
        if method == "parse" and generic == INTEGER:
            return result(generic)
        if method in {"starts_with", "contains", "is_empty"}:
            return BOOL
        if method == "len":
            return INTEGER
        if method in {"to_owned", "to_string"}:
            return STRING
    if name == "integer" and method == "to_string":
        return STRING
    if name == "OsString" and method == "into_string":
        return result(STRING, OS_STRING)
    if method == "clone" and (
        name == "String" or name == "Option" and element in {STR, STRING}
    ):
        return receiver
    if name == "array":
        if method == "concat" and element in {STR, STRING}:
            return STRING
        if method in {"contains", "iter"}:
            return BOOL if method == "contains" else standard_iterator(element)
    if name == "BTreeMap":
        if method in {"insert", "get", "remove"}:
            return option(receiver.parameter(1))
        if method == "into_values":
            return standard_iterator(receiver.parameter(1))
    if name in {"Option", "Result"}:
        if method in {"is_none", "is_some"} and name == "Option":
            return BOOL
        if method == "map":
            return RustType(name, (output, *receiver.parameters[1:]))
        if name == "Option":
            if method in {"filter", "or_else"}:
                return receiver
            if method == "ok_or_else":
                return result(element)
            if method == "map_or":
                return output or UNKNOWN
        if method in {"as_deref", "unwrap_or_default"} and element in {STR, STRING}:
            if method == "unwrap_or_default":
                return element
            return RustType(name, (STR, *receiver.parameters[1:]))
        if name == "Result":
            if method == "ok":
                return option(element)
            if method == "map_err":
                return result(element, output)
    if method == "into_iter" and name in COLLECTIONS:
        return standard_iterator(sequence_element(receiver))
    if name == STANDARD_ITERATOR:
        if method in {"map", "filter_map"}:
            if method == "filter_map":
                output = (
                    output.parameter() if output and output.name == "Option" else None
                )
            return standard_iterator(output)
        if method == "find":
            return option(element)
        if (
            method == "flatten"
            and element is not None
            and element.name in PROVEN_ITERABLES
        ):
            return standard_iterator(sequence_element(element))
        if method == "collect":
            return generic or RustType("collect_result", (element,))
    if name == "json_deserializer" and method == "into_iter" and generic == STRING:
        return RustType("json_stream", (result(STRING),))
    if name == "json_stream":
        if method == "next":
            return option(element)
        if method == "byte_offset":
            return INTEGER
    return None


def generic_types(node):
    return [
        child
        for child in arguments(node.child_by_field_name("type_arguments"))
        if child.type not in {"lifetime", "type_binding"}
    ]
