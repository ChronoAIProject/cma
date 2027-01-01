#!/usr/bin/env python3
"""List every inventory finding of one crate by name, with the pinned verifier's own checks. Runs the producer, no controls."""
PROOFROOT = r'''"""The proof modules of a crate at their real paths, without its composition code.

Every file with a contract stays byte for byte. A file without one that lies above such a file in the module tree is reduced to
its module lines, the re-exports of proof modules and the plain constants that proof modules read. Nothing is written by hand."""
import re
from contextlib import contextmanager
from pathlib import Path, PurePosixPath

MOD = re.compile(r"^(?P<vis>pub(?:\([^)]*\))? )?mod (?P<name>\w+);$")
PROOF_TYPE = re.compile(r"verus_verify\)\]\n(?:(?:#\[|//)[^\n]*\n|[ \t]+[^\n]*\n|\)\]\n)*(?:pub(?:\([^)]*\))? )?(?:struct|enum) ")
PUBLIC = re.compile(r"\bpub(?:\([^)]*\))?\s+(?:(?:const|async|unsafe|open|closed|uninterp|proof|exec|spec|broadcast)\s+(?!\w+\s*:))*"
                    r"(?:fn|struct|enum|union|const|static|type|trait|mod)\s+(\w+)")
ITEM = re.compile(r"\b(?:fn|struct|enum|union|const|static|type|trait|mod)\s+(\w+)")


def statements(text):
    """Top-level statements with the attribute lines above them. Bodies are skipped by indentation, as rustfmt writes them."""
    attributes, lines, at = [], text.split("\n"), 0
    while at < len(lines):
        line = lines[at]
        if line.startswith("#["):
            piece = [line]
            while "\n".join(piece).count("[") > "\n".join(piece).count("]"):
                at += 1
                piece.append(lines[at])
            attributes.append("\n".join(piece))
        elif re.match(r"(?:pub(?:\([^)]*\))? )?(?:use\b|mod \w+;|const (?!fn|unsafe)|static\b)|include!", line):
            piece = [line]
            while not piece[-1].rstrip().endswith(";"):
                at += 1
                piece.append(lines[at])
            yield attributes, "\n".join(piece)
            attributes = []
        elif line.strip() and not line.startswith("//"):
            attributes = []
        at += 1


def leaves(tree, prefix=()):
    """All (path, name, alias) of one use tree."""
    tree = tree.strip()
    brace = tree.find("{")
    if brace >= 0:
        head = [p for p in tree[:brace].split("::") if p.strip()]
        inner, depth, word = tree[brace + 1:tree.rindex("}")], 0, ""
        parts = []
        for c in inner:
            depth += (c == "{") - (c == "}")
            if c == "," and not depth:
                parts.append(word)
                word = ""
            else:
                word += c
        for part in [*parts, word]:
            if part.strip():
                yield from leaves(part, (*prefix, *(h.strip() for h in head)))
        return
    path, _, alias = tree.partition(" as ")
    words = [*prefix, *(p.strip() for p in path.split("::"))]
    if words[-1] == "self":
        words.pop()
    yield tuple(words[:-1]), words[-1], alias.strip() or None

def items(text):
    """(first line, last line, kind, name) of every top-level item, its attribute and comment lines included."""
    lines, at, start = text.split("\n"), 0, None
    while at < len(lines):
        line = lines[at]
        if not line.strip() or line.startswith("//!") or line.startswith("#!["):
            at, start = at + 1, None
            continue
        start = at if start is None else start
        if line.startswith("//"):
            at += 1
            continue
        if line.startswith("#["):
            piece = line
            while piece.count("[") > piece.count("]"):
                at += 1
                piece += lines[at]
            at += 1
            continue
        end = at
        while not (lines[end].rstrip().endswith(";") and (end == at or lines[end][:1] not in " }") or lines[end].startswith(("}", ")", "]"))
                   and lines[end].rstrip().endswith(("}", ";")) or end == at and line.rstrip().endswith("}")
                   or re.match(r"(?:pub(?:\([^)]*\))? )?(?:use|const|static|type)\b", line) and lines[end].rstrip().endswith(";")):
            end += 1
        found = re.match(r"(?:pub(?:\([^)]*\))? )?(?:async |unsafe |const (?=fn))*(\w+!?)\s*(\w*)", line)
        yield start, end, found[1], found[2]
        at, start = end + 1, None


def contract_items(text, asked):
    """A file that mixes contracts with composition: keep the items with a contract and those that they name, blank the rest.
    Every kept line stays at its line number."""
    lines = text.split("\n")
    parts = [(a, b, kind, name, "\n".join(lines[a:b + 1])) for a, b, kind, name in items(text)]
    code = {part: re.sub(r"//[^\n]*", "", part[4]) for part in parts}
    keep = {part for part in parts if part[2] != "use" and ("verus" in code[part] or part[3] in asked and part[2] != "impl"
                                                            or part[2] == "mod" and "cfg(test)" not in part[4] and part[4].endswith(";"))}
    while True:
        words = {w for part in keep for w in re.findall(r"\w+", code[part])}
        more = {part for part in parts if part not in keep and part[2] in ("fn", "struct", "enum", "const", "static", "type", "trait") and part[3] in words}
        if not more:
            break
        keep |= more
    for part in parts:
        a, b, kind, _, body = part
        if part in keep or "vstd" in body or re.search(r"^#\[cfg\(test\)\]", body, re.M):  # test code is not compiled, but controls use its lines as context
            continue
        line = ""
        if kind == "use" and "cfg(test)" not in body:
            found = re.search(r"^(pub(?:\([^)]*\))? )?use ([\s\S]*);", body, re.M)
            used = [leaf for leaf in leaves(re.sub(r"\s+", " ", found[2])) if leaf[1] == "*" or (leaf[2] or leaf[1]) in (words | asked if found[1] else words)]
            line = " ".join(f"{found[1] or ''}use {'::'.join((*w, n))}{f' as {alias}' if alias else ''};" for w, n, alias in used)
        lines[a:b + 1] = [line] + [""] * (b - a)
    return "\n".join(lines)


# Files of these crates that mix contracts with store or HTTP code which cannot compile in the proof build.
# Plain types of a mixed file that a crate above re-exports by name.
ABOVE = {"cma_platform": {"ModelRequest"}}
# Files without a contract that stay whole: they implement Serde for the types of a contract file, and no name shows that the file needs them.
WHOLE = {"cma_usage": ("completeness_contract/completeness_wire.rs",)}
MIXED = {"cma_platform": ("budget.rs", "budget/request_model.rs", "platform_service/sandbox_quotas.rs", "profile_authoring/skills.rs", "profiles/store/summaries.rs")}


class Tree:
    def __init__(self, files, root="lib.rs", clients=(), library=""):
        asked = set(re.findall(r"\w+", "\n".join([*clients, *(t for f, t in files.items() if f.endswith("_spec.rs"))])))
        asked |= ABOVE.get(library, set())
        self.mixed = {f: contract_items(files[f], asked) for f in MIXED.get(library, ()) if f in files}
        files = {**files, **self.mixed}
        self.files = files
        self.clients, self.library = clients, library
        self.modules, self.where, self.declared = {(): root}, {root: ()}, {}
        todo = [()]
        while todo:
            path = todo.pop()
            file = PurePosixPath(self.modules[path])
            self.declared[path] = []
            for attributes, text in statements(files[str(file)]):
                found = MOD.match(text)
                if not found or any("cfg(test)" in a or "cfg(all(test" in a for a in attributes):
                    continue
                name = found["name"]
                given = next((m[1] for a in attributes if (m := re.match(r'#\[path = "([^"]+)"\]', a))), None)
                owner = file.name in ("mod.rs", "lib.rs", "main.rs")
                if given:
                    options = [file.parent / given]
                else:
                    base = file.parent if owner else file.with_suffix("")
                    options = [base / f"{name}.rs", base / name / "mod.rs"]
                child = next((str(o) for o in options if str(o) in files), None)
                if child is None:
                    raise ValueError(f"{file}: no file for module {name}")
                self.modules[(*path, name)] = child
                self.where[child] = (*path, name)
                self.declared[path].append((name, attributes, text))
                todo.append((*path, name))
        self.proof = {p for p, f in self.modules.items() if p and ("verus_spec(" in files[f] or PROOF_TYPE.search(files[f]))}
        self.kept = {p[:n] for p in self.proof for n in range(len(p) + 1)}
        self.taken = {}
        # A contract file keeps all its own module lines, so those children stay, whole or reduced.
        for path in list(self.proof):
            self.kept |= {(*path, name) for name, _, _ in self.declared[path]}
        for path, file in self.modules.items():
            if file in WHOLE.get(library, ()):
                self.whole(path)
        for path in [*self.proof, None]:
            for words, name, _ in self.outside(path):
                for target in ((*words, name), words):
                    if target in self.modules:
                        self.kept |= {target[:n] for n in range(len(target) + 1)}
                        break

    def outside(self, path):
        """Every crate-local path that the text of one file names. None stands for the independent clients."""
        if path is None:
            path, body, start = (), "\n".join(self.clients), self.library
        else:
            # The included specification files read names as well. They belong to the same module.
            whole, source = self.text(path), self.files[self.modules[path]]
            body, start = source.split("#[cfg(test)]\nmod tests {")[0] + whole[len(source):], "crate|super|self"
        body = re.sub(r"//[^\n]*", "", body)
        if not start:
            return
        if start != self.library:
            for tree in re.findall(r"^\s*(?:pub(?:\([^)]*\))? )?use ([^;]*);", body, re.M):
                for words, name, alias in leaves(re.sub(r"\s+", " ", tree)):
                    if words and (*path, words[0]) in self.modules:
                        yield (*path, *words), name, alias
        imported = self.imported_modules(path, body) if start != self.library else {}
        for child, name in set(re.findall(r"(?<![\w:])(\w+)::(\w+)", body)) if start != self.library else ():
            if (*path, child) in self.modules:
                yield (*path, child), name, None
            elif child in imported:  # a module that the file imports is read through its short name
                yield imported[child], name, None
        for found in re.finditer(rf"(?<![\w:])(?:{start})::", body):
            rest, depth, end = body[found.start():], 0, 0
            for end, c in enumerate(rest):
                if not (c.isalnum() or c in "_:{},*" or c.isspace() and depth) or (c == "}" and not depth) or (c == "," and not depth):
                    break
                depth += (c == "{") - (c == "}")
                if c == "}" and not depth:
                    end += 1
                    break
            for words, name, alias in leaves(re.sub(r"\s+", " ", rest[:end]).strip(": ")):
                words, base = list(words), list(path)
                if words[:1] in (["crate"], [self.library]):
                    base, words = [], words[1:]
                while words and words[0] in ("self", "super"):
                    if words.pop(0) == "super":
                        base = base[:-1]
                yield (*base, *words), name, alias

    def imported_modules(self, path, body):
        """Short name and path of each module of this crate that a file imports."""
        found = {}
        for tree in re.findall(r"^\s*(?:pub(?:\([^)]*\))? )?use ([^;]*);", body, re.M):
            for words, name, alias in leaves(re.sub(r"\s+", " ", tree)):
                words, base = list(words), list(path)
                if words[:1] == ["crate"]:
                    base, words = [], words[1:]
                while words and words[0] in ("self", "super"):
                    if words.pop(0) == "super":
                        base = base[:-1]
                if (*base, *words, name) in self.modules:
                    found[alias or name] = (*base, *words, name)
        return found

    def own(self, path):
        """The names that the unreduced text of a module declares or imports."""
        text = self.files[self.modules[path]].split("#[cfg(test)]\nmod tests {")[0]
        found = set(re.findall(r"^(?:pub(?:\([^)]*\))? )?(?:async |const )?(?:fn|struct|enum|const|static|type|trait) (\w+)", text, re.M))
        for attributes, line in statements(text):
            if re.match(r"(?:pub(?:\([^)]*\))? )?use ", line) and not any("cfg(test)" in a for a in attributes):
                found |= {alias or name for _, name, alias in leaves(re.sub(r"\s+", " ", re.sub(r"^.*?use |;$", "", line, flags=re.S)))}
        return found - {"*"}

    def needs(self):
        """(reader, module, name) for each name that proof files and clients read from a module of this crate."""
        for path in [*self.proof, None]:
            for words, name, _ in self.outside(path):
                if name == "*" and path is not None and words in self.modules and words not in self.proof:
                    used = set(re.findall(r"\w+", re.sub(r"//[^\n]*", "", self.files[self.modules[path]])))
                    for name in sorted(used & self.own(words)):
                        yield path, words, name
                    continue
                if name in ("crate", "super", "self", "*", ""):
                    continue
                while words and words not in self.modules:  # an enum variant or an associated function
                    words, name = words[:-1], words[-1]
                yield path, words, name

    def missing(self):
        """Names that proof files read and the reduced tree does not offer."""
        found = set()
        for path, words, name in self.needs():
            if (*words, name) in self.kept:
                continue
            if words not in self.kept:
                found.add(f"{self.modules.get(path, 'a client')} needs module {'::'.join(words)}")
            elif name not in self.names[words]:
                found.add(f"{self.modules.get(path, 'a client')} needs {'::'.join((*words, name))}")
        return sorted(found)

    def complete(self):
        """Keep whole the local modules that define a type which proof files read, until nothing is missing or nothing helps."""
        while True:
            out, before = self.skeletons(), len(self.proof) + len(self.taken)
            for line in self.missing():
                words = tuple(line.split(" needs ")[1].removeprefix("module ").split("::"))
                if "module " in line:
                    if words in self.modules:
                        self.whole(words)
                    continue
                path, name = words[:-1], words[-1]
                source = self.files[self.modules[path]]
                block = re.search(rf"^(?:#\[[^\n]*\n)*(?:pub(?:\([^)]*\))? )?(?:struct|enum|type|fn|async fn|trait|const fn|static) {name}\b[\s\S]*?(?:;\n|^\}}\n)", source, re.M)
                if block and path == ():
                    self.taken[name] = block[0]
                    continue
                if block:
                    self.whole(path)
                    continue
                for _, text in statements(source):
                    found = re.match(r"(?:pub(?:\([^)]*\))? )?use (.*);$", text, re.S)
                    for inner, item, alias in leaves(re.sub(r"\s+", " ", found[1])) if found else ():
                        target = self.resolve(path, inner) if inner else None
                        if (alias or item) == name and target in self.modules and target not in self.proof and target:
                            self.whole(target)
            if len(self.proof) + len(self.taken) == before:
                return out

    def whole(self, path):
        todo = [path]
        while todo:
            path = todo.pop()
            self.proof.add(path)
            self.kept |= {path[:n] for n in range(len(path) + 1)} | {(*path, name) for name, _, _ in self.declared[path]}

    def resolve(self, path, words):
        words = list(words)
        if words[:1] == ["crate"]:
            return tuple(words[1:])
        base = list(path)
        while words and words[0] in ("self", "super"):
            if words.pop(0) == "super":
                base.pop()
        if words and (*base, words[0]) not in self.modules and tuple(base) == tuple(path) and words[0] not in self.names.get(path, {}):
            return None
        return (*base, *words)

    def text(self, path):
        """The source of a module with the specification files that it includes."""
        file = PurePosixPath(self.modules[path])
        body = self.files[str(file)]
        for name in re.findall(r'include!\("([^"]+)"\)', body):
            body += self.files.get(str(file.parent / name), "")
        return body

    def visible(self, path):
        """The names that a glob import of a module brings. A proof file also has private names, which it does not bring."""
        names = self.names.get(path, {})
        if path not in self.proof:
            return names
        text = self.text(path)
        shown = set(PUBLIC.findall(text))
        for tree in re.findall(r"^\s*pub(?:\([^)]*\))? use ([^;]*);", text, re.M):
            for words, name, alias in leaves(re.sub(r"\s+", " ", tree)):
                target = self.resolve(path, words) if name == "*" and words else None
                shown |= set(self.visible(target)) if target in self.modules and target != path else {alias or name}
        return {name: None for name in names if name in shown}

    def skeletons(self):
        frames = self.kept - self.proof
        asked = {}
        for _, words, name in self.needs():
            asked.setdefault(words, set()).add(name)
        self.names = {p: {} for p in self.kept}
        for path in self.proof:
            self.names[path] = {name: None for name in ITEM.findall(self.text(path))}
            for attributes, text in statements(self.files[self.modules[path]]):
                if re.match(r"(?:pub(?:\([^)]*\))? )?use", text):
                    for words, name, alias in leaves(re.sub(r"\s+", " ", re.sub(r"^.*?use |;$", "", text, flags=re.S))):
                        self.names[path][alias or name] = None
                        if name == "*" and (*path, *words) in self.modules:
                            source = self.text((*path, *words)) if (*path, *words) in self.proof else ""
                            self.names[path].update(dict.fromkeys(ITEM.findall(source)))
        wanted = set()
        for path in self.proof:
            body = self.files[self.modules[path]]
            wanted |= set(re.findall(r"\b[A-Z][A-Z0-9_]+\b", body))
        constants = {}
        for path in frames:
            for _, text in statements(self.files[self.modules[path]]):
                if found := re.match(r"(?:pub(?:\([^)]*\))? )?const (\w+)", text):
                    constants.setdefault(found[1], set()).update(re.findall(r"\b[A-Z][A-Z0-9_]+\b", text.partition("=")[2]))
        todo = list(wanted)
        while todo:
            more = constants.get(todo.pop(), set()) - wanted
            wanted |= more
            todo += more
        lines = {}
        for path in frames:
            out = [line for line in self.files[self.modules[path]].split("\n") if line.startswith("#![")]
            for name, attributes, text in self.declared[path]:
                if (*path, name) in self.kept:
                    out += [a for a in attributes if a.startswith("#[path")] + [text]
                    self.names[path][name] = None
            for attributes, text in statements(self.files[self.modules[path]]):
                constant = re.match(r"(?:pub(?:\([^)]*\))? )?const (\w+)", text)
                if constant and constant[1] in wanted and re.fullmatch(r"[\w\s*+/<>()|&:\"'.,-]*;", text.partition("=")[2]) and not re.search(r"\bnew\(|_new\b", text):
                    out += [a for a in attributes if "verus" in a] + [text]
                    self.names[path][constant[1]] = None
                    for _, line in statements(self.files[self.modules[path]]):  # the standard types that the constant names
                        if tree := re.match(r"use ((?:std|core)::.*);$", line, re.S):
                            for words, name, alias in leaves(re.sub(r"\s+", " ", tree[1])):
                                if (alias or name) in re.findall(r"\w+", text) and (alias or name) not in self.names[path]:
                                    out.append(f"#[allow(unused_imports)]\nuse {'::'.join((*words, name))}{f' as {alias}' if alias else ''};")
                                    self.names[path][alias or name] = None
                elif text.startswith("include!") or "vstd" in text:
                    out += [*attributes, text]
                    if text.startswith("include!"):  # its own exports and specifications are names of this module
                        added = self.files.get(str(PurePosixPath(self.modules[path]).parent / re.search(r'"([^"]+)"', text)[1]), "")
                        self.names[path].update(dict.fromkeys(ITEM.findall(added)))
                        for tree in re.findall(r"^\s*(?:pub(?:\([^)]*\))? )?use ([^;]*);", added, re.M):
                            for words, name, alias in leaves(re.sub(r"\s+", " ", tree)):
                                shown = self.visible(self.resolve(path, words) or (*path, *words)) if name == "*" else {alias or name: None}
                                self.names[path].update(dict.fromkeys(shown))
            if path == ():
                if not any("proc_macro_hygiene" in line for line in out):
                    out.insert(0, "#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]")
                out += self.taken.values()
                self.names[path].update(dict.fromkeys(self.taken))
            lines[path] = out
        # A frame can import a module of another crate and then re-export names through that short name.
        other = {path: {} for path in frames}
        for path in frames:
            for _, text in statements(self.files[self.modules[path]]):
                if found := re.match(r"(?:pub(?:\([^)]*\))? )?use (.*);$", text, re.S):
                    for words, name, alias in leaves(re.sub(r"\s+", " ", found[1])):
                        if words and name != "*" and words[0] not in ("crate", "self", "super") and (*path, words[0]) not in self.modules:
                            other[path][alias or name] = (*words, name)
        twins = set()
        changed = True
        while changed:
            changed = False
            for path in sorted(frames):
                for attributes, text in statements(self.files[self.modules[path]]):
                    found = re.match(r"(?P<vis>pub(?:\([^)]*\))? )?use (?P<tree>.*);$", text, re.S)
                    if not found or "vstd" in text or any("cfg(test)" in a for a in attributes):
                        continue
                    for words, name, alias in leaves(re.sub(r"\s+", " ", found["tree"])):
                        shown = alias or name
                        if words and words[0] in other[path]:
                            words = (*other[path][words[0]], *words[1:])
                            if shown in asked.get(path, ()) and shown not in self.names[path]:
                                lines[path].append(f"#[allow(unused_imports)]\n{found['vis'] or ''}use {'::'.join((*words, name))}"
                                                   f"{f' as {alias}' if alias else ''};")
                                self.names[path][shown] = None
                                changed = True
                            continue
                        target = self.resolve(path, words) if words else path
                        if (target is None and words and shown in asked.get(path, ()) and shown not in self.names[path]
                                and words[0] not in ("crate", "self", "super") and (*path, words[0]) not in self.modules
                                and words[0] not in self.names[path]):
                            lines[path].append(f"#[allow(unused_imports)]\n{found['vis'] or ''}use {'::'.join((*words, name))}"
                                               f"{f' as {alias}' if alias else ''};")
                            self.names[path][shown] = None
                            changed = True
                            continue
                        # A module and a function may share one name: `mod legacy_write; pub use legacy_write::{legacy_write}`.
                        twin = words and (*path, shown) in self.modules and target in self.proof and (path, shown) not in twins
                        if target is None or target not in self.kept or shown in self.names[path] and name != "*" and not twin:
                            continue
                        if name == "*":
                            line = f"{found['vis'] or ''}use crate::{'::'.join((*target, '*'))};"
                            new = {n: None for n in self.visible(target) if n not in self.names[path]}
                            if not new:
                                continue
                        elif name in self.names[target]:
                            line = f"{found['vis'] or ''}use crate::{'::'.join((*target, name))}{f' as {alias}' if alias else ''};"
                            new = {shown: None}
                        else:
                            continue
                        line = "#[allow(unused_imports)]\n" + line
                        if line not in lines[path]:
                            lines[path].append(line)
                        self.names[path] = {**new, **self.names[path]}
                        twins.add((path, shown))
                        changed = True
        return self.mixed | {self.modules[path]: "// Module lines, proof re-exports and constants only.\n" + "\n".join(sorted(lines[path], key=lambda l: not l.startswith("#!["))) + "\n"
                for path in frames}


# Crates whose composition code cannot compile in the proof build: it reaches the proved libraries a second time through unproved ones.
REDUCED = {"cma-core-store", "cma-access", "cma-usage", "cma-platform", "cma-trigger"}
ACTIVE = set()


def reduce_runs(engine, report=None):
    """Let each Verus call on such a crate see its proof modules only, also when the crate is a dependency."""
    original = engine.run

    def run(work, *args, **kwargs):
        crate = Path(work)
        if crate.name not in REDUCED or crate in ACTIVE or not (crate / "src/lib.rs").is_file():
            return original(work, *args, **kwargs)
        with proof_modules(crate / "src", (report if report is not None else {}).setdefault(crate.name, {}), crate.name.replace("-", "_")):
            return original(work, *args, **kwargs)

    engine.run = run


@contextmanager
def proof_modules(source, report=None, library=""):
    """Reduce the composition files of one crate in place for the length of the block."""
    files = {str(p.relative_to(source)): p.read_text() for p in source.rglob("*.rs")}
    formal = source.parent / "formal"
    tree = Tree(files, clients=[p.read_text() for folder in ("client", "standalone") for p in sorted((formal / folder).rglob("*.rs"))],
                library=library)
    changed = tree.complete()
    if tree.missing():
        print("names outside the proof modules:", *tree.missing(), sep="\n  ", flush=True)
    if report is not None:
        report.update({"proof_files": sorted(tree.modules[p] for p in tree.proof), "reduced_files": sorted(changed),
                       "contract_files_outside_the_tree": sorted(
                           f for f, text in files.items() if "verus_spec(" in text and f not in tree.where)})
    ACTIVE.add(source.parent)
    try:
        for name, text in changed.items():
            (source / name).write_text(text)
        yield tree
    finally:
        ACTIVE.discard(source.parent)
        for name in changed:
            (source / name).write_text(files[name])
'''
UNITS = r'''"""Small proof roots for crates whose rule modules stand between code that Verus does not read.

Each unit copies the exact rule files and clients of the source commit. Nothing in them is changed.
Types from other crates are the original enum declarations, taken from the same commit.
"""
from dataclasses import dataclass, field
from pathlib import Path
import re
import shutil
from tempfile import TemporaryDirectory

FLAGS = ["--edition", "2021", "--crate-type", "lib", "--num-threads", "2", "--triggers-mode", "silent"]
FEATURE = "#![feature(proc_macro_hygiene)]\n"
HYGIENE = ["--", "-Zcrate-attr=feature(proc_macro_hygiene)"]
GHOST = "#[cfg(verus_keep_ghost)]\nuse vstd::prelude::*;\n"


@dataclass(frozen=True)
class Unit:
    name: str
    files: tuple                     # rule files below src/
    root: str                        # text of src/root.rs, or "" to take `producer`
    clients: tuple = ()
    library: str = ""                # crate name the clients import; empty if they include the rule file themselves
    prepare: object = None           # writes and exports the types of other crates, returns the arguments
    producer: str = ""               # a committed root below the crate
    embedded: str = ""               # the specification file that holds the client
    extra: tuple = field(default=())


def spec(path):
    return path.removesuffix(".rs") + "_spec.rs"


def enum(package, path, name):
    """The original declaration. A type that the product does not show to Verus gets the annotation here, nothing else."""
    source = (package / path).read_text()
    end = source.index(f"pub enum {name}")
    start = source.rindex("\n\n", 0, end) + 2
    text = source[start:source.index("\n}", end) + 2] + "\n"
    text = "".join(line + "\n" for line in text.splitlines() if not line.startswith("//"))
    return text if "verus_verify" in text else "#[cfg_attr(verus_keep_ghost, verus_verify)]\n" + text


def exported(name, root):
    return ["--crate-name", name, "--compile", "--export", f"{name}.vir", root]


def imported(name):
    return ["--extern", f"{name}=lib{name}.rlib", "--import", f"{name}={name}.vir"]


def consent_types(engine, crate, work):
    for path, name, module in (
        ("cma-types/src/resource_access/context.rs", "CredentialSource", "resource_access"),
        ("cma-types/src/operation_keys.rs", "OutboxStatus", "status"),
        ("cma-kit-mongo/src/transactions/rules.rs", "CommitResolution", "transactions"),
    ):
        (work / f"src/{module}.rs").write_text("use vstd::prelude::*;\nuse std::time::SystemTime;\n" + enum(crate.parent, path, name))
    return []


def maintenance_types(engine, crate, work):
    domain = "cma-sandbox-domain/src"
    (work / "domain.rs").write_text(GHOST + enum(crate.parent, f"{domain}/execution_phase.rs", "OpExecPhase")
                                    + "pub mod lease {\npub use crate::OpExecPhase;\n" + GHOST
                                    + enum(crate.parent, f"{domain}/lease.rs", "MajorOpKind") + "}\n")
    engine.run(work, [*FLAGS, *exported("cma_sandbox_domain", "domain.rs")])
    facade = (crate.parent / "layer2-core/src/sandbox/lifecycle/mod.rs").read_text()
    if "pub use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};" not in facade:
        raise ValueError("The lifecycle re-export changed")
    (work / "layer2.rs").write_text("pub mod sandbox { pub mod lifecycle {"
                                    "pub use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase}; } }\n")
    engine.run(work, [*FLAGS, *imported("cma_sandbox_domain"), *exported("layer2_core", "layer2.rs")])
    for name in ("revive_acquisition.rs", "revive_acquisition_spec.rs"):
        shutil.copyfile(crate.parent / "cma-sandbox-ops/src" / name, work / name)
    (work / "ops.rs").write_text(FEATURE + "pub mod revive_acquisition;\n")
    engine.run(work, [*FLAGS, *imported("cma_sandbox_domain"), *exported("cma_sandbox_ops", "ops.rs")])
    return ["-L", "dependency=.", *imported("cma_sandbox_domain"), *imported("layer2_core"), *imported("cma_sandbox_ops")]


def attachment_types(engine, crate, work):
    (work / "layer2.rs").write_text(
        FEATURE + "pub mod sandbox {\n" + GHOST
        + enum(crate.parent, "cma-conversation-types/src/sandbox/agent_operation.rs", "AgentOperationKind")
        + enum(crate.parent, "layer2-core/src/sandbox/store/open_send_rules.rs", "AgentOperationDelivery")
        + "pub mod lifecycle {\n" + GHOST
        + enum(crate.parent, "cma-sandbox-domain/src/lease.rs", "MajorOpKind")
        + enum(crate.parent, "cma-sandbox-domain/src/execution_phase.rs", "OpExecPhase") + "}\n}\n")
    engine.run(work, [*FLAGS, *exported("layer2_core", "layer2.rs")])
    return imported("layer2_core")


def recovery_types(engine, crate, work):
    (work / "src/operations.rs").write_text(
        GHOST + enum(crate.parent, "cma-conversation-types/src/sandbox/agent_operation.rs", "AgentOperationKind")
        + enum(crate.parent, "layer2-core/src/sandbox/store/open_send_rules.rs", "AgentOperationDelivery"))
    return []


def single(path, client, name=None):
    return Unit(path, (path,), f'#[path = "{path}"]\nmod rules;\n', (client,) if client else (),
                embedded="" if client else spec(path))


CONSENT = {
    "approval_consent_policy": "agent_access/approval_consent_policy.rs",
    "consent_chain": "store/agent_access_requests/consent_chain.rs",
    "custody_policy": "store/outbox_debts/worker/custody_policy.rs",
    "expiry_policy": "store/outbox_debts/worker/expiry_policy.rs",
}
ATTACHMENT = {
    "recording_rules": "sandbox/agent_worker/startup_support/recording_rules.rs",
    "reopen_rules": "sandbox/worker/lifecycle/reopen_rules.rs",
}


def modules(table):
    return "".join(f'#[path = "{path}"]\npub mod {name};\n' for name, path in table.items())


UNITS = {
    "cma": (
        single("sandbox/lifecycle_diagnostics/rules.rs", "lifecycle_diagnostics.rs"),
        single("store/retained_choice_warning/rules.rs", "retained_choice_warning.rs"),
        single("sandbox/live_agents/recovery/selection.rs", None),
        Unit("consent and custody", tuple(CONSENT.values()),
             "extern crate self as layer2_core;\nextern crate self as cma_kit_mongo;\npub mod resource_access;\n"
             "pub mod transactions;\nmod status;\npub use status::OutboxStatus;\n" + modules(CONSENT),
             ("blocked_decisions.rs",), "cma", consent_types),
        Unit("maintenance", (
            "agent_manager/takeover/startup_rules.rs",
            "sandbox/agent_worker/startup_support/settings_rules.rs",
            "sandbox/credential/maintenance_rules.rs",
            "store/work_schema/credential_maintenance/renewal/wake_revision_rules.rs",
        ), "", ("maintenance_decisions.rs",), "maintenance_producer", maintenance_types, "formal/maintenance_producer.rs"),
        Unit("retained attachment", tuple(ATTACHMENT.values()), modules(ATTACHMENT),
             ("retained_attachment_recording.rs", "retained_reopen_choices.rs"), "retained_attachment_producer", attachment_types),
        Unit("stale turn evidence", ("store/stale_turns/evidence/rules.rs",),
             "pub mod store { pub mod stale_turns { pub mod evidence { pub mod rules; } } }\n", ("stale_turn_evidence.rs",), "cma"),
    ),
    "layer3-adapter": (
        Unit("attachment handshake", ("hosted/acp_handshake_rules.rs",),
             '#[path = "hosted/acp_handshake_rules.rs"]\npub mod rules;\n', ("acp_handshake.rs",), "layer3_adapter"),
        Unit("loaded choices", ("hosted/acp_choice_refusal.rs", "hosted/acp_loaded_choices/rules.rs"),
             '#[path = "hosted/acp_choice_refusal.rs"]\nmod acp_choice_refusal;\n'
             '#[path = "hosted/acp_loaded_choices/rules.rs"]\npub mod rules;\n', ("acp_loaded_choices.rs",), "layer3_adapter"),
        Unit("settings", ("hosted/acp_settings_rules.rs",),
             '#[path = "hosted/acp_settings_rules.rs"]\npub mod acp_settings_rules;\n', ("acp_settings.rs",), "layer3_adapter"),
        Unit("prompt permission", ("prompt_permission.rs",), "pub mod prompt_permission;\n", ("prompt_permission.rs",), "layer3_adapter"),
        single("hosted/acp_choice_refusal.rs", "acp_choice_refusal.rs"),
        single("hosted/retained_metadata_receipt.rs", "retained_metadata_receipt.rs"),
        single("hosted/retained_output_identity.rs", "retained_output_identity.rs"),
    ),
    "layer2-core": (
        Unit("retained operation recovery", ("sandbox/retained_operation_recovery.rs",),
             "pub mod operations;\npub mod sandbox {\n"
             "pub use crate::operations::{AgentOperationDelivery, AgentOperationKind};\nmod retained_operation_recovery;\n}\n",
             prepare=recovery_types, embedded="sandbox/retained_operation_recovery_spec.rs"),
    ),
}
# Two rules of one receipt, registered by their patches and one unmarked assertion of the client.
UNMARKED = {
    "layer3-adapter": {
        f"retained-metadata-{part}": ("retained_metadata_receipt.rs", "empty_receipt_rule", "allows_empty_receipt", "    assert(allowed <==> (")
        for part in ("call", "kind")
    },
}


def registrations(crate, units, assertions, planned):
    """{control key: (unit, client, line, predicate, function)}; every patch needs one body and one definition registration."""
    unmarked = UNMARKED.get(crate.name, {})
    found = {}
    for unit in units:
        for client in unit.clients:
            path = crate / "formal/client" / client
            text = path.read_text()
            claims = assertions(path) if "// checks " in text else {}
            rows = [(key, claim.line, claim.predicate, None) for key, claim in claims.items()]
            for key, (name, predicate, function, start) in unmarked.items():
                if name == client:
                    line, = (i for i, row in enumerate(text.splitlines(), 1) if row.startswith(start))
                    rows.append((key, line, predicate, function))
            for key, line, predicate, function in rows:
                if key in found:
                    raise ValueError(f"Registered twice: {key}")
                found[key] = unit, client, line, predicate, function
    wanted = {f"negative/{key}-{kind}.patch" for key in found for kind in ("body", "definition")}
    if wanted != set(planned):
        raise ValueError(f"Control registration differs from the patches: {sorted(wanted ^ set(planned))}")
    return found


def statement_site(text, predicate):
    """The one line of the statement and the function right below it."""
    lines = text.splitlines()
    sites = [i for i, line in enumerate(lines) if re.search(rf"\bensures {re.escape(predicate)}\(", line)]
    if len(sites) != 1:
        raise ValueError(f"{predicate} has {len(sites)} statements")
    name = next(match[1] for line in lines[sites[0]:] if (match := re.match(r"(?:pub(?:\([^)]*\))? )?(?:const )?fn (\w+)", line)))
    return sites[0] + 1, name


def interior(text, symbol):
    lines = text.splitlines()
    start, = (i for i, line in enumerate(lines) if re.match(
        rf"(?:pub(?:\([^)]*\))? )?(?:const )?(?:(?:open |closed )?spec )?fn {re.escape(symbol)}[(<]", line))
    opening = next(i for i in range(start, len(lines)) if lines[i].endswith("{"))
    return opening + 2, lines.index("}", opening + 1)


def run_unit(replay, engine, mutate, crate, unit, claims, positive):
    with TemporaryDirectory(prefix="unit-") as directory:
        work = Path(directory)
        copies = [*(f"src/{path}" for path in unit.files), *(f"src/{spec(path)}" for path in unit.files),
                  *(f"formal/client/{name}" for name in unit.clients), *([unit.producer] if unit.producer else [])]
        for path in copies:
            origin = crate / path
            if not origin.is_file() or origin.resolve() != origin:
                raise ValueError(f"Missing proof input: {path}")
            (work / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(origin, work / path)
        before = {path: (work / path).read_bytes() for path in copies}
        arguments = unit.prepare(engine, crate, work) if unit.prepare else []
        root = unit.producer or "src/root.rs"
        if not unit.producer:
            (work / root).write_text(FEATURE + unit.root)
        prefix = "formal/../src" if unit.producer else "src"
        library = unit.library or "unit_producer"
        produce = [*FLAGS, *arguments, *exported(library, root)]
        linked = {}
        for client in unit.clients:
            if unit.library:
                path = Path(root).with_name(f"linked_{client}")
                (work / path).write_text((work / root).read_text() + f"\nextern crate self as {library};\n"
                                         f'#[path = "{"client" if unit.producer else "../formal/client"}/{client}"]\nmod independent;\n')
                shown = f"formal/client/{client}" if unit.producer else f"src/../formal/client/{client}"
                linked[client] = [*FLAGS, *arguments, str(path)], shown
            else:
                shown = f"formal/client/{client}"
                if "feature(proc_macro_hygiene)" in (work / shown).read_text():
                    linked[client] = [*FLAGS, *arguments, shown], shown
                else:
                    (work / f"client_{client}").write_text(f'{FEATURE}#[path = "{shown}"]\nmod independent;\n')
                    linked[client] = [*FLAGS, *arguments, f"client_{client}"], shown

        def good():
            result = engine.run(work, produce)["verification-results"]
            entry = {"file": unit.name, "target": "rule modules", "sources": list(unit.files), "verification_results": result}
            if unit.embedded:
                entry["embedded_client"] = unit.embedded
            rows = [("producer", entry)]
            for client in unit.clients:
                command = [*FLAGS, *arguments, *imported(library), f"formal/client/{client}", *HYGIENE] if unit.library else linked[client][0]
                rows.append(("client", {"file": f"formal/client/{client}", "target": "rule modules",
                                        "verification_results": engine.run(work, command)["verification-results"]}))
                if unit.library:
                    rows.append(("linked", {"target": f"{unit.name}: {client}",
                                            "verification_results": engine.run(work, linked[client][0])["verification-results"]}))
            return rows

        rows = good()
        if positive:
            for kind, entry in rows:
                {"producer": replay.producers, "client": replay.clients, "linked": replay.linked_clients}[kind].append(entry)
                print(kind, entry, flush=True)
        for rel in claims:
            key, _, kind = Path(rel).stem.rpartition("-")
            _, client, line, predicate, function = replay.unit_claims[key]
            with replay.stage("control", rel):
                patch = crate / "formal" / rel
                head = re.fullmatch(r"--- a/src/(\S+)", patch.read_text().splitlines()[0])
                allowed = unit.files if kind == "body" else tuple(map(spec, unit.files))
                if not head or head[1] not in allowed:
                    raise ValueError(f"{patch.name} is outside its rule files")
                path = work / "src" / head[1]
                text = path.read_text()
                if kind == "body":
                    site, name = statement_site(text, predicate)
                    if function and function != name:
                        raise ValueError(f"{predicate} belongs to {name}, not {function}")
                    command, expected = [*FLAGS, *arguments, root], ("postcondition not satisfied", {(f"{prefix}/{head[1]}", site)})
                else:
                    name, (command, shown) = predicate, linked[client]
                    expected = "assertion failed", {(shown, line)}
                path.write_text(mutate(patch, text, head[1], {interior(text, name)}))
                try:
                    engine.run(work, command, expected)
                finally:
                    path.write_text(text)
                replay.controls.append(rel)
                print("control refused", rel, sorted(expected[1]), flush=True)
        if any((work / path).read_bytes() != data for path, data in before.items()):
            raise ValueError("A proof input was not restored")
        if claims:
            good()


def run_units(replay, engine, assertions, mutate, crate, every_source=True):
    """`every_source`: the units hold all rule files and all controls of the crate."""
    units = UNITS[crate.name]
    planned = replay.planned_controls if every_source else []
    replay.unit_claims = registrations(crate, units, assertions, replay.registered if every_source else [])
    if every_source:
        found = {str(path.relative_to(crate / "src")) for path in (crate / "src").rglob("*.rs")
                 if not path.name.endswith("_spec.rs") and re.search(r"verus_spec\(", path.read_text())}
        held = {path for unit in units for path in unit.files}
        clients = {path.name for path in (crate / "formal/client").rglob("*.rs")}
        if found != held or clients != {name for unit in units for name in unit.clients}:
            raise ValueError(f"The rule files or clients changed: {sorted(found ^ held)} {sorted(clients)}")
        replay.scope = "registered-rule-modules"
        replay.producer_sources = sorted(f"api/crates/{crate.name}/src/{path}" for path in held)
    for unit in units:
        claims = [rel for rel in planned if replay.unit_claims[Path(rel).stem.rpartition("-")[0]][0] is unit]
        if claims or replay.args.shard == 0:
            with replay.stage("rule modules", unit.name):
                run_unit(replay, engine, mutate, crate, unit, claims, True)
'''
import argparse, copy, hashlib, json, re, runpy, subprocess, sys, types
from contextlib import contextmanager
from dataclasses import replace
from functools import cache
from pathlib import Path
from tempfile import TemporaryDirectory

parser = argparse.ArgumentParser()
parser.add_argument("crate")
for name in ("source", "checker"):
    parser.add_argument("--" + name, required=True)
parser.add_argument("--result", type=Path, required=True)
parser.add_argument("--shard", type=int, default=0)
parser.add_argument("--shards", type=int, default=1)
parser.add_argument("--cma-expression-attributes", action="store_true",
                    help="enable the verifier's expression attributes on older CMA snapshots")
args = parser.parse_args()


def git(*words):
    return subprocess.check_output(["git", "--no-replace-objects", *words], text=True).strip()


root = Path(git("rev-parse", "--show-toplevel"))
skill = ".agents/skills/verify"


def exact():
    if git("rev-parse", "HEAD") != args.source:
        raise SystemExit("HEAD must be the exact requested product commit")
    git("diff", "--exit-code", args.source, "--", ".", f":(exclude){skill}")
    git("diff", "--exit-code", args.checker, "--", skill)


LIMIT = 4 * 3600
limited = subprocess.run


def patient(*words, **options):
    """This crate builds longer than the limits of the checker. Only the time changes, no check."""
    if options.get("timeout"):
        options["timeout"] = max(options["timeout"], LIMIT)
    return limited(*words, **options)


subprocess.run = patient
exact()
sys.path.insert(0, str(root / skill / "lib"))
import inventory as joined
import inventory_decisions as typed_calls
import proof_engine as engine
import audit as source_audit
from audit import WRAPPER, audit, check_body, core_edges, local_calls
from baseline import Baseline, serialized
from context import Checkout
from generate import source_marker
from refusals import Refusal


proof_driver = None
if args.crate == "layer2-core":
    proof_driver = runpy.run_path(str(Path(__file__).with_name("replay-registered-proofs.py")))
    pause_specs = root / "api/crates/layer2-core/src/sandbox/store/memory/transactions"
    if all((pause_specs / name).is_file() for name in ("pause_authority_spec.rs", "pause_marker_spec.rs")):
        import cargo_inputs
        proof_driver["bind_layer2_proof_dependencies"](cargo_inputs)


proofroot = types.ModuleType("proofroot")
exec(PROOFROOT, proofroot.__dict__)
reduced_crates = {}

if args.cma_expression_attributes:
    strict_run = engine.run

    def run_with_cma_expression_attributes(work, params, *words, **options):
        if ("--crate-name" in params and params[params.index("--crate-name") + 1] == "cma"
                and "src/main.rs" in params
                and "feature(proc_macro_hygiene)" not in (Path(work) / "src/main.rs").read_text()):
            separator = [] if "--" in params else ["--"]
            params = [*params, *separator, "-Zcrate-attr=feature(proc_macro_hygiene)"]
        return strict_run(work, params, *words, **options)

    engine.run = run_with_cma_expression_attributes

proofroot.reduce_runs(engine, reduced_crates)
refused_contracts = []
strict_conditions, strict_items = joined.conditions, joined.vir_items


# The pinned THIR body is a tree. A struct update consumes its original
# record through FruInfo.base, just as field expressions consume their values.
# Keep the existing uniqueness and bounds checks over the additional operand.
operand_pattern = typed_calls.THIR_OPERAND
if "|index):" not in operand_pattern.pattern:
    raise ValueError("The pinned THIR operand syntax changed")
typed_calls.THIR_OPERAND = re.compile(
    operand_pattern.pattern.replace("|index):", "|index|base):", 1), operand_pattern.flags)


strict_resolve = typed_calls.TypedBody.resolve


def resolve_call_adjustment(body, operand, kinds, wrappers):
    kind, record = strict_resolve(body, operand, kinds, wrappers)
    if (wrappers == {"Scope", "Borrow", "Deref"} and kind == "PointerCoercion"
            and typed_calls.property_value(record, 16, "cast") == "Unsize"
            and typed_calls.property_value(record, 16, "is_from_as_cast") == "false"):
        # The compiler puts the call inside an implicit Unsize when, for
        # example, Box::pin feeds a concrete Future into a dyn Future slot.
        # The operand is already accounted for by complete_expressions.
        # Resolve the call's own identity and retain every dispatch check.
        return strict_resolve(body, typed_calls.property_value(record, 16, "source"),
                              kinds, wrappers)
    return kind, record


typed_calls.TypedBody.resolve = resolve_call_adjustment


strict_claim = joined.vir_claim


def return_alias_claim(claim, crate_name, name, *, returns, closure=False):
    """Accept the compiler's single alias for a return binder named after its function."""
    tagged = joined.vir_list(claim)
    if not closure and len(tagged) == 4 and tagged[0] == "@@":
        body = joined.vir_list(tagged[2])
        if len(body) == 4 and body[:2] == [">", "Block"]:
            direct = generated_return_alias(body, tagged, returns, name)
            if direct is not None:
                return strict_claim(direct, crate_name, name, returns=returns)
    return strict_claim(claim, crate_name, name, returns=returns, closure=closure)


def generated_return_alias(body, claim, returns, name):
    statements = joined.vir_list(body[2])
    tail = joined.vir_list(body[3])
    if (len(statements) != 1 or len(tail) != 4 or tail[:2] != claim[:2]
            or joined.VIR_TOKEN.findall(tail[3]) != joined.VIR_TOKEN.findall(claim[3])):
        return None
    if not joined.vir_call_path(joined.vir_list(tail[2])):
        return None
    statement = joined.vir_list(statements[0])
    if len(statement) != 3 or statement[0] != "@":
        return None
    decl = joined.vir_list(statement[2])
    if decl[:2] != ["Stmt", "Decl"]:
        return None
    fields = joined.vir_fields(decl[2:])
    if (fields.get(":mode") != "(tuple Exec (DeclProph Default))"
            or fields.get(":els") != "None" or fields.get(":assert_irrefutable") != "false"):
        return None
    pattern = joined.vir_list(fields.get(":pattern", ""))
    if len(pattern) != 4 or pattern[:2] != ["@@", statement[1]]:
        return None
    variable = joined.vir_list(pattern[2])
    if len(variable) != 3 or variable[:2] != ["Pattern", "Var"]:
        return None
    binding = joined.vir_list(variable[2])
    if binding[:1] != ["PatternBinding"]:
        return None
    alias = joined.vir_fields(binding[1:])
    if (joined.vir_list(alias.get(":name", ""))[:2] != ["VarIdent", json.dumps(name)]
            or alias.get(":user_mut") != "false" or alias.get(":by_ref") != "(ByRef No)"
            or joined.VIR_TOKEN.findall(alias.get(":typ", "")) != joined.VIR_TOKEN.findall(pattern[3])):
        return None
    init = joined.vir_list(fields.get(":init", ""))
    if (len(init) != 4 or init[0] != "@@"
            or joined.VIR_TOKEN.findall(init[3]) != joined.VIR_TOKEN.findall(pattern[3])):
        return None
    site = joined.VIR_SPAN.fullmatch(init[1])
    place = joined.vir_list(init[2])
    if not site or not re.search(r" \(#(?:[1-9]\d*)\)\"", init[1]):
        return None
    if len(place) != 3 or place[:2] != ["Place", "Local"]:
        return None
    if joined.vir_list(place[2])[:2] != ["VarIdent", '"_VERUS_ret_ident"']:
        return None
    if not joined.vir_return_matches(returns, joined.VIR_TOKEN.findall(place[2]),
                                     joined.VIR_TOKEN.findall(init[3]), closure=False):
        return None
    return body[3]


joined.vir_claim = return_alias_claim


def tolerant_conditions(src, inventory, log, crate_name=None):
    """The verifier stops at its first refused contract, and every later function then looks as if it had none.
    Note that refusal, leave out only that one record and join the rest."""
    skipped, place = set(), {"at": -1, "end": False}
    before = [(fn, {name: copy.copy(value) for name, value in vars(fn).items()}) for fn in inventory.functions.values()]

    def items(text):
        if text is not log:
            yield from strict_items(text)
            return
        place["end"] = False
        for number, block in enumerate(strict_items(text)):
            if number not in skipped:
                place["at"] = number
                yield block
        place["end"] = True

    joined.vir_items = items
    try:
        while True:
            try:
                return strict_conditions(src, inventory, log, crate_name)
            except Refusal as error:
                if place["end"] or place["at"] in skipped:
                    raise
                skipped.add(place["at"])
                block = next(b for n, b in enumerate(strict_items(log)) if n == place["at"])
                name = joined.VIR_FUNCTION.search(block)
                refused_contracts.append((src.parent.name, name[1] if name else "", error))
                for fn, state in before:
                    vars(fn).update({name: copy.copy(value) for name, value in state.items()})
    finally:
        joined.vir_items = strict_items


for module in list(sys.modules.values()):
    if getattr(module, "conditions", None) is strict_conditions:
        module.conditions = tolerant_conditions


strict_hir_items = joined.hir_items
shared_names = []


def separate_modules(stream):
    """A module and a function may have the same path, and the inventory refuses the second one.
    Give only the module its own key. Two functions of one path are refused as before."""
    def put(block):
        found = joined.OWNER.match(block[0]) if block else None
        kind = next((line.split()[1] for line in block if line.startswith("                kind: ")), "")
        if found and kind.startswith("Mod("):
            paths.append(found[2])
            return [block[0].replace(found[2] + ") => ", found[2] + "{module}) => ", 1), *block[1:]]
        if found and found[2] in paths:
            shared_names.append(found[2])
        return block

    paths, block = [], []
    for line in stream:
        if line.startswith("DefId(") and block:
            yield from put(block)
            block = []
        block.append(line)
    yield from put(block)


joined.hir_items = lambda stream: strict_hir_items(separate_modules(stream))


strict_rustdoc = joined.rustdoc
unresolved = []


def named_rustdoc(data):
    """One trait or type without a path in the documentation stops the whole function part.
    Name each of them, and give it the path of the modules around it."""
    paths, index = data["paths"], data["index"]
    around = {str(child): item for item in index.values() if item["inner"].get("module") for child in item["inner"]["module"]["items"]}

    def place(key, name):
        words = [name]
        while key in around:
            key = str(around[key]["id"])
            words.insert(0, index[key]["name"])
        root = index[str(data["root"])]["name"]
        return words if words[0] == root and len(words) > 1 else [root, *words]

    for item in list(index.values()):
        if item["crate_id"] != 0 or not item["span"]:
            continue
        impl, owner, name = item["inner"].get("impl"), None, item["name"]
        if item["inner"].get("trait"):
            owner = item["id"]
        elif impl and not impl["is_synthetic"] and impl["blanket_impl"] is None and "automatically_derived" not in item["attrs"]:
            kind = impl["for"].get("resolved_path")
            owner, name = (kind["id"], kind["path"].rsplit("::", 1)[-1]) if kind else (None, None)
        if owner is not None and str(owner) not in paths:
            paths[str(owner)] = {"crate_id": 0, "path": place(str(owner), name), "kind": "struct"}
            unresolved.append(f"{'::'.join(paths[str(owner)]['path'])} used at {item['span']['filename']}:{item['span']['begin'][0]}")
    return strict_rustdoc(data)


joined.rustdoc = named_rustdoc


# The list tool stops at three kinds of generated code, and then it has no function at all. Each kind is named in the result.
strict_expanded, strict_items_of = joined.expanded, joined.hir_items
seen = {"derive_spans": set(), "methods": {}, "sites": {}, "allocator": set()}
REPORT = {"derived_inside": [], "dyn_impls": [], "dyn_open": [], "dyn_documented": [], "dyn_left_out": [], "allocator": [], "blanket": []}


strict_derive_contexts = joined.derive_contexts
ALLOCATOR = re.compile(r'^(crate\d+::\{\{expn\d+\}\}): .* kind: Macro\(Attr, "global_allocator"\)', re.MULTILINE)


def derive_contexts(expansion):
    """Keep also which places the compiler's own `#[global_allocator]` wrote."""
    report = expansion.rpartition("\n/*\nExpansions:\n")[2]
    marks = {match[1] for match in ALLOCATOR.finditer(report)}
    seen["allocator"] = {int(match[1]) for match in joined.SYNTAX_CONTEXT.finditer(report) if match[2] in marks}
    return strict_derive_contexts(expansion)


def trait_object_owner(data):
    """For `impl X for dyn Port + '_` the documentation has no type path and the compiler tree names only the lifetime.
    Call the owner `dyn Port` on both sides. The place of the impl joins them."""
    seen["objects"], seen["blanket"] = [], set()
    for item in list(data["index"].values()):
        impl = item["inner"].get("impl")
        if item["crate_id"] != 0 or not impl or "dyn_trait" not in impl["for"]:
            continue
        port = impl["for"]["dyn_trait"]["traits"][0]["trait"]
        known = data["paths"].get(str(port["id"]))
        if known and item["span"]:
            path = [*known["path"][:-1], "dyn " + known["path"][-1]]
            data["paths"][f"dyn {port['id']}"] = {**known, "path": path}
            impl["for"] = {"resolved_path": {**port, "id": f"dyn {port['id']}", "path": path[-1]}}
            seen["objects"].append((item["span"], "::".join(path[1:])))
    for item in list(data["index"].values()):
        # `impl X for T` with a type parameter: the documentation has no path for T. Call the owner `T as X`; the place joins the two sides.
        impl = item["inner"].get("impl")
        if item["crate_id"] != 0 or not impl or "generic" not in impl["for"] or not impl.get("trait") or impl.get("blanket_impl") or impl.get("is_synthetic") or not item["span"]:
            continue
        known = data["paths"].get(str(impl["trait"]["id"]))
        if known:
            name = f"{impl['for']['generic']} as {known['path'][-1]}"
            key = f"blanket {item['id']}"
            crate = next(path["path"][0] for path in data["paths"].values() if path["crate_id"] == 0)
            data["paths"][key] = {"crate_id": 0, "path": [crate, name], "kind": "trait"}
            impl["for"] = {"resolved_path": {**impl["trait"], "id": key, "path": name}}
            seen["objects"].append((item["span"], name))
            seen["blanket"].add(name)
    REPORT["dyn_documented"] = [f"{name} at {span['filename']}:{span['begin']}" for span, name in seen["objects"]]
    return data


def documented_object(node):
    """The impl of the documentation that starts where this impl starts, or whose text holds the receiver type of this impl.
    An attribute macro such as async_trait may give the first token another place. More than one answer is no answer."""
    receiver = node.self_type
    return {name for span, name in seen["objects"] if node.span.site == (span["filename"], *span["begin"])
            or (receiver and receiver.file == span["filename"] and tuple(span["begin"]) <= (receiver.start, receiver.column)
                and (receiver.end, receiver.end_column) <= tuple(span["end"]))}


def left_out_objects(stream, src, data, read_items):
    """The documentation has no entry at all for a trait of another crate implemented for a trait object of this crate.
    Write the entry from the compiler tree, which has the place, the trait and the parameters. Only for a type of the
    form `dyn Port + 'life` whose port is exactly one trait of this crate. Every other one stays open and stops the list."""
    items = read_items(stream)
    stream.seek(0)
    traits = {}
    for item in data["index"].values():
        if item["crate_id"] == 0 and "trait" in item["inner"] and str(item["id"]) in data["paths"]:
            path = data["paths"][str(item["id"])]["path"]
            traits.setdefault(path[-1], []).append(path)
    for name, node in items.items():
        if node.kind != "Impl" or not node.span or not node.trait_def or (node.self_def and "'" not in node.self_def):
            continue
        if not node.self_type or documented_object(node):
            continue
        filename = node.self_type.file
        path = package_source_path(src.parent.resolve(), filename)
        joined.require(path, "INV-COMPILER", f"compiler span outside the package: {filename}")
        text = node.self_type.text(path.read_text().splitlines())
        form = re.fullmatch(r"dyn ((?:\w+::)*\w+)(?:\s*\+\s*'\w+)?", " ".join(text.split()))
        ports = traits.get(form[1].rsplit("::", 1)[-1], []) if form else []
        # A plain name means the trait of the same module, if there is one: an import of that name could not stand beside it.
        here = [port for port in ports if "::" not in form[1] and port[1:-1] == name.split("::")[:-1]]
        ports = here or ports
        if len(ports) != 1:
            continue
        path, methods = [*ports[0][:-1], "dyn " + ports[0][-1]], []
        place = lambda span: {"filename": span.file, "begin": [span.start, span.column], "end": [span.end, span.end_column]}
        common = {"crate_id": 0, "docs": None, "attrs": [], "visibility": "default"}
        for one, method in items.items():
            if one.rpartition("::")[0] != name or method.kind != "Fn" or not method.has_body or not method.span:
                continue
            key = f"left out {one}"
            inputs = [[binding, {}] for binding in method.parameters]
            data["index"][key] = {**common, "id": key, "name": one.rpartition("::")[2], "span": place(method.span),
                                  "inner": {"function": {"has_body": True, "sig": {"inputs": inputs}}}}
            methods.append(key)
        owner, trait = f"left out {name}", node.trait_def.rsplit("::", 1)[-1]
        data["paths"][owner] = {"crate_id": 0, "path": path, "kind": "trait"}
        data["index"][owner] = {**common, "id": owner, "name": None, "span": place(node.span), "inner": {"impl": {
            "is_synthetic": False, "blanket_impl": None, "items": methods, "trait": {"id": owner, "path": trait, "args": None},
            "for": {"resolved_path": {"id": owner, "path": path[-1], "args": None}}}}}
        seen["objects"].append((place(node.span), "::".join(path[1:])))
        REPORT["dyn_left_out"].append(f"{trait} for {'::'.join(path[1:])} at {node.span.file}:{node.span.start}, {len(methods)} functions")
    return data


def package_source_path(package, filename):
    """Resolve the original path, including symlinks, before checking containment."""
    path = Path(filename)
    if path.is_absolute():
        return None
    try:
        resolved = (package / path).resolve(strict=True)
    except (OSError, RuntimeError):
        return None
    return resolved if resolved.is_relative_to(package) and resolved.is_file() else None


def expanded(stream, typed, src, data, derive_spans, **options):
    package = src.parent.resolve()

    @cache
    def filename_at(filename):
        if ".." in Path(filename).parts:
            path = package_source_path(package, filename)
            if path is not None:
                return path.relative_to(package).as_posix()
        # Keep invalid compile spans visible to the pinned source check.
        return filename

    def canonical_span(span):
        if span is None:
            return None
        filename = filename_at(span.file)
        return span if filename == span.file else replace(span, file=filename)

    def read_items(hir):
        items = strict_items_of(hir)
        for item in items.values():
            item.spans = [canonical_span(span) for span in item.spans]
            item.self_type = canonical_span(item.self_type)
            item.trait_type = canonical_span(item.trait_type)
        return items

    for item in data["index"].values():
        if item["crate_id"] == 0 and (span := item["span"]):
            span["filename"] = filename_at(span["filename"])
    data = left_out_objects(stream, src, trait_object_owner(data), read_items)
    _, seen["methods"], seen["sites"] = joined.rustdoc(data)
    seen["derive_spans"] = derive_spans
    previous = joined.hir_items
    joined.hir_items = lambda hir: without_inner_derives(read_items(hir))
    try:
        return strict_expanded(stream, typed, src, data, derive_spans, **options)
    finally:
        joined.hir_items = previous


def without_inner_derives(items):
    """The documentation leaves out two kinds of derived code: a derive on a type inside a function body, and the helpers
    inside Serde's `remote` derive, which writes an impl without a trait. The compiler's own report says that a derive wrote
    the function, so it is skipped as every other derived method is. A macro_rules macro is no derive and still stops."""
    for name, node in items.items():
        # A trait object has no name here, or only the one of its lifetime. An impl for a named type inside its methods is left alone.
        nameless = node.kind == "Impl" and node.span and (not node.self_def or "'" in node.self_def or documented_object(node) & seen["blanket"])
        if nameless and (found := documented_object(node)):
            if len(found) == 1:
                node.self_def = found.pop()
                REPORT["blanket" if node.self_def in seen["blanket"] else "dyn_impls"].append(f"{node.self_def} at {node.span.file}:{node.span.start}")
            else:
                REPORT["dyn_open"].append(f"{name}: {sorted(found)}")
        elif nameless:
            REPORT["dyn_open"].append(f"{name} at {node.span.site}, receiver {node.self_type and node.self_type.site}, named {node.self_def!r}")
        if node.kind == "Fn" and not node.declaration and node.span and node.span.context in seen["allocator"]:
            node.declaration = True
            REPORT["allocator"].append(name)
            continue
        if node.kind != "Fn" or node.declaration or not node.span or node.span.context not in seen["derive_spans"]:
            continue
        owners = [one for one in joined.ancestors(name) if one in items]
        if not any(items[one].kind in {"Fn", "Const", "Static"} for one in owners):
            continue
        known = False
        for one in [name, *owners]:
            parent, _, method = one.rpartition("::")
            impl = items.get(parent)
            if items[one].kind == "Fn" and items[one].span and items[one].span.context == node.span.context and impl and impl.kind == "Impl":
                known = known or (impl.self_def, impl.trait_def, method) in seen["sites"]
        parent, _, method = name.rpartition("::")
        if parent in items and items[parent].kind == "Impl" and not known:
            owner = (items[parent].self_def or "").rsplit("::", 1)[-1]
            known = any(entry[1] == node.span.site for entry in seen["methods"].get((owner, method), ()))
        if not known:
            node.declaration = True
            REPORT["derived_inside"].append(name)
    return items


joined.expanded, joined.derive_contexts = expanded, derive_contexts


# Verus writes the type arguments of a generic owner into the name, `Plan::<Deletion>::commit`; the documentation leaves them out.
# The two names are joined only when each side has exactly one candidate. Two implementations with one method name stay a finding.
judged = sys.modules["audit"]
strict_result_names = judged.result_names
REPORT["generic_names"] = []


def without_arguments(path):
    """`a::Plan::<b::Kind<'_>>::commit` becomes `a::Plan::commit`. An impl path that starts with a bracket stays as it is."""
    if path.startswith("<") or "::<" not in path or "<impl" in path:
        return path
    kept, depth, at = [], 0, 0
    while at < len(path):
        if depth == 0 and path.startswith("::<", at):
            depth, at = 1, at + 3
            continue
        if depth:
            depth += {"<": 1, ">": -1}.get(path[at], 0) if not path.startswith("->", at - 1) else 0
        else:
            kept.append(path[at])
        at += 1
    return "".join(kept) if depth == 0 else path


def result_names(result, inventory=None, success=True):
    names = strict_result_names(result, inventory, success)
    if not inventory:
        return names
    expected = [fn.proof_name or name for name, fn in inventory.functions.items()]
    reported = [without_arguments(f["def-path"]) for m in result["times-ms"]["smt"]["smt-run-module-times"]
                for f in m.get("function-breakdown", []) if isinstance(f.get("def-path"), str)]
    joined_names = set()
    for name in names:
        short = without_arguments(name)
        if name not in expected and short != name and expected.count(short) == 1 and reported.count(short) == 1:
            REPORT["generic_names"].append(f"{name} is {short}")
            name = short
        joined_names.add(name)
    REPORT["generic_names"] = sorted(set(REPORT["generic_names"]))
    return joined_names


judged.result_names = result_names


@contextmanager
def layer2_proof_root(crate, target):
    """Mount the original rule modules for Verus, after the native inventory."""
    modules = {
        "guild_shares/launch": ("grant_rules",),
        "sandbox": ("prompt_start_rules", "retirement_debt_rules", "retained_operation_recovery"),
        "sandbox/agent_io": ("worker_renew_plan",),
        "sandbox/binding": ("validation",),
        "sandbox/model_credit": ("funding_phase",),
        "sandbox/store": ("open_send_rules",),
    }
    transactions = ("lifecycle_write", "pause_authority", "pause_child", "pause_fences", "pause_logs", "pause_marker")
    mounted = {f"{prefix}/{name}.rs" for prefix, names in modules.items() for name in names}
    mounted.update(f"sandbox/store/memory/transactions/{name}.rs" for name in transactions)
    tracked = {
        path.relative_to(crate / "src").as_posix()
        for path in (crate / "src").rglob("*.rs") if "verus_spec(" in path.read_text()
    }
    if tracked - mounted:
        raise Refusal("PROOF-CLAIM", f"Layer 2 proof root is missing modules: {sorted(tracked - mounted)}")

    def declarations(prefix):
        return "".join(f"pub mod {name};\n" for name in modules[prefix] if f"{prefix}/{name}.rs" in tracked)

    unit = proof_driver["units"]
    native_kind = unit.enum(crate.parent, "cma-conversation-types/src/sandbox/agent_operation.rs", "AgentOperationKind")
    agent_effect = ""
    if "sandbox/retirement_debt_rules.rs" in tracked:
        declaration = unit.enum(crate.parent, "layer2-core/src/sandbox/agent_work.rs", "AgentEffect")
        lines = [line for line in declaration.splitlines() if not line.strip().startswith("#[serde(")]
        agent_effect = "\n".join(line.replace(", Serialize, Deserialize)]", ")]") for line in lines) + "\n"
        if "Serialize" in agent_effect or "Deserialize" in agent_effect or "serde" in agent_effect:
            raise Refusal("PROOF-CLAIM", "Unexpected serialization attributes on the Layer 2 AgentEffect")

    entry = crate / "src/standalone_inventory_root.rs"
    with entry.open("x") as proof:
        proof.write("#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]\n"
                    f"pub mod guild_shares {{ pub mod launch {{ {declarations('guild_shares/launch')} }} }}\n"
                    "pub mod sandbox {\n"
                    "use vstd::prelude::*;\n"
                    + native_kind + agent_effect + declarations("sandbox")
                    + "pub use store::open_send_rules::AgentOperationDelivery;\n"
                    + f"pub mod agent_io {{ {declarations('sandbox/agent_io')} }}\n"
                    + f"pub mod model_credit {{ {declarations('sandbox/model_credit')} }}\n"
                    + f"pub mod binding {{ {declarations('sandbox/binding')}"
                    + 'include!("sandbox/binding/validation_exports_spec.rs"); }\n'
                    + f"pub mod store {{ {declarations('sandbox/store')}"
                    + "".join(f'#[path = "memory/transactions/{name}.rs"]\npub mod {name};\n'
                              for name in transactions if f"sandbox/store/memory/transactions/{name}.rs" in tracked)
                    + "}\n}\n")
    try:
        yield replace(target, root="src/standalone_inventory_root.rs")
    finally:
        entry.unlink()


if args.crate == "layer2-core":
    strict_inspect_unit = engine.inspect_unit

    def inspect_layer2_unit(crate, target, replay):
        inventory = strict_inspect_unit(crate, target, None)
        if replay is not None:
            try:
                with layer2_proof_root(crate, replay) as proof, TemporaryDirectory() as folder:
                    engine.run(crate, [*proof.compiler_args, proof.root, "--no-verify", "--log", "vir",
                                       "--log-dir", folder], inspect=True, extra_env=proof.env)
                    tolerant_conditions(crate / "src", inventory, (Path(folder) / "crate.vir").read_text(), proof.name)
            except (Refusal, OSError, subprocess.SubprocessError) as error:
                layer2_proof_read_errors.append(error)
        return inventory

    engine.inspect_unit = inspect_layer2_unit


layer2_proof_read_errors = []


def test_ignore_lines(tree):
    """Find built-in ignore attributes attached to known Rust test functions."""
    test_ignores, every_ignore = {}, {}

    def parts(attribute):
        return [token for token in source_audit.tokens(attribute)
                if token["kind"] not in source_audit.TRIVIA]

    def walk(node):
        if node["kind"] == "FN":
            attributes = [parts(child) for child in node.get("children", [])
                          if child["kind"] == "ATTR"]
            words_by_attribute = [[token["text"] for token in attr] for attr in attributes]
            if any(words == ["#", "[", "test", "]"]
                   or words[:6] in (["#", "[", "tokio", "::", "test", "("],
                                    ["#", "[", "tokio", "::", "test", "]"])
                   for words in words_by_attribute):
                for attr, words in zip(attributes, words_by_attribute):
                    if (words == ["#", "[", "ignore", "]"]
                            or len(words) == 6 and words[:4] == ["#", "[", "ignore", "="]
                            and attr[4]["kind"] == "STRING" and words[-1] == "]"):
                        line = attr[2]["start"][1] + 1
                        test_ignores[line] = test_ignores.get(line, 0) + 1
        if node.get("kind") == "IDENT" and node.get("text", "").removeprefix("r#") == "ignore":
            line = node["start"][1] + 1
            every_ignore[line] = every_ignore.get(line, 0) + 1
        for child in node.get("children", []):
            walk(child)

    walk(tree)
    return {line for line, count in test_ignores.items() if every_ignore[line] == count}


class Findings(Baseline):
    """Collects like the diagnostic, but keeps going where the diagnostic stops at source containment."""
    def __init__(self, *words):
        super().__init__(*words)
        self.uncontained, self.functions, self.verified = [], [], []
        self.exports, self.export_names = {}, {}
        self.link_findings = []
        self.test_ignores = []
        self.readable_statements = []

    def scan(self, crate):
        found, ignored = [], {}
        parse = source_audit.syntax_tree

        def parse_with_test_ignores(path, data):
            tree = parse(path, data)
            if b"ignore" in data and path.is_relative_to(crate / "src"):
                for line in sorted(test_ignore_lines(tree)):
                    site = f"{path}:{line}"
                    ignored[f"unchecked item in {site} near ignore"] = {
                        "file": path.relative_to(crate).as_posix(), "line": line,
                    }
            return tree

        source_audit.syntax_tree = parse_with_test_ignores
        try:
            check_body(crate / "src", crate / "formal/client", refusals=found)
        finally:
            source_audit.syntax_tree = parse
        for error in found:
            if error.code == "INV-UNCHECKED" and str(error) in ignored:
                self.test_ignores.append(ignored[str(error)])
            else:
                self.inventory_errors.append(error)
        if any(error.code == "INV-CFG" for error in found):
            self.uncontained.append(crate.name)

    def verify_target(self, crate, work, target, inventory, rows, claims, *, audit_clean, links=None):
        # verify_producer copies the source to a randomly named temporary directory.
        # Select the same proof root as inspect_unit before that copy.
        scope = "whole producer"
        if crate.name == "layer2-core":
            scope = "production rule modules"
            with layer2_proof_root(crate, target) as proof:
                result = engine.verify_producer(crate, work, proof, inventory)
        elif crate.name in proofroot.REDUCED and (crate / "src/lib.rs").is_file():
            scope = "reduced producer"
            with proofroot.proof_modules(crate / "src", reduced_crates.setdefault(crate.name, {}),
                                         crate.name.replace("-", "_")):
                result = engine.verify_producer(crate, work, target, inventory)
        else:
            result = engine.verify_producer(crate, work, target, inventory)
        self.verified.append({"package": target.env["CARGO_PKG_NAME"], "target": target.name,
                              "scope": scope, "verification_results": result["verification-results"]})
        audit(inventory, rows, result, refusals=self.inventory_errors, links=links)
        return result

    def run_controls(self, *words):
        pass

    def export(self, dependency, work, target):
        """The verified export of a dependency, once per compiled unit. Its own findings are listed by its own job."""
        key = (dependency.package_id, dependency.features, dependency.fingerprint)
        if key not in self.exports:
            target = self.with_indirect_imports(target)
            result = engine.run(dependency.crate, [*target.compiler_args, target.root, "--export", str(work / "product.vir"),
                                                   "--compile", "--out-dir", str(work)], extra_env=target.env)
            self.verified.append({"package": target.env["CARGO_PKG_NAME"], "target": target.name,
                                  "verification_results": result["verification-results"]})
            self.exports[key] = work / f"lib{target.name}.rlib", work / "product.vir"
            self.export_names[target.name] = work / "product.vir"
        return self.exports[key]

    def with_indirect_imports(self, target):
        direct = {value.partition("=")[0] for flag, value in zip(target.args, target.args[1:]) if flag == "--import"}
        extra = [word for name, vir in sorted(self.export_names.items()) if direct and name not in direct and name != target.name
                 for word in ("--import", f"{name}={vir}")]
        return replace(target, args=[*target.args, *extra])

    def rows_and_controls(self, crate, name, inventory):
        rows, prepared = super().rows_and_controls(crate, name, inventory)
        links = local_calls(inventory.functions)
        for row in rows:
            if row["status"] != WRAPPER or row["function"] not in inventory.functions:
                continue
            caller, core = row["function"], row["predicate"]
            if core_edges(links, caller, core):
                continue
            fn = inventory.functions[caller]
            target = inventory.functions.get(core)
            self.link_findings.append({
                "package": name, "caller": caller, "core": core, "file": fn.file, "line": fn.start,
                "caller_definition": fn.definition, "core_definition": target.definition if target else "",
                "core_has_statement": bool(target and target.statement),
                "typed_call_targets": list(fn.callees), "outside_calls": fn.outside_calls,
                "resolved_direct_calls": list(links.get(caller, ())),
                "call_records_complete": fn.call_records_complete, "call_gaps": fn.call_gaps,
            })
        return rows, prepared

    @staticmethod
    def has_unmarked_function(function, annotations):
        try:
            if source_marker(function) != "unmarked":
                return False
        except Refusal:
            # Preserve the dedicated malformed-marker diagnostic.
            return False
        # A source contract which VIR refused has its own diagnostic.
        # Its attached attribute still exists even when statement is empty.
        line = function.start
        if line in annotations.statements:
            return False
        line -= 1
        while line in annotations.previous or line in annotations.comments:
            if line in annotations.statements:
                return False
            line = annotations.previous.get(line, line - 1)
        return True

    def inspect_targets(self, crate, targets, stack, with_verus):
        prepare = engine.prepare_proof_inputs
        engine.prepare_proof_inputs = lambda *a, **k: (lambda pair: (self.with_indirect_imports(pair[0]), pair[1]))(prepare(*a, **k)) \
            if a[0] in targets else prepare(*a, **k)
        try:
            inventory, replays = super().inspect_targets(crate, targets, stack, with_verus)
        finally:
            engine.prepare_proof_inputs = prepare
        if layer2_proof_read_errors:
            self.inventory_errors.extend(layer2_proof_read_errors)
            self.proof_errors.extend(layer2_proof_read_errors)
        @cache
        def source(path):
            if not path.is_file():
                return None
            text = path.read_text()
            return text.split("\n"), joined.source_annotations(text)

        for name, fn in sorted(inventory.functions.items()):
            path = crate / (fn.path or f"src/{fn.file}")
            entry = source(path)
            text = entry[0][fn.start - 1:fn.end] if entry else []
            self.functions.append({"name": name, "file": fn.file, "start": fn.start, "end": fn.end,
                                   "text": hashlib.sha256("\n".join(line.strip() for line in text).encode()).hexdigest()[:16]})
            if fn.statement:
                self.readable_statements.append({"name": name, "file": fn.file, "line": fn.line,
                                                 "predicate": fn.predicate})
            # The baseline allows inherited unmarked functions for comparison, so
            # the list must report their identities independently of the table diff.
            if entry and self.has_unmarked_function(fn, entry[1]):
                refusal = Refusal("INV-UNMARKED", f"{name} ({fn.file}:{fn.start}) has no source marker",
                                  crate=crate.name, function=name, file=fn.file, line=fn.start)
                self.inventory_errors.append(refusal)
        return inventory, replays


checkout = Checkout(root / skill)
crash = None
with checkout.activated():
    evidence = Findings(checkout, checkout.metadata(), args.crate)
    try:
        evidence.run()
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError) as error:
        crash = f"{type(error).__name__}: {error}"
        print("stopped", crash, flush=True)
exact()
data = {"mode": "inventory-findings", "acceptance_receipt": False, "crate": args.crate, "source": args.source,
        "checker": args.checker, "stopped": crash, "uncontained": evidence.uncontained,
        "findings": serialized(evidence.inventory_errors),
        "refused_contracts": [{"crate": c, "function": n, **serialized([e])[0]} for c, n, e in refused_contracts],
        "reduced_crates": reduced_crates, "shared_names": sorted(set(shared_names)), "unresolved": unresolved, **REPORT,
        "proof_findings": serialized(evidence.proof_errors), "control_findings": serialized(evidence.control_errors),
        "verified": evidence.verified, "functions": evidence.functions,
        "link_findings": evidence.link_findings, "test_ignores": evidence.test_ignores,
        "readable_statements": evidence.readable_statements,
        "cma_expression_attributes": args.cma_expression_attributes}
incomplete = [reason for reason, holds in (
    (f"the run stopped: {crash}", crash is not None),
    ("the compiler delivered no function", not data["functions"]),
    *((f"INV-COMPILER: {finding['detail'][:300]}", True) for finding in data["findings"] if finding["code"] == "INV-COMPILER")) if holds]
data["incomplete"] = incomplete
args.result.write_text(json.dumps(data, indent=1) + "\n")
for reason in incomplete:
    print(f"::error::{args.crate} at {args.source[:10]} has no complete function list. {' '.join(reason.split())}", flush=True)
print(json.dumps({"crate": args.crate, "findings": len(data["findings"]), "functions": len(data["functions"]),
                  "proof": len(data["proof_findings"]), "controls": len(data["control_findings"]), "stopped": crash}), flush=True)
sys.exit(bool(incomplete))
