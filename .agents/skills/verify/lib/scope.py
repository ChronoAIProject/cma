"""Use Cargo's dependency graph and the repository's product input declarations."""

from collections import defaultdict
from contextlib import contextmanager, nullcontext
from dataclasses import dataclass, field
from functools import partial
from itertools import chain
import hashlib
import json
from pathlib import Path
import posixpath
import re
import shutil
import stat
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory, TemporaryFile

import cargo_inputs
from catalog import ACCEPTANCE, previous_registry
from context import Checkout, Workspace
from evidence_json import evidence_json
import integration_suites
from integration_suites import Suite
import lock_scope
from model_inputs import MODEL_DIR
from source_paths import (
    CARGO_MANIFEST, DIRECTORY_MANIFEST, DIRECTORY_ORIGINS, DIRECTORY_PACKAGE,
    MANIFEST_DIR, MANIFEST_INCLUDE, OUT_DIR, PACKAGE_DIRECTORY, SOURCE_DIRECTORIES, SOURCE_INCLUDE,
    assembled, borrowed_modules, documentation_blocks, grep_rows, markdown_blocks, rust_sources,
)
from refusals import require

LOCK = "api/Cargo.lock"
INTEGRATION_ROOT = integration_suites.DIRECTORY
READ_ROOTS = ("api/crates", INTEGRATION_ROOT)
CHECK_REGISTRATION = re.compile(rf"{re.escape(INTEGRATION_ROOT)}/[^/]+/checks\.json")
EXCLUDED_INPUTS = (f":(exclude,literal){MODEL_DIR.as_posix()}",
                   f":(exclude,glob){INTEGRATION_ROOT}/*/checks.json")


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


def previous_packages(checkout, tree):
    result = checkout.cargo("metadata", "--locked", "--no-deps", "--format-version", "1",
                            "--manifest-path", tree / "api/Cargo.toml", capture=True)
    data = json.loads(result.stdout)
    packages = {package["name"]: package for package in data["packages"]}
    require({package["id"] for package in packages.values()} == set(data["workspace_members"]),
            "CHAR-DECLARATION", "Cannot establish the base workspace membership")
    return Workspace(packages, data.get("metadata"))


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
        self.declared_targets = set()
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
                else:
                    self.declared_targets.add(name)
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
        if underneath(path, MODEL_DIR.as_posix()) or CHECK_REGISTRATION.fullmatch(path):
            return None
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
DOCUMENT_QUOTE = re.compile(
    r"""(?<!`)(?P<ticks>`+)(?!`)(?P<span>[^\n]+?)(?<!`)(?P=ticks)(?!`)"""
    r"""|"(?P<double>(?:[^"\\]|\\.)*)"|(?<!\w)'(?P<single>[^'\n]+)'"""
)
DOCUMENT_PREFIX = re.compile(r"(?:\.\./)+(?:(?:api/)?crates/|api/)?|api/(?:crates/)?|crates/")
DOCUMENT_SOURCE = re.compile(r"(?:^|/)(?:src|tests)(?:/|$)")
SHELL_PART = r"""[^\s"'\\;&|<>()]+|\\.|"(?:[^"\\]|\\.)*"|'[^']*'"""
SHELL_WORD = re.compile(rf"(?:{SHELL_PART})+|[;&|()]")
SHELL_COMPONENT = re.compile(SHELL_PART)
SHELL_ASSIGNMENT = re.compile(r"^(?:[A-Za-z_]\w*(?:\[[^\]]+\])?\+?|--?[\w-]+)=")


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
    command = None
    options = True
    for word in SHELL_WORD.finditer(line):
        raw = word.group()
        if raw.startswith("#"):
            break
        if raw in {";", "&", "|", "(", ")"}:
            command = None
            options = True
            continue
        parts = []
        for part in SHELL_COMPONENT.findall(raw):
            if part.startswith("'"):
                parts.append(part[1:-1])
            elif part.startswith('"'):
                parts.append(re.sub(r'\\([\\$`"])', r'\1', part[1:-1]))
            else:
                parts.append(part.removeprefix("\\"))
        decoded = "".join(parts)
        value = decoded
        if SHELL_ASSIGNMENT.match(raw) or command == "env" or decoded.startswith("-"):
            while SHELL_ASSIGNMENT.match(value):
                value = value.split("=", 1)[1]
        if command is None and value == decoded:
            command = posixpath.basename(value)
        elif decoded == "--":
            options = False
        elif options and command == "grep" and decoded.startswith("-f"):
            # grep accepts a pattern-file path directly after -f.
            value = decoded[2:]
        yield from _quoted_items(value, prose=False)


def _literal_items(reader, line, is_literal):
    if reader.endswith(".sh"):
        yield from _shell_items(line)
        return
    if reader.endswith(".md"):
        yield from _documentation_items(line, is_literal, markdown_file=True)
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


def _documentation_items(text, is_literal, *, inside_quote=False, markdown_file=False):
    start = 0
    for quoted in DOCUMENT_QUOTE.finditer(text):
        yield from _tokens(text[start:quoted.start()])
        start = quoted.end()
        span, double, single = quoted.group("span", "double", "single")
        item = span if span is not None else single
        if double is not None:
            item = double.replace(r'\"', '"')
        if span is not None and item.startswith(" ") and item.endswith(" ") and item.strip(" "):
            item = item[1:-1]
        head = DOCUMENT_SOURCE.split(item, maxsplit=1)[0] + "/"
        matches = list(DOCUMENT_PREFIX.finditer(head))
        reference = matches[-1] if matches else DOCUMENT_PREFIX.search(item)
        prefix = item[:reference.start()] if reference else ""
        has_prose = bool(re.search(r"\s|`", prefix))
        if has_prose and item.startswith("/"):
            # Spaces inside an absolute directory name are part of the path.
            boundary = prefix[-1:].isspace() or re.search(r"""\s[/'"]""", prefix)
            has_prose = bool(boundary) and not is_literal(item)
        elif has_prose and item.startswith("api/"):
            target = item.removesuffix(" --number") if span is not None and item.endswith(" --number") else item
            if is_literal(item, exact=True) or (target != item and is_literal(target, exact=True)):
                has_prose = False
        if span is not None:
            if has_prose or SHELL_ASSIGNMENT.match(item) or item.startswith(("'", '"')):
                yield from _shell_items(item)
            else:
                # A standalone path may be shown with cat's --number option.
                if reference and item.endswith(" --number") and not is_literal(item):
                    item = item.removesuffix(" --number")
                yield from _quoted_items(item, prose=False)
        elif has_prose:
            # Quoted prose can contain its own code spans or quoted filenames.
            if inside_quote:
                yield from _tokens(item)
            else:
                yield from _documentation_items(item, is_literal, inside_quote=True, markdown_file=markdown_file)
        else:
            yield from _quoted_items(item, prose=markdown_file)
    yield from _tokens(text[start:])


def _read_items(proc, revision, is_literal, readers):
    for reader, line in grep_rows(proc.stdout, revision):
        if readers is not None and reader not in readers:
            continue
        for item in set(_literal_items(reader, line.rstrip("\r\n"), partial(is_literal, reader))):
            yield reader, item, None


def _documentation_paths(blocks, is_literal):
    for executable, block in blocks:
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
            for item in _documentation_items(block, is_literal):
                if (underneath(item.lstrip("/"), INTEGRATION_ROOT) or
                        DOCUMENT_PREFIX.search(DOCUMENT_SOURCE.split(item, maxsplit=1)[0] + "/")):
                    yield item, None


def _rust_items(sources, graph, directories=None, is_literal=None, modules=None, *, root=None):
    if directories is None:
        directories = {name: directory for directory, name in graph.directories.items()}
    declared_targets = getattr(graph, "declared_targets", ())
    for reader, text in sources:
        def names_member(prefix):
            # A directly named member root declares the whole module directory.
            # A parent traversal instead contributes its individual file candidates.
            if posixpath.basename(prefix.rstrip("/")) in {"", ".", ".."}:
                return False
            origin = MANIFEST_INCLUDE if prefix.startswith(MANIFEST_DIR) else SOURCE_INCLUDE
            path = _exact_path(root, reader, manifest, prefix, origin)
            member = graph.directories.get(path)
            return member is not None and member != owner

        comments = []
        doc_attributes = []
        filename = posixpath.basename(reader)
        owner = graph.owner(reader)
        manifest = directories.get(owner)
        default_root = (owner not in declared_targets and manifest is not None
                        and reader in {f"{manifest}/src/lib.rs", f"{manifest}/src/main.rs"})
        crate_root = reader in graph.target_sources or filename == "mod.rs" or default_root
        inline_base = "" if crate_root else filename.removesuffix(".rs")
        imports = set()
        for value, origin in assembled(text, comments, inline_base=inline_base, modules=imports,
                                       doc_attributes=doc_attributes, names_member=names_member):
            if value is None or origin or value.startswith(OUT_DIR + "/"):
                yield reader, value, origin
            elif "/src" in value or "/tests" in value:
                for item in _quoted_items(value):
                    yield reader, item, None
        if modules is not None:
            modules.update((reader, item, child) for item, child in imports)
        # Keep explicit prose paths and the file reads in Rust examples.
        blocks = chain.from_iterable(chain(map(documentation_blocks, comments), map(markdown_blocks, doc_attributes)))
        check_path = partial(is_literal, reader) if is_literal is not None else bool
        for item, origin in _documentation_paths(blocks, check_path):
            yield reader, item, origin


def _exact_path(root, reader, manifest, item, origin):
    if origin in {CARGO_MANIFEST, DIRECTORY_MANIFEST, MANIFEST_INCLUDE}:
        if not manifest:
            return None
        item = manifest + item.removeprefix(MANIFEST_DIR)
    elif not item.startswith("/"):
        directory = manifest if origin in {PACKAGE_DIRECTORY, DIRECTORY_PACKAGE} else posixpath.dirname(reader)
        if not directory:
            return None
        item = posixpath.join(directory, item)
    path = posixpath.normpath(item)
    if path.startswith("/"):
        if root is not None and underneath(path, root):
            return posixpath.relpath(path, root)
        return None
    if root is not None and underneath(path, ".."):
        # A relative path can name this checkout again after leaving it.
        absolute = posixpath.normpath(posixpath.join(root, path))
        if underneath(absolute, root):
            return posixpath.relpath(absolute, root)
    return path


def _fragment_paths(root, reader, manifest, item):
    # Text references may name a workspace, manifest or source-relative fragment.
    stripped = item.lstrip("/")
    if not SOURCE_DIRECTORIES.intersection(stripped.split("/")):
        return
    if item.startswith("/") and underneath(posixpath.normpath(item), root):
        yield posixpath.relpath(item, root)
    if stripped.startswith("api/"):
        yield posixpath.normpath(stripped)
    source = posixpath.dirname(reader)
    if manifest:
        yield posixpath.normpath(posixpath.join(manifest, stripped))
    if not item.startswith("/"):
        yield posixpath.normpath(posixpath.join(source, item))
    parts = stripped.split("/")
    for index, part in enumerate(parts):
        if part == "api" and index + 1 < len(parts):
            yield posixpath.normpath("/".join(parts[index:]))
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


def _directory_fallbacks(reader, item):
    # Relative directory literals can be interpreted from the source or the
    # workspace. Keep the full literal when considering those roots.
    relative = posixpath.normpath(item)
    parts = relative.split("/")
    if parts[0] in SOURCE_DIRECTORIES or not SOURCE_DIRECTORIES.intersection(parts):
        return
    yield posixpath.normpath(posixpath.join(posixpath.dirname(reader), relative))
    tail = relative
    while tail.startswith("../"):
        tail = tail.removeprefix("../")
    if tail.startswith("api/crates/") or underneath(tail, INTEGRATION_ROOT):
        yield tail
    elif tail.startswith("crates/"):
        yield "api/" + tail
    elif tail != relative:
        yield "api/crates/" + tail


def _module_has_link(root, links, *, worktree, reader, manifest, item):
    """Check each path component before folding '..' or filtering by package."""
    if item.startswith(MANIFEST_DIR):
        if not manifest:
            return False
        raw = manifest + item.removeprefix(MANIFEST_DIR)
    elif item.startswith("/"):
        if not item.startswith(root.as_posix() + "/"):
            return underneath(posixpath.normpath(item), root.as_posix())
        raw = item[len(root.as_posix()) + 1:]
    else:
        raw = posixpath.join(posixpath.dirname(reader), item)
    root_parts = list(root.parts)
    depth = len(root_parts)
    parts = root_parts.copy()
    unchecked = False
    for component in raw.split("/"):
        if component in {"", "."}:
            continue
        if component == "..":
            if len(parts) > 1:
                parts.pop()
            continue
        parts.append(component)
        if parts[:depth] != root_parts:
            # Known ancestors of the resolved checkout need no inspection.
            # A detour through any other outside component cannot be checked.
            unchecked |= parts != root_parts[:len(parts)]
            continue
        if unchecked:
            return True
        if len(parts) == depth:
            continue
        prefix = "/".join(parts[depth:])
        if prefix in links:
            return True
        if worktree:
            try:
                mode = (root / prefix).lstat().st_mode
            except (FileNotFoundError, NotADirectoryError):
                continue
            except OSError:
                return True
            if stat.S_ISLNK(mode):
                return True
    return False


def _nested_module_reads(checkout, revision, graph, directories, modules, *, gitlinks):
    """Follow mod declarations in source files loaded across package boundaries."""
    root = checkout.root.resolve()
    reads = set()
    pending = []
    seen = set()

    modes = {}
    links = gitlinks
    if modules and revision is not None:
        # cat-file also returns a blob for symlinks. Inspect the tree modes
        # first so a link or gitlink cannot be mistaken for Rust source.
        entries = checkout.git("ls-tree", "-rtz", revision, text=False).stdout
        for entry in entries.split(b"\0")[:-1]:
            header, filename = entry.split(b"\t", 1)
            modes[filename.decode("utf-8", "surrogateescape")] = header.split(b" ", 1)[0]
        links = {path for path, mode in modes.items() if mode in {b"120000", b"160000"}}

    def resolve(reader, manifest, item):
        if "\0" in item.removeprefix(MANIFEST_DIR):
            return None
        if _module_has_link(root, links, worktree=revision is None,
                            reader=reader, manifest=manifest, item=item):
            raise ValueError("Module path crosses a link or cannot be inspected")
        origin = MANIFEST_INCLUDE if item.startswith(MANIFEST_DIR) else SOURCE_INCLUDE
        path = _exact_path(root.as_posix(), reader, manifest, item, origin)
        if path and not underneath(path, ".."):
            return path

    for reader, item, child in sorted(modules):
        owner = graph.owner(reader)
        manifest = directories.get(owner, "")
        path = resolve(reader, manifest, item)
        if path and graph.owner(path) != owner:
            pending.append((path, child, manifest))

    while pending:
        path, child, manifest = pending.pop()
        if (path, child, manifest) in seen:
            continue
        seen.add((path, child, manifest))
        if revision is None:
            source = root / path
            try:
                if source.resolve() != source or not stat.S_ISREG(source.lstat().st_mode):
                    return {"api/crates"}
                data = source.read_bytes()
            except (FileNotFoundError, NotADirectoryError):
                continue
            except (OSError, RuntimeError):
                return {"api/crates"}
        else:
            mode = modes.get(path)
            if mode is None:
                # Conventional lookup usually has a missing alternative.
                continue
            if mode not in {b"100644", b"100755"}:
                return {"api/crates"}
            blob = checkout.git("cat-file", "blob", f"{revision}:{path}", check=False,
                                text=False, stderr=subprocess.DEVNULL)
            if blob.returncode:
                return {"api/crates"}
            data = blob.stdout
        try:
            nested_reads, nested_modules = borrowed_modules(data.decode("utf-8"), child)
        except ValueError:
            return {"api/crates"}
        for item in nested_reads:
            target = resolve(path, manifest, item)
            if target and graph.owner(target) is not None:
                reads.add(target)
        for item, directory in sorted(nested_modules):
            target = resolve(path, manifest, item)
            if target:
                pending.append((target, directory, manifest))
    return reads


def literal_reads(checkout, revision, graph, *, readers=None):
    # Includes, path attributes, fixtures and directory reads across packages.
    directories = {name: directory for directory, name in graph.directories.items()}
    roots = READ_ROOTS + tuple(directory for directory in sorted(graph.directories)
                               if not any(underneath(directory, root) for root in READ_ROOTS))
    # A workspace package directory is literal, even when it contains glob characters.
    rust_globs = tuple(re.sub(r"([\\*?\[])", r"\\\1", root) + "/**/*.rs" for root in roots)
    root = checkout.root.resolve().as_posix()

    def path_exists(path):
        if not any(underneath(path, directory) for directory in roots):
            return False
        if revision is not None:
            return checkout.git("cat-file", "-e", f"{revision}:{path}", check=False,
                                stderr=subprocess.DEVNULL).returncode == 0
        return (checkout.root / path).exists()

    def is_literal(reader, item, *, exact=False):
        if exact:
            return path_exists(posixpath.normpath(item))
        manifest = directories.get(graph.owner(reader))
        return any(path_exists(path) for path in _fragment_paths(root, reader, manifest, item))

    revisions = (revision,) if revision is not None else ()
    gitlinks = set()
    with selection_index(checkout) if revision is None else nullcontext() as env:
        proc = checkout.git("grep", "-IzE", NON_RUST_CANDIDATES, *revisions, "--",
                            *(f":(literal){directory}" for directory in roots), *EXCLUDED_INPUTS,
                            *(f":(exclude,glob){glob}" for glob in rust_globs),
                            env=env, check=False, text=False)
        rust_paths = (*(f":(glob){glob}" for glob in rust_globs), *EXCLUDED_INPUTS)
        sources = rust_sources(checkout, revision, paths=rust_paths, readers=readers, env=env)
        if revision is None:
            # In the working tree a gitlink looks like an ordinary directory.
            staged = checkout.git("ls-files", "--stage", "-z", env=env, text=False).stdout
            gitlinks.update(entry.split(b"\t", 1)[1].decode("utf-8", "surrogateescape")
                            for entry in staged.split(b"\0") if entry.startswith(b"160000 "))
    require(proc.returncode in (0, 1), "INPUT-FORMAT",
            f"Cannot inspect shared paths at {revision or 'the working tree'}")
    result = set()
    modules = set()
    rust = _rust_items(sources, graph, directories, is_literal, modules, root=root)
    for reader, item, origin in chain(_read_items(proc, revision, is_literal, readers), rust):
        if item is None:
            return {"api/crates"}
        if item.startswith(OUT_DIR + "/"):
            # Selection verifies generated inputs against the build program map below.
            if ".." in item.split("/"):
                return {"api/crates"}
            continue
        owner = graph.owner(reader)
        manifest = directories.get(owner)
        directory_read = origin in DIRECTORY_ORIGINS
        if origin:
            paths = (_exact_path(root, reader, manifest, item, origin),)
            if origin == DIRECTORY_PACKAGE:
                paths = chain(paths, _directory_fallbacks(reader, item))
        else:
            paths = set(_fragment_paths(root, reader, manifest, item))
        for path in paths:
            if not path:
                continue
            if directory_read and path == ".":
                result.update(child for child, name in graph.directories.items() if name != owner)
                continue
            if origin and not SOURCE_DIRECTORIES.intersection(path.split("/")):
                # A conditional module lookup may depend on the package root.
                explicit_read = directory_read or origin in {SOURCE_INCLUDE, MANIFEST_INCLUDE}
                foreign_dir = explicit_read and path in graph.directories and graph.directories[path] != owner
                nested_dir = directory_read and any(
                    name != owner and underneath(child, path) for child, name in graph.directories.items()
                )
                if not (foreign_dir or nested_dir):
                    continue
            target = graph.owner(path)
            if target is not None and target != owner:
                result.add(path)
            elif target is not None or directory_read:
                # A directory read can cover sources of a member under its own package.
                result.update(child for child, name in graph.directories.items()
                              if name != owner and underneath(child, path))
    try:
        nested = _nested_module_reads(checkout, revision, graph, directories, modules, gitlinks=gitlinks)
    except ValueError:
        return {"api/crates"}
    return {"api/crates"} if "api/crates" in nested else result | nested


def lock_changes(checkout, base, packages):
    with snapshot(checkout, base) as old:
        return lock_scope.compare(old, checkout.root, set(packages), env=checkout.environment())


def proof_consumers(checkout, base, packages, direct):
    """Find transitive proof importers in the checkout and any comparison base."""
    api = checkout.root / "api"
    reverse = defaultdict(set)
    for producer, caller in cargo_inputs.import_edges(packages, api, api):
        reverse[producer].add(caller)
    if base:
        paths = checkout.git("ls-tree", "-rz", "--name-only", base, "--", "api").stdout
        if any(path.endswith(f"/{cargo_inputs.IMPORTS}") for path in paths.split("\0")):
            # A deleted or retargeted import must not remove the previous edge.
            with snapshot(checkout, base, exact=True) as tree:
                previous = previous_packages(checkout, tree)
                for producer, caller in cargo_inputs.import_edges(previous, tree / "api", api,
                                                                 base_revision=base):
                    reverse[producer].add(caller)
    return sorted((closure(direct, reverse) & packages.keys()) - direct)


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
    integration_suites: dict[str, Suite] = field(default_factory=dict)
    base_integration_suites: dict[str, Suite] = field(default_factory=dict)
    proof_dependents: list[str] = field(default_factory=list)

    @property
    def proof_crates(self):
        return [name for name in self.crates + self.proof_dependents if name not in self.integration_suites]


def integration_targets(checkout, packages, graph, inputs, base):
    suites = integration_suites.targets(checkout.root, packages, graph)
    integration_suites.require_unaccepted(checkout.root / ACCEPTANCE, suites)
    if not base:
        return suites, {}
    if not suites:
        paths = checkout.git("ls-tree", "-r", "--name-only", "-z", base, "--", integration_suites.DIRECTORY).stdout
        if not any(path.endswith("/Cargo.toml") for path in paths.split("\0")):
            return suites, {}
    with snapshot(checkout, base) as tree:
        previous = previous_packages(checkout, tree)
        old_skill = tree / checkout.skill.relative_to(checkout.root)
        old_graph = Graph(Checkout(old_skill), previous, inputs)
        old_suites = integration_suites.targets(tree, previous, old_graph, previous=True)
        old_registry = previous_registry(tree, old_skill)
        if old_registry is not None:
            integration_suites.require_unaccepted(old_registry, {**old_suites, **suites})
        integration_suites.compare(suites, graph, old_suites, old_graph)
        return suites, old_suites


def product_inputs(root, packages):
    """Validate the input map before using it to narrow the affected set."""
    path = root / "api/formal/product-inputs.json"
    data = evidence_json(path.read_text(encoding="utf-8"), "INPUT-FORMAT", f"Invalid JSON in {path.name}")

    def check(ok, field):
        require(ok, "INPUT-FORMAT", f"Invalid {field} in {path.name}")

    def strings(values, valid):
        return isinstance(values, list) and all(isinstance(v, str) and valid(v) for v in values)

    def relative(value):
        return (bool(value) and "\x00" not in value and not value.startswith("/")
                and all(part not in ("", ".", "..") for part in value.split("/")))

    fields = {"shared_paths", "test_programs", "image_packages"}
    check(isinstance(data, dict) and fields <= data.keys() <= fields | {"build_programs"}, "fields")
    check(strings(data["shared_paths"], relative), "shared_paths")
    check(isinstance(data["test_programs"], list), "test_programs")
    for row in data["test_programs"]:
        check(isinstance(row, dict) and row.keys() == {"package", "callers"}
              and isinstance(row["package"], str) and row["package"] in packages
              and strings(row["callers"], lambda name: name in packages), "test_programs")
    images = data["image_packages"]
    check(isinstance(images, dict) and all(name and strings(roots, lambda name: name in packages)
                                            for name, roots in images.items()), "image_packages")
    programs = data.get("build_programs", {})
    check(isinstance(programs, dict), "build_programs")
    for program, row in programs.items():
        check(relative(program) and isinstance(row, dict) and row.keys() == {"code", "reads"}
              and strings(row["reads"], relative) and isinstance(row["code"], dict)
              and program in row["code"] and all(relative(file) and isinstance(digest, str)
                  and re.fullmatch(r"[0-9a-f]{64}", digest) for file, digest in row["code"].items()),
              "build_programs")
    return data


def select(checkout, packages, base, names, mode):
    head = checkout.revision("HEAD")
    paths, wide = changed(checkout, base) if base else (set(), True)
    inputs = product_inputs(checkout.root, packages)
    graph = Graph(checkout, packages, inputs)
    suites, old_suites = integration_targets(checkout, packages, graph, inputs, base)
    require(mode != "acceptance" or not (set(names) & suites.keys()), "CLI-OPTIONS",
            "Integration-only packages are qualified by their executed tests")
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

    consumers = proof_consumers(checkout, base, packages, direct) if mode == "comparison" and not full and direct else []
    return Selection(base, head, sorted(paths), sorted(direct), sorted(affected), sorted(set(images)),
                     full, reason, suites, old_suites, proof_dependents=consumers)
