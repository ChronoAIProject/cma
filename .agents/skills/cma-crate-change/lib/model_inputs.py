"""Read registered TLC model entries and their case data."""
from __future__ import annotations

from dataclasses import dataclass
import json
from pathlib import Path
import re

SKILL = Path(".agents/skills/cma-crate-change")
REGISTRY = SKILL / "data/models.json"
MODEL_DIR = Path("api/tests/integration/models")
NAME = re.compile(r"[a-z][a-z0-9-]*")
CASE_ID = re.compile(r"[A-Za-z0-9_+.-]+(?:/[A-Za-z0-9_+.-]+)*")
OPERATOR = re.compile(r"[A-Za-z][A-Za-z0-9_]*")


@dataclass(frozen=True)
class Registration:
    id: str
    owner: str
    coverage: Path
    cases: Path
    entry: Path
    anchor_match: str
    heap_mib: int
    workers: int
    timeout_seconds: int
    control_match: str
    broader_constants: dict
    variant_prefixes: tuple[str, ...]
    violation_prefixes: tuple[str, ...]


def unique_object(pairs):
    values = dict(pairs)
    if len(values) != len(pairs):
        raise ValueError("Duplicate keys in model data")
    return values


def parse_data(text):
    data = json.loads(text, object_pairs_hook=unique_object)
    if data.get("version") != 1:
        raise ValueError("Model data requires schema version 1")
    return data


def read_data(path):
    return parse_data(path.read_text(encoding="utf-8"))


def read_registry(root):
    entries = read_data(root / REGISTRY)["models"]
    models = {}
    for name, data in entries.items():
        if not NAME.fullmatch(name):
            raise ValueError(f"Invalid model ID {name}")
        owner = data["owner"]
        if not NAME.fullmatch(owner):
            raise ValueError(f"{name} has an invalid crate owner")
        folder = MODEL_DIR / name
        coverage, cases, entry = (Path(data[key]) for key in ("coverage", "cases", "entry"))
        if (coverage != folder / "coverage.json" or cases != folder / "cases.json"
                or entry.parent != folder / "model" or entry.suffix != ".tla"):
            raise ValueError(f"{name} has invalid input paths")
        matcher = data["anchor_match"]
        if matcher not in {"normalized-span", "line-count", "function-line", "function-span"}:
            raise ValueError(f"{name} has an unknown anchor match mode")
        heap, workers, timeout = (data[key] for key in ("heap_mib", "workers", "timeout_seconds"))
        if not all(type(n) is int for n in (heap, workers, timeout)) or not (
                1 <= workers <= 4 and 256 <= heap <= 6144 and 1 <= timeout <= 900):
            raise ValueError(f"{name} needs a bounded TLC execution profile")
        control = data.get("control_match", "exact")
        if control not in {"exact", "covering"}:
            raise ValueError(f"{name} has an unknown control match mode")
        models[name] = Registration(
            name, owner, coverage, cases, entry, matcher, heap, workers, timeout,
            control, data.get("broader_constants", {}), tuple(data.get("variant_prefixes", [])),
            tuple(data.get("violation_prefixes", [])),
        )
    return models


@dataclass(frozen=True)
class Case:
    id: str
    expected: str | None
    deep: bool
    variants: tuple[str, ...]
    control: str | None
    constants: dict
    directives: dict
    invariants: tuple[str, ...]
    properties: tuple[str, ...]

    def config(self):
        lines = [f"{key.upper()} {value}" for key, value in self.directives.items()]
        lines += ["CONSTANTS"]
        lines += [f"  {name} = {value}" for name, value in self.constants.items()]
        if self.invariants:
            lines += ["INVARIANTS", *self.invariants]
        if self.properties:
            lines += ["PROPERTIES", *self.properties]
        return "\n".join(lines) + "\n"


def constants(values):
    if not isinstance(values, dict) or any(
            not OPERATOR.fullmatch(key) or not isinstance(value, str) or not value.strip()
            or "\n" in value or "\r" in value for key, value in values.items()):
        raise ValueError("Expected TLC constant names and single-line values")
    return values


def operators(data, key):
    values = data.get(key, [])
    if not isinstance(values, list) or not all(isinstance(v, str) and OPERATOR.fullmatch(v) for v in values):
        raise ValueError(f"Expected operator names in {key}")
    return tuple(values)


def read_case(data, defaults):
    name = data["id"]
    if not CASE_ID.fullmatch(name) or {".", ".."}.intersection(name.split("/")):
        raise ValueError(f"Invalid case ID {name}")
    directive_keys = ("specification", "init", "next", "check_deadlock")
    directives = {key: data[key] for key in directive_keys if key in data}
    keys = set(directives) - {"check_deadlock"}
    if keys not in ({"specification"}, {"init", "next"}) or not all(
            OPERATOR.fullmatch(value) for value in directives.values()):
        raise ValueError(f"{name} has invalid TLC directives")
    if "check_deadlock" in directives and directives["check_deadlock"] not in {"TRUE", "FALSE"}:
        raise ValueError(f"{name} has invalid deadlock policy")
    variants = operators(data, "variants")
    overrides = constants(data.get("constants", {}))
    if (overrides.keys() - defaults.keys()) or (set(variants) - defaults.keys()):
        raise ValueError(f"{name} refers to unknown constants")
    invariants = operators(data, "invariants")
    properties = operators(data, "properties")
    expected = data["expected"]
    if not (invariants or properties) or (expected is not None and expected not in invariants + properties):
        raise ValueError(f"{name} must select the expected rule")
    deep = data.get("deep", False)
    if not isinstance(deep, bool):
        raise ValueError(f"{name} deep must be a boolean")
    return Case(name, expected, deep, variants, data.get("control"),
                {**defaults, **overrides}, directives, invariants, properties)


def validate_control(model, case, rows):
    if case.id.startswith(model.variant_prefixes) and not case.variants:
        raise ValueError(f"{model.id}/{case.id} must change a guard input")
    if case.id.startswith(model.violation_prefixes) and case.expected is None:
        raise ValueError(f"{model.id}/{case.id} must name an expected violation")
    required = bool(case.variants) and (model.control_match == "exact" or case.expected is not None)
    if not required and case.control is None:
        return
    control = rows.get(case.control)
    if (not case.variants or control is None or control.variants or control.expected is not None
            or control.control is not None or control.directives != case.directives):
        raise ValueError(f"{model.id}/{case.id} needs a passing control under the same TLC directives")
    differences = {key: (case.constants[key], control.constants[key]) for key in case.constants
                   if case.constants[key] != control.constants[key]}
    if not set(case.variants).issubset(differences):
        raise ValueError(f"{model.id}/{case.id} does not alter every named variant input")
    extra = differences.keys() - set(case.variants)
    if model.control_match == "exact":
        matched = not extra and (case.invariants, case.properties) == (control.invariants, control.properties)
    else:
        matched = (case.expected in control.invariants + control.properties and
                   all(model.broader_constants.get(key, {}).get(differences[key][0]) == differences[key][1]
                       for key in extra))
    if not matched:
        raise ValueError(f"{model.id}/{case.id} has a mismatched control {control.id}")


def load_cases(root, model):
    if not (root / model.entry).is_file():
        raise ValueError(f"{model.id} missing entry {model.entry}")
    data = read_data(root / model.cases)
    defaults = constants(data["constants"])
    public = [read_case(row, defaults) for row in data["cases"]]
    rows = {case.id: case for case in public}
    if not public or len(rows) != len(public):
        raise ValueError(f"{model.id} needs nonempty data with unique case IDs")
    for case in public:
        validate_control(model, case, rows)
    return rows


def select_cases(rows, case_ids=(), quick=False, deep=False, include_deep=False, probe=None):
    unknown = set(case_ids) - rows.keys()
    if unknown:
        raise ValueError(f"Unknown case IDs: {', '.join(sorted(unknown))}")
    selected = [case for case in rows.values()
                if (not case_ids or case.id in case_ids)
                and (not quick or case.id.startswith("base/"))
                and (not deep or case.deep)
                and (case_ids or deep or include_deep or not case.deep)
                and (probe is None or probe in case.variants)]
    if not selected:
        raise ValueError("No matching cases")
    return selected
