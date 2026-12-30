"""Compare model source inputs and select checks for a Git change."""
from __future__ import annotations

from collections import Counter
from contextlib import nullcontext
import json
import os
from pathlib import Path
import re
import subprocess

from catalog import PREVIOUS_DATA
from context import Checkout
from scope import selection_index
from model_inputs import MODEL_DIR, REGISTRY, SKILL, load_cases, parse_data, read_registry, unique_object

CRATES = Path("api/crates")
FILE = re.compile(r"[\w./-]+\.rs")
SHA = re.compile(r"[0-9a-f]{40}")
FN = re.compile(r"\bfn (\w+)")
SIGNATURE = r"(?m)^([ \t]*)(?:pub(?:\([^\n)]*\))? )?(?:async )?fn "
LEGACY_REGISTRY = SKILL / "data/models.json"
PREVIOUS_MODELS = PREVIOUS_DATA / "models.json"
TOOL_INPUTS = {str(SKILL / "verify"), str(PREVIOUS_MODELS), str(LEGACY_REGISTRY), str(SKILL / "data/tool-pins.json")}
TOOL_DIRS = ("api/formal/", str(SKILL / "lib") + "/")
COVERAGE_REQUIRED = {"root", "sync_commit", "crates", "covers"}
COVERAGE_OPTIONAL = {"writers"}
COVER_REQUIRED = {"file", "functions", "anchors"}
COVER_OPTIONAL = {"model"}
ANCHOR_KEYS = {"text", "function", "occurrences", "guard", "model", "line", "also_models"}


def git(root, *args, allow_missing=False):
    command = ["git", "--no-optional-locks", "--literal-pathspecs", "-C", root, *args]
    index = selection_index(Checkout(Path(root) / SKILL)) if args[0] in {"diff", "ls-files"} else nullcontext(os.environ)
    with index as env:
        run = subprocess.run(command, capture_output=True, text=True, errors="surrogateescape",
                             env={**env, "GIT_NO_LAZY_FETCH": "1"}, timeout=45)
    if run.returncode:
        if allow_missing:
            return None
        raise ValueError(f"Git {args[0]} failed: {run.stderr.strip()}")
    return run.stdout


def commit(root, ref):
    return git(root, "rev-parse", "--verify", "--end-of-options", f"{ref}^{{commit}}").strip()


def ancestor(root, old, new):
    return git(root, "merge-base", old, new, allow_missing=True) == old + "\n"


def names(output):
    return set(output.split("\0")) - {""}


def diff(root, old, new=None, paths=()):
    range_args = [old, new] if new is not None else [old]
    return names(git(root, "diff", "--name-only", "-z", "--no-renames", "--no-ext-diff",
                     *range_args, "--", *paths))


def tracked(root, ref, paths):
    return names(git(root, "ls-tree", "-rz", "--name-only", ref, "--", *paths))


def valid_source_path(path):
    if not isinstance(path, str) or not FILE.fullmatch(path):
        return False
    parts = path.split("/")
    return len(parts) >= 2 and parts[-1] != ".rs" and not any(part in {"", ".", ".."} for part in parts)


def valid_anchor(anchor, mode):
    if not isinstance(anchor, dict) or not ({"text"} <= anchor.keys() <= ANCHOR_KEYS):
        return False
    if not isinstance(anchor["text"], str) or not anchor["text"].strip():
        return False
    if "occurrences" in anchor and (type(anchor["occurrences"]) is not int or anchor["occurrences"] <= 0):
        return False
    if "line" in anchor and (type(anchor["line"]) is not int or anchor["line"] <= 0):
        return False
    for key in ("function", "guard", "model"):
        if key in anchor and (not isinstance(anchor[key], str) or not anchor[key].strip()):
            return False
    if "also_models" in anchor:
        extra = anchor["also_models"]
        if (not isinstance(extra, list) or not extra
                or not all(isinstance(item, str) and item.strip() for item in extra)):
            return False
    if mode == "line-count":
        return "occurrences" in anchor
    if mode in {"function-line", "function-span"}:
        return "function" in anchor
    return True


def read_coverage(text, mode=None):
    record = json.loads(text, object_pairs_hook=unique_object)
    if not isinstance(record, dict) or not (COVERAGE_REQUIRED <= record.keys() <= COVERAGE_REQUIRED | COVERAGE_OPTIONAL):
        raise ValueError("Coverage record must be a JSON object with valid fields")
    if record["root"] != str(CRATES) or not isinstance(record["sync_commit"], str) or not SHA.fullmatch(record["sync_commit"]):
        raise ValueError("Coverage needs api/crates and a full source revision")
    raw_covers = record["covers"]
    if not isinstance(raw_covers, list) or not raw_covers:
        raise ValueError("Coverage requires at least one covered source file")
    writers = record.get("writers", {})
    if not isinstance(writers, dict):
        raise ValueError("Coverage writers must be a JSON object")
    covers = {}
    for row in raw_covers:
        if not isinstance(row, dict) or not (COVER_REQUIRED <= row.keys() <= COVER_REQUIRED | COVER_OPTIONAL):
            raise ValueError("Coverage entry has missing or unknown fields")
        if "model" in row:
            items = row["model"]
            if not isinstance(items, list) or not items or not all(isinstance(item, str) and item.strip() for item in items):
                raise ValueError("Coverage entry model labels must be non-empty strings")
        path = row["file"]
        if not valid_source_path(path):
            raise ValueError(f"Invalid Rust source path {path!r}")
        if path in covers:
            raise ValueError("List every covered file once")
        covers[path] = row["functions"]
    for path in writers:
        if not valid_source_path(path):
            raise ValueError(f"Invalid Rust source path {path!r}")
    if covers.keys() & writers.keys():
        raise ValueError("List every covered file once")
    files = {**covers, **writers}
    crates = sorted({path.split("/")[0] for path in files})
    if not isinstance(record["crates"], list) or crates != record["crates"]:
        raise ValueError(f"Coverage must list the covered crates {crates}")
    for path, functions in files.items():
        if (not isinstance(functions, list) or not functions
                or not all(isinstance(function, str) and function.strip() for function in functions)
                or len(functions) != len(set(functions))):
            raise ValueError(f"Name the covered functions or items in {path}")
    for row in raw_covers:
        anchors = row["anchors"]
        if not isinstance(anchors, list) or not anchors or not all(valid_anchor(anchor, mode) for anchor in anchors):
            raise ValueError(f"Invalid anchors in {row['file']}")
    return record, {str(CRATES / file): items for file, items in files.items()}


def normalize(text):
    return " ".join(text.split())


def function_lines(source):
    function = "(module)"
    for line in source.splitlines():
        match = FN.search(line)
        if match:
            function = match[1]
        yield function, normalize(line)


def function_span_contains(source, function, wanted):
    for match in re.finditer(SIGNATURE + re.escape(function) + r"\b", source):
        rest = source[match.end():]
        opening = re.search(r"[;{]", rest)
        if opening is None or opening[0] == ";":
            continue
        close = re.search(r"(?m)^" + re.escape(match[1]) + r"}\s*$", rest)
        region = source[match.start():match.end() + close.end()] if close else source[match.start():]
        if wanted in normalize(region):
            return True
    return False


def anchor_assertions(record):
    return {
        str(CRATES / entry["file"]): Counter(
            json.dumps([anchor["text"], anchor.get("function"), anchor.get("occurrences")])
            for anchor in entry["anchors"]
        )
        for entry in record["covers"]
    }


def removed_anchors(prior, record):
    old = anchor_assertions(prior)
    new = anchor_assertions(record)
    return {path for path, anchors in old.items() if anchors - new.get(path, Counter())}


def missing_anchors(source, anchors, mode):
    if mode == "normalized-span":
        body = normalize(source)
        return [anchor for anchor in anchors if normalize(anchor["text"]) not in body]
    if mode == "line-count":
        counts = Counter(line.strip() for line in source.splitlines())
        return [anchor for anchor in anchors if counts[anchor["text"]] < anchor["occurrences"]]
    if mode == "function-line":
        lines = set(function_lines(source))
        return [anchor for anchor in anchors
                if (anchor["function"], normalize(anchor["text"])) not in lines]
    return [anchor for anchor in anchors
            if not function_span_contains(source, anchor["function"], normalize(anchor["text"]))]


def read_source(root, path, revision):
    if revision is not None:
        return git(root, "show", f"{revision}:{path}", allow_missing=True)
    source = root / path
    return source.read_text(encoding="utf-8") if source.is_file() else None


def compare(root, model, record, files, revision):
    sync = commit(root, record["sync_commit"])
    changed = diff(root, sync, revision, files)
    present = tracked(root, sync, files)
    missing = [{"file": path, "reason": "missing-at-source-pin"} for path in sorted(files.keys() - present)]
    for entry in record["covers"]:
        path = str(CRATES / entry["file"])
        source = read_source(root, path, revision)
        if source is None:
            missing.append({"file": path, "reason": "missing-source-file"})
            continue
        for anchor in missing_anchors(source, entry["anchors"], model.anchor_match):
            missing.append({
                "file": path,
                "function": anchor.get("function") or entry["functions"],
                "action": anchor.get("guard") or anchor.get("model") or anchor["text"],
                "reason": "missing-anchor",
            })
    for file in record.get("writers", {}):
        path = str(CRATES / file)
        if read_source(root, path, revision) is None:
            missing.append({"file": path, "reason": "missing-writer-file"})
    status = "missing" if missing else "drift" if changed else "match"
    return {
        "model": model.id, "owner": model.owner, "sync_commit": sync,
        "revision": revision or "working-tree", "status": status,
        "files": len(files), "anchors": sum(len(entry["anchors"]) for entry in record["covers"]),
        "changed": [{"file": path, "items": files[path]} for path in sorted(changed)],
        "missing": missing,
    }


def load_coverage(root, model):
    record, files = read_coverage((root / model.coverage).read_text(encoding="utf-8"), model.anchor_match)
    if model.owner not in record["crates"]:
        raise ValueError(f"{model.id} owner must be one of its covered crates")
    return record, files


def compare_models(root, *, revision=None, inputs_root=None):
    """Compare every registered coverage record to a revision or the working tree."""
    root = Path(root).resolve()
    inputs = Path(inputs_root).resolve() if inputs_root is not None else root
    ref = commit(root, revision) if revision is not None else None
    return {name: compare(root, model, *load_coverage(inputs, model), ref)
            for name, model in read_registry(inputs).items()}


def previous_models(root, base):
    if base is None:
        return set()
    paths = tracked(root, base, (MODEL_DIR,))
    models = {Path(path).parent.name for path in paths if Path(path).name == "coverage.json"}
    for path in sorted(tracked(root, base, (REGISTRY, LEGACY_REGISTRY, PREVIOUS_MODELS))):
        old_registry = git(root, "show", f"{base}:{path}")
        old_data = parse_data(old_registry)
        if set(old_data) != {"version", "models"} or not isinstance(old_data["models"], dict):
            raise ValueError("Invalid base model registry")
        models.update(old_data["models"])
    return models


def changes_since(root, base, head, include_worktree):
    if base is None:
        return None, set()
    start = git(root, "merge-base", base, head).strip()
    paths = diff(root, start, None if include_worktree else head)
    if include_worktree:
        paths |= names(git(root, "ls-files", "--others", "--exclude-standard", "-z"))
    return start, paths


def plan_models(root, *, base=None, head="HEAD", changed_paths=None, changed_crates=(),
                include_worktree=True, force_all=False, inputs_root=None, allow_missing=False,
                select_crates_only=False):
    """Return selected model IDs, source comparisons and gate refusals."""
    root = Path(root).resolve()
    inputs = Path(inputs_root).resolve() if inputs_root is not None else root
    base_ref = commit(root, base) if base is not None else None
    head_ref = commit(root, head)
    start, observed = changes_since(root, base_ref, head_ref, include_worktree)
    paths = observed if changed_paths is None else {str(path) for path in changed_paths}
    # The caller can narrow selection, while observed edits still affect the gate.
    checked_paths = observed | paths
    registry = read_registry(inputs)
    selected, refusals, reports = [], [], []
    previous = previous_models(root, base_ref)
    base_coverage = tracked(root, base_ref, (MODEL_DIR,)) if base_ref else set()
    for name in sorted(previous - registry.keys()):
        refusals.append({"code": "MODEL_REGISTRATION_REMOVED", "model": name})
    all_models = (force_all or bool(checked_paths.intersection(TOOL_INPUTS))
                  or any(path.startswith(TOOL_DIRS) for path in checked_paths))
    for name, model in registry.items():
        if allow_missing and not (inputs / model.coverage).is_file():
            continue
        record, files = load_coverage(inputs, model)
        prior, prior_files = None, {}
        completes_import = name in previous and str(model.coverage) not in base_coverage
        if name in previous and not completes_import:
            prior, prior_files = read_coverage(git(root, "show", f"{base_ref}:{model.coverage}"))
        crates = set(record["crates"]) | set(prior["crates"] if prior else ())
        prefixes = tuple(f"{CRATES}/{crate}/" for crate in sorted(crates))
        folder = str(model.cases.parent)
        selected_crate = bool(crates.intersection(changed_crates))
        check_inputs = (all_models or completes_import or selected_crate
                        or any(path.startswith(folder + "/") for path in checked_paths)
                        or (not select_crates_only and any(path.startswith(prefixes) for path in paths)))
        cases_present = True if not allow_missing else (
            (inputs / model.cases).is_file() and (inputs / model.entry).is_file()
        )
        if check_inputs and cases_present:
            load_cases(inputs, model)
            if not select_crates_only or selected_crate:
                selected.append(name)
        touched = checked_paths.intersection(files.keys() | prior_files.keys())
        affected = touched | (prior_files.keys() - files.keys())
        if prior is not None:
            affected |= removed_anchors(prior, record)
        moved = prior is not None and prior["sync_commit"] != record["sync_commit"]
        receipt = compare(root, model, record, files, None if include_worktree else head_ref)
        reports.append(receipt)
        if receipt["status"] == "missing":
            refusals.append({"code": "MODEL_SOURCE_ANCHOR_MISSING", "model": name})
        elif receipt["status"] == "drift" and (check_inputs or moved or touched):
            refusals.append({"code": "MODEL_SOURCE_DRIFT", "model": name,
                             "files": [row["file"] for row in receipt["changed"]]})
        if prior is not None and affected and (not moved or str(model.coverage) not in checked_paths):
            refusals.append({"code": "MODEL_SOURCE_REFRESH_REQUIRED", "model": name, "files": sorted(affected)})
        if moved and affected and start is not None and ancestor(root, receipt["sync_commit"], start):
            refusals.append({"code": "MODEL_SOURCE_PIN_PREDATES_CHANGE", "model": name})
        if not ancestor(root, receipt["sync_commit"], head_ref):
            refusals.append({"code": "MODEL_SOURCE_PIN_OUTSIDE_HISTORY", "model": name})
    return {"selected": selected, "source": reports, "refusals": refusals}
