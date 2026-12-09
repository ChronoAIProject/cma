"""Read Docker inputs and GitHub Actions variables without evaluating expressions."""

import hashlib
import re
import shlex

import yaml

from .model import BUILD_GATE, KEY, SWITCH, Read, Scan, Site, Unresolved

EXPRESSIONS = re.compile(r"\${\{(.*?)\}\}", re.DOTALL)
VARIABLE = re.compile(r"(?<![\w.])vars\b")
PROPERTY = re.compile(r"\s*\.\s*([a-zA-Z_][a-zA-Z0-9_]*)")
INDEX = re.compile(r"\s*\[\s*('(?:[^']|'')*')\s*\]")
STRING = re.compile(r"'(?:[^']|'')*'")
DOCKER_CONTINUATION = re.compile(r"\\\r?\n\s*")


def yaml_values(node, ancestry=()):
    if isinstance(node, yaml.MappingNode):
        for key, value in node.value:
            if isinstance(key, yaml.ScalarNode):
                yield from yaml_values(value, (*ancestry, key.value))
    elif isinstance(node, yaml.SequenceNode):
        for value in node.value:
            yield from yaml_values(value, ancestry)
    elif isinstance(node, yaml.ScalarNode):
        yield node, ancestry


def workflow_reads(path, source):
    try:
        document = yaml.compose(source, Loader=yaml.SafeLoader)
    except yaml.YAMLError:
        raise ValueError(f"{path}: workflow syntax could not be scanned") from None
    reads, unresolved = [], []
    for scalar, ancestry in yaml_values(document):
        symbol = ancestry[1] if ancestry[:1] == ("jobs",) else "workflow"
        site = Site(path, symbol)
        expressions = list(EXPRESSIONS.finditer(scalar.value))
        contents = [expression[1] for expression in expressions]
        if not expressions and ancestry[-1:] == ("if",):
            contents.append(scalar.value)
        for expression in contents:
            # Mask quoted literals while locating lookups, then parse a static
            # bracket literal from the original expression.
            search = STRING.sub(lambda item: " " * len(item[0]), expression)
            for match in VARIABLE.finditer(search):
                suffix = expression[match.end() :]
                prop, index = PROPERTY.match(suffix), INDEX.match(suffix)
                key = (
                    prop[1].upper()
                    if prop
                    else index[1][1:-1].upper()
                    if index
                    else None
                )
                line = scalar.start_mark.line + 1
                if key is None or not KEY.fullmatch(key):
                    digest = hashlib.sha256(expression.strip().encode()).hexdigest()
                    unresolved.append(Unresolved(site, line, digest))
                else:
                    end = match.end() + (prop or index).end()
                    compare = re.match(
                        r"\s*(?:==|!=)\s*'(true|false)'", expression[end:]
                    )
                    reads.append(
                        Read(key, site, line, "workflow", "bool" if compare else None)
                    )
    return Scan(reads, unresolved)


def docker_reads(path, source, known):
    reads = []
    lines = source.splitlines(keepends=True)
    stage = "dockerfile"
    number = 0
    while number < len(lines):
        start = number
        line = lines[number]
        number += 1
        while line.rstrip().endswith("\\") and number < len(lines):
            line += lines[number]
            number += 1
        instruction, _, rest = DOCKER_CONTINUATION.sub(" ", line.strip()).partition(" ")
        instruction = instruction.upper()
        if instruction == "FROM":
            match = re.search(r"\s+AS\s+([\w-]+)\s*$", rest, re.IGNORECASE)
            stage = match[1] if match else "dockerfile"
        elif instruction in {"ENV", "ARG"}:
            try:
                values = shlex.split(rest, comments=False)
            except ValueError:
                raise ValueError(
                    f"{path}:{start + 1}: Docker input could not be scanned"
                ) from None
            for assignment in values if values and "=" in values[0] else values[:1]:
                key, _, value = assignment.partition("=")
                if key in known or BUILD_GATE.fullmatch(key) or SWITCH.fullmatch(key):
                    default = value == "true" if value in {"true", "false"} else None
                    surface = "docker-arg" if instruction == "ARG" else "docker-env"
                    reads.append(
                        Read(
                            key,
                            Site(path, stage),
                            start + 1,
                            surface,
                            "bool" if default is not None else None,
                            default,
                        )
                    )
    return reads


def scan(root, known):
    reads, unresolved = [], []
    for directory in (".github/workflows", ".github/actions"):
        for file in sorted((root / directory).rglob("*.y*ml")):
            observed = workflow_reads(
                file.relative_to(root).as_posix(), file.read_text()
            )
            reads.extend(observed.reads)
            unresolved.extend(observed.unresolved)
    for file in sorted(
        {root / "web/Dockerfile", *(root / "api/crates").glob("*/Dockerfile")}
    ):
        if file.is_file():
            reads.extend(
                docker_reads(file.relative_to(root).as_posix(), file.read_text(), known)
            )
    return Scan(reads, unresolved)
