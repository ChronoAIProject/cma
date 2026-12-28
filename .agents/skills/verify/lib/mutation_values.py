"""Read fixed-value controls for specific, noncompiling FnValue candidates."""
from dataclasses import dataclass
import hashlib
import re
import stat

from evidence_json import evidence_json
from refusals import Refusal


FILENAME = "formal/mutation-values.json"
MAX_REGISTRATION_BYTES = 64 * 1024
MAX_CONTROLS = 32
MARKER = " /* ~ changed by cargo-mutants ~ */"
IDENT = r"(?:r#)?[A-Za-z_][A-Za-z_0-9]*"
PATH = rf"(?:::)?{IDENT}(?:::{IDENT})*"
KEYWORDS = frozenset("""
    abstract as async await become box break const continue do dyn else enum extern false final fn
    for gen if impl in let loop macro match mod move mut override priv pub ref return static
    struct trait true try type typeof union unsafe unsized use virtual where while yield
""".split())
DEFAULT = "Default::default()"
CONSTRUCTOR = re.compile(rf"(?P<type>{PATH})::(?P<method>new|from|from_iter)(?P<args>\(.*\))")
CONSTRUCTOR_ARGS = {
    "new": ("(())", "()", f"({DEFAULT})"),
    "from": ("(())", f"({DEFAULT})"),
    "from_iter": ("([()])", f"([{DEFAULT}])"),
}

OPTION = "::core::option::Option::"
RESULT = "::core::result::Result::"


def sha256(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


@dataclass(frozen=True)
class ValueControl:
    function: str
    file: str
    function_sha256: str
    generated: str
    test: str
    reason: str
    expression: str
    parameter_indices: tuple[int, ...] = ()

    @property
    def key(self):
        return self.function, self.file, self.generated


def registration(condition, detail):
    if not condition:
        raise Refusal("MUT-BUILD", f"{FILENAME}: {detail}")


def constructor(generated):
    match = CONSTRUCTOR.fullmatch(generated)
    if match and match["args"] in CONSTRUCTOR_ARGS[match["method"]]:
        return match["type"], match["method"]
    return None


def default_tuple(generated):
    """Recognize the pinned tool's tuple of missing defaults, preserving arity."""
    if generated.startswith("(") and generated.endswith(")"):
        parts = generated[1:-1].split(", ")
        if 2 <= len(parts) <= 16 and all(item == DEFAULT for item in parts):
            return len(parts)
    return 0


def supported(generated):
    return (generated in (DEFAULT, f"Some({DEFAULT})", f"Ok({DEFAULT})")
            or bool(default_tuple(generated)) or constructor(generated) is not None)


def value_path(text):
    return (isinstance(text, str) and re.fullmatch(PATH, text) is not None
            and not any(part in KEYWORDS for part in text.removeprefix("::").split("::")))


def string_literal(value):
    escapes = {'"': r'\"', "\\": r"\\", "\n": r"\n", "\r": r"\r", "\t": r"\t"}
    return '"' + "".join(
        escapes[char] if char in escapes else char if " " <= char <= "~" else f"\\u{{{ord(char):x}}}"
        for char in value
    ) + '"'


def expression(value, depth=0, *, parameter=None):
    """Render data only. The original Rust signature supplies the expected type."""
    registration(depth <= 8, "replacement value is nested too deeply")
    if type(value) is bool:
        return "true" if value else "false"
    if type(value) is int and -(2**63) <= value < 2**64:
        return str(value)
    if isinstance(value, str) and len(value) <= 256:
        return string_literal(value)
    registration(isinstance(value, dict) and len(value) == 1, "expected one fixed value")
    kind, data = next(iter(value.items()))

    def render(member):
        return expression(member, depth + 1, parameter=parameter)

    if kind == "parameter" and parameter is not None:
        return parameter(data)

    if kind == "none" and data is True:
        return OPTION + "None"
    if kind in ("some", "ok", "err"):
        prefix = OPTION if kind == "some" else RESULT
        return f"{prefix}{kind.capitalize()}({render(data)})"
    if kind in ("tuple", "array"):
        registration(isinstance(data, list) and len(data) <= 16, f"invalid {kind} value")
        items = ", ".join(map(render, data))
        return f"[{items}]" if kind == "array" else f"({items}{',' if len(data) == 1 else ''})"
    if kind == "string" and isinstance(data, str) and len(data) <= 256:
        return f"::std::string::String::from({string_literal(data)})"
    if kind == "variant" and value_path(data) and "::" in data:
        return f"{data} {{}}"
    if kind == "record":
        registration(isinstance(data, dict) and set(data) == {"path", "fields"}, "invalid record value")
        path, fields = data["path"], data["fields"]
        registration(value_path(path)
                     and isinstance(fields, dict) and len(fields) <= 16
                     and all(re.fullmatch(rf"{IDENT}|0|[1-9][0-9]*", name) for name in fields),
                     "invalid record path or fields")
        rendered = ", ".join(f"{name}: {render(fields[name])}" for name in sorted(fields))
        return f"{path} {{ {rendered} }}" if rendered else f"{path} {{}}"
    raise Refusal("MUT-BUILD", f"{FILENAME}: unsupported fixed-value form")


def typed_control(package, fields, value, function):
    indices = []

    def parameter(index):
        registration(function is not None and not function.expansion
                     and fields["file"] == (package.relative / "src" / function.file).as_posix()
                     and sha256(function.text.rstrip("\n")) == fields["function_sha256"],
                     "expected the inventoried function for a parameter projection")
        parameters = function.parameters
        registration(type(index) is int and 0 <= index < len(parameters), "invalid parameter position")
        name = parameters[index]
        registration(isinstance(name, str) and re.fullmatch(IDENT, name) and name != "_"
                     and name not in KEYWORDS and parameters.count(name) == 1,
                     "expected a unique plain parameter binding")
        indices.append(index)
        return name

    arity = default_tuple(fields["generated"])
    if arity:
        registration(isinstance(value, dict) and isinstance(value.get("tuple"), list)
                     and len(value["tuple"]) == arity, "replacement tuple must preserve generated arity")
    rendered = expression(value, parameter=parameter)
    return ValueControl(**fields, expression=rendered, parameter_indices=tuple(indices))


def read_controls(package, functions=None):
    path = package.directory / FILENAME
    if not package.owns((package.relative / FILENAME).as_posix()):
        return None, {}
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None, {}
    registration(path.resolve() == path and stat.S_ISREG(info.st_mode)
                 and info.st_size <= MAX_REGISTRATION_BYTES, "expected a bounded regular file")
    raw = path.read_bytes().decode("utf-8")
    data = evidence_json(raw, "MUT-BUILD", f"{FILENAME}: invalid JSON")
    registration(isinstance(data, dict) and set(data) == {"version", "replacements"}
                 and type(data["version"]) is int and data["version"] == 1
                 and isinstance(data["replacements"], list)
                 and 1 <= len(data["replacements"]) <= MAX_CONTROLS, "invalid version or row count")
    controls = {}
    expressions = set()
    for row in data["replacements"]:
        registration(isinstance(row, dict) and set(row) == {
            "function", "file", "function_sha256", "generated", "value", "test", "reason",
        }, "invalid replacement row")
        fields = {key: value for key, value in row.items() if key != "value"}
        registration(all(isinstance(field, str) and 0 < len(field) <= 512
                         and field.strip() == field and field.isprintable() for field in fields.values())
                     and re.fullmatch(r"[0-9a-f]{64}", row["function_sha256"])
                     and supported(row["generated"]), "invalid function, generated expression or provenance")
        registration(re.fullmatch(rf"{re.escape(package.name)}::[^$]+\$[^$]+", row["test"]),
                     "expected an exact nextest package, test binary and case")
        registration(package.contains(row["file"], "src") and row["file"].endswith(".rs")
                     and package.is_confined(row["file"]),
                     "invalid workspace-relative source file")
        generated = row["generated"]
        value = row["value"]
        for wrapper in ("Some", "Ok"):
            if generated == f"{wrapper}({DEFAULT})":
                registration(isinstance(value, dict) and set(value) == {wrapper.lower()},
                             f"{generated} requires a {wrapper} value")
        control = typed_control(package, fields, value, (functions or {}).get(fields["function"]))
        scope = control.function, control.file, control.expression
        registration(len(control.expression) <= 4096 and control.key not in controls and scope not in expressions,
                     "duplicate candidate, reused value within one function, or oversized expression")
        controls[control.key] = control
        expressions.add(scope)
    return raw, controls


def offsets(source, points):
    lines = source.split("\n")
    result = []
    for line, column in points:
        if not 1 <= line <= len(lines) or not 1 <= column <= len(lines[line - 1]) + 1:
            raise ValueError("source coordinates are out of bounds")
        result.append(sum(len(text) + 1 for text in lines[:line - 1]) + column - 1)
    return result


def apply_original_diff(raw, before, file):
    """Read the pinned tool's single hunk, using exact context and no path lookup."""
    lines = raw.split("\n")
    if len(lines) < 5 or lines[0] != f"--- {file}" or not lines[1].startswith("+++ "):
        raise ValueError("invalid mutation diff headers")
    hunk = re.fullmatch(r"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", lines[2])
    if not hunk or hunk[1] != hunk[3] or lines[-1] != "":
        raise ValueError("invalid mutation diff hunk")
    old, new = [], []
    for line in lines[3:-1]:
        if not line or line[0] not in " +-":
            raise ValueError("expected one complete mutation diff hunk")
        if line[0] != "+":
            old.append(line[1:] + "\n")
        if line[0] != "-":
            new.append(line[1:] + "\n")
    if not before.endswith("\n"):
        raise ValueError("expected a source file ending in a newline")
    before = [line + "\n" for line in before[:-1].split("\n")]
    start = int(hunk[1]) - 1
    if (start < 0 or len(old) != int(hunk[2] or "1") or len(new) != int(hunk[4] or "1")
            or before[start:start + len(old)] != old):
        raise ValueError("mutation diff context or length disagrees with source")
    return "".join(before[:start] + new + before[start + len(old):])
