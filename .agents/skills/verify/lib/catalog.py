"""Discover verification inputs by owner, and check the accepted crate list."""

import re
import stat
from pathlib import Path

from audit import require, table
from refusals import Refusal

ACCEPTED = ["crate", "boundary-test", "proved", "models"]
ACCEPTANCE = Path("api/formal/accepted.tsv")
LIBRARY_BOUNDARIES = Path("api/formal/accepted-library-boundaries.tsv")
LIBRARY_FIELDS = ["crate", "function", "file", "fingerprint", "reason", "review"]
# Historical snapshots can predate the repository-level proof registries.
PREVIOUS_DATA = Path(".agents/skills/cma-crate-change/data")
ORIGINAL = "function file lines decision status reason predicate client control category".split()
PRIOR = [key for key in ORIGINAL if key != "lines"] + ["crates", "kind"]
COVERAGE = PRIOR[:-1] + ["boundary", "kind"]


def previous_registry(tree, skill):
    """Resolve acceptance in the base snapshot, including pre-move and pre-skill trees."""
    current = tree / ACCEPTANCE
    historical = tree / PREVIOUS_DATA / "accepted.tsv"
    paths = {current, historical, skill / "data/accepted.tsv"}
    present = [p for p in paths if p.exists() or p.is_symlink()]
    require(len(present) <= 1, "ACCEPT-ENTRY", "Ambiguous acceptance registries in the base tree")
    if present:
        return present[0]
    if skill.exists() or skill.is_symlink() or historical.parent.parent.exists():
        return current
    return None


def read_registry(path, *, names=None):
    require(path.is_file(), "ACCEPT-ENTRY", f"Missing acceptance registry {path.name}")
    rows = table(path, ACCEPTED)
    if names is not None:
        rows = [row for row in rows if row["crate"] in names]
    by_name = {row["crate"]: row for row in rows}
    require(len(rows) == len(by_name), "ACCEPT-ENTRY", "Duplicate accepted crate")
    for name, row in by_name.items():
        cmd = row["boundary-test"].split()
        require(len(cmd) == 8 and cmd[:6] == ["cargo", "nextest", "run", "-p", name, "--test"]
                and re.fullmatch(r"[A-Za-z0-9_-]+", cmd[6]) and cmd[7] == "--locked", "BOUNDARY-TARGET",
                f"{name}: expected a locked nextest command naming one boundary test target")
        require(re.fullmatch(r"0|[1-9][0-9]*", row["proved"]), "ACCEPT-COUNT", f"{name}: invalid proof count")
        models = row["models"].split(",")
        require(models == ["-"] or (models == sorted(set(models)) and
                all(re.fullmatch(r"[a-z][a-z0-9-]*", item) for item in models)),
                "ACCEPT-MODELS", f"{name}: list the registered model IDs in order, or use -")
    return by_name


def read_library_boundaries(root, *, names=None):
    """Read the architect-reviewed blocked rows alongside crate acceptance."""
    path = root / LIBRARY_BOUNDARIES
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return {}
    require(stat.S_ISREG(mode) and path.resolve() == root.resolve() / LIBRARY_BOUNDARIES,
            "ACCEPT-REVIEW", f"{LIBRARY_BOUNDARIES}: expected a regular file in the checkout")
    by_crate = {}
    for number, row in enumerate(table(path, LIBRARY_FIELDS), 2):
        crate, function = row["crate"], row["function"]
        if names is not None and crate not in names:
            continue
        file = row["file"].split("/")
        require(re.fullmatch(r"[a-z][a-z0-9_-]*", crate)
                and file[0] == "api" and row["file"].endswith(".rs")
                and all(part not in ("", ".", "..") for part in file)
                and "\\" not in row["file"]
                and re.fullmatch(r"[0-9a-f]{64}", row["fingerprint"])
                and all(value == value.strip() and value.isprintable() and value for value in row.values()),
                "ACCEPT-REVIEW", f"{LIBRARY_BOUNDARIES}:{number}: incomplete or invalid library boundary")
        functions = by_crate.setdefault(crate, {})
        require(function not in functions, "ACCEPT-REVIEW", f"{crate} {function}: duplicate library boundary")
        functions[function] = row
    return by_crate


def boundary_target(registry):
    return registry["boundary-test"].split()[6] if registry else "boundary"


def coverage_directory(crate, *, package_dirs=()):
    """Resolve a table directory without crossing a workspace member boundary."""
    directory = (crate / "formal").resolve(strict=True)
    owner = crate.resolve(strict=True)
    require(directory.is_relative_to(owner), "TABLE-LOCATION",
            f"Coverage directory {crate / 'formal'} resolves outside its package to {directory}")
    for member in package_dirs:
        if member != owner and member.is_relative_to(owner) and directory.is_relative_to(member):
            raise Refusal("TABLE-LOCATION", f"Coverage directory {directory} belongs to nested package {member}")
    return directory


def has_coverage(crate, *, package_dirs=()):
    path = crate / "formal/coverage.tsv"
    try:
        path.parent.lstat()
    except FileNotFoundError:
        return False
    # A dangling or foreign formal directory is invalid even without a table.
    directory = coverage_directory(crate, package_dirs=package_dirs)
    require(stat.S_ISDIR(directory.stat().st_mode), "TABLE-LOCATION", f"Coverage directory is not a directory: {directory}")
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return False
    require(stat.S_ISREG(mode),
            "TABLE-LOCATION", f"Coverage table is not a regular file in its package: {path}")
    return True


def coverage(crate, *, package_name, current_format=False):
    path = crate / "formal/coverage.tsv"
    rows = table(path, COVERAGE if current_format else None)
    if not current_format:
        require(rows and list(rows[0]) in (COVERAGE, PRIOR, ORIGINAL + ["crates", "kind"]),
                "TABLE-FORMAT", f"invalid header in {path}")
    require(all(row["crates"] == package_name for row in rows),
            "TABLE-OWNER", f"{path} must cover exactly {package_name}")
    return rows


def compare_logic(path, rows):
    # The original independent inventory predates the two ownership/classification fields.
    reference = table(path)
    if reference and list(reference[0]) == ORIGINAL:
        keys = [key for key in ORIGINAL if key != "lines"]
        reference = sorted(({key: r[key] for key in keys} for r in reference), key=lambda r: r["function"])
        rows = sorted(({key: r[key] for key in keys} for r in rows), key=lambda r: r["function"])
    require(reference == rows, "TABLE-LOGIC", "coverage and logic tables differ")
