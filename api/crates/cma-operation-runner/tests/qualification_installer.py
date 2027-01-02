"""Compile the same public caller with and without the qualification feature.

Run from api/ with the workspace's normal build wrappers. Cargo reports the
exact library for each mode, even when both are already in the target folder.
"""
import json
import subprocess
import tempfile
from pathlib import Path


def check(enabled):
    features = ["--features", "qualification-hooks"] if enabled else ["--no-default-features"]
    command = [
        "cargo", "check", "--locked", "-p", "cma-operation-runner", "--all-targets",
        *features, "--message-format=json-render-diagnostics",
    ]
    print(" ".join(command), flush=True)
    process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True)
    artifacts = []
    for line in process.stdout:
        event = json.loads(line)
        if event["reason"] == "compiler-message":
            print(event["message"]["rendered"], flush=True)
        if event["reason"] != "compiler-artifact":
            continue
        if event["target"]["name"] != "cma_operation_runner" or event["profile"]["test"]:
            continue
        assert ("qualification-hooks" in event["features"]) == enabled
        artifacts.extend(Path(path) for path in event["filenames"] if path.endswith(".rmeta"))
    if process.wait():
        raise SystemExit(process.returncode)
    library, = artifacts
    print("Runner library", library, flush=True)
    source = Path(__file__).with_suffix(".rs")
    with tempfile.TemporaryDirectory() as output:
        probe = subprocess.run([
            "rustc", "--edition=2021", "--test", "--emit=metadata", "--error-format=json",
            "--cfg", 'feature="qualification-hooks"', "--extern", f"cma_operation_runner={library}",
            "-L", f"dependency={library.parent}", "--out-dir", output, str(source),
        ], capture_output=True, text=True)
    if enabled:
        assert probe.returncode == 0, probe.stderr
        print("Qualification installer available", flush=True)
        return
    diagnostics = [json.loads(line) for line in probe.stderr.splitlines()]
    errors = [item for item in diagnostics if item["level"] == "error" and item.get("code")]
    assert probe.returncode == 1 and len(errors) == 1, probe.stderr
    assert errors[0]["code"]["code"] == "E0599", probe.stderr
    assert "attach_qualification_renewal" in errors[0]["message"], probe.stderr
    print("Default Runner", errors[0]["rendered"], flush=True)


if __name__ == "__main__":
    check(False)
    check(True)
