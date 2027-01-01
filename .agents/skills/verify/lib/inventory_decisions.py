"""Check narrow data projections in the pinned compiler's HIR, THIR and MIR."""

from collections import Counter, defaultdict
from dataclasses import dataclass
from html import unescape
import re


# IDs include the compiler's crate and item numbers. Keep the whole ID so
# a same-named trait or method in another module cannot supply body evidence.
DEFINITION = r"DefId\([^\n]+?\)"
HIR_CALL = re.compile(
    rf"^( +)hir_id: (HirId\({DEFINITION}\.\d+\)),\n"
    r"\1kind: (?:MethodCall|Call)\(\n", re.MULTILINE)
HIR_NESTED_BODY = re.compile(
    r"^( +)(?:Closure \{\n|(?:AnonConst|ConstBlock) \{\n\1    hir_id: [^\n]+,\n)"
    rf"\1    def_id: ({DEFINITION}),$", re.MULTILINE)
HIR_ASYNC_FUNCTION = re.compile(
    r"^ {12}value: Expr \{\n"
    rf" {{16}}hir_id: HirId\({DEFINITION}\.(?P<body_id>\d+)\),\n"
    r" {16}kind: Closure\(\n"
    r" {20}Closure \{\n"
    rf" {{24}}def_id: (?P<definition>{DEFINITION}),\n"
    r"(?: {24}[^\n]*\n)*?"
    r" {24}kind: Coroutine\(\n"
    r" {28}Desugared\(\n"
    r" {32}Async,\n"
    r" {32}Fn,\n"
    r" {28}\),\n"
    r" {24}\),$", re.MULTILINE)
THIR_EXPR_KIND = re.compile(r"\A            kind: (\w+)")
# Rustc builds expressions in operand order. Check standalone array
# elements and expression-valued fields, excluding types and source spans.
THIR_OPERAND = re.compile(
    r"^ +(?:(?:value|arg|fun|expr|source|lhs|rhs|scrutinee|cond|then|body|index): )?e([0-9]+),$",
    re.MULTILINE)
THIR_LINK = re.compile(r"^ +(?:block: (b[0-9]+)|([bas][0-9]+)),$", re.MULTILINE)
THIR_SCOPE = re.compile(
    rf"^                region_scope: Node\(([0-9]+)\),\n"
    rf"                hir_id: HirId\({DEFINITION}\.\1\),$", re.MULTILINE)
UNIT_VARIANT = re.compile(
    rf"^(?P<indent> +)data: Unit\(\n(?P=indent)    HirId\([^\n]+\),\n"
    rf"(?P=indent)    ({DEFINITION}),$", re.MULTILINE)
UNIT_PATTERN = re.compile(
    rf"^(?P<indent> +)PatExpr \{{\n(?P=indent)    hir_id: HirId\([^\n]+\),\n"
    rf"(?P=indent)    span: [^\n]+,\n(?P=indent)    kind: Path\(\n"
    rf"(?P=indent)        Resolved\(\n(?P=indent)            None,\n"
    rf"(?P=indent)            Path \{{\n(?P=indent)                span: [^\n]+,\n"
    rf"(?P=indent)                res: Def\(\n(?P=indent)                    Ctor\(\n"
    rf"(?P=indent)                        Variant,\n(?P=indent)                        Const,\n"
    rf"(?P=indent)                    \),\n(?P=indent)                    ({DEFINITION}),$",
    re.MULTILINE)


CALL_DEFINITION = re.compile(
    r"DefId\((?P<crate>\d+):(?P<item>\d+) ~ (?P<name>\w+)\[[0-9a-f]+\]::(?P<path>.+)\)")


def call_definition(value):
    """Retain the crate number, item index and complete compiler path."""
    match = CALL_DEFINITION.fullmatch(value)
    if match:
        return int(match["crate"]), (int(match["item"]), match["name"], match["path"])
    return None, None


def call_sites(hir):
    return tuple(call[2] for call in HIR_CALL.finditer(hir))


def nested_bodies(hir):
    return tuple(definition for _, definition in HIR_NESTED_BODY.findall(hir))


def async_function_body(hir, body_id):
    """Identify the function's own coroutine, excluding other nested bodies."""
    bodies = [match["definition"] for match in HIR_ASYNC_FUNCTION.finditer(hir)
              if match["body_id"] == body_id]
    return bodies[0] if len(bodies) == 1 else ""


def unit_variants(hir):
    data = re.findall(r"^                                data: ", hir, re.MULTILINE)
    variants = [match[2] for match in UNIT_VARIANT.finditer(hir)]
    return frozenset(variants) if len(data) == len(variants) else frozenset()


def unit_patterns(hir):
    return tuple(match[2] for match in UNIT_PATTERN.finditer(hir))


THIR_OWNER = re.compile(rf"^({DEFINITION}):$")
THIR_SCOPE_OWNER = re.compile(rf"^                hir_id: HirId\(({DEFINITION})\.\d+\),$", re.MULTILINE)
THIR_CALL_TARGET = re.compile(rf"^                ty: FnDef\(\n                    ({DEFINITION}),$", re.MULTILINE)
THIR_INTO_FUTURE = re.compile(
    r"DefId\([1-9]\d*:\d+ ~ core\[[0-9a-f]+\]::future::into_future::IntoFuture::into_future\)")
THIR_SINGLE_ARGUMENT = re.compile(
    r"^                args: \[\n                    (e\d+),\n                \],$", re.MULTILINE)
THIR_SPAN = re.compile(r"(.+:\d+:\d+: \d+:\d+) \(#\d+\)")
LOCAL_ID = re.compile(r"DefId\(0:(\d+) ~ ")
MIR_GRAPH = re.compile(r"digraph Mir_0_(0|[1-9][0-9]*) \{\n")
MIR_LABEL = re.compile(r"    label=<.+>;\n")
MIR_EDGE = re.compile(
    r'    bb([0-9]+)__0_([0-9]+) -> bb([0-9]+)__0_([0-9]+) \[label="([^"\n]*)"\];\n')
MIR_BLOCK = re.compile(
    r'    bb(?P<block>[0-9]+)__0_([0-9]+) \[shape="none", label=<<table '
    r'border="0" cellborder="1" cellspacing="0">'
    r'<tr><td bgcolor="(?:gray|lightblue)" align="center" colspan="1">(?P=block)(?: \(cleanup\))?</td></tr>'
    r'(?:<tr><td align="left" balign="left">.*</td></tr>)?'
    r'<tr><td align="left">(.+)</td></tr></table>>\];\n')
MIR_TEXT_BLOCK = re.compile(
    r"^    bb([0-9]+)(?: \(cleanup\))?: \{\n"
    r"(?:        [^\n]*\n)*?        (\S.*?)(?: -> (bb[0-9]+|\[[^\n]*\]))?;"
    r"(?: +// scope \d+ at [^\n]+)?\n(?: +// [^\n]*\n)*    }\n",
    re.MULTILINE)
MIR_SUCCESSOR = re.compile(r"(?:^|\[|, )(?:(?P<label>[^,\[\]:\n]+): )?bb([0-9]+)(?=$|, |\])")
MIR_CALL_SITE = re.compile(
    r"^        _\d+ = (?P<name>\S[^\n]*?)\([^\n]*\) -> \[[^\n]*\];"
    r" +// scope \d+ at (?P<call_span>[^\n]+)\n"
    r" +// mir::ConstOperand\n"
    r" +// \+ span: (?P<callee_span>[^\n]+)\n"
    r"(?: +// \+ user_ty: UserType\(\d+\)\n)?"
    r" +// \+ const_: Const \{ ty: [^\n]+, val: Value\((?P=name)\) \}$",
    re.MULTILINE)
LITERAL_TAG = re.compile(
    r'                    node: (?:Str\(\n                        ("(?:[^"\\]|\\.)*"),\n'
    r'|Int\(\n                        Pu128\(\n                            ([0-9]+),\n)')
PROJECT_OPERANDS = {"Scope": "value", "Borrow": "arg", "Deref": "arg", "Field": "lhs"}
PLAIN_BINDING = re.compile(
    rf"^                    kind: Binding \{{\n"
    r"                        name: [^\n]+,\n"
    r"                        mode: BindingMode\(\n"
    r"                            No,\n                            (?:Not|Mut),\n"
    r"                        \),\n"
    r"                        var: LocalVarId\(\n"
    rf"                            (HirId\({DEFINITION}\.\d+\)),\n"
    r"                        \),\n                        ty: [^\n]+,\n"
    r"                        subpattern: None,$", re.MULTILINE)
VAR_ID = re.compile(rf"^                id: LocalVarId\(\n"
                    rf"                    (HirId\({DEFINITION}\.\d+\)),\n", re.MULTILINE)
CONSTRUCTOR_INPUT = re.compile(
    r"^                    fields: \[\n"
    r"                        FieldExpr \{\n"
    r"                            name: \d+,\n"
    r"                            expr: (e\d+),\n"
    r"                        \},\n                    \],\n"
    r"                    base: None,$", re.MULTILINE)


def records(body, section, record):
    """Read one top-level flat THIR array, preserving compiler index order."""
    if f"\n    {section}: [],\n" in body:
        return ()
    array = re.search(rf"^    {section}: \[\n(.*?)^    \],$", body, re.MULTILINE | re.DOTALL)
    if array is None:
        return None
    entries = tuple(re.finditer(rf"^        {record} \{{\n(.*?)^        \}},\n",
                                array[1], re.MULTILINE | re.DOTALL))
    if sum(len(entry[0]) for entry in entries) != len(array[1]):
        return None
    return tuple(entry[1] for entry in entries)


def property_value(record, indent, name):
    field = re.search(rf"^{' ' * indent}{name}: (.+),$", record, re.MULTILINE)
    return field[1] if field else None


def location(expr, index):
    # Keep the compiler's expression order separate from source spelling.
    # A macro can place either operand in a different file.
    # A chained method's full expression starts at its receiver. The callee
    # span locates the individual call, including calls spelled in a macro.
    for level, key in ((16, "fn_span"), (12, "span")):
        span = property_value(expr, level, key) or ""
        parts = re.fullmatch(r"(.+):(\d+):(\d+): \d+:\d+ \(#\d+\)", span)
        if parts:
            return index, parts[1], int(parts[2]), int(parts[3])
    return index, "", 0, 0


@dataclass
class TypedBody:
    arms: tuple[str, ...]
    blocks: tuple[str, ...]
    expressions: tuple[str, ...]
    parameters: tuple[str, ...]
    has_statements: bool

    @classmethod
    def read(cls, body):
        if not body.startswith("Thir {\n") or not body.rstrip().endswith("\n}"):
            return None
        arms = records(body, "arms", "Arm")
        blocks = records(body, "blocks", "Block")
        expressions = records(body, "exprs", "Expr")
        parameters = records(body, "params", "Param")
        statements = records(body, "stmts", "Stmt")
        if None in (arms, blocks, parameters, statements) or not expressions:
            return None
        result = cls(arms, blocks, expressions, parameters, bool(statements))
        return result if result.complete_expressions(statements) else None

    def complete_expressions(self, statements):
        """Require the pinned compiler's flat arrays to describe one body."""
        # Every non-root expression, block, arm and statement has one
        # parent. Checking bounds alone misses unused or repeated operands.
        remaining = set(range(len(self.expressions) - 1))
        links = {f"{prefix}{i}" for prefix, items in (("b", self.blocks), ("a", self.arms), ("s", statements))
                 for i in range(len(items))}
        for index, record in enumerate((*self.expressions, *self.blocks, *self.arms, *statements)):
            if index < len(self.expressions):
                kind = THIR_EXPR_KIND.match(record)
                if not kind or (kind[1] == "Scope" and not THIR_SCOPE.search(record)):
                    return False
            for ref in THIR_OPERAND.findall(record):
                operand = int(ref)
                if operand >= index or operand not in remaining:
                    return False
                remaining.remove(operand)
            for block, item in THIR_LINK.findall(record):
                key = block or item
                if key not in links:
                    return False
                links.remove(key)
        return not remaining and not links

    def kinds(self):
        return tuple(kind[1] if (kind := THIR_EXPR_KIND.match(expr)) else ""
                     for expr in self.expressions)

    def tail(self):
        if self.has_statements or len(self.blocks) != 1:
            return None
        block = self.blocks[0]
        if (property_value(block, 12, "safety_mode") != "Safe"
                or property_value(block, 12, "targeted_by_break") != "false"):
            return None
        tail = re.search(r"^            expr: Some\(\n                (e\d+),$", block, re.MULTILINE)
        return tail[1] if tail else None

    def resolve(self, expression, kinds, wrappers):
        """Follow compiler indices through known adjustments or scopes."""
        while expression and re.fullmatch(r"e\d+", expression):
            index = int(expression[1:])
            if index >= len(kinds):
                break
            kind, record = kinds[index], self.expressions[index]
            if kind not in wrappers:
                return kind, record
            operand = property_value(record, 16, PROJECT_OPERANDS[kind])
            if not operand or not re.fullmatch(r"e\d+", operand) or int(operand[1:]) >= index:
                break
            if kind == "Deref":
                operand_type = property_value(self.expressions[int(operand[1:])], 12, "ty")
                if not operand_type or not operand_type.startswith("&"):
                    break
            expression = operand
        return None, ""

    def field_getter(self):
        kinds = self.kinds()
        if (self.arms or len(self.parameters) != 1
                or "\n            self_kind: Some(\n                RefImm," not in self.parameters[0]
                or set(kinds) - {"Scope", "Block", "Borrow", "Deref", "Field", "VarRef"}):
            return False
        kind, field = self.resolve(self.tail(), kinds, {"Scope", "Borrow", "Deref"})
        if kind != "Field":
            return False
        origin, _ = self.resolve(property_value(field, 16, "lhs"), kinds, {"Scope", "Deref", "Field"})
        return origin == "VarRef"

    def direct_data(self):
        """Recognize literals and exact forwarding by a receiverless local body."""
        kinds = self.kinds()
        kind, value = self.resolve(self.tail(), kinds, {"Scope"})
        if self.arms or set(kinds) - {"Scope", "Block", "VarRef", "Adt", "Literal"}:
            return False
        if not self.parameters:
            return kind == "Literal"
        if len(self.parameters) != 1 or property_value(self.parameters[0], 12, "self_kind") != "None":
            return False
        binding = PLAIN_BINDING.search(self.parameters[0])
        if kind == "Adt" and (field := CONSTRUCTOR_INPUT.search(value)):
            kind, value = self.resolve(field[1], kinds, {"Scope"})
        variable = VAR_ID.search(value) if kind == "VarRef" else None
        return bool(binding and variable and binding[1] == variable[1])

    def implicit_calls(self):
        for index, (kind, expr) in enumerate(zip(self.kinds(), self.expressions)):
            if kind == "Call" and property_value(expr, 16, "from_hir_call") != "true":
                yield location(expr, index)

    def call_spans(self, call):
        callee = property_value(call, 16, "fun")
        if not callee or not re.fullmatch(r"e\d+", callee) or int(callee[1:]) >= len(self.expressions):
            return None
        call_span = THIR_SPAN.fullmatch(property_value(call, 12, "span") or "")
        callee_span = THIR_SPAN.fullmatch(
            property_value(self.expressions[int(callee[1:])], 12, "span") or "")
        if call_span and callee_span:
            # The MIR dump omits the macro expansion context. Count collisions
            # after removing it on the THIR side as well.
            return call_span[1], callee_span[1]
        return None

    def awaited_sites(self, kinds):
        """Find the exact source operand that rustc feeds into an await."""
        for kind, expression in zip(kinds, self.expressions):
            if kind != "Match" or property_value(expression, 16, "match_source") != "AwaitDesugar":
                continue
            kind, conversion = self.resolve(property_value(expression, 16, "scrutinee"),
                                            kinds, {"Scope"})
            target = THIR_CALL_TARGET.search(conversion) if kind == "Call" else None
            if not target or not THIR_INTO_FUTURE.fullmatch(target[1]):
                continue
            argument = THIR_SINGLE_ARGUMENT.search(conversion)
            kind, operand = self.resolve(argument[1] if argument else None, kinds, ())
            if kind == "Scope":
                yield property_value(operand, 16, "hir_id")

    def explicit_calls(self, sites, mir_calls):
        kinds = self.kinds()
        awaited = set(self.awaited_sites(kinds))
        span_counts = Counter(self.call_spans(expr) for kind, expr in zip(kinds, self.expressions)
                              if kind == "Call") if mir_calls else Counter()
        for index, (kind, scope) in enumerate(zip(kinds, self.expressions)):
            if kind != "Scope":
                continue
            site = property_value(scope, 16, "hir_id")
            if site not in sites:
                continue
            # rustc can put a shared reborrow around a reference result
            # before it attaches the HIR call's scope.
            kind, call = self.resolve(property_value(scope, 16, "value"), kinds,
                                      {"Scope", "Borrow", "Deref"})
            if kind == "Adt":
                # Calls to tuple constructors lower to data construction.
                yield site, None, False, True, location(scope, index), "", False
                continue
            if kind != "Call" or property_value(call, 16, "from_hir_call") != "true":
                continue
            target = THIR_CALL_TARGET.search(call)
            receiver = THIR_SINGLE_ARGUMENT.search(call)
            origin, _ = self.resolve(receiver[1] if receiver else None, kinds, PROJECT_OPERANDS)
            spans = self.call_spans(call) if mir_calls else None
            # A macro can expand one expression into several calls. No
            # ordering assumption can pair them with individual MIR blocks.
            candidates = mir_calls.get(spans, ()) if spans else ()
            name = (candidates[0] if candidates and len(candidates) == span_counts[spans]
                    and len(set(candidates)) == 1 else "")
            yield (site, target[1] if target else None, origin == "VarRef", False,
                   location(call, index), name, site in awaited)

    def enum_tag(self, *, consumes_drop):
        kinds = self.kinds()
        if (len(self.parameters) != 1 or kinds.count("Match") != 1 or not self.arms
                or set(kinds) - {"Scope", "Block", "Literal", "Match", "VarRef"}):
            return False
        match, body = self.resolve(self.tail(), kinds, {"Scope"})
        if match != "Match" or property_value(body, 16, "match_source") != "Normal":
            return False
        scrutinee, value = self.resolve(property_value(body, 16, "scrutinee"), kinds, {"Scope"})
        ty = property_value(value, 12, "ty")
        if scrutinee != "VarRef" or not ty or (consumes_drop and not ty.startswith("&")):
            return False
        tags = set()
        for arm in self.arms:
            if (property_value(arm, 12, "guard") != "None"
                    or "                kind: Variant {\n" not in arm
                    or "                    subpatterns: [],\n" not in arm):
                return False
            kind, value = self.resolve(property_value(arm, 12, "body"), kinds, {"Scope"})
            tag = LITERAL_TAG.search(value) if kind == "Literal" else None
            if not tag or property_value(value, 16, "neg") != "false":
                return False
            tags.add(tag[1] or tag[2])
        return len(tags) == len(self.arms)


def typed_bodies(stream):
    identity, lines = None, []
    for line in stream:
        if header := THIR_OWNER.fullmatch(line.rstrip("\n")):
            if identity is not None:
                yield identity, TypedBody.read("".join(lines))
            identity, lines = header[1], []
        elif identity is not None:
            lines.append(line)
    if identity is not None:
        yield identity, TypedBody.read("".join(lines))


def mir_call_names(emitted, terminators):
    """Match direct calls against the graph of the same compiler pass."""
    names = defaultdict(list)
    for block, terminator in zip(emitted, terminators, strict=True):
        call = MIR_CALL_SITE.search(block[0])
        if call:
            spans = call["call_span"], call["callee_span"]
            # A call and its constant operand can agree in the text dump
            # while disagreeing with the graph. Retain the slot so a second
            # call at the same macro span cannot stand in for this one.
            names[spans].append(call["name"] if block[2] == terminator else "")
    return names


def mir_evidence(folder):
    """Read call display names and drop evidence from complete local MIR graphs."""
    seen = Counter()
    drop_free = set()
    call_names = {}
    for graph in folder.glob("*.StateTransform.after.dot"):
        # Promoted constants share the enclosing body's graph ID.
        if re.search(r"-promoted\[\d+\]\.", graph.name):
            continue
        with graph.open(encoding="utf-8") as stream:
            header = MIR_GRAPH.fullmatch(next(stream, ""))
            if not header:
                continue
            local_id = int(header[1])
            seen[local_id] += 1
            if (any(next(stream, "") != f'    {kind} [fontname="Courier, monospace"];\n'
                    for kind in ("graph", "node", "edge"))
                    or not MIR_LABEL.fullmatch(next(stream, ""))):
                continue
            blocks = 0
            terminators = []
            edges = []
            closed = False
            has_drop = False
            for line in stream:
                if line == "}\n":
                    closed = blocks > 0 and not stream.read(1)
                    break
                if edge := MIR_EDGE.fullmatch(line):
                    source, source_id, target, target_id, label = edge.groups()
                    if source_id != header[1] or target_id != header[1]:
                        break
                    if int(source) >= blocks or int(target) >= blocks:
                        break
                    edges.append((source, target, label))
                    continue
                block = MIR_BLOCK.fullmatch(line)
                if edges or not block or block[1] != str(blocks) or block[2] != header[1]:
                    break
                terminators.append(unescape(block[3]))
                has_drop |= block[3].startswith("drop(")
                blocks += 1
        if not closed:
            continue

        # The same compiler pass writes a text dump with the terminator's
        # successors. A well-formed DOT file can omit both a block and its edges.
        companion = graph.with_suffix(".mir")
        if not companion.is_file():
            continue
        body, end, _ = companion.read_text(encoding="utf-8").partition("\n}\n")
        if not end:
            continue
        emitted = list(MIR_TEXT_BLOCK.finditer(body + "\n"))
        if [block[1] for block in emitted] != [str(index) for index in range(blocks)]:
            continue
        expected = [(block[1], target, label) for block in emitted
                    for label, target in MIR_SUCCESSOR.findall(block[3] or "")]
        if edges == expected:
            call_names[local_id] = mir_call_names(emitted, terminators)
            if not has_drop and all(not block[2].startswith("drop(") for block in emitted):
                drop_free.add(local_id)
    return ({local_id for local_id in drop_free if seen[local_id] == 1},
            {local_id: names for local_id, names in call_names.items() if names and seen[local_id] == 1})


def drop_free_chain(caller, root, bodies, safe_callers):
    """Follow rustc's lexical definition paths using the HIR body's full IDs."""
    by_path = {body.partition(" ~ ")[2][:-1]: body for body in bodies}
    path = caller.partition(" ~ ")[2][:-1]
    if by_path.get(path) != caller:
        return False
    while (definition := by_path.get(path)) in safe_callers:
        if definition == root:
            return True
        path = path.rpartition("::")[0]
    return False


def diagnostic_records(functions, expected, complete, incomplete, calls, implicit):
    """Keep partial compiler input out of boundary diagnostics, including through local calls."""
    def located(position):
        _, path, line, column = position
        return bool(path) and line > 0 and column > 0

    ready = complete.copy()
    callers = defaultdict(set)
    for key, item in functions.items():
        if incomplete.intersection(expected[key]) or not all(map(located, implicit[key])):
            ready.discard(key)
        for site in item.call_sites:
            for target, _, constructor, _, position, _, _ in calls[site]:
                if constructor:
                    continue
                if not target or not located(position):
                    ready.discard(key)
                if target in functions:
                    callers[target].add(key)

    # Walk backwards so a partial helper cannot appear complete to a
    # caller that happens to precede it in the compiler output.
    pending = list(functions.keys() - ready)
    while pending:
        for caller in callers[pending.pop()]:
            if caller in ready:
                ready.remove(caller)
                pending.append(caller)
    return ready


def resolve_choices(items, stream, drop_free, mir_calls):
    """Require typed data-only evidence for calls, matches and destruction."""
    calls = defaultdict(list)
    getters = set()
    tags = set()
    data_helpers = set()
    typed = Counter()
    readable = set()
    implicit = defaultdict(list)
    incomplete = set()
    safe_callers = set()
    sites = {site for item in items.values() for site in item.call_sites}
    functions = {item.definition: item for item in items.values() if item.kind == "Fn"}
    # A unit enum can still run Rust's destructor when passed by value.
    destructors = {item.self_def for item in items.values()
                   if item.trait_def == "::core::ops::drop::Drop"}
    unresolved_drop = any(name not in items or items[name].kind not in {"Enum", "Struct"}
                          for name in destructors)
    enums = {item.variants: name for name, item in items.items() if item.variants}

    for definition, body in typed_bodies(stream):
        typed[definition] += 1
        if body is None:
            continue
        readable.add(definition)
        local = LOCAL_ID.match(definition)
        local_id = int(local[1]) if local else None
        if local_id in drop_free:
            safe_callers.add(definition)
        item = functions.get(definition)
        if inserted := list(body.implicit_calls()):
            implicit[definition].extend(inserted)
            # Nested bodies, including async bodies, keep the HIR owner in their scopes.
            if item is None:
                owners = {owner for expr in body.expressions for owner in THIR_SCOPE_OWNER.findall(expr)
                          if owner in functions}
                for owner in owners:
                    implicit[owner].extend(inserted)
        if item and not item.choice:
            if item.inherent and body.field_getter():
                getters.add(definition)
            if (item.free or item.inherent) and body.direct_data():
                data_helpers.add(definition)
            if item.matches == 1:
                enum = enums.get(frozenset(item.patterns))
                if (enum and len(item.patterns) == len(set(item.patterns)) == len(body.arms)
                        and body.enum_tag(consumes_drop=unresolved_drop or enum in destructors)):
                    tags.add(definition)
        # The source-to-typed join below checks every source site. Check
        # the other direction too, including calls to a repeated target.
        explicit = 0
        for kind, expr in zip(body.kinds(), body.expressions):
            if kind != "Call":
                continue
            origin = property_value(expr, 16, "from_hir_call")
            if origin == "true":
                explicit += 1
            elif origin != "false" or not THIR_CALL_TARGET.search(expr):
                # Implicit dispatch has no explicit source site to check.
                incomplete.add(definition)
        matched = 0
        if sites:
            for site, target, receiver_is_projection, constructor, position, name, awaited in body.explicit_calls(
                    sites, mir_calls.get(local_id, {})):
                calls[site].append((target, receiver_is_projection, constructor, definition, position, name, awaited))
                if not constructor:
                    matched += 1
        if matched != explicit:
            incomplete.add(definition)

    unique_bodies = {definition for definition in readable if typed[definition] == 1}
    safe_callers.intersection_update(unique_bodies)
    expected = {key: (key, *item.nested_bodies) for key, item in functions.items()}
    missing = {key: tuple(body for body in bodies if body not in unique_bodies)
               for key, bodies in expected.items()}
    # An intact call on one branch cannot vouch for a second branch
    # whose source and typed records no longer agree.
    complete = {key for key, item in functions.items()
                if not missing[key] and (not item.is_async or item.async_body)
                and all(len(calls[site]) == 1 and calls[site][0][3] in expected[key]
                                            for site in item.call_sites)}
    records = diagnostic_records(functions, expected, complete, incomplete, calls, implicit)
    # Resolve structural decisions before their callers, independent of source order.
    names = {fn.definition: name for name, fn in items.items() if fn.kind == "Fn"}
    decisions = {key: fn.decision or "match" for key, fn in functions.items()
                 if fn.choice or (fn.matches and key not in tags)}
    for key, item in functions.items():
        # Include the outer coroutine of an async function. Other nested
        # bodies may be uninvoked. An async callee needs its own immediate await.
        item.call_records_complete = key in records
        if key in complete:
            # Retain one slot per source call. Removing duplicates, sorting
            # targets or dropping unsupported calls can hide a redirect.
            local = []
            for index, site in enumerate(item.call_sites, 1):
                target, _, constructor, owner, _, name, awaited = calls[site][0]
                callee = functions.get(target)
                direct = owner in (key, item.async_body)
                if (not constructor and direct and target in complete
                        and callee and (callee.free or callee.inherent)
                        and (not callee.async_body or awaited)):
                    local.append(target)
                else:
                    local.append("")
                    # Keep direct typed targets for review only. A nested
                    # body, constructor or unresolved call supplies no name.
                    if direct and target and not constructor:
                        item.outside_definitions[index] = target, name, awaited
            item.callees = tuple(local)
        if key in decisions:
            item.choice = True
            item.decision = decisions[key]
            continue
        gaps = [(pos, "implicit call without projection evidence") for pos in implicit[key]]
        if item.has_body:
            for body in missing[key]:
                detail = "" if body == key else f" for {body}"
                gaps.append(((-1, "", 0, 0), "missing or ambiguous typed body" + detail))
        for site in item.call_sites:
            evidence = calls[site]
            if len(evidence) != 1 or evidence[0][3] not in expected[key]:
                gaps.append(((-1, "", 0, 0), "missing or ambiguous typed call site"))
                continue
            target, projection, constructor, caller, pos, _, _ = evidence[0]
            if constructor:
                continue
            callee = functions.get(target)
            if not target:
                reason = "unresolved call target"
            elif not callee or not (callee.free or callee.inherent):
                reason = "no concrete callee body for this dispatch"
            elif target in decisions:
                item.decision = f"{decisions[target]} in {names[target]} called {at(pos)}"
                break
            elif missing[target]:
                reason = "callee body is missing or ambiguous"
            elif target in data_helpers:
                continue
            elif target not in getters:
                reason = "callee body lacks a verified data projection"
            elif not projection:
                reason = "unverified receiver projection"
            elif not drop_free_chain(caller, key, expected[key], safe_callers):
                reason = "caller destruction has not been ruled out"
            else:
                continue
            gaps.append((pos, reason))
        if not item.decision:
            item.call_gaps = tuple(f"{reason} {at(pos)}" for pos, reason in sorted(gaps))
        item.choice = bool(item.decision or item.call_gaps)


def at(position):
    _, path, line, column = position
    return f"at {path}:{line}:{column}" if line else "at an unresolved location"
