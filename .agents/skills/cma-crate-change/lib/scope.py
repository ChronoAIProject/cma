"""Use Cargo's dependency graph and the repository's product input declarations."""

from collections import defaultdict
from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import posixpath
import re
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory, TemporaryFile

import lock_scope
from refusals import require

LOCK = "api/Cargo.lock"


def underneath(path, directory):
    return path == directory or path.startswith(directory + "/")


def closure(seed, edges):
    found = set(seed)
    pending = list(found)
    while pending:
        discovered = edges[pending.pop()] - found
        pending.extend(discovered)
        found.update(discovered)
    return found


@contextmanager
def snapshot(checkout, revision, *, exact=False):
    with TemporaryDirectory(prefix="cma-base-") as directory, TemporaryFile() as archive:
        subprocess.run(["git", "archive", revision], cwd=checkout.root, check=True,
                       stdout=archive, timeout=120)
        archive.seek(0)
        with tarfile.open(fileobj=archive) as data:
            if exact:
                # A tree archive has no commit substitutions. Require all
                # entries because export rules and gitlinks can omit files.
                output = checkout.git("ls-tree", "-rz", "--name-only", revision).stdout
                paths = set(output.split("\0")) - {""}
                exported = {item.name for item in data.getmembers() if not item.isdir()}
                require(paths == exported, "BASE-REVISION",
                        f"Cannot export the complete base tree {revision}: {sorted(paths ^ exported)}")
            data.extractall(directory, filter="data")
        yield Path(directory)


def changed(checkout, base, *, env=None):
    raw = checkout.git("diff", "--raw", "--no-renames", "-z", base, "--", env=env).stdout
    fields = raw.split("\0")
    require(fields.pop() == "" and len(fields) % 2 == 0, "INPUT-FORMAT", "Invalid Git diff records")
    paths = set(checkout.git("ls-files", "--others", "--exclude-standard", "-z", env=env).stdout.split("\0")) - {""}
    wide = bool(paths)
    for header, path in zip(fields[::2], fields[1::2]):
        old, new, _, _, status = header.split()
        wide = wide or status != "M" or old != ":" + new or new not in {"100644", "100755"}
        paths.add(path)
    return paths, wide


def changed_against_tree(checkout, base):
    # Seed a private index with the base so a file already in that tree is
    # compared by content even when it is untracked in the checkout's index.
    with TemporaryDirectory(prefix="cma-tree-index-") as directory:
        env = checkout.environment()
        env["GIT_INDEX_FILE"] = str(Path(directory) / "index")
        checkout.git("read-tree", base, env=env)
        paths, _ = changed(checkout, base, env=env)

    # Files added to the checkout's index can be ignored by the scratch
    # index. Include those that are actually present in the working tree.
    additions = checkout.git("diff", "--cached", "--no-renames", "--name-only",
                             "--diff-filter=A", "-z", base, "--").stdout
    paths.update(path for path in additions.split("\0") if path
                 and ((checkout.root / path).exists() or (checkout.root / path).is_symlink()))
    return paths


class Graph:
    def __init__(self, checkout, packages, inputs):
        self.directories = {}
        self.reverse = defaultdict(set)
        self.production = defaultdict(set)
        self.build_scripts = set()
        root = checkout.root.resolve()
        for name, package in packages.items():
            directory = Path(package["manifest_path"]).parent.resolve().relative_to(root).as_posix()
            require(directory not in self.directories, "INPUT-FORMAT", f"Duplicate package directory {directory}")
            self.directories[directory] = name
            self.build_scripts.update(Path(target["src_path"]).resolve().relative_to(root).as_posix()
                                      for target in package["targets"] if "custom-build" in target["kind"])
        known_paths = {(checkout.root / path).resolve(): name for path, name in self.directories.items()}
        for caller, package in packages.items():
            for dependency in package["dependencies"]:
                path = dependency.get("path")
                if path is None:
                    continue
                owner = known_paths.get(Path(path).resolve())
                require(owner and owner == dependency["name"], "INPUT-FORMAT", f"Unclassified path dependency in {caller}")
                self.reverse[owner].add(caller)
                if dependency.get("kind") != "dev":
                    self.production[caller].add(owner)
        for row in inputs["test_programs"]:
            name = row["package"]
            if name in packages:
                self.reverse[name].update(caller for caller in row["callers"] if caller in packages)

    def owner(self, path):
        # Matching directories are ancestors of the same path. The constructor rejects duplicate roots.
        directory = max((root for root in self.directories if underneath(path, root)),
                        key=len, default=None)
        return self.directories.get(directory)


def literal_reads(checkout, revision, graph):
    # Includes, path attributes, fixtures and directory reads across packages.
    pattern = r"((\.\./)+|crates/)([[:alnum:]_-]+/)+(src|tests)(/[[:alnum:]_./-]*)?"
    proc = checkout.git("grep", "-IzoE", pattern, revision, "--", "api/crates", check=False)
    require(proc.returncode in (0, 1), "INPUT-FORMAT", f"Cannot inspect shared paths at {revision}")
    result = set()
    for match in proc.stdout.splitlines():
        reader, item = match.split("\0")
        reader = reader.removeprefix(f"{revision}:")
        if item.startswith("../"):
            relative = item
            while relative.startswith("../"):
                relative = relative.removeprefix("../")
            paths = {posixpath.normpath(posixpath.join(posixpath.dirname(reader), item))}
        else:
            relative = item.removeprefix("crates/")
            paths = set()
        paths.add(posixpath.normpath("api/crates/" + relative))
        owner = graph.owner(reader)
        result.update(path for path in paths if graph.owner(path) != owner)
    return result


def lock_changes(checkout, base, packages):
    with snapshot(checkout, base) as old:
        return lock_scope.compare(old, checkout.root, set(packages), env=checkout.environment())


@dataclass
class Selection:
    base: str | None
    head: str
    paths: list[str]
    crates: list[str]
    affected: list[str]
    images: list[str]
    full: bool
    reason: str


def select(checkout, packages, base, names, mode):
    head = checkout.revision("HEAD")
    paths, wide = changed(checkout, base) if base else (set(), True)
    inputs = json.loads((checkout.skill / "data/product-inputs.json").read_text(encoding="utf-8"))
    graph = Graph(checkout, packages, inputs)
    known_images = inputs["image_packages"] if (checkout.root / ".github/scripts/deployables.json").is_file() else {}
    owners = {path: owner for path in paths if (owner := graph.owner(path))}
    directories = {name: directory for directory, name in graph.directories.items()}
    direct = set(owners.values())
    reason = "package sources"
    full = mode == "push" or wide
    if full:
        reason = "push" if mode == "push" else "added, removed, unresolved or type-changed input"
    elif not paths:
        full = True
        reason = "empty comparison"
    else:
        reads = set(inputs["shared_paths"]) | literal_reads(checkout, base, graph) | literal_reads(checkout, head, graph)
        for path in sorted(paths - {LOCK}):
            directory = directories.get(owners.get(path), "")
            relative = path.removeprefix(directory + "/")
            source = directory.startswith("api/crates/") and re.fullmatch(r"(?:src|tests)/.+\.rs", relative)
            if not source or any(underneath(path, item) for item in reads):
                full, reason = True, "shared or unowned input"
                break
        if not full and graph.build_scripts:
            declared = inputs.get("build_programs", {})
            if graph.build_scripts != set(declared):
                full, reason = True, "unreviewed build program"
            for program, record in declared.items():
                for file, digest in record["code"].items():
                    path = checkout.root.resolve() / file
                    if not path.is_file() or path.resolve() != path or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
                        full, reason = True, "changed build program or generated consumer"
                if any(file in paths or not (checkout.root / file).is_file() for file in record["reads"]):
                    full, reason = True, "shared build input"
            if not full and checkout.git("status", "--porcelain", "--", "api").stdout:
                full, reason = True, "uncommitted API change with build programs"
    changed_lock, shipped_lock = set(), set()
    if LOCK in paths and not full:
        try:
            changed_lock, shipped_lock = lock_changes(checkout, base, packages)
            reason = "resolved dependency change" if changed_lock else "unchanged resolution"
        except (OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError):
            full, reason = True, "cannot compare locked dependencies"
    if full:
        direct = set(packages)
    else:
        direct.update(changed_lock)
    if names:
        require(set(names) <= set(packages), "CLI-OPTIONS", f"Unknown packages: {sorted(set(names) - set(packages))}")
        if mode == "acceptance":
            direct = set(names)
            reason = "acceptance of the named crate"
        else:
            direct.update(names)
    affected = closure(direct, graph.reverse)
    require(affected or not any(path.endswith(".rs") for path in paths),
            "INPUT-FORMAT", "Rust source changed but selected no product packages")
    if mode == "acceptance":
        shipped = direct
    else:
        shipped = {owner for path, owner in owners.items()
                   if path.startswith(directories[owner] + "/src/")} | shipped_lock
    all_images = full and mode != "acceptance"
    images = [name for name, roots in known_images.items()
              if all_images or shipped & closure(roots, graph.production)]

    return Selection(base, head, sorted(paths), sorted(direct), sorted(affected), sorted(set(images)), full, reason)
