#!/usr/bin/env python3
"""List every inventory finding of one crate by name, with the pinned verifier's own checks. Runs the producer, no controls."""
import argparse, hashlib, json, subprocess, sys
from dataclasses import replace
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("crate")
for name in ("source", "checker"):
    parser.add_argument("--" + name, required=True)
parser.add_argument("--result", type=Path, required=True)
parser.add_argument("--shard", type=int, default=0)
parser.add_argument("--shards", type=int, default=1)
args = parser.parse_args()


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
import inventory as joined
import proof_engine as engine
from audit import audit, check_body
from baseline import Baseline, serialized
from context import Checkout
from refusals import Refusal


refused_contracts = []
strict_conditions, strict_items = joined.conditions, joined.vir_items


def tolerant_conditions(src, inventory, log, crate_name=None):
    """The verifier stops at its first refused contract, and every later function then looks as if it had none.
    Note that refusal, leave out only that one record and join the rest."""
    skipped, place = set(), {"at": -1, "end": False}

    def items(text):
        if text is not log:
            yield from strict_items(text)
            return
        place["end"] = False
        for number, block in enumerate(strict_items(text)):
            if number not in skipped:
                place["at"] = number
                yield block
        place["end"] = True

    joined.vir_items = items
    try:
        while True:
            try:
                return strict_conditions(src, inventory, log, crate_name)
            except Refusal as error:
                if place["end"] or place["at"] in skipped:
                    raise
                skipped.add(place["at"])
                block = next(b for n, b in enumerate(strict_items(log)) if n == place["at"])
                name = joined.VIR_FUNCTION.search(block)
                refused_contracts.append((src.parent.name, name[1] if name else "", error))
    finally:
        joined.vir_items = strict_items


for module in list(sys.modules.values()):
    if getattr(module, "conditions", None) is strict_conditions:
        module.conditions = tolerant_conditions


class Findings(Baseline):
    """Collects like the diagnostic, but keeps going where the diagnostic stops at source containment."""
    def __init__(self, *words):
        super().__init__(*words)
        self.uncontained, self.functions, self.verified = [], [], []
        self.exports, self.export_names = {}, {}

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

    def export(self, dependency, work, target):
        """The verified export of a dependency, once per compiled unit. Its own findings are listed by its own job."""
        key = (dependency.package_id, dependency.features, dependency.fingerprint)
        if key not in self.exports:
            target = self.with_indirect_imports(target)
            result = engine.run(dependency.crate, [*target.compiler_args, target.root, "--export", str(work / "product.vir"),
                                                   "--compile", "--out-dir", str(work)], extra_env=target.env)
            self.verified.append({"package": target.env["CARGO_PKG_NAME"], "target": target.name,
                                  "verification_results": result["verification-results"]})
            self.exports[key] = work / f"lib{target.name}.rlib", work / "product.vir"
            self.export_names[target.name] = work / "product.vir"
        return self.exports[key]

    def with_indirect_imports(self, target):
        direct = {value.partition("=")[0] for flag, value in zip(target.args, target.args[1:]) if flag == "--import"}
        extra = [word for name, vir in sorted(self.export_names.items()) if direct and name not in direct and name != target.name
                 for word in ("--import", f"{name}={vir}")]
        return replace(target, args=[*target.args, *extra])

    def inspect_targets(self, crate, targets, stack, with_verus):
        prepare = engine.prepare_proof_inputs
        engine.prepare_proof_inputs = lambda *a, **k: (lambda pair: (self.with_indirect_imports(pair[0]), pair[1]))(prepare(*a, **k)) \
            if a[0] in targets else prepare(*a, **k)
        try:
            inventory, replays = super().inspect_targets(crate, targets, stack, with_verus)
        finally:
            engine.prepare_proof_inputs = prepare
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
exact()
data = {"mode": "inventory-findings", "acceptance_receipt": False, "crate": args.crate, "source": args.source,
        "checker": args.checker, "stopped": crash, "uncontained": evidence.uncontained,
        "findings": serialized(evidence.inventory_errors),
        "refused_contracts": [{"crate": c, "function": n, **serialized([e])[0]} for c, n, e in refused_contracts],
        "proof_findings": serialized(evidence.proof_errors), "control_findings": serialized(evidence.control_errors),
        "verified": evidence.verified, "functions": evidence.functions}
args.result.write_text(json.dumps(data, indent=1) + "\n")
print(json.dumps({"crate": args.crate, "findings": len(data["findings"]), "functions": len(data["functions"]),
                  "proof": len(data["proof_findings"]), "controls": len(data["control_findings"]), "stopped": crash}), flush=True)
sys.exit(crash is not None)
