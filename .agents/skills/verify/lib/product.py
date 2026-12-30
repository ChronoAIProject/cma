"""Run local Rust qualification using the package set selected by the plan."""

from contextlib import nullcontext
from pathlib import Path

import integration_suites
from nextest_evidence import ListOrRun
from refusals import require
from scope import selection_index, snapshot
from tool_pins import RUST, VERSION


def proof_edition(package, path, *, client):
    # The verifier links detached clients through the library target.
    targets = package["targets"]
    declared = [target for target in targets if Path(target["src_path"]) == path]
    libraries = [target for target in targets if {"lib", "rlib"}.intersection(target["crate_types"])]
    binaries = [target for target in targets if "bin" in target["kind"]]
    defaults = libraries if client and libraries else libraries + binaries
    editions = {target["edition"] for target in declared or defaults or targets} or {package["edition"]}
    require(len(editions) == 1, "INPUT-FORMAT",
            f"Cannot select a proof edition for {path}: Cargo target editions {sorted(editions)}")
    return next(iter(editions))


def check_proof_format(checkout, selection, *, packages, mode):
    changed = set(selection.paths)
    tracked = set()
    if mode in {"acceptance", "push"}:
        with selection_index(checkout) as env:
            listing = checkout.git("ls-files", "--cached", "-z", "--", "api", env=env).stdout
        tracked = set(listing.split("\0"))
    paths = changed | tracked
    candidates = [Path(name) for name in paths if name.startswith("api/") and name.endswith(".rs")
                  and (name.endswith("_spec.rs") or "/formal/client/" in name)]
    if not candidates:
        return []

    root = checkout.root.resolve()
    if packages is None:
        packages = checkout.metadata()
    owners = {Path(package["manifest_path"]).resolve().parent: (name, package)
              for name, package in packages.items()}
    results = []
    for relative in sorted(candidates):
        path = root / relative
        directory = next((parent for parent in path.parents if parent in owners), None)
        if directory is None:
            continue
        name, package = owners[directory]
        client = path.is_relative_to(directory / "formal/client")
        in_scope = mode != "acceptance" or name in selection.crates or relative.as_posix() in changed
        if not in_scope or not (client or path.name.endswith("_spec.rs")):
            continue
        if not path.exists() and not path.is_symlink():
            # A staged deletion can remain in the diff. A tracked file must
            # still be available even when Git reports a clean checkout.
            require(relative.as_posix() not in tracked, "INPUT-MISSING",
                    f"Missing tracked proof source at {relative}")
            continue
        require(path.is_file() and path.resolve() == path, "INPUT-FORMAT",
                f"Expected a regular proof source file at {relative}")
        edition = proof_edition(package, path, client=client)
        command = ["rustfmt", "+" + RUST["workspace"], "--check", "--edition", edition,
                   "--config", "skip_children=true", "--", relative.as_posix()]
        result = checkout.command(command, cwd=root, timeout=30, check=False)
        require(result.returncode == 0, "CHECK-FAILED",
                f"rustfmt --check exited {result.returncode} for {relative} (edition {edition})")
        results.append({"command": command, "status": "passed"})
    return results


def run_integration(checkout, selection, suites, launcher):
    env = checkout.environment()
    version = checkout.cargo("nextest", "--version", capture=True, timeout=30, check=False, env=env)
    require(version.returncode == 0 and version.stdout.split()[:2] == ["cargo-nextest", VERSION["nextest"]],
            "TOOL-PIN", f"Integration test evidence requires cargo-nextest {VERSION['nextest']}")
    receipts = {}
    base = selection.base if suites.keys() & selection.base_integration_suites.keys() else None
    with snapshot(checkout, base) if base else nullcontext() as tree:
        for name, suite in sorted(suites.items()):
            old = selection.base_integration_suites.get(name)
            profiles = {"default": []}
            if suite.has_features or (old and old.has_features):
                profiles["all_features"] = ["--all-features"]
            receipts[name] = {}
            for target in suite.targets:
                runner = ListOrRun(checkout, name, target, launcher=launcher)
                results = {}
                for profile, options in profiles.items():
                    previous = {}
                    if old and target in old.targets:
                        previous = runner.list_base(tree / "api/Cargo.toml", base, env=env, options=options)
                    results[profile] = runner.run_integration(previous, env=env, options=options)
                receipts[name][target] = results
    return receipts


def run(checkout, selection, *, packages=None, mode="comparison"):
    if not selection.affected:
        return {"packages": [], "reason": selection.reason, "images": selection.images}
    suites = {name: selection.integration_suites[name] for name in selection.affected
              if name in selection.integration_suites}
    launcher = integration_suites.launcher(checkout) if suites else None
    names = [arg for name in selection.affected for arg in ("-p", name)]
    product_names = [arg for name in selection.affected if name not in suites for arg in ("-p", name)]
    products = ["--locked", *product_names]
    all_targets = ["--locked", *names, "--all-targets", "--all-features"]
    commands = [
        ["fmt", "--all", "--check"],
        ["check", *all_targets],
        ["build", *products] if product_names else None,
        ["clippy", *all_targets, "--", "-D", "warnings"],
        ["nextest", "run", *products, "--no-tests=fail", "--no-fail-fast"] if product_names else None,
        ["test", "--doc", *products] if product_names else None,
    ]
    results = []
    for command in filter(None, commands):
        result = checkout.cargo(*command, timeout=900, check=False)
        require(result.returncode == 0, "CHECK-FAILED", f"cargo {' '.join(command)} exited {result.returncode}")
        results.append({"command": ["cargo", *command], "status": "passed"})
        if command[0] == "fmt":
            results.extend(check_proof_format(checkout, selection, packages=packages, mode=mode))
    evidence = {"packages": selection.affected, "commands": results, "images": selection.images}
    if suites:
        evidence["integration_tests"] = run_integration(checkout, selection, suites, launcher)
    return evidence
