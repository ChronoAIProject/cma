"""Run a selected crate's Verus obligations, clients and controls."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from tool_pins import RUST, RUSTDOC_JSON, VERSION as TOOL_VERSION

from audit import CLAIM, OPEN, audit, require, result_names, success_names
from evidence_json import evidence_json
from generate import confirmed
from inventory import Inventory, compile_inventory, conditions
from controls import assertions, prepare, witness
from refusals import Refusal
from verus_release import executable

VERSION = TOOL_VERSION["verus"]

FLAGS = ["--no-cheating",
         "--rlimit", "40", "--multiple-errors", "6", "--time-expanded", "--output-json"]


# Only actual proof obligations may accompany the expected failure. The
# pinned verifier also emits uncoded errors when a solver exhausts its budget.
OBLIGATION_ERRORS = {
    "assertion failed", "precondition not satisfied", "postcondition not satisfied",
    "requires not satisfied",
    "Call to non-static function fails to satisfy `callee.requires(args)`",
    "unable to prove post-condition of closure", "possible arithmetic underflow/overflow",
    "invariant not satisfied before loop", "invariant not satisfied at end of loop body",
    "loop invariant not satisfied", "decreases not satisfied at end of loop",
}
CONTROL_ERROR = "PROOF-NEG-NOT-REJECTED"
INCONCLUSIVE = re.compile(r"resource limit|rlimit|timed? out|timeout|out of memory|solver returned unknown", re.I)
CONTEXT_LEVELS = ("note", "warning", "help")


def conclusive_message(item):
    message = item["message"]
    # These rustc lint messages quote source identifiers.
    if item["level"] == "warning" and (
            re.fullmatch(r"unused (?:variable|import): `[^`\n]+`", message) or
            re.fullmatch(r"function `[^`\n]+` is never used", message)):
        return True
    if item["level"] == "help" and re.fullmatch(
            r"if this is intentional, prefix it with an underscore: `[^`\n]+`", message):
        return True
    return not INCONCLUSIVE.search(message)


def conclusive_children(children):
    return isinstance(children, list) and all(
        isinstance(child, dict) and child.get("level") in CONTEXT_LEVELS and
        isinstance(child.get("message"), str) and conclusive_message(child) and
        conclusive_children(child.get("children", [])) for child in children
    )


def control_diagnostics(stderr, expect):
    message, sites = expect
    found = set()
    count = 0
    warnings = 0
    complete = False
    for line in stderr.split("\n"):
        line = line.removesuffix("\r")
        if not line.strip():
            continue
        require(not complete, CONTROL_ERROR, f"output after abort summary: {line}")
        # This Verus release traces a failed standard-library precondition
        # outside the rustc JSON stream.
        if re.fullmatch(
                r'\[rust_verify/src/verifier\.rs:129:17\] &(note = "failed precondition"|sp\.as_string = "[^"]+:[0-9]+:[0-9]+: [0-9]+:[0-9]+ \(#[0-9]+\)")', line):
            continue
        item = evidence_json(line, CONTROL_ERROR, f"unexpected verifier output: {line}")
        require(isinstance(item, dict) and item.get("$message_type") == "diagnostic" and
                item.get("level") in (*CONTEXT_LEVELS, "error") and
                isinstance(item.get("message"), str), CONTROL_ERROR, f"invalid diagnostic: {line}")
        text = item["message"]
        require(conclusive_message(item) and conclusive_children(item.get("children", [])),
                CONTROL_ERROR, f"inconclusive verifier result: {line}")
        if item["level"] != "error":
            if item["level"] == "warning":
                warnings += 1
            continue
        require(item.get("code") is None, CONTROL_ERROR, f"unexpected error: {line}")
        trailer = f"aborting due to {count} previous error" + ("s" if count != 1 else "")
        if warnings:
            trailer += f"; {warnings} warning" + ("s" if warnings != 1 else "") + " emitted"
        require(isinstance(item.get("spans"), list), CONTROL_ERROR, f"missing spans: {line}")
        if text == trailer and not item["spans"]:
            complete = True
            continue
        require(all(isinstance(span, dict) and isinstance(span.get("file_name"), str) and
                    type(span.get("line_start")) is int and type(span.get("is_primary")) is bool
                    for span in item["spans"]), CONTROL_ERROR, f"invalid span: {line}")
        primary = {(span["file_name"], span["line_start"]) for span in item["spans"] if span["is_primary"]}
        require(text in OBLIGATION_ERRORS and primary, CONTROL_ERROR, f"unexpected failure: {line}")
        count += 1
        if text == message:
            found.update(primary)
    require(complete and sites and sites <= found, CONTROL_ERROR,
            f"expected {expect}, found {found} in {count} errors\n{stderr}")
    return count


def control_summary(result, summary, count):
    try:
        modules = result["times-ms"]["smt"]["smt-run-module-times"]
    except (KeyError, TypeError) as error:
        raise Refusal(CONTROL_ERROR, f"invalid control function breakdown: {error}") from None
    require(isinstance(modules, list), CONTROL_ERROR, "invalid control module list")
    paths = set()
    failed = 0
    for module in modules:
        require(isinstance(module, dict) and isinstance(module.get("function-breakdown"), list),
                CONTROL_ERROR, "missing control function breakdown")
        for function in module["function-breakdown"]:
            require(isinstance(function, dict) and isinstance(function.get("def-path"), str) and
                    function["def-path"].strip() and type(function.get("success")) is bool,
                    CONTROL_ERROR, "invalid function in control breakdown")
            path = function["def-path"]
            require(path not in paths, CONTROL_ERROR, f"duplicate function in control breakdown: {path}")
            paths.add(path)
            if not function["success"]:
                failed += 1
    # A function can have several failing proof obligations and an obligation
    # may emit several separate diagnostics.
    require(isinstance(summary, dict) and summary.get("is-verifying-entire-crate") is True and
            summary.get("encountered-error") is True and summary.get("success") is False and
            summary.get("encountered-vir-error") is False and type(summary.get("errors")) is int and
            0 < failed <= summary["errors"] <= count,
            CONTROL_ERROR, f"incomplete control verification: {summary}")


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
        if proc.returncode != 1:
            raise Refusal(CONTROL_ERROR, f"wrong control exit {proc.returncode}\n{proc.stderr}",
                          tool_failure=proc.returncode != 0)
        count = control_diagnostics(proc.stderr, expect)
        result = evidence_json(proc.stdout, CONTROL_ERROR, "invalid control verification JSON")
    else:
        if proc.returncode:
            raise Refusal("PROOF-FAILED", proc.stderr or proc.stdout, tool_failure=proc.returncode != 1)
        result = json.loads(proc.stdout)
    try:
        version = result["verus"]["version"]
        summary = result["verification-results"]
    except (KeyError, TypeError) as error:
        if expect:
            raise Refusal(CONTROL_ERROR, f"invalid control verification output: {error}") from None
        raise
    if expect:
        require(isinstance(version, str) and version.strip(), CONTROL_ERROR, "invalid control verifier version")
    require(version == VERSION, "TOOL-PIN", "unexpected Verus build")
    if expect:
        control_summary(result, summary, count)
    elif not inspect:
        success_names(result)
    return result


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
        combined.derived_targets[target.prefix] = inventory.derived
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
    for name in sorted(success_names(result, inventory).intersection(fn.proof_name for fn in inventory.functions.values()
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
    whole = success_names(linked, inventory)
    require({"client::" + name for name in selectors} <= whole, "PROOF-CLIENT",
            "unverified linked client")
    for name in rules:
        require(inventory.functions[name].proof_name in whole, "PROOF-MISSING", "missing linked function " + name)


def negative(crate, deps, prepared, inventory, selected=None):
    controls, patches, claims = prepared
    for key, group in sorted(controls.items()):
        if selected is not None and key not in selected:
            continue
        claim = claims[key]
        target = inventory.functions[group[0]["function"]].target
        require(target in deps and all(inventory.functions[row["function"]].target is target for row in group),
                "PROOF-CONTROLS", f"Control {key} must belong to one Cargo target")
        local = Inventory({name: fn for name, fn in inventory.functions.items() if fn.target is target})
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
                failed = result_names(result, local, success=False)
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
                     Inventory(functions, inventory.derived_targets[target.prefix], inventory.specs), local_claims)
