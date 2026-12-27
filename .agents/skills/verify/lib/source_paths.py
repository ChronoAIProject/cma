"""Recover paths composed from Rust string literals before selecting Cargo packages."""

from dataclasses import dataclass, field
from itertools import groupby
import posixpath
import re

from refusals import require
from vocabulary import literal_value


# Read the entire matching file so a line break between arguments cannot split a path.
CANDIDATES = r"/(src|tests)|concat|join|include|Path|read_dir|path[[:space:]]*(=|/[*]|//|$)|\\(x|u[{]|[[:space:]]*$)"
STD_PREFIX = r"(?:::\s*|\b)(?:std|core|alloc)\s*::\s*"
QUALIFIER = rf"(?:{STD_PREFIX}|\b)"
# Include the module root in a constructor's span. A leading borrow or
# a group then belongs to the constructor even when the path is qualified.
MODULE_PREFIX = rf"(?:{STD_PREFIX}|\b(?:(?:self|crate|super)\s*::\s*)?)"
PATH_PREFIX = rf"(?:{MODULE_PREFIX}path\s*::\s*|\b)"
PRELUDE = r"prelude\s*::\s*(?:v1|rust_(?:2015|2018|2021|2024))"
STRING_PREFIX = rf"(?:{MODULE_PREFIX}(?:string|{PRELUDE})\s*::\s*|\b)"
CONSTRUCTOR = r"(?:Path\s*::\s*new|PathBuf\s*::\s*(?:from|new))"
START = re.compile(
    rf"(?P<include>{QUALIFIER}include(?:_str|_bytes)?)\s*!\s*[(\[{{]"
    rf"|(?P<concat>{QUALIFIER}concat)\s*!\s*[(\[{{]"
    rf"|(?P<env>{QUALIFIER}env)\s*!\s*[(\[{{]"
    rf"|(?P<string>{STRING_PREFIX}String\s*::\s*from)\s*\("
    rf"|(?P<path>{PATH_PREFIX}{CONSTRUCTOR})\s*(?P<path_open>::\s*<|\()"
    r"|(?P<join>\.\s*join)\s*(?P<join_open>::\s*<|\()"
)
STRING = re.compile(r'[bc]?(?:r(?P<tag>#{0,255})".*?"(?P=tag)|"(?:[^"\\]|\\.)*")', re.S)
NESTED = re.compile(
    rf"{QUALIFIER}(?P<macro>concat|env)\s*!\s*[(\[{{]"
    rf"|{PATH_PREFIX}(?P<ctor>{CONSTRUCTOR})\s*(?P<ctor_open>::\s*<|\()"
    rf"|{STRING_PREFIX}String\s*::\s*from\s*\("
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
# Treat raw spellings of the identifiers recognized by the path parser alike.
# Keep the prefix inside string literals and on unrelated names such as r#mod.
RAW_NAME = (r"\br#(?=(?:path|cfg_attr|Path|PathBuf|String|new|from|join|push|"
            r"include|include_str|include_bytes|env|concat|std|core|alloc|string)\b)")
TRIVIA = re.compile(STRING.pattern + "|" + CHAR + rf"|{LINE_DOCS}|//[^\n]*|/\*|" + RAW_NAME, re.S)
DOC_FENCE = re.compile(r"(?m)^[ \t]*(?P<fence>`{3,}|~{3,})(?P<tags>[^\n]*)\n"
                       r"(?P<code>.*?)^[ \t]*(?P=fence)[`~]*[ \t]*$", re.S)
EXECUTABLE_DOC_TAGS = {"rust", "no_run", "should_panic", "compile_fail", "edition2015",
                       "edition2018", "edition2021", "edition2024", "standalone_crate"}
DOC_ATTRIBUTE = re.compile(
    r"#\s*(?P<inner_doc>!)?\s*\[\s*"
    r"(?:(?P<cfg_doc>cfg_attr)\s*\(\s*all\s*\(\s*\)\s*,\s*)?doc\s*=\s*"
)
DOC_ATTRIBUTE_END = re.compile(r"\s*\]")
CFG_DOC_ATTRIBUTE_END = re.compile(r"\s*,?\s*\)\s*\]")
HIDDEN_DOC_LINE = re.compile(r"(?m)^([ \t]*)#(?: |(?=[ \t]*$))")
BLOCK = re.compile(r"/\*|\*/")
EXPRESSION = re.compile(STRING.pattern + "|" + CHAR + rf"|(?P<doc>{DOC_ATTRIBUTE.pattern})"
                        + "|(?P<call>" + START.pattern + ")", re.S)
SPACE = re.compile(r"\s*")
READ_DIR_ALIAS = re.compile(r"\bread_dir\s+as\s+((?:r#)?[^\W\d]\w*)\b")
RUST_LITERAL = re.compile(STRING.pattern + "|" + CHAR, re.S)
ATTRIBUTE_TOKENS = re.compile(RUST_LITERAL.pattern + r"|[(),\[\]{}]", re.S)
CONDITIONAL_ATTRIBUTE = re.compile(r"\s*(?:r#)?(?:(?P<path>path)\s*=|cfg_attr\s*(?P<nested>\())")
DIRECTORY_TOKENS = re.compile(r"\b(?:r#)?[^\W\d]\w*|[(),\[\]{}]")
RUST_ATTRIBUTE = re.compile(r"#\s*!?\s*\[")
TYPE_TOKEN = re.compile(STRING.pattern + "|" + CHAR + r"|->|[<>()\[\]{}]", re.S)
TYPE_ARGUMENTS = re.compile(r"\s*::\s*<")
BORROWS = r"(?:&\s*(?:mut\b\s*)?)*"
BORROW_PREFIX = re.compile(BORROWS)
GROUP_PREFIX = re.compile(rf"\(\s*{BORROWS}$")
ARGUMENT_PREFIX = re.compile(r"\s*(?:(?:&\s*mut\b|[(&*])\s*)*")
EMPTY_PATH = re.compile(r"\bPathBuf\s*::\s*new\s*$")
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
SOURCE_INCLUDE = "source include"
PACKAGE_DIRECTORY = "package directory"
CARGO_MANIFEST = "Cargo manifest"
MANIFEST_INCLUDE = "manifest include"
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
        offset = BORROW_PREFIX.match(text, offset).end()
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
            elif len(parts) == 1 or (call["ctor"] and not parts and EMPTY_PATH.search(call["ctor"])):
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
        while group := GROUP_PREFIX.search(prefix):
            grouped += 1
            prefix = prefix[:group.start()].rstrip()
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
        if token.group() == "r#":
            continue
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
    """Extract Markdown from a Rust doc comment."""
    if re.match(DOC_LINE, comment):
        markdown = re.sub(rf"(?m)^[ \t]*{DOC_LINE} ?", "", comment)
    elif comment.startswith(("/*!", "/**")) and not comment.startswith("/***"):
        markdown = re.sub(r"(?m)^[ \t]*\* ?", "", comment[3:-2])
    else:
        yield False, comment
        return
    yield from markdown_blocks(markdown)


def markdown_blocks(markdown):
    """Separate Rust examples from prose and other fences."""
    markdown = markdown.replace("\r\n", "\n").removesuffix("\r")
    offset = 0
    for fence in DOC_FENCE.finditer(markdown):
        yield from _markdown_paragraphs(markdown[offset:fence.start()])
        offset = fence.end()
        tags = set(fence["tags"].replace(",", " ").split())
        effective = {tag for tag in tags if not ("compile_fail" in tags and re.fullmatch(r"E\d{4}", tag))}
        if effective <= EXECUTABLE_DOC_TAGS:
            yield True, HIDDEN_DOC_LINE.sub(r"\1", fence["code"])
    yield from _markdown_paragraphs(markdown[offset:])


def _markdown_paragraphs(markdown):
    for executable, paragraph in _indented_examples(markdown):
        yield executable, HIDDEN_DOC_LINE.sub(r"\1", paragraph) if executable else paragraph


def _literal_doc_run(text, attribute):
    """Collect adjacent literal doc attributes of the same inner or outer style."""
    style = attribute["inner_doc"]
    literals = []
    offset = attribute.end()
    while literal := STRING.match(text, attribute.end()):
        closing = CFG_DOC_ATTRIBUTE_END if attribute["cfg_doc"] else DOC_ATTRIBUTE_END
        if not (end := closing.match(text, literal.end())):
            break
        literals.append(literal.group())
        offset = end.end()
        attribute = DOC_ATTRIBUTE.match(text, SPACE.match(text, offset).end())
        if attribute is None or attribute["inner_doc"] != style:
            break
    return literals, offset


def _module_path_value(text, start, terminators):
    if literal := STRING.match(text, start):
        value, end = _string(literal.group()), literal.end()
    elif (call := NESTED.match(text, start)) and call["macro"] == "concat":
        try:
            parts, end = _arguments(text, call.end())
        except ValueError:
            return None
        value = "".join(parts)
    else:
        return None
    if text.startswith(terminators, SPACE.match(text, end).end()):
        return value


def _conditional_paths(text, start):
    """Locate path arguments in cfg_attr lists, including nested cfg_attr."""
    scopes = [(")", True)]
    next_conditional = None
    for token in ATTRIBUTE_TOKENS.finditer(text, start):
        value = token.group()
        if value in END:
            scopes.append((END[value], token.start() == next_conditional))
        elif value == scopes[-1][0]:
            scopes.pop()
            if not scopes:
                return
        elif value == "," and scopes[-1][1]:
            if attribute := CONDITIONAL_ATTRIBUTE.match(text, token.end()):
                if attribute["path"]:
                    yield SPACE.match(text, attribute.end()).end()
                next_conditional = attribute.start("nested")


def _local_module_path(path):
    return not path.startswith(("/", MANIFEST_DIR, OUT_DIR)) and ".." not in path.split("/")


def _prefix_in_source_directory(prefix):
    path = prefix.removeprefix(MANIFEST_DIR) if prefix.startswith(MANIFEST_DIR) else prefix
    return bool(SOURCE_DIRECTORIES.intersection(posixpath.normpath(path).split("/")))


def _module_paths(text, inline_base, *, borrowed=False, names_member=None):
    """Resolve #[path] on modules, including inline module directories and submodules."""
    attributes = set()
    reads = set()
    modules = set()
    scopes = [{(None, borrowed, borrowed, False)}]
    other_delimiters = []
    pending = None
    conditional = []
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
            start = token.end()
            pending = _module_path_value(text, start, "]")
            if pending is None:
                unresolved = True
            else:
                attributes.add(start)
            other_delimiters.append("]")
        elif token["cfg_attr"]:
            for start in _conditional_paths(text, token.end()):
                if (path := _module_path_value(text, start, (",", ")"))) is not None:
                    attributes.add(start)
                    conditional.append(path)
                else:
                    unresolved = True
            other_delimiters.extend(("]", ")"))
        elif name := token["module"]:
            explicit_paths = conditional if pending is None else [*conditional, pending]
            if token["delimiter"] == "{":
                # Each cfg_attr may be inactive. Carry all directory choices into
                # the body, including the default when no unconditional path exists.
                prefixes = {(_join_paths((prefix or "", path)), True, True,
                             scope_unresolved or unresolved)
                            for prefix, _, _, scope_unresolved in scopes[-1] for path in explicit_paths}
                if pending is None:
                    # Only a default top-level inline module adds the file stem.
                    # A conditional path may be inactive in any enclosing module.
                    prefixes.update((posixpath.join(inline_base if prefix is None else prefix, name),
                                     explicit, read_default or bool(conditional),
                                     scope_unresolved or unresolved)
                                    for prefix, explicit, read_default, scope_unresolved in scopes[-1])
                scopes.append(prefixes)
            else:
                if unresolved or any(scope_unresolved for _, _, _, scope_unresolved in scopes[-1]):
                    raise ValueError("Unresolved module path")
                local_conditional = any(_local_module_path(path) for path in conditional)
                for prefix, explicit, read_default, _ in scopes[-1]:
                    directory = inline_base if prefix is None else prefix
                    prefix = prefix or ""
                    # Keep the conservative read for a conditional file path
                    # within a named package or source directory. In either case
                    # traverse the candidate files to find their own dependencies.
                    conservative = (explicit and pending is None and local_conditional
                                    and (_prefix_in_source_directory(prefix)
                                         or (names_member is not None and names_member(prefix))))
                    if conservative:
                        reads.add(prefix)
                    for path in explicit_paths:
                        target = _join_paths((prefix, path))
                        modules.add((target, ""))
                        if not conservative or not _local_module_path(path):
                            reads.add(target)
                    if pending is None and (read_default or conditional):
                        defaults = ((posixpath.join(directory, name + ".rs"), name),
                                    (posixpath.join(directory, name, "mod.rs"), ""))
                        modules.update(defaults)
                        if not conservative:
                            reads.update(path for path, _ in defaults)
        elif value in {"[", "("}:
            other_delimiters.append(END[value])
        elif value == "{":
            scopes.append(scopes[-1])
        elif value == "}":
            if len(scopes) > 1:
                scopes.pop()
        if token["module"] or value in {"{", "}", ";"}:
            pending = None
            conditional.clear()
            unresolved = False
    return attributes, reads, modules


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


def _without_attributes(code, marker=""):
    """Hide attribute tokens without moving the surrounding source."""
    offset = 0
    while attribute := RUST_ATTRIBUTE.search(code, offset):
        yield code[offset:attribute.start()]
        offset = _delimited_end(code, attribute.end(), len(code), "]")
        yield marker + " " * (offset - attribute.start() - len(marker))
    yield code[offset:]


IDENTIFIER = r"(?:r#)?[^\W\d]\w*"
WORD = re.compile(IDENTIFIER)
LOCAL_TOKENS = re.compile(
    rf"(?P<module>(?<!r#)\bmod\s+{IDENTIFIER}\s*\{{)"
    rf"|(?P<use>(?<!r#)\buse\b(?!\s*<)[^;]*;)"
    rf"|(?:(?P<attributes>(?:#\s*)+)?"
    rf"(?:(?:\bpub(?:\s*\([^)]*\))?|\b(?:const|async|unsafe)|\bextern(?:\s*@)?)\s+)*"
    rf"(?<!r#)\bfn\s+(?P<function>{IDENTIFIER}))"
    rf"|(?P<macro_def>(?<!r#)\bmacro_rules\s*!\s*(?P<defined>{IDENTIFIER})\s*[(\[{{])"
    rf"|(?P<macro>\b(?!(?:as|break|else|if|in|match|move|mut|ref|return|while|yield)\b)"
    rf"(?P<called>{IDENTIFIER})\s*!\s*[(\[{{])"
    rf"|(?P<word>\b{IDENTIFIER})|::|\S"
)


# Only an unconditional, single empty-argument rule with an empty or
# unit expansion is known to introduce no names at its invocation site.
UNIT_RULE = re.compile(r"\s*\(\s*\)\s*=>\s*\{\s*(?:\(\s*\)\s*)?\}\s*;?\s*")


@dataclass
class _LocalScope:
    module: bool
    items: bool
    possible_pattern: bool = False
    functions: set = field(default_factory=set)
    uncertain: set = field(default_factory=set)
    glob: bool = False
    macro: bool = False
    macros: dict = field(default_factory=dict)


def _local_calls(code, aliases):
    """Ignore bare alias calls only when there is clear evidence of a local function."""
    if not aliases:
        return set()
    frames = [_LocalScope(module=True, items=True)]
    calls = []
    bodies = {}
    left = previous = ""
    offset = 0
    while token := LOCAL_TOKENS.search(code, offset):
        before, left, previous = left, previous, token.group()
        offset = token.end()
        frame = frames[-1]
        if token["module"]:
            frames.append(_LocalScope(module=True, items=True))
            previous = "{"
        elif token["macro_def"] or token["macro"]:
            # Tokens inside a macro invocation need not retain their lexical meaning.
            end = _delimited_end(code, offset, len(code), END[previous[-1]])
            contents = code[offset:end].rstrip()[:-1]
            if token["macro_def"]:
                name = token["defined"].removeprefix("r#")
                frame.macros[name] = left != "#" and bool(UNIT_RULE.fullmatch(contents))
            else:
                name = token["called"].removeprefix("r#")
                # An unqualified macro follows textual scope, including shadowing.
                if left == "::" or contents.strip() or not next(
                    (scope.macros[name] for scope in reversed(frames) if name in scope.macros), False
                ):
                    frame.macro = True
            offset = end
        elif token["use"]:
            frame.uncertain.update(word.removeprefix("r#") for word in WORD.findall(previous))
            frame.glob |= "*" in previous
            previous = ";"
        elif function := token["function"]:
            name = function.removeprefix("r#")
            if frame.items and name in aliases and not token["attributes"]:
                frame.functions.add(name)
            # Associate possible parameter bindings with a plain body. A signature
            # we cannot associate with its body keeps any matching name ambiguous.
            tail = SPACE.match(code, offset).end()
            if code.startswith("<", tail):
                tail = _delimited_end(code, tail + 1, len(code), ">")
            if code.startswith("(", tail):
                offset = _delimited_end(code, tail + 1, len(code), ")")
                names = aliases.intersection(word.removeprefix("r#") for word in WORD.findall(code[tail:offset]))
                if code.startswith("{", offset):
                    bodies[offset] = names if not token["attributes"] else aliases
                else:
                    frame.uncertain.update(names)
        elif previous == "{":
            # Only ordinary blocks with a clear opener supply function declarations.
            # Other braces still contain possible bindings, including impl methods.
            body = bodies.pop(token.start(), None)
            conditional = before == "if" and WORD.fullmatch(left) is not None
            items = body is not None or left in ("{", ";", "=", "else") or conditional
            frames.append(_LocalScope(
                module=False, items=items, possible_pattern=not items and not frame.module,
                uncertain=body if body is not None else set(),
            ))
        elif previous == "}" and len(frames) > 1:
            finished = frames.pop()
            if finished.possible_pattern:
                # Struct patterns use braces but introduce bindings outside them.
                frames[-1].uncertain.update(finished.uncertain)
        elif token["word"] and (name := previous.removeprefix("r#")) in aliases and left not in ("::", "."):
            types = TYPE_ARGUMENTS.match(code, offset)
            end = _delimited_end(code, types.end(), len(code), ">") if types else SPACE.match(code, offset).end()
            if code.startswith("(", end):
                calls.append((token.start(), name, tuple(frames)))
            else:
                frame.uncertain.add(name)

    local = set()
    for offset, name, chain in calls:
        for frame in reversed(chain):
            if name in frame.uncertain or frame.macro:
                break
            if name in frame.functions:
                local.add(offset)
                break
            if frame.glob or frame.module:
                break
    return local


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
    bare = "".join(_without_attributes(code))
    names = {"read_dir"}
    names.update(name.removeprefix("r#") for name in READ_DIR_ALIAS.findall(bare))
    aliases = names - {"read_dir"}
    local = _local_calls("".join(_without_attributes(code, "#")), aliases) if aliases else set()
    code = bare
    calls = set()
    arguments = set()
    scopes = []
    for token in DIRECTORY_TOKENS.finditer(code):
        value = token.group().removeprefix("r#")
        if value in names and token.start() not in local:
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
        if directory:
            return DIRECTORY_MANIFEST
        return MANIFEST_INCLUDE if include else CARGO_MANIFEST
    if directory and value.startswith("/"):
        return DIRECTORY_ABSOLUTE
    if include:
        return SOURCE_INCLUDE
    if path and value.startswith("/"):
        return SOURCE_FILE
    norm = posixpath.normpath(value)
    if directory and value:
        return DIRECTORY_PACKAGE
    if path and norm.split("/", 1)[0] in SOURCE_DIRECTORIES:
        return PACKAGE_DIRECTORY
    return None


def _path_candidate(value, *, directory):
    origin = _origin(value, directory=directory)
    if origin or posixpath.normpath(value).lstrip("/") not in SOURCE_DIRECTORIES:
        yield value, origin


def borrowed_modules(text, child_directory):
    """Look up children relative to an explicit file, a mod.rs, or a sibling file stem."""
    code = "".join(_without_comments(text, []))
    _, reads, modules = _module_paths(code, child_directory, borrowed=True)
    return reads, modules


def assembled(text, comments, *, inline_base="", modules=None, doc_attributes=None, names_member=None):
    """Recover literal paths and keep their base when the expression supplies one."""
    try:
        text = "".join(_without_comments(text, comments))
        attributes, module_reads, module_files = (
            _module_paths(text, inline_base, names_member=names_member)
            if "path" in text and RUST_ATTRIBUTE.search(text)
            else (set(), set(), set()))
    except ValueError:
        yield None, None
        return
    if modules is not None:
        modules.update(module_files)
    for target in module_reads:
        yield target, _origin(target, include=True)
    directory_arguments = _directory_arguments(text)
    offset = 0
    while start := EXPRESSION.search(text, offset):
        directory = start.start() in directory_arguments
        offset = start.end()
        if start.start() in attributes:
            if start["call"]:
                try:
                    _, offset = _arguments(text, offset)
                except ValueError:
                    pass
            continue
        if start["doc"]:
            # Keep the contents of literal doc attributes out of the Rust token scan.
            # A macro-valued attribute still has its own Rust file reads.
            literals, offset = _literal_doc_run(text, start)
            if literals and doc_attributes is not None:
                try:
                    doc_attributes.append("\n".join(map(_string, literals)))
                except ValueError:
                    yield None, None
            continue
        if not start["call"]:
            if not start.group().startswith("'"):
                try:
                    yield from _path_candidate(_string(start.group()), directory=directory)
                except ValueError:
                    yield None, None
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
                if args or (start["path"] and EMPTY_PATH.search(start["path"])):
                    value, end = _joined(text, args, end, start=start.start())
                    if value:
                        yield value, _origin(value, path=True, directory=directory)
            elif start["include"]:
                if len(args) != 1:
                    raise ValueError("expected a single include path")
                yield args[0], _origin(args[0], include=True)
            elif start["env"]:
                # An isolated variable or its diagnostic is not a file read.
                # Enclosing macros and path constructors handle their own arguments.
                if directory and len(args) in (1, 2) and args[0] == "CARGO_MANIFEST_DIR":
                    yield MANIFEST_DIR, DIRECTORY_MANIFEST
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


def rust_sources(checkout, revision, *, paths, readers, env):
    args = (revision,) if revision else ()
    proc = checkout.git("grep", "--all-match", "-IzE", "-e", CANDIDATES, "-e", "^",
                        *args, "--", *paths, env=env, check=False, text=False)
    require(proc.returncode in (0, 1), "INPUT-FORMAT", "Cannot inspect composed Rust paths")
    return _sources(proc.stdout, revision, readers)


def _sources(output, revision, readers):
    for reader, rows in groupby(grep_rows(output, revision), key=lambda row: row[0]):
        if readers is None or reader in readers:
            yield reader, "".join(line for _, line in rows)
