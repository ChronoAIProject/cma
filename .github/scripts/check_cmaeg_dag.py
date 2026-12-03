#!/usr/bin/env python3
"""Check CMAEG's declared Cargo dependency graph without Cargo or network access."""

import argparse
from glob import has_magic
from pathlib import Path
import sys
import tomllib


REPO = Path(__file__).resolve().parents[2]
FOUNDATION = {"cmaeg-core", "cmaeg-engine", "cmaeg-storage"}
CHAT_PLATFORMS = {"cmaeg-discord", "cmaeg-whatsapp", "cmaeg-lark", "cmaeg-telegram"}
ALLOW = {
    "cmaeg-core": set(),  # T0
    "cmaeg-engine": {  # T1a
        "cmaeg-core", "cma-resource-execution-protocol",
    },
    "cmaeg-storage": {  # T1b
        "cmaeg-core", "cmaeg-engine", "cma-service-auth",
        "cma-service-migrations", "cma-resource-execution-protocol",
    },
    "cmaeg-media": FOUNDATION,  # T2
    "cmaeg-providers": FOUNDATION,
    "cmaeg-console": FOUNDATION,
    "cmaeg-github": FOUNDATION,
    **{name: FOUNDATION | {"cmaeg-media"} for name in CHAT_PLATFORMS},
    "cmaeg-delivery": FOUNDATION | CHAT_PLATFORMS | {"cmaeg-media"},  # T3
    "cmaeg-tools": FOUNDATION | CHAT_PLATFORMS | {
        "cmaeg-media", "cmaeg-providers", "cmaeg-delivery",
    },
    "cmaeg-execution": FOUNDATION | {
        "cmaeg-media", "cmaeg-providers", "cmaeg-delivery",
    },
    "cmaeg-ingress": FOUNDATION | CHAT_PLATFORMS | {  # T4a
        "cmaeg-github", "cmaeg-delivery", "cmaeg-execution",
    },
}
ALLOW["cmaeg-http"] = set(ALLOW)  # T4b: all registered lower service crates.
ALLOW["cmaeg"] = set(ALLOW) | {  # T5: composition and shared technical libraries.
    "cma-service-auth", "cma-service-migrations", "cma-resource-execution-protocol",
    "cma-effective-config", "cma-runtime-policy", "cma-allocator-qualification",
}
FORBIDDEN = {
    "cmaeg-core": {"axum", "mongodb", "reqwest"},
    "cmaeg-engine": {"axum", "mongodb", "reqwest", "tokio-tungstenite", "seccompiler"},
    "cmaeg-storage": {"axum", "reqwest"},
    "cmaeg-github": {"axum"},
    "cmaeg-execution": {"axum"},
    "cmaeg-console": {"utoipa", "meteroid-utoipa", "utoipa-axum", "meteroid-utoipa-axum"},
}
FORBIDDEN_PREFIXES = {
    "cmaeg-core": ("utoipa", "meteroid-utoipa-"),
    "cmaeg-storage": ("utoipa", "meteroid-utoipa"),
}
# Cargo also accepts these legacy spellings; they must not bypass the gate.
DEPENDENCY_SECTIONS = (
    "dependencies", "build-dependencies", "dev-dependencies",
    "build_dependencies", "dev_dependencies",
)


def canonical_name(name):
    return name.lower().replace("_", "-")


def is_cmaeg(name):
    canonical = canonical_name(name)
    return canonical == "cmaeg" or canonical.startswith("cmaeg-")


def read_manifest(path):
    with path.open("rb") as source:
        return tomllib.load(source)


def table(document, key, context):
    value = document.get(key, {})
    if not isinstance(value, dict):
        raise ValueError(f"{context}: {key} must be a table")
    return value


def package_name(document, path):
    name = table(document, "package", path).get("name")
    if not isinstance(name, str) or not name:
        raise ValueError(f"{path}: missing package.name")
    return canonical_name(name)


def workspace_paths(workspace, key):
    paths = workspace.get(key, [])
    if not isinstance(paths, list) or any(not isinstance(p, str) for p in paths):
        raise ValueError(f"workspace.{key} must be an array of paths")
    return paths


def is_excluded(manifest, excluded_dirs):
    return any(manifest.parent.is_relative_to(directory) for directory in excluded_dirs)


def member_paths(api, workspace, excluded_dirs):
    paths = set()
    for pattern in workspace_paths(workspace, "members"):
        matches = [path.resolve() / "Cargo.toml" for path in api.glob(pattern)]
        if not matches:
            raise ValueError(f"workspace member does not exist: {pattern}")
        # Explicit members override exclusions; only glob matches are filtered.
        paths.update(path for path in matches
                     if not has_magic(pattern) or not is_excluded(path, excluded_dirs))
    return paths


def dependency_tables(document, context):
    scopes = [("", document)]
    for target, config in table(document, "target", context).items():
        if not isinstance(config, dict):
            raise ValueError(f"{context}: target.{target} must be a table")
        scopes.append((f"target.{target}.", config))
    for prefix, config in scopes:
        for section in DEPENDENCY_SECTIONS:
            for alias, spec in table(config, section, context).items():
                yield f"{prefix}{section}", alias, spec


def resolve_dependency(alias, spec, inherited, manifest, api, documents):
    base = manifest.parent
    if isinstance(spec, dict) and "workspace" in spec:
        key = canonical_name(alias)
        if spec["workspace"] is not True or key not in inherited:
            raise ValueError(f"{manifest}: unresolved workspace dependency {alias}")
        if set(spec) - {"workspace", "features", "optional", "default-features"}:
            raise ValueError(f"{manifest}: {alias} overrides an inherited dependency source")
        spec = inherited[key]
        base = api
    if isinstance(spec, str):
        return canonical_name(alias), None
    if not isinstance(spec, dict) or "workspace" in spec:
        raise ValueError(f"{manifest}: invalid dependency {alias}")
    name = spec.get("package", alias)
    if not isinstance(name, str) or not name:
        raise ValueError(f"{manifest}: invalid package name for {alias}")
    name = canonical_name(name)
    path = None
    if "path" in spec:
        if not isinstance(spec["path"], str):
            raise ValueError(f"{manifest}: invalid path for {alias}")
        path = (base / spec["path"]).resolve() / "Cargo.toml"
        if path not in documents:
            documents[path] = read_manifest(path)
        actual = package_name(documents[path], path)
        if actual != name:
            raise ValueError(f"{manifest}: dependency {alias} names {name}, path contains {actual}")
    return name, path


def discover_members(api, workspace, document, inherited, documents):
    excluded_dirs = {(api / path).resolve() for path in workspace_paths(workspace, "exclude")}
    paths = member_paths(api, workspace, excluded_dirs)
    if "package" in document:
        paths.add(api / "Cargo.toml")
    members = {}
    for path in sorted(paths):
        if path not in documents:
            documents[path] = read_manifest(path)
        name = package_name(documents[path], path)
        if name in members:
            raise ValueError(f"duplicate workspace package: {name}")
        members[name] = path
    pending = list(members.values())
    for manifest in pending:
        if manifest != api / "Cargo.toml" and "workspace" in documents[manifest]:
            raise ValueError(f"multiple workspace roots: {api / 'Cargo.toml'} and {manifest}")
        for _, alias, spec in dependency_tables(documents[manifest], manifest):
            name, local = resolve_dependency(alias, spec, inherited, manifest, api, documents)
            if (local is None or local in paths or not local.is_relative_to(api)
                    or is_excluded(local, excluded_dirs)):
                continue
            if name in members:
                raise ValueError(f"{manifest}: {alias} does not point to workspace member {name}")
            members[name] = local
            paths.add(local)
            pending.append(local)
    return members


def find_cycles(graph, roots):
    """Include shared-library paths reachable from CMAEG, including dev edges."""
    visited, active, stack, errors = set(), set(), [], []

    def visit(name):
        if name in active:
            cycle = stack[stack.index(name):] + [name]
            errors.append("dependency cycle: " + " -> ".join(cycle))
            return
        if name in visited:
            return
        active.add(name)
        stack.append(name)
        for dependency in sorted(graph[name]):
            visit(dependency)
        stack.pop()
        active.remove(name)
        visited.add(name)

    for name in sorted(roots):
        visit(name)
    return errors


def check_repository(root):
    api = (Path(root) / "api").resolve()
    root_manifest = api / "Cargo.toml"
    document = read_manifest(root_manifest)
    workspace = table(document, "workspace", root_manifest)
    inherited = {}
    for alias, spec in table(workspace, "dependencies", root_manifest).items():
        key = canonical_name(alias)
        if key in inherited:
            raise ValueError(f"{root_manifest}: duplicate workspace dependency: {alias}")
        inherited[key] = spec
    documents = {root_manifest: document}
    members = discover_members(api, workspace, document, inherited, documents)
    gateway = {name for name in members if is_cmaeg(name)}
    if not gateway:
        raise ValueError("workspace has no CMAEG members")
    errors = [f"{name}: unregistered CMAEG crate; register its allowlist before use"
              for name in sorted(gateway - ALLOW.keys())]
    graph = {name: set() for name in members}
    for name, manifest in members.items():
        for section, alias, spec in dependency_tables(documents[manifest], manifest):
            dependency, local = resolve_dependency(
                alias, spec, inherited, manifest, api, documents,
            )
            self_dev_dependency = (
                section == "dev-dependencies"
                and dependency == name
                and isinstance(spec, dict)
                and spec.get("path") == "."
                and local == manifest
            )
            if dependency in members:
                if local is not None and local != members[dependency]:
                    raise ValueError(f"{manifest}: {alias} does not point to workspace member {dependency}")
                if not self_dev_dependency:
                    graph[name].add(dependency)
            context = f"{manifest.relative_to(api)} [{section}] {name} -> {dependency}"
            if alias != dependency:
                context += f" (alias {alias})"
            if is_cmaeg(dependency) and dependency not in ALLOW:
                errors.append(f"{context}: unregistered CMAEG crate")
            elif is_cmaeg(dependency) and dependency not in members:
                errors.append(f"{context}: CMAEG dependency must be a workspace member")
            if name not in gateway:
                continue
            if local is not None and dependency not in members and not is_cmaeg(dependency):
                errors.append(f"{context}: local dependency must be a workspace member")
            # Other dev/test-support and optional edges obey the downward allowlist.
            internal = dependency in members or local is not None or is_cmaeg(dependency)
            if internal and not self_dev_dependency and dependency not in ALLOW.get(name, set()):
                errors.append(f"{context}: dependency is not allowed by the tier rule")
            if (dependency in FORBIDDEN.get(name, set())
                    or dependency.startswith(FORBIDDEN_PREFIXES.get(name, ()))):
                errors.append(f"{context}: forbidden third-party dependency")
    errors.extend(find_cycles(graph, gateway))
    return sorted(gateway), errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=REPO)
    args = parser.parse_args()
    try:
        members, errors = check_repository(args.root)
    except (OSError, ValueError) as error:
        members, errors = [], [str(error)]
    if errors:
        for error in errors:
            print(f"CMAEG DAG error: {error}", file=sys.stderr)
        return 1
    print(f"CMAEG DAG check passed: {len(members)} crates ({', '.join(members)}).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
