"""Index module, import and item identities from the current Rust sources."""

from collections import defaultdict, deque
from dataclasses import dataclass

from effective_config_reads import phase
from effective_config_scope import attribute_items, crate_roots, source_edges

from .source_inputs import discover

COMMENTS = {"line_comment", "block_comment"}
ITEMS = {
    "function_item",
    "const_item",
    "static_item",
    "struct_item",
    "enum_item",
    "type_item",
    "trait_item",
    "macro_definition",
}
SCOPES = {"source_file", "block", "declaration_list"}


def text(node):
    return node.text.decode() if node is not None else ""


def ancestry(node):
    while node is not None:
        yield node
        node = node.parent


def token_form(node):
    """Preserve Rust tokens and literal contents while ignoring trivia."""
    if node.type in COMMENTS:
        return []
    if (
        node.type in {"string_literal", "raw_string_literal", "char_literal"}
        or not node.children
    ):
        return [text(node)]
    return [token for child in node.children for token in token_form(child)]


def semantic_item(node):
    return [token_form(attr) for attr in reversed(list(attribute_items(node)))] + [
        token_form(node)
    ]


def components(node):
    return tuple("".join(token_form(node)).split("::"))


def imports(node, prefix=()):
    if node.type == "scoped_use_list":
        path = components(node.child_by_field_name("path"))
        yield from imports(node.child_by_field_name("list"), (*prefix, *path))
    elif node.type == "use_list":
        for child in node.named_children:
            if child.type not in COMMENTS:
                yield from imports(child, prefix)
    elif node.type == "use_as_clause":
        parts = components(node.child_by_field_name("path"))
        yield text(node.child_by_field_name("alias")), (*prefix, *parts)
    elif node.type == "use_wildcard":
        parts = tuple(part for part in token_form(node) if part not in {"::", "*"})
        yield "*", (*prefix, *parts)
    elif node.type == "self" and prefix:
        yield prefix[-1], prefix
    else:
        parts = tuple(part for part in token_form(node) if part != "::")
        if parts:
            yield parts[-1], (*prefix, *parts)


@dataclass(frozen=True, order=True)
class ItemId:
    path: str
    qualified: tuple[str, ...]


@dataclass(frozen=True)
class Item:
    identity: ItemId
    node: object


def package_name(manifest):
    return (
        manifest.get("lib", {})
        .get("name", manifest["package"]["name"])
        .replace("-", "_")
    )


def module_paths(trees, packages, build_inputs):
    reviewed = {
        file
        for file in trees
        if any(
            file.as_posix().endswith("/" + name)
            for paths in build_inputs.values()
            for name in paths
        )
    }
    pending = deque()
    for directory, manifest in packages.items():
        name = package_name(manifest)
        for source, is_test in crate_roots(directory):
            if source.resolve() in trees and not is_test:
                pending.append(
                    (source.resolve(), source.resolve().parent, directory, (name,))
                )
    seen = set()
    locations = defaultdict(set)
    while pending:
        source, children, directory, qualified = pending.popleft()
        state = source, children, directory, qualified
        if state in seen:
            continue
        if len(qualified) > 64:
            raise ValueError("Rust module path did not close")
        seen.add(state)
        locations[source].add(qualified)
        for target, child, is_test, segments in source_edges(
            source, trees[source], children, directory, trees, reviewed
        ):
            if is_test:
                continue
            if target is None:
                raise ValueError("unresolved Rust module or include")
            pending.append((target, child, directory, (*qualified, *segments)))
    return locations


class SourceIndex:
    def __init__(self, root):
        trees, test_paths, packages, bindings, build_inputs = discover(root)
        locations = module_paths(trees, packages, build_inputs)
        self.trees = trees
        self.test_paths = test_paths
        self.items = defaultdict(list)
        self.by_file = defaultdict(list)
        self.by_node = defaultdict(list)
        self.locations = {}
        self.module_names = set()
        self.local_imports = defaultdict(list)
        self.module_imports = defaultdict(list)
        self.identifiers = defaultdict(list)
        self.bindings = {
            package_name(packages[package]): {
                alias: {package_name(packages[path]) for path in paths}
                for alias, paths in aliases.items()
            }
            for package, aliases in bindings.items()
        }
        self.build_inputs = {
            package_name(packages[package]): inputs
            for package, inputs in build_inputs.items()
        }
        for path, tree in trees.items():
            if path in test_paths:
                continue
            relative = path.relative_to(root).as_posix()
            fallback = tuple(path.relative_to(root / "api").with_suffix("").parts)
            self.locations[relative] = locations.get(path, {fallback})
            self.module_names.update(self.locations[relative])
            self.index_tree(relative, tree)

    def modules(self, path, node):
        inline = tuple(
            text(parent.child_by_field_name("name"))
            for parent in reversed(list(ancestry(node)))
            if parent.type == "mod_item"
        )
        return {(*location, *inline) for location in self.locations[path]}

    def index_tree(self, path, tree):
        # Skip item subtrees only when source discovery or syntax proves test-only.
        pending = [tree]
        while pending:
            node = pending.pop()
            if (
                node.type in ITEMS | {"mod_item", "use_declaration"}
                and phase(node, "env_read", path) == "test"
            ):
                continue
            pending.extend(reversed(node.named_children))
            if node.type in ITEMS or node.type == "mod_item":
                name = text(node.child_by_field_name("name"))
                if not name:
                    continue
                if node.type == "mod_item":
                    self.module_names.update(self.modules(path, node))
                    continue
                qualifier = []
                for owner in reversed(list(ancestry(node.parent))):
                    if owner.type in {"impl_item", "trait_item", "function_item"}:
                        subject = owner.child_by_field_name(
                            "type"
                        ) or owner.child_by_field_name("name")
                        if subject is not None:
                            qualifier.append(
                                text(subject.child_by_field_name("type") or subject)
                            )
                for module in sorted(self.modules(path, node)):
                    identity = ItemId(path, (*module, *qualifier, name))
                    item = Item(identity, node)
                    self.items[identity.qualified].append(item)
                    self.by_file[path].append(item)
                    self.by_node[path, node].append(item)
            elif node.type == "extern_crate_declaration":
                name = text(node.child_by_field_name("name"))
                alias = text(node.child_by_field_name("alias"))
                if alias:
                    modules = self.modules(path, node)
                    for module in modules:
                        self.module_imports[module].append((alias, (name,), node))
            elif node.type == "use_declaration":
                scope = next(
                    parent for parent in ancestry(node.parent) if parent.type in SCOPES
                )
                for alias, target in imports(node.child_by_field_name("argument")):
                    if scope.type == "block":
                        self.local_imports[scope].append((alias, target, node))
                    else:
                        for module in sorted(self.modules(path, node)):
                            self.module_imports[module].append((alias, target, node))
            elif node.type in {
                "identifier",
                "type_identifier",
                "field_identifier",
                "shorthand_field_identifier",
            }:
                self.identifiers[text(node)].append((path, node))

    def owner(self, path, node):
        closest = next(
            (parent for parent in ancestry(node) if parent.type in ITEMS), None
        )
        return self.by_node.get((path, closest), ())

    def qualify(self, path, node, parts):
        bindings = [
            binding
            for scope in ancestry(node)
            for binding in self.local_imports.get(scope, ())
        ]
        owners = self.owner(path, node)
        self_types = {
            item.identity.qualified[:-1]
            for item in owners
            if item.node.parent.type == "declaration_list"
            and item.node.parent.parent.type in {"impl_item", "trait_item"}
        }
        found = set()
        if len(parts) == 1:
            for owner in ancestry(node.parent):
                for item in self.by_node.get((path, owner), ()):
                    child = (*item.identity.qualified, *parts)
                    if child in self.items:
                        found.add(child)
            if found:
                return found
        for module in sorted(self.modules(path, node)):
            found.update(self.expand(module, parts, bindings, self_types))
        return found

    def expand(self, module, parts, local=(), self_types=(), seen=frozenset()):
        if not parts or (module, parts) in seen:
            return set()
        if len(seen) > 64:
            raise ValueError("Rust imports did not close")
        seen = seen | {(module, parts)}
        name, *rest = parts
        rest = tuple(rest)
        if name in {"crate", ""}:
            return self.follow((*module[:1], *rest), seen)
        if name == "super":
            return self.expand(module[:-1], rest, seen=seen)
        if name == "self":
            return self.follow((*module, *rest), seen)
        if name == "Self":
            return {
                candidate
                for owner in self_types
                for candidate in self.follow((*owner, *rest), seen)
            }
        candidates = self.follow((*module, *parts), seen)
        bindings = (*local, *self.module_imports.get(module, ()))
        for alias, target, _ in bindings:
            if alias == name:
                candidates.update(self.import_target(module, target, rest, seen))
                # Imports can use a binding defined by another use in the same scope.
                if (
                    target
                    and target[0] != name
                    and any(other == target[0] for other, _, _ in bindings)
                ):
                    candidates.update(
                        self.expand(module, (*target, *rest), local, self_types, seen)
                    )
            elif alias == "*":
                candidates.update(
                    self.import_target(module, target, parts, seen, glob=True)
                )
        package = module[0] if module else ""
        if name in self.bindings.get(package, {}):
            for dependency in self.bindings[package][name]:
                candidates.update(self.follow((dependency, *rest), seen))
        if name in {"std", "core"} or name == package:
            candidates.update(self.follow(parts, seen))
        return candidates

    def import_target(self, module, target, suffix, seen, *, glob=False):
        if not target:
            return set()
        prefix = module
        while target and target[0] == "super":
            prefix = prefix[:-1]
            target = target[1:]
        if not target:
            return self.follow((*prefix, *suffix), seen)
        name, *remaining = target
        if name == "crate":
            return self.follow((*module[:1], *remaining, *suffix), seen)
        if name == "self":
            return self.follow((*prefix, *remaining, *suffix), seen)
        if name in {"std", "core"}:
            return self.follow((*target, *suffix), seen)
        bound = self.bindings.get(module[0], {}).get(name, ())
        head = (*prefix, *target)
        candidates = (
            self.follow((*head, *suffix), seen)
            if not glob or head in self.module_names
            else set()
        )
        for dependency in bound:
            candidates.update(self.follow((dependency, *remaining, *suffix), seen))
        return candidates

    def follow(self, qualified, seen):
        if (
            qualified in self.items
            or qualified in self.module_names
            or qualified[:1] in {("std",), ("core",)}
        ):
            return {qualified}
        key = "follow", qualified
        if key in seen:
            return set()
        seen = seen | {key}
        choices = set()
        for length in range(len(qualified) - 1, 0, -1):
            module, name = qualified[:length], qualified[length]
            if module not in self.module_names:
                continue
            for alias, target, _ in self.module_imports.get(module, ()):
                import_edge = module, alias, target
                if import_edge in seen:
                    continue
                branch = seen | {import_edge}
                rest = qualified[length + 1 :]
                if alias == name:
                    choices.update(self.import_target(module, target, rest, branch))
                elif alias == "*":
                    choices.update(
                        self.import_target(
                            module, target, (name, *rest), branch, glob=True
                        )
                    )
            break
        return choices
