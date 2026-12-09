"""Find inherent method bodies and detect possible extension trait dispatch."""

from .callback_flow import path_parts
from .source_index import ancestry


class MethodIndex:
    def __init__(self, index, annotation):
        self.index = index
        self.annotation = annotation
        self.candidates = {}

    def methods(self, name):
        if name not in self.candidates:
            self.candidates[name] = self.discover(name)
        return self.candidates[name]

    def discover(self, name):
        inherent = {}
        traits = set()
        for path, identifier in self.index.identifiers.get(name, ()):
            declaration = identifier.parent
            if (
                declaration.type not in {"function_item", "function_signature_item"}
                or declaration.child_by_field_name("name") != identifier
            ):
                continue
            owner = declaration.parent.parent
            if owner is None:
                continue
            if owner.type == "trait_item":
                traits.update(
                    item.identity.qualified for item in self.index.owner(path, owner)
                )
            if owner.type != "impl_item":
                continue
            trait = owner.child_by_field_name("trait")
            if trait is not None:
                traits.update(self.index.qualify(path, trait, path_parts(trait)))
                continue
            subject = self.annotation(path, owner.child_by_field_name("type"))
            if subject is not None:
                inherent.setdefault(subject.name, []).extend(
                    self.index.owner(path, declaration)
                )
        return inherent, traits

    def resolve(self, path, callee, receiver, name):
        inherent, traits = self.methods(name)
        candidates = inherent.get(receiver.name, ())
        if len(candidates) > 1 or self.visible_trait(path, callee, traits):
            return False, ()
        return True, candidates

    def visible_trait(self, path, node, traits):
        if not traits:
            return False
        modules = self.index.modules(path, node)
        target_names = {trait[-1] for trait in traits}
        scopes = [self.index.local_imports.get(scope, ()) for scope in ancestry(node)]
        for module in modules:
            imports = [*scopes, self.index.module_imports.get(module, ())]
            for bindings in imports:
                for alias, target, _ in bindings:
                    if (
                        alias == "_"
                        and self.index.import_target(module, target, (), frozenset())
                        & traits
                    ):
                        return True
                    if alias != "*":
                        target_names.add(alias)
        return any(
            self.index.qualify(path, node, (name,)) & traits for name in target_names
        )
