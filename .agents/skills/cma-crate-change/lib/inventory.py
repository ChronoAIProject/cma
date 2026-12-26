"""Join the pinned compilers' expanded items, docs and verification conditions."""
from collections import Counter
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from audit import require
from tool_pins import RUST, RUSTDOC_JSON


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

    declared, derived, signatures = {}, set(), set()
    methods = {}
    for item in local:
        if "function" in item["inner"] and str(item["id"]) in data["paths"]:
            declared["::".join(path(item["id"]))] = item
        trait = item["inner"].get("trait")
        if trait:
            for key in trait["items"]:
                method = items[str(key)]
                fn = method["inner"].get("function")
                if fn:
                    name = "::".join([*path(item["id"]), method["name"]])
                    if fn["has_body"]:
                        declared[name] = method
                    else:
                        signatures.add(name)
        impl = item["inner"].get("impl")
        if not impl or impl["is_synthetic"] or impl["blanket_impl"] is not None:
            continue
        for key in impl["items"]:
            method = items[str(key)]
            if "function" not in method["inner"]:
                continue
            type_info = impl["for"].get("resolved_path")
            owner = path(type_info["id"])[-1] if type_info else ""
            trait = impl["trait"]
            if "automatically_derived" in item["attrs"]:
                if owner and trait:
                    derived.add((owner, method["name"], trait["path"].split("::")[-1]))
                continue
            # Keep Rustdoc's use-site span and trait type for disambiguating HIR
            # items. The HIR supplies the module owning the impl.
            begin = method["span"]["begin"]
            key = (owner, method["name"])
            entry = (method, (method["span"]["filename"], *begin), trait, impl["for"])
            methods.setdefault(key, []).append(entry)
    return declared, derived, methods, signatures


# rustdoc omits block-local functions and reports the invocation for a macro.
# Read rustc's item and body spans, including the definition inside the macro.
OWNER = re.compile(r"^DefId\(0:\d+ ~ \w+\[\w+\]::(.+?)\) => OwnerNodes")
SPAN = re.compile(r"^ {16}span: (.+?):(\d+):(\d+): (\d+):\d+ \(#(\d+)\),$")
CHOICE = re.compile(r"\b(?:kind: (?:If|Match|Loop)\(|node: (?:Lt|Gt|Ge|Le|Eq|Ne|And|Or),"
                    r"|ident: (?:contains|then|then_some|ok_or|is_some_and|div_euclid|rem_euclid)#)")


def expanded(stream, src, data):
    docs, derived, methods, signatures = rustdoc(data)
    inventory = Inventory(derived=derived)
    matched = set()
    method_groups = {}
    owners, sources = {}, {}
    name = ""
    function = None
    reading_type = is_fn = False
    for line in stream:
        if line.startswith("DefId("):
            match = OWNER.match(line)
            name = match[1] if match else ""
            function = None
            reading_type = False
            is_fn = False
            trait = ""
        elif line.startswith("                        self_ty: Ty {"):
            reading_type = True
        elif reading_type and line.startswith("                                            DefId("):
            owners[name] = line.rsplit("::", 1)[-1].split(")")[0]
            reading_type = False
        elif line.startswith("                kind: Fn"):
            is_fn = name not in signatures
        elif is_fn and line.startswith("                        DefId(") and "::" in line:
            trait = line.split("::")[-2]
        elif is_fn and line.startswith("                span: "):
            span = SPAN.match(line)
            if function and not span:
                continue
            require(span, "INV-COMPILER", "missing compiler span " + name)
            rel, first, column, last, context = span.groups()
            if function and (Path(rel).is_absolute() or (src.parent / rel).is_file() is False):
                continue
            require(not Path(rel).is_absolute() and ".." not in Path(rel).parts,
                    "INV-COMPILER", f"function outside the package: {name} ({rel})")
            file = rel.removeprefix("src/")
            start, end = int(first), int(last)
            if function:
                # rustc emits the enclosing body after any closures.
                function.body = start
                continue
            parent, _, method = name.rpartition("::")
            # Derive helpers inside anonymous constants have no source item.
            if context != "0" and re.search(r"(^|::)_(#\d+)?::", name):
                is_fn = False
                continue
            item = docs.get(name)
            method_info = None
            if re.search(r"(?:^|::)\{impl#\d+\}$", parent):
                owner = owners.get(parent, "")
                if (owner, method, trait) in derived:
                    is_fn = False
                    continue
                choices = [entry for entry in methods.get((owner, method), [])
                           if entry[0]["id"] not in matched]
                exact = [entry for entry in choices if entry[1] == (rel, start, int(column))]
                if not exact and context != "0":
                    exact = [entry for entry in choices if entry[1][0] == rel]
                candidates = exact or choices
                require(len(candidates) == 1, "INV-COMPILER", "ambiguous method " + name)
                method_info = candidates[0]
                item = method_info[0]
                module = parent.rpartition("::")[0]
                name = "::".join(filter(None, [module, owner, method]))
            require(item or parent in inventory.functions, "INV-COMPILER", "rustdoc missing " + name)
            path = src.parent / rel
            if rel not in sources:
                sources[rel] = path.read_text().splitlines()
            lines = sources[rel]
            function = Function(file, start, end, start, "\n".join(lines[start-1:end]), path=rel)
            if item:
                matched.add(item["id"])
                function.docs = item["docs"] or ""
                call = item["span"]
                if context != "0":
                    call_path = src.parent / call["filename"]
                    call_lines = call_path.read_text().splitlines()
                    function.expansion = "\n".join(call_lines[call["begin"][0]-1:call["end"][0]])
            else:
                # Block-local functions have no rustdoc item.
                function.docs = lines[start-2].strip().removeprefix("/// ")
            if method_info:
                method_groups.setdefault(name, []).append((method_info, function))
            else:
                require(name not in inventory.functions, "INV-COMPILER", "duplicate compiler item " + name)
                inventory.functions[name] = function
        elif function and not function.choice and CHOICE.search(line):
            function.choice = True
    for group in method_groups.values():
        for _, function in group:
            source_markers(function, sources[function.path])
    for function in inventory.functions.values():
        source_markers(function, sources[function.path])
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
    require(not missing and inventory.functions, "INV-COMPILER",
            f"rustc and rustdoc disagree: {sorted(missing)}")
    return inventory


def source_markers(function, lines):
    # The compiler span points into the definition, including for macro
    # expansions. A regular comment keeps the engineering marker out of API docs.
    for line in reversed(lines[:function.start-1]):
        text = line.strip()
        if text.startswith(("#[", "///", "#!", "//", ")]")):
            if text.startswith(("// formal:", "// Rule —", "// Projection —")):
                function.docs += "\n" + text[3:]
        else:
            break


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


def compile_inventory(crate, target):
    # Restrict unstable output flags to these two invocations of the pinned
    # compiler. Do not enable them for Cargo, dependency builds or the verifier.
    env = dict(os.environ, **target.env)
    env.update(RUSTUP_TOOLCHAIN=RUST["proof"], RUSTC_BOOTSTRAP=target.name)
    args = [*target.compiler_args, target.root]
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run(["rustdoc", *args, "-Z", "unstable-options", "--output-format", "json",
                        "--document-private-items", "--document-hidden-items", "-o", folder],
                       cwd=crate, env=env, timeout=180, check=True)
        data = json.loads((Path(folder) / (target.name + ".json")).read_text())
        with tempfile.TemporaryFile(mode="w+") as stream:
            subprocess.run(["rustc", *args, "-Zunpretty=hir-tree"], stdout=stream,
                           cwd=crate, env=env, timeout=180, check=True)
            stream.seek(0)
            return expanded(stream, crate / "src", data)


def spec_identity(path):
    return "::".join(part.removeprefix("t%") for part in path.split("::")[1:])


def conditions(src, inventory, log, crate_name=None):
    """Join typed Verus calls and spec bodies to their compiler source spans."""
    functions = {}
    for identity, fn in inventory.functions.items():
        functions.setdefault((fn.file, fn.start, identity.split("::")[-1]), []).append((identity, fn))
    specs = {}
    local_crate = crate_name
    for block in log.split('\n(@ "')[1:]:
        head = re.match(r'(.+?):(\d+):[^\n]+\(Function\s+:name \(Fun :path ([^ )]+)', block)
        if not head:
            continue
        file, first, path = head.groups()
        crate_name = path.split("::", 1)[0]
        if not (src.parent / file).is_file():
            continue
        if local_crate is None:
            local_crate = crate_name
        if crate_name != local_crate:
            continue
        block = " ".join(block.split())
        source_path = file
        file = file.removeprefix("src/")
        first = int(first)
        name = path.split("::")[-1]
        if ":mode Spec " in block.split(":params", 1)[0]:
            body = re.search(r'\) :body \(@@ "[^:]+:(\d+):\d+: (\d+):', block)
            if body and "impl&%" not in path and name.isidentifier():
                identity = spec_identity(path)
                require(identity not in specs, "INV-COMPILER", "ambiguous specification " + identity)
                lines = (src.parent / source_path).read_text().splitlines()
                end = int(body[2])
                specs[identity] = Function(file, first, end, int(body[1]),
                                           "\n".join(lines[first-1:end]), path=source_path)
            continue
        targets = functions.get((file, first, name), [])
        if not targets:
            continue
        _, _, ensures = block.partition(":ensure (")
        clause = ensures.partition(") :returns ")[0]
        site = re.search(r'@@ "[^:]+:(\d+):', clause)
        if not site:
            continue
        # Only a direct call or a result equality can describe the registered
        # claim. A call buried in a disjunction or implication is insufficient.
        require(re.match(r' tuple \(\(@@ "[^"]+" \(> (?:Call :target|Binary \(BinaryOp Eq Spec\))', clause),
                "PROOF-CLAIM", "unsupported claim " + name)
        calls = re.findall(r"CallTargetKind Static\s*\)\s+\(Fun :path ([^ )]+)", clause)
        require(calls, "PROOF-CLAIM", "missing or conditional claim " + name)
        predicate = spec_identity(calls[0])
        line = int(site[1])
        statement = (src.parent / source_path).read_text().splitlines()[line-1].strip()
        require(not re.search(r"requires.*\bfalse\b", statement),
                "PROOF-CLAIM", "conditional claim " + name)
        require("verus_spec(" in statement and "ensures " in statement
                and not re.search(r"\b(?:true|false)\b|/\*|//", statement),
                "PROOF-CLAIM", "unsupported statement " + statement)
        for identity, target in targets:
            for closure in re.finditer(r'@@ "src/[^"]+:(\d+):\d+: (\d+):\d+ \(#\d+\)" \(> NonSpecClosure', block):
                end = block.find(" :external_spec", closure.end())
                if end == -1:
                    continue
                segment = block[closure.end():end]
                nested = re.search(r':ensures? \(\(?.*?@@ "src/[^"]+:(\d+):\d+:', segment)
                call = re.search(r'\(Fun :path (\S+) \)', segment[nested.start():]) if nested else None
                if call:
                    label = spec_identity(call[1])
                    target.nested[label] = (int(nested[1]), int(closure[1]), int(closure[2]))
            target.proof_name = identity
            target.line = line
            target.statement = statement
            target.predicate = predicate
    names = Counter(name.split("::")[-1] for name in specs)
    aliases = {path: path.split("::")[-1] if names[path.split("::")[-1]] == 1 else path for path in specs}
    inventory.specs = {aliases[name]: fn for name, fn in specs.items()}
    for fn in inventory.functions.values():
        fn.predicate = aliases.get(fn.predicate, fn.predicate)
        fn.nested = {aliases.get(name, name): span for name, span in fn.nested.items()}
    return inventory
