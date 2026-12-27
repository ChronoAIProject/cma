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
from source_paths import (
    CARGO_MANIFEST, DIRECTORY_MANIFEST, DIRECTORY_ORIGINS, DIRECTORY_PACKAGE,
    MANIFEST_DIR, OUT_DIR, PACKAGE_DIRECTORY, SOURCE_DIRECTORIES,
    assembled, documentation_blocks, grep_rows, rust_sources,
)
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
        self.target_sources = set()
        root = checkout.root.resolve()
        for name, package in packages.items():
            directory = Path(package["manifest_path"]).parent.resolve().relative_to(root).as_posix()
            require(directory not in self.directories, "INPUT-FORMAT", f"Duplicate package directory {directory}")
            self.directories[directory] = name
            for target in package["targets"]:
                source = Path(target["src_path"]).resolve()
                if source.is_relative_to(root):
                    self.target_sources.add(source.relative_to(root).as_posix())
                if "custom-build" in target["kind"]:
                    self.build_scripts.add(source.relative_to(root).as_posix())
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
NON_RUST_CANDIDATES = r"""/['"]?(src|tests)|\\u[[:xdigit:]]{4}"""
PYTHON_LITERAL = re.compile(r"""((?:'(?:[^'\\]|\\.)*')|(?:"(?:[^"\\]|\\.)*"))""")
DOCUMENT_QUOTE = re.compile(r"""`([^`\n]+)`|"((?:[^"\\]|\\.)*)"|(?<!\w)'([^'\n]+)'""")
DOCUMENT_PREFIX = re.compile(r"(?:api/)?crates/|\.\./")
DOCUMENT_SOURCE = re.compile(r"(?:^|/)(?:src|tests)(?:/|$)")
SHELL_PART = r"""[^\s"'\\;&|<>()]+|\\.|"(?:[^"\\]|\\.)*"|'[^']*'"""
SHELL_WORD = re.compile(rf"(?:{SHELL_PART})+")
SHELL_COMPONENT = re.compile(SHELL_PART)
SHELL_ASSIGNMENT = re.compile(r"^(?:[A-Za-z_]\w*|--?[\w-]+)=")


def _tokens(line):
    for pattern in (PATH_FRAGMENT, TOKEN_LITERAL):
        for match in pattern.finditer(line):
            item = match.group()
            yield item.removesuffix(".") if item.endswith(".rs.") else item


def _quoted_items(item, *, prose=True):
    if "://" in item:
        item = item.split("://", 1)[1].lstrip("/").partition("?")[0].partition("#")[0]
    if not QUOTED_PATH.fullmatch(item):
        yield from _tokens(item)
        return
    if prose and (re.search(r"\.rs\s.+?/(?:src|tests)(?:/|$)", item)
                  or (not item.endswith(".rs") and re.search(r"(?:\.rs|/(?:src|tests))\s", item))):
        yield from _tokens(item)
    if SOURCE_DIRECTORIES.intersection(item.split("/")):
        yield item


def _shell_items(line):
    for word in SHELL_WORD.finditer(line):
        raw = word.group()
        if raw.startswith("#"):
            break
        parts = []
        for part in SHELL_COMPONENT.findall(raw):
            if part.startswith("'"):
                parts.append(part[1:-1])
            elif part.startswith('"'):
                parts.append(re.sub(r'\\([\\$`"])', r'\1', part[1:-1]))
            else:
                parts.append(part.removeprefix("\\"))
        decoded = "".join(parts)
        yield from _quoted_items(decoded, prose=False)
        if SHELL_ASSIGNMENT.match(raw):
            rhs = decoded.split("=", 1)[1]
            if rhs:
                yield from _quoted_items(rhs, prose=False)


def _literal_items(reader, line):
    if reader.endswith(".sh"):
        yield from _shell_items(line)
        return
    start = 0
    python = reader.endswith(".py")
    pattern = PYTHON_LITERAL if python else QUOTED_LITERAL
    for quoted in pattern.finditer(line):
        item = quoted.group()[1:-1] if python else quoted.group(1)
        if item is None:
            continue
        yield from _tokens(line[start:quoted.start()])
        start = quoted.end()
        if reader.endswith(".json"):
            try:
                item = json.loads(quoted.group())
            except json.JSONDecodeError:
                pass
            if not item.endswith(".rs"):
                item = item.partition("# ")[0].rstrip()
        yield from _quoted_items(item, prose=not reader.endswith(".json"))
    yield from _tokens(line[start:])


def _documentation_items(text, *, inside_quote=False):
    start = 0
    for quoted in DOCUMENT_QUOTE.finditer(text):
        yield from _tokens(text[start:quoted.start()])
        start = quoted.end()
        span, double, single = quoted.groups()
        if span is not None:
            reference = DOCUMENT_PREFIX.search(span)
            if reference and re.search(r"\s", span[:reference.start()]):
                if inside_quote:
                    yield from _tokens(span)
                else:
                    yield from _documentation_items(span, inside_quote=True)
            else:
                yield from _quoted_items(span, prose=False)
            continue
        item = double.replace(r'\"', '"') if double is not None else single
        reference = DOCUMENT_PREFIX.search(item)
        if reference and re.search(r"\s|`", item[:reference.start()]):
            # Quoted prose can contain its own code spans or quoted filenames.
            if inside_quote:
                yield from _tokens(item)
            else:
                yield from _documentation_items(item, inside_quote=True)
        else:
            yield from _quoted_items(item, prose=False)
    yield from _tokens(text[start:])


def _read_items(proc, revision):
    for reader, line in grep_rows(proc.stdout, revision):
        for item in set(_literal_items(reader, line.rstrip("\r\n"))):
            yield reader, item, None


def _comment_paths(comment):
    for executable, block in documentation_blocks(comment):
        if executable:
            for value, origin in assembled(block, []):
                # An executable example with an unresolved include needs the
                # same conservative comparison as an ordinary Rust source.
                if value is None or origin:
                    yield value, origin
                elif "/src" in value or "/tests" in value:
                    for item in _quoted_items(value):
                        yield item, None
        else:
            for item in _documentation_items(block):
                if DOCUMENT_PREFIX.search(DOCUMENT_SOURCE.split(item, maxsplit=1)[0] + "/"):
                    yield item, None


def _rust_items(sources, graph):
    for reader, text in sources:
        comments = []
        filename = posixpath.basename(reader)
        crate_root = reader in graph.target_sources or filename in {"lib.rs", "main.rs", "mod.rs"}
        inline_base = "" if crate_root else filename.removesuffix(".rs")
        for value, origin in assembled(text, comments, inline_base=inline_base):
            if value is None or origin or value.startswith(OUT_DIR + "/"):
                yield reader, value, origin
            elif "/src" in value or "/tests" in value:
                for item in _quoted_items(value):
                    yield reader, item, None
        # Keep explicit workspace and parent references in comments.
        for comment in comments:
            for item, origin in _comment_paths(comment):
                yield reader, item, origin


def _exact_path(root, reader, manifest, item, origin):
    if origin in {CARGO_MANIFEST, DIRECTORY_MANIFEST}:
        if manifest:
            return posixpath.normpath(manifest + item.removeprefix(MANIFEST_DIR))
    elif item.startswith("/"):
        absolute = posixpath.normpath(item)
        if underneath(absolute, root):
            return posixpath.relpath(absolute, root)
    elif directory := manifest if origin in {PACKAGE_DIRECTORY, DIRECTORY_PACKAGE} else posixpath.dirname(reader):
        return posixpath.normpath(posixpath.join(directory, item))


def _fragment_paths(reader, manifest, item):
    # Text references may name a workspace, manifest or source-relative fragment.
    stripped = item.lstrip("/")
    if not SOURCE_DIRECTORIES.intersection(stripped.split("/")):
        return
    source = posixpath.dirname(reader)
    if manifest:
        yield posixpath.normpath(posixpath.join(manifest, stripped))
    if not item.startswith("/"):
        yield posixpath.normpath(posixpath.join(source, item))
    parts = stripped.split("/")
    for index, part in enumerate(parts):
        if part.endswith("crates") and index + 1 < len(parts):
            yield posixpath.normpath("api/crates/" + "/".join(parts[index + 1:]))
        elif part == ".." and (index == 0 or parts[index - 1] != ".."):
            suffix = "/".join(parts[index:])
            yield posixpath.normpath(posixpath.join(source, suffix))
            if manifest:
                yield posixpath.normpath(posixpath.join(manifest, suffix))
            tail = suffix
            while tail.startswith("../"):
                tail = tail.removeprefix("../")
            if tail:
                yield posixpath.normpath("api/crates/" + tail)


def literal_reads(checkout, revision, graph, *, readers=None):
    # Includes, path attributes, fixtures and directory reads across packages.
    directories = {name: directory for directory, name in graph.directories.items()}
    revisions = (revision,) if revision is not None else ()
    with selection_index(checkout) if revision is None else nullcontext() as env:
        proc = checkout.git("grep", "-IzE", NON_RUST_CANDIDATES, *revisions, "--", "api/crates",
                            ":(exclude)api/crates/**/*.rs", env=env, check=False, text=False)
        sources = rust_sources(checkout, revision, readers=readers, env=env)
    require(proc.returncode in (0, 1), "INPUT-FORMAT",
            f"Cannot inspect shared paths at {revision or 'the working tree'}")
    result = set()
    root = checkout.root.resolve().as_posix()
    for reader, item, origin in chain(_read_items(proc, revision), _rust_items(sources, graph)):
        if readers is not None and reader not in readers:
            continue
        if item is None:
            return {"api/crates"}
        if item.startswith(OUT_DIR + "/"):
            # Selection verifies generated inputs against the build program map below.
            if ".." in item.split("/"):
                return {"api/crates"}
            continue
        owner = graph.owner(reader)
        manifest = directories.get(owner)
        if origin:
            target = _exact_path(root, reader, manifest, item, origin)
            directory_read = origin in DIRECTORY_ORIGINS
            if directory_read and target == ".":
                result.update(child for child, name in graph.directories.items() if name != owner)
                continue
            foreign_dir = target in graph.directories and graph.directories[target] != owner
            nested_dir = directory_read and target and any(
                name != owner and underneath(child, target) for child, name in graph.directories.items()
            )
            if not target or not (SOURCE_DIRECTORIES.intersection(target.split("/")) or foreign_dir or nested_dir):
                continue
            paths = (target,)
        else:
            paths = set(_fragment_paths(reader, manifest, item))
        for path in paths:
            target = graph.owner(path)
            if target is not None and target != owner:
                result.add(path)
            elif target is not None or origin in DIRECTORY_ORIGINS:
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
