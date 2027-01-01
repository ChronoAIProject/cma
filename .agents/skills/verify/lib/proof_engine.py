"""Run a selected crate's Verus obligations, clients and controls."""
from collections import Counter
from contextlib import ExitStack, contextmanager, nullcontext
from dataclasses import replace
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from tool_pins import RUST, RUSTDOC_JSON, VERSION as TOOL_VERSION

from audit import CLAIM, OPEN, audit, check_body, require, result_names, success_names
from evidence_json import evidence_json
from generate import compare, confirmed, generate
from inventory import Inventory, compile_inventory, conditions, source_annotations
from controls import assertions, prepare, witness
from refusals import Refusal, collect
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


def verified_export(dependency, work, replay, *, refresh=None):
    """Check the producer's registered library in the caller's Cargo configuration."""
    crate = dependency.crate
    target = dependency.target
    package = target.env["CARGO_PKG_NAME"]
    check_body(crate / "src", crate / "formal/client")
    inventory = inspect_unit(crate, target, replay)
    rows = generate(crate, inventory, package_name=package)
    audit(inventory, rows)
    prepared = prepare(crate, rows, inventory)
    claims = prepared[2]
    require(claims and any(row["status"] == CLAIM for row in rows), "PROOF-MISSING",
            f"{package}: no registered production proof to import")
    rules = {row["function"]: row for row in rows if row["status"] == CLAIM}
    opened = {row["function"]: row for row in rows if row["status"] == OPEN}
    baseline(crate, work, replay, rows, rules, opened, inventory, claims)
    check_controls(crate, [target], prepared, inventory, None, {id(target): replay})
    writable = refresh is not None and refresh.writable(dependency)
    if not writable:
        compare(crate, rows, package_name=package, root=crate)
    library, vir = work / f"lib{target.name}.rlib", work / "product.vir"
    require(all(path.is_file() and not path.is_symlink() and path.stat().st_size for path in (library, vir)),
            "PROOF-MISSING", f"{package}: missing verified library or export")
    if writable:
        refresh.record_export(dependency, rows)
    return library, vir


@contextmanager
def proof_inputs(target, *, refresh=None):
    """Keep rustc on Cargo products. Only Verus sees the paired, temporary exports."""
    with ExitStack() as stack:
        replay, _ = prepare_proof_inputs(target, stack, refresh=refresh)
        yield replay


def prepare_proof_inputs(target, stack, *, refresh=None, diagnostic_export=None):
    if not target.proof_dependencies:
        return target, []
    args = target.args.copy()
    names = {target.name}
    search_dirs = []
    for alias, dependency in target.proof_dependencies.items():
        producer = dependency.target
        extern = f"{alias}={dependency.output}"
        positions = [i for i in range(1, len(args)) if args[i - 1] == "--extern" and args[i] == extern]
        require(len(positions) == 1 and producer.kind == "lib" and producer.name not in names,
                "BUILD-FAILED", f"{target.name}: ambiguous proof input for dependency alias {alias}")
        require(producer.platform == target.platform, "BUILD-FAILED",
                f"{target.name}: target platform differs for proof dependency alias {alias}")
        dependency.check(alias)
        names.add(producer.name)
        work = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        replay, nested_dirs = prepare_proof_inputs(producer, stack, refresh=refresh,
                                                   diagnostic_export=diagnostic_export)
        print("proof dependency", dependency.package_id, "alias", alias, "library", producer.name,
              "root", producer.root, "features", dependency.features, "fingerprint", dependency.fingerprint)
        if diagnostic_export is not None:
            library, vir = diagnostic_export(dependency, work, replay)
        elif refresh is None:
            library, vir = verified_export(dependency, work, replay)
        else:
            library, vir = verified_export(dependency, work, replay, refresh=refresh)
        args[positions[0]] = f"{alias}={library}"
        args.extend(("--import", f"{producer.name}={vir}"))
        search_dirs.extend((library.parent, *nested_dirs))
    # Loading an exported rlib requires the exact rlibs it was built against.
    # Only direct registrations supply externs and Verus imports.
    args.extend(word for directory in search_dirs for word in ("-L", f"dependency={directory}"))
    return replace(target, args=args, proof_dependencies={}), search_dirs


def inspect_unit(crate, target, replay):
    inventory = compile_inventory(crate, target)
    if replay is not None:
        with tempfile.TemporaryDirectory() as directory:
            run(crate, [*replay.compiler_args, target.root, "--no-verify", "--log", "vir", "--log-dir", directory],
                inspect=True, extra_env=target.env)
            conditions(crate / "src", inventory, (Path(directory) / "crate.vir").read_text(), target.name)
    for name, function in inventory.functions.items():
        function.proof_name = function.proof_name or name
        function.target = target
    return inventory


def inspect(crate, targets, with_verus=True, *, refresh=None):
    combined = Inventory()
    for target in targets:
        with proof_inputs(target, refresh=refresh) if with_verus else nullcontext() as replay:
            inventory = inspect_unit(crate, target, replay)
        merge_inventory(combined, inventory, target)
    return combined


def merge_inventory(combined, inventory, target):
    for name, function in inventory.functions.items():
        identity = target.prefix + name
        require(identity not in combined.functions, "INV-COMPILER", f"Duplicate compiler identity {identity}")
        combined.functions[identity] = function
    for name, spec in inventory.specs.items():
        previous = combined.specs.get(name)
        require(not previous or previous == spec, "INV-COMPILER", "ambiguous specification " + name)
        combined.specs[name] = spec
    combined.derived.update(inventory.derived)
    combined.derived_targets[target.prefix] = inventory.derived


def copy_sources(crate, work, target):
    shutil.copytree(crate / "src", work / "src", dirs_exist_ok=True)
    path = Path(target.root)
    if path.parts[0] != "src":
        subtree = path.parent
        if subtree == Path("."):
            shutil.copyfile(crate / path, work / path)
        else:
            shutil.copytree(crate / subtree, work / subtree, dirs_exist_ok=True)


def audit_rejects(code, detail, check, *args):
    try:
        check(*args)
    except Refusal as error:
        require((error.code, str(error)) == (code, detail), CONTROL_ERROR,
                f"audit control expected [{code}] {detail}, got [{error.code}] {error}")
        print(f"audit rejected [{code}] {error}")
    else:
        raise Refusal(CONTROL_ERROR, f"audit accepted control for [{code}] {detail}")


def audit_controls(work, target, rows, inventory, result):
    """Challenge the same audit with one direct proof from this Cargo target."""
    candidates = {row["function"]: inventory.functions[row["function"]] for row in rows
                  if row["status"] == CLAIM}
    if not candidates:
        return
    spans = Counter((fn.path, fn.statement_span) for fn in candidates.values())
    sources = {name: fn for name, fn in candidates.items()
               if fn.statement_span and Path(fn.path).is_relative_to("src")}
    require(sources, CONTROL_ERROR, f"{target.name}: missing source for the audit controls")
    # Rank unique, directly attached contracts ahead of contracts with other
    # verification or termination requirements. The receipt decides the omission.
    name = min(sources, key=lambda key: (
        spans[sources[key].path, sources[key].statement_span] != 1,
        not (sources[key].omission_preferred and sources[key].can_omit_statement),
        not sources[key].can_omit_statement, not sources[key].receiver, key,
    ))
    fn = sources[name]
    path = work / fn.path
    require(path.resolve().is_relative_to((work / "src").resolve()), CONTROL_ERROR,
            f"audit control source outside temporary target: {fn.path}")
    original = path.read_bytes()
    # The inventory parser reads text with universal newlines.
    source = original.replace(b"\r\n", b"\n").replace(b"\r", b"\n")
    first, last = fn.statement_span
    statement = source[first:last]
    require(statement == fn.statement.encode(), CONTROL_ERROR,
            f"audit control statement changed at {fn.path}:{fn.line}")
    # Keep line and byte offsets stable even for a multiline statement.
    absent = source[:first] + re.sub(rb"[^\n]", b" ", statement) + source[last:]
    found, _ = source_annotations(absent.decode().rstrip("\n")).statements.get(fn.line, ("", None))
    changed = replace(inventory, functions={**inventory.functions, name: replace(fn, statement=found)})
    audit_rejects("PROOF-CLAIM", "missing statement " + name, audit, changed, rows, result)
    audit_rejects("INV-UNLISTED", f"function inventory mismatch\n{name}: no row, found {fn.file}",
                  audit, inventory, [row for row in rows if row["function"] != name], result)
    lines = source.decode().split("\n")
    line = fn.body - 1
    # A macro can supply the body delimiters. In that case gate the source item.
    switched = source[:first] + b"#[cfg(not(verus_keep_ghost))] " + source[first:]
    if 0 <= line < len(lines) and fn.body_column:
        prefix = "\n".join([*lines[:line], lines[line][:fn.body_column - 1]]).encode()
        at = len(prefix) + 1
        if source[at - 1:at] == b"{":
            switched = source[:at] + b" #[cfg(not(verus_keep_ghost))] { loop {} } " + source[at:]
    try:
        path.write_bytes(switched)
        audit_rejects("INV-CFG", f"conditional executable body in {path}",
                      check_body, work / "src", work / "formal/client")
        path.write_bytes(absent)
        omitted = run(work, [*target.compiler_args, target.root], extra_env=target.env)
    finally:
        path.write_bytes(original)
    missing = fn.proof_name or name
    expected = success_names(result, inventory) - {missing}
    actual = success_names(omitted, inventory)
    require(actual == expected, CONTROL_ERROR,
            f"{target.name}: removing the statement must omit exactly {missing} from the verified functions. "
            f"Extra: {sorted(actual - expected)}. Missing: {sorted(expected - actual)}")
    print("whole crate with statement removed", target.name, name, omitted["verification-results"])
    audit_rejects("PROOF-MISSING", "missing successful Verus check " + name,
                  audit, inventory, rows, omitted)


def verify_producer(crate, work, target, inventory):
    copy_sources(crate, work, target)
    params = [*target.compiler_args, target.root]
    exported = ["--export", "product.vir", "--compile"] if target.kind == "lib" else []
    result = run(work, [*params, *exported], extra_env=target.env)
    print("whole crate", target.name, result["verification-results"])
    for name in sorted(success_names(result, inventory).intersection(fn.proof_name for fn in inventory.functions.values()
                                                                     if fn.statement)):
        print("verified exec", name)
    return result


def verify_clients(crate, work, target, inventory, rules, claims):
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
    linked = run(work, [*target.compiler_args, target.root], extra_env=target.env)
    print("whole crate with client", linked["verification-results"])
    whole = success_names(linked, inventory)
    require({"client::" + name for name in selectors} <= whole, "PROOF-CLIENT",
            "unverified linked client")
    for name in rules:
        require(inventory.functions[name].proof_name in whole, "PROOF-MISSING", "missing linked function " + name)


def baseline(crate, work, target, rows, rules, opened, inventory, claims, *, links=None):
    result = verify_producer(crate, work, target, inventory)
    audit(inventory, rows, result, links=links)
    audit_controls(work, target, rows, inventory, result)
    confirmed(rows, result, inventory)
    verify_clients(crate, work, target, inventory, rules, claims)


def negative(crate, deps, prepared, inventory, selected=None, *, refresh=None):
    with ExitStack() as stack:
        replays = {}
        for key, group in prepared[0].items():
            if selected is None or key in selected:
                target = inventory.functions[group[0]["function"]].target
                if id(target) not in replays:
                    replays[id(target)] = stack.enter_context(proof_inputs(target, refresh=refresh))
        check_controls(crate, deps, prepared, inventory, selected, replays)


def check_controls(crate, deps, prepared, inventory, selected, replays, *, refusals=None, passed=None):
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
            if refusals is not None and (key, kind) not in patches:
                continue
            with collect(refusals):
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
                        if passed is not None:
                            passed.append(f"{key}-{kind}")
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
                    result = run(work, [*replays[id(target)].compiler_args, target.root], (message, sites),
                                 extra_env=target.env)
                    failed = result_names(result, local, success=False)
                    require(targets <= failed and (kind != "open" or targets == failed),
                            "PROOF-NEG-NOT-REJECTED", f"{key}-{kind}: expected {targets} among {failed}")
                    if kind == "open":
                        print("open postcondition", group[0]["function"])
                    else:
                        print("rejected", f"{key}-{kind}.patch", ", ".join(sorted(failed)))
                if passed is not None:
                    passed.append(f"{key}-{kind}")


def verify(crate, rows, deps, inventory, claims, *, refresh=None):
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
        with proof_inputs(target, refresh=refresh) as replay, tempfile.TemporaryDirectory() as tmp:
            baseline(crate, Path(tmp), replay, target_rows, rules, opened,
                     Inventory(functions, inventory.derived_targets[target.prefix], inventory.specs), local_claims,
                     links=(inventory, rows) if target.kind == "bin" else None)
