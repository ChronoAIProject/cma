"""Resolve product targets and their compiler inputs from locked Cargo output."""
from collections import defaultdict
from dataclasses import dataclass, field
from functools import cache
import json
import os
from pathlib import Path
import re
import subprocess
import sys

from audit import require
from evidence_json import evidence_file
from tool_pins import RUST


@dataclass
class Target:
    name: str
    kind: str
    root: str
    edition: str
    args: list = field(default_factory=list)
    env: dict = field(default_factory=dict)
    proof_dependencies: dict = field(default_factory=dict)
    features: frozenset[str] = frozenset()
    debug_assertions: bool = False
    library_unit: Path | None = None

    @property
    def prefix(self):
        return "" if self.kind == "lib" else f"bin::{self.name}::"

    @property
    def compiler_args(self):
        return ["--crate-type", self.kind, "--edition", self.edition, "--crate-name", self.name, *self.args]

    @property
    def platform(self):
        return next((value for flag, value in zip(self.args, self.args[1:]) if flag == "--target"), None)

    @property
    def effective_cfgs(self) -> frozenset[tuple[str, str | None]]:
        # Cargo features, effective Rust flags and build scripts can all set cfgs.
        cfgs = [value for flag, value in zip(self.args, self.args[1:]) if flag == "--cfg"]
        cfgs.extend(flag.removeprefix("--cfg=") for flag in self.args if flag.startswith("--cfg="))
        result = set()
        for cfg in cfgs:
            name, equals, value = cfg.partition("=")
            result.add((name.strip(), value.strip() if equals else None))
        # rustc also enables this cfg through the unit's Cargo profile.
        if self.debug_assertions:
            result.add(("debug_assertions", None))
        return frozenset(result)


@dataclass(frozen=True)
class ProofDependency:
    package_id: str
    crate: Path
    output: Path
    fingerprint: int
    features: tuple
    target: Target

    def check(self, alias):
        """Recheck the selected unit before using its source for an export."""
        target = self.target
        marker = self.output.parent.parent / "fingerprint" / f"lib-{target.name}"
        detail = f"{self.package_id}: mismatched Cargo unit for dependency alias {alias}"
        require(self.output.is_file() and digest(marker) == self.fingerprint
                and target.env["CARGO_MANIFEST_DIR"] == str(self.crate)
                and (self.crate / target.root).resolve().is_relative_to(self.crate / "src"),
                "BUILD-FAILED", detail)
        data = json.loads(marker.with_name(marker.name + ".json").read_text())
        features = tuple(json.loads(data["features"]))
        cfgs = [value for flag, value in zip(target.args, target.args[1:]) if flag == "--cfg"]
        require(features == self.features and all(f"feature={json.dumps(f)}" in cfgs for f in features),
                "BUILD-FAILED", detail)


# Cargo 1.100 reports promoted paths in compiler-artifact messages (they
# can be copies). This trace from the same build supplies the exact unit
# output for each promoted path, including when the unit is fresh.
OUTPUT_TRACE = "cargo::compiler::build_runner::compilation_files"
QUOTED = r'"(?:[^"\\]|\\.)*"'
PROMOTED = re.compile(rf"OutputFile \{{ path: ({QUOTED}), hardlink: Some\(({QUOTED})\)")
IMPORTS = Path("formal/imports.json")


def promoted_outputs(stderr, outputs):
    for line in stderr.splitlines(keepends=True):
        if f" {OUTPUT_TRACE}: Target filenames: " not in line:
            sys.stderr.write(line)
            continue
        for source, destination in PROMOTED.findall(line):
            source, destination = (Path(json.loads(path)) for path in (source, destination))
            outputs[destination].add(source)


def cargo(workspace, api, *args, base_revision=None, outputs=None):
    command = [os.environ.get("CARGO", "cargo"), args[0], *args[1:],
               "--manifest-path", workspace / "Cargo.toml", "--locked", "--offline"]
    env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
    if base_revision:
        target = Path(env.get("CARGO_TARGET_DIR", api / "target")).resolve()
        env["CARGO_TARGET_DIR"] = str(target / "formal-snapshots" / base_revision)
    if outputs is not None:
        env.update(CARGO_LOG=f"{OUTPUT_TRACE}=debug", CARGO_TERM_COLOR="never")
    print("cargo", *args)
    result = subprocess.run(command, cwd=api, text=True, stdout=subprocess.PIPE, env=env, timeout=600,
                            stderr=subprocess.PIPE if outputs is not None else None)
    if outputs is not None:
        promoted_outputs(result.stderr, outputs)
    if result.returncode:
        if args[0] == "build":
            for line in result.stdout.splitlines():
                diagnostic = json.loads(line).get("message", {}).get("rendered")
                if diagnostic:
                    print(diagnostic)
        result.check_returncode()
    return result.stdout


def output_paths(artifact, promoted):
    files = []
    for file in map(Path, artifact["filenames"]):
        candidates = promoted.get(file, {file})
        require(len(candidates) == 1, "BUILD-FAILED", f"Ambiguous Cargo output for {file}")
        output, = candidates
        require(output.exists(), "BUILD-FAILED", f"Missing Cargo output {output}")
        files.append(output)
    return files


def fingerprint(artifact, files, name, profiles):
    units = {file.parent for file in files}
    target = artifact["target"]
    kind = "bin" if "bin" in target["kind"] else "lib"
    detail = f"{name}: expected one Cargo fingerprint for target {target['name']}"
    require(len(units) == 1, "BUILD-FAILED", detail)
    output, = units
    unit = output.parent
    require(output.name == "out" and unit.parent.resolve() in {profile / "build" / name for profile in profiles},
            "BUILD-FAILED", detail)
    marker = unit / "fingerprint" / f"{kind}-{target['name']}"
    require(marker.is_file(), "BUILD-FAILED", detail)
    return marker


def digest(marker):
    # Cargo writes the u64 as little-endian bytes in its fingerprint marker.
    value = marker.read_text().strip() if marker.is_file() else ""
    require(re.fullmatch(r"[0-9a-f]{16}", value), "BUILD-FAILED",
            f"Invalid or missing Cargo fingerprint: {marker}")
    return int.from_bytes(bytes.fromhex(value), "little")


def replay_rustflags(flags, detail):
    # Replay active cfgs recorded for this unit. The successful Cargo build
    # already checked cfg names against the complete manifest and build script
    # inputs. A partial --check-cfg list can reject valid code during replay.
    replay = []
    pending = None
    for flag in flags:
        if pending:
            require(flag and not flag.startswith("-"), "INV-COMPILER", detail)
            if pending == "--cfg":
                replay.extend((pending, flag))
            pending = None
            continue
        option, equals, value = flag.partition("=")
        require(option in {"--cfg", "--check-cfg"} and (not equals or value), "INV-COMPILER", detail)
        if not equals:
            pending = option
        elif option == "--cfg":
            replay.append(flag)
    require(pending is None, "INV-COMPILER", detail)
    return replay


def normal_dependencies(resolve):
    normal_deps = defaultdict(set)
    for dep in resolve["deps"]:
        if any(kind["kind"] is None for kind in dep["dep_kinds"]):
            normal_deps[dep["name"]].add(dep["pkg"])
    return normal_deps


def compiler_units(package, packages, resolve, artifacts, scripts, promoted, profiles, selected_library=None):
    name = package["name"]
    package_id = package["id"]
    by_package = defaultdict(list)
    for artifact in artifacts:
        by_package[artifact["package_id"]].append(artifact)
    normal_deps = normal_dependencies(resolve)
    own_libraries = [target for target in package["targets"] if {"lib", "rlib"} & set(target["crate_types"])]
    build_scripts = defaultdict(list)
    for script in scripts:
        marker = Path(script["out_dir"]).parent / "fingerprint/run-build-script-build-script-build"
        build_scripts[marker.parents[4].resolve(), digest(marker)].append(script)

    @cache
    def libraries(dep_id, profile):
        library_files = []
        for artifact in by_package[dep_id]:
            files = output_paths(artifact, promoted)
            proc_macro = "proc-macro" in artifact["target"]["kind"]
            suffixes = {".dylib", ".so", ".dll"} if proc_macro else {".rlib"}
            outputs = [file for file in files if file.suffix in suffixes]
            if not outputs:
                continue
            marker = fingerprint(artifact, files, packages[dep_id]["name"], profiles)
            if marker.parents[4].resolve() == (profiles[0] if proc_macro else profile):
                # Keep the linkable output of this unit for compiler and proof
                # replays. Cargo can use its sibling rmeta while pipelining.
                identity = digest(marker)
                library_files.extend((identity, file, artifact) for file in outputs)
        return library_files

    for info in package["targets"]:
        if selected_library is not None and info != selected_library["target"]:
            continue
        kinds = info["kind"]
        if not any(kind in kinds for kind in ("lib", "bin", "proc-macro", "cdylib", "staticlib", "dylib", "rlib")):
            continue
        kind = "bin" if "bin" in kinds else "lib"
        require(kind == "bin" or "lib" in info["crate_types"] or "rlib" in info["crate_types"],
                "INV-COMPILER", f"{name}: unsupported crate types {info['crate_types']}")
        selected = ([selected_library] if selected_library is not None else
                    [artifact for artifact in by_package[package_id] if artifact["target"] == info])
        require(len(selected) == 1, "INV-COMPILER",
                f"{name}: Cargo did not build product target {info['name']} with default features")
        target, = selected
        files = output_paths(target, promoted)
        marker = fingerprint(target, files, name, profiles)
        profile = marker.parents[4].resolve()
        data = json.loads(marker.with_name(marker.name + ".json").read_text())
        require(json.loads(data["features"]) == target["features"], "BUILD-FAILED",
                f"{name}: mismatched Cargo features for target {info['name']}")
        deps = dict(normal_deps)
        if kind == "bin":
            for library in own_libraries:
                alias = library["name"].replace("-", "_")
                deps[alias] = deps.get(alias, set()) | {package_id}

        # The fingerprint records the active aliases of this specific rustc
        # unit. Metadata supplies package IDs, even for renamed packages.
        flag_detail = f"{name}: unsupported Cargo rustflags for target {info['name']}"
        target_args = list(replay_rustflags(data["rustflags"], flag_detail))
        script = None
        dependencies = {}
        for _, alias, _, identity in data["deps"]:
            choices = [(file, artifact) for dep_id in sorted(deps.get(alias, ()))
                       for fingerprint_id, file, artifact in libraries(dep_id, profile) if fingerprint_id == identity]
            matching_scripts = build_scripts.get((profile, identity), []) if alias == "build_script_build" else []
            detail = f"{name}: expected one Cargo artifact for target {info['name']} dependency alias {alias}"
            require(len(choices) + len(matching_scripts) == 1, "BUILD-FAILED", detail)
            if matching_scripts:
                require(script is None, "BUILD-FAILED", detail)
                script, = matching_scripts
            else:
                require(alias not in dependencies, "BUILD-FAILED", detail)
                (output, dependency), = choices
                dependencies[alias] = (output, identity, dependency)
                target_args.extend(("--extern", f"{alias}={output}"))
        require(not scripts or script is not None, "BUILD-FAILED",
                f"{name}: no matching Cargo build script for {info['name']}")
        yield info, kind, target, profile, target_args, script, dependencies


def replay_target(package, unit, args, build_dir, platform, host):
    info, kind, artifact, profile, target_args, script, _ = unit
    crate = Path(package["manifest_path"]).parent
    require(profile == build_dir / platform / "debug"
            or (profile == build_dir / "debug" and platform == host),
            "INV-COMPILER", f"{package['name']}: Cargo built an unexpected target platform for {info['name']}")
    local = args + target_args
    if profile != build_dir / "debug":
        local.extend(("--target", platform))
    local.extend(word for feature in artifact["features"] for word in ("--cfg", f"feature={json.dumps(feature)}"))
    script_env = {}
    if script is not None:
        local.extend(word for cfg in script["cfgs"] for word in ("--cfg", cfg))
        local.extend(word for path in script["linked_paths"] for word in ("-L", path))
        local.extend(word for lib in script["linked_libs"] for word in ("-l", lib))
        script_env.update(script["env"])
        script_env["OUT_DIR"] = script["out_dir"]
    script_env["CARGO_MANIFEST_DIR"] = str(crate)
    script_env["CARGO_PKG_NAME"] = package["name"]
    script_env["CARGO_PKG_VERSION"] = package["version"]
    root = Path(info["src_path"]).relative_to(crate).as_posix()
    name = info["name"].replace("-", "_")
    return Target(name, kind, root, info["edition"], local, script_env,
                  features=frozenset(artifact["features"]))


def replay_profile(target, artifact, *, imported):
    profile = artifact.get("profile")
    detail = f"{target.name}: unsupported Cargo profile for compiler replay"
    require(isinstance(profile, dict), "INV-COMPILER", detail)
    debug_assertions, overflow = profile.get("debug_assertions"), profile.get("overflow_checks")
    require(profile.get("test") is False and type(debug_assertions) is bool and type(overflow) is bool,
            "INV-COMPILER", detail)
    target.debug_assertions = debug_assertions
    target.args.extend(("-C", f"debug-assertions={'yes' if debug_assertions else 'no'}",
                        "-C", f"overflow-checks={'yes' if overflow else 'no'}"))
    if not imported:
        return
    opt, debug = profile.get("opt_level"), profile.get("debuginfo")
    require(isinstance(opt, str) and opt in {"0", "1", "2", "3", "s", "z"}
            and (type(debug) is int and debug in {0, 1, 2} or debug in ("line-directives-only", "line-tables-only")),
            "INV-COMPILER", detail)
    target.args.extend(("-C", f"opt-level={opt}", "-C", f"debuginfo={debug}"))


def import_registrations(package):
    crate = Path(package["manifest_path"]).parent
    path = crate / IMPORTS
    if not path.exists() and not path.is_symlink():
        return {}
    detail = f"{package['name']}: invalid formal/imports.json"
    require(path.is_file() and path.resolve() == path, "INPUT-FORMAT", detail)
    data = evidence_file(path, "INPUT-FORMAT", detail)
    require(isinstance(data, dict) and data.keys() == {"schema", "imports"}
            and type(data["schema"]) is int and data["schema"] == 1 and isinstance(data["imports"], list),
            "INPUT-FORMAT", detail)
    targets = {("bin" if "bin" in target["kind"] else "lib", target["name"].replace("-", "_"))
               for target in package["targets"] if {"bin", "lib", "rlib"} & set(target["crate_types"])}
    by_target = defaultdict(dict)
    identity = {"caller", "caller_kind", "alias", "package", "version", "library"}
    for index, entry in enumerate(data["imports"], 1):
        row = f"{detail}, import {index}"
        require(isinstance(entry, dict) and entry.keys() == identity | {"crate_types", "features"}
                and all(isinstance(entry[key], str) and entry[key] for key in identity),
                "INPUT-FORMAT", row)
        for key in ("crate_types", "features"):
            values = entry[key]
            require(isinstance(values, list) and all(isinstance(value, str) and value for value in values)
                    and len(set(values)) == len(values), "INPUT-FORMAT", f"{row}: invalid {key}")
        selector = (entry["caller_kind"], entry["caller"])
        alias = entry["alias"]
        require(selector in targets and alias not in by_target[selector], "INPUT-FORMAT",
                f"{row}: unknown caller target or duplicate dependency alias")
        by_target[selector][alias] = entry
    return by_target


def locked_workspace(workspace, api, name, *, base_revision=None):
    env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
    version = subprocess.check_output(["rustc", "-vV"], cwd=api, env=env, text=True, timeout=30)
    host = next(s.removeprefix("host: ") for s in version.splitlines() if s.startswith("host: "))
    configured = os.environ.get("CARGO_BUILD_TARGET") or host
    platform = host if configured == "host-tuple" else configured
    require(re.fullmatch(r"[A-Za-z0-9_-]+", platform), "INV-COMPILER",
            f"{name}: Cargo inventory requires a single built-in target triple")
    metadata = json.loads(cargo(workspace, api, "metadata", "--format-version", "1",
                                "--filter-platform", platform, base_revision=base_revision))
    return metadata, host, platform


def import_edges(packages, workspace, api, *, base_revision=None):
    """Find consumers through declared imports and locked normal dependency aliases."""
    registered = {name: imports for name, package in packages.items()
                  if (imports := import_registrations(package))}
    if not registered:
        return
    metadata, _, _ = locked_workspace(workspace, api, "workspace", base_revision=base_revision)
    names = {package["id"]: name for name, package in packages.items()}
    require(names.keys() == set(metadata["workspace_members"])
            and Path(metadata["workspace_root"]).resolve() == workspace.resolve(),
            "INV-COMPILER", "Cargo did not load the registered workspace for proof imports")
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    for caller, imports in registered.items():
        aliases = normal_dependencies(nodes[packages[caller]["id"]])
        for registrations in imports.values():
            for alias, entry in registrations.items():
                producers = {names[package_id] for package_id in aliases[alias] & names.keys()}
                # If a declaration conflicts with resolution, either producer
                # can bring the caller into the exact-unit check that refuses it.
                producers.add(entry["package"])
                for producer in (producers & packages.keys()) - {caller}:
                    yield producer, caller


def build(member, workspace, api, *, base_revision=None):
    package_name = member["name"]
    package_id = member["id"]
    metadata, host, platform = locked_workspace(workspace, api, package_name, base_revision=base_revision)
    packages = {p["id"]: p for p in metadata["packages"]}
    package = packages.get(package_id)
    require(package is not None and package_id in metadata["workspace_members"]
            and Path(metadata["workspace_root"]).resolve() == workspace.resolve(),
            "INV-COMPILER", f"{package_name}: Cargo did not load the registered workspace member")
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    promoted = defaultdict(set)
    stream = cargo(workspace, api, "build", "-p", package_id, "--message-format=json",
                   base_revision=base_revision, outputs=promoted)
    messages = [json.loads(line) for line in stream.splitlines()]
    require([m["success"] for m in messages if m["reason"] == "build-finished"] == [True], "BUILD-FAILED",
            f"{package_name}: missing successful Cargo build receipt")
    artifacts = [m for m in messages if m["reason"] == "compiler-artifact"]
    scripts = [m for m in messages if m["reason"] == "build-script-executed"]
    dirs = {file.parent for artifact in artifacts for file in output_paths(artifact, promoted)
            if file.suffix in {".rlib", ".rmeta", ".dylib", ".so", ".dll"}}
    args = [word for directory in sorted(dirs) for word in ("-L", f"dependency={directory}")]
    build_dir = Path(metadata["build_directory"]).resolve()
    profiles = (build_dir / "debug", build_dir / platform / "debug")
    members = set(metadata["workspace_members"])

    @cache
    def registrations(package_id):
        return import_registrations(packages[package_id])

    def targets_for(current, library=None):
        current_id = current["id"]
        own_scripts = [s for s in scripts if s["package_id"] == current_id]
        for unit in compiler_units(current, packages, nodes[current_id], artifacts, own_scripts,
                                   promoted, profiles, library):
            target = replay_target(current, unit, args, build_dir, platform, host)
            if target.kind == "lib":
                libraries = {file.resolve() for file in output_paths(unit[2], promoted)
                             if file.suffix == ".rlib"}
            else:
                libraries = {file.resolve() for file, _, artifact in unit[-1].values()
                             if artifact["package_id"] == current_id and file.suffix == ".rlib"}
            require(len(libraries) <= 1, "BUILD-FAILED",
                    f"{current['name']}: ambiguous same-package library for target {target.name}")
            target.library_unit = next(iter(libraries), None)
            for alias, entry in registrations(current_id).get((target.kind, target.name), {}).items():
                detail = f"{current['name']} {target.kind} {target.name}: proof import alias {alias!r}"
                edge = unit[-1].get(alias)
                require(edge is not None, "BUILD-FAILED", f"{detail} is absent from the locked Cargo target")
                output, identity, artifact = edge
                dep_id = artifact["package_id"]
                require(dep_id in members and dep_id != current_id and output.suffix == ".rlib",
                        "BUILD-FAILED", f"{detail} needs a normal workspace library dependency")
                dependency = packages[dep_id]
                crate = Path(dependency["manifest_path"]).parent
                library_info = artifact["target"]
                require(library_info in dependency["targets"]
                        and artifact["manifest_path"] == dependency["manifest_path"]
                        and crate == crate.resolve() and crate.is_relative_to(workspace.resolve()),
                        "BUILD-FAILED", f"{detail} has a mismatched Cargo source")
                require((dependency["name"], dependency["version"], library_info["name"])
                        == (entry["package"], entry["version"], entry["library"])
                        and set(library_info["crate_types"]) == set(entry["crate_types"])
                        and set(artifact["features"]) == set(entry["features"]),
                        "BUILD-FAILED", f"{detail} does not match the locked package, library, crate types or features")
                # Reuse the exact library unit selected by this caller's
                # fingerprint. A second build could activate other features.
                producer, = targets_for(dependency, artifact)
                target.proof_dependencies[alias] = ProofDependency(
                    dep_id, crate, output, identity, tuple(artifact["features"]), producer)
            replay_profile(target, unit[2], imported=library is not None or bool(target.proof_dependencies))
            yield target

    targets = list(targets_for(package))
    require(targets, "INV-COMPILER", f"{package_name}: no supported product target")
    return targets
