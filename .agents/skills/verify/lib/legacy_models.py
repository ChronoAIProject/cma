"""Execute registered bounded models for the crate-change tool."""
from __future__ import annotations

import json
from pathlib import Path

from model_inputs import load_cases, read_registry, select_cases
import tlc


def execution_order(rows, selected):
    ordered = {}
    for case in selected:
        if case.control is not None:
            ordered.setdefault(case.control, rows[case.control])
        ordered.setdefault(case.id, case)
    return tuple(ordered.values())


def read_suites(root, model_ids=None, *, case_ids=(), quick=False, deep=False, include_deep=False,
                probe=None):
    registry = read_registry(root)
    names = tuple(dict.fromkeys(model_ids)) if model_ids is not None else tuple(registry)
    if set(names) - registry.keys():
        raise ValueError(f"Unknown model IDs: {', '.join(sorted(set(names) - registry.keys()))}")
    suites = {}
    for name in names:
        model = registry[name]
        rows = load_cases(root, model)
        selected = select_cases(rows, case_ids, quick, deep, include_deep, probe)
        suites[name] = (model, execution_order(rows, selected))
    return suites


def run_models(root, out, model_ids=None, *, case_ids=(), quick=False, deep=False, include_deep=False,
               probe=None, before_case=None, emit=None):
    """Run TLC serially. Return per-model lists of JSON-safe case results."""
    root = Path(root).resolve()
    suites = read_suites(root, model_ids, case_ids=case_ids, quick=quick, deep=deep,
                         include_deep=include_deep, probe=probe)
    if not suites:
        return {}
    java, jar = tlc.tools()
    out = Path(out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        raise ValueError("TLC output directory must be new or empty")
    result = {}
    for name, (model, cases) in suites.items():
        folder = out / name
        folder.mkdir()
        cases_run = {}
        with (folder / "results.jsonl").open("w", encoding="utf-8") as stream:
            for index, case in enumerate(cases, start=1):
                if before_case is not None:
                    before_case(name, case.id)
                if case.control and not cases_run[case.control].ok:
                    check = tlc.blocked(case)
                else:
                    leaf = case.id.replace("/", "-")
                    check = tlc.run(java, jar, root / model.entry, model, case, folder / f"{index:03d}-{leaf}")
                cases_run[case.id] = check
                stream.write(json.dumps(check.as_dict()) + "\n")
                stream.flush()
                if emit is not None:
                    emit(name, check)
        result[name] = [check.as_dict() for check in cases_run.values()]
    return result
