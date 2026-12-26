"""Select and execute the legacy model phase through the contributor command."""

from tempfile import TemporaryDirectory

from legacy_models import run_models
from model_drift import MODEL_DIR, TOOL_DIRS, TOOL_INPUTS, commit, plan_models, tracked
from model_inputs import load_cases, read_registry
from refusals import Refusal, diagnostic, require


def refusal_detail(row, source_by_model):
    model = row["model"]
    code = row["code"]
    files = row.get("files")
    if files:
        return f"{model}: {', '.join(files)}"
    source = source_by_model.get(model)
    if code == "MODEL_SOURCE_ANCHOR_MISSING" and source and source.get("missing"):
        items = list(dict.fromkeys(f"{item['file']} ({item['reason']})" for item in source["missing"]))
        return f"{model}: missing {', '.join(items)}"
    if code == "MODEL_SOURCE_PIN_PREDATES_CHANGE":
        pin = source["sync_commit"] if source else "unknown"
        return f"{model}: source pin {pin} predates changed covered source"
    if code == "MODEL_SOURCE_PIN_OUTSIDE_HISTORY":
        pin = source["sync_commit"] if source else "unknown"
        return f"{model}: source pin {pin} is outside tested history"
    if code == "MODEL_REGISTRATION_REMOVED":
        return f"{model}: registered model was removed"
    return f"{model}: {code}"


def selection(checkout, scope, mode):
    registry = read_registry(checkout.root)
    missing = {}
    for key, row in sorted(registry.items()):
        absent = [str(rel) for rel in (row.coverage, row.cases, row.entry)
                  if not (checkout.root / rel).is_file()]
        if absent:
            missing[key] = absent
    changed_paths = [] if mode == "acceptance" else scope.paths
    report = plan_models(
        checkout.root,
        base=scope.base,
        head=scope.head,
        changed_paths=changed_paths,
        changed_crates=scope.crates,
        force_all=mode == "push" or scope.full and mode != "acceptance",
        allow_missing=bool(missing),
    )
    checks = []
    for key in sorted(report["selected"]):
        if key in missing:
            continue
        entries = load_cases(checkout.root, registry[key])
        optional = sorted(case.id for case in entries.values() if case.deep)
        checks.append({"id": key, "reason": "full branch check" if mode == "push" else "affected registered model",
                       "routine_cases": len(entries) - len(optional), "deep_cases": optional,
                       "include_deep": mode == "push"})
    source_by_model = {row["model"]: row for row in report["source"]}
    failures = [diagnostic(Refusal(row["code"], refusal_detail(row, source_by_model)))
                for row in report["refusals"]]
    if missing:
        # A partial import cannot classify an API edit as outside its coverage.
        relevant = (
            mode == "push"
            or bool(scope.crates)
            or any(path.startswith("api/") or path in TOOL_INPUTS or path.startswith(TOOL_DIRS) for path in scope.paths)
            or bool(checks)
            or bool(failures)
        )
        base_tracked = set()
        if not relevant and scope.base:
            base_tracked = tracked(checkout.root, commit(checkout.root, scope.base), (MODEL_DIR,))
        missing_checks = []
        missing_failures = []
        for key, paths in missing.items():
            if relevant or any(path in base_tracked for path in paths):
                missing_checks.append({"id": key, "reason": "registered source coverage or model input is missing"})
                missing_failures.append(diagnostic(Refusal("MODEL-INPUT", f"{key}: missing {', '.join(paths)}")))
        if missing_checks:
            checks = sorted([*checks, *missing_checks], key=lambda item: item["id"])
            failures = [*missing_failures, *failures]
    return checks, report["source"], failures


def run(checkout, plan, refusals):
    if refusals:
        if len(refusals) == 1:
            raise Refusal(refusals[0]["code"], refusals[0]["detail"])
        primary = refusals[0]
        additional = [item if "fix" in item else diagnostic(Refusal(item["code"], item["detail"]))
                      for item in refusals[1:]]
        summary = "\n".join(f"[{item['code']}] {item['detail']}" for item in refusals)
        raise Refusal(primary["code"], summary, additional_refusals=additional)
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
