"""Use Cargo's dependency graph and the repository's product input declarations."""

from collections import defaultdict
from contextlib import contextmanager, nullcontext
from dataclasses import dataclass
from itertools import chain
import hashlib
import json
from pathlib import Path
import posixpath
import re
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory, TemporaryFile

import lock_scope
from source_paths import assembled, grep_rows, rust_sources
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


@contextmanager
def selection_index(checkout):
    # Git diff refreshes the index to tell timestamp changes from content edits.
    env = checkout.environment()
    current = checkout.git("rev-parse", "--path-format=absolute", "--git-path", "index",
                           env=env).stdout.removesuffix("\n")
    git_dir = checkout.git("rev-parse", "--absolute-git-dir", env=env).stdout.removesuffix("\n")
    with TemporaryDirectory(prefix="cma-selection-index-") as directory:
        private = Path(directory)
        index = private / "index"
        try:
            shutil.copy2(current, index)
        except FileNotFoundError:
            pass
        shared = list(Path(git_dir).glob("sharedindex.*"))
        if shared:
            # Even reads touch shared index files. Git locates these beside
            # the per-worktree Git directory, independently of GIT_INDEX_FILE.
            for path in shared:
                shutil.copy2(path, private / path.name)
            (private / "HEAD").write_text(checkout.revision("HEAD") + "\n", encoding="ascii")
            config = Path(git_dir) / "config.worktree"
            if config.is_file():
                shutil.copy2(config, private / config.name)
            common = checkout.git("rev-parse", "--path-format=absolute", "--git-common-dir",
                                  env=env).stdout.removesuffix("\n")
            env.update(GIT_DIR=directory, GIT_COMMON_DIR=common, GIT_WORK_TREE=str(checkout.root))
        env["GIT_INDEX_FILE"] = str(index)
        yield env


def changed(checkout, base, *, env=None):
    if env is None:
        with selection_index(checkout) as env:
            return changed(checkout, base, env=env)
    raw = checkout.git("-c", "core.splitIndex=false", "diff", "--raw", "--no-renames",
                       "-z", base, "--", env=env).stdout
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
    with selection_index(checkout) as env:
        additions = checkout.git("diff", "--cached", "--no-renames", "--name-only",
                                 "--diff-filter=A", "-z", base, "--", env=env).stdout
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


# Match established workspace and parent-relative fragments independently.
# A longer token may begin before an embedded path prefix.
SOURCE_SUFFIX = r"(?:[\w.+@~%-]+/)+(?:src|tests)(?:/[\w.+@~%/-]*|(?![\w.+@~%-]))"
PATH_FRAGMENT = re.compile(r"(?:(?:\.\./)+|crates/)" + SOURCE_SUFFIX)
TOKEN_LITERAL = re.compile(r"/?" + SOURCE_SUFFIX)
QUOTED_LITERAL = re.compile(r'\'"\'|"((?:[^"\\]|\\.)*)"')
# Rust strings arrive decoded. A backslash can be part of a Unix filename.
QUOTED_PATH = re.compile(r"/?(?:[^/]+/)+(?:src|tests)[^/]*(?:/.*)?", re.S)
INCLUDE_PREFIX = re.compile(r"\binclude(?:_str|_bytes)?\s*!\s*[(\[{]\s*(?:r#*)?$")


def _tokens(line):
    for pattern in (PATH_FRAGMENT, TOKEN_LITERAL):
        for match in pattern.finditer(line):
            yield match.group(), False


def _quoted_items(item, direct):
    if "://" in item:
        item = item.split("://", 1)[1].lstrip("/").partition("?")[0].partition("#")[0]
    if not QUOTED_PATH.fullmatch(item):
        yield from _tokens(item)
        return
    if (re.search(r"\.rs\s.+?/(?:src|tests)(?:/|$)", item)
            or (not item.endswith(".rs") and re.search(r"(?:\.rs|/(?:src|tests))\s", item))):
        yield from _tokens(item)
    if {"src", "tests"}.intersection(item.split("/")):
        yield item, direct


def _literal_items(reader, line):
    # Keep quoted filenames with spaces or punctuation intact.
    start = 0
    for quoted in QUOTED_LITERAL.finditer(line):
        item = quoted.group(1)
        if not item:
            continue
        yield from _tokens(line[start:quoted.start()])
        start = quoted.end()
        if reader.endswith(".json") and not item.endswith(".rs"):
            item = item.partition("# ")[0].rstrip()
        yield from _quoted_items(item, bool(INCLUDE_PREFIX.search(line[:quoted.start()])))
    yield from _tokens(line[start:])


def _read_items(proc, revision):
    for reader, line in grep_rows(proc.stdout, revision):
        for item, direct in set(_literal_items(reader, line.rstrip("\r\n"))):
            yield reader, item, direct


def _rust_items(sources):
    for reader, text in sources:
        comments = []
        for value, direct in assembled(text, comments):
            if value is None or value.startswith("\0OUT_DIR/"):
                yield reader, value, direct
            elif value in {"src", "tests", "/src", "/tests"}:
                yield reader, value, direct
            elif "/src" in value or "/tests" in value:
                for item, relative in _quoted_items(value, direct):
                    yield reader, item, relative
        # Keep explicit workspace and parent references in documentation.
        # Fragments of commented-out expressions are not manifest-relative reads.
        for comment in comments:
            for item, _ in _literal_items(reader, comment):
                if "crates/" in item or "../" in item:
                    yield reader, item, False


def literal_reads(checkout, revision, graph, *, readers=None):
    # Includes, path attributes, fixtures and directory reads across packages.
    directories = {name: directory for directory, name in graph.directories.items()}
    revisions = (revision,) if revision is not None else ()
    with selection_index(checkout) if revision is None else nullcontext() as env:
        proc = checkout.git("grep", "-IzE", r"/(src|tests)", *revisions, "--", "api/crates",
                            ":(exclude)api/crates/**/*.rs", env=env, check=False, text=False)
        sources = rust_sources(checkout, revision, readers=readers, env=env)
    require(proc.returncode in (0, 1), "INPUT-FORMAT",
            f"Cannot inspect shared paths at {revision or 'the working tree'}")
    result = set()
    for reader, item, direct in chain(_read_items(proc, revision), _rust_items(sources)):
        if readers is not None and reader not in readers:
            continue
        if item is None:
            return {"api/crates"}
        if item.startswith("\0OUT_DIR/"):
            # Selection verifies generated inputs against the build program map below.
            if ".." in item.split("/"):
                return {"api/crates"}
            continue
        if item.endswith(".rs."):
            item = item[:-1]
        if not {"src", "tests"}.intersection(item.split("/")):
            continue
        owner = graph.owner(reader)
        manifest = directories.get(owner)
        # Resolve manifest-relative, file-relative, embedded crates/ and ../
        # path literals, keeping only targets owned by a different workspace package.
        stripped = item.lstrip("/")
        parts = stripped.split("/")
        paths = set()
        if manifest and not direct:
            paths.add(posixpath.normpath(posixpath.join(manifest, stripped)))
        if not item.startswith("/"):
            paths.add(posixpath.normpath(posixpath.join(posixpath.dirname(reader), item)))
        for index, part in enumerate(parts):
            if part.endswith("crates") and index + 1 < len(parts):
                paths.add(posixpath.normpath("api/crates/" + "/".join(parts[index + 1:])))
            elif part == ".." and (index == 0 or parts[index - 1] != ".."):
                suffix = "/".join(parts[index:])
                paths.add(posixpath.normpath(posixpath.join(posixpath.dirname(reader), suffix)))
                if manifest and not direct:
                    paths.add(posixpath.normpath(posixpath.join(manifest, suffix)))
                tail = suffix
                while tail.startswith("../"):
                    tail = tail.removeprefix("../")
                if tail:
                    paths.add(posixpath.normpath("api/crates/" + tail))
        for path in paths:
            target = graph.owner(path)
            if target is not None and target != owner:
                result.add(path)
            elif target is not None:
                # A directory read can cover sources of a member under its own package.
                result.update(child for child, name in graph.directories.items()
                              if name != owner and underneath(child, path))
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
        # Uncommitted readers can introduce a new cross-package dependency.
        reads.update(literal_reads(checkout, None, graph, readers=paths))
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
            if not full:
                with selection_index(checkout) as env:
                    status = checkout.git("--no-optional-locks", "status", "--porcelain", "--", "api", env=env)
                if status.stdout:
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
