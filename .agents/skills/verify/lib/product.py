"""Run local Rust qualification using the package set selected by the plan."""

from contextlib import nullcontext

import integration_suites
from nextest_evidence import ListOrRun
from refusals import require
from scope import snapshot
from tool_pins import VERSION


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


def run(checkout, selection):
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
    evidence = {"packages": selection.affected, "commands": results, "images": selection.images}
    if suites:
        evidence["integration_tests"] = run_integration(checkout, selection, suites, launcher)
    return evidence
