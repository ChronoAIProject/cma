#!/usr/bin/env bash
set -euo pipefail

crate=${1:?Pass one workspace crate}
report=${2:?Pass a result directory}
[[ "$crate" =~ ^[a-z][a-z0-9-]*$ ]]
mkdir -p "$report"
report=$(cd "$report" && pwd -P)
source=$(git rev-parse --verify HEAD)
tool=.agents/skills/verify/verify
start=$SECONDS
status=0
: > "$report/phases.tsv"

phase() {
    local name=$1 before=$SECONDS code=0
    shift
    if [[ "$name" == native ]]; then
        "$@" > "$report/$name.log" 2>&1 || code=$?
    else
        "$@" > "$report/$name.json" 2> "$report/$name.log" || code=$?
    fi
    printf '%s\t%s\t%s\n' "$name" "$code" "$((SECONDS - before))" >> "$report/phases.tsv"
    printf '%s exit=%s elapsed=%ss\n' "$name" "$code" "$((SECONDS - before))"
    if (( code != 0 )); then
        tail -n 25 "$report/$name.log"
        status=1
    fi
}

native() (
    cd api
    tools="$PWD/target/openchrono/tools"
    export CARGO_HOME="$tools/cargo"
    export RUSTUP_HOME="$tools/rustup"
    export CARGO_TARGET_DIR="$PWD/target/openchrono/build"
    export PATH="$tools/bin:$PATH"
    unset RUSTUP_TOOLCHAIN
    local rust
    rust=$(jq -er '.rust.workspace.version' ../.agents/skills/verify/data/tool-pins.json)
    cargo "+$rust" nextest run --profile ci-unit --locked -p "$crate" --all-features --no-fail-fast --no-tests=fail
)

trap 'exit 124' TERM
finish() {
    local exit_code=$?
    python3 - "$report" "$crate" "$source" "$((SECONDS - start))" "$exit_code" <<'PY'
import json
from pathlib import Path
import re
import sys

directory, crate, source, elapsed, status = sys.argv[1:]
report = Path(directory)
phases = {}
for line in (report / "phases.tsv").read_text().splitlines():
    name, exit_code, seconds = line.split("\t")
    phases[name] = {"exit": int(exit_code), "wall_seconds": int(seconds)}
first_refusal = None
for name, phase in phases.items():
    if phase["exit"] == 0:
        continue
    try:
        receipt = json.loads((report / f"{name}.json").read_text())
    except (FileNotFoundError, json.JSONDecodeError):
        continue
    refusals = receipt.get("refusals", [])
    if refusals:
        refusal = refusals[0]
        first_refusal = {"phase": name, "code": refusal["code"], "detail": refusal["detail"]}
        break
proof = report / "proofs.json"
proof_evidence = {}
if proof.exists() and "proofs" in phases:
    try:
        receipt = json.loads(proof.read_text())
    except json.JSONDecodeError:
        receipt = {}
    proof_evidence = next((phase.get("evidence", {}) for phase in receipt.get("phases", [])
                           if phase["id"] == "proofs"), {})
proof_log = report / "proofs.log"
controls = []
if proof_log.exists():
    for line in proof_log.read_text().splitlines():
        match = re.match(r"rejected (\S+\.patch) ", line)
        if match:
            controls.append(match[1])
        elif line.startswith(("open postcondition ", "open body differs on executable example ")):
            controls.append(line)
result = {"crate": crate, "source": source, "base": source, "exit": int(status),
          "wall_seconds": int(elapsed), "phases": phases,
          "proof_counts": proof_evidence.get("crates", {}).get(crate),
          "control_count": len(controls), "controls": controls, "first_refusal": first_refusal}
(report / "result.json").write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
if first_refusal:
    detail = " ".join(first_refusal["detail"].split())
    print(f"First verifier refusal ({first_refusal['phase']}): {detail}")
PY
}
trap finish EXIT

if [[ "$crate" == cma ]]; then
    changed_base=3476ace03d80c6acbb527cbe2d50a5b87d764b77
    git merge-base --is-ancestor "$changed_base" "$source"
    phase proofs "$tool" check --base "$changed_base" --only-crate cma --phase proofs --json
elif [[ ${PROOF_DIAGNOSTIC:-0} == 1 ]]; then
    phase baseline "$tool" baseline --base "$source" --crate "$crate" --json
else
    for name in inventory proofs; do
        phase "$name" "$tool" check --base "$source" --only-crate "$crate" --phase "$name" --json
    done
fi
if [[ ${PROOF_GATE_ONLY:-0} != 1 ]]; then
    phase boundary-tests "$tool" check --base "$source" --only-crate "$crate" --phase boundary-tests --json
    phase native native
fi
exit "$status"
