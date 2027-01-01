"""The contributor command and the api/formal compatibility dispatch."""

import argparse
from contextlib import redirect_stdout
import json
from pathlib import Path
import subprocess
import sys

from context import Checkout
import contributor
import pipeline
from refusals import Refusal, describe, diagnostic, entries, manual, require
import setup_tools


class Parser(argparse.ArgumentParser):
    def error(self, message):
        raise Refusal("CLI-OPTIONS", message)


def parser():
    cli = Parser(prog="verify", description="Develop and verify a change to CMA's Rust workspace.")
    commands = cli.add_subparsers(required=True, dest="command")
    commands.add_parser("setup", help="install or verify the pinned tools")
    for name, help_text in (("plan", "list the affected packages, functions and checks"),
                            ("check", "run the selected checks")):
        action = commands.add_parser(name, help=help_text)
        action.add_argument("--base", help="comparison commit, or a Git tree with --only-crate")
        action.add_argument("--crate", action="append", default=[], help="include this package in addition to the affected set (repeatable)")
        action.add_argument("--only-crate", metavar="PACKAGE", help="diagnose comparison phases for a single package")
        action.add_argument("--json", action="store_true", help="emit machine-readable output")
        group = action.add_mutually_exclusive_group()
        group.add_argument("--push", action="store_true", help="check the whole branch")
        group.add_argument("--accept", action="store_true", help="qualify one whole package")
        if name == "check":
            action.add_argument("--review-input", type=Path, help="independent hand-edit evidence for acceptance")
            action.add_argument("--write", action="store_true", help="refresh generated coverage after proofs pass")
            action.add_argument("--phase", choices=pipeline.PHASES, help="run one phase for diagnosis")
        else:
            action.set_defaults(phase=None, review_input=None)
    action = commands.add_parser("scaffold", help="create template files for a crate or a function")
    action.add_argument("kind", choices=["crate", "function"])
    action.add_argument("--crate", required=True)
    action.add_argument("--function", help="full compiler function identity")
    action.add_argument("--control", help="identifier for the proof control files and boundary test case")
    for name in ("charter", "who-may-use"):
        action = commands.add_parser(name, help="read a crate's charter" if name == "charter" else "check caller placement")
        action.add_argument("--crate", required=True)
        if name == "who-may-use":
            action.add_argument("--caller")
        else:
            action.add_argument("--docs", action="store_true", help="render the charter with rustdoc")
    explain = commands.add_parser("explain", help="describe a refusal and how to resolve it")
    explain.add_argument("code", nargs="?", help="omit the code to render the refusal table")
    action = commands.add_parser("baseline", help="diagnose one crate on its exact source snapshot")
    action.add_argument("--base", required=True, help="the commit checked out at HEAD")
    action.add_argument("--crate", required=True)
    action.add_argument("--json", action="store_true", help="emit machine-readable phase results")
    commands.add_parser("self-test", help="run the skill fixture and command examples")
    return cli


def emit(result, as_json):
    if as_json:
        print(json.dumps(result, sort_keys=True, ensure_ascii=True, indent=2))
        return
    summary = result["selection"]
    print(f"{result['mode']} against {summary['base'] or 'the current revision'}")
    print(f"Result: {result['status']}")
    print(f"Selection: {summary['reason']}")
    print("Crates:", ", ".join(summary["crates"]) or "none")
    print("Affected packages:", ", ".join(summary["affected"]) or "none")
    print("Images for CI:", ", ".join(summary["images"]) or "none")
    for phase in result["phases"]:
        state = phase.get("status", "required" if phase["required"] else "not-applicable")
        print(f"{phase['id']}: {state}" + (f" ({phase['reason']})" if phase["reason"] else ""))
    for model in result["models"]:
        print(f"{model['id']}: {model['reason']}")
    for name, (suites, pending) in result["suites"].items():
        for suite in suites:
            print(f"{name}: {suite['id']} in {suite['package']}::{suite['target']}")
        for rule in pending:
            print(f"{name}: missing registration for {rule}")
    for fn in result["functions"]:
        print(f"{fn['crate']} {fn['function']} {fn['change']} {fn['file']}:{fn['line']}")
        for item in fn["actions"]:
            print(f"  {item['id']} {item['detail']}")
    for item in result["review"]:
        print(json.dumps(item, ensure_ascii=True, sort_keys=True))
    for error in result["refusals"]:
        print(f"[{error['code']}] {error['detail']}\n{error['fix']}", file=sys.stderr)


def compatibility(checkout, argv):
    if argv and argv[0] in {"setup", "plan", "scaffold", "charter", "who-may-use", "check",
                            "baseline", "explain", "self-test"}:
        return main(checkout.skill, argv)
    if "--plan" in argv:
        return main(checkout.skill, ["plan", *(arg for arg in argv if arg != "--plan")])
    if "--base" in argv or any(arg.startswith("--base=") for arg in argv):
        return main(checkout.skill, ["check", *argv])
    legacy = Parser(prog="api/formal/run.sh", description="Compatibility entry for OpenChrono's verify command.")
    legacy.add_argument("--crate", action="append", default=[])
    legacy.add_argument("--json", action="store_true")
    legacy.add_argument("--logic", type=Path)
    mode = legacy.add_mutually_exclusive_group()
    for name in ("quick", "drift", "audit-only", "write"):
        mode.add_argument("--" + name, action="store_true")
    args = legacy.parse_args(argv)
    if args.logic is not None:
        args.logic = args.logic.resolve()
    from proof_pipeline import compatibility_check
    with checkout.activated(), redirect_stdout(sys.stderr):
        results = compatibility_check(checkout, args)
    if args.json:
        print(json.dumps(results, sort_keys=True, indent=2))
    else:
        for name, result in sorted(results.items()):
            print(f"{name}: {result}")
    return 0


def main(skill, argv=None):
    argv = sys.argv[1:] if argv is None else argv
    checkout = Checkout(Path(skill))
    try:
        if argv and argv[0] == "compat":
            return compatibility(checkout, argv[1:])
        args = parser().parse_args(argv)
        if getattr(args, "review_input", None):
            args.review_input = args.review_input.resolve()
        match args.command:
            case "setup":
                setup_tools.install(checkout)
            case "plan" | "check":
                with checkout.activated(), redirect_stdout(sys.stderr):
                    result, packages, selection = pipeline.plan(checkout, args)
                    if args.command == "plan":
                        code = pipeline.populate_plan(checkout, result, packages, selection)
                    else:
                        code = pipeline.run(checkout, args, result, packages, selection)
                result["status"] = {0: "passed", 1: "failed", 3: "review-required"}[code]
                emit(result, args.json)
                return code
            case "baseline":
                with checkout.activated(), redirect_stdout(sys.stderr):
                    result = pipeline.module("baseline", "crate baseline").run(checkout, args)
                if args.json:
                    print(json.dumps(result, sort_keys=True, ensure_ascii=True, indent=2))
                else:
                    print(f"{result['crate']} at {result['source']}: {result['status']}")
                    for phase in ("inventory", "proofs", "controls"):
                        print(f"{phase}: {result[phase]['status']}")
                    for refusal in result["refusals"]:
                        print(f"[{refusal['code']}] {refusal['detail']}", file=sys.stderr)
                if first := next(iter(result["refusals"]), None):
                    print(f"First baseline refusal [{first['code']}] {first['detail']}", file=sys.stderr)
                return int(result["status"] != "passed")
            case "charter" | "who-may-use":
                if getattr(args, "docs", False):
                    _, package = contributor.package(checkout, args.crate)
                    pipeline.module("boundary_pipeline", "charter documentation").docs(checkout, package)
                else:
                    print(contributor.declaration(checkout, args.crate, getattr(args, "caller", None),
                                                  args.command == "who-may-use"))
            case "scaffold":
                if args.kind == "function":
                    require(args.function, "CLI-OPTIONS", "Function scaffolding requires --function")
                    paths = contributor.scaffold_function(checkout, args.crate, args.function, args.control)
                else:
                    require(not (args.function or args.control), "CLI-OPTIONS", "Crate scaffolding takes only --crate")
                    paths = contributor.scaffold_crate(checkout, args.crate)
                print("\n".join(paths))
            case "explain":
                if args.code is None:
                    print(manual())
                else:
                    catalog = entries()
                    require(args.code in catalog, "CLI-OPTIONS", f"Unknown refusal {args.code!r}")
                    row = catalog[args.code]
                    print(f"[{args.code}] {row['meaning']}\n{row['fix']}")
            case "self-test":
                setup_tools.verify_installed(checkout)
                with checkout.activated(installed=True):
                    pipeline.module("self_test", "skill self-test").run(checkout)
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        if "--json" in argv:
            print(json.dumps({"schema": 1, "status": "failed", "review": [], "refusals": [diagnostic(error)]},
                             ensure_ascii=True, sort_keys=True, indent=2))
        else:
            print(describe(error), file=sys.stderr)
        return 1
    return 0
