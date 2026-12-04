"""Prove keys flowing into direct Rust dispatchers and bind reviewed adapters."""

import hashlib
import json
import re
from collections import defaultdict
from dataclasses import replace
from pathlib import Path

from ci_tracks.syntax import descendants, string_value
from effective_config_reads import compact, phase

from .model import KEY


def digest(data):
    return hashlib.sha256(data).hexdigest()


def authority(read, mapping, families):
    keys = mapping["keys"]
    if read.keys is not None:
        return mapping["evidence"] == "finite_dispatch" and set(read.keys) == set(keys)
    if mapping["evidence"] != "legacy_unproven":
        return False
    version = mapping.get("analysis_version")
    if read.dispatch_digest is None or type(version) is not int or version != 1:
        return False
    if read.site in families and set(keys) != families[read.site]:
        return False
    return mapping.get("contract_digest") == mapping_digest(
        read.dispatch_digest, mapping["reason"], keys
    )


def mapping_digest(contract, reason, keys):
    claims = json.dumps([contract, reason, sorted(keys)])
    return digest(claims.encode())


def direct_argument(node, index):
    parent = node.parent
    if parent.type in {"scoped_identifier", "field_expression"}:
        if node not in (
            parent.child_by_field_name("name"),
            parent.child_by_field_name("field"),
        ):
            return None
        node, parent = parent, parent.parent
    if (
        parent is None
        or parent.type != "call_expression"
        or parent.child_by_field_name("function") != node
    ):
        return None
    arguments = [
        part
        for part in parent.child_by_field_name("arguments").named_children
        if not part.type.endswith("comment")
    ]
    if index >= len(arguments):
        return None
    try:
        value = string_value(arguments[index])
    except ValueError:
        return None
    return value if KEY.fullmatch(value) else None


def input_position(function, fingerprint):
    parameters = function.child_by_field_name("parameters")
    if parameters is None or function.parent.type != "source_file":
        return None
    if any(child.type == "visibility_modifier" for child in function.named_children):
        return None
    for call in descendants(function.child_by_field_name("body")):
        if (
            call.type != "call_expression"
            or digest(compact(call).encode()) != fingerprint
        ):
            continue
        args = call.child_by_field_name("arguments").named_children
        if len(args) != 1 or args[0].type != "identifier":
            return None
        for index, parameter in enumerate(parameters.named_children):
            pattern = parameter.child_by_field_name("pattern")
            if (
                pattern
                and pattern.type == "identifier"
                and pattern.text == args[0].text
            ):
                # Reject shadowing and forwarded uses until their data flow is modeled.
                mentions = [
                    node
                    for node in descendants(function)
                    if node.type == "identifier" and node.text == pattern.text
                ]
                return index if mentions == [pattern, args[0]] else None
    return None


def resolve(trees, external_tests, reads):
    if not reads:
        return
    names = {read.site.symbol for read in reads}
    pattern = re.compile(
        rb"\b(?:"
        + b"|".join(re.escape(name.encode()) for name in sorted(names))
        + rb")\b"
    )
    functions = defaultdict(list)
    references = defaultdict(list)
    for path, tree in trees.items():
        if path in external_tests or not pattern.search(tree.text):
            continue
        for node in descendants(tree):
            if node.type not in {
                "identifier",
                "field_identifier",
            } or not pattern.fullmatch(node.text):
                continue
            name = node.text.decode()
            if phase(node, "env_read", str(path)) == "test":
                continue
            parent = node.parent
            if (
                parent.type == "function_item"
                and parent.child_by_field_name("name") == node
            ):
                functions[name].append((path, parent))
            else:
                references[name].append((path, node))

    for read in reads:
        name = read.site.symbol
        path = Path(read.site.path)
        definitions = functions[name]
        local = [node for source, node in definitions if source == path]
        callers = references[name]
        position = (
            input_position(local[0], read.fingerprint) if len(local) == 1 else None
        )
        if (
            position is not None
            and len(definitions) == 1
            and all(source == path for source, _ in callers)
        ):
            keys = [direct_argument(node, position) for _, node in callers]
            if keys and all(key is not None for key in keys):
                yield replace(read, keys=tuple(sorted(set(keys))))
                continue

        yield read
