"""Join the pinned compilers' expanded items, docs and verification conditions."""
from collections import Counter
from dataclasses import dataclass, field
from functools import cache, lru_cache
from itertools import accumulate
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from audit import TRIVIA, balanced_end, require
from refusals import Refusal
from inventory_decisions import (
    async_function_body, call_definition, call_sites, mir_evidence, nested_bodies, resolve_choices, unit_patterns, unit_variants,
)
from tool_pins import RUST, RUSTDOC_JSON
from vocabulary import syntax_tree, tokens


@dataclass
class Function:
    file: str
    start: int
    end: int
    body: int
    text: str
    docs: str = ""
    statement: str = ""
    predicate: str = ""
    line: int = 0
    choice: bool = False
    expansion: str = ""
    proof_name: str = ""
    path: str = ""
    target: object = None
    nested: dict = field(default_factory=dict)
    receiver: str = ""
    parameters: tuple[str, ...] = ()
    decision: str = ""
    call_gaps: tuple[str, ...] = ()
    definition: str = ""
    callees: tuple[str, ...] = ()
    outside_calls: dict[int, str] = field(default_factory=dict)
    library_definition: tuple[int, str, str] | None = None
    library_calls: dict[int, tuple[tuple[int, str, str], bool]] = field(default_factory=dict)
    is_async: bool = False
    unresolved_impl: bool = False
    call_records_complete: bool = False
    statement_span: tuple[int, int] | None = None
    can_omit_statement: bool = False
    body_column: int = 0
    omission_preferred: bool = False


@dataclass
class Inventory:
    functions: dict = field(default_factory=dict)
    derived: set = field(default_factory=set)
    specs: dict = field(default_factory=dict)
    derived_targets: dict = field(default_factory=dict)


def rustdoc(data):
    """Use impl ownership, not a method's spelling or the type's defining module."""
    require(data["format_version"] == RUSTDOC_JSON and data["includes_private"], "INV-COMPILER", "unexpected rustdoc format")
    items = data["index"]
    local = [i for i in items.values() if i["crate_id"] == 0 and i["span"]]

    def path(key):
        return data["paths"][str(key)]["path"][1:]

    declared, derived_sites = {}, {}
    methods = {}

    def identity(item):
        definition = item["path"]
        return "::".join(definition[1:]) if item["crate_id"] == 0 else "::" + "::".join(definition)

    external_names = Counter(crate["name"] for crate in data["external_crates"].values())
    for item in local:
        fn = item["inner"].get("function")
        if fn and fn["has_body"] and str(item["id"]) in data["paths"]:
            declared["::".join(path(item["id"]))] = item
        trait = item["inner"].get("trait")
        if trait:
            for key in trait["items"]:
                method = items[str(key)]
                fn = method["inner"].get("function")
                if fn and fn["has_body"]:
                    name = "::".join([*path(item["id"]), method["name"]])
                    declared[name] = method
        impl = item["inner"].get("impl")
        if not impl or impl["is_synthetic"] or impl["blanket_impl"] is not None:
            continue
        for key in impl["items"]:
            method = items[str(key)]
            if "function" not in method["inner"]:
                continue
            type_info = impl["for"].get("resolved_path")
            trait = impl["trait"]
            if "automatically_derived" in item["attrs"]:
                owner_path = data["paths"].get(str(type_info["id"])) if type_info else None
                trait_path = data["paths"].get(str(trait["id"])) if trait else None
                require(owner_path and owner_path["crate_id"] == 0 and trait_path
                        and (trait_path["crate_id"] == 0 or external_names[trait_path["path"][0]] == 1),
                        "INV-COMPILER", "unresolved derived impl identity for " + method["name"])
                key = (identity(owner_path), identity(trait_path), method["name"])
                derived_sites.setdefault(key, []).append((method["id"], item["span"]))
                continue
            owner = path(type_info["id"]) if type_info else []
            # Keep Rustdoc's use-site span and trait type for disambiguating HIR
            # items. The HIR supplies the module owning the impl.
            begin = method["span"]["begin"]
            key = (owner[-1] if owner else "", method["name"])
            entry = (method, (method["span"]["filename"], *begin), trait, impl["for"])
            methods.setdefault(key, []).append(entry)
    return declared, methods, derived_sites


# rustdoc omits block-local functions and reports the invocation for a macro.
# Read rustc's item and body spans, including the definition inside the macro.
OWNER = re.compile(r"^(DefId\(0:\d+ ~ \w+\[\w+\]::(.+?)\)) => OwnerNodes \{$")
SPAN = re.compile(r"^span: (.+?):(\d+):(\d+): (\d+):(\d+) \(#(\d+)\),$")
DEF = re.compile(r"^DefId\((\d+):\d+ ~ (\w+)\[(\w+)\](?:::(.+?))?\),$")
IMPL_METHOD = re.compile(r"(?:.+::)?\{impl#\d+\}::((?:r#)?\w+)")
DERIVE_EXPANSION = re.compile(r"^(crate\d+::\{\{expn\d+\}\}): .* kind: Macro\(Derive, ", re.MULTILINE)
SYNTAX_CONTEXT = re.compile(r"^#(\d+): parent: #\d+, outer_mark: \((crate\d+::\{\{expn\d+\}\}), \w+\)$",
                            re.MULTILINE)
CHOICE = re.compile(r"^( +)(?:kind: (If|Loop)\(|node: (Lt|Gt|Ge|Le|Eq|Ne|And|Or),)$", re.MULTILINE)
MATCH = re.compile(r"^( +)kind: Match\($", re.MULTILINE)


@dataclass(frozen=True)
class HirSpan:
    file: str
    start: int
    column: int
    end: int
    end_column: int
    context: int

    @property
    def site(self):
        return self.file, self.start, self.column

    def text(self, lines):
        require(0 < self.start <= self.end <= len(lines), "INV-COMPILER",
                f"invalid compiler type span {self.file}:{self.start}")
        parts = lines[self.start-1:self.end]
        parts[-1] = parts[-1][:self.end_column-1]
        parts[0] = parts[0][self.column-1:]
        return "\n".join(parts)

    @classmethod
    def parse(cls, line):
        span = SPAN.match(line.lstrip())
        return cls(span[1], *map(int, span.groups()[1:])) if span else None


@dataclass
class HirItem:
    definition: str
    kind: str = ""
    spans: list[HirSpan | None] = field(default_factory=list)
    has_body: bool = False
    nested_bodies: tuple[str, ...] = ()
    is_async: bool = False
    async_body: str = ""
    choice: bool = False
    declaration: bool = False
    free: bool = False
    inherent: bool = False
    matches: int = 0
    call_sites: tuple[str, ...] = ()
    decision: str = ""
    call_gaps: tuple[str, ...] = ()
    callees: tuple[str, ...] = ()
    outside_definitions: dict[int, tuple[str, str, bool]] = field(default_factory=dict)
    patterns: tuple[str, ...] = ()
    variants: frozenset[str] = frozenset()
    self_type: HirSpan | None = None
    trait_type: HirSpan | None = None
    self_def: str = ""
    trait_def: str = ""
    call_records_complete: bool = False
    parameters: tuple[str, ...] = ()

    @property
    def span(self):
        return self.spans[0] if self.spans else None


# Rustdoc provides labels for both bindings and patterns that resolve to
# constants. HIR distinguishes them and preserves the spelling of raw names.
BODY_ID = re.compile(r"^ +hir_id: HirId\([^\n]+\.([0-9]+)\),$")
PLAIN_PARAMETER = re.compile(
    r"^ {24}kind: Binding\(\n"
    r" {28}BindingMode\(\n {32}No,\n {32}(?:Not|Mut),\n {28}\),\n"
    r" {28}HirId\([^\n]+\),\n {28}(\S+)#0,\n {28}None,\n {24}\),$",
    re.MULTILINE,
)


def parameter_bindings(lines, node_lines):
    header = next(lines, "")
    node_lines.append(header)
    if header != "            params: [\n":
        return ()
    bindings = []
    parameter = []
    for line in lines:
        node_lines.append(line)
        if line == "            ],\n":
            return tuple(bindings)
        if line == "                Param {\n":
            parameter = []
        elif line == "                },\n":
            binding = PLAIN_PARAMETER.search("".join(parameter))
            bindings.append(binding[1] if binding else "")
        else:
            parameter.append(line)
    return ()


@cache
def hir_kind_close(indent):
    return re.compile(rf"^ {{{indent}}}\),$", re.MULTILINE)


def is_await_match(node, match):
    indent = match[1]
    close = hir_kind_close(len(indent)).search(node, match.end())
    tag = f"{indent}    AwaitDesugar,\n"
    return close is not None and node.endswith(tag, match.end(), close.start())


def is_await_poll_loop(node, loop):
    # The pinned compiler prints the poll loop as Loop. Its role comes from
    # being the direct arm body of the enclosing AwaitDesugar match.
    indent = loop[1]
    if len(indent) < 16:
        return False
    close = hir_kind_close(len(indent)).search(node, loop.end())
    if close is None:
        return False
    span, *tail = node[close.end() + 1:].split("\n", 6)
    return span.startswith(f"{indent}span: ") and tail[:5] == [
        f"{indent[:-4]}}},",
        f"{indent[:-8]}}},",
        f"{indent[:-12]}],",
        f"{indent[:-12]}AwaitDesugar,",
        f"{indent[:-16]}),",
    ]


def hir_items(stream):
    items = {}
    item = None
    body_id = None
    lines = iter(stream)
    node_lines = []

    def finish():
        if item and node_lines:
            node = "".join(node_lines)
            if item.kind == "Fn":
                item.nested_bodies = nested_bodies(node)
                item.async_body = async_function_body(node, body_id)
                choices = (found for found in CHOICE.finditer(node)
                           if found[2] != "Loop" or not is_await_poll_loop(node, found))
                if found := next(choices, None):
                    item.choice = True
                    construct = found[2] or found[3]
                    item.decision = {"If": "if branch", "Loop": "loop", "And": "short-circuit and",
                                     "Or": "short-circuit or"}.get(construct, "comparison")
                item.call_sites = call_sites(node)
                if not item.choice:
                    item.matches = sum(not is_await_match(node, match) for match in MATCH.finditer(node))
                    if item.matches == 1:
                        item.patterns = unit_patterns(node)
            elif item.kind == "Enum":
                item.variants = unit_variants(node)

    for line in lines:
        if line.startswith("DefId("):
            finish()
            match = OWNER.match(line)
            item = None
            node_lines = []
            body_id = None
            reference = ""
            if match:
                require(match[2] not in items, "INV-COMPILER", "duplicate HIR owner " + match[2])
                item = items[match[2]] = HirItem(match[1])
        elif not item:
            continue
        elif line.startswith("        node: ForeignItem("):
            item.declaration = True
        elif line == "        node: Item(\n":
            item.free = True
        elif not item.kind and line.startswith("                kind: "):
            item.kind = re.match(r"\w+", line[len("                kind: "):])[0]
        elif line.startswith("                span: "):
            item.spans.append(HirSpan.parse(line))
        elif item.kind == "Fn":
            node_lines.append(line)
            if line == "                impl_kind: Inherent {\n":
                item.inherent = True
            if line.lstrip() == "asyncness: Async(\n":
                item.is_async = True
            if line.startswith(("                    BodyId {", "                    body: BodyId {",
                                "                    Provided(")):
                item.has_body = True
            if body_id is None and line in (
                "                    body: BodyId {\n",
                "                    BodyId {\n",
                "                        BodyId {\n",
            ):
                body = BODY_ID.fullmatch(next(lines, "").rstrip("\n"))
                body_id = body[1] if body else ""
            if body_id and line == f"        {body_id}: Body {{\n":
                item.parameters = parameter_bindings(lines, node_lines)
            elif line.startswith(("                    Required(", "                    has_body: false,")):
                item.declaration = True
        elif item.kind == "Enum":
            node_lines.append(line)
        elif item.kind == "Impl":
            if line.startswith("                        self_ty: Ty {"):
                reference = "self"
            elif line.startswith("                                trait_ref: TraitRef {"):
                reference = "trait"
            elif line.startswith(("                        },", "                        ),")):
                reference = ""
            if reference:
                indent = 28 if reference == "self" else 40
                if line.startswith(" " * indent + "span: "):
                    setattr(item, reference + "_type", HirSpan.parse(line))
                if line.startswith(" " * 44 + "DefId(") and (match := DEF.match(line.lstrip())):
                    name = match[4] or ""
                    if match[1] != "0":
                        name = "::" + "::".join(filter(None, (match[2], name)))
                    setattr(item, reference + "_def", name)
    finish()
    return items


def ancestors(name):
    while "::" in name:
        name = name.rsplit("::", 1)[0]
        yield name


def impl_type(spelling, resolved):
    """Keep type arguments from the compiler's type span."""
    if re.fullmatch(r"[\w\s:'<>,&\[\]()]+", spelling):
        spelling = re.sub(r"\s*([:<>,&\[\]()])\s*", r"\1", " ".join(spelling.split()))
    else:
        spelling = spelling.replace("\n", r"\n").replace("\t", r"\t")
    prefix, separator, arguments = spelling.partition("<")
    if resolved and re.fullmatch(r"(?:::)?(?:[\w#]+::)*[\w#]+", prefix.removesuffix("::")):
        return resolved + separator + arguments
    return spelling


def derive_contexts(expansion):
    """Read rustc's hygiene report, which distinguishes derives from other macros."""
    _, marker, report = expansion.rpartition("\n/*\nExpansions:\n")
    expansions, separator, contexts = report.partition("\nSyntaxContexts:\n")
    require(marker and separator and contexts.rstrip().endswith("*/"),
            "INV-COMPILER", "missing compiler hygiene report")
    derives = set(DERIVE_EXPANSION.findall(expansions))
    return {int(context) for context, origin in SYNTAX_CONTEXT.findall(contexts) if origin in derives}


def external_method_name(crate, method, resolved):
    # The typed name omits Rust's raw identifier prefix. Keep the
    # MIR spelling and any generic arguments in the review.
    prefix = re.escape(crate)
    member = re.escape(method.removeprefix("r#"))
    suffix = rf"::(?:r#)?{member}(?:::<[^{{}}]*>)?"
    # Moving an impl across modules changes its printed namespace.
    # Only unwrap a qualified owner belonging to this same crate.
    path_part = r"(?:::(?:r#)?\w+)"
    explicit = (rf"{prefix}{path_part}*::<impl (?P<owner>{prefix}{path_part}+)"
                rf"(?P<args><[^{{}}]+>)?>(?P<tail>{suffix})")
    if owner := re.fullmatch(explicit, resolved):
        # rustc prints the receiver as Type<T> in an explicit impl and
        # Type::<T> on the direct call path. Retain every type argument.
        arguments = "::" + owner["args"] if owner["args"] else ""
        resolved = owner["owner"] + arguments + owner["tail"]
    qualified = rf"{prefix}{path_part}+(?:::<[^{{}}]+>)?{suffix}"
    return resolved if re.fullmatch(qualified, resolved) else ""


def expanded(stream, typed, src, data, derive_spans, *, drop_free=(), mir_calls=None, library_crate=None):
    docs, methods, derived_sites = rustdoc(data)
    inventory = Inventory()
    items = hir_items(stream)
    resolve_choices(items, typed, drop_free, mir_calls or {})
    impl_counts = Counter((item.self_def, item.trait_def) for item in items.values()
                          if item.kind == "Impl" and item.self_def and item.trait_def)
    unmatched_derived = {uid for matches in derived_sites.values() for uid, _ in matches}

    @cache
    def generated_method(owner, method):
        # An impl token may have an input span. Require derive provenance of
        # the method itself. A user macro can set automatically_derived.
        item = items.get(owner)
        if not item or item.kind != "Impl" or not item.span:
            return False
        function = items.get(owner + "::" + method)
        if not function or not function.span or function.span.context not in derive_spans:
            return False
        receiver = item.self_type
        identity = (item.self_def, item.trait_def)
        matches = derived_sites.get((*identity, method), ())
        overlapping = [uid for uid, site in matches
                       if item.span.site == (site["filename"], *site["begin"])
                       or (receiver and receiver.file == site["filename"]
                           and tuple(site["begin"]) <= (receiver.start, receiver.column)
                           and (receiver.end, receiver.end_column) <= tuple(site["end"]))]
        # rustdoc can report the invocation span for a derive inside a macro,
        # while HIR reports the definition span for a fixed receiver name.
        # Require a unique expanded impl for the exact compiler identities.
        if not overlapping and impl_counts[identity] == 1 and len(matches) == 1:
            overlapping = [matches[0][0]]
        if not overlapping:
            return False
        require(len(overlapping) == 1 and overlapping[0] in unmatched_derived,
                "INV-COMPILER", "ambiguous derived method " + owner + "::" + method)
        unmatched_derived.remove(overlapping[0])
        inventory.derived.add((item.self_def.rsplit("::", 1)[-1], method, item.trait_def.rsplit("::", 1)[-1]))
        return True

    matched = set()
    method_groups = {}

    @cache
    def source(file):
        path = Path(file)
        absolute = src.parent / path
        require(not path.is_absolute() and ".." not in path.parts and absolute.is_file()
                and absolute.resolve().is_relative_to(src.parent.resolve()),
                "INV-COMPILER", f"compiler span outside the package: {file}")
        return absolute.read_text().splitlines()

    @cache
    def annotations(file):
        return source_annotations("\n".join(source(file)))

    @cache
    def local_name(name):
        # Use compiler owners for lexical scope. Impl ordinals are transient,
        # so identify an impl by its type and trait in that scope.
        parent, _, part = name.rpartition("::")
        scope = local_name(parent) if parent else ""
        node = items.get(name)
        if node and node.kind == "Impl":
            def type_name(span, definition):
                require(span, "INV-COMPILER", "missing impl type for " + name)
                resolved = ""
                if definition.startswith("::"):
                    resolved = definition[2:]
                elif definition:
                    resolved = local_name(definition)
                    if scope:
                        resolved = resolved.removeprefix(scope + "::")
                return impl_type(span.text(source(span.file)), resolved)

            owner = type_name(node.self_type, node.self_def)
            trait = type_name(node.trait_type, node.trait_def) if node.trait_type else ""
            part = f"<{owner} as {trait}>" if trait else f"<{owner}>"
        return "::".join(filter(None, (scope, part)))

    def outside_name(function, target, resolved):
        # Drop transient crate and item numbers. The external crate tag
        # distinguishes two dependencies that share a crate name and path.
        match = DEF.fullmatch(target + ",")
        if not match:
            return ""
        crate, tag, path = match[2], match[3], match[4]
        if match[1] == "0":
            return local_name(path) if path in items else ""
        name = "::".join(filter(None, (crate, path)))
        if method := IMPL_METHOD.fullmatch(path or ""):
            if owner := external_method_name(crate, method[1], resolved):
                return f"{owner} [{tag}]"
            function.unresolved_impl = True
            return f"{name} [{tag}] (impl owner unresolved)"
        return f"{name} [{tag}]"

    for name, node in items.items():
        if node.kind != "Fn" or node.declaration:
            continue
        span = node.span
        require(span and node.has_body, "INV-COMPILER", "missing compiler function body or span " + name)
        scopes = list(ancestors(name))
        parent, _, method = name.rpartition("::")
        # A derive may define helper methods inside its generated function.
        # Follow only owners in the very same compiler expansion.
        if span.context and any(
                items[scope].kind == "Fn" and items[scope].span
                and items[scope].span.context == span.context
                and generated_method(scope.rpartition("::")[0], scope.rpartition("::")[2])
                for scope in [name, *scopes] if scope in items):
            continue
        local = any(owner in items and items[owner].kind in {"Fn", "Const", "Static"} for owner in scopes)
        item = docs.get(name)
        method_info = None
        if parent in items and items[parent].kind == "Impl":
            owner = items[parent].self_def.rsplit("::", 1)[-1]
            choices = [entry for entry in methods.get((owner, method), []) if entry[0]["id"] not in matched]
            exact = [entry for entry in choices if entry[1] == span.site]
            candidates = exact
            if not local and not candidates:
                if span.context:
                    candidates = [entry for entry in choices if entry[1][0] == span.file]
                candidates = candidates or choices
            require(len(candidates) == 1 or local and not candidates,
                    "INV-COMPILER", "ambiguous method " + name)
            if candidates:
                item = candidates[0][0]
                if not local:
                    method_info = candidates[0]
        if local:
            require(item or not span.context, "INV-COMPILER", "missing expansion call site for local function " + name)
            name = local_name(name)
        elif method_info:
            name = "::".join(filter(None, [parent.rpartition("::")[0], owner, method]))
        require(item or local, "INV-COMPILER", "rustdoc missing " + name)
        rel, start, end = span.file, span.start, span.end
        lines = source(rel)
        # rustc emits the enclosing body after any closures.
        body = next((site for site in reversed(node.spans[1:]) if site and site.file == rel), span)
        function = Function(rel.removeprefix("src/"), start, end, body.start, "\n".join(lines[start-1:end]),
                            choice=node.choice, decision=node.decision,
                            call_gaps=node.call_gaps, path=rel, call_records_complete=node.call_records_complete,
                            definition=node.definition, callees=node.callees, body_column=body.column,
                            is_async=bool(node.async_body))
        if node.call_records_complete and (node.free or node.inherent):
            _, function.library_definition = call_definition(node.definition)
        for index, (target, resolved, awaited) in node.outside_definitions.items():
            function.outside_calls[index] = outside_name(function, target, resolved)
            if library_crate is not None and node.call_records_complete:
                crate_number, linked_item = call_definition(target)
                if crate_number == library_crate:
                    function.library_calls[index] = linked_item, awaited
        if item:
            matched.add(item["id"])
            function.docs = item["docs"] or ""
            if not span.context and item["span"]["filename"] == rel:
                signature = item["inner"]["function"].get("sig", {})
                labels = tuple(name for name, _ in signature.get("inputs", ()))
                if len(labels) == len(node.parameters):
                    function.parameters = tuple(
                        binding if binding.removeprefix("r#") == label.removeprefix("r#") else ""
                        for label, binding in zip(labels, node.parameters)
                    )
            if span.context:
                call = item["span"]
                call_lines = source(call["filename"])
                function.expansion = "\n".join(call_lines[call["begin"][0]-1:call["end"][0]])
        source_markers(function, annotations(rel), prefix=lines[start-1][:span.column-1],
                       local=local and item is None)
        if method_info:
            function.receiver = items[parent].self_def
            method_groups.setdefault(name, []).append((method_info, function))
        else:
            require(name not in inventory.functions, "INV-COMPILER", "duplicate compiler item " + name)
            inventory.functions[name] = function
    for name, group in method_groups.items():
        for (item, _, trait, owner), function in group:
            method = item["name"]
            if len(group) == 1 and name not in inventory.functions and owner.get("resolved_path"):
                identity = name
            else:
                owner_name = rust_type(owner)
                module = name.rsplit("::", 2)[0] if name.count("::") >= 2 else ""
                owner_name = "::".join(filter(None, (module, owner_name)))
                identity = (f"<{owner_name} as {rust_type({'resolved_path': trait})}>::{method}"
                            if trait else f"{owner_name}::{method}")
            require(identity not in inventory.functions, "INV-COMPILER", "duplicate method " + identity)
            inventory.functions[identity] = function
    missing = [name for name, item in docs.items() if item["id"] not in matched]
    missing += [str(entries[0][0]["name"]) for entries in methods.values()
                if any(entry[0]["id"] not in matched for entry in entries)]
    require(not unmatched_derived, "INV-COMPILER",
            "unmatched derived methods: " + ", ".join(sorted(
                f"{owner} as {trait}::{method}"
                for (owner, trait, method), matches in derived_sites.items()
                if any(uid in unmatched_derived for uid, _ in matches))))
    require(not missing and inventory.functions, "INV-COMPILER",
            f"rustc and rustdoc disagree: {sorted(missing)}")
    return inventory


@dataclass
class SourceAnnotations:
    comments: dict[int, str] = field(default_factory=dict)
    previous: dict[int, int] = field(default_factory=dict)
    inline: dict[tuple[int, int], int] = field(default_factory=dict)
    statements: dict[int, tuple[str, tuple[int, int]]] = field(default_factory=dict)
    standalone_statements: set[tuple[int, int]] = field(default_factory=set)


def standalone_statements(node):
    """Find contracts attached to a Rust function outside explicit verification."""
    children = node.get("children", ())
    contracts = []
    for attr in (child for child in children if child["kind"] == "ATTR"):
        spelling = [token["text"].removeprefix("r#") if token["kind"] == "IDENT" else token["text"]
                    for token in tokens(attr) if token["kind"] not in TRIVIA]
        if spelling[:2] != ["#", "["]:
            continue
        payload = spelling[2:-1]
        if payload[:4] == ["cfg_attr", "(", "verus_keep_ghost", ","] and payload[-1:] == [")"]:
            payload = payload[4:-1]
        if payload == ["verus_verify"]:
            return
        if payload[:2] == ["verus_spec", "("]:
            contracts.append(attr)
    if node["kind"] == "FN" and len(contracts) == 1:
        attr, = contracts
        yield attr["start"][0], attr["end"][0]
    for child in children:
        if "children" in child and child["kind"] not in {"ATTR", "TOKEN_TREE"}:
            yield from standalone_statements(child)


@lru_cache(maxsize=128)
def source_annotations(text):
    """Index complete outer attributes and standalone comments by source line."""
    result = SourceAnnotations()
    if "verus_spec" not in text and "//" not in text:
        return result
    data = text.encode()
    lines = text.split("\n")
    significant = []
    tree = syntax_tree("source annotations", data)
    result.standalone_statements.update(standalone_statements(tree))
    for token in tokens(tree):
        line = token["start"][1] + 1
        if token["kind"] not in TRIVIA:
            significant.append(token)
        elif token["text"].startswith("//") and lines[line-1].lstrip() == token["text"]:
            result.comments[line] = token["text"].rstrip()

    spelling = [token["text"] for token in significant]
    adjacent = {}
    index = 0
    while index < len(significant):
        if spelling[index:index+2] != ["#", "["]:
            index += 1
            continue
        end = balanced_end(spelling, index + 1)
        require(end is not None, "INV-COMPILER", "unbalanced source attribute")
        start_byte, first, column = significant[index]["start"]
        end_byte, last, _ = significant[end]["end"]
        first += 1
        last += 1
        # Adjacent attributes can share a line with each other or with the item.
        # Use the compiler column to exclude any later item on that same line.
        if not data[start_byte-column:start_byte].strip() or first in adjacent:
            before = adjacent.pop(first, first - 1)
            if end + 1 == len(significant) or significant[end+1]["start"][1] >= last:
                result.previous[last] = before
            elif spelling[end+1:end+3] == ["#", "["]:
                adjacent[last] = before
            else:
                offset, _, width = significant[end+1]["start"]
                # Rust-analyzer reports UTF-8 offsets, HIR counts characters.
                length = len(data[offset-width:offset].decode())
                result.inline[last, length] = before
        if "verus_spec" in spelling[index+2:end]:
            statement = data[start_byte:end_byte].decode()
            # Keep the original refusal for comments on the claim's source line.
            if any("//" in part or "/*" in part for part in lines[first-1:last]):
                statement = ""
            for line in range(first, last + 1):
                require(line not in result.statements, "PROOF-CLAIM", "ambiguous statement line")
                result.statements[line] = (statement, (start_byte, end_byte))
        index = end + 1
    return result


def source_markers(function, annotations, *, prefix="", local=False):
    # The compiler span points into the definition, including for macro
    # expansions. A regular comment keeps the engineering marker out of API docs.
    comments, previous = annotations.comments, annotations.previous
    docs = []
    line = function.start - 1
    if prefix.strip():
        line = annotations.inline.get((function.start, len(prefix)), 0)
    while line in previous or line in comments:
        if line in previous:
            line = previous[line]
            continue
        text = comments[line]
        if text.startswith(("// formal:", "// Rule —", "// Projection —")):
            docs.append(text[3:])
        elif local and text.startswith("/// "):
            docs.append(text[4:])
        line -= 1
    if docs:
        function.docs += "\n" + "\n".join(reversed(docs))


def rust_type(data):
    """Render rustdoc's resolved and generic types for distinct impl identities."""
    if "resolved_path" in data:
        path = data["resolved_path"]
        params = (path.get("args") or {}).get("angle_bracketed", {}).get("args", [])
        if not params:
            return path["path"]
        return path["path"] + "<" + ", ".join(rust_type(p.get("type", p)) for p in params) + ">"
    for key in ("primitive", "generic", "lifetime"):
        if key in data:
            return data[key]
    if "borrowed_ref" in data:
        ref = data["borrowed_ref"]
        return "&" + ("mut " if ref["is_mutable"] else "") + rust_type(ref["type"])
    if "slice" in data:
        return "[" + rust_type(data["slice"]) + "]"
    if "tuple" in data:
        return "(" + ", ".join(rust_type(t) for t in data["tuple"]) + ")"
    if "constant" in data:
        return data["constant"]["expr"]
    if "const" in data:
        return data["const"]["expr"]
    require(False, "INV-COMPILER", "unsupported Rust type in impl identity: " + repr(data))


def library_crate_number(log, own_library):
    """Read rustc's resolved crate table from the very same typed replay."""
    header = " INFO rustc_metadata::creader resolved crates:\n"
    if log.count(header) != 1:
        return None
    records = re.split(r"(?m)(?=^ +name: )", log.split(header, 1)[1])[1:]
    identifiers, candidates = set(), []
    for record in records:
        number = re.match(r"(?P<indent> +)name: \S+\n(?P=indent)cnum: (?P<number>[1-9]\d*)\n"
                          r"(?P=indent)hash: [0-9a-f]+\n", record)
        if not number or number["number"] in identifiers:
            return None
        identifiers.add(number["number"])
        files = re.findall(r"(?m)^ +rlib: (.+)$", record)
        if len(files) == 1 and Path(files[0]).resolve() == own_library:
            candidates.append(int(number["number"]))
    return candidates[0] if len(candidates) == 1 else None


def compile_inventory(crate, target):
    # Restrict unstable output flags to this replay of the pinned compiler.
    # Do not enable them for Cargo, dependency builds or the verifier.
    env = dict(os.environ, **target.env)
    env.update(RUSTUP_TOOLCHAIN=RUST["proof"], RUSTC_BOOTSTRAP=target.name)
    args = [*target.compiler_args, target.root]
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run(["rustdoc", *args, "-Z", "unstable-options", "--output-format", "json",
                        "--document-private-items", "--document-hidden-items", "-o", folder],
                       cwd=crate, env=env, timeout=180, check=True)
        data = json.loads((Path(folder) / (target.name + ".json")).read_text())
        expansion = subprocess.run(["rustc", *args, "-Zunpretty=expanded,hygiene"], stdout=subprocess.PIPE,
                                   cwd=crate, env=env, timeout=180, check=True, text=True)
        derive_spans = derive_contexts(expansion.stdout)
        mir = Path(folder) / "mir"
        # rustc emits both typed expressions and drop evidence in the same replay.
        mir_options = ["-Zdump-mir=StateTransform", "-Zdump-mir-graphviz", f"-Zdump-mir-dir={mir}",
                       "-Zmir-include-spans=yes", "-Ztrim-diagnostic-paths=no"]
        with tempfile.TemporaryFile(mode="w+") as stream, tempfile.TemporaryFile(mode="w+") as typed:
            library_crate = None
            for output, source in (("hir-tree", stream), ("thir-flat", typed)):
                options = mir_options if output == "thir-flat" else []
                tracing = output == "thir-flat" and target.kind == "bin" and target.library_unit is not None
                settings = dict(env, RUSTC_LOG="rustc_metadata::creader=info", RUSTC_LOG_STYLE="never") if tracing else env
                result = subprocess.run(["rustc", *args, "-Zunpretty=" + output, *options], stdout=source,
                                        stderr=subprocess.PIPE if tracing else None, text=True,
                                        cwd=crate, env=settings, timeout=180)
                if tracing and result.returncode:
                    sys.stderr.write(result.stderr)
                result.check_returncode()
                if tracing:
                    library_crate = library_crate_number(result.stderr, target.library_unit)
                source.seek(0)
            drop_free, mir_calls = mir_evidence(mir)
            return expanded(stream, typed, crate / "src", data, derive_spans,
                            drop_free=drop_free, mir_calls=mir_calls, library_crate=library_crate)


def spec_identity(path):
    return "::".join(part.removeprefix("t%") for part in path.split("::")[1:])


VIR_STRING = r'"(?:\\.|[^"\\])*"'
VIR_TOKEN = re.compile(VIR_STRING + r'|[^\s()"]+|[()"]')
VIR_PATH = r'[^\s()":]+(?:::[^\s()":]+)+'
VIR_FUNCTION = re.compile(r'\(\s*Fun\s+:path\s+(' + VIR_PATH + r')\s*\)')
VIR_REFERENCE = re.compile(VIR_STRING + r'|(\(\s*Fun(?=\s|\)))')
VIR_SPAN = re.compile(
    r'"(?P<file>[^"\n]+?):(?P<line>\d+):(?P<column>\d+)'
    r'(?::\s+(?P<end_line>\d+):(?P<end_column>\d+)(?: \(#\d+\))?)?"'
)
VIR_CLOSURE = re.compile(VIR_STRING + r'|(\(\s*@@\s+' + VIR_STRING + r'\s+\(\s*>\s+NonSpecClosure\b)')
VIR_FUNCTION_RECORD = re.compile(r'\(\s*@\s+(' + VIR_STRING + r')\s+\(\s*Function(?=\s)')


def vir_items(text):
    """Split one level of VIR, keeping strings and child lists intact."""
    depth = 0
    for match in VIR_TOKEN.finditer(text):
        token = match[0]
        if token == "(":
            if depth == 0:
                start = match.start()
            depth += 1
        elif token == ")":
            depth -= 1
            require(depth >= 0, "INV-COMPILER", "unbalanced Verus output")
            if depth == 0:
                yield text[start:match.end()]
        elif token == '"':
            raise Refusal("INV-COMPILER", "unterminated string in Verus output")
        elif depth == 0:
            yield token
    require(depth == 0, "INV-COMPILER", "unbalanced Verus output")


def vir_list(item):
    return list(vir_items(item[1:-1])) if item.startswith("(") else []


def vir_fields(items):
    pairs = list(zip(items[::2], items[1::2]))
    fields = dict(pairs)
    require(len(fields) * 2 == len(items) and all(key.startswith(":") for key in fields),
            "INV-COMPILER", "malformed or duplicate Verus fields")
    return fields


def method_target(targets, block, crate_name, path):
    """Match a shared macro-definition span using the first typed self parameter."""
    if len(targets) > 1:
        params = block.partition(":params ")[2].partition(" :outer_ret ")[0]
        receiver = re.match(
            r'\(\s*\(\s*@ "[^"]+" \(\s*Param :name \(\s*VarIdent "self" \(\s*VarIdentDisambiguate RustcId \d+\s*\)\s*\) '
            r':typ (?:\(\s*Typ Decorate \(\s*TypDecoration (?:Ref|MutRef)\s*\) None )?'
            r'\(\s*Typ Datatype \(\s*Dt Path (' + VIR_PATH + r')\s*\)', params)
        owner = receiver[1] if receiver else ""
        targets = [(name, fn) for name, fn in targets
                   if fn.receiver and owner.startswith(crate_name + "::")
                   and spec_identity(owner) == fn.receiver]
    require(len(targets) == 1, "INV-COMPILER", "ambiguous Verus function span " + path)
    require(not targets[0][1].statement, "INV-COMPILER", "duplicate Verus function span " + path)
    return targets


def vir_call_path(expression):
    if expression[:3] != [">", "Call", ":target"] or len(expression) < 4:
        return None
    target = vir_list(expression[3])
    if (target[:2] != ["CallTarget", "Fun"] or len(target) < 4
            or vir_list(target[2]) != ["CallTargetKind", "Static"]):
        return None
    path = VIR_FUNCTION.fullmatch(target[3])
    return path[1] if path else None


def vir_local_binding(operand):
    """Read the identity of a direct variable or local place read."""
    expression = vir_list(operand[2])
    if expression[:2] == [">", "Var"] and len(expression) == 3:
        binding = expression[2]
    elif expression[:2] == [">", "ReadPlace"] and len(expression) == 4:
        place = vir_list(expression[2])
        local = vir_list(place[2]) if len(place) == 4 and place[0] == "@@" else []
        binding = local[2] if len(local) == 3 and local[:2] == ["Place", "Local"] else ""
    else:
        return []
    tokens = VIR_TOKEN.findall(binding)
    return tokens if tokens[:2] == ["(", "VarIdent"] else []


def vir_return_matches(returns, binding, typ, *, closure):
    tagged = vir_list(returns)
    if closure:
        # NonSpecClosure serializes the return separately from its input binders.
        if len(tagged) != 3 or tagged[0] != "->":
            return False
        name, result_type = tagged[1:]
    else:
        parameter = vir_list(tagged[2]) if len(tagged) == 3 and tagged[0] == "@" else []
        if parameter[:1] != ["Param"]:
            return False
        result = vir_fields(parameter[1:])
        name, result_type = result.get(":name", ""), result.get(":typ", "")
    return VIR_TOKEN.findall(name) == binding and VIR_TOKEN.findall(result_type) == typ


def vir_claim(claim, crate_name, name, *, returns, closure=False):
    """Resolve the postcondition's direct call or one equality operand."""
    tagged = vir_list(claim)
    span = VIR_SPAN.fullmatch(tagged[1]) if len(tagged) == 4 and tagged[0] == "@@" else None
    require(span, "PROOF-CLAIM", "missing claim span " + name)
    expression = vir_list(tagged[2])
    if expression[:2] == [">", "Call"]:
        path = vir_call_path(expression)
    else:
        require(len(expression) == 5 and expression[:2] == [">", "Binary"]
                and vir_list(expression[2]) == ["BinaryOp", "Eq", "Spec"],
                "PROOF-CLAIM", "unsupported claim " + name)
        operands = [vir_list(operand) for operand in expression[3:]]
        require(all(len(operand) == 4 and operand[0] == "@@" for operand in operands),
                "PROOF-CLAIM", "malformed equality " + name)
        left, right = (vir_call_path(vir_list(operand[2])) for operand in operands)
        require(not (left and right), "PROOF-CLAIM", "ambiguous claim " + name)
        path = left or right
        if path:
            result, expected = operands[::-1] if left else operands
            binding = vir_local_binding(result)
            typ = VIR_TOKEN.findall(result[3])
            require(binding and typ[:2] == ["(", "Typ"] and VIR_TOKEN.findall(expected[3]) == typ
                    and vir_return_matches(returns, binding, typ, closure=closure),
                    "PROOF-CLAIM", "wrong equality result " + name)
    require(path and path.startswith(crate_name + "::"),
            "PROOF-CLAIM", "missing or conditional claim " + name)
    return spec_identity(path), span


def vir_list_ends(text):
    """Index list boundaries once for closures nested in other closure bodies."""
    ends = {}
    opened = []
    for token in VIR_TOKEN.finditer(text):
        if token[0] == "(":
            opened.append(token.start())
        elif token[0] == ")":
            require(opened, "INV-COMPILER", "unbalanced Verus output")
            ends[opened.pop()] = token.end()
    require(not opened, "INV-COMPILER", "unbalanced Verus output")
    return ends


def vir_child_ranges(text, opening, ends):
    """Read direct children without scanning or copying their contents."""
    cursor, stop = opening + 1, ends[opening] - 1
    while token := VIR_TOKEN.search(text, cursor, stop):
        cursor = ends[token.start()] if token[0] == "(" else token.end()
        yield token.start(), cursor


def vir_closure_claims(body, source_path, crate_name, name, lines, offsets):
    nested = {}
    ends = None
    for match in VIR_CLOSURE.finditer(body):
        if match[1] is None:
            continue
        if ends is None:
            ends = vir_list_ends(body)
        closure = list(vir_child_ranges(body, match.start(), ends))
        require(len(closure) == 4, "INV-COMPILER", "malformed Verus closure")
        first, last = closure[1]
        span = VIR_SPAN.fullmatch(body[first:last])
        if not span or span["file"] != source_path:
            continue
        closure_range = vir_source_range(span, lines, offsets)
        if closure_range is None:
            continue
        fields = list(vir_child_ranges(body, closure[2][0], ends))[2:]
        keys = [body[first:last] for first, last in fields[::2]]
        require(len(keys) * 2 == len(fields) and all(key.startswith(":") for key in keys),
                "INV-COMPILER", "malformed Verus closure fields")
        require(len(set(keys)) == len(keys) and not {":ensure", ":ensures"}.issubset(keys),
                "PROOF-NEG-SPAN", "ambiguous compiled closure fields " + name)
        attributes = dict(zip(keys, fields[1::2]))
        ensure = attributes.get(":ensure", attributes.get(":ensures"))
        if ":external_spec" not in attributes or ensure is None:
            continue
        first, last = ensure
        clauses = vir_list(body[first:last])
        if clauses[:1] == ["tuple"]:
            clauses = vir_list(clauses[1]) if len(clauses) > 1 else []
        if not clauses:
            continue
        first, last = attributes.get(":ret", (0, 0))
        # Only directly named closure rules contribute control spans.
        try:
            label, claim = vir_claim(clauses[0], crate_name, name, returns=body[first:last], closure=True)
        except Refusal as error:
            if error.code != "PROOF-CLAIM":
                raise
            continue
        if claim["file"] != source_path:
            continue
        claim_range = vir_source_range(claim, lines, offsets)
        if claim_range is None:
            continue
        site = (int(claim["line"]), int(span["line"]), int(span["end_line"]))
        registration = (site, claim_range, closure_range)
        require(label not in nested or nested[label] == registration,
                "PROOF-NEG-SPAN", "ambiguous compiled closure " + label)
        nested[label] = registration
    return {label: registration[0] for label, registration in nested.items()}


def vir_source_offset(lines, offsets, line, column):
    if 1 <= line <= len(lines) and 1 <= column <= len(lines[line - 1]) + 1:
        return offsets[line - 1] + len(lines[line - 1][:column - 1].encode())
    return -1


def vir_source_range(span, lines, offsets):
    if not span["end_line"]:
        return None
    start = vir_source_offset(lines, offsets, int(span["line"]), int(span["column"]))
    end = vir_source_offset(lines, offsets, int(span["end_line"]), int(span["end_column"]))
    return (start, end) if 0 <= start < end else None


def conditions(src, inventory, log, crate_name=None):
    """Join typed Verus calls and spec bodies to their compiler source spans."""
    functions = {}
    for identity, fn in inventory.functions.items():
        functions.setdefault((fn.file, fn.start, identity.split("::")[-1]), []).append((identity, fn))
    specs = {}
    references = Counter()
    complete_references = True
    for node in VIR_REFERENCE.finditer(log):
        if node[1] is not None:
            reference = VIR_FUNCTION.match(log, node.start())
            if reference:
                references[reference[1]] += 1
            else:
                complete_references = False

    @cache
    def source_lines(file):
        return (src.parent / file).read_text().rstrip("\n").split("\n")

    @cache
    def statement_index(file):
        lines = source_lines(file)
        offsets = list(accumulate((len(line.encode()) + 1 for line in lines), initial=0))
        return source_annotations("\n".join(lines)), offsets

    local_crate = crate_name
    for block in vir_items(log):
        record = VIR_FUNCTION_RECORD.match(block)
        if not record:
            continue
        head = VIR_SPAN.fullmatch(record[1])
        require(head, "INV-COMPILER", "malformed Verus function span")
        file, first = head["file"], int(head["line"])
        if not (src.parent / file).is_file():
            continue
        items = vir_list(block)
        require(len(items) == 3, "INV-COMPILER", "malformed Verus function record")
        function = vir_list(items[2])
        fields = vir_fields(function[1:])
        declaration = VIR_FUNCTION.fullmatch(fields.get(":name", ""))
        require(declaration, "INV-COMPILER", "malformed Verus function path")
        path = declaration[1]
        crate_name = path.split("::", 1)[0]
        if local_crate is None:
            local_crate = crate_name
        if crate_name != local_crate:
            continue
        source_path = file
        file = file.removeprefix("src/")
        name = path.split("::")[-1]
        body = fields.get(":body", "None")
        if fields.get(":mode") == "Spec":
            tagged = vir_list(body)
            span = VIR_SPAN.fullmatch(tagged[1]) if len(tagged) >= 3 and tagged[0] == "@@" else None
            if span and span["file"] == source_path and span["end_line"] and "impl&%" not in path and name.isidentifier():
                identity = spec_identity(path)
                require(identity not in specs, "INV-COMPILER", "ambiguous specification " + identity)
                lines = source_lines(source_path)
                end = int(span["end_line"])
                specs[identity] = Function(file, first, end, int(span["line"]),
                                           "\n".join(lines[first-1:end]), path=source_path)
            continue
        targets = functions.get((file, first, name), [])
        if not targets:
            continue
        ensures = vir_list(fields.get(":ensure", ""))
        if not ensures:
            continue
        require(len(ensures) == 3 and ensures[0] == "tuple" and ensures[1].startswith("("),
                "PROOF-CLAIM", "unsupported claim " + name)
        claims = vir_list(ensures[1])
        if not claims:
            continue
        targets = method_target(targets, " ".join(items[2].split()), crate_name, path)
        predicate, site = vir_claim(claims[0], crate_name, name, returns=fields.get(":outer_ret", "None"))
        require(site["file"] == source_path, "PROOF-CLAIM", "claim span in a different file " + name)
        source, offsets = statement_index(source_path)
        lines = source_lines(source_path)
        line = int(site["line"])
        statement, span = source.statements.get(line, ("", None))
        claim_range = vir_source_range(site, lines, offsets)
        require(span and claim_range and span[0] <= claim_range[0] < claim_range[1] <= span[1],
                "PROOF-CLAIM", "claim span outside source attribute " + name)
        require(not re.search(r"requires.*\bfalse\b", statement, re.S),
                "PROOF-CLAIM", "conditional claim " + name)
        require("verus_spec(" in statement and re.search(r"\bensures\s", statement)
                and not re.search(r"\b(?:true|false)\b|/\*|//", statement),
                "PROOF-CLAIM", "unsupported statement " + statement)
        for identity, target in targets:
            target.nested = vir_closure_claims(body, source_path, crate_name, name, lines, offsets)
            target.proof_name = identity
            target.line = line
            target.statement = statement
            target.statement_span = span
            # The function's own declaration accounts for one occurrence.
            # Removing the contract can make the item invisible to Verus.
            target.can_omit_statement = complete_references and references[path] == 1
            target.omission_preferred = (
                target.path == source_path and not target.expansion and
                span in source.standalone_statements and ":returns" in fields
                and fields.get(":decrease", "").startswith("(")
                and not vir_list(fields[":decrease"]) and fields.get(":decrease_when") == "None"
                and fields.get(":decrease_by") == "None"
            )
            target.predicate = predicate
    names = Counter(name.split("::")[-1] for name in specs)
    aliases = {path: path.split("::")[-1] if names[path.split("::")[-1]] == 1 else path for path in specs}
    inventory.specs = {aliases[name]: fn for name, fn in specs.items()}
    alias_only = inventory.specs.keys() - specs.keys()
    for fn in inventory.functions.values():
        require(fn.predicate not in alias_only and not alias_only.intersection(fn.nested),
                "PROOF-CLAIM", "unresolved qualified claim " + fn.proof_name)
        fn.predicate = aliases.get(fn.predicate, fn.predicate)
        fn.nested = {aliases.get(name, name): span for name, span in fn.nested.items()}
    return inventory
