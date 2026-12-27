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
REGISTRY_REQUIRED = {
    "owner", "coverage", "cases", "entry", "anchor_match",
    "heap_mib", "workers", "timeout_seconds",
}
REGISTRY_OPTIONAL = {
    "control_match", "broader_constants", "variant_prefixes", "violation_prefixes",
}
CASE_KEYS = {
    "id", "specification", "init", "next", "check_deadlock", "constants",
    "control", "deep", "expected", "invariants", "properties", "variants",
}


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


def canonical_path(value):
    if not isinstance(value, str) or not value or "\\" in value:
        return False
    return not any(part in {"", ".", ".."} for part in value.split("/"))


def parse_data(text):
    data = json.loads(text, object_pairs_hook=unique_object)
    if not isinstance(data, dict) or type(data.get("version")) is not int or data["version"] != 1:
        raise ValueError("Model data requires schema version 1")
    return data


def read_data(path):
    return parse_data(path.read_text(encoding="utf-8"))


def prefixes(data, key):
    values = data.get(key, [])
    if (not isinstance(values, list)
            or not all(isinstance(v, str) and v and v == v.strip() and "\n" not in v and "\r" not in v
                       for v in values)
            or len(values) != len(set(values))):
        raise ValueError(f"Expected unique non-empty prefix strings in {key}")
    return tuple(values)


def valid_constant_value(value):
    return (isinstance(value, str) and bool(value) and value == value.strip()
            and "\n" not in value and "\r" not in value)


def broader_map(data):
    mapping = data.get("broader_constants", {})
    if not isinstance(mapping, dict):
        raise ValueError("Expected broader_constants to be a JSON object")
    for key, rules in mapping.items():
        if not isinstance(key, str) or not OPERATOR.fullmatch(key) or not isinstance(rules, dict) or not rules:
            raise ValueError(f"Invalid broader_constants mapping for {key!r}")
        for narrow, broad in rules.items():
            if not valid_constant_value(narrow) or not valid_constant_value(broad):
                raise ValueError(f"Invalid broader_constants values for {key}")
    return mapping


def read_registry(root):
    doc = read_data(root / REGISTRY)
    if set(doc) != {"version", "models"} or not isinstance(doc["models"], dict):
        raise ValueError("Model registry requires version 1 and a models object")
    models = {}
    for name, data in doc["models"].items():
        if not isinstance(name, str) or not NAME.fullmatch(name):
            raise ValueError(f"Invalid model ID {name!r}")
        if not isinstance(data, dict) or not (REGISTRY_REQUIRED <= data.keys() <= REGISTRY_REQUIRED | REGISTRY_OPTIONAL):
            raise ValueError(f"{name} has missing or unknown registry fields")
        owner = data["owner"]
        if not isinstance(owner, str) or not NAME.fullmatch(owner):
            raise ValueError(f"{name} has an invalid crate owner")
        folder = MODEL_DIR / name
        raw_paths = tuple(data[key] for key in ("coverage", "cases", "entry"))
        if not all(canonical_path(raw) for raw in raw_paths):
            raise ValueError(f"{name} has invalid input paths")
        coverage_raw, cases_raw, entry_raw = raw_paths
        coverage, cases, entry = Path(coverage_raw), Path(cases_raw), Path(entry_raw)
        if (coverage_raw != (folder / "coverage.json").as_posix()
                or cases_raw != (folder / "cases.json").as_posix()
                or entry.parent != folder / "model" or entry.suffix != ".tla"
                or not OPERATOR.fullmatch(entry.stem)):
            raise ValueError(f"{name} has invalid input paths")
        matcher = data["anchor_match"]
        if not isinstance(matcher, str) or matcher not in {"normalized-span", "line-count", "function-line", "function-span"}:
            raise ValueError(f"{name} has an unknown anchor match mode")
        heap, workers, timeout = (data[key] for key in ("heap_mib", "workers", "timeout_seconds"))
        if not all(type(n) is int for n in (heap, workers, timeout)) or not (
                1 <= workers <= 4 and 256 <= heap <= 6144 and 1 <= timeout <= 900):
            raise ValueError(f"{name} needs a bounded TLC execution profile")
        control = data.get("control_match", "exact")
        if not isinstance(control, str) or control not in {"exact", "covering"}:
            raise ValueError(f"{name} has an unknown control match mode")
        models[name] = Registration(
            name, owner, coverage, cases, entry, matcher, heap, workers, timeout,
            control, broader_map(data), prefixes(data, "variant_prefixes"),
            prefixes(data, "violation_prefixes"),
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
            not isinstance(key, str) or not OPERATOR.fullmatch(key) or not valid_constant_value(value)
            for key, value in values.items()):
        raise ValueError("Expected TLC constant names and single-line values")
    return values


def operators(data, key):
    values = data.get(key, [])
    if (not isinstance(values, list)
            or not all(isinstance(v, str) and OPERATOR.fullmatch(v) for v in values)
            or len(values) != len(set(values))):
        raise ValueError(f"Expected unique operator names in {key}")
    return tuple(values)


def read_case(data, defaults):
    if not isinstance(data, dict) or not ({"id", "expected"} <= data.keys() <= CASE_KEYS):
        raise ValueError("Case entry has missing or unknown fields")
    name = data["id"]
    if not isinstance(name, str) or not CASE_ID.fullmatch(name) or {".", ".."}.intersection(name.split("/")):
        raise ValueError(f"Invalid case ID {name!r}")
    directive_keys = ("specification", "init", "next", "check_deadlock")
    directives = {key: data[key] for key in directive_keys if key in data}
    keys = set(directives) - {"check_deadlock"}
    if keys not in ({"specification"}, {"init", "next"}) or not all(
            isinstance(value, str) and OPERATOR.fullmatch(value) for value in directives.values()):
        raise ValueError(f"{name} has invalid TLC directives")
    if "check_deadlock" in directives and directives["check_deadlock"] not in {"TRUE", "FALSE"}:
        raise ValueError(f"{name} has invalid deadlock policy")
    variants = operators(data, "variants")
    overrides = constants(data.get("constants", {}))
    if (overrides.keys() - defaults.keys()) or (set(variants) - defaults.keys()):
        raise ValueError(f"{name} refers to unknown constants")
    invariants = operators(data, "invariants")
    properties = operators(data, "properties")
    if set(invariants) & set(properties):
        raise ValueError(f"{name} cannot list the same operator as invariant and property")
    expected = data["expected"]
    if not (invariants or properties) or (
            expected is not None and (not isinstance(expected, str) or expected not in invariants + properties)):
        raise ValueError(f"{name} must select the expected rule")
    deep = data.get("deep", False)
    if type(deep) is not bool:
        raise ValueError(f"{name} deep must be a boolean")
    control = data.get("control")
    if control is not None and (
            not isinstance(control, str) or not CASE_ID.fullmatch(control)
            or {".", ".."}.intersection(control.split("/"))):
        raise ValueError(f"{name} has an invalid control case ID")
    return Case(name, expected, deep, variants, control,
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
            or control.control is not None or control.directives != case.directives
            or (not case.deep and control.deep)):
        raise ValueError(f"{model.id}/{case.id} needs a passing control under the same TLC directives")
    differences = {key: (case.constants[key], control.constants[key]) for key in case.constants
                   if case.constants[key] != control.constants[key]}
    if not set(case.variants).issubset(differences):
        raise ValueError(f"{model.id}/{case.id} does not alter every named variant input")
    extra = differences.keys() - set(case.variants)
    if model.control_match == "exact":
        matched = not extra and (case.invariants, case.properties) == (control.invariants, control.properties)
    else:
        control_rules = control.invariants if case.expected in case.invariants else control.properties
        matched = (case.expected in control_rules and
                   all(model.broader_constants.get(key, {}).get(differences[key][0]) == differences[key][1]
                       for key in extra))
    if not matched:
        raise ValueError(f"{model.id}/{case.id} has a mismatched control {control.id}")


def load_cases(root, model):
    if not (root / model.entry).is_file():
        raise ValueError(f"{model.id} missing entry {model.entry}")
    data = read_data(root / model.cases)
    if set(data) != {"version", "constants", "cases"} or not isinstance(data["cases"], list):
        raise ValueError(f"{model.id} cases file requires version, constants and a cases list")
    defaults = constants(data["constants"])
    public = [read_case(row, defaults) for row in data["cases"]]
    rows = {case.id: case for case in public}
    if not public or len(rows) != len(public):
        raise ValueError(f"{model.id} needs nonempty data with unique case IDs")
    if not any(not case.deep for case in public):
        raise ValueError(f"{model.id} needs at least one routine case")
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
