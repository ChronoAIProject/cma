"""Bind each negative example to one body or spec and a particular assertion."""
from collections import defaultdict
from dataclasses import dataclass
import os
from pathlib import Path
import re
import shutil
import subprocess
from tool_pins import RUST, RUSTDOC_JSON, VERSION as TOOL_VERSION

from audit import CLAIM, OPEN, require
from refusals import Refusal, collect


@dataclass(frozen=True)
class Assertion:
    predicate: str
    client: str
    line: int
    test: str
    file: str = "client.rs"
    scope: str = "function"
    owner: str = ""


def assertions(source, *, refusals=None):
    """Read the assertion registration from its exact source line."""
    if isinstance(source, Path):
        if not source.exists():
            return {}
        result = {}
        rejected = set()
        for path in sorted(source.rglob("*.rs")) if source.is_dir() else [source]:
            first = len(refusals) if refusals is not None else 0
            entries = assertions(path.read_text(), refusals=refusals)
            if refusals is not None:
                for error in refusals[first:]:
                    if key := error.fields.get("control"):
                        rejected.add(key)
                        result.pop(key, None)
            for key, entry in entries.items():
                if key in result or key in rejected:
                    if refusals is None:
                        raise Refusal("PROOF-CLIENT", "duplicate assertion " + key)
                    refusals.append(Refusal("PROOF-CLIENT", "duplicate assertion " + key))
                    result.pop(key, None)
                    rejected.add(key)
                    continue
                relative = path.relative_to(source) if source.is_dir() else Path(path.name)
                result[key] = Assertion(entry.predicate, entry.client, entry.line,
                                        entry.test, relative.as_posix(), entry.scope, entry.owner)
        return result
    result, rejected = {}, set()
    pattern = (r"// checks ([\w:]+)(?: as ([\w-]+))? with ([\w:]+) in ([\w:-]+)"
               r"(?: (closure|definition) of (.+))?$")
    for line, text in enumerate(source.splitlines(), 1):
        mark = re.search(pattern, text)
        if mark:
            predicate, key, client, test, scope, owner = mark.groups()
            key = key or predicate
            if (not text.strip().startswith("assert(") or text.count("assert(") != 1
                    or key in result or key in rejected):
                if refusals is None:
                    raise Refusal("PROOF-CLIENT", "ambiguous assertion " + key)
                refusals.append(Refusal("PROOF-CLIENT", "ambiguous assertion " + key, control=key))
                result.pop(key, None)
                rejected.add(key)
                continue
            result[key] = Assertion(predicate, client, line, test, scope=scope or "function", owner=owner or "")
        elif "// checks " in text:
            with collect(refusals):
                require(False, "PROOF-CLIENT", f"invalid assertion registration on line {line}")
    return result


def groups(rows, claims, *, refusals=None):
    controls = defaultdict(list)
    for row in rows:
        if row["status"] in ("proved", CLAIM, OPEN):
            controls[row["control"]].append(row)
    by_name = {row["function"]: row for row in rows}
    for key, claim in claims.items():
        if claim.scope == "function":
            continue
        owner = by_name.get(claim.owner)
        with collect(refusals):
            require(owner and owner["status"] in ("proved", CLAIM), "PROOF-CLIENT",
                    "missing proved owner for " + key)
            controls[key].append(dict(owner, predicate=claim.predicate, client=claim.client, control=key))
    return controls


def mutate(path, text, rel, ranges):
    """Apply contextual unified hunks to one string. Never give a patch filesystem access."""
    lines = path.read_text().splitlines(keepends=True)
    error = f"{path.name}: invalid patch or edit outside registered span"
    require(lines[:2] == [f"--- a/src/{rel}\n", f"+++ b/src/{rel}\n"], "PROOF-NEG-SPAN", error)
    source = text.splitlines(keepends=True)
    pos = 2
    cursor = 0
    output = []
    touched = set()
    while pos < len(lines):
        header = re.fullmatch(r"@@ -(\d+),(\d+) \+(\d+),(\d+) @@.*\n", lines[pos])
        require(header, "PROOF-NEG-SPAN", error)
        hint, old, _, new = map(int, header.groups())
        pos += 1
        begin = pos
        while pos < len(lines) and not lines[pos].startswith("@@"):
            require(lines[pos][0] in " +-\n", "PROOF-NEG-SPAN", error)
            pos += 1
        hunk = lines[begin:pos]
        before = [s[1:] if s != "\n" else s for s in hunk if not s.startswith("+")]
        after = [s[1:] if s != "\n" else s for s in hunk if not s.startswith("-")]
        require(old == len(before) and new == len(after) and before != after and old, "PROOF-NEG-SPAN", error)
        candidates = [i for i in range(cursor, len(source)) if source[i:i+old] == before]
        require(candidates, "PROOF-NEG-SPAN", path.name + ": patch does not apply")
        # Identical ID bodies appear in two macro definitions. Bind repeated
        # hunks in source order and require that every declared span changed.
        if len(candidates) > 1 and len(ranges) > 1 and ranges - touched:
            first, last = min(ranges - touched)
            candidates = [i for i in candidates if i < first <= i + old]
        require(len(candidates) == 1 or hint-1 in candidates, "PROOF-NEG-SPAN", error)
        at = candidates[0] if len(candidates) == 1 else hint-1
        output.extend(source[cursor:at])
        output.extend(after)
        cursor = at + old
        # Bound deletions and insertion points, including multi-hunk macro changes.
        line = at + 1
        for s in hunk:
            if s[0] in "+-":
                allowed = [(a, b) for a, b in ranges if a <= line <= b + int(s[0] == "+")]
                require(len(allowed) == 1, "PROOF-NEG-SPAN", error)
                touched.update(allowed)
            if s[0] != "+":
                line += 1
    changed = "".join(output + source[cursor:])
    require(touched == ranges and text != changed, "PROOF-NEG-SPAN", error)
    return changed


def prepare(crate, rows, inventory, *, refusals=None, claims=None):
    directory = crate / "formal"
    if claims is None:
        claims = assertions(directory / "client", refusals=refusals)
    controls = groups(rows, claims, refusals=refusals)
    with collect(refusals):
        missing = sorted(controls.keys() ^ claims.keys())
        detail = f": {missing}" if refusals is not None and missing else ""
        require(not missing, "PROOF-CLIENT", "client assertion set mismatch" + detail)
    controls = {key: group for key, group in controls.items() if key in claims}
    registered = {f"{key}-{kind}.patch" for key in controls
                  for kind in (("definition",) if claims[key].scope == "definition" else ("body", "definition"))}
    opened = {r["control"] + ".patch" for r in rows if r["status"] == OPEN}
    for name, files in [("negative", registered), ("open", opened)]:
        found = {str(p.relative_to(directory / name)) for p in (directory / name).rglob("*.patch")}
        with collect(refusals):
            require(files == found, "PROOF-CONTROLS", f"{name} control set mismatch: {sorted(files ^ found)}")
    patches = {}
    for key, group in controls.items():
        with collect(refusals):
            kinds = control_spans(crate, directory, inventory, key, group, claims[key], patches)
            for kind, filename, ranges, sites in kinds:
                with collect(refusals):
                    patch = directory / "negative" / f"{key}-{kind}.patch"
                    if refusals is not None:
                        require(patch.is_file() and not patch.is_symlink(), "PROOF-CONTROLS",
                                f"unusable control patch {patch.name}")
                    original = (crate / "src" / filename).read_text()
                    modified = mutate(patch, original, filename, ranges)
                    require("verus_spec" not in "".join(line[1:] for line in patch.read_text().splitlines()
                                                         if line.startswith(("+", "-"))), "PROOF-NEG-SPAN", "edited statement " + key)
                    patches[key, kind] = (filename, modified, sites)
    return controls, patches, claims


def control_spans(crate, directory, inventory, key, group, claim, patches):
    src = crate / "src"
    predicate, selector = claim.predicate, claim.client
    require(all((r["predicate"], r["client"]) == (predicate, selector) for r in group),
            "PROOF-CLIENT", "wrong assertion for " + key)
    require(predicate in inventory.specs, "PROOF-CLAIM", "missing spec " + predicate)
    definition = inventory.specs[predicate]
    spec, first, last = definition.file, definition.body+1, definition.end-1
    if definition.body == definition.end:
        first = last = definition.body
    kinds = [("definition", spec, {(first, last)}, {(f"src/{claim.file}", claim.line)})]
    if claim.scope != "definition":
        bodies = set()
        attrs = set()
        rel = group[0]["file"]
        body = (src / rel).read_text()
        lines = body.splitlines()
        for row in group:
            require(row["file"] == rel, "PROOF-CONTROLS", "ambiguous control " + key)
            fn = inventory.functions[row["function"]]
            start, end, attribute = fn.start, fn.end, fn.line
            if claim.scope == "closure":
                require(predicate in fn.nested, "PROOF-NEG-SPAN", "missing compiled closure " + key)
                attribute, first, last = fn.nested[predicate]
                bodies.add((first, last))
            else:
                first, last = fn.body+1, end-1
                if fn.body == end:
                    first = last = fn.body
                bodies.add((first, last))
            attrs.add((f"src/{rel}", attribute))
            if row["status"] == OPEN:
                require(len(group) == 1, "PROOF-CONTROLS", "ambiguous open statement " + key)
                patch = directory / "open" / (key + ".patch")
                require(patch.is_file(), "PROOF-CONTROLS", f"missing open control {patch.name}")
                modified = mutate(patch, body, rel, {(start, start-1)})
                added = modified.splitlines()[start-1:start-1+len(modified.splitlines())-len(lines)]
                require(len(added) in (1, 2) and "ensures " in added[0] and predicate + "(" in added[0]
                        and all("impl_method_marker" in line for line in added[1:]),
                        "PROOF-CLAIM", "wrong open proof " + key)
                patches[key, "open"] = (rel, modified, {(f"src/{rel}", start)})
        kinds.append(("body", rel, bodies, attrs))
    return kinds


def witness(crate, work, target, key, changed):
    """For open contracts, check a concrete example on both builds. This is not proof."""
    shutil.copyfile(crate / "formal/client/open.rs", work / "src/witness.rs")
    require(target.kind == "lib", "PROOF-OPEN-EXAMPLE", "open witnesses require a library target")
    with (work / target.root).open("a") as stream:
        stream.write(f"\nmod witness;\nfn main() {{ std::process::exit(if witness::{key}() {{0}} else {{1}}) }}\n")
    subprocess.run(["rustc", "--edition", target.edition, "-Adead_code", *target.args, target.root, "-o", "example"],
                   cwd=work, check=True, timeout=90, env=dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"], **target.env))
    code = subprocess.run([work / "example"], cwd=work, timeout=10).returncode
    require(code == int(changed), "PROOF-OPEN-EXAMPLE", f"{key}: executable example failed to distinguish open body")
