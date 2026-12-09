"""Cargo 1.96.1 member discovery for filesystem and synthetic manifest inputs."""

from glob import has_magic
from fnmatch import fnmatchcase
from pathlib import Path, PurePosixPath
import posixpath
import tomllib

from check_cmaeg_dag_inputs import (
    InputError, canonical_name, dependency_spec, dependency_tables, relative_path,
    strings, table,
)


def resolve_dependency(alias, raw, inherited, manifest):
    member = dependency_spec(raw)
    spec = dict(member)
    base = posixpath.dirname(manifest)
    if "workspace" in spec:
        key = canonical_name(alias)
        if spec["workspace"] is not True or key not in inherited:
            raise InputError(f"{manifest}: unresolved workspace dependency {alias}")
        if set(spec) - {"workspace", "features", "optional", "default-features"}:
            raise InputError(f"{alias} overrides an inherited dependency source")
        spec = dependency_spec(inherited[key])
        spec["features"] = sorted(set(spec.get("features", [])) | set(member.get("features", [])))
        spec["optional"] = member.get("optional", False)
        spec["default-features"] = (spec.get("default-features", True)
                                    or member.get("default-features", False))
        base = ""
    return member, spec, base


def matches_member(path, pattern):
    """Match an entire relative path, including recursive globs, on Python 3.12."""
    parts, patterns = PurePosixPath(path).parts, PurePosixPath(pattern).parts

    def match(parts, patterns):
        if not patterns:
            return not parts
        if patterns[0] == "**":
            return match(parts, patterns[1:]) or bool(parts and match(parts[1:], patterns))
        return bool(parts and fnmatchcase(parts[0], patterns[0])
                    and match(parts[1:], patterns[1:]))

    return match(parts, patterns)


class Workspace:
    def __init__(self, document, documents, *, api=None):
        self.api = Path(api).resolve() if api is not None else None
        self.root = self.api or PurePosixPath("/api")
        self.workspace = table(document, "workspace")
        self.documents = dict(documents)
        if any(relative_path(p) != p or not p.endswith("Cargo.toml") for p in documents):
            raise InputError("manifest bundle keys must be normalized relative Cargo.toml paths")
        self.root_package = "package" in document
        if self.root_package:
            self.documents["Cargo.toml"] = document
        inherited = table(self.workspace, "dependencies")
        self.inherited = {canonical_name(a): spec for a, spec in inherited.items()}
        if len(self.inherited) != len(inherited):
            raise InputError("duplicate normalized workspace dependency")
        for alias, raw in self.inherited.items():
            spec = dependency_spec(raw)
            if "optional" in spec or "workspace" in spec:
                raise InputError(f"invalid workspace dependency: {alias}")
        self.excluded = {self.root / self.resolve(path) for path in
                         strings(self.workspace.get("exclude", []), "workspace.exclude")}

    def resolve(self, path):
        resolved = ((self.api / path).resolve() if self.api is not None else
                    PurePosixPath(posixpath.normpath(self.root / path)))
        return str(resolved.relative_to(self.root)) if resolved.is_relative_to(self.root) else str(resolved)

    def is_excluded(self, manifest):
        return any((self.root / manifest).parent.is_relative_to(directory)
                   for directory in self.excluded)

    def read(self, path):
        if path not in self.documents:
            if self.api is None:
                raise InputError(f"missing local manifest: {path}")
            with (self.api / path).open("rb") as stream:
                self.documents[path] = tomllib.load(stream)
        return self.documents[path]

    def discover_members(self):
        paths = set()
        for pattern in strings(self.workspace.get("members", []), "workspace.members"):
            relative_path(pattern)
            if self.api is None:
                matches = {p for p in self.documents
                           if matches_member(str(PurePosixPath(p).parent), pattern)}
            else:
                matches = {self.resolve(str(path / "Cargo.toml")) for path in self.api.glob(pattern)}
            if not matches:
                raise InputError(f"workspace member does not exist: {pattern}")
            for path in matches:
                relative_path(path)
                if not has_magic(pattern) or not self.is_excluded(path):
                    paths.add(path)
        if self.root_package:
            paths.add("Cargo.toml")
        pending = sorted(paths)
        for manifest in pending:
            document = self.read(manifest)
            if manifest != "Cargo.toml" and "workspace" in document:
                root = self.api / "Cargo.toml" if self.api else "Cargo.toml"
                nested = self.api / manifest if self.api else manifest
                raise InputError(f"multiple workspace roots: {root} and {nested}")
            for _, _, alias, raw in dependency_tables(document):
                _, spec, base = resolve_dependency(alias, raw, self.inherited, manifest)
                if "path" not in spec:
                    continue
                local = self.resolve(posixpath.join(base, spec["path"], "Cargo.toml"))
                if (local in paths or local.startswith(("/", "../"))
                        or self.is_excluded(local)):
                    continue
                paths.add(local)
                pending.append(local)
        return paths
