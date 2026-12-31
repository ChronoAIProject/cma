"""Check source coverage against Verus's per-function results."""
from collections import Counter
import csv
import os
from os.path import normpath
from pathlib import Path
import re

from refusals import Refusal, collect, require
from vocabulary import (STRINGS, after_turbofish, block_comment_closed, collapse_colons,
                        imported_names, literal_value, significant as syntax_children, syntax_tree,
                        tokens)

OPEN = "stated, proof open"
BLOCKED = "cannot be stated in this tool"
CLAIM = "statement"
WRAPPER = "proved by core"
MARKS = {"proved", CLAIM, OPEN, BLOCKED, WRAPPER, "no decision"}
# Verus parses assume and assume_specification as exact keywords. Match their
# builtin, ghost constructors, and verifier attributes by complete spelling too.
ASSUMPTION_NAMES = {
    "assume",
    "assume_",
    "assume_compatibility_with_trait_spec",
    "assume_external_impl",
    "assume_new",
    "assume_new_fallback",
    "assume_specification",
    "assume_termination",
    "assume_unsupported_attributes",
}
OTHER_UNCHECKED = (
    r"admit|axiom|trusted"
    r"|external(?:_body|_fn_specification|_type_specification|_trait_specification|_trait_extension|_derive)?"
    r"|ignore|exec_allows_no_decreases_clause"
)
UNCHECKED_NAME = re.compile(OTHER_UNCHECKED)
# Source paths have a separate conservative text check.
UNCHECKED_PATH = re.compile(rf"\b(?:assume\w*|{OTHER_UNCHECKED})\b")

TRIVIA = {"WHITESPACE", "COMMENT", "OUTER_DOC_COMMENT", "INNER_DOC_COMMENT"}
DELIMITERS = {"(": ")", "[": "]", "{": "}"}
GHOST_CFG = ["#", "[", "cfg", "(", "verus_keep_ghost", ")", "]"]
GHOST_PRELUDE = ["use", "vstd", "::", "prelude", "::", "*", ";"]
SPEC_IMPL_PATHS = (
    ["vstd", "::", "std_specs", "::", "cmp", "::", "PartialEqSpecImpl"],
    ["vstd", "::", "std_specs", "::", "convert", "::", "FromSpecImpl"],
    ["vstd", "::", "std_specs", "::", "convert", "::", "TryFromSpecImpl"],
)
MODULE_FILE = re.compile(r'"(?:[A-Za-z_][A-Za-z_0-9]*/)*[A-Za-z_][A-Za-z_0-9]*\.rs"')
EXPRESSION_MACROS = {"assert", "assert_eq", "assert_ne", "debug_assert", "matches"}


def table(path, fields=None):
    with open(path, encoding="utf-8") as f:
        reader = csv.DictReader(f, delimiter="\t")
        if fields:
            require(reader.fieldnames == fields, "TABLE-FORMAT", f"invalid header in {path}")
        rows = list(reader)
        require(all(None not in row and None not in row.values() for row in rows),
                "TABLE-FORMAT", f"malformed row in {path}")
        return rows


def module_path_values(spelling):
    """Find path metadata on attributes, including nested cfg_attr lists."""
    for index, part in enumerate(spelling):
        if part != "#":
            continue
        bracket = index + (2 if spelling[index + 1:index + 2] == ["!"] else 1)
        if spelling[bracket:bracket + 3] == ["[", "path", "="]:
            yield bracket + 3
        if spelling[bracket:bracket + 3] != ["[", "cfg_attr", "("]:
            continue
        parents = ["cfg_attr"]
        for offset in range(bracket + 3, len(spelling)):
            item = spelling[offset]
            if item in DELIMITERS:
                parents.append(spelling[offset - 1] if item == "(" else "")
            elif item in DELIMITERS.values():
                parents.pop()
                if not parents:
                    break
            elif (item == "," and all(parent == "cfg_attr" for parent in parents)
                  and spelling[offset + 1:offset + 3] == ["path", "="]):
                yield offset + 3


def scanned_module_values(tree, path, files):
    """Locate top-level module literals that resolve inside the scanned source files."""
    if path.name.endswith("_spec.rs"):
        return
    for item in tree.get("children", []):
        children = item.get("children", [])
        if item["kind"] != "MODULE" or not any(child["kind"] == "SEMICOLON" for child in children):
            continue
        for attribute in (child for child in children if child["kind"] == "ATTR"):
            parts = [t for t in tokens(attribute) if t["kind"] not in TRIVIA]
            if len(parts) != 6 or [t["text"] for t in parts[:4]] != ["#", "[", "path", "="]:
                continue
            literal = parts[4]
            if parts[5]["text"] == "]" and MODULE_FILE.fullmatch(literal["text"]):
                target = path.parent / literal["text"][1:-1]
                if target in files and target != path and not target.is_symlink():
                    yield literal["start"][0]


def walk_tokens(node, in_macro=False):
    if "text" in node:
        yield node, in_macro
    nested = in_macro or node["kind"] == "TOKEN_TREE"
    for child in node.get("children", []):
        yield from walk_tokens(child, nested)


def receiver_admissions(node, parent=None):
    """Identify method names without exempting argument, body or import tokens."""
    kind = node["kind"]
    children = syntax_children(node)
    if kind == "METHOD_CALL_EXPR" or (kind == "FN" and parent == "ASSOC_ITEM_LIST"):
        name_kind = "NAME_REF" if kind == "METHOD_CALL_EXPR" else "NAME"
        for child in children:
            if child["kind"] == name_kind:
                yield from admission_offsets(child)
    if kind == "MACRO_CALL" and len(children) == 3:
        path, _, group = children
        names = [t["text"] for t in tokens(path) if t["kind"] not in TRIVIA]
        if group["kind"] == "TOKEN_TREE" and len(names) == 1 and names[0] in EXPRESSION_MACROS:
            yield from macro_receiver_admissions(group)
    if kind == "TOKEN_TREE":
        return
    for child in children:
        yield from receiver_admissions(child, kind)


def admission_offsets(node):
    for token in tokens(node):
        if token["kind"] == "IDENT" and token["text"].removeprefix("r#") == "admit":
            yield token["start"][0]


def macro_receiver_admissions(group):
    """Recognize receiver calls in assertion expressions and nested groups."""
    children = syntax_children(group)
    for index, child in enumerate(children):
        if child["kind"] == "TOKEN_TREE":
            if children[index - 1]["kind"] != "BANG" or (
                index >= 2 and children[index - 2].get("text") in EXPRESSION_MACROS
                and (index < 3 or children[index - 3]["kind"] != "COLON")
            ):
                yield from macro_receiver_admissions(child)
        elif child["kind"] == "IDENT" and child["text"].removeprefix("r#") == "admit":
            if index < 3 or children[index - 1]["kind"] != "DOT":
                continue
            if children[index - 2]["kind"] not in {
                "IDENT", "SELF_KW", "TOKEN_TREE", "QUESTION", "AWAIT_KW",
            }:
                continue
            end = after_turbofish(children, index + 1)
            if (end < len(children) and children[end]["kind"] == "TOKEN_TREE"
                    and children[end]["children"][0]["kind"] == "L_PAREN"):
                yield child["start"][0]


def balanced_end(seq, start):
    stack = []
    for pos in range(start, len(seq)):
        item = seq[pos]
        if item in DELIMITERS:
            stack.append(DELIMITERS[item])
        elif item in DELIMITERS.values():
            if not stack or stack[-1] != item:
                return None
            stack.pop()
            if not stack:
                return pos
    return None


def string_values(path, significant, macro_flags):
    values = {}
    for index, (token, in_macro) in enumerate(zip(significant, macro_flags)):
        kind = token["kind"]
        location = f"{path}:{token['start'][1] + 1}"
        # An ERROR node can represent valid Verus syntax. An ERROR token is a
        # lexer failure. The parser also recovers malformed string/char/byte tokens.
        require(kind != "ERROR", "INV-CFG", f"invalid Rust token in {location}")
        if kind not in STRINGS and kind not in {"CHAR", "BYTE"}:
            continue
        try:
            decoded = literal_value(token["text"], char=kind == "CHAR",
                                    byte_char=kind == "BYTE", allow_suffix=in_macro)
        except ValueError as error:
            require(False, "INV-CFG", f"invalid Rust literal in {location}: {error}")
        if kind in STRINGS:
            values[index] = decoded
    return values


def check_path_text(path, name):
    bad = UNCHECKED_PATH.search(name) if isinstance(name, str) else None
    require(not bad, "INV-UNCHECKED", f"unchecked item in {path} near {bad and bad[0]}")


def check_macro_imports(path, significant, spelling, *, refusals=None):
    index = 0
    while index < len(significant):
        if (significant[index]["kind"] == "USE_KW"
                and spelling[index + 1:index + 2] not in (["<"], [")"], ["]"], ["}"], [","])):
            end = index + 1
            while end < len(spelling) and spelling[end] != ";":
                end += 1
            names = set(imported_names(spelling[index + 1:end]))
            location = f"{path}:{significant[index]['start'][1] + 1}" if refusals is not None else path
            with collect(refusals):
                require("include" not in names, "INV-CFG", f"import of source include macro in {location}")
            with collect(refusals):
                require("cfg" not in names, "INV-CFG", f"import of conditional compilation macro in {location}")
            index = end
        index += 1


def check_source_includes(path, raw, spelling, values, files, is_client):
    valid_spec_includes = set()
    for index, part in enumerate(spelling):
        if part != "include" or spelling[index + 1:index + 2] != ["!"]:
            continue
        opening = spelling[index + 2:index + 3]
        closing = DELIMITERS.get(opening[0]) if opening else None
        end = index + (5 if spelling[index + 4:index + 5] == [","] else 4)
        name = values.get(index + 3)
        check_path_text(path, name)
        error = f"source include outside the approved scan in {path}"
        require(closing and spelling[end:end + 1] == [closing]
                and isinstance(name, str) and "\0" not in name, "INV-CFG", error)
        relative = Path(name)
        candidate = path.parent / relative
        target = Path(normpath(candidate))
        try:
            # Let the filesystem check directory components before Python
            # normalizes a trailing slash, '.' or '..' on a regular file.
            original = os.path.join(path.parent, name)
            os.stat(original)
            resolved = Path(os.path.realpath(original, strict=True))
        except (OSError, RuntimeError):
            resolved = None
        guarded = (raw[index] == "include" and index >= len(GHOST_CFG)
                   and raw[index - len(GHOST_CFG):index] == GHOST_CFG)
        semicolon = spelling[end + 1:end + 2] == [";"]
        require(not relative.is_absolute() and target in files and target != path
                and not target.is_symlink() and resolved is not None and resolved == target.resolve()
                and not path.name.endswith("_spec.rs") and semicolon
                and (is_client or guarded and target.name.endswith("_spec.rs")), "INV-CFG", error)
        if not is_client and guarded and target.name.endswith("_spec.rs"):
            valid_spec_includes.add(index)
    return valid_spec_includes


def ghost_trait_spec(raw, start):
    """Recognize a single spec-only trait item, guarded out of the Rust build."""
    prefix = ["::", "vstd", "::", "prelude", "::", "verus_trait_impl", "!", "{"]
    try:
        opening = raw.index("{", start, start + 11)
    except ValueError:
        return False
    if collapse_colons(raw[start:opening+1]) != prefix:
        return False
    end = balanced_end(raw, opening)
    if end is None:
        return False
    item = raw[opening+1:end]
    if item[:1] in (["open"], ["closed"]):
        item = item[1:]
    if item[:2] != ["spec", "fn"] or item[3:4] != ["("]:
        return False
    params = balanced_end(item, 3)
    if params is None:
        return False
    try:
        body = item.index("{", params + 1)
    except ValueError:
        return False
    return (balanced_end(item, body) == len(item) - 1
            and all(token not in {"fn", "impl", "trait", "static", "const", "unsafe"}
                    for token in item[params+1:]))


def allowed_attribute(raw_inner, inner_sp, is_inner, is_spec, is_client, raw, after_index, valid_spec_includes):
    if is_spec:
        return not is_inner and collapse_colons(raw_inner) == ["verifier", "::", "prophetic"]
    if not is_inner and raw_inner == ["cfg", "(", "test", ")"]:
        return True
    if not is_inner and not is_client and raw_inner == ["cfg", "(", "verus_keep_ghost", ")"]:
        return (collapse_colons(raw[after_index:after_index+9])[:len(GHOST_PRELUDE)] == GHOST_PRELUDE
                or after_index in valid_spec_includes or ghost_trait_spec(raw, after_index)
                or collapse_colons(raw[after_index:after_index+12])[:7] in (
                    ["::", "vstd", "::", "prelude", "::", "proof", "!"],
                    ["::", "vstd", "::", "prelude", "::", "proof_decl", "!"],
                ))
    if is_inner and raw_inner == ["cfg_attr", "(", "verus_keep_ghost", ",", "feature", "(", "proc_macro_hygiene", ")", ")"]:
        return True
    if not is_inner and raw_inner == ["cfg_attr", "(", "verus_keep_ghost", ",", "allow", "(", "unused", ",", "verus_impl_method_marker", ")", ")"]:
        return True
    if not is_inner and raw_inner == ["cfg_attr", "(", "verus_keep_ghost", ",", "verus_verify", ")"]:
        return True
    if not is_inner and raw_inner[:6] == ["cfg_attr", "(", "verus_keep_ghost", ",", "verus_spec", "("]:
        spec_end = balanced_end(raw_inner, 5)
        return (spec_end == len(raw_inner) - 2 and raw_inner[-1] == ")"
                and "verus_keep_ghost" not in inner_sp[6:spec_end])
    if (not is_inner and raw_inner[:7] == ["cfg_attr", "(", "not", "(", "verus_keep_ghost", ")", ","]
            and raw_inner[-1] == ")"):
        payload = raw_inner[7:-1]
        if "verus_keep_ghost" in inner_sp[7:-1]:
            return False
        if payload in (["from"], ["derive", "(", "Serialize", ",", "Deserialize", ")"]):
            return True
        if collapse_colons(payload) == ["derive", "(", "thiserror", "::", "Error", ")"]:
            return True
        return payload[:2] in (["serde", "("], ["error", "("]) and balanced_end(payload, 1) == len(payload) - 1
    if is_client and not is_inner and collapse_colons(raw_inner) == ["verifier", "::", "bit_vector"]:
        return True
    return False


def check_conditionals(path, significant, raw, spelling, is_client, valid_spec_includes, *, refusals=None):
    is_spec = path.name.endswith("_spec.rs")
    reason = f"executable code in ghost file {path}" if is_spec else f"conditional executable body in {path}"
    allowed_vkg = set()
    for index, (token, part) in enumerate(zip(significant, spelling)):
        detail = f"{reason}:{token['start'][1] + 1}" if refusals is not None else reason
        with collect(refusals):
            require(not (part == "cfg" and spelling[index + 1:index + 2] == ["!"]), "INV-CFG", detail)
        if is_spec:
            if token["kind"] == "FN_KW":
                with collect(refusals):
                    require(index > 0 and significant[index - 1]["kind"] == "IDENT" and raw[index - 1] == "spec",
                            "INV-CFG", detail)
            elif token["kind"] == "IMPL_KW":
                head = collapse_colons(raw[index + 1:index + 15])
                with collect(refusals):
                    require(any(head[:len(prefix)] == prefix for prefix in SPEC_IMPL_PATHS), "INV-CFG", detail)
        if part != "#":
            continue
        bracket = index + (2 if spelling[index + 1:index + 2] == ["!"] else 1)
        if spelling[bracket:bracket + 1] != ["["]:
            continue
        end = balanced_end(spelling, bracket)
        if end is None:
            with collect(refusals):
                require(False, "INV-CFG", f"unbalanced attribute in {path}")
            continue
        inner_sp = spelling[bracket + 1:end]
        attr_head = inner_sp[0] if inner_sp else ""
        if attr_head == "verifier" or attr_head.startswith("cfg") or "verus_keep_ghost" in inner_sp:
            ok = allowed_attribute(raw[bracket + 1:end], inner_sp, bracket == index + 2, is_spec, is_client,
                                   raw, end + 1, valid_spec_includes)
            with collect(refusals):
                require(ok, "INV-CFG", detail)
            if "verus_keep_ghost" in inner_sp:
                allowed_vkg.add(bracket + 1 + inner_sp.index("verus_keep_ghost"))
    for index, part in enumerate(spelling):
        if part == "verus_keep_ghost" and index not in allowed_vkg:
            detail = f"{reason}:{significant[index]['start'][1] + 1}" if refusals is not None else reason
            with collect(refusals):
                require(False, "INV-CFG", detail)


def check_tokens(path, source, files, is_client, *, refusals=None):
    tree = syntax_tree(path, source)
    significant = []
    macro_flags = []
    for token, in_macro in walk_tokens(tree):
        if token["kind"] not in TRIVIA:
            significant.append(token)
            macro_flags.append(in_macro)
        elif token["kind"] != "WHITESPACE":
            require(block_comment_closed(token["text"]), "INV-CFG",
                    f"unterminated comment in {path}:{token['start'][1] + 1}")
    raw = [token["text"] for token in significant]
    spelling = [text.removeprefix("r#") if token["kind"] == "IDENT" else text
                for text, token in zip(raw, significant)]
    methods = set(receiver_admissions(tree)) if "admit" in spelling else set()
    bad = ((text, token) for text, token in zip(spelling, significant)
           if token["kind"] == "IDENT" and token["start"][0] not in methods
           and (text in ASSUMPTION_NAMES or UNCHECKED_NAME.fullmatch(text)))
    for text, token in bad:
        where = f"{path}:{token['start'][1] + 1}" if refusals is not None else str(path)
        with collect(refusals):
            require(False, "INV-UNCHECKED", f"unchecked item in {where} near {text}")
    values = string_values(path, significant, macro_flags)
    module_paths = set(scanned_module_values(tree, path, files))
    for index in module_path_values(spelling):
        with collect(refusals):
            check_path_text(path, values.get(index))
            require(index < len(significant) and significant[index]["start"][0] in module_paths,
                    "INV-CFG", f"module source path escapes the proof scan in {path}")
    check_macro_imports(path, significant, spelling, refusals=refusals)
    valid_spec_includes = set()
    with collect(refusals):
        valid_spec_includes = check_source_includes(path, raw, spelling, values, files, is_client)
    check_conditionals(path, significant, raw, spelling, is_client, valid_spec_includes, refusals=refusals)


def collect_rust_files(root):
    if root.is_symlink() and root.is_dir():
        require(False, "INV-CFG", f"symlinked source directory in {root}")
    if root.is_file():
        return {root}
    if not root.exists():
        return set()
    files = set()
    for dirpath, dirnames, filenames in os.walk(root):
        base = Path(dirpath)
        for dirname in sorted(dirnames):
            candidate = base / dirname
            require(not candidate.is_symlink(), "INV-CFG", f"symlinked source directory in {candidate}")
        for filename in sorted(filenames):
            if filename.endswith(".rs"):
                files.add(base / filename)
    return files


def check_body(src, client, *, refusals=None):
    # A conservative deny list supplements the compiler inventory. A filename
    # never exempts production code, even if the name ends in _tests.rs.
    production = collect_rust_files(src)
    clients = collect_rust_files(client)
    for path in [*sorted(production), *sorted(clients)]:
        source = path.read_bytes()
        files = clients if path in clients else production
        with collect(refusals):
            check_tokens(path, source, files, path in clients, refusals=refusals)


def canonical(path):
    path = re.sub(r"^<([\w:]+) as std::convert::(?:Try)?From<[\w:]+>>::((?:try_)?from)$", r"\1::\2", path)
    path = re.sub(r"^<([\w:]+) as std::default::Default>::default$", r"\1::default", path)
    return path.replace("::<T>::", "::")


def impl_name(path):
    path = re.sub(r" as (?:std|core)::(?:convert|default)::(?=(?:From|TryFrom|Default)[<>])",
                  " as ", path)
    return re.sub(r"\s+", "", path)


METHOD_PATH_SEGMENT = r"(?:r#)?[^\W\d]\w*"
METHOD_PATH = rf"(?:{METHOD_PATH_SEGMENT}::)*{METHOD_PATH_SEGMENT}"
EXPLICIT_RECEIVER = rf"{METHOD_PATH_SEGMENT}(?:::{METHOD_PATH_SEGMENT})+"
EXPLICIT_IMPL = re.compile(
    rf"(?:(?P<module>{METHOD_PATH})::)?<impl\s+"
    rf"(?P<receiver>{EXPLICIT_RECEIVER})"
    rf"(?P<arguments>(?:::)?<[^\r\n]+>)?>::(?P<method>{METHOD_PATH_SEGMENT})"
    rf"(?P<method_args>::<[^\r\n]+>)?"
)
QUALIFIED_RESULT = re.compile(r"(?:::|^)<impl\s")
HIR_IMPL_METHOD = re.compile(
    rf"DefId\(0:\d+ ~ \w+\[\w+\]::(?:(?P<module>{METHOD_PATH})::)?"
    rf"\{{impl#\d+\}}::(?P<method>{METHOD_PATH_SEGMENT})\)"
)
LIFETIME_ARGUMENT = r"'[^\W\d]\w*"
LIFETIME_METHOD = re.compile(
    rf"(?P<owner>{METHOD_PATH})(?:::)?"
    rf"<\s*{LIFETIME_ARGUMENT}(?:\s*,\s*{LIFETIME_ARGUMENT})*\s*,?\s*>"
    rf"::(?P<method>{METHOD_PATH_SEGMENT})"
)


def lifetime_method_key(path):
    # Rustdoc and Verus can spell a lifetime-only receiver differently.
    # Keep the complete module and owner path and leave other impl forms intact.
    method = LIFETIME_METHOD.fullmatch(path)
    return f"{method['owner']}::{method['method']}" if method else path


def explicit_impl_results(inventory, paths, conventional):
    displays = {path: display for path in conventional if (display := EXPLICIT_IMPL.fullmatch(path))}
    # The compiler records the type's defining path separately from the
    # lexical impl module. Index every impl before checking uniqueness.
    methods = {}
    missing_receivers = set()
    missing_owners = set()
    if inventory and displays:
        for name, fn in inventory.functions.items():
            owner = HIR_IMPL_METHOD.fullmatch(fn.definition)
            proof_name = fn.proof_name or name
            if not owner:
                if fn.receiver:
                    missing_owners.add((fn.receiver, proof_name.rsplit("::", 1)[-1]))
                continue
            module, method = owner["module"] or "", owner["method"]
            if fn.receiver:
                local_name = name.removeprefix(getattr(fn.target, "prefix", ""))
                methods.setdefault((module, fn.receiver, method), []).append((local_name, proof_name))
            else:
                missing_receivers.add((module, method))

    aliases = {}
    reported = Counter()
    for path in paths:
        keys = {lifetime_method_key(conventional[path])}
        if display := displays.get(path):
            module, receiver, method = display["module"] or "", display["receiver"], display["method"]
            matches = methods.get((module, receiver, method), ())
            keys.update(lifetime_method_key(proof_name) for _, proof_name in matches)
            if receiver.rpartition("::")[0] == module:
                # Even without a HIR impl site, reserve the same-module
                # spelling when checking competing lifetime results.
                keys.add(f"{receiver}::{method}")
            # Argument lists can reserve an owner. They cannot supply an alias
            # to an inventory entry that may have lost those arguments.
            has_arguments = display["arguments"] or display["method_args"]
            if (not has_arguments and len(matches) == 1 and (module, method) not in missing_receivers
                    and (receiver, method) not in missing_owners):
                name, proof_name = matches[0]
                # Inventory names can retain the receiver's lexical spelling
                # (for example super::Type). Accept only a plain path in the
                # HIR impl's module ending in that receiver and member.
                prefix = module + "::" if module else ""
                suffix = receiver.rsplit("::", 1)[-1] + "::" + method
                if (name == proof_name and re.fullmatch(METHOD_PATH, name)
                        and name.startswith(prefix) and (name == suffix or name.endswith("::" + suffix))):
                    aliases[path] = proof_name
        reported.update(keys)
    return aliases, reported


def result_names(result, inventory=None, success=True):
    expected = [(fn.proof_name or name, fn) for name, fn in inventory.functions.items()] if inventory else []
    exact = Counter(name for name, _ in expected)
    impls = {impl_name(name): name for name, _ in expected if name.startswith("<")}
    modules = result["times-ms"]["smt"]["smt-run-module-times"]
    functions = [f for m in modules for f in m.get("function-breakdown", [])]
    candidates = {}
    for name, fn in expected:
        candidates.setdefault(lifetime_method_key(name), []).append((name, fn))
    paths = [f["def-path"] for f in functions if isinstance(f.get("def-path"), str)]
    conventional = {path: path if path in exact or QUALIFIED_RESULT.search(path)
                    else impls.get(impl_name(path), canonical(path))
                    for path in paths}
    # Include both successful and failed entries so a control cannot claim
    # the identity of a different entry from the same verifier output.
    explicit, reported = explicit_impl_results(inventory, paths, conventional)
    names = set()
    for function in functions:
        if function["success"] != success or (success and function["mode:"] != "exec"):
            continue
        path = function["def-path"]
        name = conventional[path]
        if name not in exact:
            if match := explicit.get(path):
                if exact[match] == reported[match] == 1:
                    name = match
            else:
                key = lifetime_method_key(path)
                matches = candidates.get(key, ())
                if len(matches) == 1 and reported[key] == 1:
                    match, fn = matches[0]
                    if (key != path or key != match) and key.rpartition("::")[0] == fn.receiver:
                        name = match
        names.add(name)
    return names


def success_names(result, inventory=None):
    summary = result["verification-results"]
    require(summary["is-verifying-entire-crate"] and summary["success"] and
            summary["errors"] == 0, "PROOF-FAILED", "whole-crate verification failed")
    return result_names(result, inventory)


def drift(expected, rows):
    by_name = {row["function"]: row for row in rows}
    require(len(rows) == len(by_name), "INV-UNLISTED", "duplicate function in logic inventory")
    for name in sorted(expected.keys() | by_name.keys()):
        if name in expected:
            fn = expected[name]
            actual = fn.file
        else:
            actual = "missing function"
        if name not in by_name:
            yield f"{name}: no row, found {actual}"
        else:
            row = by_name[name]
            recorded = row["file"]
            if actual != recorded:
                yield f"{name}: recorded {recorded}, found {actual}"


def counts(rows):
    deciding = [r for r in rows if r["kind"] == "deciding"]
    return {
        "functions": len(rows),
        "deciding": len(deciding),
        "proved": sum(r["status"] == "proved" for r in deciding),
        "open": sum(r["status"] == OPEN for r in deciding),
        "blocked": sum(r["status"] == BLOCKED for r in deciding),
        "no decision": sum(row["kind"] == "no decision" for row in rows),
        "unmarked": sum(row["status"] == "unmarked" for row in rows),
        "verified statements": sum(r["status"] == "proved" for r in rows),
    }


def local_calls(functions):
    """Resolve exact compiler definitions within units and across owned library edges."""
    definitions, libraries = {}, {}
    for name, fn in functions.items():
        if fn.definition:
            key = id(fn.target), fn.definition
            require(key not in definitions, "INV-COMPILER", "ambiguous local definition " + fn.definition)
            definitions[key] = name
        artifact = getattr(fn.target, "library_unit", None)
        if artifact is not None and fn.target.kind == "lib" and fn.library_definition:
            key = artifact, fn.library_definition
            require(key not in libraries, "INV-COMPILER", "ambiguous library definition " + fn.definition)
            libraries[key] = name

    def destination(fn, index, definition):
        if index not in fn.library_calls:
            return definitions.get((id(fn.target), definition))
        if getattr(fn.target, "kind", None) != "bin":
            return None
        item, awaited = fn.library_calls[index]
        target = libraries.get((fn.target.library_unit, item))
        if target is not None and (not functions[target].is_async or awaited):
            return target
        return None

    return {
        name: tuple(destination(fn, index, definition) for index, definition in enumerate(fn.callees, 1))
        for name, fn in functions.items() if fn.definition
    }


def call_routes(graph, caller, core):
    """Find the bodies reached before the core and the edges leading to it."""
    parents = {}
    seen = set()
    pending = [caller]
    while pending:
        name = pending.pop()
        if name in seen or name == core:
            continue
        seen.add(name)
        for child in graph.get(name, ()):
            if child is None:
                continue
            parents.setdefault(child, set()).add(name)
            pending.append(child)
    pending = [core]
    edges = set()
    while pending:
        child = pending.pop()
        for parent in parents.pop(child, ()):
            edges.add((parent, child))
            pending.append(parent)
    return seen, edges


def core_edges(graph, caller, core):
    return sorted(call_routes(graph, caller, core)[1])


def audit(inventory, rows, result=None, *, boundary_errors=None, refusals=None, links=None):
    expected = inventory.functions
    # Executable results are target-local. A binary wrapper can still use
    # the validated call graph and obligations of the whole package.
    linked_inventory, linked_rows = links if links is not None else (inventory, rows)
    by_name = {row["function"]: row for row in linked_rows}
    graph = local_calls(linked_inventory.functions)
    changes = list(drift(expected, rows))
    with collect(refusals):
        require(not changes, "INV-UNLISTED", "function inventory mismatch\n" + "\n".join(changes))
    verified = success_names(result, inventory) if result is not None else None
    if verified is not None:
        extra = verified - {fn.proof_name or name for name, fn in expected.items()}
        for name in sorted(extra) if refusals is not None else extra:
            derived = re.fullmatch(r"<(.+?) as (?:std|core)::\w+::(\w+)>::(\w+)", name)
            key = ((derived[1].split("<")[0].split("::")[-1], derived[3], derived[2])
                   if derived else (name.split("::")[-2], name.split("::")[-1], "Default")
                   if "::" in name else (name, name, ""))
            with collect(refusals):
                require(key in inventory.derived, "INV-UNLISTED", "Verus found an unlisted executable " + name)
    for row in rows:
        if refusals is not None and row["function"] not in expected:
            continue
        with collect(refusals):
            audit_row(row, expected, by_name, graph, verified, boundary_errors)


def audit_row(row, expected, by_name, graph, verified, boundary_errors):
    name = row["function"]
    fn = expected[name]
    status = row["status"]
    if status == "unmarked":
        require(not fn.statement and not any(row[key] for key in ("predicate", "client", "control", "kind", "boundary")),
                "INV-MARKER", f"unmarked function carries obligations: {name}")
        return
    require(status in MARKS and row["reason"].strip() and row["decision"].strip()
            and row["kind"] in {"deciding", "no decision"}, "INV-MARKER", "missing decision " + name)
    if row["kind"] == "deciding" or status in ("proved", CLAIM, OPEN, WRAPPER):
        require(re.fullmatch(r"[\w:-]+", row["boundary"]), "BOUNDARY-MISSING", "missing boundary test " + name)
    if row["kind"] == "no decision":
        if fn.call_gaps:
            failure = Refusal("INV-CALL", f"{name} ({fn.file}) needs call evidence: " + ", ".join(fn.call_gaps))
            if boundary_errors is None or verified is not None or not fn.call_records_complete:
                raise failure
            # A call gap alone sets choice. Retain the refusal while validating
            # the remaining links and every other input to the test target.
            boundary_errors.append(failure)
        if not fn.call_gaps or fn.decision:
            require(not fn.choice, "INV-DECISION", f"{fn.decision} in no decision row {name}")
        require(status != OPEN, "INV-DECISION", "open proof in no decision row " + name)
    else:
        require(status != "no decision", "INV-DECISION", "deciding row without a proof status " + name)
    if status in ("proved", CLAIM):
        require(fn.statement and row["predicate"] == fn.predicate, "PROOF-CLAIM", "missing statement " + name)
        if verified is not None:
            require((fn.proof_name or name) in verified, "PROOF-MISSING", "missing successful Verus check " + name)
    else:
        require(not fn.statement, "PROOF-CLAIM", "unreported statement " + name)
    if status in ("proved", CLAIM, OPEN):
        for key in ("predicate", "client", "control"):
            require(re.fullmatch(r"[A-Za-z_][\w:]*" if key != "control" else r"[A-Za-z_][\w-]*", row[key]), "PROOF-CONTROLS", f"missing {key} {name}")
    elif status == WRAPPER:
        core = by_name.get(row["predicate"])
        require(core and core["status"] in ("proved", CLAIM) and row["client"] == core["client"]
                and not row["control"], "PROOF-CLAIM", "missing verified core for " + name)
        require(core_edges(graph, name, row["predicate"]), "PROOF-CLAIM",
                f"{name} has no typed local call path to {row['predicate']}")
    else:
        require(not any(row[key] for key in ("predicate", "client", "control")),
                "PROOF-CONTROLS", "unexpected proof metadata " + name)
