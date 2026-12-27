"""Recover paths composed from Rust string literals before selecting Cargo packages."""

from itertools import groupby
import posixpath
import re

from refusals import require
from vocabulary import literal_value


# Read the entire matching file so a line break between arguments cannot split a path.
CANDIDATES = r"/(src|tests)|concat|join|include|Path|read_dir|path[[:space:]]*(=|$)|\\(x|u[{]|[[:space:]]*$)"
QUALIFIED_STD = r"(?:::\s*|\b)(?:std|core|alloc)\s*::\s*(?:(?:path|string)\s*::\s*)?"
QUALIFIER = rf"(?:{QUALIFIED_STD}|\b)"
CONSTRUCTOR = r"(?:Path\s*::\s*new|PathBuf\s*::\s*(?:from|new))"
START = re.compile(
    rf"(?P<include>{QUALIFIER}include(?:_str|_bytes)?)\s*!\s*[(\[{{]"
    rf"|(?P<concat>{QUALIFIER}concat)\s*!\s*[(\[{{]"
    rf"|(?P<env>{QUALIFIER}env)\s*!\s*[(\[{{]"
    rf"|(?P<string>{QUALIFIER}String\s*::\s*from)\s*\("
    rf"|(?P<path>{QUALIFIER}{CONSTRUCTOR})\s*(?P<path_open>::\s*<|\()"
    r"|(?P<join>\.\s*join)\s*(?P<join_open>::\s*<|\()"
)
STRING = re.compile(r'[bc]?(?:r(?P<tag>#{0,255})".*?"(?P=tag)|"(?:[^"\\]|\\.)*")', re.S)
NESTED = re.compile(
    rf"{QUALIFIER}(?:(?P<macro>concat|env)\s*!\s*[(\[{{]"
    rf"|(?P<ctor>{CONSTRUCTOR})\s*(?P<ctor_open>::\s*<|\()"
    rf"|String\s*::\s*from\s*\()"
    r"|\("
)
JOIN = re.compile(r"\s*\.\s*join\s*(?P<open>::\s*<|\()")
CONVERSION = re.compile(r"\s*\.\s*(?:to_path_buf|as_path|as_ref|to_owned|clone)\s*\(\s*\)")
BINDING = re.compile(r"\blet\s+mut\s+(\w+)\s*(?::[^;=]+)?=\s*$")
PUSH = re.compile(r"\s*;\s*(\w+)\s*\.\s*push\s*(?P<open>::\s*<|\()")
# Keep comment delimiters inside strings and character literals intact.
CHAR = r"'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[\da-fA-F_]+\}|.)|[^'\\\n])'"
DOC_LINE = r"//(?:/(?!/)|!)"
LINE_DOCS = rf"{DOC_LINE}[^\n]*(?:\n[ \t]*{DOC_LINE}[^\n]*)*"
TRIVIA = re.compile(STRING.pattern + "|" + CHAR + rf"|{LINE_DOCS}|//[^\n]*|/\*", re.S)
DOC_FENCE = re.compile(r"(?m)^[ \t]*(?P<fence>`{3,}|~{3,})(?P<tags>[^\n]*)\n"
                       r"(?P<code>.*?)^[ \t]*(?P=fence)[`~]*[ \t]*$", re.S)
EXECUTABLE_DOC_TAGS = {"rust", "no_run", "should_panic", "compile_fail", "edition2015",
                       "edition2018", "edition2021", "edition2024", "standalone_crate"}
BLOCK = re.compile(r"/\*|\*/")
EXPRESSION = re.compile(STRING.pattern + "|" + CHAR + "|(?P<call>" + START.pattern + ")", re.S)
SPACE = re.compile(r"\s*")
READ_DIR_ALIAS = re.compile(r"\bread_dir\s+as\s+((?:r#)?[^\W\d]\w*)\b")
RUST_LITERAL = re.compile(STRING.pattern + "|" + CHAR, re.S)
ATTRIBUTE_TOKENS = re.compile(RUST_LITERAL.pattern + r"|[(),\[\]{}]", re.S)
CONDITIONAL_ATTRIBUTE = re.compile(r"\s*(?:r#)?(?:(?P<path>path)\s*=|cfg_attr\s*(?P<nested>\())")
DIRECTORY_TOKENS = re.compile(r"\b(?:r#)?[^\W\d]\w*|[(),\[\]{}]")
RUST_ATTRIBUTE = re.compile(r"#\s*!?\s*\[")
TYPE_TOKEN = re.compile(STRING.pattern + "|" + CHAR + r"|->|[<>()\[\]{}]", re.S)
TYPE_ARGUMENTS = re.compile(r"\s*::\s*<")
ARGUMENT_PREFIX = re.compile(r"\s*(?:[(&*]\s*)*")
PATH_ATTRIBUTE = r"#\s*\[\s*path\s*=\s*"
MODULE_TOKENS = re.compile(
    STRING.pattern + "|" + CHAR
    + rf"|(?P<attribute>{PATH_ATTRIBUTE})"
    + r"|(?P<cfg_attr>#\s*\[\s*cfg_attr\s*\()"
    + r"|\bmod\s+(?:r#)?(?P<module>[^\W\d]\w*)\s*(?P<delimiter>[;{])|[()\[\]{};]", re.S
)
END = {"(": ")", "[": "]", "{": "}"}
MANIFEST_DIR = "\0CARGO_MANIFEST_DIR"
OUT_DIR = "\0OUT_DIR"
SOURCE_FILE = "source file"
PACKAGE_DIRECTORY = "package directory"
CARGO_MANIFEST = "Cargo manifest"
DIRECTORY_MANIFEST = "directory manifest"
DIRECTORY_PACKAGE = "directory package"
DIRECTORY_ABSOLUTE = "absolute directory"
DIRECTORY_ORIGINS = frozenset({DIRECTORY_ABSOLUTE, DIRECTORY_PACKAGE, DIRECTORY_MANIFEST})
SOURCE_DIRECTORIES = {"src", "tests"}


def _string(token):
    value = literal_value(token)
    return value.decode("utf-8", "surrogateescape") if isinstance(value, bytes) else value


class NestingLimit(ValueError):
    """The expression exceeds the bounded path parser."""


def _arguments(text, offset, depth=0):
    """Return literal arguments and the end of a delimited list."""
    if depth > 32:
        raise NestingLimit("path expression nesting")
    end = END[text[offset - 1]]
    args = []
    while True:
        offset = SPACE.match(text, offset).end()
        if text.startswith(end, offset):
            return args, offset + 1
        if text.startswith("&", offset):
            offset = SPACE.match(text, offset + 1).end()
        if token := STRING.match(text, offset):
            value = _string(token.group())
            offset = token.end()
        elif call := NESTED.match(text, offset):
            call_start = call.end()
            if call["ctor"]:
                call_start = _call_open(text, call_start, call["ctor_open"])
                if call_start is None:
                    raise ValueError("nonliteral path argument")
            parts, offset = _arguments(text, call_start, depth + 1)
            if call["macro"] == "env":
                # The optional second argument is the diagnostic for a missing variable.
                if len(parts) in (1, 2) and parts[0] == "CARGO_MANIFEST_DIR":
                    value = MANIFEST_DIR
                elif len(parts) in (1, 2) and parts[0] == "OUT_DIR":
                    value = OUT_DIR
                else:
                    raise ValueError("environment-dependent path")
            elif call["macro"] == "concat":
                value = "".join(parts)
            elif len(parts) == 1:
                value, offset = _joined(text, parts, offset, depth + 1)
            else:
                raise ValueError("expected a single path")
        else:
            raise ValueError("nonliteral path argument")
        args.append(value)
        offset = SPACE.match(text, offset).end()
        if text.startswith(end, offset):
            return args, offset + 1
        if not text.startswith(",", offset):
            raise ValueError("missing comma")
        offset += 1


def _joined(text, args, end, depth=0, *, start=None):
    """Follow conversions and extensions, retaining the prefix at a dynamic component."""
    # A temporary may be extended by consecutive pushes before use.
    binding = None
    grouped = 0
    if start is not None:
        prefix = text[max(0, start - 256):start].rstrip()
        while prefix.endswith("("):
            grouped += 1
            prefix = prefix[:-1].rstrip()
        binding = BINDING.search(prefix)
    while True:
        if grouped and text.startswith(")", SPACE.match(text, end).end()):
            grouped -= 1
            end = SPACE.match(text, end).end() + 1
            continue
        if convert := CONVERSION.match(text, end):
            end = convert.end()
            continue
        more = JOIN.match(text, end)
        if not more and binding:
            more = PUSH.match(text, end)
            if more and more[1] != binding[1]:
                break
        if not more:
            break
        open_at = _call_open(text, more.end(), more["open"])
        if open_at is None:
            break
        try:
            pieces, next_end = _arguments(text, open_at, depth + 1)
        except NestingLimit:
            raise
        except ValueError:
            break
        args.extend(pieces)
        end = next_end
    path = _join_paths(args)
    if "/../" in path and not path.startswith("\0") and "://" not in path:
        path = posixpath.normpath(path)
    return path, end


def _join_paths(parts):
    # Joining another absolute path discards the receiver, including a Cargo directory.
    path = ""
    for part in parts:
        path = part if part.startswith((MANIFEST_DIR, OUT_DIR)) else posixpath.join(path, part)
    return path


def _without_comments(text, comments):
    offset = 0
    while token := TRIVIA.search(text, offset):
        yield text[offset:token.start()]
        offset = token.end()
        if token.group() == "/*":
            depth = 1
            for delim in BLOCK.finditer(text, offset):
                depth += 1 if delim.group() == "/*" else -1
                if not depth:
                    offset = delim.end()
                    break
            else:
                raise ValueError("unclosed block comment")
            comments.append(text[token.start():offset])
            yield " "
        elif token.group().startswith("//"):
            comments.append(token.group())
        else:
            yield token.group()
    yield text[offset:]


def _indented_examples(markdown):
    """Group indented Rust examples that start after a paragraph break."""
    lines = markdown.splitlines(keepends=True)
    start = 0
    example = False
    for index, line in enumerate(lines):
        if not line.strip():
            continue
        indent = line.startswith(("    ", "\t"))
        if not example and indent and (not index or not lines[index - 1].strip()):
            yield False, "".join(lines[start:index])
            start = index
            example = True
        elif example and not indent:
            yield True, "".join(lines[start:index])
            start = index
            example = False
    yield example, "".join(lines[start:])


def documentation_blocks(comment):
    """Separate Rust examples from prose and other fences."""
    if re.match(DOC_LINE, comment):
        markdown = re.sub(rf"(?m)^[ \t]*{DOC_LINE} ?", "", comment)
    elif comment.startswith(("/*!", "/**")) and not comment.startswith("/***"):
        markdown = re.sub(r"(?m)^[ \t]*\* ?", "", comment[3:-2])
    else:
        yield False, comment
        return
    markdown = markdown.replace("\r\n", "\n").removesuffix("\r")
    offset = 0
    for fence in DOC_FENCE.finditer(markdown):
        yield from _indented_examples(markdown[offset:fence.start()])
        offset = fence.end()
        tags = set(fence["tags"].replace(",", " ").split())
        effective = {tag for tag in tags if not ("compile_fail" in tags and re.fullmatch(r"E\d{4}", tag))}
        if effective <= EXECUTABLE_DOC_TAGS:
            yield True, re.sub(r"(?m)^([ \t]*)# ", r"\1", fence["code"])
    yield from _indented_examples(markdown[offset:])


def _module_prefix(scopes, inline_base):
    enclosing = [entry for entry in scopes if entry is not None]
    if not enclosing:
        return "", False
    dirs = [directory for directory, _ in enclosing]
    has_explicit = any(explicit for _, explicit in enclosing)
    # A top-level inline module with #[path] starts at the file's directory.
    prefix = posixpath.join(*dirs) if enclosing[0][1] else posixpath.join(inline_base, *dirs)
    return prefix, has_explicit


def _conditional_path(text, start):
    """Recognize path attributes in cfg_attr lists, including nested cfg_attr."""
    scopes = [(")", True)]
    next_conditional = None
    for token in ATTRIBUTE_TOKENS.finditer(text, start):
        value = token.group()
        if value in END:
            scopes.append((END[value], token.start() == next_conditional))
        elif value == scopes[-1][0]:
            scopes.pop()
            if not scopes:
                return False
        elif value == "," and scopes[-1][1]:
            if attribute := CONDITIONAL_ATTRIBUTE.match(text, token.end()):
                if attribute["path"]:
                    return True
                next_conditional = attribute.start("nested")
    return False


def _module_paths(text, inline_base):
    """Resolve #[path] on modules, including inline module directories and submodules."""
    paths = {}
    implicit = []
    scopes = []
    other_delimiters = []
    pending = None
    unresolved = False
    for token in MODULE_TOKENS.finditer(text):
        value = token.group()
        if other_delimiters:
            if value == other_delimiters[-1]:
                other_delimiters.pop()
            elif value in END:
                other_delimiters.append(END[value])
            continue
        if token["attribute"]:
            literal = STRING.match(text, token.end())
            if literal and text.startswith("]", SPACE.match(text, literal.end()).end()):
                paths[literal.start()] = None
                pending = literal.start(), _string(literal.group())
            elif (call := NESTED.match(text, token.end())) and call["macro"] == "concat":
                try:
                    parts, end = _arguments(text, call.end())
                except ValueError:
                    unresolved = True
                else:
                    if text.startswith("]", SPACE.match(text, end).end()):
                        paths[call.start()] = None
                        pending = call.start(), "".join(parts)
                    else:
                        unresolved = True
            else:
                unresolved = True
            other_delimiters.append("]")
        elif token["cfg_attr"]:
            if _conditional_path(text, token.end()):
                unresolved = True
            other_delimiters.extend(("]", ")"))
        elif name := token["module"]:
            if token["delimiter"] == "{":
                scopes.append((name, False) if pending is None else (pending[1], True))
            elif pending is not None:
                raw = pending[1]
                target = raw if raw.startswith(MANIFEST_DIR) else posixpath.join(_module_prefix(scopes, inline_base)[0], raw)
                paths[pending[0]] = (target, _origin(target, include=True))
            else:
                prefix, has_explicit = _module_prefix(scopes, inline_base)
                if has_explicit:
                    if unresolved:
                        implicit.append((prefix, _origin(prefix, include=True)))
                    else:
                        for candidate in (posixpath.join(prefix, name + ".rs"),
                                          posixpath.join(prefix, name, "mod.rs")):
                            implicit.append((candidate, _origin(candidate, include=True)))
            pending = None
            unresolved = False
        elif value in {"[", "("}:
            other_delimiters.append(END[value])
        elif value == "{":
            scopes.append(None)
            pending = None
            unresolved = False
        elif value == "}":
            if scopes:
                scopes.pop()
            pending = None
            unresolved = False
        elif value == ";":
            pending = None
            unresolved = False
    return paths, implicit


def _delimited_end(text, start, limit, close):
    """Find the end of a balanced attribute or generic type list."""
    closes = [close]
    for token in TYPE_TOKEN.finditer(text, start, limit):
        value = token.group()
        if value == closes[-1]:
            closes.pop()
            if not closes:
                return SPACE.match(text, token.end()).end()
        elif value in END:
            closes.append(END[value])
        elif value == "<" and closes[-1] == ">":
            closes.append(">")
    return limit


def _call_open(text, offset, opener):
    if opener == "(":
        return offset
    end = _delimited_end(text, offset, len(text), ">")
    if end < len(text) and text[end] == "(":
        return end + 1
    return None


def _without_attributes(code):
    """Hide attribute tokens without moving the surrounding source."""
    offset = 0
    while attribute := RUST_ATTRIBUTE.search(code, offset):
        yield code[offset:attribute.start()]
        offset = _delimited_end(code, attribute.end(), len(code), "]")
        yield " " * (offset - attribute.start())
    yield code[offset:]


def _directory_arguments(text):
    """Find path argument offsets for directory reads, including renamed imports."""
    if "read_dir" not in text:
        return set()
    start = 1 if text.startswith("\ufeff") else 0
    if text.startswith("#!", start) and not RUST_ATTRIBUTE.match(text, start):
        # A shebang can contain attribute-like text. Keep later offsets intact.
        newline = text.find("\n")
        if newline == -1:
            return set()
        text = " " * newline + text[newline:]
    # Literals and attributes can contain apparent calls or imports in documentation.
    code = RUST_LITERAL.sub(lambda match: "@" + " " * (len(match.group()) - 1), text)
    code = "".join(_without_attributes(code))
    names = {"read_dir"}
    names.update(name.removeprefix("r#") for name in READ_DIR_ALIAS.findall(code))
    calls = set()
    arguments = set()
    scopes = []
    for token in DIRECTORY_TOKENS.finditer(code):
        value = token.group().removeprefix("r#")
        if value in names:
            start = token.end()
            types = TYPE_ARGUMENTS.match(code, start)
            offset = (_delimited_end(code, types.end(), len(code), ">") if types
                      else SPACE.match(code, start).end())
            if code.startswith("(", offset):
                calls.add(offset)
        elif value in END:
            scopes.append((END[value], token.start() in calls))
        elif scopes and value == scopes[-1][0]:
            scopes.pop()
        # A wrapper can take a label or another argument before the path.
        if value in {"(", ","} and scopes and scopes[-1][1]:
            arguments.add(ARGUMENT_PREFIX.match(code, token.end()).end())
    return arguments


def _origin(value, *, include=False, path=False, directory=False):
    if value.startswith(MANIFEST_DIR):
        return DIRECTORY_MANIFEST if directory else CARGO_MANIFEST
    if directory and value.startswith("/"):
        return DIRECTORY_ABSOLUTE
    if include or (path and value.startswith("/")):
        return SOURCE_FILE
    norm = posixpath.normpath(value)
    if (path or directory) and norm.split("/", 1)[0] in SOURCE_DIRECTORIES:
        return PACKAGE_DIRECTORY
    if directory and value and norm == ".":
        return DIRECTORY_PACKAGE
    return None


def _path_candidate(value, *, directory):
    origin = _origin(value, directory=directory)
    if origin or posixpath.normpath(value).lstrip("/") not in SOURCE_DIRECTORIES:
        yield value, origin


def assembled(text, comments, *, inline_base=""):
    """Recover literal paths and keep their base when the expression supplies one."""
    try:
        text = "".join(_without_comments(text, comments))
        attributes, implicit = (
            _module_paths(text, inline_base) if re.search(PATH_ATTRIBUTE, text) else ({}, [])
        )
    except ValueError:
        yield None, None
        return
    yield from implicit
    directory_arguments = _directory_arguments(text)
    offset = 0
    while start := EXPRESSION.search(text, offset):
        directory = start.start() in directory_arguments
        offset = start.end()
        if not start["call"]:
            if start.start() in attributes:
                if (entry := attributes[start.start()]) is not None:
                    yield entry
            elif not start.group().startswith("'"):
                try:
                    yield from _path_candidate(_string(start.group()), directory=directory)
                except ValueError:
                    yield None, None
            continue
        if start.start() in attributes:
            try:
                _, offset = _arguments(text, offset)
            except ValueError:
                pass
            if (entry := attributes[start.start()]) is not None:
                yield entry
            continue
        try:
            call_open = offset
            if start["path"]:
                call_open = _call_open(text, offset, start["path_open"])
            elif start["join"]:
                call_open = _call_open(text, offset, start["join_open"])
            if call_open is None:
                continue
            args, end = _arguments(text, call_open)
            if start["path"] or start["join"]:
                if args or (start["path"] and start["path"].rstrip().endswith("new")):
                    value, end = _joined(text, args, end, start=start.start())
                    if value:
                        yield value, _origin(value, path=True, directory=directory)
            elif start["include"]:
                if len(args) != 1:
                    raise ValueError("expected a single include path")
                yield args[0], _origin(args[0], include=True)
            elif start["env"]:
                if len(args) in (1, 2) and args[0] == "CARGO_MANIFEST_DIR":
                    yield MANIFEST_DIR, _origin(MANIFEST_DIR, directory=directory)
                elif len(args) in (1, 2) and args[0] == "OUT_DIR":
                    yield OUT_DIR, None
                else:
                    raise ValueError("environment-dependent path")
            elif start["string"]:
                if len(args) == 1:
                    yield from _path_candidate(args[0], directory=directory)
            else:
                yield from _path_candidate("".join(args), directory=directory)
            # A nested concat inside an include uses the include's directory.
            # Do not interpret it again relative to the package manifest.
            offset = end
        except NestingLimit:
            yield None, None
            return
        except ValueError:
            if start["include"]:
                yield None, None


def grep_rows(output, revision):
    """Git grep -z separates the filename with NUL. Only the source line ends at LF."""
    offset = 0
    prefix = f"{revision}:" if revision else ""
    while offset < len(output):
        split = output.find(b"\0", offset)
        end = output.find(b"\n", split + 1)
        require(split > offset and end > split, "INPUT-FORMAT", "Incomplete Git grep record")
        path = output[offset:split].decode("utf-8", "surrogateescape")
        require(path.startswith(prefix) and len(path) > len(prefix),
                "INPUT-FORMAT", "Unexpected Git grep path")
        yield path[len(prefix):], output[split + 1:end + 1].decode("utf-8", "surrogateescape")
        offset = end + 1


def rust_sources(checkout, revision, *, readers, env):
    args = (revision,) if revision else ()
    proc = checkout.git("grep", "--all-match", "-IzE", "-e", CANDIDATES, "-e", "^",
                        *args, "--", "api/crates/**/*.rs", env=env, check=False, text=False)
    require(proc.returncode in (0, 1), "INPUT-FORMAT", "Cannot inspect composed Rust paths")
    return _sources(proc.stdout, revision, readers)


def _sources(output, revision, readers):
    for reader, rows in groupby(grep_rows(output, revision), key=lambda row: row[0]):
        if readers is None or reader in readers:
            yield reader, "".join(line for _, line in rows)
