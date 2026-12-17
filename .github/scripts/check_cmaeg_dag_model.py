"""Bind local manifests to the lock and compute isolated root feature closures."""

from __future__ import annotations

from collections import deque
from dataclasses import dataclass
import posixpath

from check_cmaeg_dag_inputs import (
    Dependency, InputError, LockIndex, Manifest, PackageId, boolean,
    canonical_name, dependency_tables, is_cmaeg, name_value,
    strings, table, validate_external_source,
)
from check_cmaeg_dag_workspace import Workspace, resolve_dependency


class Model:
    """Own manifest normalization, lock binding, and root-local feature activation."""

    def __init__(self, workspace_document: dict, lock_document: dict,
                 documents: dict[str, dict], *, api=None):
        self.lock = LockIndex(lock_document)
        workspace = table(workspace_document, "workspace")
        if workspace_document.get("patch") or workspace_document.get("replace"):
            raise InputError("patch/replace source resolution is unsupported")
        source = Workspace(workspace_document, documents, api=api)
        paths = source.discover_members()
        documents = source.documents
        self.local: dict[PackageId, Manifest] = {}
        self.members: dict[str, PackageId] = {}
        self.by_path: dict[str, PackageId] = {}
        for path in sorted(paths):
            document = documents[path]
            package = table(document, "package")
            name = canonical_name(name_value(package.get("name"), "package.name"))
            version = package.get("version")
            if isinstance(version, dict):
                if set(version) != {"workspace"} or version["workspace"] is not True:
                    raise InputError(f"{path}: invalid inherited package.version")
                version = table(workspace, "package").get("version")
            if not isinstance(version, str) or not version:
                raise InputError(f"{path}: missing package.version")
            identity = PackageId(name, version)
            if identity not in self.lock.edges:
                raise InputError(f"missing local lock record: {identity.label()}")
            if name in self.members:
                raise InputError(f"duplicate workspace package: {name}")
            features = {key: strings(value, f"{path} features.{key}")
                        for key, value in table(document, "features").items()}
            if any(not key or any(char in key for char in "/:?") for key in features):
                raise InputError(f"invalid feature name in {path}")
            self.members[name] = identity
            self.by_path[path] = identity
            self.local[identity] = Manifest(identity, path, features)
        if not any(is_cmaeg(name) for name in self.members):
            raise InputError("workspace has no CMAEG members")
        for identity, manifest in self.local.items():
            edges = []
            for section, target, alias, raw in dependency_tables(documents[manifest.path]):
                member, spec, base = resolve_dependency(alias, raw, source.inherited, manifest.path)
                name = canonical_name(name_value(spec.get("package", alias), "dependency package"))
                local_path = None
                if "path" in spec:
                    if any(key in spec for key in ("git", "registry", "branch", "tag", "rev")):
                        raise InputError(f"conflicting dependency sources: {alias}")
                    local_path = source.resolve(posixpath.join(base, spec["path"], "Cargo.toml"))
                    if local_path not in self.by_path:
                        package = table(source.read(local_path), "package")
                        actual = canonical_name(name_value(package.get("name"), "package.name"))
                        if actual != name:
                            raise InputError(f"{alias} names {name}, path contains {actual}")
                        if name in self.members:
                            raise InputError(f"{alias} does not point to workspace member: {name}")
                        if is_cmaeg(identity.name) or is_cmaeg(name):
                            raise InputError(f"{manifest.path}: local dependency must be a workspace member: {local_path}")
                        version = package.get("version")
                        if (isinstance(version, dict) and set(version) == {"workspace"}
                                and version["workspace"] is True):
                            version = table(workspace, "package").get("version")
                        if not isinstance(version, str) or not version:
                            raise InputError(f"{local_path}: missing package.version")
                        destination = PackageId(name, version)
                    else:
                        destination = self.by_path[local_path]
                    if destination.name != name:
                        raise InputError(f"{alias} names {name}, path contains {destination.name}")
                    if destination not in self.lock.edges[identity] and destination != identity:
                        raise InputError(f"missing locked local edge: {identity.name} -> {name}")
                else:
                    choices = [p for p in self.lock.edges[identity] if p.name == name]
                    if name == identity.name and not choices:
                        choices = [identity]
                    if len(choices) != 1:
                        raise InputError(f"unresolved or ambiguous manifest dependency: {identity.name} -> {name}")
                    destination = choices[0]
                    if name in self.members and destination != self.members[name]:
                        raise InputError(f"dependency does not point to workspace member: {name}")
                    if not destination.source and destination not in self.local:
                        raise InputError(f"missing local manifest: {destination.label()}")
                    if destination != identity:
                        validate_external_source(spec, destination)
                optional = boolean(spec, "optional", False)
                if optional and section in ("dev-dependencies", "dev_dependencies"):
                    raise InputError(f"dev dependency cannot be optional: {alias}")
                self_dev = (section == "dev-dependencies" and target is None
                            and member.get("path") == "." and local_path == manifest.path)
                edges.append(Dependency(identity, destination, alias, section, target,
                                        optional, boolean(spec, "default-features", True),
                                        strings(spec.get("features", []), "dependency features"), self_dev))
            manifest.dependencies = tuple(edges)
            aliases = {}
            for edge in edges:
                if edge.alias in aliases and aliases[edge.alias] != edge.destination:
                    raise InputError(f"alias has inconsistent package identities: {edge.alias}")
                aliases[edge.alias] = edge.destination
            suppressed = {token[4:] for tokens in manifest.features.values()
                          for token in tokens if token.startswith("dep:")}
            manifest.implicit = frozenset(e.alias for e in edges if e.optional) - suppressed - manifest.features.keys()
        self._validate_features()

    def _validate_features(self):
        for manifest in self.local.values():
            aliases = {e.alias: e for e in manifest.dependencies}
            for tokens in manifest.features.values():
                for token in tokens:
                    if token.startswith("dep:"):
                        alias = token[4:]
                        if alias not in aliases or not any(e.optional for e in manifest.dependencies if e.alias == alias):
                            raise InputError(f"invalid optional dependency feature: {token}")
                    elif "/" in token:
                        alias, feature = token.split("/", 1)
                        weak = alias.endswith("?")
                        alias = alias.removesuffix("?")
                        if alias not in aliases or not feature or any(c in feature for c in "/:?"):
                            raise InputError(f"invalid dependency feature: {token}")
                        if weak and not any(e.optional for e in manifest.dependencies if e.alias == alias):
                            raise InputError(f"weak feature requires optional dependency: {token}")
                        self._require_feature(aliases[alias].destination, feature)
                    elif token not in manifest.features and token not in manifest.implicit:
                        raise InputError(f"unknown feature {manifest.identity.name}/{token}")
            for edge in manifest.dependencies:
                for feature in edge.features:
                    self._require_feature(edge.destination, feature)

    def _require_feature(self, package: PackageId, feature: str):
        if package in self.local:
            manifest = self.local[package]
            if feature not in manifest.features and feature not in manifest.implicit:
                raise InputError(f"unknown feature {package.name}/{feature}")

    def closure(self, root: PackageId, requested=(), force_optional=False) -> Closure:
        features = {root: set(requested) | {"default"}}
        activated: dict[PackageId, set[str]] = {}
        if force_optional:
            activated[root] = {e.alias for e in self.local[root].dependencies if e.optional}
        reached = {root}
        adjacency: dict[PackageId, dict[tuple, Hop]] = {}
        changed = True
        while changed:
            before = (len(reached), sum(map(len, features.values())),
                      sum(map(len, activated.values())))
            for package in sorted(reached):
                outgoing = adjacency.setdefault(package, {})
                if package not in self.local:
                    if not package.source:
                        raise InputError(f"missing local manifest: {package.label()}")
                    for destination in self.lock.edges[package]:
                        if destination in self.local:
                            raise InputError(f"unknown features on external-to-local edge: {package.name} -> {destination.name}")
                        outgoing[(destination, "lock")] = Hop(destination, "lock-potential", "Cargo.lock; feature/kind/target unknown")
                        reached.add(destination)
                    continue
                manifest = self.local[package]
                enabled = features.setdefault(package, set())
                live = activated.setdefault(package, set())
                live.update(e.alias for e in manifest.dependencies if not e.optional)
                requests: dict[str, set[str]] = {}
                for feature in sorted(enabled):
                    if feature in manifest.implicit:
                        live.add(feature)
                    for token in manifest.features.get(feature, ()):
                        if token.startswith("dep:"):
                            live.add(token[4:])
                        elif "/" in token:
                            alias, child_feature = token.split("/", 1)
                            weak = alias.endswith("?")
                            alias = alias.removesuffix("?")
                            if not weak:
                                live.add(alias)
                                if (alias in manifest.features or alias in manifest.implicit) and any(
                                        e.alias == alias and e.optional for e in manifest.dependencies):
                                    enabled.add(alias)
                            if alias in live:
                                requests.setdefault(alias, set()).add(child_feature)
                        else:
                            enabled.add(token)
                for edge in manifest.dependencies:
                    if edge.optional and edge.alias not in live:
                        continue
                    reached.add(edge.destination)
                    child_features = set(edge.features) | requests.get(edge.alias, set())
                    if edge.default_features:
                        child_features.add("default")
                    if edge.destination in self.local:
                        features.setdefault(edge.destination, set()).update(child_features)
                    detail = (f"{manifest.path} [{edge.scope}] alias={edge.alias}; "
                              f"optional={edge.optional}; default-features={edge.default_features}; "
                              f"requests={','.join(sorted(child_features)) or '-'}; "
                              f"parent-features={','.join(sorted(enabled)) or '-'}")
                    outgoing[(edge.destination, edge.scope, edge.alias)] = Hop(edge.destination, "manifest-active", detail, edge)
            after = (len(reached), sum(map(len, features.values())),
                     sum(map(len, activated.values())))
            changed = after != before
        return Closure(root, reached, features,
                       {p: tuple(sorted(hops.values(), key=lambda h: (h.destination, h.detail)))
                        for p, hops in adjacency.items()})


@dataclass(frozen=True)
class Hop:
    destination: PackageId
    certainty: str
    detail: str
    dependency: Dependency | None = None


@dataclass
class Closure:
    root: PackageId
    reached: set[PackageId]
    features: dict[PackageId, set[str]]
    adjacency: dict[PackageId, tuple[Hop, ...]]

    def witnesses(self, *, ignore_dependency=None):
        queue = deque([(self.root, (self.root,), ())])
        seen = {self.root}
        while queue:
            package, path, hops = queue.popleft()
            yield package, path, hops
            for hop in self.adjacency.get(package, ()):
                if ignore_dependency and hop.dependency and ignore_dependency(hop.dependency):
                    continue
                if hop.destination not in seen:
                    seen.add(hop.destination)
                    queue.append((hop.destination, path + (hop.destination,), hops + (hop,)))
