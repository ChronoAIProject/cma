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
from tool_pins import RUST


@dataclass
class Target:
    name: str
    kind: str
    root: str
    edition: str
    args: list = field(default_factory=list)
    env: dict = field(default_factory=dict)

    @property
    def prefix(self):
        return "" if self.kind == "lib" else f"bin::{self.name}::"

    @property
    def compiler_args(self):
        return ["--crate-type", self.kind, "--edition", self.edition, "--crate-name", self.name, *self.args]


# Cargo 1.100 reports promoted paths in compiler-artifact messages (they
# can be copies). This trace from the same build supplies the exact unit
# output for each promoted path, including when the unit is fresh.
OUTPUT_TRACE = "cargo::compiler::build_runner::compilation_files"
QUOTED = r'"(?:[^"\\]|\\.)*"'
PROMOTED = re.compile(rf"OutputFile \{{ path: ({QUOTED}), hardlink: Some\(({QUOTED})\)")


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


def compiler_units(package, packages, resolve, artifacts, scripts, promoted, profiles):
    name = package["name"]
    package_id = package["id"]
    by_package = defaultdict(list)
    for artifact in artifacts:
        by_package[artifact["package_id"]].append(artifact)
    normal_deps = defaultdict(set)
    for dep in resolve["deps"]:
        if any(kind["kind"] is None for kind in dep["dep_kinds"]):
            normal_deps[dep["name"]].add(dep["pkg"])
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
                library_files.extend((identity, file) for file in outputs)
        return library_files

    for info in package["targets"]:
        kinds = info["kind"]
        if not any(kind in kinds for kind in ("lib", "bin", "proc-macro", "cdylib", "staticlib", "dylib", "rlib")):
            continue
        kind = "bin" if "bin" in kinds else "lib"
        require(kind == "bin" or "lib" in info["crate_types"] or "rlib" in info["crate_types"],
                "INV-COMPILER", f"{name}: unsupported crate types {info['crate_types']}")
        selected = [artifact for artifact in by_package[package_id] if artifact["target"] == info]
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
        seen = set()
        for _, alias, _, identity in data["deps"]:
            choices = [file for dep_id in sorted(deps.get(alias, ()))
                       for fingerprint_id, file in libraries(dep_id, profile) if fingerprint_id == identity]
            matching_scripts = build_scripts.get((profile, identity), []) if alias == "build_script_build" else []
            detail = f"{name}: expected one Cargo artifact for target {info['name']} dependency alias {alias}"
            require(len(choices) + len(matching_scripts) == 1, "BUILD-FAILED", detail)
            if matching_scripts:
                require(script is None, "BUILD-FAILED", detail)
                script, = matching_scripts
            else:
                require(alias not in seen, "BUILD-FAILED", detail)
                output, = choices
                target_args.extend(("--extern", f"{alias}={output}"))
                seen.add(alias)
        require(not scripts or script is not None, "BUILD-FAILED",
                f"{name}: no matching Cargo build script for {info['name']}")
        yield info, kind, target, profile, target_args, script


def build(member, workspace, api, *, base_revision=None):
    crate = Path(member["manifest_path"]).parent
    package_name = member["name"]
    package_id = member["id"]
    env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
    version = subprocess.check_output(["rustc", "-vV"], cwd=api, env=env, text=True, timeout=30)
    host = next(s.removeprefix("host: ") for s in version.splitlines() if s.startswith("host: "))
    configured = os.environ.get("CARGO_BUILD_TARGET") or host
    platform = host if configured == "host-tuple" else configured
    require(re.fullmatch(r"[A-Za-z0-9_-]+", platform), "INV-COMPILER",
            f"{package_name}: Cargo inventory requires a single built-in target triple")
    metadata = json.loads(cargo(workspace, api, "metadata", "--format-version", "1",
                                "--filter-platform", platform, base_revision=base_revision))
    packages = {p["id"]: p for p in metadata["packages"]}
    package = packages.get(package_id)
    require(package is not None and package_id in metadata["workspace_members"]
            and Path(metadata["workspace_root"]).resolve() == workspace.resolve(),
            "INV-COMPILER", f"{package_name}: Cargo did not load the registered workspace member")
    resolve = next(n for n in metadata["resolve"]["nodes"] if n["id"] == package_id)
    promoted = defaultdict(set)
    stream = cargo(workspace, api, "build", "-p", package_id, "--message-format=json",
                   base_revision=base_revision, outputs=promoted)
    messages = [json.loads(line) for line in stream.splitlines()]
    require([m["success"] for m in messages if m["reason"] == "build-finished"] == [True], "BUILD-FAILED",
            f"{package_name}: missing successful Cargo build receipt")
    artifacts = [m for m in messages if m["reason"] == "compiler-artifact"]
    scripts = [m for m in messages if m["reason"] == "build-script-executed" and m["package_id"] == package_id]
    dirs = {file.parent for artifact in artifacts for file in output_paths(artifact, promoted)
            if file.suffix in {".rlib", ".rmeta", ".dylib", ".so", ".dll"}}
    args = [word for directory in sorted(dirs) for word in ("-L", f"dependency={directory}")]
    build_dir = Path(metadata["build_directory"]).resolve()
    profiles = (build_dir / "debug", build_dir / platform / "debug")
    targets = []
    for info, kind, artifact, profile, target_args, script in compiler_units(
            package, packages, resolve, artifacts, scripts, promoted, profiles):
        require(profile == build_dir / platform / "debug"
                or (profile == build_dir / "debug" and platform == host),
                "INV-COMPILER", f"{package_name}: Cargo built an unexpected target platform for {info['name']}")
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
        targets.append(Target(name, kind, root, info["edition"], local, script_env))
    require(targets, "INV-COMPILER", f"{package_name}: no supported product target")
    return targets
