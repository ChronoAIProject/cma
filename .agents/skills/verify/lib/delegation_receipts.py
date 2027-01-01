"""Apply named architect reviews to exact one-crate self-comparisons."""

from hashlib import sha256
import json
from pathlib import Path
import re
import stat
import subprocess

from audit import table
from catalog import ACCEPTANCE, LIBRARY_BOUNDARIES
from refusals import require

DELEGATION_RECEIPTS = Path("api/formal/reviewed-delegations.tsv")
FIELDS = ["crate", "function", "file", "source", "product", "delegation", "review"]
RECEIPT_PATHS = (ACCEPTANCE, LIBRARY_BOUNDARIES, DELEGATION_RECEIPTS)


def product_fingerprint(checkout, revision):
    """Bind the receipt to every Git-tracked input outside Verify and review registries."""
    files = checkout.git("--no-replace-objects", "ls-tree", "-r", "-z", "--full-tree",
                         revision, text=False).stdout.split(b"\0")
    metadata = {path.as_posix().encode("utf-8") for path in RECEIPT_PATHS}
    tool = checkout.skill.relative_to(checkout.root).as_posix().encode("utf-8") + b"/"
    entries = (entry for entry in files if entry
               and (path := entry.split(b"\t", 1)[1]) not in metadata and not path.startswith(tool))
    return sha256(b"\0".join(entries)).hexdigest()


def delegation_fingerprint(entry):
    payload = [entry[key] for key in ("crate", "function", "file", "old", "new")]
    return sha256(json.dumps(payload, ensure_ascii=True).encode("utf-8")).hexdigest()


def apply(checkout, selection, entries):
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
                and all(re.fullmatch(r"[0-9a-f]{64}", row[field]) for field in ("product", "delegation"))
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
    fingerprint = product_fingerprint(checkout, selection.head)
    remaining, confirmed = [], []
    for entry in entries:
        row = registry.get((entry["crate"], entry["function"]))
        if (row and entry["code"] == "RULE-UNPROVED" and entry["kind"] == "delegation"
                and entry["old"] and entry["old"] == entry["new"]
                and row["file"] == entry["file"] and row["product"] == fingerprint
                and row["delegation"] == delegation_fingerprint(entry)):
            confirmed.append(row)
        else:
            remaining.append(entry)
    return remaining, confirmed
