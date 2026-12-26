"""Job F uses rustdoc JSON 61 only. No source or manifest parser."""
from collections import Counter
from difflib import unified_diff
import json
import os
from functools import lru_cache
import subprocess
from pathlib import Path
from tool_pins import RUST, RUSTDOC_JSON, VERSION as TOOL_VERSION

from charter import library

NIGHTLY = RUST["nightly"]
VERSION = {tool: TOOL_VERSION[tool] for tool in ("public-api", "semver-checks")}


def output(*cmd, **kwargs):
    if cmd[0] == "cargo":
        cmd = (os.environ.get("CARGO", "cargo"), *cmd[1:])
    return subprocess.check_output(cmd, text=True, timeout=60, **kwargs)


def tool_versions():
    for tool, version in VERSION.items():
        actual = output("cargo", tool, "--version").strip()
        if actual != f"cargo-{tool} {version}":
            raise ValueError(f"F4 expected cargo-{tool} {version}, got {actual}")


def documents(packages, names, manifest, target):
    libs = {n: lib for n in names if (lib := library(packages[n]))}
    if len(set(libs.values())) != len(libs):
        raise ValueError("ambiguous rustdoc library target names")
    paths = {n: target / "doc" / (lib + ".json") for n, lib in libs.items()}
    if libs:
        flags = "-Zunstable-options --output-format json --document-hidden-items"
        subprocess.run([os.environ.get("CARGO", "cargo"), "+" + NIGHTLY, "doc", "--locked", "--no-deps",
                        "--manifest-path", manifest, "--all-features", "--lib",
                        *(arg for n in sorted(libs) for arg in ("-p", n))],
                       env=dict(os.environ, RUSTDOCFLAGS=flags, CARGO_TARGET_DIR=str(target)),
                       check=True, timeout=900)
    return paths


@lru_cache(maxsize=4)
def rustdoc(path):
    doc = json.loads(path.read_bytes())
    if doc["format_version"] != RUSTDOC_JSON or doc["includes_private"]:
        raise ValueError(f"unsupported rustdoc data in {path}")
    return doc


def exports(doc, workspace=None):
    """Walk actual rustdoc exports, resolving workspace glob targets by compiler path."""
    workspace = workspace or {}

    def crate_name(data):
        return data["index"][str(data["root"])]["name"]

    aliases = {}

    def glob_target(data, key, spelling):
        local = data["index"].get(str(key))
        if local is not None:
            return data, local
        identity = data["paths"].get(str(key), {}).get("path")
        if not identity:
            raise ValueError(f"rustdoc did not identify glob target {spelling}")
        dependency = workspace.get(identity[0])
        if dependency is None:
            raise ValueError(f"no workspace rustdoc for glob {spelling} ({'::'.join(identity)})")
        if isinstance(dependency, Path):
            dependency = rustdoc(dependency)
        if identity[0] not in aliases:
            aliases[identity[0]] = {tuple(row["path"]): item for item, row in dependency["paths"].items()
                                    if row["kind"] in {"module", "enum"}}
        direct = aliases[identity[0]].get(tuple(identity))
        if direct in dependency["index"]:
            return dependency, dependency["index"][direct]
        # A referring crate may report an alias path in an intermediate
        # dependency. Follow that dependency's compiler export tree.
        context = dependency
        local = context["index"][str(context["root"])]
        for segment in identity[1:]:
            kind, body = next(iter(local["inner"].items()))
            if kind != "module":
                raise ValueError(f"nonmodule parent while resolving glob {spelling}")
            children = [context["index"][str(item)] for item in body["items"]]
            matches = []
            for child in children:
                alias = child["inner"].get("use")
                if child["name"] == segment or alias and not alias["is_glob"] and alias["name"] == segment:
                    matches.append(child)
            if len(matches) != 1:
                raise ValueError(f"ambiguous module {segment} in rustdoc glob {spelling}")
            local, = matches
            alias = local["inner"].get("use")
            if alias:
                context, local = glob_target(context, alias["id"], alias["source"])
        return context, local

    def visit(data, i, prefix, stack, alias=None):
        identity = (crate_name(data), i)
        if identity in stack:
            return
        index = data["index"]
        item = index.get(str(i))
        if not item:
            if alias:
                # The alias is this crate's public item. Its implementation
                # and members remain recorded in the exporting crate.
                yield prefix + (alias,), "external", None
                return
            raise ValueError(f"missing rustdoc item {i}")
        kind, body = next(iter(item["inner"].items()))
        stack = stack | {identity}
        if kind == "use":
            if body["is_glob"]:
                other, target = glob_target(data, body["id"], body["source"])
                if "module" in target["inner"]:
                    children = target["inner"]["module"]["items"]
                elif "enum" in target["inner"]:
                    children = target["inner"]["enum"]["variants"]
                else:
                    raise ValueError(f"unsupported rustdoc glob {body['source']}")
                for child in children:
                    yield from visit(other, child, prefix, stack)
            else:
                yield from visit(data, body["id"], prefix, stack, body["name"])
            return
        path = prefix + (alias or item["name"],)
        if not path[-1]:
            return
        yield path, kind, item
        if kind in {"module", "trait"}:
            for child in body["items"]:
                yield from visit(data, child, path, stack)
        if kind == "enum":
            for child in body["variants"]:
                yield from visit(data, child, path, stack)
        if kind in {"struct", "enum", "union", "variant"}:
            shape = body.get("kind")
            if isinstance(shape, dict):
                fields = shape.get("plain", shape.get("struct", {})).get("fields", [])
                for child in fields + [x for x in shape.get("tuple", []) if x is not None]:
                    yield from visit(data, child, path, stack)
            for child in body.get("fields", []):
                yield from visit(data, child, path, stack)
            for impl in body.get("impls", []):
                implementation = index[str(impl)]["inner"]["impl"]
                if implementation["trait"] is None:
                    for child in implementation["items"]:
                        yield from visit(data, child, path, stack)

    for i in doc["index"][str(doc["root"])]["inner"]["module"]["items"]:
        yield from visit(doc, i, (), set())


def surface(path):
    # Keep auto traits and derives. Ignore universal blanket implementations.
    data = output("cargo", "public-api", "--color", "never", "--omit", "blanket-impls",
                  "--rustdoc-json", path)
    if not data.startswith("pub mod "):
        raise ValueError(f"F4 missing surface for {path.name}")
    return sorted(data.splitlines())


def compare(name, before, after, shared, contract, declared):
    errors = []
    if before != after:
        print("\n".join(unified_diff(before, after, "base/" + name, "head/" + name,
                                     n=1, lineterm="")))
        if shared and not declared:
            errors.append(f"F4 {name}: shared API changed, requires boundary-change")
        if contract and Counter(before) - Counter(after):
            errors.append(f"F4 {name}: contract lost or changed an existing signature")
    return errors


def semver(name, before, after):
    run = subprocess.run([os.environ.get("CARGO", "cargo"), "semver-checks", "--baseline-rustdoc", before,
                          "--current-rustdoc", after, "--release-type", "minor"], timeout=120)
    return [] if not run.returncode else [f"F4 {name}: contract compatibility check failed"]
