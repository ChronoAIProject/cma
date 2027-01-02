#!/usr/bin/env python3
"""Run the exact product's Verus proofs independently of qualification."""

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


def contract_items(text, asked, *, follow_helpers=True):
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
        if not follow_helpers or not more:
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
        imported = self.aliases(path) if start != self.library else {}
        for child, name in sorted(set(re.findall(r"(?<![\w:])(\w+)::(\w+)", body))) if start != self.library else ():
            if (*path, child) in self.modules:
                yield (*path, child), name, None
            elif child in imported:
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

    def aliases(self, path, seen=frozenset()):
        """The modules of this crate that a file can name by a short name, because it imports them directly or through a glob."""
        found = {}
        for attributes, line in statements(self.files[self.modules[path]]):
            if not (use := re.match(r"(?:pub(?:\([^)]*\))? )?use (.*);$", line, re.S)) or any("cfg(test)" in a for a in attributes):
                continue
            for words, name, alias in leaves(re.sub(r"\s+", " ", use[1])):
                words, base = list(words), list(path)
                if words[:1] == ["crate"]:
                    base, words = [], words[1:]
                elif words and words[0] not in ("self", "super") and (*path, words[0]) not in self.modules:
                    continue
                while words and words[0] in ("self", "super"):
                    if words.pop(0) == "super":
                        base = base[:-1]
                target = (*base, *words)
                if name == "*" and target in self.modules and target not in seen and target != path:
                    found.update({child: (*target, child) for child, _, _ in self.declared[target]})
                    found.update(self.aliases(target, seen | {path, target}))
                elif (*target, name) in self.modules:
                    found[alias or name] = (*target, name)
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
        # A kept constant also keeps the import of each foreign type that it names.
        for path in frames:
            words = set(re.findall(r"\b[A-Z]\w*[a-z]\w*\b", "\n".join(l for l in lines[path] if re.match(r"(?:pub(?:\([^)]*\))? )?const ", l))))
            for name in sorted(words & set(other[path]) - set(self.names[path])):
                source = other[path][name]
                lines[path].append(f"#[allow(unused_imports)]\nuse {'::'.join(source)}{f' as {name}' if source[-1] != name else ''};")
                self.names[path][name] = None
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
from dataclasses import dataclass, field, replace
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
    direct_clients: tuple = ()        # client files that mount the original rule source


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


def credit_enum(crate, path, name):
    source = (crate.parent / path).read_text()
    match = re.search(rf"^pub enum {name} \{{\n.*?^}}", source, re.M | re.S)
    if match is None:
        raise ValueError(f"Missing current declaration of {name}: {path}")
    return ("#[cfg_attr(verus_keep_ghost, verus_verify)]\n"
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n" if name != "SandboxOrigin" else
            "#[cfg_attr(verus_keep_ghost, verus_verify)]\n"
            "#[derive(Debug, Clone, PartialEq, Eq)]\n") + match[0] + "\n"


def credit_dependencies(engine, crate, work):
    core = {
        "credit_standing": (("cma-core-store/src/credit_standing.rs", "CreditAdmission"),),
        "agent_access_requests": (("cma-core-store/src/agent_access_requests/phase.rs", "AgentAccessPhase"),),
    }
    layer2 = {
        "sandbox": (
            ("cma-conversation-types/src/sandbox/agent_operation.rs", "AgentOperationKind"),
            ("cma-sandbox-domain/src/status.rs", "SandboxStatus"),
            ("layer2-core/src/sandbox/service.rs", "SandboxOrigin"),
        )
    }
    for name, modules_by_name in (("cma_core_store", core), ("layer2_core", layer2)):
        chunks = [FEATURE]
        for module, declarations in modules_by_name.items():
            chunks.append(f"pub mod {module} {{\n" + GHOST)
            chunks.extend(credit_enum(crate, path, symbol) for path, symbol in declarations)
            if name == "layer2_core":
                chunks.append("pub mod control {\n" + GHOST
                    + credit_enum(crate, "layer2-core/src/sandbox/control/model.rs", "SandboxControl") + "}\n")
            chunks.append("}\n")
        input_file = f"{name}.rs"
        (work / input_file).write_text("".join(chunks))
        engine.run(work, [*FLAGS, *exported(name, input_file)])
    return ["-L", "dependency=.", *imported("cma_core_store"), *imported("layer2_core")]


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
        Unit("credit admission", ("store/credit_admission_rules.rs",), "",
             ("credit_admission.rs",), "credit_admission_producer", credit_dependencies,
             "formal/credit_admission_producer.rs"),
        Unit("sandbox credit admission", ("store/sandbox_credit_admission_rules.rs",),
             '#[path = "store/sandbox_credit_admission_rules.rs"]\npub mod sandbox_credit_admission_rules;\n',
             ("sandbox_credit_admission.rs",), "cma", credit_dependencies),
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
            "sandbox/live_agents/recovery/wake_rule.rs",
            "sandbox/live_agents/input_rule.rs",
        ), "", ("maintenance_decisions.rs", "connection_retry_wake.rs", "agent_attachment_input.rs"),
             "maintenance_producer", maintenance_types, "formal/maintenance_producer.rs"),
        Unit("retained attachment", tuple(ATTACHMENT.values()), modules(ATTACHMENT),
             ("retained_attachment_recording.rs", "retained_reopen_choices.rs"), "retained_attachment_producer", attachment_types),
        Unit("reviewed retirement", ("store/sandbox_maintenance/reviewed_retirement/eligibility_rules.rs",),
             "pub mod store { pub mod sandbox_maintenance { pub mod reviewed_retirement { pub mod eligibility_rules; } } }\n",
             ("reviewed_retirement.rs",), "cma"),
        Unit("stale turn evidence", ("store/stale_turns/evidence/rules.rs",),
             "pub mod store { pub mod stale_turns { pub mod evidence { pub mod rules; } } }\n", ("stale_turn_evidence.rs",), "cma"),
        Unit("lifecycle claim", ("store/creation_outcomes/publication/claim_rules.rs",), "",
             ("creation_claim_fence.rs",), "cma_claim_fence", None, "formal/claim_fence_producer.rs"),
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
        Unit("retained receiver", ("provider/retained_receiver_rules.rs",),
             "pub mod provider { pub mod retained_receiver_rules; }\n",
             ("retained_receiver_client.rs",), "layer3_adapter"),
    ),
    "layer2-core": (
        Unit("prepared Home and lineage",
             ("sandbox/home/equality.rs", "sandbox/prepared_lineage.rs",
              "sandbox/prepared_lineage/equality.rs", "sandbox/prepared_lineage/fields.rs"),
             "", ("prepared_home_equality_client.rs", "prepared_lineage_client.rs",
                  "prepared_lineage_projection_client.rs"), "layer2_core"),
        Unit("retained operation recovery", ("sandbox/retained_operation_recovery.rs",),
             "pub mod operations;\npub mod sandbox {\n"
             "pub use crate::operations::{AgentOperationDelivery, AgentOperationKind};\nmod retained_operation_recovery;\n}\n",
             prepare=recovery_types, embedded="sandbox/retained_operation_recovery_spec.rs"),
    ),
}


def units_for(crate):
    """One list for every head: a unit counts when its rule files are in this source. `run_units` refuses a rule file or a client that no unit holds."""
    units = []
    for unit in UNITS[crate.name]:
        files = tuple(path for path in unit.files if (crate / "src" / path).is_file())
        if unit.producer:  # its root is a file of the source, which names its own modules
            unit = replace(unit, files=files, clients=tuple(name for name in unit.clients if (crate / "formal/client" / name).is_file()))
        if (crate.name == "layer3-adapter" and unit.name == "hosted/retained_output_identity.rs"
                and (crate / "formal/client/retained_control_output_client.rs").is_file()):
            facade = (crate / "src/hosted/mod.rs").read_text()
            module = "mod retained_output_identity;"
            exports = re.search(r"^#\[cfg\(verus_keep_ghost\)\]\n"
                                r"pub use retained_output_identity::\{[^}]+\};$", facade, re.M)
            if module not in facade.splitlines() or exports is None:
                raise ValueError("The hosted retained output re-export changed")
            root = f"pub mod hosted {{\n{module}\n{exports[0]}\n}}\n"
            unit = replace(unit, root=root, clients=(*unit.clients, "retained_control_output_client.rs"),
                           library="layer3_adapter", direct_clients=unit.clients)
        if files:
            units.append(unit)
    if crate.name == "layer3-adapter" and (crate / "formal/client/client.rs").is_file():
        roster = (crate / "formal/client/client.rs").read_text().splitlines()
        declarations = [re.fullmatch(r"mod (\w+);", line) for line in roster if line.strip()]
        clients = {name for unit in units for name in unit.clients}
        if (len(declarations) != len(clients) or any(decl is None for decl in declarations)
                or {f"{decl[1]}.rs" for decl in declarations} != clients):
            raise ValueError("Layer 3 aggregate client roster differs from the independent files")
        receiver, = (unit for unit in units if unit.name == "retained receiver")
        units[units.index(receiver)] = replace(receiver, clients=(*receiver.clients, "client.rs"))
    return tuple(units)


# The rule file includes this client of its own, in a source that has it (#7087).
RECONNECT = "sandbox/live_agents/recovery/selection.rs"
REVIEW = "sandbox/live_agents/recovery/selection_review_client.rs"


def reviews(crate, unit):
    return crate.name == "cma" and RECONNECT in unit.files and (crate / "src" / REVIEW).is_file()


# Two rules of one receipt, registered by their patches and one unmarked assertion of the client. A newer client names both checks itself.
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
                if name == client and key not in claims:
                    line, = (i for i, row in enumerate(text.splitlines(), 1) if row.startswith(start))
                    rows.append((key, line, predicate, function))
            for key, line, predicate, function in rows:
                if key in found:
                    raise ValueError(f"Registered twice: {key}")
                found[key] = unit, client, line, predicate, function
        if reviews(crate, unit):
            for key, claim in assertions(crate / "src" / REVIEW).items():
                if key in found:
                    raise ValueError(f"Registered twice: {key}")
                found[key] = unit, REVIEW, claim.line, claim.predicate, None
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
        if reviews(crate, unit):
            copies.append(f"src/{REVIEW}")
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
        if reviews(crate, unit):
            linked[REVIEW] = [*FLAGS, *arguments, root], f"src/{REVIEW}"
        for client in unit.clients:
            if unit.library and client not in unit.direct_clients:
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
                external = unit.library and client not in unit.direct_clients
                command = [*FLAGS, *arguments, *imported(library), f"formal/client/{client}", *([] if "feature(proc_macro_hygiene)" in (work / "formal/client" / client).read_text() else HYGIENE)] if external else linked[client][0]
                rows.append(("client", {"file": f"formal/client/{client}", "target": "rule modules",
                                        "verification_results": engine.run(work, command)["verification-results"]}))
                if external:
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
    units = units_for(crate)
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
                if crate.name == "layer3-adapter" and "client.rs" in unit.clients:
                    # Each member of the checked roster runs with its own proof root.
                    unit = replace(unit, clients=tuple(name for name in unit.clients if name != "client.rs"))
                run_unit(replay, engine, mutate, crate, unit, claims, True)
            if any(failure["stage"] == "rule modules" for failure in replay.failures):
                print("stopped before the next rule modules", unit.name, flush=True)
                return
'''
import argparse
from collections import Counter
from contextlib import ExitStack, contextmanager
from dataclasses import replace
import inspect
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import types
from tempfile import TemporaryDirectory

LINEAGE_CONTROLS = ['negative/native_home_pool_equality_rule-body.patch', 'negative/native_home_pool_equality_rule-definition.patch', 'negative/prepared_agent_profiles_projection-body.patch', 'negative/prepared_agent_profiles_projection-definition.patch', 'negative/prepared_agent_projection-body.patch', 'negative/prepared_agent_projection-definition.patch', 'negative/prepared_agent_ref_projection-body.patch', 'negative/prepared_agent_ref_projection-definition.patch', 'negative/prepared_agent_refs_projection-body.patch', 'negative/prepared_agent_refs_projection-definition.patch', 'negative/prepared_field_equality_rule-body.patch', 'negative/prepared_field_equality_rule-definition.patch', 'negative/prepared_fields_equality_rule-body.patch', 'negative/prepared_fields_equality_rule-definition.patch', 'negative/prepared_forward_lineage_rule-body.patch', 'negative/prepared_forward_lineage_rule-definition.patch', 'negative/prepared_lineage_rule-body.patch', 'negative/prepared_lineage_rule-definition.patch', 'negative/prepared_location_projection-body.patch', 'negative/prepared_location_projection-definition.patch', 'negative/prepared_optional_skills_projection-body.patch', 'negative/prepared_optional_skills_projection-definition.patch', 'negative/prepared_origin_projection-body.patch', 'negative/prepared_origin_projection-definition.patch', 'negative/prepared_plan_projection-body.patch', 'negative/prepared_plan_projection-definition.patch', 'negative/prepared_reservation_projection-body.patch', 'negative/prepared_reservation_projection-definition.patch', 'negative/prepared_reservation_rule-body.patch', 'negative/prepared_reservation_rule-definition.patch', 'negative/prepared_rollback_lineage_rule-body.patch', 'negative/prepared_rollback_lineage_rule-definition.patch', 'negative/prepared_runtime_binding_projection-body.patch', 'negative/prepared_runtime_binding_projection-definition.patch', 'negative/prepared_runtime_projection-body.patch', 'negative/prepared_runtime_projection-definition.patch', 'negative/prepared_sandbox_projection-body.patch', 'negative/prepared_sandbox_projection-definition.patch', 'negative/prepared_services_projection-body.patch', 'negative/prepared_services_projection-definition.patch', 'negative/prepared_skill_projection-body.patch', 'negative/prepared_skill_projection-definition.patch', 'negative/prepared_skill_ref_projection-body.patch', 'negative/prepared_skill_ref_projection-definition.patch', 'negative/prepared_skill_refs_projection-body.patch', 'negative/prepared_skill_refs_projection-definition.patch', 'negative/prepared_skills_projection-body.patch', 'negative/prepared_skills_projection-definition.patch', 'negative/prepared_strings_projection-body.patch', 'negative/prepared_strings_projection-definition.patch', 'negative/prepared_variable_projection-body.patch', 'negative/prepared_variable_projection-definition.patch', 'negative/prepared_variables_projection-body.patch', 'negative/prepared_variables_projection-definition.patch', 'negative/prepared_warm_agent_projection-body.patch', 'negative/prepared_warm_agent_projection-definition.patch', 'negative/prepared_warm_agents_projection-body.patch', 'negative/prepared_warm_agents_projection-definition.patch', 'negative/prepared_warm_workspace_projection-body.patch', 'negative/prepared_warm_workspace_projection-definition.patch', 'negative/prepared_warm_workspaces_projection-body.patch', 'negative/prepared_warm_workspaces_projection-definition.patch', 'negative/prepared_workspace_plan_projection-body.patch', 'negative/prepared_workspace_plan_projection-definition.patch', 'negative/prepared_workspace_plans_projection-body.patch', 'negative/prepared_workspace_plans_projection-definition.patch', 'negative/prepared_workspace_projection-body.patch', 'negative/prepared_workspace_projection-definition.patch', 'negative/prepared_workspace_ref_projection-body.patch', 'negative/prepared_workspace_ref_projection-definition.patch', 'negative/prepared_workspace_refs_projection-body.patch', 'negative/prepared_workspace_refs_projection-definition.patch', 'negative/put_prepared_field_rule-body.patch', 'negative/put_prepared_field_rule-definition.patch', 'negative/same_prepared_home_result-body.patch', 'negative/same_prepared_home_result-definition.patch']
LINEAGE_ROOT_HELPER = '"""Mount exact Layer 2 lineage and Home rules for the receiving replay.\n\nThe rule root uses declarations from the named product tree. The Home view\nuses verified Layer 3 exports. The raw stored Home\'s exact provider and\nKubernetes declarations are carried without opening them in the proof.\nRaw observation, Serde and worker calls use the native product tests.\n"""\nimport argparse\nimport hashlib\nimport json\nimport os\nfrom pathlib import Path\nimport re\nimport subprocess\nimport tarfile\n\nparser = argparse.ArgumentParser(description=__doc__)\nparser.add_argument(\'repo\', type=Path)\nparser.add_argument(\'head\')\nparser.add_argument(\'output\', type=Path)\nparser.add_argument(\'--cargo-home\', type=Path, default=Path(os.environ.get(\'CARGO_HOME\', Path.home()/\'.cargo\')))\nargs = parser.parse_args()\nroot = args.output.resolve()\n\n\ndef get(crate, path):\n    return subprocess.check_output(\n        [\'git\', \'-C\', str(args.repo), \'show\', f\'{args.head}:api/crates/{crate}/{path}\'], text=True\n    )\n\n\ndef write(path, text):\n    output = root / path\n    output.parent.mkdir(parents=True, exist_ok=True)\n    output.write_text(text)\n\n\ndef declaration(source, name):\n    match = re.search(r\'^pub (?:struct|enum) \' + name + r\'(?:<[^>]+>)?\\s*\\{\', source, re.M)\n    if not match:\n        raise ValueError(name)\n    end = source.index(\'\\n}\', match.end()) + 2\n    source = source[match.start():end]\n    source = re.sub(r\'^\\s*#\\[serde\\([^\\n]*\\)\\]\\n\', \'\\n\', source, flags=re.M)\n    source = re.sub(r\'^\\s*#\\[cfg_attr\\(not\\(verus_keep_ghost\\), serde\\([^\\n]*\\)\\)\\]\\n\',\n                    \'\\n\', source, flags=re.M)\n    source = re.sub(r\'^    #\\[default\\]\\n\', \'\', source, flags=re.M)\n    return source + \'\\n\'\n\n\ndef record(crate, path, name, copy=False, opaque=False):\n    source = declaration(get(crate, path), name)\n    # This is a proof declaration of the actual stored record. External\n    # derives and methods do not participate in any proof-facing comparison.\n    attributes = \'#[verus_verify]\\n\'\n    if opaque:\n        attributes += \'#[verifier::external_body]\\n\'\n    if copy:\n        attributes += \'#[derive(Clone, Copy)]\\n\'\n    return attributes + source\n\n\ndef records(crate, path, definitions):\n    return \'\\n\'.join(record(crate, path, name, copy) for name, copy in definitions)\n\n\nlayer2 = \'layer2-core\'\nplatform = \'cma-platform\'\ndomain = \'cma-sandbox-domain\'\ncontract = \'cma-sandbox-contract\'\nids = (\n    \'AgentId\', \'AgentProfileId\', \'SandboxId\', \'SandboxProfileId\', \'ServiceId\',\n    \'SkillId\', \'WorkspaceId\', \'WorkspaceProfileId\', \'WorktreeId\',\n)\nids_source = get(\'cma-types\', \'src/ids.rs\')\nassert ids_source.count(\'pub struct $name(pub String);\') == 2\nfor name in ids:\n    assert re.search(r\'(?:string_id|generated_id)!\\(\\s*\' + name + \',\', ids_source), name\nids_root = \'\\n\'.join(\'#[verus_verify] pub struct \' + name + \'(pub String);\' for name in ids)\nwrite(\'ids.rs\', \'use vstd::prelude::*;\\n\' + ids_root + \'\\n\')\n\nprofiles = \'use crate::ids::*;\\nuse vstd::prelude::*;\\n\'\nprofiles += record(domain, \'src/profiles.rs\', \'ProfileRef\')\nprofiles += \'pub type AgentProfileRef = ProfileRef<AgentProfileId>;\\n\'\nprofiles += \'pub type WorkspaceProfileRef = ProfileRef<WorkspaceProfileId>;\\n\'\nprofiles += records(platform, \'src/profiles/agent.rs\', (\n    (\'SkillSource\', True), (\'ThinkingEffort\', True), (\'PermissionLevel\', True),\n    (\'SkillRef\', False), (\'AgentProfileContent\', False), (\'AgentProfileSnapshot\', False),\n))\nprofiles += records(platform, \'src/profiles/workspace.rs\', (\n    (\'WorkspaceLocation\', False), (\'WorkspaceProfileContent\', False), (\'WorkspaceProfileSnapshot\', False),\n))\nprofiles += records(platform, \'src/profiles/sandbox.rs\', (\n    (\'EnvironmentVariable\', False), (\'ModelAccess\', True), (\'SandboxProfileContent\', False),\n    (\'SandboxProfileSnapshot\', False),\n))\nprofiles += record(contract, \'src/provider_selection.rs\', \'AgentProvider\', True)\nwrite(\'profiles.rs\', profiles)\n\nlayer3 = \'layer3-adapter\'\nwire = \'cma-runtime-wire\'\npool = \'src/agent_sandbox/pool/\'\npolicy = \'src/agent_sandbox/network_policy.rs\'\nlock = subprocess.check_output(\n    [\'git\', \'-C\', str(args.repo), \'show\', f\'{args.head}:api/Cargo.lock\'], text=True\n)\nversion, checksum = re.search(\n    r\'name = "k8s-openapi"\\nversion = "(.*?)"\\nsource = [^\\n]+\\nchecksum = "([0-9a-f]+)"\', lock,\n).groups()\nmanifest = subprocess.check_output(\n    [\'git\', \'-C\', str(args.repo), \'show\', f\'{args.head}:api/Cargo.toml\'], text=True\n)\nassert re.search(r\'^k8s-openapi = .*features = \\["earliest"\\]\', manifest, re.M)\npackage = \'k8s-openapi-\' + version\narchives = sorted((args.cargo_home/\'registry/cache\').glob(\'*/\' + package + \'.crate\'))\narchive = next((candidate for candidate in archives if hashlib.sha256(candidate.read_bytes()).hexdigest() == checksum), None)\nif archive is None:\n    raise ValueError(\'Missing the Cargo.lock-verified k8s-openapi archive\')\nk8s_digest = {}\n\n\ndef k8s_source(path):\n    with tarfile.open(archive) as file:\n        data = file.extractfile(package + \'/\' + path).read()\n    k8s_digest[path] = hashlib.sha256(data).hexdigest()\n    return data.decode()\n\n\nrelease = re.search(r\'^earliest = \\["(v1_\\d+)"\\]\', k8s_source(\'Cargo.toml\'), re.M)[1]\nk8s_types = {\n    \'api/networking/v1\': [\n        (\'network_policy_egress_rule\', \'NetworkPolicyEgressRule\'),\n        (\'network_policy_ingress_rule\', \'NetworkPolicyIngressRule\'),\n        (\'network_policy_peer\', \'NetworkPolicyPeer\'),\n        (\'network_policy_port\', \'NetworkPolicyPort\'),\n        (\'ip_block\', \'IPBlock\'),\n    ],\n    \'apimachinery/pkg/apis/meta/v1\': [\n        (\'label_selector\', \'LabelSelector\'), (\'label_selector_requirement\', \'LabelSelectorRequirement\'),\n    ],\n    \'apimachinery/pkg/util/intstr\': [(\'int_or_string\', \'IntOrString\')],\n}\nraw = \'use std::collections::BTreeMap;\\n\'\nraw += \'pub use cma_runtime_wire::home_volume::{HomeVolumeRequest, HomeVolumePolicy};\\n\'\nraw += \'use cma_sandbox_contract::native_pool::NativePoolMember;\\n\'\nfor parent, types in k8s_types.items():\n    for filename, ty in types:\n        raw += declaration(k8s_source(f\'src/{release}/{parent}/{filename}.rs\'), ty)\nfor parent in k8s_types:\n    raw = raw.replace(\'crate::\' + parent.replace(\'/\', \'::\') + \'::\', \'\')\n\nfor crate, path, names in [\n    (layer3, pool+\'pod_policy.rs\', (\'NativeFsGroupChangePolicy\',\'NativePoolPodPolicy\')),\n    (layer3, policy, (\'NativeTemplateNetworkPolicy\',)),\n    (layer3, pool+\'model.rs\', (\'NativePoolSpec\',\'NativePoolBinding\',\'NativePoolClaimRequest\')),\n    (layer3, pool+\'home_origin.rs\', (\'NativePoolHomeOrigin\',)),\n    (layer3, \'src/home_volume.rs\', (\'HomeVolumeReceipt\',)),\n    (wire, \'src/runtime.rs\', (\'RuntimeImage\',)),\n    (wire, \'src/agent_sandbox/pool/claim.rs\', (\'NativePoolClaim\',)),\n    (contract, \'src/native_pool.rs\', (\'NativePoolCleanup\',)),\n]:\n    for name in names:\n        raw += declaration(get(crate, path), name)\nraw = raw.replace(\'super::super::NativeTemplateNetworkPolicy\', \'NativeTemplateNetworkPolicy\')\nraw = raw.replace(\'crate::agent_sandbox::NativePoolHomeOrigin\', \'NativePoolHomeOrigin\')\nraw = raw.replace(\'pub struct NativePoolClaim<Request>\', \'pub struct PoolClaim<Request>\')\nraw = raw.replace(\'pub struct NativePoolCleanup<Request>\', \'pub struct PoolCleanup<Request>\')\nraw = raw.replace(\'Option<NativePoolClaim<Request>>\', \'Option<PoolClaim<Request>>\')\nraw += \'pub type NativePoolClaim = PoolClaim<NativePoolClaimRequest>;\\n\'\nraw += \'pub type NativePoolCleanup = PoolCleanup<NativePoolClaimRequest>;\\n\'\nwrite(\'sandbox/raw_home.rs\', raw)\n\nwrite(\'sandbox/stored.rs\',\n      \'use crate::ids::*;\\nuse crate::profiles::*;\\nuse vstd::prelude::*;\\n\'\n      \'use super::raw_home::{HomeVolumeReceipt, HomeVolumeRequest, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup};\\n\'\n      + record(layer2, \'src/sandbox/home.rs\', \'SandboxHome\', opaque=True)\n      + record(layer2, \'src/sandbox/home_native.rs\', \'SandboxNativePool\', opaque=True)\n      + record(domain, \'src/runtime_binding.rs\', \'RuntimeBinding\')\n      + record(layer2, \'src/sandbox/execution.rs\', \'ProvisioningExecution\', True)\n      + record(layer2, \'src/sandbox/service.rs\', \'SandboxOrigin\')\n      + record(layer2, \'src/sandbox/warmup.rs\', \'WarmSandboxState\', True)\n      + record(layer2, \'src/sandbox/warmup.rs\', \'WarmSandboxPlan\')\n      + record(layer2, \'src/sandbox/warmup.rs\', \'WarmSandbox\')\n      + records(layer2, \'src/sandbox/warmup/hierarchy.rs\', (\n          (\'WarmAgent\', False), (\'WarmWorkspace\', False), (\'WarmWorkspacePlan\', False),\n      ))\n      + record(layer2, \'src/sandbox/agent_work.rs\', \'ResolvedAgentSkill\'))\n\nchecks = (\n    \'sandbox/home/equality.rs\',\n    \'sandbox/prepared_lineage.rs\',\n    \'sandbox/prepared_lineage/equality.rs\',\n    \'sandbox/prepared_lineage/fields.rs\',\n)\nfor path in checks:\n    source = get(layer2, \'src/\' + path)\n    if path == \'sandbox/prepared_lineage.rs\':\n        # Keep the exact declarations and all four checked comparisons. The\n        # original raw wrapper functions stay in the native production module.\n        start = source.index(\'// formal: no decision\')\n        end = source.index(\'// Rule —\', start)\n        source = source[:start] + \'\\n\' * source[start:end].count(\'\\n\') + source[end:]\n        source = source.replace(\'observe_prepared_home, \', \'\').replace(\'Sandbox, WarmSandbox\', \'WarmSandbox\')\n    write(path, source)\n    write(path[:-3] + \'_spec.rs\', get(layer2, \'src/\' + path[:-3] + \'_spec.rs\'))\n\nwrite(\'sandbox/mod.rs\', \'\'\'pub mod raw_home;\npub mod stored;\npub use stored::*;\npub mod home {\n    pub mod equality;\n    pub use equality::*;\n}\npub use home::*;\npub mod prepared_lineage;\npub use prepared_lineage::*;\npub use prepared_lineage::equality::*;\npub use prepared_lineage::fields as prepared_lineage_fields;\n\'\'\')\n\nclients = [\'prepared_home_equality_client\', \'prepared_lineage_client\', \'prepared_lineage_projection_client\']\nfor client in clients:\n    write(client + \'.rs\', get(layer2, f\'formal/client/{client}.rs\'))\nprefix = \'\'\'#![feature(proc_macro_hygiene)]\nextern crate self as cma_types;\nextern crate self as cma_sandbox_domain;\npub mod ids;\npub use ids::*;\npub mod profiles;\npub mod sandbox;\n\'\'\'\nmounts = \'\'.join(f\'mod {client};\\n\' for client in clients)\nwrite(\'lib.rs\', prefix)\nwrite(\'linked.rs\', prefix + \'extern crate self as layer2_core;\\n\' + mounts)\nwrite(\'independent.rs\', mounts)\nwrite(\'mount.json\', json.dumps({\n    \'crate\': layer2, \'commit\': args.head, \'files\': checks, \'clients\': clients,\n    \'provider_foreign_declarations\': f\'k8s-openapi {version} {release}\',\n    \'k8s_openapi_cargo_checksum\': checksum, \'k8s_openapi_sources_sha256\': k8s_digest,\n    \'test\': \'prepared_lineage::\',\n}, indent=2) + \'\\n\')\n'
LINEAGE_LOWER_HELPER = '"""Export the exact checked Wire, Contract, Adapter and Layer 3 Home rule slices."""\n\nimport argparse\nfrom pathlib import Path\nimport re\nimport subprocess\nimport sys\n\nparser = argparse.ArgumentParser(description=__doc__)\nparser.add_argument("repo", type=Path)\nparser.add_argument("pin")\nparser.add_argument("out", type=Path)\nargs = parser.parse_args()\nrepo = args.repo.resolve()\nsys.path.insert(0, str(repo / ".agents/skills/verify/lib"))\nfrom proof_engine import run\nwork = args.out.resolve()\nwork.mkdir(parents=True, exist_ok=False)\npin = subprocess.check_output(["git", "-C", repo, "rev-parse", args.pin], text=True).strip()\nprint(f"Proof source {pin}", flush=True)\n\n\ndef source(crate, path):\n    return subprocess.check_output(\n        ["git", "-C", repo, "show", f"{pin}:api/crates/{crate}/{path}"], text=True,\n    )\n\n\ndef write(path, text):\n    dest = work / path\n    dest.parent.mkdir(parents=True, exist_ok=True)\n    dest.write_text(text)\n\n\ndef slice_item(text, signature):\n    lines = text.splitlines(keepends=True)\n    start, = (i for i, line in enumerate(lines) if re.match(signature, line))\n    end = start + 1 if lines[start].rstrip().endswith(";") else lines.index("}\\n", start) + 1\n    while start and lines[start - 1].startswith(("#[", "// Rule")):\n        start -= 1\n    return "".join(lines[start:end])\n\n\ndef take(crate, path, dest, before=None, after=None):\n    text = source(crate, path)\n    if before is not None:\n        text = before + text\n    if after is not None:\n        text = text.split(after, 1)[0] + "}\\n"\n    write(dest, text)\n\n\ndef export(library, path, dependencies=()):\n    params = [*flags, *imports(dependencies), "--crate-name", library, path]\n    result = run(work, [*params, "--compile", "--export", f"{library}.vir"])\n    print(library, "producer", result["verification-results"], flush=True)\n    return params\n\n\ndef imports(libraries):\n    return [\n        part for name in libraries for part in (\n            "--extern", f"{name}=lib{name}.rlib", "--import", f"{name}={name}.vir",\n        )\n    ]\n\n\nflags = ["--edition", "2021", "--crate-type", "lib", "--num-threads", "1", "-L", "dependency=."]\nfeature = "#![feature(proc_macro_hygiene)]\\n"\nwire = "cma-runtime-wire"\nwire_record = source(wire, "src/home_volume.rs")\nscope = wire_record[wire_record.index("impl HomeVolumeScope {"):wire_record.index("    pub fn from_authority(")]\nwrite("wire/home_volume.rs",\n      "use vstd::prelude::*;\\ninclude!(\\"home_volume_spec.rs\\");\\n" +\n      "".join(slice_item(wire_record, rf"^pub (?:enum|struct) {name}\\b") for name in (\n          "HomeVolumeScope", "HomeVolumeMode", "HomeVolumePolicy", "HomeVolumeRequest",\n      )) + scope + "}\\n")\ntake(wire, "src/home_volume_spec.rs", "wire/home_volume_spec.rs",\n     after="pub open spec fn volume_identifier_rule")\nfor name in ("home_request_equality.rs", "home_request_equality_spec.rs"):\n    take(wire, f"src/{name}", f"wire/{name}")\nwrite("wire/lib.rs", feature + "pub mod home_volume;\\npub mod home_request_equality;\\n")\nexport("cma_runtime_wire", "wire/lib.rs")\n\ncontract = "cma-sandbox-contract"\nnative = source(contract, "src/native_authority.rs")\nbegin = native.index("#[cfg(verus_keep_ghost)]")\nend = native.index("/// An absent claim")\nwrite("contract/native_authority.rs", native[begin:end])\ntake(contract, "src/native_authority_spec.rs", "contract/native_authority_spec.rs",\n     after="pub open spec fn claim_request_agrees")\nmembers = source(contract, "src/native_pool.rs")\nwrite("contract/native_pool.rs", "use vstd::prelude::*;\\n" + slice_item(members, r"^pub struct NativePoolMember "))\nwrite("contract/lib.rs", feature + "pub mod native_authority;\\npub mod native_pool;\\n")\nexport("cma_sandbox_contract", "contract/lib.rs")\n\nadapter = "cma-sandbox-adapter"\nfor name in ("retained_native_identity.rs", "retained_native_identity_spec.rs"):\n    take(adapter, f"src/{name}", f"adapter/{name}")\nwrite("adapter/lib.rs", feature + "pub mod retained_native_identity;\\n")\nexport("cma_sandbox_adapter", "adapter/lib.rs", ("cma_sandbox_contract",))\n\nlayer3 = "layer3-adapter"\nfacade = source(layer3, "src/agent_sandbox/mod.rs")\nstart = facade.index("pub use cma_sandbox_adapter::retained_native_identity::{")\nend = facade.index("pub use model::{native_member_identity", start)\nwrite("layer3/agent_sandbox.rs", facade[start:end])\nfor name in ("prepared_equality.rs", "prepared_equality_spec.rs"):\n    take(layer3, f"src/home_volume/{name}", f"layer3/home_volume/{name}")\nhome = source(layer3, "src/home_volume.rs")\nstart = home.index("mod prepared_equality;")\nend = home.index("use cma_sandbox_contract::home_receipt")\nwrite("layer3/home_volume.rs", home[start:end] + "pub use cma_runtime_wire::home_volume::HomeVolumeRequest;\\n")\nlib = source(layer3, "src/lib.rs")\nstart = lib.index("pub use home_volume::{\\n    observe_prepared_volume_receipt,")\nend = lib.index("\\n", lib.index("pub use home_volume::{prepared_volume_receipt_equal, volume_request_equal};", start))\nexports = lib[start:end].replace("    observe_prepared_volume_receipt, ", "    ")\nroot = feature + "pub mod agent_sandbox;\\nmod home_volume;\\n" + exports + "\\npub use home_volume::HomeVolumeRequest;\\n"\nwrite("layer3/lib.rs", root)\nclient = "layer3/prepared_volume_receipt_client.rs"\ntake(layer3, "formal/client/prepared_volume_receipt_client.rs", client)\nwrite("layer3/linked.rs", root + "extern crate self as layer3_adapter;\\nmod prepared_volume_receipt_client;\\n")\nwrite("layer3/independent.rs", "mod prepared_volume_receipt_client;\\n")\ndependencies = ("cma_runtime_wire", "cma_sandbox_contract", "cma_sandbox_adapter")\nparams = export("layer3_adapter", "layer3/lib.rs", dependencies)\nsummary = run(work, [*flags, *imports((*dependencies, "layer3_adapter")), "--crate-name",\n                     "formal_consumer", "layer3/independent.rs"])["verification-results"]\nprint("Layer 3 independent", summary, flush=True)\nlinked = [*params[:-1], "layer3/linked.rs"]\nprint("Layer 3 linked", run(work, linked)["verification-results"], flush=True)\npredicate = "prepared_volume_receipt_result"\nfor kind in ("body", "definition"):\n    patchname = f"{predicate}-{kind}.patch"\n    patch = source(layer3, f"formal/negative/{patchname}")\n    relative = patch.splitlines()[0].removeprefix("--- a/src/")\n    target = f"layer3/{relative}"\n    patch = patch.replace(f"a/src/{relative}", f"a/{target}").replace(f"b/src/{relative}", f"b/{target}")\n    write(patchname, patch)\n    git = ["git", "apply", "--unidiff-zero"]\n    subprocess.run([*git, patchname], cwd=work, check=True)\n    try:\n        file, marker, message = (target, f"ensures {predicate}(", "postcondition not satisfied") if kind == "body" else (\n            client, f"checks {predicate} with ", "assertion failed")\n        line, = (i for i, text in enumerate((work / file).read_text().splitlines(), 1) if marker in text)\n        run(work, linked, expect=(message, {(file, line)}))\n        print(f"{patchname} refused at {file}:{line}", flush=True)\n    finally:\n        subprocess.run([*git, "--reverse", patchname], cwd=work, check=True)\nprint("Layer 3 restored", run(work, linked)["verification-results"], flush=True)\n'

import os

LINEAGE_HOME = "801df2b7ee7ce6e60cbd56a0da1f1a7a51dc16d9"
LINEAGE_SOURCE = "a895884ddba040b7940c905be03a8c38e696b105"
LIBRARIES = ("cma_runtime_wire", "cma_sandbox_contract", "cma_sandbox_adapter", "layer3_adapter")


def run_lineage(replay, engine, units, assertions, mutate, crate, product_root, root_helper, lower_helper):
    candidates = [u for u in units.UNITS["layer2-core"] if u.name == "prepared Home and lineage"]
    unit, = candidates
    assert replay.args.source == LINEAGE_SOURCE
    assert replay.args.shards == 1 and replay.args.shard == 0
    assert len(unit.files) == 4 and len(unit.clients) == 3
    with TemporaryDirectory(prefix="prepared-lineage-") as scratch:
        scratch = Path(scratch)
        work = scratch / "unit"
        lower = scratch / "providers"
        for name, content in [("prepare-root.py", root_helper), ("prepare-lower.py", lower_helper)]:
            (scratch / name).write_text(content)
        tool_cache = product_root / "api/target/openchrono/tools"
        env = {**os.environ, "CARGO_HOME": str(tool_cache / "cargo"), "RUSTUP_HOME": str(tool_cache / "rustup")}
        env["PATH"] = str(tool_cache / "bin") + os.pathsep + env["PATH"]
        subprocess.run([sys.executable, "-B", scratch/"prepare-root.py", product_root, LINEAGE_SOURCE, work], env=env, check=True)
        subprocess.run([sys.executable, "-B", scratch/"prepare-lower.py", product_root, LINEAGE_HOME, lower], env=env, check=True)
        mount = json.loads((work/"mount.json").read_text())
        assert set(mount["files"]) == set(unit.files)
        assert {name + ".rs" for name in mount["clients"]} == set(unit.clients)
        assert mount["commit"] == LINEAGE_SOURCE
        known = {rel for rel in replay.registered if Path(rel).stem.rsplit("-",1)[0] in {
            key for client in unit.clients for key in assertions(work/client)
        }}
        claims = units.registrations(crate, (unit,), assertions, known)
        assert len(known) == 76 and len(claims) == 38
        assert known == set(replay.planned_controls)

        flags = [*units.FLAGS, "-L", f"dependency={lower}"]
        for name in LIBRARIES:
            flags += ["--extern",f"{name}={lower}/lib{name}.rlib","--import",f"{name}={lower}/{name}.vir"]
        produce = [*flags,*units.exported("layer2_core","lib.rs")]
        independent = [*flags,"--crate-name","formal_consumer",*units.imported("layer2_core"),"independent.rs"]
        linked = [*flags,"--crate-name","layer2_core","linked.rs"]
        retained = {path: path.read_bytes() for path in work.rglob("*.rs")}
        for command, label, output in (
            (produce, "producer", replay.producers),
            (independent, "client", replay.clients),
            (linked, "linked", replay.linked_clients),
        ):
            result = engine.run(work, command, extra_env=env)["verification-results"]
            entry = {"file": unit.name, "target": label, "sources": list(unit.files),
                     "verification_results": result}
            output.append(entry)
            print(label, json.dumps(entry), flush=True)

        for rel in replay.planned_controls:
            key, kind = Path(rel).stem.rsplit("-",1)
            _, client, line, predicate, _ = claims[key]
            patch = crate / "formal" / rel
            head = patch.read_text().splitlines()[0]
            assert head.startswith("--- a/src/")
            source = head.removeprefix("--- a/src/")
            bound = set(unit.files) if kind == "body" else {units.spec(name) for name in unit.files}
            assert source in bound
            path = work/source
            original = retained[path].decode()
            if kind == "body":
                statement, name = units.statement_site(original,predicate)
                expected = ("postcondition not satisfied",{(source,statement)})
            else:
                name, expected = predicate, ("assertion failed",{(client,line)})
            path.write_text(mutate(patch,original,source,{units.interior(original,name)}))
            try:
                engine.run(work,linked,expected,extra_env=env)
            finally:
                path.write_bytes(retained[path])
            replay.controls.append(rel)
            print("control refused", rel, sorted(expected[1]), flush=True)
        assert all(path.read_bytes() == data for path,data in retained.items())
        print("restored",engine.run(work,linked,extra_env=env)["verification-results"],flush=True)
        replay.scope = "named-prepared-home-and-lineage-unit"
        replay.producer_sources = [f"api/crates/layer2-core/src/{p}" for p in unit.files]



def parse_args():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("crate")
    parser.add_argument("output_directory", nargs="?", type=Path)
    parser.add_argument("--source", default="c08b950b631c1ee9d34b2eb72b254500616cccfe")
    parser.add_argument("--checker", default="1de8afd7c72379532350975545a1926fa2f481e9")
    parser.add_argument("--result", type=Path)
    parser.add_argument("--inventory-receipt", type=Path)
    parser.add_argument("--shard", type=int, default=0)
    parser.add_argument("--shards", type=int, default=1)
    return parser.parse_args()


def git(root, *args):
    return subprocess.check_output(["git", "--no-replace-objects", "-C", str(root), *args], text=True).strip()


def qualified_source(root, args):
    skill = ".agents/skills/verify"
    if git(root, "rev-parse", "HEAD") != args.source:
        raise ValueError("HEAD must be the exact requested product commit")
    git(root, "diff", "--exit-code", args.source, "--", ".", f":(exclude){skill}")
    git(root, "diff", "--exit-code", args.checker, "--", skill)
    if git(root, "ls-files", "--others", "--exclude-standard"):
        raise ValueError("Use the disposable product checkout with the frozen Verify overlay")
    return git(root, "rev-parse", args.source + "^{tree}"), git(root, "rev-parse", f"{args.checker}:{skill}")


proofroot = types.ModuleType("proofroot")
exec(PROOFROOT, proofroot.__dict__)
REDUCED = proofroot.REDUCED
units = sys.modules["units"] = types.ModuleType("units")
exec(UNITS, units.__dict__)


def bind_layer2_proof_dependencies(cargo_inputs):
    """Use paired Verus exports for the two ghost-only Pause dependencies."""
    load_registrations = cargo_inputs.import_registrations
    aliases = ("cma_sandbox_domain", "cma_operation_runner")

    def registrations(package):
        declared = load_registrations(package)
        if package["name"] != "layer2-core":
            return declared
        caller = ("lib", "layer2_core")
        layer2_imports = {**declared.get(caller, {})}
        for alias in aliases:
            layer2_imports.setdefault(alias, {
                "caller": caller[1],
                "caller_kind": caller[0],
                "alias": alias,
                "package": alias.replace("_", "-"),
                "version": "0.1.0",
                "library": alias,
                "crate_types": ["lib"],
                "features": [],
            })
        # Let Cargo's replay resolver check the normal dependency fingerprints,
        # features, and package identities before replacing either rlib.
        return {**declared, caller: layer2_imports}

    cargo_inputs.import_registrations = registrations


def allow_long_application_build(cargo_inputs):
    """Give only the application's Cargo build more time; metadata and Verus keep their own limits."""
    source, limit = inspect.getsource(cargo_inputs.cargo), "timeout=600,"
    if source.count(limit) != 1:
        raise ValueError("The pinned Cargo step changed its time limit")
    source = source.replace(limit, 'timeout=2700 if args[0] == "build" else 600,')
    exec(compile(source, cargo_inputs.__file__, "exec"), vars(cargo_inputs))


def allow_long_verification(engine):
    """Give each Verus call 600 seconds. A wrong version must still be refused at its place, and a call that runs out of time stays a failure."""
    source, limit = inspect.getsource(engine.run), "timeout=180,"
    if source.count(limit) != 1:
        raise ValueError("The pinned Verus step changed its time limit")
    exec(compile(source.replace(limit, "timeout=600,"), engine.__file__, "exec"), vars(engine))


def without_stored_format(text):
    """The product's own declaration for a root without serde: the same variants and names, only the serde attributes are left out."""
    lines = [line for line in text.splitlines() if not line.strip().startswith("#[serde(")]
    plain = "".join(line.replace(", Serialize, Deserialize)]", ")]") + "\n" for line in lines)
    if re.search(r"serde|Serialize", plain) or len(lines) == len(text.splitlines()):
        raise ValueError("The stored format of a proof type changed its form")
    return plain


LAYER2_LEDGER_INPUTS = {
    "ledger_maintenance": ("ledger_maintenance_validation", "impl LedgerMaintenancePhaseV1"),
    "agent_ledger_recovery": ("agent_ledger_recovery_validation", "pub enum LedgerRecoveryPhaseV1"),
}


def layer2_ledger_carrier(source, before):
    """Use the original rule mounts, constants and enums from R005's isolated root."""
    start = source.index("#[cfg(verus_keep_ghost)]")
    text = source[start:source.index(before, start)]
    if before == "pub enum LedgerRecoveryPhaseV1":
        text = text[:text.rindex("\n#[derive")]
    return without_stored_format(text)


@contextmanager
def layer2_client_layout(crate):
    """Mount the original independent files beside the existing Layer 2 client."""
    root = crate / "formal/client/client.rs"
    marker = 'include!("pause_marker_client.rs");'
    if crate.name != "layer2-core" or not root.is_file():
        yield
        return
    saved = root.read_text()
    if saved.count(marker) > 1:
        raise ValueError("Expected one Layer 2 Pause marker client include")
    module = 'mod pause_marker_client { use vstd::prelude::*; ' + marker + ' }'
    layout = saved.replace(marker, module)
    for validation, _ in LAYER2_LEDGER_INPUTS.values():
        client = f"{validation}_client"
        if (root.parent / f"{client}.rs").is_file() and f"mod {client};" not in layout.splitlines():
            layout += f"\nmod {client};\n"
    try:
        if layout != saved:
            root.write_text(layout)
        yield
    finally:
        if layout != saved:
            root.write_text(saved)


class Replay:
    def __init__(self, checkout, args):
        self.checkout = checkout
        self.args = args
        self.producers = []
        self.clients = []
        self.controls = []
        self.failures = []
        self.planned_controls = []
        self.dependencies = []
        self.scope = "whole-producer"
        self.producer_sources = []
        self.registration_variances = {}
        self.registered = []
        self.linked_clients = []
        self.focused = []
        self.larger_limit = []
        self.reduced = {}
        self.original_mixed = {}
        self.exports = {}
        self.export_names = {}

    @contextmanager
    def stage(self, kind, subject):
        try:
            yield
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            finding = {"stage": kind, "subject": subject, "error": str(error)}
            self.failures.append(finding)
            print(json.dumps(finding), flush=True)

    def stopped(self):
        """A failed producer, client or linked client makes the part red. The controls after it cannot change that, so the part ends here."""
        if self.failures:
            print("stopped before the controls", json.dumps(self.failures[0]["stage"]), flush=True)
        return bool(self.failures)

    def producer(self, crate, target, work, *, dependency=False):
        vir_log = work / "vir"
        params = [*target.compiler_args, target.root, "--log", "vir", "--log-dir", str(vir_log)]
        if target.kind == "lib":
            params += ["--export", str(work / "product.vir"), "--compile", "--out-dir", str(work)]
        result = engine.run(crate, params, extra_env=target.env)
        entry = {"package": target.env["CARGO_PKG_NAME"], "target": target.name,
                 "verification_results": result["verification-results"]}
        (self.dependencies if dependency else self.producers).append(entry)
        print("producer", json.dumps(entry), flush=True)
        return vir_log / "crate.vir", result

    def export(self, dependency, work, target):
        # One export per compiled unit, so every user sees the same types.
        key = (dependency.package_id, dependency.features, dependency.fingerprint)
        if key in self.exports:
            return self.exports[key]
        target = self.with_indirect_imports(target)
        if dependency.crate.name == "cma-auth":
            # Export the same checked Auth rule modules as the Auth job.
            # Its service code relies on Layer 2's native cma_types identity.
            with self.producer_root(dependency.crate, target, record_scope=False) as root:
                self.producer(dependency.crate, root, work, dependency=True)
        else:
            self.producer(dependency.crate, target, work, dependency=True)
        library, vir = work / f"lib{target.name}.rlib", work / "product.vir"
        if not all(path.is_file() and path.stat().st_size for path in (library, vir)):
            raise ValueError(f"Missing verified export for {target.name}")
        self.exports[key] = library, vir
        self.export_names[target.name] = vir
        return library, vir

    def with_indirect_imports(self, target):
        """Import the verified export of every proved library that a direct proof dependency re-exports."""
        direct = {value.partition("=")[0] for flag, value in zip(target.args, target.args[1:]) if flag == "--import"}
        if not direct:
            return target
        extra = [word for name, vir in sorted(self.export_names.items()) if name not in direct and name != target.name
                 for word in ("--import", f"{name}={vir}")]
        return replace(target, args=[*target.args, *extra])

    def client(self, crate, target, work, source, claims=()):
        params = ["--crate-type", "lib", "--edition", target.edition, "--crate-name", "formal_consumer",
                  *target.args]
        if target.kind == "lib":
            params += ["--extern", f"{target.name}={work / f'lib{target.name}.rlib'}",
                       "--import", f"{target.name}={work / 'product.vir'}"]
        result = engine.run(crate, [*params, str(source.relative_to(crate))], extra_env=target.env)
        missing = set(claims) - success_names(result)
        if missing:
            raise ValueError(f"Missing independent client checks: {sorted(missing)}")
        entry = {"file": str(source.relative_to(crate)), "target": target.name,
                 "verification_results": result["verification-results"]}
        self.clients.append(entry)
        print("client", json.dumps(entry), flush=True)

    @contextmanager
    def producer_root(self, crate, target, *, record_scope=True):
        """Bind the complete registered rule-module set while omitting composition."""
        mixed = ()
        bridges = {}
        if crate.name == "cma-api-rest":
            modules = {
                "activity_request", "creation_key", "entity_tag", "http_problem", "model_lineage",
                "preference", "request_rules", "reservation", "runtime_update", "transfer_charge",
            }
            # Files with rules beside handlers. A source that is older than these rules has none of them.
            mixed = tuple(path for path in ("rest/notifications.rs", "rest/notifications/inbox.rs")
                          if (crate / "src" / path).is_file() and "verus_spec(" in (crate / "src" / path).read_text())
            children = {path.removesuffix(".rs") for path in mixed}
            exports = ('\n#[path = "rest/notifications.rs"]\npub mod notifications;' if mixed else "") + """
pub use activity_request::*;
pub use entity_tag::*;
pub use http_problem::*;
pub use request_rules::*;
pub use preference::prefer_field_matches;
"""
        elif crate.name == "cma-gateway":
            # Keep the complete Gateway rule tree and the product's proof exports.
            # Composition imports native Layer 2 types alongside verified Auth types.
            modules = {"rules", "response_rules"}
            children = {
                "rules/activity_admission", "rules/audit", "rules/audit_admission",
                "rules/binding_index", "rules/connection_receipts", "rules/delegated_admission",
                "rules/delegated_routes", "rules/provider_inventory", "rules/provider_keys",
                "rules/provider_observation", "rules/provider_readback", "rules/removal_inventory",
                "rules/target_text", "rules/transport",
            }
            exports = 'include!("lib_spec.rs");\n'
        elif crate.name == "cma-auth":
            modules = {
                "account_access_rules", "actor_rules", "credential_claims", "custody_rules",
                "fencing", "owner_grant_fence", "permissions", "redirect_rules", "rules",
                "standing_rules",
            }
            children = {"auth/browser_session_retry", "auth/owner_renewal_rules",
                        "auth/worker_credentials/audit_writer",
                        "account_access_rules/owner_refusal", "account_access_rules/service_connection"}
            modules |= {name for name in ("credit_hint_rules",) if (crate / "src" / f"{name}.rs").is_file()}
            hint = (crate / "src/auth/notification_credential.rs").is_file()
            children |= {"auth/notification_credential"} if hint else set()
            exports = """
pub mod auth {
    mod browser_session_retry;
HINT    pub mod owner_renewal_rules;
    mod worker_credentials {
        pub mod audit_writer;
    }
    include!("auth/browser_session_retry_exports_spec.rs");
    include!("auth/owner_renewal_rules_exports_spec.rs");
    include!("auth/worker_credentials_spec.rs");
}
""".replace("HINT", "    pub mod notification_credential;\n" if hint else "")
        elif crate.name == "layer2-core":
            modules = set()
            children = {"guild_shares/launch/grant_rules", "sandbox/agent_io/worker_renew_plan", "sandbox/binding/validation",
                        "sandbox/model_credit/funding_phase", "sandbox/prompt_start_rules", "sandbox/retirement_debt_rules", "sandbox/store/open_send_rules"}
            pause = ("lifecycle_write", "pause_authority", "pause_child", "pause_fences", "pause_logs", "pause_marker")
            children |= {f"sandbox/store/memory/transactions/{name}" for name in pause}
            ledger_modules = []
            for carrier, (validation, before) in LAYER2_LEDGER_INPUTS.items():
                if (crate / "src" / f"sandbox/{validation}.rs").is_file():
                    children.add(f"sandbox/{validation}")
                    original = (crate / "src" / f"sandbox/{carrier}.rs").read_text()
                    bridges[f"sandbox/standalone_{carrier}.rs"] = layer2_ledger_carrier(original, before)
                    ledger_modules.append(f'    #[path = "standalone_{carrier}.rs"]\n    pub mod {carrier};\n')
            if (crate / "src/sandbox/completed_turn_rules.rs").is_file():
                children.add("sandbox/completed_turn_rules")
                ledger_modules.append("    pub mod completed_turn_rules;\n")
            readback = "sandbox/agent_capacity_recovery/activation_readback"
            activation = ""
            if (crate / "src" / f"{readback}.rs").is_file():
                children.add(readback)
                source = (crate / "src/sandbox/agent_capacity_recovery/activation.rs").read_text()
                module = '#[path = "activation_readback.rs"]\nmod readback;'
                bridge = "#[cfg(verus_keep_ghost)]\npub use readback::capacity_activation_readback;"
                if module not in source or bridge not in source:
                    raise ValueError("The capacity activation re-export changed")
                bridges["sandbox/agent_capacity_recovery/standalone_activation.rs"] = module + "\n" + bridge + "\n"
                activation = ('    pub mod agent_capacity_recovery {\n'
                              '        #[path = "standalone_activation.rs"]\n'
                              '        pub mod activation;\n    }\n')
            exports = """
pub mod guild_shares { pub mod launch { pub mod grant_rules; } }
pub mod sandbox {
LEDGERACTIVATION    pub mod agent_io { pub mod worker_renew_plan; }
    pub mod binding {
        pub mod validation;
        include!("sandbox/binding/validation_exports_spec.rs");
    }
    pub mod model_credit { pub mod funding_phase; }
    pub mod prompt_start_rules;
    #[cfg(verus_keep_ghost)] use vstd::prelude::*;
EFFECT    pub mod retirement_debt_rules;
    pub mod store {
        pub mod open_send_rules;
PAUSE    }
}
""".replace("LEDGER", "".join(ledger_modules)).replace("ACTIVATION", activation).replace("EFFECT", without_stored_format(units.enum(crate.parent, "layer2-core/src/sandbox/agent_work.rs", "AgentEffect"))).replace("PAUSE", "".join(f'        #[path = "memory/transactions/{name}.rs"]\n        pub mod {name};\n' for name in pause))
        else:
            yield target
            return

        tracked = set(git(self.checkout.root, "grep", "-l", "-e", "verus_spec", self.args.source,
                          "--", str((crate / "src").relative_to(self.checkout.root))).splitlines())
        tracked = {path.split(":", 1)[1] for path in tracked}
        expected = {str((crate / "src" / f"{name}.rs").relative_to(self.checkout.root))
                    for name in modules | children}
        if crate.name == "layer2-core":
            # This rule reads two types that its crate does not show to Verus. It has its own small root below.
            apart = {f"api/crates/layer2-core/src/{path}" for unit in units.UNITS["layer2-core"] for path in unit.files}
            if not apart <= tracked:
                raise ValueError("The rule files with their own root changed")
            tracked -= apart
        if tracked != expected:
            raise ValueError(f"Standalone producer list differs from exact contracts: {sorted(tracked ^ expected)}")
        entry = crate / "src/standalone_proof_root.rs"
        with ExitStack() as restore:
            for relative, source in bridges.items():
                path = crate / "src" / relative
                with path.open("x") as bridge:
                    restore.callback(path.unlink)
                    bridge.write(source)
            for relative in mixed:
                path = crate / "src" / relative
                original = path.read_bytes()
                reduced = notification_rules(original.decode())
                self.original_mixed[path] = original.decode()
                restore.callback(path.write_bytes, original)
                restore.callback(self.original_mixed.pop, path)
                path.write_text(reduced)
                self.reduced.setdefault("reduced_files", []).append(relative)
            with entry.open("x") as root:
                restore.callback(entry.unlink)
                root.write("#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]\n")
                root.write("".join(f"pub mod {name};\n" for name in sorted(modules)))
                root.write(exports)
            if record_scope:
                self.scope = "registered-rule-modules"
                self.producer_sources = sorted(expected)
            yield replace(target, root="src/standalone_proof_root.rs")

    def source_clients(self, crate, target, work):
        for source in sorted((crate / "formal").glob("*.rs")):
            with self.stage("client", str(source.relative_to(crate))):
                params = ["--crate-type", "lib", "--edition", target.edition,
                          "--crate-name", "standalone_client", *target.args,
                          str(source.relative_to(crate))]
                if "feature(proc_macro_hygiene)" not in source.read_text():
                    params += ["--", "-Zcrate-attr=feature(proc_macro_hygiene)"]
                result = engine.run(crate, params, extra_env=target.env)
                entry = {"file": str(source.relative_to(crate)), "target": target.name,
                         "verification_results": result["verification-results"]}
                self.clients.append(entry)
                print("client", json.dumps(entry), flush=True)

    def standalone_roots(self, crate, target):
        """Independent proof roots that include their product module themselves."""
        for source in sorted((crate / "formal/standalone").glob("*.rs")):
            name = str(source.relative_to(crate))
            with self.stage("client", name):
                result = engine.run(crate, standalone_params(target, name))
                entry = {"file": name, "target": "standalone", "verification_results": result["verification-results"]}
                self.clients.append(entry)
                print("client", json.dumps(entry), flush=True)

    def run(self):
        with self.checkout.activated():
            packages = self.checkout.metadata()
            package = packages[self.args.crate]
            crate = Path(package["manifest_path"]).parent
            declared_patches = sorted(str(path.relative_to(crate / "formal"))
                                      for path in (crate / "formal").rglob("*.patch"))
            self.registered = declared_patches
            if not 0 <= self.args.shard < self.args.shards:
                raise ValueError("Invalid shard")
            self.planned_controls = declared_patches[self.args.shard::self.args.shards]
            if self.args.crate == "layer2-core" and self.args.source == LINEAGE_SOURCE:
                if not set(LINEAGE_CONTROLS) <= set(declared_patches):
                    raise ValueError("Missing prepared lineage controls")
                self.planned_controls = LINEAGE_CONTROLS[self.args.shard::self.args.shards]

            if self.args.crate == "layer2-core" and self.args.source == LINEAGE_SOURCE:
                from dataclasses import make_dataclass
                target = make_dataclass("ProducerRoot", ["root"])("src/lib.rs")
                with self.producer_root(crate, target):
                    pass  # Keep the full source-contract roster check.
                run_lineage(self, engine, units, assertions, mutate, crate, self.checkout.root,
                            LINEAGE_ROOT_HELPER, LINEAGE_LOWER_HELPER)
                return
            if self.args.crate in {"cma", "layer3-adapter"}:
                units.run_units(self, engine, assertions, mutate, crate)
                return
            targets = cargo_inputs.build(package, self.checkout.api, self.checkout.api)
            if not targets:
                raise ValueError("No Cargo product target")
            if self.args.crate == "layer2-core" and self.args.shard == 0:
                units.run_units(self, engine, assertions, mutate, crate, every_source=False)
            for target in targets:
                if self.stopped():
                    return
                with ExitStack() as stack, self.stage("producer", target.name):
                    replay, _ = engine.prepare_proof_inputs(target, stack, diagnostic_export=self.export)
                    replay = stack.enter_context(self.producer_root(crate, self.with_indirect_imports(replay)))
                    if crate.name in REDUCED:
                        stack.enter_context(proofroot.proof_modules(crate / "src", self.reduced, crate.name.replace("-", "_")))
                        self.scope = "all-proof-modules-without-composition"
                        self.producer_sources = self.reduced["proof_files"]
                        print("proof modules", len(self.reduced["proof_files"]), "reduced files", len(self.reduced["reduced_files"]),
                              "contracts outside", self.reduced["contract_files_outside_the_tree"], flush=True)
                        if self.reduced["contract_files_outside_the_tree"]:
                            raise ValueError("A contract file is outside the module tree")
                    work = Path(stack.enter_context(TemporaryDirectory()))
                    vir, positive = self.producer(crate, replay, work)
                    if crate.name == "cma-runtime" and target.kind == "bin" and target.name == "layer4_runtime":
                        if positive["verification-results"]["verified"] != 0:
                            raise ValueError("Runtime binary has registered statements and needs its own client")
                        continue
                    stack.enter_context(layer2_client_layout(crate))
                    client_dir = crate / "formal/client"
                    client_root = client_dir / "client.rs"
                    with self.stage("client", target.name):
                        if client_root.is_file():
                            claims = replay_assertions(crate, client_dir, self.registration_variances)
                            self.client(crate, replay, work, client_root,
                                        registered_client_names(client_root, claims.values()))
                        else:
                            for client in sorted(client_dir.glob("*.rs")):
                                with self.stage("client", client.name):
                                    if client.name != "open.rs":
                                        self.client(crate, replay, work, client)
                    if self.stopped():
                        return
                    self.source_clients(crate, replay, work)
                    self.standalone_roots(crate, replay)
                    if client_root.is_file() and self.args.shard == 0:
                        with self.stage("linked", target.name), linked_client(crate, replay):
                            result = engine.run(crate, [*replay.compiler_args, replay.root], extra_env=replay.env)
                            entry = {"target": target.name, "verification_results": result["verification-results"]}
                            self.linked_clients.append(entry)
                            print("linked", json.dumps(entry), flush=True)
                    if self.stopped():
                        return
                    if self.planned_controls:
                        with self.stage("controls", target.name):
                            run_registered(self, crate, replay, vir)


def paths_from_vir(crate, target, log):
    """Bind controls to local compiled Verus items without building an inventory."""
    from inventory import (VIR_FUNCTION_RECORD, VIR_SPAN, VIR_FUNCTION, spec_identity,
                           vir_fields, vir_items, vir_list, vir_claim, vir_closure_claims)
    functions, specs = [], []
    for record in vir_items(log):
        head = VIR_FUNCTION_RECORD.match(record)
        if not head:
            continue
        path = VIR_SPAN.fullmatch(head[1])
        if not path or not path["file"].startswith("src/"):
            continue
        fields = vir_fields(vir_list(vir_list(record)[2])[1:])
        declaration = VIR_FUNCTION.fullmatch(fields.get(":name", ""))
        if not declaration or not declaration[1].startswith(target.name + "::"):
            continue
        name = spec_identity(declaration[1])
        parts = vir_list(fields.get(":body", "None"))
        body = VIR_SPAN.fullmatch(parts[1]) if len(parts) >= 3 and parts[0] == "@@" else None
        if not body or body["file"] != path["file"] or not body["end_line"]:
            continue
        first, last = int(body["line"]), int(body["end_line"])
        bounds = (first, last) if first == last else (first + 1, last - 1)
        rel = path["file"].removeprefix("src/")
        if fields.get(":mode") == "Spec":
            specs.append((name, rel, bounds))
            continue
        if fields.get(":mode") != "Exec":
            continue
        ensures = vir_list(fields.get(":ensure", ""))
        calls = vir_list(ensures[1]) if len(ensures) == 3 and ensures[0] == "tuple" else []
        postconditions = []
        for call in calls:
            try:
                predicate, statement = vir_claim(call, target.name, name,
                                                 returns=fields.get(":outer_ret", "None"))
                if statement["file"] == path["file"]:
                    postconditions.append((predicate, int(statement["line"])))
            except Refusal:
                continue
        nested = {}
        if "NonSpecClosure" in fields[":body"]:
            lines = (crate / path["file"]).read_text().rstrip("\n").split("\n")
            offsets = [0]
            for text in lines:
                offsets.append(offsets[-1] + len(text.encode()) + 1)
            nested = vir_closure_claims(fields[":body"], path["file"], target.name, name, lines, offsets)
        for predicate, line in postconditions or [("", None)]:
            functions.append((name, predicate, rel, bounds, line, nested))
    return functions, specs


def other_postconditions(crate, target, log, functions):
    """Every single call to a local predicate in a compiled postcondition, for contracts with more than one clause."""
    from inventory import (VIR_FUNCTION, VIR_FUNCTION_RECORD, VIR_SPAN, spec_identity, vir_fields, vir_items, vir_list)
    call = re.compile(r"\(CallTarget\s+Fun\s+\(CallTargetKind\s+Static\s*\)\s+\(Fun\s+:path\s+([^\s)]+)\s*\)")  # the log wraps its lines by width
    known = {row[0]: row for row in functions}
    found = []
    for record in vir_items(log):
        head = VIR_FUNCTION_RECORD.match(record)
        if not head:
            continue
        fields = vir_fields(vir_list(vir_list(record)[2])[1:])
        declaration = VIR_FUNCTION.fullmatch(fields.get(":name", ""))
        if not declaration or spec_identity(declaration[1]) not in known:
            continue
        owner, _, filename, bounds, _, _ = known[spec_identity(declaration[1])]
        ensures = vir_list(fields.get(":ensure", ""))
        for expression in vir_list(ensures[1]) if len(ensures) == 3 and ensures[0] == "tuple" else []:
            form = vir_list(expression)
            span = VIR_SPAN.fullmatch(form[1]) if len(form) == 4 and form[0] == "@@" else None
            if span and span["file"] == f"src/{filename}":
                for path in {spec_identity(p) for p in call.findall(expression) if p.startswith(target.name + "::")}:
                    found.append((path, filename, bounds, int(span["line"])))
    return found


def standalone_params(target, source):
    return ["--crate-type", "lib", "--edition", target.edition, "--num-threads", "2", source]


# Controls of functions that only the standalone root calls: the patched file, the proof root and the one exact refusal.
STANDALONE_CONTROLS = {
    ("cma-sandbox-domain", "negative/backup-counter-body.patch"):
        ("src/backup_retention.rs", "formal/standalone/../../src/backup_retention.rs", 14, "postcondition not satisfied"),
    ("cma-sandbox-domain", "negative/backup-counter-definition.patch"):
        ("src/backup_retention_spec.rs", "formal/standalone/backup_retention.rs", 17, "assertion failed"),
    ("cma-sandbox-domain", "negative/backup-claim-authority-body.patch"):
        ("src/backup_retention.rs", "formal/standalone/../../src/backup_retention.rs", 24, "postcondition not satisfied"),
    ("cma-sandbox-domain", "negative/backup-claim-authority-definition.patch"):
        ("src/backup_retention_spec.rs", "formal/standalone/backup_retention.rs", 31, "assertion failed"),  # `==>` still keeps the refusals of line 26
}


def standalone_control(crate, target, rel, site):
    patched, refused, line, reason = site
    patch = crate / "formal" / rel
    if patch.read_text().splitlines()[0] != f"--- a/{patched}":
        raise ValueError(f"Unexpected control source in {rel}")
    path = crate / patched
    original = path.read_bytes()
    try:
        for check in (["--check"], []):
            subprocess.run(["git", "apply", "--unidiff-zero", *check, str(patch)], cwd=crate, check=True)
        if path.read_bytes() == original:
            raise ValueError(f"Patch did not change the registered source: {rel}")
        engine.run(crate, standalone_params(target, "formal/standalone/backup_retention.rs"), (reason, {(refused, line)}))
    finally:
        path.write_bytes(original)


def select_specs(specs, predicate):
    return [entry for entry in specs if entry[0] == predicate
            or ("::" not in predicate and entry[0].rsplit("::", 1)[-1] == predicate)]


def registered_client_names(root, claims):
    declarations = [(path or f"{module}.rs", module) for path, module in re.findall(
        r'^(?:#\[path = "([^"]+)"\]\n)?(?:#\[[^\n]*\]\n)*(?:pub )?mod (\w+);$', root.read_text(), re.M)]
    declarations.extend((filename, module) for module, filename in re.findall(
        r'^mod (\w+) \{ use vstd::prelude::\*; include!\("([^"]+)"\); \}$', root.read_text(), re.M))
    by_file = {}
    for filename, module in declarations:
        if filename in by_file:
            raise ValueError(f"Duplicate client module selector for {filename}")
        by_file[filename] = module
    included = set(re.findall(r'^\s*include!\("([^"]+)"\);$', root.read_text(), re.M))
    if included & by_file.keys():
        raise ValueError(f"Client file is both included and a module: {sorted(included & by_file.keys())}")
    for claim in claims:
        if claim.file == root.name:
            yield claim.client
        elif claim.file in included:
            # Some included files hold their examples in one inner module of the same name.
            wrapper = re.match(r"(?:pub )?mod (\w+) \{\n", (root.parent / claim.file).read_text())
            yield f"{wrapper[1]}::{claim.client}" if wrapper and not claim.client.startswith(wrapper[1] + "::") else claim.client
        else:
            module = by_file[claim.file]
            yield claim.client if claim.client.startswith(module + "::") else f"{module}::{claim.client}"


def replay_assertions(crate, directory, variances):
    if crate.name != "cma-api-rest":
        return assertions(directory)

    refused = []
    claims = assertions(directory, refusals=refused)
    if not refused:
        return claims
    # The frozen REST client puts the marker on the closing line of a
    # two-line assertion. Accept only that exact source pair in this replay.
    key = "subscription_caller_rule"
    if [(e.code, str(e), e.fields) for e in refused] != [
        ("PROOF-CLIENT", f"ambiguous assertion {key}", {"control": key})
    ]:
        raise refused[0]
    lines = (directory / "client.rs").read_text().splitlines()
    opening = "    assert(required && !person && id.is_some() && digest.is_some()"
    closing = ("        && id.unwrap()@.len() > 0 && digest.unwrap()@.len() > 0 "
               "==> plan == CheckOutside(id.unwrap(), digest.unwrap())); "
               "// checks subscription_caller_rule with check_subscription_caller "
               "in personal_key_route_rules_preserve_port_decisions")
    matches = [line for line, pair in enumerate(zip(lines, lines[1:]), 1)
               if pair == (opening, closing)]
    if len(matches) != 1 or key in claims:
        raise refused[0]
    claims[key] = Assertion(key, "check_subscription_caller", matches[0],
                            "personal_key_route_rules_preserve_port_decisions")
    variances[key] = {"file": "formal/client/client.rs", "assertion_line": matches[0],
                      "marker_line": matches[0] + 1, "stock_refusal": str(refused[0])}
    return claims


def control_site(crate, patch, claim, functions, specs, others=(), variances=None):
    with patch.open() as source:
        header = re.fullmatch(r"--- a/src/([^\n]+)\n", source.readline())
    if not header:
        raise ValueError(f"Invalid patch header for {patch.name}")
    filename = header[1]
    path = crate / "src" / filename
    if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(crate / "src"):
        raise ValueError(f"Control source is outside the product: {filename}")
    predicate = claim.predicate
    if patch.name.endswith("-definition.patch"):
        candidates = [entry for entry in select_specs(specs, predicate) if entry[1] == filename]
        if len(candidates) != 1:
            raise ValueError(f"Cannot bind specification {predicate} uniquely: {candidates}")
        return path, filename, {candidates[0][2]}, ("assertion failed", {(f"src/{claim.file}", claim.line)})
    if claim.scope == "closure":
        matches = [span for name, _, rel, _, _, nested in functions
                   if rel == filename and name == claim.owner
                   for key, span in nested.items() if key == predicate
                   or ("::" not in predicate and key.rsplit("::", 1)[-1] == predicate)]
        candidates = sorted({(line, (first, last) if first == last else (first + 1, last - 1))
                             for line, first, last in matches})
        message = "unable to prove post-condition of closure"
    else:
        candidates = [(line, bounds) for _, key, rel, bounds, line, _ in functions
                      if rel == filename and line is not None and
                      (key == predicate or ("::" not in predicate and key.rsplit("::", 1)[-1] == predicate))]
        message = "postcondition not satisfied"
    if not candidates and claim.scope != "closure":
        candidates = sorted({(line, bounds) for key, rel, bounds, line in others if rel == filename
                             and (key == predicate or ("::" not in predicate and key.rsplit("::", 1)[-1] == predicate))})
        if candidates and variances is not None:
            variances[patch.name] = {"bound_by": "another clause of the contract", "lines": [line for line, _ in candidates]}
    if not candidates:
        raise ValueError(f"Cannot bind a checked postcondition to {predicate} in {filename}")
    sites = {(f"src/{filename}", line) for line, _ in candidates}
    return path, filename, {bounds for _, bounds in candidates}, (message, sites)


@contextmanager
def linked_client(crate, target):
    root = crate / target.root
    original = root.read_bytes()
    directory = crate / "formal/client"
    added = []
    try:
        for client in sorted(directory.rglob("*.rs")):
            if client.name == "open.rs":
                continue
            destination = root.parent / client.relative_to(directory)
            if destination.exists():
                raise ValueError(f"Linked client collides with product source: {destination}")
            destination.parent.mkdir(parents=True, exist_ok=True)
            added.append(destination)
            shutil.copyfile(client, destination)
        alias = f"extern crate self as {target.name};\n" if target.kind == "lib" else ""
        root.write_bytes(original + f'\n{alias}#[path = "client.rs"]\nmod client;\n'.encode())
        yield
    finally:
        root.write_bytes(original)
        for path in reversed(added):
            path.unlink(missing_ok=True)


def notification_rules(source):
    reduced = proofroot.contract_items(source, {"NotificationProblem"}, follow_helpers=False)
    # The selected rule signatures name these enums. Their generated wire visitors
    # are outside this diagnostic; keep the exact variants and proof annotations.
    derives = re.compile(r"(?m)^#\[derive\(Deserialize, ToSchema\)\]\n#\[serde\(\n(?:[ \t]+[^\n]*\n)*\)\]\n(?=#\[cfg_attr\(verus_keep_ghost, verus_verify\)\]\n#\[doc\(hidden\)\]\npub enum (?:AudienceBody|LinkBody)\b)")
    reduced, count = derives.subn(lambda match: "\n" * match[0].count("\n"), reduced)
    if ("pub enum AudienceBody" in source and count != 2) or ("pub enum AudienceBody" not in source and count):
        raise ValueError("Unexpected notification DTO declaration in the rule source")
    return reduced


def refuse(replay, rel, crate, target, expected, module):
    """The whole crate first. If another function runs out of resources there, the module of the registered assertion alone."""
    try:
        engine.run(crate, [*target.compiler_args, target.root], expected, extra_env=target.env)
        return
    except Refusal as error:
        if "inconclusive verifier result" not in str(error) or "resource limit" not in str(error):
            raise
        first = str(error)
    strict, flags = engine.control_summary, engine.FLAGS
    # A larger limit only lets the unrelated functions end. The whole crate and the registered place stay the same.
    place = flags.index("--rlimit") + 1
    larger = type(flags)([*flags[:place], "400", *flags[place + 1:]])
    engine.FLAGS = larger
    try:
        engine.run(crate, [*target.compiler_args, target.root], expected, extra_env=target.env)
        entry = {"control": rel, "limit": "400", "site": sorted(map(list, expected[1])), "first": re.sub(r"\s+", " ", first)[:400]}
        replay.larger_limit.append(entry)
        print("control refused with a larger limit", json.dumps(entry), flush=True)
        return
    except Refusal as error:
        if "inconclusive verifier result" not in str(error) or "resource limit" not in str(error):
            raise
    finally:
        engine.FLAGS = flags
    flags_before, flags = flags, larger
    # Verus takes a single module only without this flag. The unchanged crate has passed with it.
    engine.FLAGS = type(flags)(flag for flag in flags if flag != "--no-cheating")
    # For a single module Verus reports no "success" and names the run partial. The errors themselves are checked unchanged.
    engine.control_summary = lambda result, summary, count: strict(
        result, {"success": summary.get("errors") == 0, **summary, "is-verifying-entire-crate": True}, count)
    try:
        engine.run(crate, [*target.compiler_args, target.root, "--verify-module", module], expected, extra_env=target.env)
    finally:
        engine.control_summary, engine.FLAGS = strict, flags_before
    entry = {"control": rel, "module": module, "site": sorted(map(list, expected[1])),
             "whole_crate": re.sub(r"\s+", " ", first)[:400]}
    replay.focused.append(entry)
    print("control refused in its module only", json.dumps(entry), flush=True)


def call_sites(stderr):
    """Verus reports a failed `matches!` assertion inside the standard macro. Read it at the macro call, as its own message does."""
    lines = []
    for line in stderr.split("\n"):
        if line.startswith('{"$message_type"') and '"expansion":{' in line:
            item = json.loads(line)
            for index, span in enumerate(item.get("spans") or []):
                primary = span["is_primary"]
                while span["file_name"].startswith("/rustc/") and span.get("expansion"):
                    span = span["expansion"]["span"]
                item["spans"][index] = {**span, "is_primary": primary}
            line = json.dumps(item)
        lines.append(line)
    return "\n".join(lines)


def source_assertions(crate):
    """Registered examples in client modules that a specification file of the crate itself declares: {control: (claim, module)}."""
    found = {}
    for path in sorted((crate / "src").rglob("*_client.rs")):
        if not re.search(r"// checks .+ with [\w:]+ in ", path.read_text()):
            continue
        owners = [spec for spec in path.parent.rglob("*_spec.rs") if re.search(rf"^mod {path.stem};$", spec.read_text(), re.M)]
        if len(owners) != 1:
            raise ValueError(f"No single specification declares {path}")
        module = "::".join([*owners[0].relative_to(crate / "src").with_name(owners[0].name.removesuffix("_spec.rs")).parts, path.stem])
        for key, claim in assertions(path).items():
            if key in found:
                raise ValueError(f"Registered twice in the source: {key}")
            found[key] = (replace(claim, file=path.relative_to(crate / "src").as_posix()), module)
    return found


# Patches of Layer 2 that are older than the rule that each control has the name of its predicate.
CONTROL_NAMES = {"layer2-core": {
    "binding": "grant_binding_result", "command_binding": "command_binding_result", "count": "grant_count_result",
    "grant_disabled": "grant_disabled_result", "grant_expiry": "grant_expiry_result", "grant_message": "grant_message_result",
    "question_state": "grant_question_state_result", "start_gate": "grant_start_gate_result", "usage_day": "grant_usage_day_result",
}}


def run_registered(replay, crate, target, vir):
    if Path(target.root).parent != Path("src"):
        raise ValueError(f"Unsupported standalone control target root: {target.root}")
    functions, specs = paths_from_vir(crate, target, vir.read_text())
    claims = replay_assertions(crate, crate / "formal/client", getattr(replay, "registration_variances", {}))
    inner = source_assertions(crate)
    if claims.keys() & inner.keys():
        raise ValueError(f"Registered twice: {sorted(claims.keys() & inner.keys())}")
    claims = {**claims, **{key: claim for key, (claim, _) in inner.items()}}
    names = CONTROL_NAMES.get(crate.name, {})
    if names.keys() & claims.keys():
        raise ValueError("An older control name is also a predicate")
    claims.update({name: claims[predicate] for name, predicate in names.items()})
    others = other_postconditions(crate, target, vir.read_text(), functions)
    for rel in replay.planned_controls:
        with replay.stage("control", rel):
            site = STANDALONE_CONTROLS.get((crate.name, rel))
            if site and (crate / "formal" / rel).stem.rpartition("-")[0] not in claims:  # once registered in the client it is an ordinary control
                standalone_control(crate, target, rel, site)
                replay.controls.append(rel)
                print("control refused", rel, flush=True)
                continue
            patch = crate / "formal" / rel
            key, separator, kind = patch.stem.rpartition("-")
            if not separator or kind not in {"body", "definition"} or key not in claims:
                raise ValueError(f"No exact client registration for {rel}")
            claim = claims[key]
            if crate.name == "layer2-core" and patch.name == "binding_id_shape-definition.patch":
                claim = replace(claim, predicate="binding_identifier")  # the shared definition below the registered one
            path, filename, ranges, expected = control_site(
                crate, patch, claim, functions, specs, others, replay.registration_variances)
            edited = [line[1:] for line in patch.read_text().splitlines()[2:]
                      if line.startswith(("+", "-"))]
            if "verus_spec" in "".join(edited):
                raise ValueError(f"Control edits a statement: {rel}")
            original = path.read_bytes()
            full_source = replay.original_mixed.get(path)
            changed = mutate(patch, full_source if full_source is not None else original.decode(), filename, ranges)
            if full_source is not None:
                changed = notification_rules(changed)
            try:
                path.write_text(changed)
                if kind == "definition" and key in inner:
                    # The registered example stands in a module of the crate itself, so the crate alone must refuse it.
                    refuse(replay, rel, crate, target, expected, inner[key][1])
                elif kind == "definition":
                    name = next(registered_client_names(crate / "formal/client/client.rs", [claims[key]]))
                    with linked_client(crate, target):
                        refuse(replay, rel, crate, target, expected, "::".join(["client", *name.split("::")[:-1]]))
                else:
                    site = sorted(expected[1])[0][0]
                    words = Path(site).relative_to("src").with_suffix("").parts
                    refuse(replay, rel, crate, target, expected,
                           "::".join(words[:-1] if words[-1] in {"mod", "lib"} else words) or "crate")
            finally:
                path.write_bytes(original)
            replay.controls.append(rel)
            print("control refused", rel, flush=True)


def main():
    args = parse_args()
    if args.result is None:
        if args.output_directory is None:
            raise ValueError("Provide an output directory or --result")
        args.result = args.output_directory.resolve() / "result.json"
    args.result = args.result.resolve()
    args.result.parent.mkdir(parents=True, exist_ok=True)
    root = Path(git(Path.cwd(), "rev-parse", "--show-toplevel"))
    source_tree, checker_tree = qualified_source(root, args)
    sys.path.insert(0, str(root / ".agents/skills/verify/lib"))
    global engine, cargo_inputs, Assertion, assertions, mutate, success_names, Refusal
    import proof_engine as engine
    allow_long_verification(engine)
    proofroot.reduce_runs(engine)
    judge = engine.control_diagnostics
    engine.control_diagnostics = lambda stderr, expect: judge(call_sites(stderr), expect)
    import cargo_inputs
    if args.crate == "layer2-core":
        bind_layer2_proof_dependencies(cargo_inputs)
    if args.crate == "cma":
        allow_long_application_build(cargo_inputs)
    from audit import success_names
    from controls import Assertion, assertions, mutate
    from refusals import Refusal
    from context import Checkout

    inventory = {"status": "not-run", "ordinary_qualification": "unchanged"}
    if args.inventory_receipt:
        prior = json.loads(args.inventory_receipt.read_text())
        if prior["crate"] != args.crate or prior["source"] != args.source:
            raise ValueError("Inventory receipt is from a different source or crate")
        inventory["ordinary_qualification"] = prior["inventory"]["status"]
        inventory["refusal_counts"] = dict(Counter(row["code"] for row in prior["inventory"]["refusals"]))
    replay = Replay(Checkout(root / ".agents/skills/verify"), args)
    with replay.stage("setup", args.crate):
        replay.run()
    qualified_source(root, args)
    pending = sorted(set(replay.planned_controls) - set(replay.controls))
    verdict = "failed" if replay.failures or pending or not replay.producers or not replay.clients else "passed"
    data = {
        "mode": "standalone-verus-diagnostic", "acceptance_receipt": False, "status": verdict,
        "source": args.source, "source_tree": source_tree, "crate": args.crate,
        "checker": args.checker, "checker_tree": checker_tree, "inventory": inventory,
        "replay_scope": replay.scope, "source_modules": replay.producer_sources,
        "producers": replay.producers, "clients": replay.clients, "dependency_producers": replay.dependencies,
        "linked_clients": replay.linked_clients, "shard": args.shard, "shards": args.shards,
        "crate_controls": len(replay.registered),
        "registered_controls": len(replay.planned_controls), "controls_refused": replay.controls,
        "reduced_files": replay.reduced.get("reduced_files", []),
        "controls_refused_in_module_only": replay.focused,
        "controls_refused_with_larger_limit": replay.larger_limit,
        "controls_without_refusal": pending, "failures": replay.failures,
        "diagnostic_registration_variances": replay.registration_variances,
    }
    args.result.write_text(json.dumps(data, indent=2) + "\n")
    return verdict != "passed"


if __name__ == "__main__":
    sys.exit(main())
