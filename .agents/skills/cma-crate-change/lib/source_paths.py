"""Recover paths composed from Rust string literals before selecting Cargo packages."""

from itertools import groupby
import posixpath
import re

from refusals import require
from vocabulary import literal_value


# Read the entire matching file so a line break between arguments cannot split a path.
CANDIDATES = r"/(src|tests)|concat|join|include|Path|read_dir|\\(x|u[{]|[[:space:]]*$)"
QUALIFIER = r"(?:::\s*)?(?:(?:std|core|alloc)\s*::\s*(?:(?:path|string)\s*::\s*)?)?"
CONSTRUCTOR = r"(?:Path\s*::\s*new|PathBuf\s*::\s*from)(?:\s*::\s*<[^<>;()]+>)?\s*\("
START = re.compile(
    r"\b(?:(?P<include>include(?:_str|_bytes)?)|concat)\s*!\s*[(\[{]"
    rf"|(?P<path>\b{QUALIFIER}{CONSTRUCTOR})"
    r"|\.\s*join\s*\("
)
STRING = re.compile(r'[bc]?(?:r(?P<tag>#{0,255})".*?"(?P=tag)|"(?:[^"\\]|\\.)*")', re.S)
NESTED = re.compile(
    rf"{QUALIFIER}(?:(?P<macro>concat|env)\s*!\s*[(\[{{]|{CONSTRUCTOR}|String\s*::\s*from\s*\()"
    r"|\("
)
JOIN = re.compile(r"\s*\.\s*join\s*(?:::\s*<[^<>;()]+>\s*)?\(")
CONVERSION = re.compile(r"\s*\.\s*(?:to_path_buf|as_path|as_ref|to_owned|clone)\s*\(\s*\)")
BINDING = re.compile(r"\blet\s+mut\s+(\w+)\s*(?::[^;=]+)?=\s*$")
PUSH = re.compile(r"\s*;\s*(\w+)\s*\.\s*push\s*\(")
# Keep comment delimiters inside strings and character literals intact.
CHAR = r"'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[\da-fA-F_]+\}|.)|[^'\\\n])'"
TRIVIA = re.compile(STRING.pattern + "|" + CHAR + r"|//[^\n]*|/\*", re.S)
BLOCK = re.compile(r"/\*|\*/")
EXPRESSION = re.compile(STRING.pattern + "|" + CHAR + "|(?P<call>" + START.pattern + ")", re.S)
SPACE = re.compile(r"\s*")
END = {"(": ")", "[": "]", "{": "}"}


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
            parts, offset = _arguments(text, call.end(), depth + 1)
            if call["macro"] == "env":
                # The optional second argument is the diagnostic for a missing variable.
                if len(parts) in (1, 2) and parts[0] == "CARGO_MANIFEST_DIR":
                    value = ""
                elif len(parts) in (1, 2) and parts[0] == "OUT_DIR":
                    value = "\0OUT_DIR"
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
        try:
            pieces, next_end = _arguments(text, more.end(), depth + 1)
        except NestingLimit:
            raise
        except ValueError:
            break
        args.extend(pieces)
        end = next_end
    path = posixpath.join(*args)
    # Fold a parent step within a manifest-relative path before extracting
    # embedded path fragments. Leading parent steps still refer to siblings.
    if "/../" in path and not path.startswith("\0") and "://" not in path:
        # The leading slash after CARGO_MANIFEST_DIR is a separator, not
        # the filesystem root. Keep every step above the package directory.
        prefix = "/" if path.startswith("/") else ""
        path = prefix + posixpath.normpath(path.lstrip("/"))
    return path, end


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


def assembled(text, comments):
    """Unknown include targets require full selection. Dynamic runtime reads use shared_paths."""
    try:
        text = "".join(_without_comments(text, comments))
    except ValueError:
        yield None, False
        return
    offset = 0
    while start := EXPRESSION.search(text, offset):
        offset = start.end()
        if not start["call"]:
            if not start.group().startswith("'"):
                try:
                    yield _string(start.group()), False
                except ValueError:
                    yield None, False
            continue
        try:
            args, end = _arguments(text, offset)
            if start["path"] or start.group().startswith("."):
                if args:
                    value, end = _joined(text, args, end, start=start.start())
                    yield value, False
            else:
                value = "".join(args)
                yield value, bool(start["include"]) and not value.startswith("/")
            # A nested concat inside an include uses the include's directory.
            # Do not interpret it again relative to the package manifest.
            offset = end
        except NestingLimit:
            yield None, False
            return
        except ValueError:
            if start["include"]:
                yield None, False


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
