"""Validate Cargo inputs and preserve exact package and dependency identities."""

from __future__ import annotations

from dataclasses import dataclass
import posixpath
import re
from urllib.parse import parse_qs

from check_cmaeg_dag_policy import SECTIONS


class InputError(ValueError):
    """Missing, ambiguous, malformed, or unsupported evidence cannot pass."""


def canonical_name(name: str) -> str:
    return name.lower().replace("_", "-")


def is_cmaeg(name: str) -> bool:
    name = canonical_name(name)
    return name == "cmaeg" or name.startswith("cmaeg-")


def table(document: dict, key: str) -> dict:
    value = document.get(key, {})
    if not isinstance(value, dict):
        raise InputError(f"{key} must be a table")
    return value


def strings(value: object, context: str) -> tuple[str, ...]:
    if not isinstance(value, list) or any(not isinstance(x, str) or not x for x in value):
        raise InputError(f"{context} must be an array of nonempty strings")
    return tuple(value)


def boolean(document: dict, key: str, default: bool) -> bool:
    value = document.get(key, default)
    if type(value) is not bool:
        raise InputError(f"{key} must be boolean")
    return value


def name_value(value: object, context: str) -> str:
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_-]*", value):
        raise InputError(f"invalid {context}: {value!r}")
    return value


def relative_path(path: str) -> str:
    value = posixpath.normpath(path)
    if value.startswith("/") or value == ".." or value.startswith("../"):
        raise InputError(f"path escapes API workspace: {path}")
    return value


@dataclass(frozen=True, order=True)
class PackageId:
    name: str
    version: str
    source: str = ""

    def label(self) -> str:
        return f"{self.name} {self.version}" + (f" ({self.source})" if self.source else "")


class LockIndex:
    def __init__(self, document: dict):
        if document.get("version") not in (3, 4):
            raise InputError("Cargo.lock version must be 3 or 4")
        records = document.get("package")
        if not isinstance(records, list) or not records:
            raise InputError("Cargo.lock must contain packages")
        raw = {}
        self.by_name: dict[str, list[PackageId]] = {}
        for record in records:
            if not isinstance(record, dict):
                raise InputError("invalid lock package")
            name = canonical_name(name_value(record.get("name"), "lock package name"))
            version = record.get("version")
            source = record.get("source", "")
            if not isinstance(version, str) or not version or not isinstance(source, str):
                raise InputError(f"invalid lock identity: {name}")
            identity = PackageId(name, version, source)
            if identity in raw:
                raise InputError(f"duplicate lock identity: {identity.label()}")
            raw[identity] = strings(record.get("dependencies", []), f"{name} dependencies")
            self.by_name.setdefault(name, []).append(identity)
        self.edges = {identity: tuple(sorted({self.resolve(ref) for ref in refs}))
                      for identity, refs in raw.items()}

    def resolve(self, reference: str) -> PackageId:
        match = re.fullmatch(r"([^\s()]+)(?: ([^\s()]+))?(?: \(([^()]+)\))?", reference)
        if not match:
            raise InputError(f"invalid lock dependency: {reference}")
        name, version, source = match.groups()
        choices = [p for p in self.by_name.get(canonical_name(name), [])
                   if (version is None or p.version == version)
                   and (source is None or p.source == source)]
        if len(choices) != 1:
            raise InputError(f"unresolved or ambiguous lock dependency: {reference}")
        return choices[0]


@dataclass(frozen=True)
class Dependency:
    owner: PackageId
    destination: PackageId
    alias: str
    section: str
    target: str | None
    optional: bool
    default_features: bool
    features: tuple[str, ...]
    self_dev: bool

    @property
    def scope(self) -> str:
        return f"target.{self.target}.{self.section}" if self.target else self.section


@dataclass
class Manifest:
    identity: PackageId
    path: str
    features: dict[str, tuple[str, ...]]
    dependencies: tuple[Dependency, ...] = ()
    implicit: frozenset[str] = frozenset()


def dependency_tables(document: dict):
    scopes = [(None, document)]
    for target, config in table(document, "target").items():
        if not isinstance(config, dict):
            raise InputError(f"target.{target} must be a table")
        scopes.append((target, config))
    for target, config in scopes:
        for section in SECTIONS:
            aliases = set()
            for alias, spec in table(config, section).items():
                name_value(alias, "dependency alias")
                canonical = canonical_name(alias)
                if canonical in aliases:
                    raise InputError(f"duplicate normalized dependency alias: {alias}")
                aliases.add(canonical)
                yield section, target, alias, spec


def dependency_spec(value: object) -> dict:
    if isinstance(value, str) and value:
        return {"version": value}
    if not isinstance(value, dict):
        raise InputError("dependency must be a version string or table")
    result = dict(value)
    if "default_features" in result:
        if "default-features" in result:
            raise InputError("duplicate default-features spelling")
        result["default-features"] = result.pop("default_features")
    strings(result.get("features", []), "dependency features")
    boolean(result, "default-features", True)
    boolean(result, "optional", False)
    for key in ("path", "version", "git", "registry", "branch", "tag", "rev"):
        if key in result and (not isinstance(result[key], str) or not result[key]):
            raise InputError(f"invalid dependency {key}")
    return result


def validate_external_source(spec: dict, destination: PackageId):
    if "registry" in spec:
        raise InputError("named registry binding requires unavailable Cargo configuration")
    selectors = {key: [spec[key]] for key in ("branch", "tag", "rev") if key in spec}
    if len(selectors) > 1 or (selectors and "git" not in spec):
        raise InputError("invalid git selectors")
    if "git" in spec:
        if not destination.source.startswith("git+"):
            raise InputError("git source mismatch")
        source, fragment, revision = destination.source[4:].partition("#")
        url, _, query = source.partition("?")
        if (url != spec["git"] or not fragment or not revision
                or parse_qs(query, keep_blank_values=True) != selectors):
            raise InputError("git URL or selector mismatch")
    elif not destination.source.startswith("registry+"):
        raise InputError("version-only dependency requires a registry lock source")

