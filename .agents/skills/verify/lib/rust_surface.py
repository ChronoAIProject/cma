"""Use rustdoc JSON 61 for Job F and recover literal extern bindings from Rust syntax."""
from collections import Counter, deque
from difflib import unified_diff
import json
import os
from functools import lru_cache
from shutil import copyfile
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


def documents(packages, names, manifest, target, *, private_output=None):
    libs = {n: lib for n in names if (lib := library(packages[n]))}
    if len(set(libs.values())) != len(libs):
        raise ValueError("ambiguous rustdoc library target names")
    paths = {n: target / "doc" / (lib + ".json") for n, lib in libs.items()}
    if libs:
        flags = "-Zunstable-options --output-format json --document-hidden-items"
        command = [os.environ.get("CARGO", "cargo"), "+" + NIGHTLY, "doc", "--locked", "--no-deps",
                   "--manifest-path", manifest, "--all-features", "--lib",
                   *(arg for n in sorted(libs) for arg in ("-p", n))]
        env = dict(os.environ, RUSTDOCFLAGS=flags, CARGO_TARGET_DIR=str(target))
        if private_output is not None:
            subprocess.run(command, env=dict(env, RUSTDOCFLAGS=flags + " --document-private-items"),
                           check=True, timeout=900)
            private_output.mkdir()
            for path in paths.values():
                copyfile(path, private_output / path.name)
        subprocess.run(command, env=env, check=True, timeout=900)
    return paths


@lru_cache(maxsize=4)
def rustdoc(path, *, private=False):
    doc = json.loads(path.read_bytes())
    if doc["format_version"] != RUSTDOC_JSON or doc["includes_private"] != private:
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


def _rustdoc_type_paths(node):
    """Rustdoc uses the same Path shape for a type, trait or projection."""
    if isinstance(node, dict):
        if isinstance(node.get("path"), str) and node.get("id") is not None:
            yield node["id"], node["path"]
        for value in node.values():
            yield from _rustdoc_type_paths(value)
    elif isinstance(node, list):
        for item in node:
            yield from _rustdoc_type_paths(item)


def facade_reexports(name, doc, packages, directions, layers, workspace=None, *, source_root=None):
    """Check a ranked layer's public imports and type aliases against its lower layers."""
    layer = layers.get(name)
    if layer not in directions:
        return []
    lower_layers = set()
    queue = deque(directions.get(layer, []))
    while queue:
        nxt = queue.popleft()
        if nxt != layer and nxt not in lower_layers:
            lower_layers.add(nxt)
            queue.extend(directions.get(nxt, []))
    lower_pkgs = {pkg for pkg, pkg_layer in layers.items()
                  if pkg != name and pkg_layer in lower_layers}
    if not lower_pkgs:
        return []

    workspace = workspace or {}
    source_root = Path(source_root).resolve() if source_root is not None else None
    lib_to_pkg = {lib: pkg_name for pkg_name, pkg in packages.items() if (lib := library(pkg))}
    by_path = {str(Path(pkg["manifest_path"]).parent): pkg_name for pkg_name, pkg in packages.items()}
    aliases = {}
    for pkg_name, pkg in packages.items():
        bindings = {}
        for dep in pkg["dependencies"]:
            if dep.get("kind") not in (None, "normal"):
                continue
            target = by_path.get(dep.get("path"))
            if target is not None and (alias := dep.get("rename") or library(packages[target])):
                bindings.setdefault(alias.replace("-", "_"), set()).add(target)
        aliases[pkg_name] = bindings

    # A lower-layer route cannot establish permission to expose a shared item.
    allowed_reachable = {name}
    queue = deque([name])
    while queue:
        for choices in aliases[queue.popleft()].values():
            for target in choices - lower_pkgs - allowed_reachable:
                allowed_reachable.add(target)
                queue.append(target)

    def crate_library(data):
        return data["index"][str(data["root"])]["name"]

    def external_lib(data, summary):
        return data["external_crates"].get(str(summary["crate_id"]), {}).get("name")

    def owner(data, item_id):
        key = str(item_id)
        entry = data["paths"].get(key)
        item = data["index"].get(key)
        if entry:
            lib = crate_library(data) if entry["crate_id"] == 0 else external_lib(data, entry)
            return lib_to_pkg.get(lib), "::".join(entry["path"])
        if item:
            lib = crate_library(data) if item["crate_id"] == 0 else external_lib(data, item)
            return lib_to_pkg.get(lib), ""
        return None, ""

    def definition_identity(data, item_id):
        entry = data["paths"].get(str(item_id))
        return (entry["kind"], tuple(entry["path"])) if entry else None

    @lru_cache(maxsize=None)
    def definitions(lib):
        # rustdoc IDs are local to one document. Join using the compiler's
        # crate name, path and kind rather than carrying the referring ID over.
        other = workspace.get(lib)
        if isinstance(other, Path):
            other = rustdoc(other, private=doc["includes_private"])
        if (other is None or crate_library(other) != lib
                or other.get("target", {}).get("triple") != doc.get("target", {}).get("triple")
                or other["includes_private"] != doc["includes_private"]):
            return None, {}
        paths = {}
        for key, row in other["paths"].items():
            if row["crate_id"] == 0 and key in other["index"]:
                identity = (row["kind"], tuple(row["path"]))
                paths[identity] = key if identity not in paths else None
        return other, paths

    def definition(data, item_id):
        key = str(item_id)
        item = data["index"].get(key)
        if item and item["crate_id"] == 0:
            return data, item
        entry = data["paths"].get(key)
        if entry and entry["crate_id"] != 0:
            other, paths = definitions(external_lib(data, entry))
            target = paths.get((entry["kind"], tuple(entry["path"])))
            if target is not None:
                return other, other["index"][target]
        return data, None

    findings = set()

    def dependency(data, alias):
        choices = aliases[lib_to_pkg[crate_library(data)]].get(alias, set())
        return next(iter(choices)) if len(choices) == 1 else None

    def lower_origin(pkg):
        return (pkg, None) if pkg in lower_pkgs else None

    def combined_route(routes, opaque=False):
        # A known lower candidate is a definite route only when every
        # possible provider crosses a lower layer.
        selected = next((route for route in routes if route), None)
        if selected:
            if opaque or any(route is None or route[1] == "glob" for route in routes):
                return selected[0], "glob"
            return selected[0], next((route[1] for route in routes if route[1]), None)
        return None

    def prefer_route(first, second):
        # A possible missing qualifier must not hide an independently
        # inspectable route later in the same path.
        return second if first and first[1] == "qualifier" and second and not second[1] else first or second

    def record(kind, path, data, item_id, spelling, via, uncertain=False):
        def_pkg, def_path = owner(data, item_id)
        qualifier_open = via and via[1] == "qualifier"
        pkg = None
        if def_pkg in lower_pkgs:
            pkg = def_pkg
        elif via and not qualifier_open:
            pkg = via[0]
        elif def_pkg is not None and def_pkg not in allowed_reachable:
            pkg = def_pkg
        elif qualifier_open:
            target = f"{def_path or spelling} (possible route via {via[0]})"
            findings.add(f"F1 facade cannot resolve the crate qualifier at {name}::{'::'.join(path)} "
                         f"for {target} using workspace rustdoc")
            # This evidence does not settle the binding. Still inspect aliases
            # and modules for lower definitions or independently proven routes.
            return False
        if pkg:
            exported = f"{name}::{'::'.join(path)}"
            reason = "via" if pkg != def_pkg and (def_pkg is not None or def_path) else "owner"
            target = f"{def_path or spelling} ({reason} {pkg})"
            if via and via[1] == "glob" and def_pkg not in lower_pkgs:
                findings.add(f"F1 facade cannot resolve the glob route at {exported} "
                             f"for {target} using workspace rustdoc")
            elif uncertain:
                findings.add(f"F1 facade cannot resolve the glob collision at {exported} "
                             f"for {target} using workspace rustdoc")
            else:
                findings.add(f"F1 facade {kind} {exported} exposes {target}")
        return pkg is not None

    def walk_alias(data, item, path, seen, uncertain=False, via=None):
        identity = (crate_library(data), item["id"])
        if identity in seen:
            return
        seen = seen | {identity}
        module = parent(data, item)
        for item_id, spelling in _rustdoc_type_paths(item["inner"]["type_alias"]):
            route = via
            if not route or route[1] == "qualifier":
                route = prefer_route(route, lower_route(data, module, spelling,
                                                        expected=definition_identity(data, item_id), namespace="type"))
            if record("type-alias", path, data, item_id, spelling, route, uncertain):
                continue
            key = str(item_id)
            entry = data["paths"].get(key, {})
            indexed = data["index"].get(key, {}).get("inner", {})
            if entry.get("kind") == "type_alias" or "type_alias" in indexed:
                other, target = definition(data, item_id)
                if target and "type_alias" in target["inner"]:
                    walk_alias(other, target, path, seen, uncertain)
                elif entry.get("crate_id") != 0 and external_lib(data, entry) in lib_to_pkg:
                    unresolved(path, "::".join(entry["path"]))

    def root(data):
        return data["index"][str(data["root"])]

    def document(lib):
        return doc if lib == crate_library(doc) else definitions(lib)[0]

    def items(data, module):
        body = module["inner"]
        ids = body["module"]["items"] if "module" in body else body["enum"]["variants"]
        return [data["index"][str(key)] for key in ids if str(key) in data["index"]]

    @lru_cache(maxsize=None)
    def parents(lib):
        return {child: module for module in document(lib)["index"].values()
                if module["crate_id"] == 0 and "module" in module["inner"]
                for child in module["inner"]["module"]["items"]}

    def parent(data, item):
        return parents(crate_library(data)).get(item["id"])

    @lru_cache(maxsize=None)
    def bindings(lib, module_id):
        data = document(lib)
        explicit, globs = {}, []
        for item in items(data, data["index"][str(module_id)]):
            use = item["inner"].get("use")
            if use and use["is_glob"]:
                globs.append(item)
            elif exported := (use["name"] if use else item["name"]):
                explicit.setdefault(exported, []).append(item)
        return explicit, globs

    def scope_binding(data, item):
        if item["inner"].keys() & {"module", "enum"}:
            return data, item
        if use := item["inner"].get("use"):
            other, target = definition(data, use["id"])
            if target and target["inner"].keys() & {"module", "enum"}:
                return other, target
        if ext := item["inner"].get("extern_crate"):
            pkg = dependency(data, ext["rename"] or ext["name"])
            other = document(library(packages[pkg])) if pkg else None
            if other:
                return other, root(other)
        return data, None

    def named_scope(data, module, part, skip):
        if module is None:
            return None
        explicit, _ = bindings(crate_library(data), module["id"])
        for item in explicit.get(part, []):
            if (crate_library(data), item["id"]) == skip:
                continue
            inner = item["inner"]
            if inner.keys() & {"module", "enum", "extern_crate"}:
                return item
            if use := inner.get("use"):
                key = str(use["id"])
                if (data["paths"].get(key, {}).get("kind") in {"module", "enum"}
                        or data["index"].get(key, {}).get("inner", {}).keys() & {"module", "enum"}):
                    return item
        return None

    def providing_globs(data, globs, part, seen, *, skip=None, namespace=None):
        lib = crate_library(data)
        providers = []
        opaque = False
        for glob in globs:
            identity = (lib, glob["id"])
            if identity == skip or identity in seen:
                continue
            other, target = definition(data, glob["inner"]["use"]["id"])
            if not target or not target["inner"].keys() & {"module", "enum"}:
                opaque = True
                continue
            _, possible = module_namespaces(other, target, part, frozenset(), public_only=True)
            if possible and (namespace is None or namespace in possible):
                providers.append((glob, other, target))
        return providers, opaque

    def scope_from_globs(data, module, part, skip, seen):
        """Locate a common module or enum supplied by inspectable globs."""
        lib = crate_library(data)
        explicit, globs = bindings(lib, module["id"])
        for binding in explicit.get(part, []):
            if (lib, binding["id"]) != skip and "type" in namespaces(data, binding)[1]:
                return None

        providers, opaque = providing_globs(data, globs, part, seen, skip=skip, namespace="type")
        scopes = []
        routes = []
        for glob, other, target in providers:
            if "module" not in target["inner"]:
                return None
            identity = (lib, glob["id"])
            route = binding_route(data, module, glob, seen)
            local = named_scope(other, target, part, skip)
            if local:
                if local["visibility"] != "public":
                    return None
                selected, scope = scope_binding(other, local)
                if not scope:
                    return None
                route = prefer_route(route, binding_route(other, target, local, seen | {identity}))
            elif resolved := scope_from_globs(other, target, part, skip, seen | {identity}):
                selected, scope, through = resolved
                route = prefer_route(route, through)
            else:
                return None
            scopes.append((selected, scope))
            routes.append(route)

        if not scopes:
            return None
        selected, scope = scopes[0]
        if any(other is not selected or target["id"] != scope["id"] for other, target in scopes):
            return None
        return selected, scope, combined_route(routes, opaque)

    @lru_cache(maxsize=None)
    def source_scopes(filename):
        if not source_root:
            return {}
        from vocabulary import extern_crate_scopes

        try:
            path = (source_root / filename).resolve()
            if not path.is_relative_to(source_root) or not path.is_file():
                return {}
            source = path.read_bytes()
            return extern_crate_scopes(path, source) if b"extern" in source and b"crate" in source else {}
        except (OSError, ValueError, subprocess.SubprocessError):
            return {}

    @lru_cache(maxsize=None)
    def legacy_bindings(lib, module_id):
        data = document(lib)
        module = data["index"][str(module_id)]
        span = module.get("span")
        if (not data["includes_private"] or not span or "module" not in module["inner"]
                or packages[lib_to_pkg[lib]].get("edition") not in {"2018", "2021", "2024"}):
            return {}
        scopes = source_scopes(span["filename"])
        enclosing = parent(data, module)
        enclosing_span = enclosing.get("span") if enclosing else None
        # Rustdoc spans inline modules through the module name. For a module
        # loaded from another file the span starts at the beginning of that file.
        if module["id"] == data["root"] or (span["begin"] == [1, 1] and enclosing_span
                and enclosing_span["filename"] != span["filename"]):
            return scopes.get(None, {})
        return scopes.get(tuple(span["end"]), {})

    def legacy_binding(data, module, part):
        if module is not None:
            return legacy_bindings(crate_library(data), module["id"]).get(part, [])
        return []

    def private_extern_package(data, spelling):
        if spelling == "self":
            return lib_to_pkg[crate_library(data)]
        pkg = dependency(data, spelling)
        if pkg and any(row["name"] == library(packages[pkg]) for row in data["external_crates"].values()):
            return pkg
        return None

    def known_legacy(bindings):
        if len(bindings) == 1 and bindings[0][1]:
            return bindings[0][0]
        return None

    def has_public_path(data, scope, parts, expected, seen=frozenset(), blockers=()):
        """Find an inspectable public binding for an exact compiler definition."""
        identity = (crate_library(data), scope["id"], parts)
        if identity in seen:
            return False
        seen = seen | {identity}
        part, *rest = parts
        explicit, globs = bindings(crate_library(data), scope["id"])
        for item in explicit.get(part, []):
            if item["visibility"] != "public" and "enum" not in scope["inner"]:
                continue
            if glob_shadow(data, item, part, blockers)[0]:
                continue
            use = item["inner"].get("use")
            if not rest:
                if definition_identity(data, use["id"] if use else item["id"]) == expected:
                    return True
            else:
                other, target = scope_binding(data, item)
                if target and has_public_path(other, target, tuple(rest), expected, seen):
                    return True
        providers, _ = providing_globs(data, globs, part, frozenset(), namespace="type" if rest else None)
        blockers = blockers + ((data, explicit),)
        for glob, other, target in providers:
            if glob["visibility"] == "public" and has_public_path(other, target, parts, expected, seen, blockers):
                return True
        return False

    def omitted_qualifier_route(data, qualifier, suffix, expected, *, extern, legacy=()):
        # Check an actual matching public path on a lower dependency loaded
        # by the compiler. The match establishes a possible route only.
        if not data["includes_private"] or not expected or not qualifier.isidentifier():
            return None
        package = lib_to_pkg[crate_library(data)]
        external = {row["name"] for row in data["external_crates"].values()}
        if extern and not legacy and (qualifier in external or any(
                (edge.get("rename") or edge["name"]).replace("-", "_") == qualifier
                for edge in packages[package]["dependencies"] if edge.get("kind") in (None, "normal"))):
            return None
        candidates = {target for choices in aliases[package].values() for target in choices} & lower_pkgs
        if legacy:
            declared = {dependency(data, original) for original, _ in legacy}
            if not extern:
                candidates &= declared
            else:
                # An inactive alias can leave an extern-prelude binding in
                # place. A conditional alias cannot prove either winner.
                candidates &= declared | {dependency(data, qualifier)}
        for lower in sorted(candidates):
            lib = library(packages[lower])
            if lib in external and (other := document(lib)) and has_public_path(other, root(other), suffix, expected):
                return lower, "qualifier"
        return None

    def path_scope(data, module, spelling, skip=None, seen=frozenset(), *, trace=True, expected=None):
        """Locate the containing module of a simple path and track its lower-layer route."""
        origin = data
        parts = [part.removeprefix("r#") for part in spelling.removeprefix("::").split("::")]
        rooted = spelling.startswith("::")
        implicit = not rooted and parts[0] not in {"crate", "self", "super"}
        if rooted:
            module = None
        if parts[0] == "crate":
            module = root(data)
            parts = parts[1:]
        elif parts[0] == "self":
            parts = parts[1:]
        while parts and parts[0] == "super":
            module = parent(data, module) if module else None
            parts = parts[1:]

        via = None
        for pos, part in enumerate(parts[:-1]):
            local = named_scope(data, module, part, skip)
            if local:
                if trace:
                    via = prefer_route(via, binding_route(data, module, local, seen))
                data, module = scope_binding(data, local)
            else:
                extern = pos == 0 and (rooted or implicit)
                declared = legacy_binding(data, module, part)
                legacy = known_legacy(declared)
                glob_route = None
                if not legacy and trace and module is not None:
                    resolved = scope_from_globs(data, module, part, skip, seen)
                    if resolved:
                        other, target, route = resolved
                        if not declared:
                            data, module = other, target
                            via = prefer_route(via, route)
                            continue
                        suffix = tuple(parts[pos + 1:])
                        if route and expected and has_public_path(other, target, suffix, expected):
                            glob_route = route[0], "qualifier"
                if not declared and extern:
                    declared = legacy_binding(data, root(data), part)
                    legacy = known_legacy(declared)
                pkg = private_extern_package(data, legacy) if legacy else None
                if extern and not declared:
                    pkg = dependency(data, part)
                if trace and not via and data is origin and not legacy and not pkg:
                    via = glob_route or omitted_qualifier_route(data, part, tuple(parts[pos + 1:]), expected,
                                                                extern=extern, legacy=declared)
                if pkg:
                    via = prefer_route(via, lower_origin(pkg))
                    other = document(library(packages[pkg]))
                    data, module = (other, root(other)) if other else (data, None)
                else:
                    module = None
            if module is None:
                break
        return data, module, parts[-1] if parts else "", via

    def binding_route(data, module, item, seen):
        identity = crate_library(data), item["id"]
        if identity in seen:
            return None
        if ext := item["inner"].get("extern_crate"):
            pkg = dependency(data, ext["rename"] or ext["name"])
            return lower_origin(pkg)
        if use := item["inner"].get("use"):
            pkg, _ = owner(data, use["id"])
            if pkg in lower_pkgs:
                return lower_origin(pkg)
            return lower_route(data, module, use["source"], identity, seen | {identity},
                               expected=definition_identity(data, use["id"]))
        return None

    def lower_route(data, module, spelling, skip=None, seen=frozenset(), *, expected=None, namespace=None):
        other, scope, leaf, via = path_scope(data, module, spelling, skip, seen, expected=expected)
        if via:
            return via
        if scope and (route := member_route(other, scope, leaf, skip, seen, expected, namespace)):
            return route
        # A re-export can import an extern crate root by itself.
        if "::" not in spelling.removeprefix("::"):
            rooted = spelling.startswith("::")
            if rooted or named_scope(data, module, leaf, skip) is None:
                declared = [] if rooted else legacy_binding(data, module, leaf)
                declared = declared or legacy_binding(data, root(data), leaf)
                if legacy := known_legacy(declared):
                    return lower_origin(private_extern_package(data, legacy))
                if not declared:
                    return lower_origin(dependency(data, leaf))
        return None

    def member_route(data, module, exported, skip, seen, expected, namespace):
        lib = crate_library(data)
        explicit, globs = bindings(lib, module["id"])
        matched = False
        for item in explicit.get(exported, []):
            if (lib, item["id"]) == skip:
                continue
            use = item["inner"].get("use")
            actual = definition_identity(data, use["id"] if use else item["id"])
            if expected and actual and actual != expected:
                continue
            if namespace and namespace not in namespaces(data, item)[1]:
                continue
            matched = True
            if route := binding_route(data, module, item, seen):
                return route
        if matched:
            return None
        # Repeated imports of the same definition can be valid. Require a
        # lower route for every inspectable provider, and report a known
        # lower candidate with an unresolved alternative as an open route.
        providers, opaque = providing_globs(data, globs, exported, seen, skip=skip, namespace=namespace)
        routes = []
        for glob, other, target in providers:
            route = binding_route(data, module, glob, seen)
            if not route or route[1] == "qualifier":
                through = member_route(other, target, exported, skip, seen | {(lib, glob["id"])}, expected, namespace)
                route = prefer_route(route, through)
            routes.append(route)
        return combined_route(routes, opaque)

    namespaces_unknown = (frozenset(), frozenset({"type", "value", "macro"}))

    def tuple_fields(body):
        shape = body.get("kind")
        return shape.get("tuple") if isinstance(shape, dict) else None

    def public_field(data, field):
        return data["index"].get(str(field), {}).get("visibility") == "public"

    def known_constructor_attributes(item):
        # Format 61 uses strings for unit attributes (e.g. non_exhaustive)
        # and objects for attributes with payloads.
        return all(attr == "non_exhaustive" or
                   (isinstance(attr, dict) and str(attr.get("other", "")).startswith("#[doc("))
                   for attr in item.get("attrs", []))

    def non_exhaustive(item):
        return "non_exhaustive" in item.get("attrs", [])

    def field_visible(data, field, scope, caller, module):
        row = data["index"].get(str(field))
        if row is None:
            return None
        visibility = row["visibility"]
        if visibility == "public":
            return True
        if data is not caller:
            return False
        if visibility == "crate":
            return True
        if visibility == "default":
            enclosing = scope["id"]
        elif isinstance(visibility, dict) and "restricted" in visibility:
            enclosing = visibility["restricted"]["parent"]
        else:
            return None
        while module is not None:
            if module["id"] == enclosing:
                return True
            module = parent(data, module)
        return False

    def constructor_visible(data, item, scope, caller, module):
        if not known_constructor_attributes(item):
            return None
        if non_exhaustive(item) and data is not caller:
            return False
        body = item["inner"]["struct"]
        if body["kind"] == "unit":
            return True
        fields = tuple_fields(body)
        if fields is None:
            return False
        visibility = [field_visible(data, field, scope, caller, module) for field in fields]
        if False in visibility:
            return False
        return None if None in visibility else True

    def definition_namespaces(data, item):
        kind, body = next(iter(item["inner"].items()))
        if kind == "struct":
            shape = body["kind"]
            if isinstance(shape, dict) and "plain" in shape:
                return {"type"}, {"type"}
            both = {"type", "value"}
            fields = tuple_fields(body)
            public_constructor = shape == "unit" or (fields is not None and all(
                public_field(data, field) for field in fields))
            if (public_constructor and item["visibility"] == "public"
                    and known_constructor_attributes(item)):
                return both, both
            return {"type"}, both
        if kind == "variant":
            shape = body["kind"]
            if isinstance(shape, dict) and "struct" in shape:
                return {"type"}, {"type"}
            both = {"type", "value"}
            if known_constructor_attributes(item):
                return both, both
            return {"type"}, both
        if kind in {"module", "extern_crate", "type_alias", "enum", "union", "trait", "trait_alias"}:
            return {"type"}, {"type"}
        if kind in {"function", "constant", "static"}:
            return {"value"}, {"value"}
        if kind == "macro":
            return {"macro"}, {"macro"}
        return namespaces_unknown

    def module_namespaces(data, module, name, seen, *, public_only):
        identity = (crate_library(data), module["id"], name)
        if identity in seen:
            return namespaces_unknown
        seen = seen | {identity}
        explicit, globs = bindings(crate_library(data), module["id"])
        certain = set()
        possible = set()
        certain_blocked = set()
        possible_blocked = set()
        for binding in explicit.get(name, []):
            has, may = blocker_namespaces(data, binding, seen)
            certain_blocked.update(has)
            possible_blocked.update(may)
            if not public_only or binding["visibility"] == "public" or "enum" in module["inner"]:
                if public_only:
                    has, may = public_namespaces(data, binding, has, may)
                certain.update(has)
                possible.update(may)

        seen_globs = set()
        certain_globs = set()
        competing_globs = set()
        for glob in globs:
            use = glob["inner"]["use"]
            other, target = definition(data, use["id"])
            if target and target["inner"].keys() & {"module", "enum"}:
                has, may = module_namespaces(other, target, name, seen, public_only=True)
            else:
                has, may = namespaces_unknown
            may = may - certain_blocked
            competing_globs.update(seen_globs & may)
            seen_globs.update(may)
            if not public_only or glob["visibility"] == "public":
                certain_globs.update(has - possible_blocked)
                possible.update(may)
        return certain | (certain_globs - competing_globs), possible

    def namespaces(data, binding, seen=frozenset()):
        """Return the certain and possible namespaces for a rustdoc binding."""
        identity = (crate_library(data), binding["id"])
        if identity in seen:
            return namespaces_unknown
        seen = seen | {identity}
        use = binding["inner"].get("use")
        if not use:
            return definition_namespaces(data, binding)

        other, item = definition(data, use["id"])
        entry = data["paths"].get(str(use["id"]), {})
        kind = entry.get("kind")
        # Rustdoc emits separate rows when an import resolves to distinct
        # definitions. Only constructors share the item ID with their type.
        if kind in {"macro", "function", "constant", "static"}:
            key = "macro" if kind == "macro" else "value"
            return {key}, {key}
        if kind in {"module", "type_alias", "enum", "union", "trait", "trait_alias"}:
            return {"type"}, {"type"}
        if not item:
            return namespaces_unknown
        has, may = definition_namespaces(other, item)
        if not item["inner"].keys() & {"struct", "variant"} or may == {"type"}:
            return has, may

        module = parent(data, binding)
        spelling = use["source"]
        rooted = spelling.startswith("::")
        head, _, _ = spelling.removeprefix("::").partition("::")
        if rooted or head not in {"self", "super", "crate"}:
            context = packages[lib_to_pkg[crate_library(data)]]
            if context.get("edition") not in {"2018", "2021", "2024"}:
                return namespaces_unknown
            if not rooted and (not data["includes_private"] or module is None):
                return namespaces_unknown
            if not rooted and named_scope(data, module, head, None) is None:
                _, maybe_local = module_namespaces(data, module, head, seen, public_only=False)
                if "type" in maybe_local:
                    return namespaces_unknown

        source, scope, leaf, _ = path_scope(data, module, spelling, (crate_library(data), binding["id"]),
                                            trace=False)
        if scope is None or (not source["includes_private"] and not rooted):
            return namespaces_unknown
        explicit, _ = bindings(crate_library(source), scope["id"])
        # A direct definition can establish that its constructor is usable.
        # In a forwarding module, require proof that a namespace survives;
        # another definition's namespace cannot prove this item's constructor.
        if any(child["id"] == item["id"] and source is other for child in explicit.get(leaf, [])):
            if "variant" in item["inner"]:
                if non_exhaustive(item) and other is not data:
                    return {"type"}, {"type"}
                return has, may
            visible = constructor_visible(other, item, scope, data, module)
            if visible is not None:
                exact = {"type", "value"} if visible else {"type"}
                return exact, exact
            selected, possible = module_namespaces(source, scope, leaf, seen, public_only=True)
            return has & selected, may & possible
        if "variant" in item["inner"]:
            # The variant's definition alone does not prove it was imported
            # in both namespaces. A matching explicit forwarding binding can
            # establish exactly which ones it carries.
            for child in explicit.get(leaf, []):
                if forwarded := child["inner"].get("use"):
                    target_data, target = definition(source, forwarded["id"])
                    if target_data is other and target and target["id"] == item["id"]:
                        selected = namespaces(source, child, seen)
                        return public_namespaces(source, child, *selected) if source is not data else selected
        if source["includes_private"]:
            _, possible = module_namespaces(source, scope, leaf, seen, public_only=True)
            # The Rustdoc item confirms the type for a plain struct. For a
            # constructor-bearing struct the row can instead be value-only.
            return set(), may & possible or may
        return namespaces_unknown

    def blocker_namespaces(data, binding, seen=frozenset()):
        # A definition in this scope binds its constructor even when a
        # downstream caller cannot access it. It still shadows a glob.
        if body := binding["inner"].get("struct"):
            if known_constructor_attributes(binding) and (body["kind"] == "unit" or tuple_fields(body) is not None):
                return {"type", "value"}, {"type", "value"}
        return namespaces(data, binding, seen)

    def public_namespaces(data, binding, certain, possible):
        # A tuple constructor with a restricted field cannot be a public
        # re-export even when an import within its defining crate sees it.
        use = binding["inner"].get("use")
        other, item = definition(data, use["id"]) if use else (data, binding)
        if item and item["inner"].keys() & {"struct", "variant"} and non_exhaustive(item):
            return certain - {"value"}, possible - {"value"}
        if item and (body := item["inner"].get("struct")):
            fields = tuple_fields(body)
            if fields is not None and any(
                    (row := other["index"].get(str(field))) is not None and row["visibility"] != "public"
                    for field in fields):
                return certain - {"value"}, possible - {"value"}
        return certain, possible

    def glob_shadow(data, child, exported, blockers):
        # Explicit bindings take precedence only in the namespaces they
        # occupy. Carry them through glob chains but reset for named modules.
        certain_winners = set()
        possible_winners = set()
        for other, explicit in blockers:
            for binding in explicit.get(exported, []):
                certain, possible = blocker_namespaces(other, binding)
                certain_winners.update(certain)
                possible_winners.update(possible)
        if not possible_winners:
            return False, False
        certain, possible = public_namespaces(data, child, *namespaces(data, child))
        if possible <= certain_winners:
            return True, False
        uncertain = certain <= possible_winners and bool(possible & possible_winners)
        return False, uncertain

    def unresolved(path, target):
        findings.add(f"F1 facade cannot inspect {name}::{'::'.join(path)} using workspace rustdoc for {target}")

    def walk_use(data, item, module, path, seen, blockers, uncertain=False, via=None):
        body = item["inner"]["use"]
        spelling = body["source"]
        route = via
        if not route or route[1] == "qualifier":
            direct = lower_route(data, module, spelling, (crate_library(data), item["id"]),
                                 expected=definition_identity(data, body["id"]))
            route = prefer_route(route, direct)
        key = str(body["id"])
        entry = data["paths"].get(key, {})
        if body["is_glob"]:
            owner_pkg, _ = owner(data, body["id"])
            route = prefer_route(route, lower_origin(owner_pkg))
            other, target = definition(data, body["id"])
            if target and "module" in target["inner"]:
                walk_module(other, target, path[:-1], seen, blockers, uncertain, route)
            elif target and "enum" in target["inner"]:
                for variant_id in target["inner"]["enum"]["variants"]:
                    variant = other["index"][str(variant_id)]
                    exported = variant["name"]
                    hidden, collision = glob_shadow(other, variant, exported, blockers)
                    if not hidden and route:
                        record("re-export", path[:-1] + (exported,), other, variant_id, spelling,
                               route, uncertain or collision)
            elif route or (entry and external_lib(data, entry) in lib_to_pkg):
                unresolved(path, "::".join(entry.get("path", [])) or spelling)
            return

        if record("re-export", path, data, body["id"], spelling, route, uncertain):
            return
        if key not in data["index"] and entry.get("kind") not in {"module", "type_alias"}:
            return
        other, target = definition(data, body["id"])
        if target and "module" in target["inner"]:
            walk_module(other, target, path, seen, uncertain_parent=uncertain)
        elif target and "type_alias" in target["inner"]:
            walk_alias(other, target, path, seen, uncertain)
        elif not target and entry and external_lib(data, entry) in lib_to_pkg:
            unresolved(path, "::".join(entry["path"]))

    def walk_module(data, item, prefix, seen, blockers=(), uncertain_parent=False, via=None):
        identity = (crate_library(data), item["id"])
        if identity in seen:
            return
        seen = seen | {identity}
        explicit, globs = bindings(crate_library(data), item["id"])

        for exported, candidates in explicit.items():
            path = prefix + (exported,)
            for child in candidates:
                if child["visibility"] != "public":
                    continue
                hidden, uncertain = glob_shadow(data, child, exported, blockers)
                if hidden:
                    continue
                uncertain = uncertain or uncertain_parent
                kind, body = next(iter(child["inner"].items()))
                if kind == "use":
                    walk_use(data, child, item, path, seen, (), uncertain, via)
                elif kind == "extern_crate":
                    spelling = body["rename"] or body["name"]
                    pkg = dependency(data, spelling)
                    route = prefer_route(via, lower_origin(pkg))
                    if record("re-export", path, data, None, spelling, route, uncertain):
                        continue
                    other, target = scope_binding(data, child)
                    if target:
                        walk_module(other, target, path, seen, uncertain_parent=uncertain)
                    elif pkg:
                        unresolved(path, spelling)
                elif via and record("re-export", path, data, child["id"], exported, via, uncertain):
                    continue
                elif kind == "type_alias":
                    walk_alias(data, child, path, seen, uncertain)
                elif kind == "module":
                    walk_module(data, child, path, seen, uncertain_parent=uncertain)
        glob_blockers = blockers + ((data, explicit),)
        for child in globs:
            if child["visibility"] == "public":
                walk_use(data, child, item, prefix + ("*",), seen, glob_blockers, uncertain_parent, via)

    walk_module(doc, root(doc), (), set())
    return sorted(findings)
