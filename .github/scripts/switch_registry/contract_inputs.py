"""Find declarations that can affect a guarded callback's key domain."""

from ci_tracks.syntax import descendants

from .callback_flow import PATHS, local_use, path_parts, root_expression

DECLARATIONS = {"const_item", "static_item", "type_item", "macro_definition"}


def guard_inputs(index, analysis):
    # Follow referenced declarations transitively. Neighboring declarations
    # have no influence unless a guarded item actually names them.
    names = {
        qualified[-1]
        for qualified, items in index.items.items()
        if any(item.node.type in DECLARATIONS for item in items)
    }
    pending = [
        item
        for identity in analysis.items
        for item in index.items[identity.qualified]
        if item.identity == identity
    ]
    visited = set(analysis.items)
    while pending:
        item = pending.pop()
        for part in descendants(item.node):
            if part.type not in {"identifier", "type_identifier"}:
                continue
            if part.text.decode() not in names or not local_use(part):
                continue
            node = root_expression(part)
            if node is None or (
                node.type not in PATHS and node.type != "type_identifier"
            ):
                continue
            for qualified in index.qualify(item.identity.path, node, path_parts(node)):
                for declaration in index.items.get(qualified, ()):
                    if (
                        declaration.node.type not in DECLARATIONS
                        or declaration.identity in visited
                    ):
                        continue
                    visited.add(declaration.identity)
                    analysis.guard(declaration)
                    pending.append(declaration)
