"""Join a libtest failure to a standard assertion expansion and panic path."""

from dataclasses import dataclass
from pathlib import Path
import re

from mutation_paths import safe_path
from mutation_values import sha256
from mutations import read_output, require


# Clippy ships with the pinned workspace compiler. Its disallowed-methods
# diagnostics carry rustc's definition and invocation spans for expansions.
RUSTC_COMMIT = "31fca3adb283cc9dfd56b49cdee9a96eb9c96ffd"
CORE_MACROS = f"/rustc/{RUSTC_COMMIT}/library/core/src/macros/mod.rs"
ASSERTION_DEFINITIONS = {
    "assert": (1687, 5),
    "assert_eq": (42, 1),
    "assert_ne": (98, 1),
    "debug_assert": (286, 1),
    "debug_assert_eq": (316, 1),
    "debug_assert_ne": (346, 1),
}
ASSERTION_MESSAGES = {
    "assert": "assertion failed:",
    "assert_eq": "assertion `left == right` failed",
    "assert_ne": "assertion `left != right` failed",
}
PANICKING = "core::panicking::"
BOOLEAN_PANIC = PANICKING + "panic"
COMPARISON_PANIC = PANICKING + "assert_failed"
ASSERTION_METHODS = (BOOLEAN_PANIC, COMPARISON_PANIC)
ASSERTION_SYNTAX = re.compile(r"(?:(?:::)?(?:core|std)::)?((?:debug_)?assert(?:_eq|_ne)?)\s*!")
PANIC_LOCATION = re.compile(
    r"^[ \t]*thread '([^'\n]+)'(?: \([0-9]+\))? panicked at "
    r"([^:\n]+\.rs):([1-9][0-9]{0,8}):([1-9][0-9]{0,8}):\n",
    re.M,
)
BACKTRACE_FRAME = re.compile(r"^[ \t]*([0-9]+): ([^\n]+)$", re.M)


@dataclass(frozen=True)
class AssertionSite:
    file: str
    line: int
    column: int
    macro: str

    @property
    def location(self):
        return f"{self.file}:{self.line}:{self.column}"

    @property
    def method(self):
        return BOOLEAN_PANIC if self.macro.removeprefix("debug_") == "assert" else COMPARISON_PANIC

    def has_assertion_backtrace(self, output, binary, case):
        _, marker, stack = output.partition("\nstack backtrace:\n")
        if not marker or "\nstack backtrace:\n" in stack:
            return False
        frames = BACKTRACE_FRAME.findall(stack)
        # The first application frame must be the registered test. A panic
        # raised by an operand or its comparison has a different stack.
        expected = ["__rustc::rust_begin_unwind", PANICKING + "panic_fmt"]
        if self.method == COMPARISON_PANIC:
            expected.append(PANICKING + "assert_failed_inner")
        frame_names = [name.split("::<", 1)[0] for _, name in frames]
        expected.extend([self.method, f"{binary.replace('-', '_')}::{case}"])
        return (frame_names[:len(expected)] == expected
                and [index for index, _ in frames[:len(expected)]] == list(map(str, range(len(expected)))))


def witness_path(file, package):
    if not safe_path(file):
        return None
    if not package.contains(file, "tests") and file.startswith("tests/"):
        file = (package.relative / file).as_posix()
    return file if package.contains(file, "tests") else None


def assertion_site(output, test, package, workspace, snapshot):
    """Find the assertion-shaped location. It still needs compiler and runtime evidence."""
    case = test.split("$", 1)[1]
    panics = PANIC_LOCATION.finditer(output)
    match = next(panics, None)
    if match is None or match[1] != case or next(panics, None) is not None:
        return None
    file = witness_path(match[2], package)
    if file is None:
        return None
    path = Path(file)
    digest = snapshot.get(path)
    if digest is None:
        return None
    source = read_output(workspace / path, f"{test} assertion source")
    require(sha256(source) == digest, "MUT-SETUP", f"{test}: assertion source changed during replay")
    lines = source.split("\n")
    line, column = int(match[3]), int(match[4])
    if line > len(lines):
        return None
    macro = ASSERTION_SYNTAX.match(lines[line - 1], column - 1)
    if macro and output.startswith(ASSERTION_MESSAGES[macro[1].removeprefix("debug_")], match.end()):
        return AssertionSite(file, line, column, macro[1])
    return None


def expansion_definitions(span, site, package):
    """Verify each expansion against the pinned definitions and the outer call site."""
    macro = site.macro.removeprefix("debug_")
    names = (macro,) if macro == site.macro else (macro, site.macro)
    definitions = []
    for name in names:
        if not isinstance(span, dict) or not isinstance(expansion := span.get("expansion"), dict):
            return None
        definition = expansion.get("def_site_span")
        if (not isinstance(definition, dict) or definition.get("file_name") != CORE_MACROS
                or (definition.get("line_start"), definition.get("column_start")) != ASSERTION_DEFINITIONS[name]
                or definition.get("expansion") is not None):
            return None
        definitions.append(definition)
        span = expansion.get("span")
    if (isinstance(span, dict) and span.get("expansion") is None
            and isinstance(span.get("file_name"), str)
            and witness_path(span["file_name"], package) == site.file
            and (span.get("line_start"), span.get("column_start")) == (site.line, site.column)):
        return definitions
    return None


def target_diagnostics(messages, artifact):
    return (
        row["message"] for row in messages
        if row.get("reason") == "compiler-message" and isinstance(row.get("message"), dict)
        and all(row.get(key) == artifact[key] for key in ("package_id", "manifest_path", "target"))
    )


def has_clippy_condition(messages, artifact):
    """Detect the compiler's diagnostic for the additional Clippy cfg."""
    for message in target_diagnostics(messages, artifact):
        code = message.get("code")
        if not isinstance(code, dict) or code.get("code") != "unexpected_cfgs":
            continue
        spans = message.get("spans")
        require(isinstance(spans, list), "MUT-OUTPUT", "invalid compiler cfg diagnostic spans")
        for span in spans:
            if not isinstance(span, dict) or span.get("is_primary") is not True:
                continue
            marked = span.get("text")
            require(isinstance(marked, list), "MUT-OUTPUT", "invalid compiler cfg diagnostic text")
            for line in marked:
                require(isinstance(line, dict) and isinstance(line.get("text"), str)
                        and type(line.get("highlight_start")) is int and type(line.get("highlight_end")) is int,
                        "MUT-OUTPUT", "invalid compiler cfg diagnostic highlight")
                start, end = line["highlight_start"] - 1, line["highlight_end"] - 1
                if line["text"][start:end].strip() == "clippy":
                    return True
    return False


def assertion_origin(messages, artifact, site, package):
    """Require one diagnostic for this target and this exact expansion chain."""
    origins = []
    for message in target_diagnostics(messages, artifact):
        if message.get("level") != "warning":
            continue
        code = message.get("code")
        if (not isinstance(code, dict) or code.get("code") != "clippy::disallowed_methods"
                or message.get("message") != f"use of a disallowed method `{site.method}`"):
            continue
        spans = message.get("spans")
        if not isinstance(spans, list):
            continue
        primary = [span for span in spans if isinstance(span, dict) and span.get("is_primary") is True]
        if len(primary) == 1 and (definitions := expansion_definitions(primary[0], site, package)):
            origins.append({"method": site.method, "definitions": definitions})
    return origins[0] if len(origins) == 1 else None
