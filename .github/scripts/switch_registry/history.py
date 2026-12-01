"""Preserve the registry's version and retired identities across revisions."""

import json
import re
import subprocess

from .schema import CATALOG, InvalidRegistry, unique_object

REVISION = re.compile(r"[a-f0-9]{40}")


def git(root, *args):
    return subprocess.run(
        ["git", *args], cwd=root, check=True, capture_output=True, timeout=30
    ).stdout


def compare_history(root, revision, registry):
    if not REVISION.fullmatch(revision) or revision == "0" * 40:
        raise InvalidRegistry("invalid registry comparison revision")
    prefix = CATALOG.as_posix()
    raw = git(root, "ls-tree", "-rz", "--name-only", revision, "--", prefix)
    files = set(raw.decode().split("\0")) - {""}
    if not files:
        return []
    index = json.loads(
        git(root, "show", f"{revision}:{prefix}/index.json"),
        object_pairs_hook=unique_object,
    )
    if registry.version < index["registry_version"]:
        return ["registry version moved backwards"]
    diagnostics = []
    for file in sorted(files):
        if not file.startswith(f"{prefix}/entries/") or not file.endswith(".json"):
            continue
        shard = json.loads(
            git(root, "show", f"{revision}:{file}"), object_pairs_hook=unique_object
        )
        for old in shard["entries"]:
            entry = registry.entries.get(old["key"])
            if entry is None or entry["id"] != old["id"]:
                diagnostics.append(f"{old['key']}: catalog identity must be retained")
            elif old["status"] == "retired" and (
                entry["status"] != "retired"
                or entry["removed_revision"] != old["removed_revision"]
                or entry["removal_issue"] != old["removal_issue"]
            ):
                diagnostics.append(f"{old['key']}: retired identity cannot be reused")
    return diagnostics
