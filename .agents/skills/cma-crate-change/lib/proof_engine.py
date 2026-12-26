"""Run a selected crate's Verus obligations, clients and controls."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from tool_pins import RUST, RUSTDOC_JSON, VERSION as TOOL_VERSION

from audit import CLAIM, OPEN, audit, canonical, require, success_names
from generate import confirmed
from inventory import Inventory, compile_inventory, conditions
from controls import assertions, prepare, witness
from cargo_inputs import build as cargo_build
from verus_release import executable

VERSION = TOOL_VERSION["verus"]

API = Path(__file__).resolve().parents[4] / "api"
FLAGS = ["--no-cheating",
         "--rlimit", "40", "--multiple-errors", "6", "--time-expanded", "--output-json"]


def build(crate, base_revision=None):
    return cargo_build(crate, API, base_revision=base_revision)


def run(work, params, expect=None, inspect=False, extra_env=None):
    verifier = executable()
    require(verifier.is_file(), "TOOL-PIN", "Run setup to install the pinned Verus executable")
    cmd = [verifier, *FLAGS, *params]
    if expect:
        cmd += ["--", "--error-format=json"]
    env = dict(os.environ, **(extra_env or {}))
    env["RUSTUP_TOOLCHAIN"] = RUST["proof"]
    env.setdefault("VERUS_Z3_PATH", str(verifier.with_name("z3")))
    proc = subprocess.run(cmd, cwd=work, text=True, capture_output=True, timeout=180, env=env)
    if expect:
        message, sites = expect
        errors = [json.loads(line) for line in proc.stderr.splitlines() if line.startswith("{")]
        found = {(span["file_name"], span["line_start"]) for error in errors
                 if error["message"] == message and error["level"] == "error"
                 for span in error["spans"] if span["is_primary"]}
        require(proc.returncode == 1 and sites <= found and not any(e.get("code") for e in errors
                if e.get("level") == "error"), "PROOF-NEG-NOT-REJECTED", f"wrong control failure {expect}, found {found}\n{proc.stderr}")
    else:
        require(proc.returncode == 0, "PROOF-FAILED", proc.stderr or proc.stdout)
    result = json.loads(proc.stdout)
    require(result["verus"]["version"] == VERSION, "TOOL-PIN", "unexpected Verus build")
    summary = result["verification-results"]
    if expect:
        require(summary["errors"] > 0 and not summary["encountered-vir-error"], "PROOF-NEG-NOT-REJECTED", "no proof failure")
    elif not inspect:
        success_names(result)
    return result


def library(crate, deps):
    return ["--crate-type", "lib", "--edition", "2021", "--crate-name",
            crate.name.replace("-", "_"), *deps, "src/lib.rs"]


def link_client(crate, work, target):
    root = work / target.root
    alias = f"extern crate self as {target.name};\n" if target.kind == "lib" else ""
    with root.open("a") as stream:
        stream.write(f'\n{alias}#[path = "client.rs"]\nmod client;\n')
    for path in (crate / "formal/client").rglob("*.rs"):
        if path.name == "open.rs":
            continue
        destination = root.parent / path.relative_to(crate / "formal/client")
        require(not destination.exists(), "PROOF-CLIENT", f"client would replace product source {destination.name}")
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, destination)


def inspect(crate, targets, with_verus=True):
    combined = Inventory()
    for target in targets:
        inventory = compile_inventory(crate, target)
        if with_verus:
            with tempfile.TemporaryDirectory() as directory:
                run(crate, [*target.compiler_args, target.root, "--no-verify", "--log", "vir", "--log-dir", directory],
                    inspect=True, extra_env=target.env)
                conditions(crate / "src", inventory, (Path(directory) / "crate.vir").read_text(), target.name)
        for name, function in inventory.functions.items():
            function.proof_name = function.proof_name or name
            function.target = target
            identity = target.prefix + name
            require(identity not in combined.functions, "INV-COMPILER", f"Duplicate compiler identity {identity}")
            combined.functions[identity] = function
        for name, spec in inventory.specs.items():
            previous = combined.specs.get(name)
            require(not previous or previous == spec, "INV-COMPILER", "ambiguous specification " + name)
            combined.specs[name] = spec
        combined.derived.update(inventory.derived)
        combined.derived_targets[target.name] = inventory.derived
    return combined


def copy_sources(crate, work, target):
    shutil.copytree(crate / "src", work / "src", dirs_exist_ok=True)
    path = Path(target.root)
    if path.parts[0] != "src":
        subtree = path.parent
        if subtree == Path("."):
            shutil.copyfile(crate / path, work / path)
        else:
            shutil.copytree(crate / subtree, work / subtree, dirs_exist_ok=True)


def baseline(crate, work, target, rows, rules, opened, inventory, claims):
    copy_sources(crate, work, target)
    params = [*target.compiler_args, target.root]
    exported = ["--export", "product.vir", "--compile"] if target.kind == "lib" else []
    result = run(work, [*params, *exported], extra_env=target.env)
    print("whole crate", target.name, result["verification-results"])
    for name in sorted(success_names(result).intersection(fn.proof_name for fn in inventory.functions.values()
                                                          if fn.statement)):
        print("verified exec", name)
    audit(inventory, rows, result)
    confirmed(rows, result, inventory)
    selectors = {claim.client for claim in claims.values()}
    if not selectors:
        return
    if target.kind == "lib":
        name = target.name
        external = ["--crate-type", "lib", "--edition", target.edition, "--crate-name", "formal_consumer",
                    *target.args, "--extern", f"{name}=lib{name}.rlib",
                    "--import", f"{name}=product.vir", str(crate / "formal/client/client.rs")]
        clients = run(work, external, extra_env=target.env)
        print("external client", clients["verification-results"])
        separate = success_names(clients)
        require(selectors <= separate, "PROOF-CLIENT", f"unverified external clients {sorted(selectors - separate)}")
    link_client(crate, work, target)
    linked = run(work, params, extra_env=target.env)
    print("whole crate with client", linked["verification-results"])
    whole = success_names(linked)
    require({"client::" + name for name in selectors} <= whole, "PROOF-CLIENT",
            "unverified linked client")
    for name in rules:
        require(inventory.functions[name].proof_name in whole, "PROOF-MISSING", "missing linked function " + name)


def failing_names(result):
    return {canonical(f["def-path"]) for m in result["times-ms"]["smt"]["smt-run-module-times"]
            for f in m.get("function-breakdown", []) if not f["success"]}


def negative(crate, deps, prepared, inventory, selected=None):
    controls, patches, claims = prepared
    for key, group in sorted(controls.items()):
        if selected is not None and key not in selected:
            continue
        claim = claims[key]
        target, = {inventory.functions[r["function"]].target.name for r in group}
        target = next(t for t in deps if t.name == target and
                      t.kind == inventory.functions[group[0]["function"]].target.kind)
        opened = (key, "open") in patches
        kinds = ("definition",) if claim.scope == "definition" else (
            ("open", "body", "definition") if opened else ("body", "definition"))
        for kind in kinds:
            with tempfile.TemporaryDirectory() as directory:
                work = Path(directory)
                copy_sources(crate, work, target)
                rel, changed, sites = patches[key, kind]
                if opened and kind == "body":
                    witness(crate, work, target, key, False)
                    shutil.copyfile(crate / target.root, work / target.root)
                    (work / "src" / rel).write_text(changed)
                    witness(crate, work, target, key, True)
                    print("open body differs on executable example", key)
                    continue
                (work / "src" / rel).write_text(changed)
                if kind == "definition":
                    link_client(crate, work, target)
                    message = "assertion failed"
                    targets = {"client::" + claim.client}
                    if Path(target.root).parent != Path("src"):
                        sites = {(str(Path(target.root).parent / Path(file).relative_to("src")), line)
                                 for file, line in sites}
                else:
                    message = ("unable to prove post-condition of closure" if claim.scope == "closure"
                               else "postcondition not satisfied")
                    targets = {inventory.functions[r["function"]].proof_name for r in group}
                result = run(work, [*target.compiler_args, target.root], (message, sites), extra_env=target.env)
                failed = failing_names(result)
                require(targets <= failed and (kind != "open" or targets == failed),
                        "PROOF-NEG-NOT-REJECTED", f"{key}-{kind}: expected {targets} among {failed}")
                if kind == "open":
                    print("open postcondition", group[0]["function"])
                else:
                    print("rejected", f"{key}-{kind}.patch", ", ".join(sorted(failed)))


def verify(crate, rows, deps, inventory, claims):
    if any(row["status"] in (CLAIM, OPEN) and inventory.functions[row["function"]].target.kind == "bin"
           for row in rows):
        require(False, "PROOF-CLIENT", "binary proofs need an external client through a library target")
    for target in deps:
        functions = {name: fn for name, fn in inventory.functions.items() if fn.target is target}
        target_rows = [row for row in rows if row["function"] in functions]
        rules = {row["function"]: row for row in target_rows if row["status"] == CLAIM}
        opened = {row["function"]: row for row in target_rows if row["status"] == OPEN}
        keys = {row["control"] for row in [*rules.values(), *opened.values()]}
        local_claims = {key: claim for key, claim in claims.items() if key in keys or claim.owner in functions}
        with tempfile.TemporaryDirectory() as tmp:
            baseline(crate, Path(tmp), target, target_rows, rules, opened,
                     Inventory(functions, inventory.derived_targets[target.name], inventory.specs), local_claims)
