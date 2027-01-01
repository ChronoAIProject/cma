#!/usr/bin/env python3
"""List every inventory finding of one crate by name, with the pinned verifier's own checks. Runs the producer, no controls."""
import argparse, hashlib, inspect, json, runpy, subprocess, sys
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("crate")
for name in ("source", "checker"):
    parser.add_argument("--" + name, required=True)
parser.add_argument("--result", type=Path, required=True)
parser.add_argument("--shard", type=int, default=0)
parser.add_argument("--shards", type=int, default=1)
args = parser.parse_args()
args.result = args.result.resolve()
args.result.parent.mkdir(parents=True, exist_ok=True)


def git(*words):
    return subprocess.check_output(["git", "--no-replace-objects", *words], text=True).strip()


root = Path(git("rev-parse", "--show-toplevel"))
skill = ".agents/skills/verify"


def exact():
    if git("rev-parse", "HEAD") != args.source:
        raise SystemExit("HEAD must be the exact requested product commit")
    git("diff", "--exit-code", args.source, "--", ".", f":(exclude){skill}")
    git("diff", "--exit-code", args.checker, "--", skill)


exact()
sys.path.insert(0, str(root / skill / "lib"))
import proof_engine as engine
from audit import audit, check_body
from baseline import Baseline, serialized
from context import Checkout


if args.crate == "cma":
    import cargo_inputs

    # Keep the verifier tree pinned. Only extend the Cargo build subprocess
    # in this inventory process; metadata and Verus keep their own limits.
    cargo_source = inspect.getsource(cargo_inputs.cargo)
    timeout = "timeout=600,"
    if cargo_source.count(timeout) != 1:
        raise SystemExit("Pinned inventory Cargo subprocess timeout changed")
    cargo_source = cargo_source.replace(
        timeout, 'timeout=2700 if args[0] == "build" else 600,'
    )
    exec(compile(cargo_source, cargo_inputs.__file__, "exec"), vars(cargo_inputs))


if args.crate == "layer2-core":
    transactions = root / "api/crates/layer2-core/src/sandbox/store/memory/transactions"
    if all((transactions / name).is_file() for name in ("pause_authority_spec.rs", "pause_marker_spec.rs")):
        import cargo_inputs
        driver = runpy.run_path(str(Path(__file__).with_name("replay-registered-proofs.py")))
        driver["bind_layer2_proof_dependencies"](cargo_inputs)


class Findings(Baseline):
    """Collects like the diagnostic, but keeps going where the diagnostic stops at source containment."""
    def __init__(self, *words):
        super().__init__(*words)
        self.owner, self.uncontained, self.functions, self.verified = {}, [], [], []

    def scan(self, crate):
        found = []
        check_body(crate / "src", crate / "formal/client", refusals=found)
        self.inventory_errors.extend(found)
        if any(error.code == "INV-CFG" for error in found):
            self.uncontained.append(crate.name)

    def verify_target(self, crate, work, target, inventory, rows, claims, *, audit_clean, links=None):
        result = engine.verify_producer(crate, work, target, inventory)
        self.verified.append({"package": target.env["CARGO_PKG_NAME"], "target": target.name,
                              "verification_results": result["verification-results"]})
        audit(inventory, rows, result, refusals=self.inventory_errors, links=links)
        return result

    def run_controls(self, *words):
        pass

    def export(self, dependency, work, replay):
        start = len(self.inventory_errors)
        try:
            return super().export(dependency, work, replay)
        finally:
            for error in self.inventory_errors[start:]:
                self.owner.setdefault(id(error), dependency.target.env["CARGO_PKG_NAME"])

    def inspect_targets(self, crate, targets, stack, with_verus):
        inventory, replays = super().inspect_targets(crate, targets, stack, with_verus)
        for name, fn in sorted(inventory.functions.items()):
            path = crate / (fn.path or f"src/{fn.file}")
            text = path.read_text().split("\n")[fn.start - 1:fn.end] if path.is_file() else []
            self.functions.append({"name": name, "file": fn.file, "start": fn.start, "end": fn.end,
                                   "text": hashlib.sha256("\n".join(line.strip() for line in text).encode()).hexdigest()[:16]})
        return inventory, replays


checkout = Checkout(root / skill)
crash = None
with checkout.activated():
    evidence = Findings(checkout, checkout.metadata(), args.crate)
    try:
        evidence.run()
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError) as error:
        crash = f"{type(error).__name__}: {error}"
        print("stopped", crash, flush=True)
own = [e for e in evidence.inventory_errors if id(e) not in evidence.owner]
exact()
data = {"mode": "inventory-findings", "acceptance_receipt": False, "crate": args.crate, "source": args.source,
        "checker": args.checker, "stopped": crash, "uncontained": evidence.uncontained,
        "findings": serialized(own),
        "dependency_findings": [{"crate": evidence.owner[id(e)], **serialized([e])[0]}
                                for e in evidence.inventory_errors if id(e) in evidence.owner],
        "proof_findings": serialized(evidence.proof_errors), "control_findings": serialized(evidence.control_errors),
        "verified": evidence.verified, "functions": evidence.functions}
args.result.write_text(json.dumps(data, indent=1) + "\n")
print(json.dumps({"crate": args.crate, "findings": len(data["findings"]), "functions": len(data["functions"]),
                  "proof": len(data["proof_findings"]), "controls": len(data["control_findings"]), "stopped": crash}), flush=True)
sys.exit(crash is not None)
