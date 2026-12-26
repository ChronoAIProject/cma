"""Job F uses rustdoc JSON 61 only. No source or manifest parser."""
from collections import Counter
from difflib import unified_diff
import json
import os
import subprocess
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


def rustdoc(path):
    doc = json.loads(path.read_bytes())
    if doc["format_version"] != RUSTDOC_JSON or doc["includes_private"]:
        raise ValueError(f"unsupported rustdoc data in {path}")
    return doc


def exports(doc):
    """Walk public names, including glob and renamed re-exports and inherent methods."""
    index = doc["index"]

    def visit(i, prefix, stack, alias=None):
        if i in stack:
            return
        item = index.get(str(i))
        if not item:
            if alias:
                yield prefix + (alias,), "external", None
                return
            raise ValueError(f"missing rustdoc item {i}")
        kind, body = next(iter(item["inner"].items()))
        stack = stack | {i}
        if kind == "use":
            if body["is_glob"]:
                module = index.get(str(body["id"]))
                if module is None or "module" not in module["inner"]:
                    raise ValueError(f"unresolved glob {body['source']}")
                for child in module["inner"]["module"]["items"]:
                    yield from visit(child, prefix, stack)
            else:
                yield from visit(body["id"], prefix, stack, body["name"])
            return
        path = prefix + (alias or item["name"],)
        if not path[-1]:
            return
        yield path, kind, item
        if kind in {"module", "trait"}:
            for child in body["items"]:
                yield from visit(child, path, stack)
        if kind == "enum":
            for child in body["variants"]:
                yield from visit(child, path, stack)
        if kind in {"struct", "enum", "union", "variant"}:
            shape = body.get("kind")
            if isinstance(shape, dict):
                fields = shape.get("plain", shape.get("struct", {})).get("fields", [])
                for child in fields + [x for x in shape.get("tuple", []) if x is not None]:
                    yield from visit(child, path, stack)
            for child in body.get("fields", []):
                yield from visit(child, path, stack)
            for impl in body.get("impls", []):
                data = index[str(impl)]["inner"]["impl"]
                if data["trait"] is None:
                    for child in data["items"]:
                        yield from visit(child, path, stack)

    for i in index[str(doc["root"])]["inner"]["module"]["items"]:
        yield from visit(i, (), set())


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
