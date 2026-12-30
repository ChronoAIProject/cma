"""Discover Rust source and model the build inputs that can add Rust code."""

import tomllib
from pathlib import PurePosixPath

from ci_tracks.rust_build_inputs import inputs as reviewed_build_inputs
from ci_tracks.syntax import RUST, parse
from effective_config_scope import crate_roots, test_files

from .dispatch import digest

DEP_SECTIONS = ("dependencies", "build-dependencies", "dev-dependencies")


def fail_on_walk_error(error):
    raise error


def workspace_files(workspace):
    if workspace.is_symlink() or not workspace.is_dir():
        raise ValueError("missing or linked Rust workspace")
    for directory, directories, files in workspace.walk(on_error=fail_on_walk_error):
        for name in directories + files:
            if (directory / name).is_symlink():
                raise ValueError("symlink in Rust source scope")
        if directory == workspace and "target" in directories:
            directories.remove("target")
        for name in sorted(files):
            file = directory / name
            if not file.is_file():
                raise ValueError("nonregular Rust source input")
            yield file


def workspace_members(base, manifest, packages):
    workspace = manifest.get("workspace", {})
    if not workspace:
        return set(packages)
    members = set()
    for pattern in workspace.get("members", []):
        path = PurePosixPath(pattern)
        if path.is_absolute() or ".." in path.parts:
            raise ValueError("invalid workspace member")
        matches = {candidate.resolve() for candidate in base.glob(pattern)}
        if not matches or matches - packages.keys():
            raise ValueError("unscanned workspace member")
        members.update(matches)
    for pattern in workspace.get("exclude", []):
        path = PurePosixPath(pattern)
        if path.is_absolute() or ".." in path.parts:
            raise ValueError("invalid workspace exclusion")
        members.difference_update(
            candidate.resolve() for candidate in base.glob(pattern)
        )
    return members


def dependency_tables(manifest):
    for section in DEP_SECTIONS:
        yield manifest.get(section, {})
    for target in manifest.get("target", {}).values():
        for section in DEP_SECTIONS:
            yield target.get(section, {})


def dependencies(package, manifest, shared, workspace, packages):
    bindings = {}
    for table in dependency_tables(manifest):
        for name, spec in table.items():
            if not isinstance(spec, dict):
                continue
            relative_to = package
            if spec.get("workspace"):
                relative_to = workspace
                spec = shared[name]
            if not isinstance(spec, dict) or "path" not in spec:
                continue
            path = (relative_to / spec["path"]).resolve()
            if path not in packages:
                raise ValueError("unscanned local dependency")
            bindings.setdefault(name.replace("-", "_"), set()).add(path)
    return bindings


def reviewed_output(root, package, manifest):
    build = manifest["package"].get("build", (package / "build.rs").is_file())
    if build is False:
        return ()
    target = "build.rs" if build is True else build
    directory = package.relative_to(root).as_posix()
    review = reviewed_build_inputs(root, directory, {f"{directory}/{target}"})
    if review is None:
        raise ValueError(f"{directory}: unreviewed Rust build target")
    sources, _ = review
    # A change to an arbitrary generator input can change the emitted program.
    # Keep input bytes in the exact generator review even if no Rust file changed.
    actual = {
        path: digest((root / path).read_bytes())
        for path in sources
        if not path.endswith(".rs")
    }
    if actual != REVIEWED_GENERATOR_DATA.get(directory):
        raise ValueError(f"{directory}: reviewed Rust build input changed")
    return tuple(sorted(sources))


REVIEWED_GENERATOR_DATA = {
    "api/crates/cma-runtime-wire": {
        "api/crates/cma-runtime-wire/runtime-versions.json": "df57c5de661d179acc3a7d0d9f5931e178fa1d7e689be817dc8ac545f03dd00b",
    },
}


def discover(root):
    workspace = root / "api"
    files = list(workspace_files(workspace))
    trees, manifests = {}, {}
    for file in files:
        if file.suffix == ".rs":
            trees[file] = parse(file.read_bytes(), RUST)
        elif file.name == "Cargo.toml":
            manifests[file.parent] = tomllib.loads(file.read_text())
    manifest = manifests.get(workspace, {})
    packages = {path: data for path, data in manifests.items() if "package" in data}
    members = workspace_members(workspace, manifest, packages)
    shared = manifest.get("workspace", {}).get("dependencies", {})
    bindings = {
        package: dependencies(package, data, shared, workspace, packages)
        for package, data in packages.items()
    }
    build_inputs = {}
    for package, data in packages.items():
        build_inputs[package] = reviewed_output(root, package, data)
        for kind in ("bin", "example", "test", "bench", "lib"):
            targets = (
                [data[kind]] if kind == "lib" and kind in data else data.get(kind, ())
            )
            for target in targets:
                if (
                    "path" in target
                    and (package / target["path"]).resolve() not in trees
                ):
                    raise ValueError("unscanned Rust target")
    if (
        not trees
        or not members
        or any(
            not any(file.resolve() in trees for file, _ in crate_roots(member))
            for member in members
        )
    ):
        raise ValueError("incomplete Rust source discovery")
    return (
        trees,
        test_files(trees, workspace / "crates"),
        packages,
        bindings,
        build_inputs,
    )
