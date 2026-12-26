"""Index resolved uses with rustc's deprecated lint in an isolated check build."""
from collections import defaultdict
import json
import os
from pathlib import Path
import re
import subprocess

from charter import SERVICES, facts
from rust_surface import NIGHTLY, exports, rustdoc
from vocabulary import syntax_tree, tokens

MARK = "cma-boundary-use"
LINT = re.compile(r"use of deprecated .*? `([^`]+)`: " + MARK + r" ([a-zA-Z_0-9]+)$")


def wrapper(tmp, shared):
    # Cargo fingerprints the workspace wrapper separately. No edits to the sources.
    path = tmp / "boundary-rustc"
    if not shared or not all(re.fullmatch(r"[a-zA-Z_0-9]+", n) for n in shared):
        raise ValueError("F2 expected shared library targets")
    path.write_text("""#!/bin/sh
set -eu
case "${3-}" in
    """ + "|".join(sorted(shared)) + """)
        exec "$@" "-Zcrate-attr=deprecated(note=\\"cma-boundary-use $3\\")" ;;
    *) exec "$@" --force-warn deprecated ;;
esac
""")
    path.chmod(0o700)
    return path


def public_paths(doc, workspace=None):
    # A renamed export can retain its definition's spelling in a diagnostic.
    paths = defaultdict(set)
    for p, _, v in exports(doc, workspace):
        key = "::".join(p)
        paths[key].add(key)
        if v and v["name"] and v["name"] != p[-1]:
            paths["::".join((*p[:-1], v["name"]))].add(key)
    return paths


def resolve(paths, spelling):
    # rustc prints inherent methods as either Type::<T>::f or mod::<impl Type>::f.
    spelling = re.sub(r"^.*::<impl ([^>]+)>::", r"\1::", spelling)
    spelling = re.sub(r"::<[^<>]*>", "", spelling)
    # Resolve a forwarded path by the longest unique suffix in the marked crate.
    parts = spelling.split("::")
    for index in range(1, len(parts)):
        suffix = "::".join(parts[index:])
        if suffix in paths:
            if len(paths[suffix]) == 1:
                return next(iter(paths[suffix]))
            break
    return None


def single_side(users):
    return [f"F2 {name}: only {next(iter(sides))} references it, move it to that side"
            for name, sides in sorted(users.items()) if len(sides) == 1]


def expansion_sites(message):
    # A macro may emit a marked type use without a lint at the invocation.
    # Match the expansion's definition site to rustdoc, even for local aliases.
    for span in message.get("spans", []):
        while span.get("expansion"):
            expansion = span["expansion"]
            site = expansion.get("def_site_span")
            if site:
                yield site["file_name"], site["line_start"]
            span = expansion["span"]


def record_fields(tree):
    """rustc can mark Enum::Variant but omit explicit fields in a constructor."""
    if tree["kind"] in {"RECORD_EXPR", "RECORD_PAT"}:
        heads = [child for child in tree["children"] if child["kind"] == "PATH"]
        for child in tree["children"]:
            if heads and child["kind"] in {"RECORD_EXPR_FIELD_LIST", "RECORD_PAT_FIELD_LIST"}:
                fields = set()
                for field in child["children"]:
                    if field["kind"] in {"RECORD_EXPR_FIELD", "RECORD_PAT_FIELD"}:
                        names = (t["text"] for t in tokens(field) if t["kind"] == "IDENT")
                        fields.add(next(names, ""))
                yield heads[0]["start"][0], heads[0]["end"][0], fields
    for child in tree.get("children", []):
        yield from record_fields(child)


def variant_uses(sites, variants, uses):
    for path, occurrences in sites.items():
        if not path.is_file() or not path.resolve().is_relative_to(Path.cwd()):
            continue
        fields = list(record_fields(syntax_tree(path, path.read_bytes())))
        for pos, name, side in occurrences:
            for start, end, explicitly_named in fields:
                if start <= pos < end:
                    for field in variants[name] & explicitly_named:
                        uses[name + "::" + field].add(side)


def observations(rows, callers, shared, macros=None, variants=None):
    uses = defaultdict(set)
    unknown = set()
    sites = defaultdict(set)
    built = set()
    success = False
    for line in rows:
        record = json.loads(line)
        if record["reason"] == "build-finished":
            success = record["success"]
        caller = callers.get(record.get("package_id"))
        if not caller:
            continue
        if record["reason"] == "compiler-artifact":
            if set(record["target"]["kind"]) & {"lib", "bin"}:
                built.add(record["package_id"])
        if record["reason"] != "compiler-message":
            continue
        msg = record["message"]
        for site in expansion_sites(msg):
            for path in (macros or {}).get(site, []):
                uses[path].add(caller)
        if msg["level"] == "error":
            print(msg["rendered"])
        if (msg.get("code") or {}).get("code") != "deprecated" or MARK not in msg["message"]:
            continue
        match = LINT.fullmatch(msg["message"])
        if not match:
            raise ValueError("F2 unsupported rustc diagnostic: " + msg["message"])
        spelling, owner = match.groups()
        if "::" not in spelling:  # A crate-level import is not an item.
            continue
        item = resolve(shared[owner], spelling)
        if item is None:
            unknown.add(f"F2 inspect unresolved reference {owner} via {spelling}")
        else:
            name = owner + "::" + item
            uses[name].add(caller)
            if variants and name in variants:
                for span in msg["spans"]:
                    if span["is_primary"] and not span["expansion"]:
                        sites[Path(span["file_name"])].add((span["byte_start"], name, caller))
    if not success or built != set(callers) or not uses:
        raise ValueError("F2 incomplete production reference check")
    variant_uses(sites, variants, uses)
    for name in sorted(uses):
        print("F2 use", name, *sorted(uses[name]))
    return single_side(uses) + sorted(unknown)


def check(packages, docs, tmp, workspace=None):
    clients = {name: p for name, p in packages.items() if facts(p)["side"] in SERVICES}
    shared = {}
    macros = defaultdict(set)
    variants = defaultdict(set)
    for name, path in docs.items():
        if facts(packages[name])["side"] != "shared":
            continue
        doc = rustdoc(path)
        shared[path.stem] = public_paths(doc, workspace)
        for parts, kind, item in exports(doc, workspace):
            if kind == "variant":
                shape = item["inner"]["variant"]["kind"]
                if isinstance(shape, dict) and "struct" in shape:
                    variant = "::".join((path.stem, *parts))
                    for field in shape["struct"]["fields"]:
                        variants[variant].add(doc["index"][str(field)]["name"])
            if kind == "macro" and item["span"]:
                site = item["span"]
                macros[site["filename"], site["begin"][0]].add("::".join((path.stem, *parts)))
    env = dict(os.environ, RUSTC_WORKSPACE_WRAPPER=str(wrapper(tmp, shared)))
    cmd = [os.environ.get("CARGO", "cargo"), "+" + NIGHTLY, "check", "--locked", "--bins", "--lib",
           "--all-features", "--message-format=json",
           *(arg for name in sorted(clients) for arg in ("-p", name))]
    with (tmp / "references.jsonl").open("w+") as stream:
        run = subprocess.run(cmd, env=env, stdout=stream, timeout=900)
        stream.seek(0)
        problems = observations(stream, {p["id"]: facts(p)["side"] for p in clients.values()},
                                shared, macros, variants)
        run.check_returncode()
    return problems
