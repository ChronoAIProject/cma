"""Use rust-analyzer's Rust tokens, including inactive code, for F1 and F3."""
from collections import defaultdict
import json
import os
from pathlib import Path
import re
import subprocess

from charter import NON_SERVICE, facts, policy
from rust_surface import NIGHTLY


def words(name, forbidden):
    value = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    value = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", value)
    tokens = re.findall("[a-z0-9]+", value.lower())
    joined = "".join(tokens)
    return sorted(w for w in forbidden if (w in tokens if len(w) == 2 else
                  w.replace("_", "") in joined))


STRINGS = {"STRING", "BYTE_STRING", "C_STRING"}
TRIVIA = {"WHITESPACE", "COMMENT"}
COMMENTS = {"COMMENT", "OUTER_DOC_COMMENT", "INNER_DOC_COMMENT"}
DELIMITERS = {"L_PAREN": "R_PAREN", "L_BRACK": "R_BRACK", "L_CURLY": "R_CURLY"}
PATH_SEGMENTS = {"IDENT", "CRATE_KW", "SELF_KW", "SUPER_KW"}
EXPANSION_REQUIRED = {"concat_bytes", "env", "option_env", "stringify"}
FORMAT_MACROS = {"format", "format_args"}
VALUE_MACROS = EXPANSION_REQUIRED | FORMAT_MACROS | {"concat", "include_str", "include_bytes"}
FORMAT_BRACE = re.compile(r"\{\{|\}\}|\{\}|[{}]")
SIMPLE_ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}
# rustc skips only space, tab, LF and CR after a continuation.
ESCAPE = re.compile(r"""\\(?:(?P<simple>[ntr0\\"'])|x(?P<byte>[0-9a-fA-F]{2})|
                        u\{(?P<scalar>[0-9a-fA-F][0-9a-fA-F_]*)\}|
                        (?P<continuation>\n[ \t\n\r]*))?|\r""", re.VERBOSE)


def block_comment_closed(text):
    """Rust block comments nest; rust-analyzer still emits COMMENT when unclosed."""
    if not text.startswith("/*"):
        return True
    depth = 0
    index = 0
    end = len(text)
    while index < end:
        pair = text[index:index + 2]
        if pair == "/*":
            depth += 1
            index += 2
        elif pair == "*/":
            depth -= 1
            index += 2
            if depth == 0:
                return index == end
        else:
            index += 1
    return False


def collapse_colons(seq):
    """Normalize macro token-tree ': :' pairs into '::' for path matching."""
    out = []
    index = 0
    while index < len(seq):
        if seq[index] == ":" and index + 1 < len(seq) and seq[index + 1] == ":":
            out.append("::")
            index += 2
        else:
            out.append(seq[index])
            index += 1
    return out


def imported_names(seq):
    """Yield imported leaf names and rename targets from tokens after `use`."""
    prefix_stack = []
    last = None
    for part in collapse_colons(seq):
        if part == "{":
            prefix_stack.append(last)
            last = None
        elif part in {"}", ",", "as"}:
            if last is not None:
                yield last
            if part == "}" and prefix_stack:
                prefix_stack.pop()
            last = None
        elif part == "self":
            if prefix_stack and prefix_stack[-1] is not None:
                yield prefix_stack[-1]
            last = None
        elif part == "*":
            last = None
        elif part in {"::", "crate", "super"}:
            continue
        else:
            last = part
    if last is not None:
        yield last


def literal_value(token, *, char=False, byte_char=False, allow_suffix=False):
    """Decode one Rust token to text or bytes for the source vocabulary check."""
    quote = "'" if char or byte_char else '"'
    prefix, opening, tail = token.partition(quote)
    mode, raw, hashes = prefix.partition("r")
    if (not opening or mode not in {"", "b", "c"} or hashes.strip("#")
            or len(hashes) > 255 or (char and prefix) or (byte_char and prefix != "b")):
        raise ValueError("invalid literal delimiter")
    body, closing, suffix = tail.rpartition(quote + hashes)
    if not closing or (suffix and not allow_suffix):
        raise ValueError("invalid literal delimiter or suffix")

    body = body.replace("\r\n", "\n")
    if mode == "b" and not body.isascii():
        raise ValueError("non-ASCII source character in byte literal")
    if raw:
        if "\r" in body:
            raise ValueError("bare carriage return in literal")
        value = body.encode("utf-8") if mode else body
    else:
        parts = []
        offset = 0
        for match in ESCAPE.finditer(body):
            parts.append(body[offset:match.start()])
            simple, byte, scalar, continuation = match.groups()
            if simple:
                parts.append(SIMPLE_ESCAPES[simple])
            elif byte:
                code = int(byte, 16)
                if not mode and code > 0x7f:
                    raise ValueError("non-ASCII hex escape in text literal")
                parts.append(bytes([code]) if mode else chr(code))
            elif scalar:
                digits = scalar.replace("_", "")
                if mode == "b" or len(digits) > 6:
                    raise ValueError("invalid Unicode escape")
                code = int(digits, 16)
                if code > 0x10ffff or 0xd800 <= code <= 0xdfff:
                    raise ValueError("invalid Unicode scalar")
                parts.append(chr(code))
            elif not continuation or char or byte_char:
                raise ValueError("invalid escape or bare carriage return")
            offset = match.end()
        parts.append(body[offset:])
        value = (b"".join(p.encode("utf-8") if isinstance(p, str) else p for p in parts)
                 if mode else "".join(parts))
    if (char or byte_char) and (len(value) != 1 or body in {"\n", "\t", "'"}):
        raise ValueError("invalid character literal")
    if mode == "c" and b"\0" in value:
        raise ValueError("NUL in C string literal")
    return value


def significant(node):
    return [child for child in node.get("children", []) if child["kind"] not in TRIVIA]


def macro_arguments(group):
    """Use only direct children so commas in nested groups stay in their arguments."""
    seq = significant(group)
    if len(seq) < 2 or DELIMITERS.get(seq[0]["kind"]) != seq[-1]["kind"]:
        raise ValueError("missing macro delimiter")
    start = 1
    for i, token in enumerate(seq[1:-1], 1):
        if token["kind"] == "COMMA":
            if i == start:
                raise ValueError("empty macro argument")
            yield seq[start:i]
            start = i + 1
    if start < len(seq) - 1:
        yield seq[start:-1]


def argument_macro(arg):
    if len(arg) < 3 or [t["kind"] for t in arg[-3:]] != ["IDENT", "BANG", "TOKEN_TREE"]:
        return None
    # Inside a token tree rust-analyzer returns the two colons separately.
    path = "".join("I" if t["kind"] in PATH_SEGMENTS else t.get("text", "?") for t in arg[:-2])
    if re.fullmatch(r"(?:::)?(?:I::)*I", path):
        return arg[-3]["text"].removeprefix("r#")
    return None


def literal_argument(arg):
    token = arg[0]
    kind = token["kind"]
    if len(arg) == 1 and kind in {"STRING", "CHAR"}:
        return literal_value(token["text"], char=kind == "CHAR")
    if len(arg) == 1 and kind in {"TRUE_KW", "FALSE_KW"}:
        return token["text"]
    if argument_macro(arg) == "concat":
        return concat_value(arg[-1])
    raise ValueError("unsupported argument; use explicit literals or verify the expansion")


def concat_value(group):
    """Read source arguments in the literal subset of the built-in concat! syntax."""
    return "".join(literal_argument(arg) for arg in macro_arguments(group))


def format_fragment(arg):
    """Recognize explicit fragments even when their argument form needs expansion."""
    if [t["kind"] for t in arg[:2]] == ["IDENT", "EQ"]:
        arg = arg[2:]
    while arg:
        if arg[0]["kind"] == "AMP":
            arg = arg[2:] if arg[1:2] and arg[1]["kind"] == "MUT_KW" else arg[1:]
        elif arg[0]["kind"] == "STAR":
            arg = arg[1:]
        elif len(arg) == 1 and arg[0]["kind"] == "TOKEN_TREE":
            group = significant(arg[0])
            if (len(group) < 2 or (group[0]["kind"], group[-1]["kind"]) not in {
                    ("L_PAREN", "R_PAREN"), ("L_CURLY", "R_CURLY")}):
                break
            arg = group[1:-1]
        elif any(t["kind"] == "AS_KW" for t in arg):
            arg = arg[:next(i for i, t in enumerate(arg) if t["kind"] == "AS_KW")]
        else:
            break
    return ((len(arg) == 1 and arg[0]["kind"] in {"STRING", "CHAR"})
            or argument_macro(arg) in VALUE_MACROS)


def format_value(group):
    """Check literal fragments substituted by plain {} placeholders."""
    args = list(macro_arguments(group))
    if not any(format_fragment(arg) for arg in args[1:]):
        return None
    template, *values = args
    if len(template) != 1 or template[0]["kind"] != "STRING":
        raise ValueError("unsupported format template")
    text = literal_value(template[0]["text"])
    braces = FORMAT_BRACE.findall(text)
    if any(len(brace) == 1 for brace in braces) or braces.count("{}") != len(values):
        raise ValueError("unsupported format placeholders")
    return text.format(*(literal_argument(arg) for arg in values))


def included_value(group, name, path, root):
    args = list(macro_arguments(group))
    if len(args) != 1 or len(args[0]) != 1 or args[0][0]["kind"] != "STRING":
        raise ValueError("expected a literal path within the crate")
    value = literal_value(args[0][0]["text"])
    relative = Path(value)
    if relative.is_absolute() or "\0" in value:
        raise ValueError("expected a relative path within the crate")
    try:
        # Keep the original spelling until resolution. Path would discard
        # trailing slashes and dot components before checking the filesystem.
        target = Path(os.path.realpath(os.path.join(path.parent, value), strict=True))
        if not target.is_relative_to(root) or not target.is_file():
            raise ValueError("included file is unavailable within the crate")
        data = target.read_bytes()
        return data.decode("utf-8") if name == "include_str" else data
    except (OSError, RuntimeError, UnicodeDecodeError):
        raise ValueError("could not read the included file") from None


def macro_literals(node):
    """Find named macro calls in parsed expressions and within opaque token trees."""
    if node["kind"] not in {"MACRO_CALL", "TOKEN_TREE"}:
        return
    children = significant(node)
    for head, bang, group in zip(children, children[1:], children[2:]):
        if bang["kind"] != "BANG" or group["kind"] != "TOKEN_TREE":
            continue
        if head["kind"] == "PATH":
            name = next((t for t in reversed(list(tokens(head))) if t["kind"] == "IDENT"), None)
        else:
            name = head if head["kind"] == "IDENT" else None
        if name:
            yield name["text"], group, head["start"][1] + 1


def value_macro_binding(node):
    """An explicit rebinding can change the meaning of a source macro call."""
    kind = node["kind"]
    if kind in {"MACRO_RULES", "MACRO_DEF"}:
        names = [t for child in significant(node) if child["kind"] == "NAME" for t in tokens(child)]
    elif kind == "USE_TREE":
        children = significant(node)
        if any(child["kind"] == "STAR" for child in children):
            return False
        tree_list = next((child for child in children if child["kind"] == "USE_TREE_LIST"), None)
        if tree_list is not None:
            has_self = any(
                any(sub["kind"] == "PATH" and [t["kind"] for t in tokens(sub) if t["kind"] not in TRIVIA] == ["SELF_KW"]
                    for sub in significant(item))
                for item in significant(tree_list) if item["kind"] == "USE_TREE"
            )
            if not has_self:
                return False
            path_node = next((child for child in children if child["kind"] == "PATH"), None)
            name = next((t for t in reversed(list(tokens(path_node))) if t["kind"] == "IDENT"), None) if path_node else None
            names = [name] if name else []
        else:
            names = []
            for child in children:
                if child["kind"] in {"PATH", "RENAME"}:
                    name = next((t for t in reversed(list(tokens(child))) if t["kind"] == "IDENT"), None)
                    if name:
                        names.append(name)
    else:
        return False
    return any(t["text"].removeprefix("r#") in VALUE_MACROS for t in names)


def token_tree_macro_bindings(node):
    """Detect value-macro rebindings inside opaque macro token trees."""
    if node["kind"] != "TOKEN_TREE":
        return
    children = significant(node)
    index = 0
    while index < len(children):
        item = children[index]
        kind = item["kind"]
        if (kind == "IDENT" and item["text"].removeprefix("r#") == "macro_rules"
                and index + 2 < len(children) and children[index + 1]["kind"] == "BANG"
                and children[index + 2]["kind"] == "IDENT"
                and children[index + 2]["text"].removeprefix("r#") in VALUE_MACROS):
            yield item["start"][1] + 1
        elif (kind == "MACRO_KW" and index + 1 < len(children) and children[index + 1]["kind"] == "IDENT"
              and children[index + 1]["text"].removeprefix("r#") in VALUE_MACROS):
            yield item["start"][1] + 1
        elif kind == "USE_KW" and not (index + 1 < len(children) and children[index + 1]["kind"] == "L_ANGLE"):
            end = index + 1
            while end < len(children) and children[end]["kind"] != "SEMICOLON":
                end += 1
            flat = [t["text"].removeprefix("r#") if t["kind"] == "IDENT" else t["text"]
                    for part in children[index + 1:end] for t in tokens(part) if t["kind"] not in TRIVIA]
            if any(name in VALUE_MACROS for name in imported_names(flat)):
                yield item["start"][1] + 1
            index = end
        index += 1


def match_literal(value, forbidden):
    if isinstance(value, bytes):
        # Keep ASCII boundaries in byte data while also checking UTF-8 text.
        byte_matches = words(value.decode("latin-1"), forbidden)
        text_matches = words(value.decode("utf-8", errors="replace"), forbidden)
        matched = sorted(set(byte_matches) | set(text_matches))
    else:
        matched = words(value, forbidden)
    if matched:
        return f"forbidden service literal ({', '.join(matched)})"


def without_parentheses(node):
    while node["kind"] in {"PAREN_EXPR", "TOKEN_TREE"}:
        children = significant(node)
        if (len(children) != 3 or children[0]["kind"] != "L_PAREN"
                or children[2]["kind"] != "R_PAREN"):
            break
        node = children[1]
    return node


def after_turbofish(children, start):
    """Find the next token after a turbofish in an opaque token tree."""
    if [t["kind"] for t in children[start:start + 3]] != ["COLON", "COLON", "L_ANGLE"]:
        return start
    depth = 1
    for pos in range(start + 3, len(children)):
        token = children[pos]
        if token["kind"] == "L_ANGLE":
            depth += 1
        elif token["kind"] == "R_ANGLE":
            previous = children[pos - 1]
            if previous["kind"] == "MINUS" and previous["end"][0] == token["start"][0]:
                continue  # The greater-than in a function-pointer return arrow.
            depth -= 1
            if depth == 0:
                return pos + 1
    return len(children)


def literal_array_calls(node):
    """Recognize literal array receivers in parsed expressions and macro arguments."""
    if node["kind"] not in {"METHOD_CALL_EXPR", "TOKEN_TREE"}:
        return
    children = significant(node)
    in_macro = node["kind"] == "TOKEN_TREE"
    generic_followers = set()
    for index, receiver in enumerate(children[:-2]):
        if in_macro and receiver["kind"] == "COLON":
            end = after_turbofish(children, index)
            if end > index:
                generic_followers.add(end)
        dot, method = children[index + 1], children[index + 2]
        if dot["kind"] != "DOT" or method["kind"] not in {"NAME_REF", "IDENT"}:
            continue
        array = without_parentheses(receiver)
        if in_macro:
            # A preceding path or group can make the receiver a call or index.
            if index and (children[index - 1]["kind"] in {"IDENT", "SELF_KW", "TOKEN_TREE"}
                          or index in generic_followers):
                continue
            # A macro path ends in an identifier before !; unary ! can
            # precede a literal receiver, so the bang alone is insufficient.
            if index >= 2 and [t["kind"] for t in children[index - 2:index]] == ["IDENT", "BANG"]:
                continue
            if array["kind"] != "TOKEN_TREE" or array["children"][0]["kind"] != "L_BRACK":
                continue
            pos = after_turbofish(children, index + 3)
            if (pos >= len(children) or children[pos]["kind"] != "TOKEN_TREE"
                    or children[pos]["children"][0]["kind"] != "L_PAREN"):
                continue
        elif array["kind"] != "ARRAY_EXPR":
            continue
        if (any(t["text"].removeprefix("r#") in {"join", "concat"} for t in tokens(method))
                and any(t["kind"] in STRINGS for t in tokens(array))):
            yield receiver["start"][1] + 1


def literals(node, forbidden, path, root, in_macro=False):
    kind = node["kind"]
    line = node["start"][1] + 1
    if kind in COMMENTS:
        if not block_comment_closed(node["text"]):
            yield "invalid Rust comment (unterminated block comment)", line
        return
    if kind in {"CHAR", "BYTE"}:
        try:
            literal_value(node["text"], char=kind == "CHAR",
                          byte_char=kind == "BYTE", allow_suffix=in_macro)
        except ValueError as error:
            yield f"invalid Rust literal ({error})", line
        return
    if kind in STRINGS:
        try:
            finding = match_literal(literal_value(node["text"], allow_suffix=in_macro), forbidden)
            if finding:
                yield finding, line
        except ValueError as error:
            yield f"invalid Rust literal ({error})", line
        return
    if kind == "ATTR":
        first_name = next((t["text"] for t in tokens(node) if t["kind"] == "IDENT"), None)
        if first_name == "doc":
            # Documentation values are exempt. A malformed comment can still
            # swallow the Rust source after the attribute.
            for token in tokens(node):
                if token["kind"] in COMMENTS:
                    yield from literals(token, forbidden, path, root, in_macro)
            return

    if value_macro_binding(node):
        yield "unresolved string macro binding (requires compiler resolution)", line
    for site in token_tree_macro_bindings(node):
        yield "unresolved string macro binding (requires compiler resolution)", site
    for spelling, group, site in macro_literals(node):
        name = spelling.removeprefix("r#")
        if name in EXPANSION_REQUIRED:
            yield f"unresolved {name}! value (requires compiler expansion)", site
            continue
        if name not in VALUE_MACROS:
            continue
        try:
            if name == "concat":
                value = concat_value(group)
            elif name in FORMAT_MACROS:
                value = format_value(group)
            else:
                value = included_value(group, name, path, root)
            finding = match_literal(value, forbidden) if value is not None else None
            if finding:
                # The parser gives source spellings without resolving bindings.
                yield f"{finding} in possible {name}! value", site
        except ValueError as error:
            yield f"unresolved {name}! value ({error})", site

    for site in literal_array_calls(node):
        yield "unresolved string construction (literal array method call)", site

    for child in node.get("children", []):
        yield from literals(child, forbidden, path, root, in_macro or kind == "TOKEN_TREE")


def identifiers(node, cfg=False):
    if node["kind"] in {"ATTR", "MACRO_CALL"}:
        # Include cfg!, cfg_attr and inactive attributes even on another target.
        cfg = any(t.get("text") in {"cfg", "cfg_attr"} for t in tokens(node))
    if node["kind"] in {"IDENT", "LIFETIME_IDENT"} or (cfg and node["kind"] == "STRING"):
        yield node["text"], node["start"][1] + 1
    for child in node.get("children", []):
        yield from identifiers(child, cfg)


def tokens(node):
    if "text" in node:
        yield node
    for child in node.get("children", []):
        yield from tokens(child)


def rust_files(pkg):
    root = Path(pkg["manifest_path"]).parent
    for path in sorted(root.rglob("*.rs")):
        if "target" not in path.relative_to(root).parts and path.is_file():
            yield path


def syntax_tree(path, data):
    tree = json.loads(subprocess.check_output(["rust-analyzer", "+" + NIGHTLY, "parse", "--json"], input=data, timeout=30))
    if tree["kind"] != "SOURCE_FILE":
        raise ValueError(f"could not parse {path}")
    return tree


def extern_crate_scopes(path, data):
    """Index literal extern crate declarations by the rustdoc module header end."""
    tree = syntax_tree(path, data)
    lines = data.splitlines(keepends=True)
    offsets = [0]
    for line in lines:
        offsets.append(offsets[-1] + len(line))
    scopes = {}
    inert = {"allow", "deprecated", "deny", "doc", "expect", "feature", "forbid", "macro_use", "warn"}

    def attributes(node):
        return {next((token["text"] for token in tokens(child) if token["kind"] == "IDENT"), "")
                for child in node.get("children", []) if child["kind"] == "ATTR"}

    def name(node, kind):
        child = next((row for row in node.get("children", []) if row["kind"] == kind), {})
        return next((token["text"].removeprefix("r#") for token in tokens(child)
                     if token["kind"] in {"IDENT", "SELF_KW"}), None)

    def walk(scope, key, trusted):
        trusted = trusted and attributes(scope) <= inert | {"cfg"}
        externs = scopes.setdefault(key, {})
        for item in scope.get("children", []):
            if item["kind"] == "EXTERN_CRATE":
                original = name(item, "NAME_REF")
                rename = next((row for row in item["children"] if row["kind"] == "RENAME"), {})
                alias = name(rename, "NAME") if rename else original
                if alias and original:
                    externs.setdefault(alias, []).append((original, trusted and attributes(item) <= inert))
            if item["kind"] == "MODULE":
                header = next((row for row in item["children"] if row["kind"] == "NAME"), None)
                body = next((row for row in item["children"] if row["kind"] == "ITEM_LIST"), None)
                if header and body:
                    end, line, _ = header["end"]
                    column = len(data[offsets[line]:end].decode("utf-8")) + 1
                    walk(body, (line + 1, column), trusted and attributes(item) <= inert | {"cfg"})

    walk(tree, None, True)
    return scopes


def included_files(node):
    # Check direct Rust source reuse, including tests. Ignore strings in comments,
    # ordinary constants and data reads such as include_str!.
    if node["kind"] in {"ATTR", "MACRO_CALL"}:
        seq = [t for t in tokens(node) if t["kind"] not in {"WHITESPACE", "COMMENT"}]
        for i, t in enumerate(seq):
            if t["kind"] != "STRING" or i < 2:
                continue
            prev = [k["text"] for k in seq[max(0, i - 3):i]]
            if prev[-2:] == ["path", "="] or prev[:2] == ["include", "!"]:
                yield t["text"].split('"', 2)[1], t["start"][1] + 1
    for child in node.get("children", []):
        yield from included_files(child)


def source_links(packages):
    roots = {Path(p["manifest_path"]).parent: n for n, p in packages.items()}
    for root, src in roots.items():
        for path in rust_files(packages[src]):
            data = path.read_bytes()
            if b"../" not in data or (b"path" not in data and b"include" not in data):
                continue
            for value, line in included_files(syntax_tree(path, data)):
                file = (path.parent / value).resolve()
                dest = next((roots[p] for p in file.parents if p in roots), None)
                if dest and dest != src:
                    yield src, dest, f"source {path.relative_to(root)}:{line}"


def source_directions(packages, declarations):
    # A literal source import can bypass Cargo entirely. Require a matching
    # package edge so the existing gate also checks its direction and callers.
    pairs = {(src, dst) for src, dst, *_ in declarations}
    for src, dst, site in source_links(packages):
        side = facts(packages[src])["side"]
        target = facts(packages[dst])["side"]
        if (src, dst) not in pairs:
            yield f"F1 {src} {site}: undeclared source dependency on {dst}"
        elif (side not in NON_SERVICE and target not in NON_SERVICE and target != side) or (
                side == "shared" and target != "shared"):
            yield f"F1 {src} {site}: forbidden source dependency on {dst}"


def source(name, package):
    directory = Path(package["manifest_path"]).parent
    forbidden = facts(package)["forbidden"]
    root = directory.resolve()
    for dirpath, dirnames, _ in os.walk(directory):
        rel_dir = Path(dirpath).relative_to(directory)
        dirnames[:] = sorted(d for d in dirnames if not (rel_dir == Path(".") and d == "target"))
        for dirname in list(dirnames):
            candidate = Path(dirpath) / dirname
            if candidate.is_symlink():
                yield f"F3 {name}/{candidate.relative_to(directory)}:1: unresolved symlinked source directory"
                dirnames.remove(dirname)
    for path in rust_files(package):
        tree = syntax_tree(path, path.read_bytes())
        for ident, line in identifiers(tree):
            if words(ident, forbidden):
                yield f"F3 {name}/{path.relative_to(directory)}:{line}: forbidden identifier or cfg {ident}"
        for finding, line in literals(tree, forbidden, path, root):
            yield f"F3 {name}/{path.relative_to(directory)}:{line}: {finding}"


def default_features(packages):
    """Get actual production features separately. A workspace-wide resolve unifies both."""
    result = defaultdict(set)
    for side in sorted(policy(packages)["services"]):
        roots = [n for n, p in packages.items()
                 if facts(p)["side"] == side and facts(p)["role"] == "executable"]
        if not roots:
            raise ValueError(f"F3 no executable for {side}")
        cmd = [os.environ.get("CARGO", "cargo"), "tree", "--locked", "--prefix", "none", "--edges", "normal,build",
               "--format", "{p}|{f}", *(part for n in sorted(roots) for part in ("-p", n))]
        lines = subprocess.check_output(cmd, text=True, timeout=120).splitlines()
        if not lines:
            raise ValueError("F3 missing resolved production features")
        for line in lines:
            package, sep, feature_list = line.removesuffix(" (*)").partition("|")
            name = package.split(" ", 1)[0]
            if name in packages and facts(packages[name])["side"] == "shared":
                if not sep:
                    raise ValueError(f"F3 unrecognized cargo tree row: {line}")
                for key in filter(None, feature_list.split(",")):
                    result[name, key].add(side)
    return result


def features(packages, resolved=None):
    # Attribute feature requests to the declaring service, before Cargo unifies roots.
    # Follow forwards such as local = ["alias/extra"], defaults and local aliases.
    active = defaultdict(set)
    for p in packages.values():
        side = facts(p)["side"]
        if side in NON_SERVICE:
            continue
        for dep in p["dependencies"]:
            name = dep["name"]
            if not dep.get("path") or facts(packages[name])["side"] != "shared":
                continue
            alias = dep["rename"] or name
            stack = list(dep["features"])
            if dep["uses_default_features"]:
                stack.append("default")
            for values in p["features"].values():
                for item in values:
                    key, sep, feature = item.partition("/")
                    if sep and key.rstrip("?") == alias:
                        stack.append(feature)
            while stack:
                key = stack.pop()
                if side not in active[name, key]:
                    active[name, key].add(side)
                    stack.extend(packages[name]["features"].get(key, []))
    for name, p in sorted(packages.items()):
        c = facts(p)
        if c["side"] != "shared":
            continue
        for dep in p["dependencies"]:
            for attr in ("target", "rename"):
                value = dep.get(attr)
                if value and words(value, c["forbidden"]):
                    yield f"F3 {name}: forbidden dependency {attr} {value}"
        for key, values in sorted(p["features"].items()):
            if any(words(v, c["forbidden"]) for v in [key, *values]):
                yield f"F3 {name}: forbidden feature name or forwarding in {key} = {values}"
            if resolved is not None and len(resolved[name, key]) == 1:
                user = next(iter(resolved[name, key]))
                yield f"F3 {name}/{key}: enabled only by {user}, move it to that side"
                continue
            users = active[name, key]
            if len(users) == 1:
                yield f"F3 {name}/{key}: enabled only by {next(iter(users))}, move it to that side"
