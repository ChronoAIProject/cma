"""Run whole-crate verification, external clients and failing controls."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from audit import canonical, audit, require, table, success_names

HERE = Path(__file__).resolve().parent
API = HERE.parent
CRATE = API / "crates/cma-types"
VERUS = Path(os.environ.get("VERUS", Path.home() /
    ".cache/cma-formal/verus/0.2026.12.20/verus-arm64-macos/verus"))
VERSION = "0.2026.12.20.7c69201"
FLAGS = ["--crate-type", "lib", "--edition", "2021", "--no-cheating",
         "--rlimit", "40", "--multiple-errors", "6", "--time-expanded", "--output-json"]


def plain_checks():
    package = ["-p", "cma-types", "--locked"]
    targets = [*package, "--all-targets", "--all-features"]
    for command in [
        ["fmt", "--all", "--check"],
        ["build", *package],
        ["check", *targets],
        ["clippy", *targets, "--", "-D", "warnings"],
        ["nextest", "run", *package, "--no-fail-fast"],
        ["test", "--doc", *package],
    ]:
        print("cargo", *command)
        subprocess.run([os.environ.get("CARGO", "cargo"), *command], cwd=API,
                       env=dict(os.environ, RUSTUP_TOOLCHAIN="1.96.1"),
                       check=True, timeout=600)


def build():
    # Build dependencies with the rustc ABI used by this Verus release.
    cmd = [os.environ.get("CARGO", "cargo"), "build", "-p", "cma-types", "--locked",
           "--offline", "--message-format=json"]
    print(" ".join(cmd))
    result = subprocess.run(cmd, cwd=API, check=True, text=True, stdout=subprocess.PIPE,
                            env=dict(os.environ, RUSTUP_TOOLCHAIN="1.100.1"), timeout=600)
    required = set("crc32fast serde sha2 thiserror time tracing uuid".split())
    libraries = {}
    dirs = set()
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if item["reason"] == "compiler-artifact":
            for file in item["filenames"]:
                if file.endswith((".rlib", ".dylib", ".so", ".dll")):
                    dirs.add(Path(file).parent)
                if file.endswith(".rlib") and item["target"]["name"] in required:
                    libraries[item["target"]["name"]] = Path(file)
    require(libraries.keys() == required, "missing dependency artifacts")
    args = []
    for name, path in sorted(libraries.items()):
        args += ["--extern", f"{name}={path}"]
    for directory in sorted(dirs):
        args += ["-L", f"dependency={directory}"]
    return args


def run(work, params, expect=None):
    cmd = [VERUS, *FLAGS, *params]
    proc = subprocess.run(cmd, cwd=work, text=True, capture_output=True, timeout=180,
                          env=dict(os.environ, RUSTUP_TOOLCHAIN="1.96.1",
                                   VERUS_Z3_PATH=str(VERUS.with_name("z3"))))
    if expect:
        kind, text = expect
        require(proc.returncode == 1 and kind in proc.stderr and text in proc.stderr
                and "error[E" not in proc.stderr, f"wrong control failure {expect}\n{proc.stderr}")
    else:
        require(proc.returncode == 0, proc.stderr or proc.stdout)
    result = json.loads(proc.stdout)
    require(result["verus"]["version"] == VERSION, "unexpected Verus build")
    summary = result["verification-results"]
    if expect:
        require(summary["errors"] > 0 and not summary["encountered-vir-error"], "no proof failure")
    else:
        success_names(result)
    return result


def library(deps):
    return ["--crate-name", "cma_types", *deps, "src/lib.rs"]


def baseline(work, deps, logic, rules, opened):
    shutil.copytree(CRATE / "src", work / "src")
    params = library(deps)
    result = run(work, [*params, "--export", "cma_types.vir", "--compile"])
    print("whole crate", result["verification-results"])
    for name in sorted(success_names(result).intersection(rules)):
        print("verified exec", name)
    audit(work / "src", logic, rules, result)
    external = ["--crate-name", "consumer", *deps, "--extern", "cma_types=libcma_types.rlib",
                "--import", "cma_types=cma_types.vir", str(HERE / "client.rs")]
    clients = run(work, external)
    print("external client", clients["verification-results"])
    root = work / "src/lib.rs"
    with root.open("a") as f:
        f.write('\nextern crate self as cma_types;\nmod client;\n')
    shutil.copyfile(HERE / "client.rs", work / "src/client.rs")
    shutil.copyfile(HERE / "pressure_client.rs", work / "src/pressure_client.rs")
    shutil.copyfile(HERE / "access_client.rs", work / "src/access_client.rs")
    for client in HERE.glob("client_*.rs"):
        shutil.copyfile(client, work / "src" / client.name)
    linked = run(work, params)
    print("whole crate with client", linked["verification-results"])
    whole, separate = success_names(linked), success_names(clients)
    for name in rules:
        require(name in whole, "missing linked function " + name)
    require("check_byte" in separate and "client::check_byte" in whole, "missing closure client")
    for row in [*rules.values(), *opened.values()]:
        require(row["client"] in separate and
                "client::" + row["client"] in whole, "unverified client " + row["client"])
    return result


def audit_controls(work, deps, logic, rules, result):
    # Keep the line numbers fixed, so a stale line number cannot pass a control.
    src = work / "audit-src"
    shutil.copytree(CRATE / "src", src)
    path = src / "operation_keys.rs"
    original = path.read_text()
    contract = next(line for line in original.splitlines() if "ensures stored_key(" in line)
    name = "operation_keys::DerivedOpKey::as_str"

    def rejected(message, data):
        try:
            audit(src, logic, rules, data)
        except ValueError as err:
            require(message in str(err), f"unexpected audit failure: {err}")
            print("audit rejected", err)
            return
        raise ValueError("audit accepted " + message)

    path.write_text(original.replace(contract, ""))
    rejected("missing statement " + name, result)
    # This is real, successful whole-crate output from a run which skipped this method.
    shutil.copytree(src, work / "src", dirs_exist_ok=True)
    skipped = run(work, library(deps))
    path.write_text(original)
    rejected("missing successful Verus check " + name, skipped)
    path.write_text(original.replace(contract, """    #[cfg(not(verus_keep_ghost))]
    pub fn as_str(&self) -> &str { "" }
    #[cfg(verus_keep_ghost)]
""" + contract))
    rejected("conditional executable body", result)
    path.write_text(original + "\npub fn omitted() -> bool { true }\n")
    rejected("function inventory mismatch", result)


def apply(work, patch):
    subprocess.run(["git", "apply", str(patch)], cwd=work, check=True)


def failing_names(result):
    return {canonical(f["def-path"]) for m in result["times-ms"]["smt"]["smt-run-module-times"]
            for f in m.get("function-breakdown", []) if not f["success"]}


def open_proofs(work, deps, opened):
    directory = HERE / "open/cma-types"
    require({p.stem for p in directory.glob("*.patch")} ==
            {row["control"] for row in opened.values()}, "open statement set mismatch")
    for name, row in opened.items():
        shutil.copytree(CRATE / "src", work / "src", dirs_exist_ok=True)
        apply(work, directory / (row["control"] + ".patch"))
        result = run(work, library(deps), ("postcondition not satisfied", row["predicate"] + "("))
        require(failing_names(result) == {name}, "unexpected failure in open proof " + name)
        print("open postcondition", name)


def negative(work, deps, rules, opened):
    cores = {k: r for k, r in rules.items() if r["category"] == "core"}
    if cores:
        check_core_clients(work, deps, cores)
    rules = {k: r for k, r in {**rules, **opened}.items() if k not in cores}
    # These contracts are challenged together in a fresh scratch build.
    from access_checks import check_access_clients
    check_access_clients(work, CRATE, HERE, rules, library(deps), run, failing_names)
    # The closure inside Iterator::all has a separate per-byte postcondition.
    key = "operation::valid_idempotency_key"
    rules["byte"] = dict(rules[key], predicate="visible_byte", client="check_byte", control="byte")
    directory = HERE / "negative/cma-types"
    registered = {r["control"] + "-" + kind + ".patch"
                  for r in rules.values() for kind in ("body", "definition")}
    require(registered == {p.name for p in directory.glob("*.patch")}, "control set mismatch")
    for ident in sorted({r["control"] for r in rules.values()}):
        rule = next(r for r in rules.values() if r["control"] == ident)
        for kind in ("body", "definition"):
            patch = directory / f"{ident}-{kind}.patch"
            shutil.copytree(CRATE / "src", work / "src", dirs_exist_ok=True)
            if kind == "definition":
                with (work / "src/lib.rs").open("a") as f:
                    f.write('\nextern crate self as cma_types;\nmod client;\n')
                shutil.copyfile(HERE / "client.rs", work / "src/client.rs")
            else:
                (work / "src/client.rs").unlink(missing_ok=True)
            if kind == "body" and rule["function"] in opened:
                apply(work, HERE / "open/cma-types" / (ident + ".patch"))
            apply(work, patch)
            if kind == "body":
                message = ("unable to prove post-condition of closure" if ident == "byte"
                           else "postcondition not satisfied")
                failure = (message, rule["predicate"] + "(")
            else:
                failure = ("assertion failed", "src/client.rs:")
                if rule["client"].startswith("pressure_client::"):
                    failure = ("assertion failed", "src/pressure_client.rs:")
            result = run(work, library(deps), failure)
            failed = failing_names(result)
            targets = {r["function"] if kind == "body" else "client::" + r["client"]
                       for r in rules.values() if r["control"] == ident}
            require(targets <= failed, f"{patch.name}: expected {targets} among {failed}")
            print("rejected", patch.name, ", ".join(sorted(failed)))


def check_core_clients(work, deps, cores):
    # Negate postconditions in temporary sources. If a callee's negated
    # promise masks a caller, run that caller alone with its real callees.
    def changed(rows, clients=False):
        src = work / "src"
        shutil.copytree(CRATE / "src", src, dirs_exist_ok=True)
        for name, row in rows.items():
            path = src / row["file"]
            lines = path.read_text().splitlines(keepends=True)
            at = int(row["lines"].split("-")[0]) - 2
            line = lines[at]
            require("ensures " + row["predicate"] + "(" in line, "unknown core contract " + name)
            lines[at] = line.replace("ensures ", "ensures true || " if clients else "ensures !")
            path.write_text("".join(lines))
        if clients:
            with (src / "lib.rs").open("a") as f:
                f.write('\nextern crate self as cma_types;\nmod client;\n')
            failure = ("assertion failed", "src/client_")
        else:
            failure = ("postcondition not satisfied", "ensures !")
        return failing_names(run(work, library(deps), failure))

    missing = set(cores) - changed(cores)
    for name in sorted(missing):
        require(name in changed({name: cores[name]}), "undetected negation " + name)
    print("rejected negated contracts", *sorted(cores))
    expected = {"client::" + r["client"] for r in cores.values()}
    failed = changed(cores, clients=True)
    require(expected <= failed, f"clients proved without result guarantees: {expected - failed}")
    print("rejected missing guarantees", *sorted(expected))


def main():
    start = time.monotonic()
    p = argparse.ArgumentParser()
    p.add_argument("--logic", type=Path, default=HERE / "coverage.tsv")
    p.add_argument("--quick", action="store_true",
                   help="check the library, both clients and audit only")
    args = p.parse_args()
    rows = table(HERE / "coverage.tsv")
    rules = {row["function"]: row for row in rows if row["status"] == "proved"}
    opened = {row["function"]: row for row in rows if row["status"] == "stated, proof open"}
    require(bool(rules), "no registered proofs")
    version = subprocess.check_output([VERUS, "--version"], text=True,
                                      env=dict(os.environ, RUSTUP_TOOLCHAIN="1.96.1"))
    require("Version: " + VERSION in version, "incorrect version")
    print(version)
    if not args.quick:
        plain_checks()
    deps = build()
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        result = baseline(work, deps, args.logic.resolve(), rules, opened)
        require(table(args.logic) == rows, "coverage and logic tables differ")
        audit_controls(work, deps, args.logic, rules, result)
        if not args.quick:
            open_proofs(work, deps, opened)
            negative(work, deps, rules, opened)
    print(f"passed in {time.monotonic()-start:.2f}s")


if __name__ == "__main__":
    main()
