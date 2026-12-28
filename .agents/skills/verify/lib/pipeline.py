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
from scope import Selection, changed_against_tree, select

PHASES = ("boundaries", "inventory", "proofs", "boundary-tests", "mutation",
          "agreement", "exploration", "locks", "models", "review", "product")
PROOF_PHASES = {"inventory", "proofs", "boundary-tests", "mutation", "review"}
CRATE_PHASES = ("inventory", "proofs", "boundary-tests", "review")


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
        elif name in {"proofs", "boundary-tests", "mutation"} and not selection.proof_crates:
            reason = "selected packages have integration tests and no product targets"
        elif name == "product" and not selection.affected:
            reason = "no product package was selected"
        result.append({"id": name, "required": reason is None, "reason": reason})
    return result


def module(name, check):
    require(find_spec(name), "PHASE-UNAVAILABLE", f"The {check} executor is missing")
    return import_module(name)


def crate_plan(checkout, args):
    require(not (args.push or args.accept or args.crate or getattr(args, "write", False)),
            "CLI-OPTIONS", "--only-crate cannot combine with --crate, --push, --accept or --write")
    require(args.command == "plan" or args.phase in CRATE_PHASES, "CLI-OPTIONS",
            "--only-crate check requires --phase " + ", ".join(CRATE_PHASES))
    base = checkout.tree(args.base)
    packages = checkout.metadata()
    name = args.only_crate
    require(name in packages, "CLI-OPTIONS", f"Unknown package: {name}")
    paths = changed_against_tree(checkout, base)
    selection = Selection(base, checkout.revision("HEAD"), sorted(paths), [name], [name], [], False,
                          "single-package comparison diagnostic")
    phases = [{"id": phase, "required": phase in CRATE_PHASES, "reason": None} for phase in PHASES]
    for phase in phases:
        if not phase["required"]:
            phase.update(status="outside-request", reason="outside the single-package comparison")
    result = {"schema": 1, "mode": "crate-comparison", "scope": "crate", "qualification": "crate-plan",
              "selection": asdict(selection), "phases": phases, "models": [], "model_source": [],
              "model_refusals": [], "suites": {}, "functions": [], "review": [], "refusals": []}
    return result, packages, selection


def plan(checkout, args):
    mode = "push" if args.push else "acceptance" if args.accept else "comparison"
    require(not args.push or not args.crate, "CLI-OPTIONS", "Push must include all workspace crates")
    require(not args.accept or len(args.crate) == 1, "CLI-OPTIONS", "Acceptance requires exactly one crate")
    require(not args.review_input or args.accept, "CLI-OPTIONS", "Only acceptance uses --review-input")
    require(not (args.accept and args.phase), "CLI-OPTIONS", "Acceptance requires every selected check")
    require(not getattr(args, "write", False) or args.phase in (None, "proofs"), "CLI-OPTIONS",
            "--write requires the proofs phase. Use --phase proofs or run the full check.")
    require(args.base or mode == "acceptance", "CLI-OPTIONS", "Supply --base with the comparison or prior push tip")
    if getattr(args, "only_crate", None) is not None:
        return crate_plan(checkout, args)
    if args.accept and getattr(args, "command", None) == "check":
        require(args.review_input and args.review_input.is_file(), "ACCEPT-REVIEW",
                f"{args.crate[0]}: pass --review-input with the reviewed hand edits")
    base = checkout.revision(args.base) if args.base else None
    packages = checkout.metadata()
    selection = select(checkout, packages, base, args.crate, mode)
    selected_models, model_source, model_refusals = models.selection(checkout, selection, mode)
    suites = registered_checks.plan(checkout, packages, selection, mode)
    result = {"schema": 1, "mode": mode, "scope": "crate" if mode == "acceptance" else "workspace",
              "selection": asdict(selection), "phases": phase_list(mode, selection, selected_models or model_refusals, suites),
              "models": selected_models, "model_source": model_source, "model_refusals": model_refusals, "suites": suites, "functions": [], "review": [], "refusals": []}
    return result, packages, selection


def populate_plan(checkout, result, packages, selection):
    if selection.crates:
        try:
            proof = module("proof_pipeline", "compiler inventory")
            details = proof.plan(checkout, packages, selection, result["mode"])
            result["functions"].extend(details["functions"])
            result["review"].extend(details["review"])
            result["refusals"].extend(details.get("refusals", []))
        except Refusal as error:
            result["refusals"].append(diagnostic(error))
    if result["mode"] == "crate-comparison":
        return int(bool(result["refusals"]))
    try:
        boundary = module("boundary_pipeline", "boundary planning")
        result["review"].extend(boundary.plan(checkout, packages, selection))
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        result["refusals"].append(diagnostic(error))
    for phase, (_, pending) in result["suites"].items():
        if pending:
            result["refusals"].append(diagnostic(Refusal("SUITE-MISSING", f"Missing {phase} cases for " + ", ".join(pending))))
    result["refusals"].extend(result["model_refusals"])
    return int(bool(result["refusals"]))


def boundaries(checkout, packages, selection):
    errors = [error for name, package in sorted(packages.items())
              for error in charter.validate(name, charter.facts(package), packages, workspace_root=checkout.api)]
    require(not errors, "CHAR-DECLARATION", "\n".join(errors))
    return module("boundary_pipeline", "crate boundaries").check(checkout, packages, selection)


def equipment_failed(error):
    codes = {error.code, *error.fields.get("causes", ())}
    codes.update(item["code"] for item in error.fields.get("additional_refusals", []))
    if codes.intersection({"TOOL-FAILED", "TOOL-PIN", "TOOL-TIMEOUT", "PHASE-UNAVAILABLE",
                           "INPUT-MISSING", "INPUT-FORMAT", "BUILD-FAILED", "INV-COMPILER",
                           "BOUNDARY-RECEIPT", "SUITE-ENVIRONMENT"}):
        return True
    cases = error.fields.get("model_cases", {})
    if any(row.get("status") in {"timeout", "tlc-error"} for group in cases.values() for row in group):
        return True
    if error.fields.get("tool_failure"):
        return True
    # Registered suites preserve the underlying nextest refusal as the cause.
    return isinstance(error.__cause__, Refusal) and equipment_failed(error.__cause__)


def run(checkout, args, result, packages, selection):
    proof = None
    completed = []
    failed = set()
    receipts = {}
    single = args.phase
    crate_only = result["mode"] == "crate-comparison"
    if (not single or single == "boundaries") and find_spec("boundary_pipeline"):
        try:
            result["review"].extend(module("boundary_pipeline", "boundary planning").plan(checkout, packages, selection))
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            result["refusals"].append(diagnostic(error))
    result["qualification"] = "crate-phase" if crate_only else "phase" if single else result["mode"]
    if single and not crate_only:
        result["scope"] = "phase"
    for phase in result["phases"]:
        if single and phase["id"] != single:
            phase.update(status="outside-request", reason=f"diagnostic run of {single}")
        elif not phase["required"]:
            if single:
                result["refusals"].append(diagnostic(Refusal(
                    "CLI-OPTIONS", f"{single} does not apply: {phase['reason']}")))
            phase["status"] = "not-applicable"
    for phase in result["phases"]:
        if "status" in phase:
            continue
        name = phase["id"]
        # A workspace finding does not invalidate the compiler inputs. Never
        # reuse an incomplete inventory or run a search without its store checks.
        prerequisite = None
        if name in PROOF_PHASES and "inventory" in failed:
            prerequisite = "inventory"
        elif name == "mutation" and "boundary-tests" in failed:
            prerequisite = "boundary-tests"
        elif name == "exploration" and "agreement" in failed:
            prerequisite = "agreement"
        if prerequisite:
            phase.update(status="not-run", reason=f"required phase {prerequisite} failed")
            continue
        try:
            if name == "boundaries":
                if result["refusals"]:
                    phase.update(status="failed")
                    break
                details = boundaries(checkout, packages, selection)
            elif name in PROOF_PHASES:
                if proof is None:
                    proof_module = module("proof_pipeline", name)
                    proof = proof_module.Session(checkout, packages, selection, result["mode"], args.write)
                details = proof.run(name, diagnostic_only=bool(single))
                if name == "review" and result["mode"] == "acceptance":
                    details["acceptance"] = proof.acceptance_review(args.review_input)
            elif name in {"agreement", "exploration", "locks"}:
                details = registered_checks.run(checkout, packages, selection, name, receipts,
                                                planned=result["suites"])
            elif name == "models":
                details = {"cases": models.run(checkout, result["models"], result["model_refusals"])}
            else:
                details = product.run(checkout, selection, packages=packages, mode=result["mode"])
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
            result["refusals"].extend(getattr(error, "fields", {}).get("additional_refusals", []))
            phase["status"] = "failed"
            if name == "boundary-tests" and (report := getattr(error, "fields", {}).get("boundary_report")):
                phase["evidence"] = report
            if mutation := getattr(error, "fields", {}).get("mutation_report"):
                phase["evidence"] = {"mutation": mutation}
            if cases := getattr(error, "fields", {}).get("model_cases"):
                phase["evidence"] = {"cases": cases}
            # Collect independent diagnostics after an architecture finding.
            # Keep the refusal, review requests and the final write guard.
            if not isinstance(error, Refusal) or result["mode"] != "comparison" or single:
                break
            if name == "boundaries":
                if not error.fields.get("findings"):
                    break
            elif "boundaries" not in failed or name == "mutation" or equipment_failed(error):
                break
            failed.add(name)
    for phase in result["phases"]:
        if "status" not in phase:
            phase.update(status="not-run", reason="a previous required phase failed")
    if proof:
        try:
            if not result["refusals"] and "proofs" in completed and args.write:
                proof.write()
        except (OSError, ValueError) as error:
            result["refusals"].append(diagnostic(error))
        finally:
            try:
                proof.close()
            except (OSError, KeyError, ValueError, TypeError, subprocess.SubprocessError) as error:
                result["refusals"].append(diagnostic(error))
    if result["refusals"]:
        return 1
    if result["review"]:
        return 3
    return 0
