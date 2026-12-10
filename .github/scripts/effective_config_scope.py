"""Resolve Rust source scopes and test ancestry for the switch registry."""

from collections import defaultdict, deque
import re
import tomllib

from ci_tracks.rust_build_inputs import REVIEWED, inputs as reviewed_build_inputs
from ci_tracks.syntax import descendants, string_value

# Rust module paths must be fixed source inputs for test-only classification.
PATH = re.compile(r'path\s*=\s*"([^"\\]+)"\s*', re.S)
ENV_READS = frozenset({"var", "var_os", "vars", "vars_os"})
COMMENTS = {"line_comment", "block_comment"}
# These helpers need Cargo binary targets so the tests can spawn them.
# The Event Gateway image builds and ships only the cmaeg binary.
EG_TEST_BINARIES = {
    "cmaeg-admission-fixture": "tests/admission_fixture/fixture.rs",
    "cmaeg-media-probe": "tests/support/media_probe.rs",
}


def compact(node):
    return re.sub(r"\s+", "", node.text.decode())


def tail(node):
    return compact(node).rsplit("::", 1)[-1]


def attribute_items(node):
    item = node.prev_named_sibling
    while item is not None:
        if item.type == "attribute_item":
            yield item
        elif item.type not in COMMENTS:
            break
        item = item.prev_named_sibling


def attributes(node):
    for item in attribute_items(node):
        yield item.text.decode()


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


def phase(node, kind, path):
    if kind == "build_env" or path.endswith("/build.rs"):
        return "build"
    parent = node
    while parent is not None:
        if test_only(parent):
            return "test"
        if parent.type == "function_item":
            attribute = parent.prev_named_sibling
            while attribute is not None and attribute.type == "attribute_item":
                if compact(attribute) in {"#[test]", "#[tokio::test]"} or compact(attribute).startswith("#[tokio::test("):
                    return "test"
                attribute = attribute.prev_named_sibling
        parent = parent.parent
    return "runtime"


def enclosing_modules(node):
    while node is not None:
        if node.type == "mod_item":
            yield node
        node = node.parent


def module_names(ancestors):
    return [node.child_by_field_name("name").text.decode() for node in reversed(ancestors)]


def tokens(tree):
    return [node for node in tree.children[1:-1] if node.type not in COMMENTS]


def split_arguments(nodes):
    start = 0
    for index, node in enumerate(nodes):
        if node.type == ",":
            yield nodes[start:index]
            start = index + 1
    if start < len(nodes):
        yield nodes[start:]


def attribute_paths(parts, conditional=False, gated=False):
    if not parts:
        return
    name = parts[0].text
    if name == b"cfg_attr" and len(parts) == 2 and parts[1].type == "token_tree":
        arguments = iter(split_arguments(tokens(parts[1])))
        condition = b"".join(node.text for node in next(arguments, ())).decode()
        test_path = gated or requires_test(re.sub(r"\s+", "", condition))
        for attribute in arguments:
            yield from attribute_paths(attribute, True, test_path)
    elif name == b"path":
        text = "".join(node.text.decode() for node in parts)
        match = PATH.fullmatch(text)
        yield match[1] if match else None, conditional, gated


def module_paths(module):
    for item in attribute_items(module):
        attribute = item.named_children[0]
        yield from attribute_paths([node for node in attribute.children if node.type not in COMMENTS])


def literal_path(parts, crate):
    if len(parts) == 1:
        return string_value(parts[0])
    if len(parts) != 3 or parts[1].type != "!" or parts[2].type != "token_tree":
        raise ValueError("unsupported path expression")
    children = tokens(parts[2])
    if parts[0].text == b"env":
        if len(children) == 1 and string_value(children[0]) == "CARGO_MANIFEST_DIR":
            return str(crate)
        raise ValueError("unsupported path environment")
    if parts[0].text != b"concat":
        raise ValueError("unsupported path macro")
    if not children:
        raise ValueError("empty include path")
    return "".join(literal_path(path, crate) for path in split_arguments(children))


def include_arguments(node):
    if node.type == "macro_invocation":
        name = node.child_by_field_name("macro")
        if name.text.rsplit(b"::", 1)[-1] == b"include":
            yield next(child for child in node.named_children if child.type == "token_tree")
    elif node.type == "token_tree":
        parts = tokens(node)
        for name, bang, args in zip(parts, parts[1:], parts[2:]):
            if name.type == "identifier" and name.text == b"include" and bang.type == "!":
                yield args


def include_edges(node, source, directory, crate, graph, reviewed):
    for arguments in include_arguments(node):
        ancestors = list(enclosing_modules(node.parent))
        gated = test_only(node) or any(test_only(parent) for parent in ancestors)
        try:
            if arguments.type != "token_tree":
                raise ValueError("unsupported include arguments")
            parts = tokens(arguments)
            if parts and parts[-1].type == ",":
                parts.pop()
            target = (source.parent / literal_path(parts, crate)).resolve()
            if target not in graph:
                raise ValueError("include outside scanned sources")
        except ValueError:
            if source not in reviewed:
                yield None, directory, gated
        else:
            yield target, directory.joinpath(*module_names(ancestors)), gated


def source_edges(source, root_node, directory, crate, graph, reviewed):
    for node in descendants(root_node):
        if node.type in {"macro_invocation", "token_tree"}:
            inline = tuple(module_names(list(enclosing_modules(node.parent))))
            for target, child, gated in include_edges(
                node, source, directory, crate, graph, reviewed
            ):
                yield target, child, gated, inline
        if node.type != "mod_item" or node.child_by_field_name("body") is not None:
            continue
        ancestors = list(enclosing_modules(node.parent))
        gated = test_only(node) or any(test_only(parent) for parent in ancestors)
        name = node.child_by_field_name("name").text.decode()
        inline_names = module_names(ancestors)
        logical = (*inline_names, name)
        # An inline module with a redirected directory changes all its child paths.
        if any(any(module_paths(parent)) for parent in ancestors):
            yield None, directory, gated, logical
            continue
        parent = directory.joinpath(*inline_names)
        paths = list(module_paths(node))
        for path, _, test_path in paths:
            base = parent if inline_names else source.parent
            target = (base / path).resolve() if path is not None else None
            yield (
                target if target in graph else None,
                target.parent if target is not None else directory,
                gated or test_path,
                logical,
            )
        if all(conditional for _, conditional, _ in paths):
            for candidate in (parent / (name + ".rs"), parent / name / "mod.rs"):
                target = candidate.resolve()
                if target in graph:
                    child = target.parent if target.name == "mod.rs" else target.with_suffix("")
                    yield target, child, gated, logical


def module_references(source, root_node, directory, crate, graph, reviewed):
    for target, child, gated, _ in source_edges(
        source, root_node, directory, crate, graph, reviewed
    ):
        yield target, child, gated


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
                    path = target["path"]
                    eg_fixture = (
                        kind == "bin" and crate.name == "cmaeg"
                        and EG_TEST_BINARIES.get(target.get("name")) == path
                    )
                    yield crate / path, kind in {"test", "bench"} or eg_fixture
        build = package.get("package", {}).get("build")
        if isinstance(build, str):
            yield crate / build, False


def test_files(trees, crates):
    """Classify a file as test-only when its discovered entry points require tests."""
    seen = defaultdict(set)
    queue = deque()
    root_path = crates.resolve().parents[1]
    reviewed = set()
    for package, review in REVIEWED.items():
        manifest = root_path / package / "Cargo.toml"
        if not manifest.is_file():
            continue
        with manifest.open("rb") as stream:
            build_target = tomllib.load(stream)["package"].get("build", review.target)
        if build_target is True:
            build_target = "build.rs"
        build = reviewed_build_inputs(root_path, package, {f"{package}/{build_target}"})
        if build is not None:
            reviewed.update(root_path / name for name in build[1])

    for crate in crates.iterdir():
        if crate.is_dir():
            for root, is_test in crate_roots(crate):
                root = root.resolve()
                if root in trees:
                    queue.append((root, root.parent, crate.resolve(), is_test))

    visited = set()
    while queue:
        source, directory, crate, is_test = queue.popleft()
        key = (source, directory, crate, is_test)
        if key in visited:
            continue
        visited.add(key)
        seen[source].add(is_test)
        for target, next_directory, locally_test_only in module_references(
            source, trees[source], directory, crate, trees, reviewed
        ):
            test_edge = is_test or locally_test_only
            if target is not None:
                queue.append((target, next_directory, crate, test_edge))
            elif not test_edge:
                relative = source.relative_to(root_path)
                raise ValueError(f"{relative}: unable to resolve Rust source edge")
    return {source for source, modes in seen.items() if modes == {True}}
