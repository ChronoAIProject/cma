"""Plan and execute the shared crate change checks."""

from dataclasses import asdict
import subprocess
from importlib import import_module
from importlib.util import find_spec

import charter
import models
import product
import registered_checks
from refusals import Refusal, diagnostic, require
from scope import select

PHASES = ("boundaries", "inventory", "proofs", "boundary-tests", "mutation",
          "agreement", "exploration", "locks", "models", "review", "product")
PROOF_PHASES = {"inventory", "proofs", "boundary-tests", "mutation", "review"}


def phase_list(mode, selection, model_checks, suites):
    result = []
    for name in PHASES:
        reason = None
        if name == "mutation" and mode == "push":
            reason = "push verifies the entire tree and reserves mutation for comparisons and acceptance"
        elif name == "models" and not model_checks:
            reason = "no registered model covers the selected inputs"
        elif name in suites and not any(suites[name]):
            reason = "no registered check or requirement covers the selected crates"
        elif name in PROOF_PHASES - {"review"} and not selection.crates:
            reason = "no package source or resolved dependency changed"
        elif name == "product" and not selection.affected:
            reason = "no product package was selected"
        result.append({"id": name, "required": reason is None, "reason": reason})
    return result


def module(name, check):
    require(find_spec(name), "PHASE-UNAVAILABLE", f"The {check} executor is missing")
    return import_module(name)


def plan(checkout, args):
    mode = "push" if args.push else "acceptance" if args.accept else "comparison"
    require(not args.push or not args.crate, "CLI-OPTIONS", "Push must include all workspace crates")
    require(not args.accept or len(args.crate) == 1, "CLI-OPTIONS", "Acceptance requires exactly one crate")
    require(not args.review_input or args.accept, "CLI-OPTIONS", "Only acceptance uses --review-input")
    require(not (args.accept and args.phase), "CLI-OPTIONS", "Acceptance requires every selected check")
    require(args.base or mode == "acceptance", "CLI-OPTIONS", "Supply --base with the comparison or prior push tip")
    base = checkout.revision(args.base) if args.base else None
    packages = checkout.metadata()
    selection = select(checkout, packages, base, args.crate, mode)
    selected_models, model_source, model_refusals = models.selection(checkout, selection, mode)
    suites = {phase: registered_checks.selected(checkout, packages, selection, phase)
              for phase in ("agreement", "exploration", "locks")}
    result = {"schema": 1, "mode": mode, "scope": "crate" if mode == "acceptance" else "workspace",
              "selection": asdict(selection), "phases": phase_list(mode, selection, selected_models or model_refusals, suites),
              "models": selected_models, "model_source": model_source, "model_refusals": model_refusals, "suites": suites, "functions": [], "review": [], "refusals": []}
    return result, packages, selection


def populate_plan(checkout, result, packages, selection):
    if selection.crates:
        try:
            proof = module("proof_pipeline", "compiler inventory")
            details = proof.plan(checkout, packages, selection)
            result["functions"].extend(details["functions"])
            result["review"].extend(details["review"])
            result["refusals"].extend(details.get("refusals", []))
        except Refusal as error:
            result["refusals"].append(diagnostic(error))
    if find_spec("boundary_pipeline"):
        boundary = import_module("boundary_pipeline")
        result["review"].extend(boundary.plan(checkout, packages, selection))
    else:
        result["refusals"].append(diagnostic(Refusal("PHASE-UNAVAILABLE", "The boundary planner is missing")))
    for phase, (_, pending) in result["suites"].items():
        if pending:
            result["refusals"].append(diagnostic(Refusal("SUITE-MISSING", f"Missing {phase} cases for " + ", ".join(pending))))
    result["refusals"].extend(result["model_refusals"])
    return int(bool(result["refusals"]))


def boundaries(checkout, packages, selection):
    errors = [error for name, package in sorted(packages.items())
              for error in charter.validate(name, charter.facts(package), packages)]
    require(not errors, "CHAR-DECLARATION", "\n".join(errors))
    return module("boundary_pipeline", "crate boundaries").check(checkout, packages, selection)


def run(checkout, args, result, packages, selection):
    proof = None
    completed = []
    receipts = {}
    single = args.phase
    if not single or single == "boundaries":
        if find_spec("boundary_pipeline"):
            result["review"].extend(module("boundary_pipeline", "boundary planning").plan(checkout, packages, selection))
    result["qualification"] = "phase" if single else result["mode"]
    if single:
        result["scope"] = "phase"
    for phase in result["phases"]:
        name = phase["id"]
        if single and name != single:
            phase.update(status="outside-request", reason=f"diagnostic run of {single}")
            continue
        if not phase["required"]:
            require(not single, "CLI-OPTIONS", f"{name} does not apply: {phase['reason']}")
            phase["status"] = "not-applicable"
            continue
        try:
            if name == "boundaries":
                details = boundaries(checkout, packages, selection)
            elif name in PROOF_PHASES:
                if proof is None:
                    proof_module = module("proof_pipeline", name)
                    proof = proof_module.Session(checkout, packages, selection, result["mode"], args.write)
                details = proof.run(name)
                if name == "review" and result["mode"] == "acceptance":
                    details["acceptance"] = proof.acceptance_review(args.review_input)
            elif name in {"agreement", "exploration", "locks"}:
                details = registered_checks.run(checkout, packages, selection, name, receipts)
            elif name == "models":
                details = {"cases": models.run(checkout, result["models"], result["model_refusals"])}
            else:
                details = product.run(checkout, selection)
            for item in details.get("review", []):
                if item not in result["review"]:
                    result["review"].append(item)
            phase.update(status="passed", evidence=details)
            completed.append(name)
        except (Refusal, OSError, KeyError, ValueError, TypeError, subprocess.SubprocessError) as error:
            for item in getattr(error, "fields", {}).get("review", []):
                if item not in result["review"]:
                    result["review"].append(item)
            if proof:
                for item in proof.reviews:
                    if item not in result["review"]:
                        result["review"].append(item)
            result["refusals"].append(diagnostic(error))
            phase["status"] = "failed"
            if mutation := getattr(error, "fields", {}).get("mutation_report"):
                phase["evidence"] = {"mutation": mutation}
            if cases := getattr(error, "fields", {}).get("model_cases"):
                phase["evidence"] = {"cases": cases}
            break
    for phase in result["phases"]:
        if "status" not in phase:
            phase.update(status="not-run", reason="a previous required phase failed")
    if proof and not result["refusals"] and "proofs" in completed and args.write:
        proof.write()
    if proof:
        proof.close()
    if result["refusals"]:
        return 1
    if result["review"]:
        return 3
    return 0
