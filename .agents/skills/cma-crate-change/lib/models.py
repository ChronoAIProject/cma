"""Select and execute the legacy model phase through the contributor command."""

from tempfile import TemporaryDirectory

from legacy_models import run_models
from model_drift import plan_models
from model_inputs import load_cases, read_registry
from refusals import Refusal, diagnostic, require


def selection(checkout, scope, mode):
    registry = read_registry(checkout.root)
    missing = []
    for key, row in sorted(registry.items()):
        absent = [str(rel) for rel in (row.coverage, row.cases, row.entry)
                  if not (checkout.root / rel).is_file()]
        if absent:
            missing.append((key, absent))
    if missing:
        # A partial import cannot classify an API edit as outside its coverage.
        relevant = mode == "push" or bool(scope.crates) or any(path.startswith("api/") for path in scope.paths)
        if relevant:
            checks = [{"id": key, "reason": "registered source coverage or model input is missing"}
                      for key, _ in missing]
            failures = [diagnostic(Refusal("MODEL-INPUT", f"{key}: missing {', '.join(paths)}"))
                        for key, paths in missing]
            return checks, [], failures
        return [], [], []
    report = plan_models(checkout.root, base=scope.base, head=scope.head, changed_paths=scope.paths,
                         changed_crates=scope.crates, force_all=mode == "push" or scope.full and mode != "acceptance")
    checks = []
    for key in sorted(report["selected"]):
        entries = load_cases(checkout.root, registry[key])
        optional = sorted(case.id for case in entries.values() if case.deep)
        checks.append({"id": key, "reason": "full branch check" if mode == "push" else "affected registered model",
                       "routine_cases": len(entries) - len(optional), "deep_cases": optional,
                       "include_deep": mode == "push"})
    failures = [diagnostic(Refusal(row["code"], f"{row['model']}: {row.get('files', [])}"))
                for row in report["refusals"]]
    return checks, report["source"], failures


def run(checkout, plan, refusals):
    require(not refusals, refusals[0]["code"] if refusals else "MODEL-INPUT",
            "\n".join(item["detail"] for item in refusals))
    with TemporaryDirectory(prefix="cma-tlc-") as folder:
        data = run_models(checkout.root, folder, [row["id"] for row in plan],
                          include_deep=any(row.get("include_deep") for row in plan))
        failed = []
        for model, cases in data.items():
            require(cases, "MODEL-CASE", f"{model}: no model case executed")
            for case in cases:
                if not case["ok"]:
                    failed.append(f"{model}/{case['case']}: {case['status']} {case['rule']}")
                case.pop("log", None)
                case.pop("seconds", None)
        if failed:
            raise Refusal("MODEL-CASE", "\n".join(failed), model_cases=data)
    return data
