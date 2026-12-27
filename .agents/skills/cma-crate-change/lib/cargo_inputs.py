"""Resolve product targets and their compiler inputs from locked Cargo output."""
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import subprocess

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


def cargo(workspace, api, *args, base_revision=None):
    command = [os.environ.get("CARGO", "cargo"), args[0], *args[1:],
               "--manifest-path", workspace / "Cargo.toml", "--locked", "--offline"]
    env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
    if base_revision:
        target = Path(env.get("CARGO_TARGET_DIR", api / "target")).resolve()
        env["CARGO_TARGET_DIR"] = str(target / "formal-snapshots" / base_revision)
    print("cargo", *args)
    result = subprocess.run(command, cwd=api, text=True, stdout=subprocess.PIPE, env=env, timeout=600)
    if result.returncode:
        if args[0] == "build":
            for line in result.stdout.splitlines():
                diagnostic = json.loads(line).get("message", {}).get("rendered")
                if diagnostic:
                    print(diagnostic)
        result.check_returncode()
    return result.stdout


def build(member, workspace, api, *, base_revision=None):
    crate = Path(member["manifest_path"]).parent
    package_id = member["id"]
    env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
    version = subprocess.check_output(["rustc", "-vV"], cwd=api, env=env, text=True, timeout=30)
    host = next(s.removeprefix("host: ") for s in version.splitlines() if s.startswith("host: "))
    metadata = json.loads(cargo(workspace, api, "metadata", "--format-version", "1",
                                "--filter-platform", host, base_revision=base_revision))
    package = next((p for p in metadata["packages"] if p["id"] == package_id), None)
    require(package is not None and package_id in metadata["workspace_members"]
            and Path(metadata["workspace_root"]).resolve() == workspace.resolve(),
            "INV-COMPILER", f"{crate.name}: Cargo did not load the registered workspace member")
    resolve = next(n for n in metadata["resolve"]["nodes"] if n["id"] == package_id)
    stream = cargo(workspace, api, "build", "-p", package_id, "--message-format=json",
                   base_revision=base_revision)
    messages = [json.loads(line) for line in stream.splitlines()]
    artifacts = [m for m in messages if m["reason"] == "compiler-artifact"]
    scripts = [m for m in messages if m["reason"] == "build-script-executed" and m["package_id"] == package_id]
    dirs = {Path(file).parent for m in artifacts for file in m["filenames"]
            if file.endswith((".rlib", ".rmeta", ".dylib", ".so", ".dll"))}
    args = [word for directory in sorted(dirs) for word in ("-L", f"dependency={directory}")]
    script_env = {}
    for script in scripts:
        args.extend(word for cfg in script["cfgs"] for word in ("--cfg", cfg))
        args.extend(word for path in script["linked_paths"] for word in ("-L", path))
        args.extend(word for lib in script["linked_libs"] for word in ("-l", lib))
        script_env.update(script["env"])
        script_env["OUT_DIR"] = script["out_dir"]
    script_env["CARGO_MANIFEST_DIR"] = str(crate)
    script_env["CARGO_PKG_NAME"] = package["name"]
    script_env["CARGO_PKG_VERSION"] = package["version"]

    def extern(dep_id, alias):
        libraries = {file for m in artifacts if m["package_id"] == dep_id
                     for file in m["filenames"]
                     if file.endswith(".rlib") or ("proc-macro" in m["target"]["kind"]
                                                   and file.endswith((".dylib", ".so", ".dll")))}
        # A package can also build a proc macro for statements expanded in the
        # host compiler. Cargo's dependency alias is separate from its name.
        require(len(libraries) == 1, "BUILD-FAILED",
                f"{crate.name}: expected one library artifact for dependency alias {alias}")
        return ["--extern", f"{alias}={libraries.pop()}"]

    for dep in resolve["deps"]:
        if any(k["kind"] is None for k in dep["dep_kinds"]):
            args += extern(dep["pkg"], dep["name"])
    targets = []
    for info in package["targets"]:
        kinds = info["kind"]
        if not any(kind in kinds for kind in ("lib", "bin", "proc-macro", "cdylib", "staticlib", "dylib", "rlib")):
            continue
        kind = "bin" if "bin" in kinds else "lib"
        require(kind == "bin" or "lib" in info["crate_types"] or "rlib" in info["crate_types"],
                "INV-COMPILER", f"{crate.name}: unsupported crate types {info['crate_types']}")
        selected = [m for m in artifacts if m["package_id"] == package_id and m["target"] == info]
        require(len(selected) == 1, "INV-COMPILER",
                f"{crate.name}: Cargo did not build product target {info['name']} with default features")
        local = args + [word for feature in selected[0]["features"]
                        for word in ("--cfg", f"feature={json.dumps(feature)}")]
        if kind == "bin" and any("lib" in t["kind"] for t in package["targets"]):
            library, = [t for t in package["targets"] if "lib" in t["kind"]]
            local += extern(package_id, library["name"].replace("-", "_"))
        root = Path(info["src_path"]).relative_to(crate).as_posix()
        name = info["name"].replace("-", "_")
        targets.append(Target(name, kind, root, info["edition"], local, script_env))
    require(targets, "INV-COMPILER", f"{crate.name}: no supported product target")
    return targets
