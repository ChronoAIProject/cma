"""Run local Rust qualification using the package set selected by the plan."""

from refusals import require


def run(checkout, selection):
    if not selection.affected:
        return {"packages": [], "reason": selection.reason, "images": selection.images}
    names = [arg for name in selection.affected for arg in ("-p", name)]
    common = ["--locked", *names]
    all_targets = [*common, "--all-targets", "--all-features"]
    commands = [
        ["fmt", "--all", "--check"],
        ["check", *all_targets],
        ["build", *common],
        ["clippy", *all_targets, "--", "-D", "warnings"],
        ["nextest", "run", *common, "--no-tests=fail", "--no-fail-fast"],
        ["test", "--doc", *common],
    ]
    results = []
    for command in commands:
        result = checkout.cargo(*command, timeout=900, check=False)
        require(result.returncode == 0, "CHECK-FAILED", f"cargo {' '.join(command)} exited {result.returncode}")
        results.append({"command": ["cargo", *command], "status": "passed"})
    return {"packages": selection.affected, "commands": results, "images": selection.images}
