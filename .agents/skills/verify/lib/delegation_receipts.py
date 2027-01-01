"""Apply named architect reviews to exact one-crate self-comparisons."""

from hashlib import sha256
import json
from pathlib import Path
import re
import stat
import subprocess
import tomllib

from audit import table
from catalog import ACCEPTANCE, LIBRARY_BOUNDARIES
from refusals import require

DELEGATION_RECEIPTS = Path("api/formal/reviewed-delegations.tsv")
FIELDS = ["crate", "function", "file", "source", "product", "delegation", "review"]
RECEIPT_PATHS = (ACCEPTANCE, LIBRARY_BOUNDARIES, DELEGATION_RECEIPTS)
CRATE_PRODUCT = "crate-v1:"
CARGO_INPUTS = ("api/Cargo.toml", "api/rust-toolchain.toml", "api/rust-toolchain", "api/.cargo",
                "rust-toolchain.toml", "rust-toolchain", ".cargo")
LOCK_DEPENDENCY = re.compile(r"([^ ]+)(?: ([^ ]+)(?: \(([^)]+)\))?)?")


def product_fingerprint(checkout, revision):
    """Bind the receipt to every Git-tracked input outside Verify and review registries."""
    files = checkout.git("--no-replace-objects", "ls-tree", "-r", "-z", "--full-tree",
                         revision, text=False).stdout.split(b"\0")
    metadata = {path.as_posix().encode("utf-8") for path in RECEIPT_PATHS}
    tool = checkout.skill.relative_to(checkout.root).as_posix().encode("utf-8") + b"/"
    entries = (entry for entry in files if entry
               and (path := entry.split(b"\t", 1)[1]) not in metadata and not path.startswith(tool))
    return sha256(b"\0".join(entries)).hexdigest()


def _locked_packages(checkout, revision, name):
    """Read the selected package's complete lock graph, using exact Cargo IDs."""
    lock = tomllib.loads(checkout.git("--no-replace-objects", "show", f"{revision}:api/Cargo.lock").stdout)
    by_name = {}
    for package in lock["package"]:
        by_name.setdefault(package["name"], []).append(package)
    roots = [package for package in by_name.get(name, ()) if "source" not in package]
    require(len(roots) == 1, "ACCEPT-REVIEW", f"Cannot bind {name} to one workspace package in Cargo.lock")
    pending = roots
    seen = {}
    while pending:
        package = pending.pop()
        identity = package["name"], package["version"], package.get("source", "")
        if identity in seen:
            continue
        seen[identity] = package
        for dependency in package.get("dependencies", ()):
            match = LOCK_DEPENDENCY.fullmatch(dependency)
            require(match is not None, "ACCEPT-REVIEW", f"Invalid Cargo.lock dependency {dependency!r}")
            child, version, source = match.groups()
            matches = [candidate for candidate in by_name.get(child, ())
                       if (version is None or candidate["version"] == version)
                       and (source is None or candidate.get("source") == source)]
            require(len(matches) == 1, "ACCEPT-REVIEW", f"Ambiguous Cargo.lock dependency {dependency!r}")
            pending.append(matches[0])
    return [seen[key] for key in sorted(seen)]


def _package_directory(checkout, package):
    return Path(package["manifest_path"]).resolve().parent.relative_to(checkout.root.resolve())


def _crate_product(checkout, revision, name, packages):
    locked = _locked_packages(checkout, revision, name)
    local = {package["name"] for package in locked if "source" not in package}
    require(local <= packages.keys(), "ACCEPT-REVIEW", f"Unclassified path packages below {name}: {sorted(local - packages.keys())}")
    directory = _package_directory(checkout, packages[name])
    roots = [_package_directory(checkout, packages[member]).as_posix() for member in sorted(local)]
    listing = checkout.git("--no-replace-objects", "ls-tree", "-r", "-z", "--full-tree", revision,
                           "--", *(f":(literal){path}" for path in (*roots, *CARGO_INPUTS)),
                           text=False).stdout
    files = [entry for entry in listing.split(b"\0") if entry]
    paths = {Path(entry.split(b"\t", 1)[1].decode("utf-8")) for entry in files}
    manifests = {Path(path) / "Cargo.toml" for path in roots}
    require(manifests <= paths and all(entry.startswith((b"100644 ", b"100755 ")) for entry in files),
            "ACCEPT-REVIEW", f"Cannot bind all tracked package inputs for {name}")
    lock = json.dumps(locked, sort_keys=True, ensure_ascii=True).encode("utf-8")
    fingerprint = CRATE_PRODUCT + sha256(b"\0".join([*files, lock])).hexdigest()
    return fingerprint, {path.as_posix() for path in paths if path.is_relative_to(directory)}


def crate_fingerprint(checkout, revision, name, packages):
    """Bind reviewed callers, their package and its locked compilation inputs."""
    return _crate_product(checkout, revision, name, packages)[0]


def delegation_fingerprint(entry):
    payload = [entry[key] for key in ("crate", "function", "file", "old", "new")]
    return sha256(json.dumps(payload, ensure_ascii=True).encode("utf-8")).hexdigest()


def apply(checkout, selection, entries, *, packages=None):
    receipt = checkout.root / DELEGATION_RECEIPTS
    if not (receipt.exists() or receipt.is_symlink()):
        return entries, []
    if not selection.base or checkout.tree(selection.head) != selection.base:
        return entries, []

    require(stat.S_ISREG(receipt.lstat().st_mode)
            and receipt.resolve() == checkout.root.resolve() / DELEGATION_RECEIPTS,
            "ACCEPT-REVIEW", f"{DELEGATION_RECEIPTS}: expected a regular file in the checkout")
    recorded = checkout.git("--no-replace-objects", "show",
                            f"{selection.head}:{DELEGATION_RECEIPTS}", check=False, text=False,
                            stderr=subprocess.PIPE)
    if recorded.returncode or recorded.stdout != receipt.read_bytes():
        return entries, []
    registry = {}
    for line, row in enumerate(table(receipt, FIELDS), 2):
        if row["crate"] not in selection.crates:
            continue
        key = row["crate"], row["function"]
        require(all(value and value == value.strip() and value.isprintable() for value in row.values())
                and re.fullmatch(r"[0-9a-f]{40}", row["source"])
                and re.fullmatch(r"[0-9a-f]{64}", row["product"].removeprefix(CRATE_PRODUCT))
                and re.fullmatch(r"[0-9a-f]{64}", row["delegation"])
                and key not in registry,
                "ACCEPT-REVIEW", f"{DELEGATION_RECEIPTS}:{line}: invalid or duplicate delegation review")
        registry[key] = row
    if not registry:
        return entries, []

    excluded = (*RECEIPT_PATHS, checkout.skill.relative_to(checkout.root))
    dirty = checkout.git("--no-replace-objects", "--no-optional-locks",
                         "status", "--porcelain", "--untracked-files=all",
                         "--", ".", *(f":(exclude,literal){path}" for path in excluded))
    if dirty.stdout:
        return entries, []
    packages = {} if packages is None else packages
    scoped = {row["crate"] for row in registry.values() if row["product"].startswith(CRATE_PRODUCT)}
    crate_products = {name: _crate_product(checkout, selection.head, name, packages)
                      for name in sorted(scoped & packages.keys())}
    repo_product = (product_fingerprint(checkout, selection.head)
                    if any(not row["product"].startswith(CRATE_PRODUCT) for row in registry.values()) else None)
    remaining, confirmed = [], []
    for entry in entries:
        row = registry.get((entry["crate"], entry["function"]))
        if (row and entry["code"] == "RULE-UNPROVED" and entry["kind"] == "delegation"
                and entry["old"] and entry["old"] == entry["new"]
                and row["file"] == entry["file"]
                and row["delegation"] == delegation_fingerprint(entry)
                and _bound_product(row, crate_products, repo_product)):
            confirmed.append(row)
        else:
            remaining.append(entry)
    return remaining, confirmed


def _bound_product(row, crate_products, repo_product):
    if not row["product"].startswith(CRATE_PRODUCT):
        return row["product"] == repo_product
    fingerprint, callers = crate_products.get(row["crate"], (None, ()))
    return row["product"] == fingerprint and row["file"] in callers
