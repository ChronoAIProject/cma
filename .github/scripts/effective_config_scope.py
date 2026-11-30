"""Resolve file-module test ancestry for the effective configuration gate."""

from collections import defaultdict, deque
import json
from pathlib import Path
import re
import tomllib

from ci_tracks.syntax import descendants

PATH_ATTRIBUTE = re.compile(r"#\[path\s*=\s*(\"(?:[^\"\\]|\\.)*\")\s*\]")


def attributes(node):
    attribute = node.prev_named_sibling
    while attribute is not None:
        if attribute.type == "attribute_item":
            yield attribute.text.decode()
        elif attribute.type not in {"line_comment", "block_comment"}:
            break
        attribute = attribute.prev_named_sibling


def skip_group(condition):
    """Remove the first balanced top-level argument from cfg(all(...))."""
    depth = 0
    quoted = False
    escaped = False
    for index, character in enumerate(condition):
        if escaped:
            escaped = False
        elif quoted and character == "\\":
            escaped = True
        elif character == '"':
            quoted = not quoted
        elif not quoted:
            if character == "(":
                depth += 1
            elif character == ")":
                depth -= 1
            elif character == "," and depth == 0:
                return condition[:index], condition[index + 1:]
    return condition, ""


def requires_test(condition):
    if condition == "test":
        return True
    for operator, combine in (("all", any), ("any", all)):
        if condition.startswith(f"{operator}(") and condition.endswith(")"):
            rest = condition[len(operator) + 1:-1]
            terms = []
            while rest:
                term, rest = skip_group(rest)
                terms.append(requires_test(term))
            return bool(terms) and combine(terms)
    return False


def test_only(node):
    for attr in attributes(node):
        compact = re.sub(r"\s+", "", attr)
        if compact.startswith("#[cfg(") and compact.endswith(")]"):
            if requires_test(compact[6:-2]):
                return True
    return False


def enclosing_modules(node):
    while node is not None:
        if node.type == "mod_item":
            yield node
        node = node.parent


def module_names(ancestors):
    return [node.child_by_field_name("name").text.decode() for node in reversed(ancestors)]


def module_references(source_file, root_node, module_directory, graph):
    for module in descendants(root_node):
        if module.type == "macro_invocation":
            name = module.child_by_field_name("macro")
            if name is not None and name.text == b"include":
                tokens = next((child for child in module.named_children if child.type == "token_tree"), None)
                if tokens:
                    try:
                        included = json.loads(tokens.text.decode()[1:-1].strip())
                    except json.JSONDecodeError:
                        continue
                    if isinstance(included, str):
                        target = (source_file.parent / included).resolve()
                        if target in graph:
                            ancestors = list(enclosing_modules(module.parent))
                            directory = module_directory.joinpath(*module_names(ancestors))
                            yield target, directory, test_only(module) or any(
                                test_only(parent) for parent in ancestors
                            )
            continue
        if module.type != "mod_item":
            continue
        if module.child_by_field_name("body") is not None:
            continue
        ancestors = list(enclosing_modules(module.parent))
        declared_path = next(
            (match for attr in attributes(module) if (match := PATH_ATTRIBUTE.fullmatch(attr))),
            None,
        )
        module_name = module.child_by_field_name("name").text.decode()
        inline_names = module_names(ancestors)
        if declared_path:
            parent_directory = (module_directory / Path(*inline_names)) if inline_names else source_file.parent
            candidates = [parent_directory / json.loads(declared_path[1])]
        else:
            directory = module_directory / Path(*inline_names)
            candidates = [directory / f"{module_name}.rs", directory / module_name / "mod.rs"]
        local_test = test_only(module) or any(test_only(node) for node in ancestors)
        for candidate in candidates:
            target = candidate.resolve()
            if target in graph:
                child_directory = (target.parent if declared_path or target.name == "mod.rs"
                                   else target.with_suffix(""))
                yield target, child_directory, local_test


def crate_roots(crate):
    for entry in ("src/lib.rs", "src/main.rs", "build.rs"):
        yield crate / entry, False
    for directory in ("src/bin", "examples", "tests", "benches"):
        for pattern in ("*.rs", "*/main.rs"):
            for file in (crate / directory).glob(pattern):
                yield file, directory in {"tests", "benches"}

    manifest = crate / "Cargo.toml"
    if manifest.is_file():
        with manifest.open("rb") as stream:
            package = tomllib.load(stream)
        for kind in ("bin", "example", "test", "bench", "lib"):
            targets = [package[kind]] if kind == "lib" and kind in package else package.get(kind, ())
            for target in targets:
                if "path" in target:
                    yield crate / target["path"], kind in {"test", "bench"}
        build = package.get("package", {}).get("build")
        if isinstance(build, str):
            yield crate / build, False


def test_files(trees, crates):
    """Classify a file as test-only when its discovered entry points require tests."""
    seen = defaultdict(set)
    queue = deque()
    for crate in crates.iterdir():
        if crate.is_dir():
            for root, is_test in crate_roots(crate):
                root = root.resolve()
                if root in trees:
                    queue.append((root, root.parent, is_test))

    visited = set()
    while queue:
        source, directory, is_test = queue.popleft()
        key = (source, directory, is_test)
        if key in visited:
            continue
        visited.add(key)
        seen[source].add(is_test)
        for target, next_directory, local_test in module_references(
            source, trees[source], directory, trees
        ):
            queue.append((target, next_directory, is_test or local_test))
    return {source for source, modes in seen.items() if modes == {True}}
