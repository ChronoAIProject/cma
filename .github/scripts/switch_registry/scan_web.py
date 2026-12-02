"""Find static Vite environment reads in Web source."""

import hashlib

import tree_sitter_typescript
from ci_tracks.syntax import TYPESCRIPT, descendants, parse, string_value
from tree_sitter import Language

from .model import KEY, Read, Scan, Site, Unresolved, source_files, symbol

TSX = Language(tree_sitter_typescript.language_tsx())
BUILT_INS = {"BASE_URL", "DEV", "MODE", "PROD", "SSR"}
TEST_SUFFIXES = (".test", ".spec", ".check")


def env_object(node):
    if node is None or node.type not in {"member_expression", "subscript_expression"}:
        return False
    obj = node.child_by_field_name("object")
    if obj is None or obj.type != "meta_property" or obj.text != b"import.meta":
        return False
    if node.type == "member_expression":
        return node.child_by_field_name("property").text == b"env"
    index = node.child_by_field_name("index")
    return index is not None and index.text in {b"'env'", b'"env"'}


def scan_source(path, tree, test=False):
    reads, unresolved = [], []
    for node in descendants(tree):
        if not env_object(node):
            continue
        parent = node.parent
        key = None
        default = None
        if (
            parent.type == "member_expression"
            and parent.child_by_field_name("object") == node
        ):
            key = parent.child_by_field_name("property").text.decode()
        elif (
            parent.type == "subscript_expression"
            and parent.child_by_field_name("object") == node
        ):
            try:
                key = string_value(parent.child_by_field_name("index"))
            except ValueError:
                pass
        if key in BUILT_INS:
            continue
        site = Site(path, symbol(parent))
        line = parent.start_point.row + 1
        if key is None or not KEY.fullmatch(key):
            if not test:
                unresolved.append(
                    Unresolved(site, line, hashlib.sha256(parent.text).hexdigest())
                )
            continue
        expression = parent.parent
        kind = None
        if expression.type == "binary_expression":
            rhs = expression.child_by_field_name("right")
            op = expression.child_by_field_name("operator")
            if (
                rhs is not None
                and op is not None
                and rhs.text in {b"'true'", b'"true"'}
            ) and op.text in {b"===", b"==", b"!==", b"!="}:
                kind = "bool"
                # Report the setting's absence as false regardless of the
                # polarity of the surrounding condition.
                default = False
        reads.append(Read(key, site, line, "web", kind, default, test))
    return Scan(reads, unresolved)


def scan(root):
    reads, unresolved = [], []
    for file in source_files(root, "web/src", {".ts", ".tsx", ".js", ".jsx", ".mjs"}):
        path = file.relative_to(root).as_posix()
        source = file.read_bytes()
        if b"import.meta" not in source:
            continue
        try:
            tree = parse(source, TSX if file.suffix in {".tsx", ".jsx"} else TYPESCRIPT)
        except ValueError:
            raise ValueError(f"{path}: Web source could not be scanned") from None
        test = file.stem.endswith(TEST_SUFFIXES) or bool(
            {"__tests__", "__fixtures__"}.intersection(file.parts)
        )
        observed = scan_source(path, tree, test)
        reads.extend(observed.reads)
        unresolved.extend(observed.unresolved)
    return Scan(reads, unresolved)
